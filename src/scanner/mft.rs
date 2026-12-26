use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;
use rustc_hash::FxHashMap;
use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, SetFilePointerEx, FILE_BEGIN, FILE_FLAG_SEQUENTIAL_SCAN,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::FSCTL_GET_NTFS_VOLUME_DATA;

use crate::model::{
    filetime_to_days, DiskTree, FileCategory, SizeMetric, FLAG_IS_DIR, FLAG_SYSTEM_META, NONE,
};
use super::shell::to_wide_null;
use super::ScanProgress;

const GENERIC_READ_FLAG: u32 = 0x8000_0000;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NtfsVolumeDataBuffer {
    volume_serial_number: i64,
    number_sectors: i64,
    total_clusters: i64,
    free_clusters: i64,
    total_reserved: i64,
    bytes_per_sector: u32,
    bytes_per_cluster: u32,
    bytes_per_file_record_segment: u32,
    clusters_per_file_record_segment: u32,
    mft_valid_data_length: i64,
    mft_start_lcn: i64,
    mft2_start_lcn: i64,
    mft_zone_start: i64,
    mft_zone_end: i64,
}

#[derive(Clone, Copy, Debug)]
struct MftExtent {
    lcn: u64,
    clusters: u64,
    is_sparse: bool,
}

/// Compact per-MFT-record parse state (32 bytes each -> ~32 MB for 1M MFT records).
#[derive(Clone, Copy)]
struct ParsedRecord {
    size: u64,
    allocated: u64,
    parent_ref: u32,
    name_offset: u32,
    name_len: u16,
    modified_days: u16,
    name_prio: u8,
    flags: u8, // bit 0: valid/in_use, bit 1: is_dir, bit 2: system_meta
}

const REC_IN_USE: u8 = 1 << 0;
const REC_IS_DIR: u8 = 1 << 1;
const REC_SYS_META: u8 = 1 << 2;

impl Default for ParsedRecord {
    fn default() -> Self {
        Self {
            size: 0,
            allocated: 0,
            parent_ref: NONE,
            name_offset: 0,
            name_len: 0,
            modified_days: 0,
            name_prio: 0,
            flags: 0,
        }
    }
}

#[derive(Default)]
struct ExtensionMerge {
    size: u64,
    allocated: u64,
    parent_ref: u32,
    name_offset: u32,
    name_len: u16,
    modified_days: u16,
    name_prio: u8,
}

struct VolumeHandle(HANDLE);

