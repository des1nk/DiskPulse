use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_deque::{Injector, Steal, Stealer, Worker};
use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ACCESS_DENIED, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileExW, FindNextFileW, FindExInfoBasic, FindExSearchNameMatch,
    GetCompressedFileSizeW, FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_DIRECTORY,
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_ATTRIBUTE_SPARSE_FILE,
    FIND_FIRST_EX_LARGE_FETCH, INVALID_FILE_SIZE, WIN32_FIND_DATAW,
};

use crate::model::{DiskTree, FileCategory, SizeMetric, FLAG_ACCESS_DENIED, FLAG_IS_DIR, NONE};
use super::live::LivePreview;
use super::remote::{get_cluster_size, get_disk_space};
use super::shell::to_wide_null;
use super::ScanProgress;

// OneDrive / Cloud Files On-Demand placeholder attribute (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`)
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;

struct DirTask {
    node_id: u32,
    path: String,
}

struct PendingEntry {
    name: String,
    size: u64,
    allocated: u64,
    is_dir: bool,
    recurse: bool,
}

/// Ultra-fast parallel Win32 `FindFirstFileExW` directory scanner with live streaming tile preview.
/// Works seamlessly on local drives, local folders, FAT32/exFAT/ReFS, and Remote Domain SMB shares (`\\HOST\C$`).
pub fn scan_win32_parallel(
    root_path: &str,
    is_remote: bool,
    sort_metric: SizeMetric,
    progress: &ScanProgress,
    cancel: &AtomicBool,
) -> Result<DiskTree, String> {
    let start = Instant::now();
    let clean_root = normalize_root_path(root_path);

    // Verify root is accessible before spawning workers
    let probe_pattern = make_search_pattern(&clean_root);
    let probe_wide = to_wide_null(&probe_pattern);
    let mut probe_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let probe_handle = unsafe {
        FindFirstFileExW(
            probe_wide.as_ptr(),
            FindExInfoBasic,
            (&mut probe_data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if probe_handle == INVALID_HANDLE_VALUE {
        let err = unsafe { GetLastError() };
        return Err(super::remote::format_win32_error(err, &clean_root));
    }
    unsafe {
        FindClose(probe_handle);
    }

    let disk_space = get_disk_space(&clean_root);
    let cluster_size = get_cluster_size(&clean_root);

    let engine_label = if is_remote {
        "SMB Parallel (Win32 LargeFetch)"
    } else {
        "Win32 Parallel (LargeFetch)"
    };
    progress.set_phase(if is_remote {
        "Сканирование удалённого ПК по сети (SMB)..."
    } else {
        "Параллельное сканирование файлов..."
    });

    let mut tree = DiskTree::new(clean_root.clone(), if is_remote { 65_536 } else { 131_072 });
    if let Some((total, free)) = disk_space {
        tree.volume_total_bytes = Some(total);
        tree.volume_free_bytes = Some(free);
    }
    tree.engine_name = engine_label.to_owned();

    let tree_mutex = Arc::new(Mutex::new(Some(tree)));
    let live_preview = Arc::new(LivePreview::new(Arc::clone(&tree_mutex), engine_label));
    progress.attach_live_preview(Arc::clone(&live_preview));

    let injector = Arc::new(Injector::<DirTask>::new());
    let pending = Arc::new(AtomicUsize::new(1));
    let denied_counter = Arc::new(AtomicU64::new(0));

    injector.push(DirTask {
        node_id: 0,
        path: clean_root.clone(),
    });

    let cpu_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8);
    // Remote SMB benefits from higher pipelining concurrency to mask LAN RTT; local SSD peaks around 8-16 workers.
    let worker_count = if is_remote {
        cpu_threads.clamp(12, 24)
    } else {
        cpu_threads.clamp(4, 16)
    };

    let mut local_workers = Vec::with_capacity(worker_count);
    let mut stealers_vec = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let w = Worker::<DirTask>::new_lifo();
        stealers_vec.push(w.stealer());
        local_workers.push(w);
    }
    let stealers = Arc::new(stealers_vec);

    let est_used_bytes = disk_space
        .map(|(t, f)| t.saturating_sub(f))
        .unwrap_or(0);

    std::thread::scope(|scope| {
        for (worker_idx, local_q) in local_workers.into_iter().enumerate() {
            let injector = Arc::clone(&injector);
            let stealers = Arc::clone(&stealers);
            let pending = Arc::clone(&pending);
            let tree_mutex = Arc::clone(&tree_mutex);
            let denied_counter = Arc::clone(&denied_counter);
            let live_preview = Arc::clone(&live_preview);

            scope.spawn(move || {
                let mut batch: Vec<PendingEntry> = Vec::with_capacity(128);
                let mut child_tasks: Vec<DirTask> = Vec::with_capacity(32);
                let mut find_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
                let mut idle_spins: u32 = 0;

                loop {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }

                    let task = pop_task(&local_q, &injector, &stealers, worker_idx);
                    let Some(task) = task else {
                        if pending.load(Ordering::Acquire) == 0 {
                            break;
                        }
                        idle_spins += 1;
                        if idle_spins < 16 {
                            std::thread::yield_now();
                        } else {
                            std::thread::sleep(Duration::from_micros(250));
                        }
                        continue;
                    };
                    idle_spins = 0;

                    if worker_idx == 0 {
                        progress.set_current_path(&task.path);
                    }

                    batch.clear();
                    let pattern = make_search_pattern(&task.path);
                    let wide_pattern = to_wide_null(&pattern);

                    let handle = unsafe {
                        FindFirstFileExW(
                            wide_pattern.as_ptr(),
                            FindExInfoBasic,
                            (&mut find_data as *mut WIN32_FIND_DATAW).cast(),
                            FindExSearchNameMatch,
                            std::ptr::null(),
                            FIND_FIRST_EX_LARGE_FETCH,
                        )
                    };

                    if handle == INVALID_HANDLE_VALUE {
                        let err = unsafe { GetLastError() };
                        if err == ERROR_ACCESS_DENIED {
                            denied_counter.fetch_add(1, Ordering::Relaxed);
                            let mut opt_guard = tree_mutex.lock();
                            if let Some(ref mut guard) = *opt_guard {
                                guard.access_denied_count += 1;
                                if (task.node_id as usize) < guard.nodes.len() {
                                    guard.nodes[task.node_id as usize].flags |= FLAG_ACCESS_DENIED;
                                }
                            }
                        }
                        pending.fetch_sub(1, Ordering::Release);
                        continue;
                    }

                    let mut local_files: u64 = 0;
                    let mut local_dirs: u64 = 0;
                    let mut local_bytes: u64 = 0;
                    let mut local_alloc: u64 = 0;

                    loop {
                        if cancel.load(Ordering::Relaxed) {
                            break;
                        }
                        let name_len = find_data
                            .cFileName
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(find_data.cFileName.len());
                        let name_slice = &find_data.cFileName[..name_len];

                        // Fast UTF-16 check to skip `.` and `..` without allocating String
                        let is_dot = (name_len == 1 && name_slice[0] == b'.' as u16)
                            || (name_len == 2
                                && name_slice[0] == b'.' as u16
                                && name_slice[1] == b'.' as u16);

                        if !is_dot && name_len > 0 {
                            let attrs = find_data.dwFileAttributes;
                            let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
                            let is_reparse = (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0;
                            let name = OsString::from_wide(name_slice)
                                .to_string_lossy()
                                .into_owned();

                            if is_dir {
                                local_dirs += 1;
                                batch.push(PendingEntry {
                                    name,
                                    size: 0,
                                    allocated: 0,
                                    is_dir: true,
                                    recurse: !is_reparse,
                                });
                            } else {
                                let size = ((find_data.nFileSizeHigh as u64) << 32)
                                    | (find_data.nFileSizeLow as u64);
                                let allocated = compute_allocated_size(
                                    size,
                                    attrs,
                                    cluster_size,
                                    is_remote,
                                    &task.path,
                                    &name,
                                );
                                local_files += 1;
                                local_bytes = local_bytes.saturating_add(size);
                                local_alloc = local_alloc.saturating_add(allocated);
                                batch.push(PendingEntry {
                                    name,
                                    size,
                                    allocated,
                                    is_dir: false,
                                    recurse: false,
                                });
                            }
                        }

                        let has_next = unsafe { FindNextFileW(handle, &mut find_data) };
                        if has_next == 0 {
                            break;
                        }
                    }

                    unsafe {
                        FindClose(handle);
                    }

                    // Commit the entire directory batch under one short mutex acquisition and bubble
                    // live totals up the ancestor chain (~30ns) so EVERY folder at ANY depth can be
                    // drilled into live with full accuracy!
                    child_tasks.clear();
                    if !batch.is_empty() && !cancel.load(Ordering::Relaxed) {
                        {
                            let mut opt_guard = tree_mutex.lock();
                            if let Some(ref mut guard) = *opt_guard {
                                for entry in batch.drain(..) {
                                    let flags = if entry.is_dir { FLAG_IS_DIR } else { 0 };
                                    let child_id = guard.add_child(
                                        task.node_id,
                                        &entry.name,
                                        entry.size,
                                        entry.allocated,
                                        flags,
                                    );
                                    if !entry.is_dir {
                                        let cat_idx = (guard.nodes[child_id as usize].category
                                            as usize)
                                            .min(FileCategory::COUNT - 1);
                                        guard.category_stats[cat_idx].size = guard.category_stats
                                            [cat_idx]
                                            .size
                                            .saturating_add(entry.size);
                                        guard.category_stats[cat_idx].allocated = guard
                                            .category_stats[cat_idx]
                                            .allocated
                                            .saturating_add(entry.allocated);
                                        guard.category_stats[cat_idx].count += 1;
                                    }
                                    if entry.is_dir && entry.recurse {
                                        let mut sub_path = String::with_capacity(
                                            task.path.len() + 1 + entry.name.len(),
                                        );
                                        sub_path.push_str(&task.path);
                                        if !sub_path.ends_with('\\') {
                                            sub_path.push('\\');
                                        }
                                        sub_path.push_str(&entry.name);
                                        child_tasks.push(DirTask {
                                            node_id: child_id,
                                            path: sub_path,
                                        });
                                    }
                                }

                                if local_bytes > 0
                                    || local_alloc > 0
                                    || local_files > 0
                                    || local_dirs > 0
                                {
                                    let mut cur = task.node_id;
                                    let mut hops = 0u32;
                                    while cur != NONE
                                        && (cur as usize) < guard.nodes.len()
                                        && hops < 256
                                    {
                                        let n = &mut guard.nodes[cur as usize];
                                        n.size = n.size.saturating_add(local_bytes);
                                        n.allocated = n.allocated.saturating_add(local_alloc);
                                        n.file_count =
                                            n.file_count.saturating_add(local_files as u32);
                                        n.dir_count = n.dir_count.saturating_add(local_dirs as u32);
                                        cur = n.parent;
                                        hops += 1;
                                    }
                                }
                            }
                        }
                        live_preview.mark_dirty();
                    }

                    // Enqueue child directories BEFORE decrementing pending!
                    if !child_tasks.is_empty() {
                        pending.fetch_add(child_tasks.len(), Ordering::AcqRel);
                        for (idx, ct) in child_tasks.drain(..).enumerate() {
                            // Push first few to global injector when shallow to immediately feed all workers
                            if idx < 2 && local_q.len() > 4 {
                                injector.push(ct);
                            } else {
                                local_q.push(ct);
                            }
                        }
                    }

                    if local_files > 0 {
                        progress.files.fetch_add(local_files, Ordering::Relaxed);
                    }
                    if local_dirs > 0 {
                        progress.dirs.fetch_add(local_dirs, Ordering::Relaxed);
                    }
                    if local_bytes > 0 {
                        let total_b =
                            progress.bytes.fetch_add(local_bytes, Ordering::Relaxed) + local_bytes;
                        if est_used_bytes > 0 {
                            let pct = ((total_b as f64 / est_used_bytes as f64) * 92.0).min(92.0);
                            progress
                                .progress_bp
                                .store((pct * 100.0) as u32, Ordering::Relaxed);
                        }
                    }

                    pending.fetch_sub(1, Ordering::Release);
                }
            });
        }
    });

    if cancel.load(Ordering::Relaxed) {
        progress.detach_live_preview();
        return Err("Сканирование отменено".to_owned());
    }

    progress.detach_live_preview();
    let mut tree = tree_mutex
        .lock()
        .take()
        .ok_or_else(|| "Внутренняя ошибка сборки дерева".to_owned())?;
    tree.access_denied_count = denied_counter.load(Ordering::Relaxed);

    progress.set_phase("Агрегация размеров и сортировка...");
    progress.progress_bp.store(9500, Ordering::Relaxed);
    tree.finalize(sort_metric);
    tree.scan_duration_secs = start.elapsed().as_secs_f64();
    progress.progress_bp.store(10000, Ordering::Relaxed);

    Ok(tree)
}

fn pop_task<T>(
    local: &Worker<T>,
    global: &Injector<T>,
    stealers: &[Stealer<T>],
    worker_idx: usize,
) -> Option<T> {
    if let Some(t) = local.pop() {
        return Some(t);
    }
    loop {
        match global.steal_batch_and_pop(local) {
            Steal::Success(t) => return Some(t),
            Steal::Empty => break,
            Steal::Retry => continue,
        }
    }
    let n = stealers.len();
    for offset in 1..n {
        let victim = &stealers[(worker_idx + offset) % n];
        loop {
            match victim.steal_batch_and_pop(local) {
                Steal::Success(t) => return Some(t),
                Steal::Empty => break,
                Steal::Retry => continue,
            }
        }
    }
    None
}

#[inline]
fn compute_allocated_size(
    logical_size: u64,
    attrs: u32,
    cluster_size: u64,
    is_remote: bool,
    dir_path: &str,
    file_name: &str,
) -> u64 {
    if logical_size == 0 {
        return 0;
    }
    // Cloud-only placeholder (OneDrive Files On-Demand) uses ~0 bytes locally
    if (attrs & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN)) != 0 {
        return 0;
    }
    // Sparse or NTFS-compressed file on local disk (>= 64 KB to avoid syscall overhead on tiny WinSxS files)
    if !is_remote
        && logical_size >= 64 * 1024
        && (attrs & (FILE_ATTRIBUTE_SPARSE_FILE | FILE_ATTRIBUTE_COMPRESSED)) != 0
    {
        let mut full = String::with_capacity(dir_path.len() + 1 + file_name.len() + 4);
        if !dir_path.starts_with(r"\\?\") {
            full.push_str(r"\\?\");
        }
        full.push_str(dir_path);
        if !full.ends_with('\\') {
            full.push('\\');
        }
        full.push_str(file_name);
        let wide = to_wide_null(&full);
        let mut high: u32 = 0;
        let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
        if low != INVALID_FILE_SIZE || unsafe { GetLastError() } == 0 {
            return ((high as u64) << 32) | (low as u64);
        }
    }
    // Fast cluster rounding (zero extra syscalls!)
    let mask = cluster_size - 1;
    if (cluster_size & mask) == 0 {
        (logical_size + mask) & !mask
    } else {
        ((logical_size + cluster_size - 1) / cluster_size) * cluster_size
    }
}

fn normalize_root_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.len() == 2 && trimmed.ends_with(':') {
        format!("{trimmed}\\")
    } else if trimmed.len() == 3 && trimmed.as_bytes()[1] == b':' && trimmed.ends_with('\\') {
        trimmed.to_owned()
    } else {
        trimmed.trim_end_matches('\\').to_owned()
    }
}

/// Convert a local or UNC directory path to a long-path wildcard search pattern (`\\?\...` or `\\?\UNC\...`).
fn make_search_pattern(dir: &str) -> String {
    let clean = dir.trim_end_matches('\\');
    if clean.starts_with(r"\\?\") {
        format!(r"{clean}\*")
    } else if let Some(unc_rest) = clean.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{unc_rest}\*")
    } else {
        format!(r"\\?\{clean}\*")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parallel_win32_scan_on_real_directory() {
        let manifest_dir = env!("CARGO_MANIFEST_DIR");
        let progress = ScanProgress::new();
        let cancel = AtomicBool::new(false);
        let tree = scan_win32_parallel(manifest_dir, false, SizeMetric::Logical, &progress, &cancel)
            .expect("scan project directory");
        assert!(tree.nodes[0].file_count >= 10);
        assert!(tree.nodes[0].dir_count >= 3);
        assert!(tree.nodes[0].size > 10_000);
        assert!(tree.nodes[0].allocated >= tree.nodes[0].size);
        // Verify we found Cargo.toml right under root
        let found_cargo = tree
            .children(0)
            .any(|cid| tree.node_name(cid).eq_ignore_ascii_case("Cargo.toml"));
        assert!(found_cargo);
    }
}