impl Drop for VolumeHandle {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

/// Attempt an ultra-fast direct NTFS `$MFT` scan of a local drive (e.g. `drive_letter = 'C'`).
/// Requires Administrator privileges and an NTFS volume; returns `Err` on access denied / non-NTFS
/// so the caller can seamlessly fall back to parallel `FindFirstFileExW`.
pub fn scan_ntfs_mft(
    drive_letter: char,
    sort_metric: SizeMetric,
    progress: &ScanProgress,
    cancel: &AtomicBool,
) -> Result<DiskTree, String> {
    let start = Instant::now();
    let letter = drive_letter.to_ascii_uppercase();
    let vol_device = format!(r"\\.\{letter}:");
    let wide_dev = to_wide_null(&vol_device);

    let raw_handle = unsafe {
        CreateFileW(
            wide_dev.as_ptr(),
            GENERIC_READ_FLAG,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            std::ptr::null_mut(),
        )
    };
    if raw_handle == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError() };
        return Err(format!("MFT недоступен (код {err})"));
    }
    let vol = VolumeHandle(raw_handle);

    // 1. Query NTFS volume geometry
    let mut vol_data = NtfsVolumeDataBuffer::default();
    let mut bytes_ret: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            vol.0,
            FSCTL_GET_NTFS_VOLUME_DATA,
            std::ptr::null(),
            0,
            (&mut vol_data as *mut NtfsVolumeDataBuffer).cast(),
            std::mem::size_of::<NtfsVolumeDataBuffer>() as u32,
            &mut bytes_ret,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        let err = unsafe { GetLastError() };
        return Err(format!("Том {letter}: не NTFS или отказ IOCTL (код {err})"));
    }

    let bytes_per_sector = vol_data.bytes_per_sector.max(512) as u64;
    let bytes_per_cluster = vol_data.bytes_per_cluster.max(512) as u64;
    let record_size = vol_data.bytes_per_file_record_segment as usize;
    if record_size < 512 || record_size > 16384 || (record_size & (record_size - 1)) != 0 {
        return Err(format!("Нестандартный размер записи MFT: {record_size}"));
    }

    let total_records = (vol_data.mft_valid_data_length.max(0) as u64 / record_size as u64) as usize;
    if total_records < 16 {
        return Err("Пустая или повреждённая таблица $MFT".to_owned());
    }

    let volume_total = (vol_data.total_clusters.max(0) as u64).saturating_mul(bytes_per_cluster);
    let volume_free = (vol_data.free_clusters.max(0) as u64).saturating_mul(bytes_per_cluster);
    progress.set_phase("Чтение таблицы NTFS $MFT...");

    // 2. Read MFT Record 0 to discover all fragmented extents of $MFT itself
    let read_unit = (bytes_per_cluster as usize).max(record_size).max(bytes_per_sector as usize);
    let mut rec0_buf = vec![0u8; read_unit];
    let mft_offset = (vol_data.mft_start_lcn as u64).saturating_mul(bytes_per_cluster);
    read_exact_at(vol.0, mft_offset, &mut rec0_buf)?;
    apply_usa_fixup(&mut rec0_buf[..record_size]);

    let extents = extract_mft_extents(
        vol.0,
        &rec0_buf[..record_size],
        bytes_per_cluster,
        record_size,
        vol_data.mft_valid_data_length as u64,
    )?;

    // 3. Pipelined I/O producer + persistent multi-core worker pool (4 MiB chunks, ZERO thread
    //    respawning per chunk!). NVMe streams linearly while 2-6 persistent CPU threads parse USA
    //    fixups, $STANDARD_INFORMATION timestamps, $FILE_NAME (ASCII fast-path), and $DATA in
    //    parallel, writing names directly into `tree.names` (zero second copy in Pass A!).
    let chunk_bytes =
        ((4 * 1024 * 1024 / bytes_per_cluster as usize).max(1)) * bytes_per_cluster as usize;
    let parse_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(2, 6);
    let pool_buffers = parse_threads + 2;

    let root_path = format!("{letter}:\\");
    let mut tree = DiskTree::new(root_path, (total_records / 2).max(16_384));
    tree.volume_total_bytes = Some(volume_total);
    tree.volume_free_bytes = Some(volume_free);
    tree.engine_name = "NTFS MFT Direct (Parallel)".to_owned();
    tree.names.reserve(total_records.saturating_mul(16));

    let mut records: Vec<ParsedRecord> = vec![ParsedRecord::default(); total_records];
    let mut extensions: FxHashMap<u32, ExtensionMerge> = FxHashMap::default();

    let mut files_found: u64 = 0;
    let mut dirs_found: u64 = 0;
    let mut bytes_found: u64 = 0;

    struct MftChunk {
        start_rec: usize,
        recs_in_chunk: usize,
        buf: Vec<u8>,
    }

    struct ParsedChunk {
        start_rec: usize,
        recs: Vec<ParsedRecord>,
        local_names: Vec<u8>,
        local_exts: Vec<(u32, ExtensionMerge)>,
        f_cnt: u64,
        d_cnt: u64,
        b_cnt: u64,
        buf: Vec<u8>,
    }

    let io_error_slot: Mutex<Option<String>> = Mutex::new(None);
    let raw_handle_bits = vol.0 as usize;

    std::thread::scope(|scope| {
        let (work_tx, work_rx) = std::sync::mpsc::sync_channel::<MftChunk>(pool_buffers);
        let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<ParsedChunk>(pool_buffers);
        let (free_tx, free_rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(pool_buffers);
        for _ in 0..pool_buffers {
            let _ = free_tx.send(vec![0u8; chunk_bytes]);
        }

        // Dedicated I/O Producer thread: keeps NVMe / HDD streaming linearly without pausing.
        // Only the merger holds `free_tx`, so dropping it on cancel immediately wakes `free_rx.recv()`.
        let extents_ref = &extents;
        let io_err_ref = &io_error_slot;
        scope.spawn(move || {
            let h = raw_handle_bits as HANDLE;
            let mut cur_rec_idx: usize = 0;
            let mut spare_buf: Option<Vec<u8>> = None;
            for ext in extents_ref {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let ext_bytes = ext.clusters.saturating_mul(bytes_per_cluster);
                if ext.is_sparse {
                    cur_rec_idx += (ext_bytes / record_size as u64) as usize;
                    continue;
                }

                let mut remaining = ext_bytes;
                let mut disk_pos = ext.lcn.saturating_mul(bytes_per_cluster);

                while remaining > 0 && cur_rec_idx < total_records {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let mut buf = match spare_buf.take() {
                        Some(b) => b,
                        None => match free_rx.recv() {
                            Ok(b) => b,
                            Err(_) => return,
                        },
                    };
                    let to_read = (remaining as usize).min(chunk_bytes);
                    let aligned_read = ((to_read + bytes_per_sector as usize - 1)
                        / bytes_per_sector as usize)
                        * bytes_per_sector as usize;
                    let read_len = aligned_read.min(chunk_bytes);

                    match read_chunk_at(h, disk_pos, &mut buf[..read_len]) {
                        Ok(actual) => {
                            if actual < record_size {
                                spare_buf = Some(buf);
                                break;
                            }
                            let usable = actual.min(to_read);
                            let recs_in_chunk =
                                (usable / record_size).min(total_records - cur_rec_idx);
                            let start_rec = cur_rec_idx;
                            cur_rec_idx += recs_in_chunk;
                            disk_pos += actual as u64;
                            remaining = remaining.saturating_sub(actual as u64);

                            if recs_in_chunk == 0 {
                                spare_buf = Some(buf);
                                continue;
                            }
                            if work_tx
                                .send(MftChunk {
                                    start_rec,
                                    recs_in_chunk,
                                    buf,
                                })
                                .is_err()
                            {
                                return;
                            }
                        }
                        Err(err) => {
                            *io_err_ref.lock() = Some(err);
                            return;
                        }
                    }
                }
            }
        });

        // Persistent CPU parser pool: spawned ONCE for the entire $MFT scan!
        let shared_work_rx = Arc::new(Mutex::new(work_rx));
        for _ in 0..parse_threads {
            let rx = Arc::clone(&shared_work_rx);
            let tx = done_tx.clone();
            scope.spawn(move || loop {
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let maybe_chunk = {
                    let guard = rx.lock();
                    guard.recv().ok()
                };
                let Some(mut chunk) = maybe_chunk else {
                    return;
                };
                if cancel.load(Ordering::Relaxed) {
                    return;
                }

                let count = chunk.recs_in_chunk;
                let mut local_recs = vec![ParsedRecord::default(); count];
                let mut local_names: Vec<u8> = Vec::with_capacity(count * 16);
                let mut local_exts: Vec<(u32, ExtensionMerge)> = Vec::new();
                let mut f_cnt = 0u64;
                let mut d_cnt = 0u64;
                let mut b_cnt = 0u64;

                for i in 0..count {
                    let off = i * record_size;
                    parse_mft_record_slice(
                        chunk.start_rec + i,
                        &mut chunk.buf[off..off + record_size],
                        &mut local_recs[i],
                        &mut local_names,
                        &mut local_exts,
                        &mut f_cnt,
                        &mut d_cnt,
                        &mut b_cnt,
                    );
                }

                if tx
                    .send(ParsedChunk {
                        start_rec: chunk.start_rec,
                        recs: local_recs,
                        local_names,
                        local_exts,
                        f_cnt,
                        d_cnt,
                        b_cnt,
                        buf: chunk.buf,
                    })
                    .is_err()
                {
                    return;
                }
            });
        }
        // Drop original `done_tx` & `shared_work_rx` so `done_rx` closes automatically when all workers finish.
        drop(done_tx);
        drop(shared_work_rx);

        // Merger on main thread: immediately recycles buffers and commits parsed chunks into `tree.names`!
        let mut parsed_total: usize = 0;
        while let Ok(pc) = done_rx.recv() {
            // Recycle I/O buffer to NVMe reader BEFORE merging names!
            let _ = free_tx.send(pc.buf);
            if cancel.load(Ordering::Relaxed) {
                break;
            }

            let count = pc.recs.len();
            let base_off = tree.names.len() as u32;
            tree.names.extend_from_slice(&pc.local_names);

            let dst = &mut records[pc.start_rec..pc.start_rec + count];
            dst.copy_from_slice(&pc.recs);
            for rec in dst.iter_mut() {
                if rec.name_len > 0 {
                    rec.name_offset = rec.name_offset.wrapping_add(base_off);
                }
            }

            for (base_idx, mut ext) in pc.local_exts {
                if ext.name_len > 0 {
                    ext.name_offset = ext.name_offset.wrapping_add(base_off);
                }
                let entry = extensions.entry(base_idx).or_default();
                entry.size = entry.size.saturating_add(ext.size);
                entry.allocated = entry.allocated.saturating_add(ext.allocated);
                if ext.modified_days > entry.modified_days {
                    entry.modified_days = ext.modified_days;
                }
                if ext.name_prio > entry.name_prio && ext.name_len > 0 {
                    entry.parent_ref = ext.parent_ref;
                    entry.name_offset = ext.name_offset;
                    entry.name_len = ext.name_len;
                    entry.name_prio = ext.name_prio;
                }
            }

            files_found += pc.f_cnt;
            dirs_found += pc.d_cnt;
            bytes_found = bytes_found.saturating_add(pc.b_cnt);
            parsed_total += count;

            progress.files.store(files_found, Ordering::Relaxed);
            progress.dirs.store(dirs_found, Ordering::Relaxed);
            progress.bytes.store(bytes_found, Ordering::Relaxed);
            let pct = ((parsed_total as f64 / total_records as f64) * 88.0).min(88.0);
            progress
                .progress_bp
                .store((pct * 100.0) as u32, Ordering::Relaxed);
        }

        // Drop channels explicitly so workers & producer unblock immediately on cancel!
        drop(done_rx);
        drop(free_tx);
    });

    if cancel.load(Ordering::Relaxed) {
        return Err("Сканирование отменено".to_owned());
    }
    if let Some(err) = io_error_slot.into_inner() {
        return Err(err);
    }

    // 4. Merge extension records into base records
    progress.set_phase("Сборка дерева файлов...");
    for (base_idx, ext) in extensions {
        let bi = base_idx as usize;
        if bi < records.len() && (records[bi].flags & REC_IN_USE) != 0 {
            records[bi].size = records[bi].size.saturating_add(ext.size);
            records[bi].allocated = records[bi].allocated.saturating_add(ext.allocated);
            if ext.modified_days > records[bi].modified_days {
                records[bi].modified_days = ext.modified_days;
            }
            if ext.name_prio > records[bi].name_prio && ext.name_len > 0 {
                records[bi].parent_ref = ext.parent_ref;
                records[bi].name_offset = ext.name_offset;
                records[bi].name_len = ext.name_len;
                records[bi].name_prio = ext.name_prio;
            }
        }
    }

    // 5. Build ultra-compact flat DiskTree arena (ZERO-COPY names: already in `tree.names`!)
    tree.nodes.reserve((files_found + dirs_found) as usize);

    // Map MFT record index -> DiskTree node index (NONE = unused)
    let mut mft_to_node = vec![NONE; records.len()];
    // NTFS Root Directory is always MFT Record 5
    if 5 < mft_to_node.len() {
        mft_to_node[5] = 0;
    }

    // Pass A: create nodes for all valid in-use records (except root record 5 and $BadClus record 8)
    let mut ext_name_scratch = [0u8; 20];
    for (rec_idx, rec) in records.iter().enumerate() {
        if rec_idx == 5 || rec_idx == 8 || (rec.flags & REC_IN_USE) == 0 || rec.name_len == 0 {
            continue;
        }
        let is_dir = (rec.flags & REC_IS_DIR) != 0;
        let is_sys = (rec.flags & REC_SYS_META) != 0;
        let name_start = rec.name_offset as usize;
        let name_end = name_start + rec.name_len as usize;
        if name_end > tree.names.len() {
            continue;
        }

        let mut flags = 0u8;
        if is_dir {
            flags |= FLAG_IS_DIR;
        }
        if is_sys {
            flags |= FLAG_SYSTEM_META;
        }

        let (ext_id, cat) = if is_dir {
            (0, FileCategory::Folder)
        } else {
            // Copy just the short extension suffix (<= 17 bytes) to stack so we don't hold an
            // immutable borrow on `tree.names` while mutably calling `tree.intern_ext`!
            let name_bytes = &tree.names[name_start..name_end];
            let mut dot_pos = None;
            let search_from = name_bytes.len().saturating_sub(18);
            for i in (search_from..name_bytes.len()).rev() {
                if name_bytes[i] == b'.' {
                    dot_pos = Some(i);
                    break;
                }
            }
            let (eid, mut c) = if let Some(dp) = dot_pos {
                let tail = &name_bytes[dp..];
                if dp > 0 && tail.len() >= 2 && tail.len() <= 17 && tail.is_ascii() {
                    ext_name_scratch[0] = b'a';
                    ext_name_scratch[1..1 + tail.len()].copy_from_slice(tail);
                    let fake_name =
                        unsafe { std::str::from_utf8_unchecked(&ext_name_scratch[..1 + tail.len()]) };
                    tree.intern_ext(fake_name)
                } else {
                    (0, FileCategory::Other)
                }
            } else {
                (0, FileCategory::Other)
            };
            if is_sys {
                c = FileCategory::System;
            }
            (eid, c)
        };

        let node_id = tree.push_raw_node_prestored(
            NONE,
            rec.name_offset,
            rec.name_len,
            if is_dir { 0 } else { rec.size },
            if is_dir { 0 } else { rec.allocated },
            flags,
            ext_id,
            cat,
            rec.modified_days,
        );
        mft_to_node[rec_idx] = node_id;
    }

    // Pass B: link parent/child intrusive sibling lists safely
    for (rec_idx, rec) in records.iter().enumerate() {
        let node_id = mft_to_node[rec_idx];
        if node_id == NONE || node_id == 0 {
            continue;
        }
        let p_rec = rec.parent_ref as usize;
        let parent_node = if p_rec < mft_to_node.len() {
            let mapped = mft_to_node[p_rec];
            if mapped != NONE && mapped != node_id && tree.nodes[mapped as usize].is_dir() {
                mapped
            } else {
                0
            }
        } else {
            0
        };
        tree.nodes[node_id as usize].parent = parent_node;
        let old_head = tree.nodes[parent_node as usize].first_child;
        tree.nodes[node_id as usize].next_sibling = old_head;
        tree.nodes[parent_node as usize].first_child = node_id;
    }

    // Free temporary MFT arrays before finalization to keep peak RAM minimal!
    drop(mft_to_node);
    drop(records);

    progress.progress_bp.store(9400, Ordering::Relaxed);
    progress.set_phase("Агрегация и сортировка...");
    tree.finalize(sort_metric);
    tree.scan_duration_secs = start.elapsed().as_secs_f64();
    progress.progress_bp.store(10000, Ordering::Relaxed);

    Ok(tree)
}

#[allow(clippy::too_many_arguments)]
fn parse_mft_record_slice(
    rec_num: usize,
    rec: &mut [u8],
    out_record: &mut ParsedRecord,
    raw_names: &mut Vec<u8>,
    local_exts: &mut Vec<(u32, ExtensionMerge)>,
    files_found: &mut u64,
    dirs_found: &mut u64,
    bytes_found: &mut u64,
) {
    if rec.len() < 48 || &rec[0..4] != b"FILE" {
        return;
    }
    let flags = u16::from_le_bytes([rec[22], rec[23]]);
    if (flags & 0x0001) == 0 {
        return; // Not in use
    }
    if !apply_usa_fixup(rec) {
        return;
    }

    let is_dir = (flags & 0x0002) != 0;
    let first_attr = u16::from_le_bytes([rec[20], rec[21]]) as usize;
    let base_ref = u64::from_le_bytes([
        rec[32], rec[33], rec[34], rec[35], rec[36], rec[37], rec[38], rec[39],
    ]) & 0x0000_FFFF_FFFF_FFFF;

    // Skip $BadClus (8) and its extensions
    if rec_num == 8 || base_ref == 8 {
        return;
    }

    let mut logical_size: u64 = 0;
    let mut allocated_size: u64 = 0;
    let mut best_parent: u32 = NONE;
    let mut best_name_prio: u8 = 0;
    let mut best_name_off: u32 = 0;
    let mut best_name_len: u16 = 0;
    let mut modified_days: u16 = 0;
    let mut has_std_info_mtime = false;

    let mut pos = first_attr;
    let limit = rec.len();

    while pos + 16 <= limit {
        let attr_type = u32::from_le_bytes([rec[pos], rec[pos + 1], rec[pos + 2], rec[pos + 3]]);
        if attr_type == 0xFFFF_FFFF {
            break;
        }
        let attr_len = u32::from_le_bytes([rec[pos + 4], rec[pos + 5], rec[pos + 6], rec[pos + 7]]) as usize;
        if attr_len < 16 || pos + attr_len > limit {
            break;
        }

        let non_resident = rec[pos + 8];
        let attr_name_len = rec[pos + 9];

        match attr_type {
            // $STANDARD_INFORMATION (0x10): authoritative NTFS Last Modification FILETIME at [8..16]
            0x10 if non_resident == 0 && pos + 22 <= limit => {
                let val_len = u32::from_le_bytes([
                    rec[pos + 16],
                    rec[pos + 17],
                    rec[pos + 18],
                    rec[pos + 19],
                ]) as usize;
                let val_off = u16::from_le_bytes([rec[pos + 20], rec[pos + 21]]) as usize;
                let vstart = pos + val_off;
                if val_len >= 16 && vstart + 16 <= pos + attr_len {
                    let v = &rec[vstart..vstart + 16];
                    let mtime_ft = i64::from_le_bytes([
                        v[8], v[9], v[10], v[11], v[12], v[13], v[14], v[15],
                    ]);
                    let d = filetime_to_days(mtime_ft);
                    if d > 0 {
                        modified_days = d;
                        has_std_info_mtime = true;
                    }
                }
            }
            // $FILE_NAME (with zero-alloc pure-ASCII fast-path!)
            0x30 if non_resident == 0 && pos + 22 <= limit => {
                let val_len = u32::from_le_bytes([
                    rec[pos + 16],
                    rec[pos + 17],
                    rec[pos + 18],
                    rec[pos + 19],
                ]) as usize;
                let val_off = u16::from_le_bytes([rec[pos + 20], rec[pos + 21]]) as usize;
                let vstart = pos + val_off;
                if val_len >= 66 && vstart + val_len <= pos + attr_len {
                    let v = &rec[vstart..vstart + val_len];
                    if !has_std_info_mtime {
                        let fn_mtime = i64::from_le_bytes([
                            v[16], v[17], v[18], v[19], v[20], v[21], v[22], v[23],
                        ]);
                        let d = filetime_to_days(fn_mtime);
                        if d > modified_days {
                            modified_days = d;
                        }
                    }
                    let ns = v[65];
                    let prio = match ns {
                        3 => 4, // Win32 & DOS
                        1 => 3, // Win32
                        0 => 2, // POSIX
                        2 => 1, // DOS 8.3 short name
                        _ => 1,
                    };
                    if prio > best_name_prio {
                        let name_chars = v[64] as usize;
                        let bytes_needed = 66 + name_chars * 2;
                        if name_chars > 0 && bytes_needed <= v.len() {
                            let p_ref = u64::from_le_bytes([
                                v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7],
                            ]) & 0x0000_FFFF_FFFF_FFFF;

                            let start_off = raw_names.len();
                            raw_names.reserve(name_chars);
                            let mut all_ascii = true;
                            for c in 0..name_chars {
                                let o = 66 + c * 2;
                                let lo = v[o];
                                let hi = v[o + 1];
                                if hi == 0 && lo < 0x80 {
                                    raw_names.push(lo);
                                } else {
                                    all_ascii = false;
                                    break;
                                }
                            }
                            if !all_ascii {
                                raw_names.truncate(start_off);
                                let mut utf8_buf = [0u8; 4];
                                let iter = (0..name_chars).map(|c| {
                                    let o = 66 + c * 2;
                                    u16::from_le_bytes([v[o], v[o + 1]])
                                });
                                for ch in std::char::decode_utf16(iter) {
                                    let c = ch.unwrap_or('\u{FFFD}');
                                    raw_names.extend_from_slice(c.encode_utf8(&mut utf8_buf).as_bytes());
                                }
                            }
                            let byte_len = raw_names.len() - start_off;
                            if byte_len > 0 && byte_len <= u16::MAX as usize {
                                best_name_off = start_off as u32;
                                best_name_len = byte_len as u16;
                                best_name_prio = prio;
                                best_parent = if p_ref <= u32::MAX as u64 {
                                    p_ref as u32
                                } else {
                                    5
                                };
                            }
                        }
                    }
                }
            }
            // $DATA
            0x80 if !is_dir => {
                if non_resident == 0 {
                    if pos + 20 <= pos + attr_len {
                        let val_len = u32::from_le_bytes([
                            rec[pos + 16],
                            rec[pos + 17],
                            rec[pos + 18],
                            rec[pos + 19],
                        ]) as u64;
                        if attr_name_len == 0 {
                            logical_size = logical_size.saturating_add(val_len);
                        }
                    }
                } else if pos + 56 <= pos + attr_len {
                    let lowest_vcn = u64::from_le_bytes([
                        rec[pos + 16],
                        rec[pos + 17],
                        rec[pos + 18],
                        rec[pos + 19],
                        rec[pos + 20],
                        rec[pos + 21],
                        rec[pos + 22],
                        rec[pos + 23],
                    ]);
                    if lowest_vcn == 0 {
                        let attr_flags = u16::from_le_bytes([rec[pos + 12], rec[pos + 13]]);
                        let comp_unit = u16::from_le_bytes([rec[pos + 34], rec[pos + 35]]);
                        let raw_alloc = u64::from_le_bytes([
                            rec[pos + 40],
                            rec[pos + 41],
                            rec[pos + 42],
                            rec[pos + 43],
                            rec[pos + 44],
                            rec[pos + 45],
                            rec[pos + 46],
                            rec[pos + 47],
                        ]);
                        let real_size = u64::from_le_bytes([
                            rec[pos + 48],
                            rec[pos + 49],
                            rec[pos + 50],
                            rec[pos + 51],
                            rec[pos + 52],
                            rec[pos + 53],
                            rec[pos + 54],
                            rec[pos + 55],
                        ]);
                        let alloc = if (attr_flags & 0x8001) != 0
                            && comp_unit > 0
                            && attr_len >= 72
                            && pos + 72 <= limit
                        {
                            u64::from_le_bytes([
                                rec[pos + 64],
                                rec[pos + 65],
                                rec[pos + 66],
                                rec[pos + 67],
                                rec[pos + 68],
                                rec[pos + 69],
                                rec[pos + 70],
                                rec[pos + 71],
                            ])
                        } else {
                            raw_alloc
                        };

                        if attr_name_len == 0 {
                            logical_size = logical_size.saturating_add(real_size);
                            allocated_size = allocated_size.saturating_add(alloc);
                        } else {
                            allocated_size = allocated_size.saturating_add(alloc);
                        }
                    }
                }
            }
            _ => {}
        }

        pos += attr_len;
    }

    if base_ref != 0 {
        if base_ref <= u32::MAX as u64
            && (logical_size > 0 || allocated_size > 0 || best_name_len > 0 || modified_days > 0)
        {
            local_exts.push((
                base_ref as u32,
                ExtensionMerge {
                    size: logical_size,
                    allocated: allocated_size,
                    parent_ref: best_parent,
                    name_offset: best_name_off,
                    name_len: best_name_len,
                    modified_days,
                    name_prio: best_name_prio,
                },
            ));
        }
        return;
    }

    let mut rec_flags = REC_IN_USE;
    if is_dir {
        rec_flags |= REC_IS_DIR;
        *dirs_found += 1;
    } else {
        *files_found += 1;
        *bytes_found = bytes_found.saturating_add(logical_size);
    }
    if rec_num < 16 {
        rec_flags |= REC_SYS_META;
    }

    *out_record = ParsedRecord {
        size: logical_size,
        allocated: allocated_size,
        parent_ref: best_parent,
        name_offset: best_name_off,
        name_len: best_name_len,
        modified_days,
        name_prio: best_name_prio,
        flags: rec_flags,
    };
}

/// Apply NTFS Update Sequence Array (USA) fixups in-place on a single FILE record.
fn apply_usa_fixup(rec: &mut [u8]) -> bool {
    if rec.len() < 48 {
        return false;
    }
    let usa_offset = u16::from_le_bytes([rec[4], rec[5]]) as usize;
    let usa_count = u16::from_le_bytes([rec[6], rec[7]]) as usize;
    if usa_count < 2 || usa_offset + usa_count * 2 > rec.len() {
        return false;
    }
    let sectors = usa_count - 1;
    let stride = rec.len() / sectors;
    if stride < 512 {
        return false;
    }

    let usn0 = rec[usa_offset];
    let usn1 = rec[usa_offset + 1];

    for i in 1..=sectors {
        let sector_end = i * stride - 2;
        if sector_end + 2 > rec.len() {
            return false;
        }
        if rec[sector_end] != usn0 || rec[sector_end + 1] != usn1 {
            return false;
        }
        let fix_pos = usa_offset + i * 2;
        rec[sector_end] = rec[fix_pos];
        rec[sector_end + 1] = rec[fix_pos + 1];
    }
    true
}

/// Parse `$MFT` Record 0's `$DATA` (0x80) data runs, including `$ATTRIBUTE_LIST` (0x20) if `$MFT` itself spans multiple extension records.
fn extract_mft_extents(
    handle: HANDLE,
    rec0: &[u8],
    bytes_per_cluster: u64,
    record_size: usize,
    mft_valid_len: u64,
) -> Result<Vec<MftExtent>, String> {
    if rec0.len() < 48 || &rec0[0..4] != b"FILE" {
        return Err("Неверная сигнатура записи $MFT 0".to_owned());
    }
    let first_attr = u16::from_le_bytes([rec0[20], rec0[21]]) as usize;
    let mut extents = Vec::new();
    let mut attr_list_data: Option<Vec<u8>> = None;

    let mut pos = first_attr;
    while pos + 16 <= rec0.len() {
        let attr_type = u32::from_le_bytes([rec0[pos], rec0[pos + 1], rec0[pos + 2], rec0[pos + 3]]);
        if attr_type == 0xFFFF_FFFF {
            break;
        }
        let attr_len = u32::from_le_bytes([rec0[pos + 4], rec0[pos + 5], rec0[pos + 6], rec0[pos + 7]]) as usize;
        if attr_len < 16 || pos + attr_len > rec0.len() {
            break;
        }
        let non_resident = rec0[pos + 8];
        let attr_name_len = rec0[pos + 9];

        if attr_type == 0x80 && attr_name_len == 0 && non_resident != 0 && pos + 34 <= rec0.len() {
            let runs_off = u16::from_le_bytes([rec0[pos + 32], rec0[pos + 33]]) as usize;
            if runs_off < attr_len {
                parse_data_runs(&rec0[pos + runs_off..pos + attr_len], &mut extents);
            }
        } else if attr_type == 0x20 {
            // $ATTRIBUTE_LIST for super-fragmented $MFT
            if non_resident == 0 && pos + 22 <= rec0.len() {
                let val_len = u32::from_le_bytes([
                    rec0[pos + 16],
                    rec0[pos + 17],
                    rec0[pos + 18],
                    rec0[pos + 19],
                ]) as usize;
                let val_off = u16::from_le_bytes([rec0[pos + 20], rec0[pos + 21]]) as usize;
                if pos + val_off + val_len <= pos + attr_len {
                    attr_list_data = Some(rec0[pos + val_off..pos + val_off + val_len].to_vec());
                }
            } else if non_resident != 0 && pos + 56 <= rec0.len() {
                let runs_off = u16::from_le_bytes([rec0[pos + 32], rec0[pos + 33]]) as usize;
                let real_size = u64::from_le_bytes([
                    rec0[pos + 48],
                    rec0[pos + 49],
                    rec0[pos + 50],
                    rec0[pos + 51],
                    rec0[pos + 52],
                    rec0[pos + 53],
                    rec0[pos + 54],
                    rec0[pos + 55],
                ]) as usize;
                let mut al_extents = Vec::new();
                if runs_off < attr_len {
                    parse_data_runs(&rec0[pos + runs_off..pos + attr_len], &mut al_extents);
                }
                let mut buf = Vec::with_capacity(real_size);
                for e in al_extents {
                    if !e.is_sparse {
                        let len = (e.clusters * bytes_per_cluster) as usize;
                        let mut tmp = vec![0u8; len];
                        if read_exact_at(handle, e.lcn * bytes_per_cluster, &mut tmp).is_ok() {
                            buf.extend_from_slice(&tmp);
                        }
                    }
                }
                buf.truncate(real_size);
                if !buf.is_empty() {
                    attr_list_data = Some(buf);
                }
            }
        }
        pos += attr_len;
    }

    // If $ATTRIBUTE_LIST was present, fetch extra $DATA extents referenced in extension records
    if let Some(al) = attr_list_data {
        let mut extra_refs: Vec<(u64, u64)> = Vec::new();
        let mut p = 0usize;
        while p + 24 <= al.len() {
            let a_type = u32::from_le_bytes([al[p], al[p + 1], al[p + 2], al[p + 3]]);
            let r_len = u16::from_le_bytes([al[p + 4], al[p + 5]]) as usize;
            let name_len = al[p + 6];
            if r_len < 24 || p + r_len > al.len() {
                break;
            }
            if a_type == 0x80 && name_len == 0 {
                let start_vcn = u64::from_le_bytes([
                    al[p + 8], al[p + 9], al[p + 10], al[p + 11],
                    al[p + 12], al[p + 13], al[p + 14], al[p + 15],
                ]);
                let rec_ref = u64::from_le_bytes([
                    al[p + 16], al[p + 17], al[p + 18], al[p + 19],
                    al[p + 20], al[p + 21], al[p + 22], al[p + 23],
                ]) & 0x0000_FFFF_FFFF_FFFF;
                if rec_ref != 0 {
                    extra_refs.push((start_vcn, rec_ref));
                }
            }
            p += r_len;
        }
        extra_refs.sort_unstable_by_key(|&(vcn, _)| vcn);

        let mut ext_rec_buf = vec![0u8; (bytes_per_cluster as usize).max(record_size)];
        for (_, ext_rec_num) in extra_refs {
            if let Some(disk_off) = resolve_mft_record_offset(&extents, ext_rec_num, record_size, bytes_per_cluster) {
                let aligned_off = (disk_off / bytes_per_cluster) * bytes_per_cluster;
                let inner_off = (disk_off - aligned_off) as usize;
                if inner_off + record_size <= ext_rec_buf.len()
                    && read_exact_at(handle, aligned_off, &mut ext_rec_buf).is_ok()
                {
                    let slice = &mut ext_rec_buf[inner_off..inner_off + record_size];
                    if &slice[0..4] == b"FILE" && apply_usa_fixup(slice) {
                        let fa = u16::from_le_bytes([slice[20], slice[21]]) as usize;
                        let mut q = fa;
                        while q + 16 <= slice.len() {
                            let at = u32::from_le_bytes([slice[q], slice[q + 1], slice[q + 2], slice[q + 3]]);
                            if at == 0xFFFF_FFFF {
                                break;
                            }
                            let alen = u32::from_le_bytes([slice[q + 4], slice[q + 5], slice[q + 6], slice[q + 7]]) as usize;
                            if alen < 16 || q + alen > slice.len() {
                                break;
                            }
                            if at == 0x80 && slice[q + 8] != 0 && slice[q + 9] == 0 && q + 34 <= slice.len() {
                                let ro = u16::from_le_bytes([slice[q + 32], slice[q + 33]]) as usize;
                                if ro < alen {
                                    parse_data_runs(&slice[q + ro..q + alen], &mut extents);
                                }
                            }
                            q += alen;
                        }
                    }
                }
            }
        }
    }

    if extents.is_empty() {
        // Fallback single contiguous extent if data runs were absent
        let clusters = (mft_valid_len + bytes_per_cluster - 1) / bytes_per_cluster;
        return Err(format!("Не удалось прочитать data runs $MFT ({clusters} кластеров)"));
    }

    Ok(extents)
}

fn resolve_mft_record_offset(
    extents: &[MftExtent],
    rec_num: u64,
    record_size: usize,
    bytes_per_cluster: u64,
) -> Option<u64> {
    let mut byte_pos = rec_num.checked_mul(record_size as u64)?;
    for ext in extents {
        let len = ext.clusters.checked_mul(bytes_per_cluster)?;
        if byte_pos < len {
            if ext.is_sparse {
                return None;
            }
            return Some(ext.lcn.checked_mul(bytes_per_cluster)? + byte_pos);
        }
        byte_pos -= len;
    }
    None
}

fn parse_data_runs(buf: &[u8], out: &mut Vec<MftExtent>) {
    let mut pos = 0usize;
    let mut cur_lcn: i64 = 0;

    while pos < buf.len() {
        let header = buf[pos];
        if header == 0 {
            break;
        }
        pos += 1;
        let len_size = (header & 0x0F) as usize;
        let off_size = ((header >> 4) & 0x0F) as usize;
        if len_size == 0 || len_size > 8 || off_size > 8 || pos + len_size + off_size > buf.len() {
            break;
        }

        let mut run_len: u64 = 0;
        for i in 0..len_size {
            run_len |= (buf[pos + i] as u64) << (i * 8);
        }
        pos += len_size;

        if off_size == 0 {
            out.push(MftExtent {
                lcn: 0,
                clusters: run_len,
                is_sparse: true,
            });
        } else {
            let mut delta: i64 = 0;
            for i in 0..off_size {
                delta |= (buf[pos + i] as i64) << (i * 8);
            }
            // Sign-extend if highest bit of last byte is set
            if (buf[pos + off_size - 1] & 0x80) != 0 && off_size < 8 {
                delta |= !0i64 << (off_size * 8);
            }
            pos += off_size;
            cur_lcn = cur_lcn.wrapping_add(delta);
            if cur_lcn >= 0 {
                out.push(MftExtent {
                    lcn: cur_lcn as u64,
                    clusters: run_len,
                    is_sparse: false,
                });
            }
        }
    }
}

fn read_exact_at(handle: HANDLE, offset: u64, buf: &mut [u8]) -> Result<(), String> {
    let read = read_chunk_at(handle, offset, buf)?;
    if read < buf.len() {
        Err(format!("Неполное чтение тома: {read} из {} байт", buf.len()))
    } else {
        Ok(())
    }
}

fn read_chunk_at(handle: HANDLE, offset: u64, buf: &mut [u8]) -> Result<usize, String> {
    unsafe {
        let mut new_pos: i64 = 0;
        if SetFilePointerEx(handle, offset as i64, &mut new_pos, FILE_BEGIN) == 0 {
            let err = GetLastError();
            return Err(format!("Ошибка SetFilePointerEx (код {err})"));
        }
        let mut total_read = 0usize;
        while total_read < buf.len() {
            let mut n_read: u32 = 0;
            let remaining = (buf.len() - total_read).min(u32::MAX as usize) as u32;
            let ok = ReadFile(
                handle,
                buf.as_mut_ptr().add(total_read),
                remaining,
                &mut n_read,
                std::ptr::null_mut(),
            );
            if ok == 0 {
                if total_read > 0 {
                    break;
                }
                let err = GetLastError();
                return Err(format!("Ошибка ReadFile на томе (код {err})"));
            }
            if n_read == 0 {
                break;
            }
            total_read += n_read as usize;
        }
        Ok(total_read)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ntfs_data_runs_including_negative_deltas_and_sparse() {
        // Run 1: header 0x21 (len=1B, off=2B): 16 clusters at LCN +0x0100 (256)
        // Run 2: header 0x11 (len=1B, off=1B): 8 clusters at delta -10 (0xF6 signed -> LCN 246)
        // Run 3: header 0x01 (len=1B, off=0B): 4 sparse clusters
        // End: 0x00
        let raw = [0x21, 0x10, 0x00, 0x01, 0x11, 0x08, 0xF6, 0x01, 0x04, 0x00];
        let mut extents = Vec::new();
        parse_data_runs(&raw, &mut extents);

        assert_eq!(extents.len(), 3);
        assert_eq!((extents[0].lcn, extents[0].clusters, extents[0].is_sparse), (256, 16, false));
        assert_eq!((extents[1].lcn, extents[1].clusters, extents[1].is_sparse), (246, 8, false));
        assert_eq!((extents[2].clusters, extents[2].is_sparse), (4, true));
    }

    #[test]
    fn applies_ntfs_usa_fixup_correctly() {
        let mut rec = vec![0u8; 1024];
        rec[0..4].copy_from_slice(b"FILE");
        // USA at offset 48, count = 3 (USN + 2 sectors of 512B)
        rec[4..6].copy_from_slice(&48u16.to_le_bytes());
        rec[6..8].copy_from_slice(&3u16.to_le_bytes());
        // USN = 0x1234
        rec[48..50].copy_from_slice(&0x1234u16.to_le_bytes());
        // Saved original bytes for sector 1 & sector 2
        rec[50..52].copy_from_slice(&[0xAA, 0xBB]);
        rec[52..54].copy_from_slice(&[0xCC, 0xDD]);
        // Sector ends hold USN before fixup
        rec[510..512].copy_from_slice(&0x1234u16.to_le_bytes());
        rec[1022..1024].copy_from_slice(&0x1234u16.to_le_bytes());

        assert!(apply_usa_fixup(&mut rec));
        assert_eq!(&rec[510..512], &[0xAA, 0xBB]);
        assert_eq!(&rec[1022..1024], &[0xCC, 0xDD]);
    }
}
