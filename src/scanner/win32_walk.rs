use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_deque::{Injector, Steal, Stealer, Worker};
use parking_lot::Mutex;
use windows_sys::Win32::Foundation::{
    GetLastError, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileExW, FindNextFileW, FindExInfoBasic, FindExInfoStandard,
    FindExSearchNameMatch, GetCompressedFileSizeW, FILE_ATTRIBUTE_COMPRESSED,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_SPARSE_FILE, FIND_FIRST_EX_LARGE_FETCH, INVALID_FILE_SIZE, WIN32_FIND_DATAW,
};

use crate::model::{
    DiskTree, FileCategory, SizeMetric, FLAG_ACCESS_DENIED, FLAG_IS_DIR, FLAG_SKIPPED_FAST, NONE,
};
use super::live::LivePreview;
use super::remote::{get_cluster_size, get_disk_space};
use super::shell::to_wide_null;
use super::ScanProgress;

// OneDrive / Cloud Files On-Demand placeholder attribute (`FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS`)
const FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;
const FILE_ATTRIBUTE_RECALL_ON_OPEN: u32 = 0x0004_0000;

/// 3-tier work priority for blazing-fast primary disk visibility over slow SMB / HDD links:
/// - `High` (Tier 0, FIFO BFS): root, shallow folders (`depth <= 2`), and high-value user/data trees
/// - `Normal` (Tier 1, work-stealing): standard application & system directories (`depth 3..=7`)
/// - `Deferred` (Tier 2, drained last): notorious 10K+ tiny-file tarpits (`WinSxS`, `DriverStore`,
///   `servicing`, `node_modules`, `.git`, browser caches) & very deep subtrees (`depth >= 8`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TaskTier {
    High,
    Normal,
    Deferred,
}

struct DirTask {
    node_id: u32,
    depth: u8,
    tier: TaskTier,
    in_user_data: bool,
    path: String,
}

struct PendingEntry {
    name: String,
    size: u64,
    allocated: u64,
    is_dir: bool,
    recurse: bool,
    skipped_fast: bool,
    child_tier: TaskTier,
    child_in_user_data: bool,
}

/// Ultra-fast parallel Win32 `FindFirstFileExW` directory scanner with 3-tier priority scheduling
/// and live streaming tile preview.
///
/// Works seamlessly on local drives, local folders, FAT32/exFAT/ReFS, and Remote Domain SMB shares
/// (`\\HOST\C$`), piping 28-40 concurrent SMB2 directory queries in flight and prioritizing large
/// user/application folders before micro-file system caches (`WinSxS`, `node_modules`, etc.).
pub fn scan_win32_parallel(
    root_path: &str,
    is_remote: bool,
    fast_mode: bool,
    sort_metric: SizeMetric,
    progress: &ScanProgress,
    cancel: &AtomicBool,
) -> Result<DiskTree, String> {
    let start = Instant::now();
    let clean_root = normalize_root_path(root_path);

    // Probe root accessibility & negotiate best FindFirstFileExW info level (handles legacy NAS/Samba too!)
    let probe_pattern = make_search_pattern(&clean_root);
    let probe_wide = to_wide_null(&probe_pattern);
    let mut probe_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };
    let (use_basic_large, probe_handle) = unsafe {
        let h = FindFirstFileExW(
            probe_wide.as_ptr(),
            FindExInfoBasic,
            (&mut probe_data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            std::ptr::null(),
            FIND_FIRST_EX_LARGE_FETCH,
        );
        if h == INVALID_HANDLE_VALUE && GetLastError() == ERROR_INVALID_PARAMETER {
            let h_std = FindFirstFileExW(
                probe_wide.as_ptr(),
                FindExInfoStandard,
                (&mut probe_data as *mut WIN32_FIND_DATAW).cast(),
                FindExSearchNameMatch,
                std::ptr::null(),
                0,
            );
            (false, h_std)
        } else {
            (true, h)
        }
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

    let engine_label = match (is_remote, fast_mode) {
        (true, true) => "SMB Fast Overview (32x Pipeline)",
        (true, false) => "SMB Priority Parallel (32x Pipeline)",
        (false, _) => "Win32 Parallel (LargeFetch)",
    };
    progress.set_phase(if is_remote && fast_mode {
        "Быстрый обзор удалённого ПК (SMB)..."
    } else if is_remote {
        "Приоритетное сканирование удалённого ПК (SMB)..."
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

    let tier0_injector = Arc::new(Injector::<DirTask>::new());
    let tier1_injector = Arc::new(Injector::<DirTask>::new());
    let tier2_injector = Arc::new(Injector::<DirTask>::new());
    let pending = Arc::new(AtomicUsize::new(1));
    let denied_counter = Arc::new(AtomicU64::new(0));
    let skipped_counter = Arc::new(AtomicU64::new(0));

    progress.tier01_pending.store(1, Ordering::Release);
    progress.tier2_pending.store(0, Ordering::Release);

    tier0_injector.push(DirTask {
        node_id: 0,
        depth: 0,
        tier: TaskTier::High,
        in_user_data: false,
        path: clean_root.clone(),
    });

    let cpu_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(8);
    // Remote SMB threads spend ~98% of time waiting on LAN RTT + remote disk seeks:
    // 28-40 concurrent threads saturate the SMB2 credit window cleanly with < 2% local CPU!
    let worker_count = if is_remote {
        cpu_threads.saturating_mul(4).clamp(28, 40)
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
            let tier0_injector = Arc::clone(&tier0_injector);
            let tier1_injector = Arc::clone(&tier1_injector);
            let tier2_injector = Arc::clone(&tier2_injector);
            let stealers = Arc::clone(&stealers);
            let pending = Arc::clone(&pending);
            let tree_mutex = Arc::clone(&tree_mutex);
            let denied_counter = Arc::clone(&denied_counter);
            let skipped_counter = Arc::clone(&skipped_counter);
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

                    // On remote SMB, strictly finish all Tier 0 & Tier 1 primary folders BEFORE
                    // touching Tier 2 micro-file tarpits (`WinSxS`, `node_modules`, caches) so
                    // 85-95% of real disk GBs appear in the first seconds instead of minutes!
                    let allow_tier2 =
                        !is_remote || progress.tier01_pending.load(Ordering::Acquire) == 0;

                    let task = pop_task_prioritized(
                        &local_q,
                        &tier0_injector,
                        &tier1_injector,
                        &tier2_injector,
                        &stealers,
                        worker_idx,
                        allow_tier2,
                    );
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

                    progress.maybe_set_current_path(&task.path);

                    batch.clear();
                    let pattern = make_search_pattern(&task.path);
                    let wide_pattern = to_wide_null(&pattern);

                    let handle = unsafe {
                        if use_basic_large {
                            FindFirstFileExW(
                                wide_pattern.as_ptr(),
                                FindExInfoBasic,
                                (&mut find_data as *mut WIN32_FIND_DATAW).cast(),
                                FindExSearchNameMatch,
                                std::ptr::null(),
                                FIND_FIRST_EX_LARGE_FETCH,
                            )
                        } else {
                            FindFirstFileExW(
                                wide_pattern.as_ptr(),
                                FindExInfoStandard,
                                (&mut find_data as *mut WIN32_FIND_DATAW).cast(),
                                FindExSearchNameMatch,
                                std::ptr::null(),
                                0,
                            )
                        }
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
                        finish_task_counters(task.tier, &pending, progress);
                        continue;
                    }

                    let mut local_files: u64 = 0;
                    let mut local_dirs: u64 = 0;
                    let mut local_bytes: u64 = 0;
                    let mut local_alloc: u64 = 0;
                    let next_depth = task.depth.saturating_add(1);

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
                                let (child_tier, child_in_user_data) = classify_child_dir(
                                    &name,
                                    next_depth,
                                    task.tier,
                                    task.in_user_data,
                                );
                                let skipped_fast =
                                    fast_mode && !is_reparse && is_deferred_tarpit_dir(&name);
                                let recurse = !is_reparse && !skipped_fast;
                                batch.push(PendingEntry {
                                    name,
                                    size: 0,
                                    allocated: 0,
                                    is_dir: true,
                                    recurse,
                                    skipped_fast,
                                    child_tier,
                                    child_in_user_data,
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
                                    skipped_fast: false,
                                    child_tier: TaskTier::Normal,
                                    child_in_user_data: false,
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
                    let mut local_skipped: u64 = 0;
                    if !batch.is_empty() && !cancel.load(Ordering::Relaxed) {
                        {
                            let mut opt_guard = tree_mutex.lock();
                            if let Some(ref mut guard) = *opt_guard {
                                for entry in batch.drain(..) {
                                    let mut flags = if entry.is_dir { FLAG_IS_DIR } else { 0 };
                                    if entry.skipped_fast {
                                        flags |= FLAG_SKIPPED_FAST;
                                        local_skipped += 1;
                                    }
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
                                            depth: next_depth,
                                            tier: entry.child_tier,
                                            in_user_data: entry.child_in_user_data,
                                            path: sub_path,
                                        });
                                    }
                                }

                                if local_skipped > 0 {
                                    guard.skipped_fast_count += local_skipped;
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

                    if local_skipped > 0 {
                        skipped_counter.fetch_add(local_skipped, Ordering::Relaxed);
                    }

                    // Enqueue child directories BEFORE decrementing parent counters!
                    if !child_tasks.is_empty() && !cancel.load(Ordering::Relaxed) {
                        let mut add_01 = 0usize;
                        let mut add_2 = 0usize;
                        for ct in &child_tasks {
                            if ct.tier == TaskTier::Deferred {
                                add_2 += 1;
                            } else {
                                add_01 += 1;
                            }
                        }
                        pending.fetch_add(child_tasks.len(), Ordering::AcqRel);
                        if add_01 > 0 {
                            progress.tier01_pending.fetch_add(add_01, Ordering::AcqRel);
                        }
                        if add_2 > 0 {
                            progress.tier2_pending.fetch_add(add_2, Ordering::AcqRel);
                        }

                        for (idx, ct) in child_tasks.drain(..).enumerate() {
                            match ct.tier {
                                TaskTier::High => {
                                    // True FIFO breadth-first global queue -> ALL 32 workers light up immediately!
                                    tier0_injector.push(ct);
                                }
                                TaskTier::Normal => {
                                    // Share shallow/parallel branches globally so no worker ever starves!
                                    if ct.depth <= 4 || (idx & 1 == 0 && local_q.len() >= 2) {
                                        tier1_injector.push(ct);
                                    } else {
                                        local_q.push(ct);
                                    }
                                }
                                TaskTier::Deferred => {
                                    // Deferred micro-file tarpits wait in Tier 2 until primary folders finish
                                    tier2_injector.push(ct);
                                }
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

                    finish_task_counters(task.tier, &pending, progress);
                }
            });
        }
    });

    let was_cancelled = cancel.load(Ordering::Relaxed);
    progress.detach_live_preview();

    let mut tree = tree_mutex
        .lock()
        .take()
        .ok_or_else(|| "Внутренняя ошибка сборки дерева".to_owned())?;
    tree.access_denied_count = denied_counter.load(Ordering::Relaxed);
    tree.skipped_fast_count = skipped_counter.load(Ordering::Relaxed);

    if was_cancelled {
        if tree.nodes.len() <= 1 {
            return Err("Сканирование отменено".to_owned());
        }
        tree.engine_name = format!("{engine_label} (остановлено)");
    }

    progress.set_phase("Агрегация размеров и сортировка...");
    progress.progress_bp.store(9500, Ordering::Relaxed);
    tree.finalize(sort_metric);
    tree.scan_duration_secs = start.elapsed().as_secs_f64();
    progress.progress_bp.store(10000, Ordering::Relaxed);

    Ok(tree)
}

#[inline]
fn finish_task_counters(tier: TaskTier, pending: &AtomicUsize, progress: &ScanProgress) {
    if tier == TaskTier::Deferred {
        progress.tier2_pending.fetch_sub(1, Ordering::Release);
    } else {
        progress.tier01_pending.fetch_sub(1, Ordering::Release);
    }
    pending.fetch_sub(1, Ordering::Release);
}

/// Classify a newly discovered child directory into High (Tier 0), Normal (Tier 1), or Deferred (Tier 2).
#[inline]
fn classify_child_dir(
    name: &str,
    depth: u8,
    parent_tier: TaskTier,
    parent_in_user_data: bool,
) -> (TaskTier, bool) {
    // Once inside a deferred tarpit, every descendant stays deferred so it never steals Tier 0/1 bandwidth!
    if parent_tier == TaskTier::Deferred {
        return (TaskTier::Deferred, false);
    }
    if is_deferred_tarpit_dir(name) || depth >= 8 {
        return (TaskTier::Deferred, false);
    }
    let is_user_data = parent_in_user_data || is_high_value_dir(name);
    if depth <= 2 || (is_user_data && depth <= 4) {
        (TaskTier::High, is_user_data)
    } else {
        (TaskTier::Normal, is_user_data)
    }
}

/// High-value user & application directories where the majority of disk gigabytes live.
#[inline]
fn is_high_value_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("Users")
        || name.eq_ignore_ascii_case("Program Files")
        || name.eq_ignore_ascii_case("Program Files (x86)")
        || name.eq_ignore_ascii_case("ProgramData")
        || name.eq_ignore_ascii_case("Desktop")
        || name.eq_ignore_ascii_case("Downloads")
        || name.eq_ignore_ascii_case("Documents")
        || name.eq_ignore_ascii_case("Videos")
        || name.eq_ignore_ascii_case("Pictures")
        || name.eq_ignore_ascii_case("Music")
        || name.eq_ignore_ascii_case("Games")
        || name.eq_ignore_ascii_case("Steam")
        || name.eq_ignore_ascii_case("SteamLibrary")
        || name.eq_ignore_ascii_case("VirtualMachines")
        || name.eq_ignore_ascii_case("VMs")
        || name.eq_ignore_ascii_case("Backups")
        || name.eq_ignore_ascii_case("Backup")
        || name.eq_ignore_ascii_case("Docker")
        || name.eq_ignore_ascii_case("Hyper-V")
        || name.eq_ignore_ascii_case("Projects")
        || name.eq_ignore_ascii_case("Data")
        || name.eq_ignore_ascii_case("OneDrive")
}

/// Notorious micro-file / 10K-subdirectory tarpits that dominate SMB latency while holding mostly tiny files.
#[inline]
fn is_deferred_tarpit_dir(name: &str) -> bool {
    name.eq_ignore_ascii_case("WinSxS")
        || name.eq_ignore_ascii_case("servicing")
        || name.eq_ignore_ascii_case("DriverStore")
        || name.eq_ignore_ascii_case("FileRepository")
        || name.eq_ignore_ascii_case("assembly")
        || name.eq_ignore_ascii_case("Microsoft.NET")
        || name.eq_ignore_ascii_case("WinMetadata")
        || name.eq_ignore_ascii_case("catroot")
        || name.eq_ignore_ascii_case("catroot2")
        || name.eq_ignore_ascii_case("CbsTemp")
        || name.eq_ignore_ascii_case("Package Cache")
        || name.eq_ignore_ascii_case("SystemApps")
        || name.eq_ignore_ascii_case("WindowsApps")
        || name.eq_ignore_ascii_case("node_modules")
        || name.eq_ignore_ascii_case(".git")
        || name.eq_ignore_ascii_case(".svn")
        || name.eq_ignore_ascii_case(".hg")
        || name.eq_ignore_ascii_case("__pycache__")
        || name.eq_ignore_ascii_case("site-packages")
        || name.eq_ignore_ascii_case(".venv")
        || name.eq_ignore_ascii_case("venv")
        || name.eq_ignore_ascii_case(".npm")
        || name.eq_ignore_ascii_case(".pnpm-store")
        || name.eq_ignore_ascii_case(".yarn")
        || name.eq_ignore_ascii_case(".cargo")
        || name.eq_ignore_ascii_case(".rustup")
        || name.eq_ignore_ascii_case(".nuget")
        || name.eq_ignore_ascii_case(".gradle")
        || name.eq_ignore_ascii_case(".m2")
        || name.eq_ignore_ascii_case("bower_components")
        || name.eq_ignore_ascii_case("Cache")
        || name.eq_ignore_ascii_case("Code Cache")
        || name.eq_ignore_ascii_case("GPUCache")
        || name.eq_ignore_ascii_case("Cache_Data")
        || name.eq_ignore_ascii_case("DawnCache")
        || name.eq_ignore_ascii_case("DawnGraphiteCache")
        || name.eq_ignore_ascii_case("DawnWebGPUCache")
        || name.eq_ignore_ascii_case("GrShaderCache")
        || name.eq_ignore_ascii_case("ShaderCache")
        || name.eq_ignore_ascii_case("Service Worker")
        || name.eq_ignore_ascii_case("IndexedDB")
        || name.eq_ignore_ascii_case("blob_storage")
        || name.eq_ignore_ascii_case("WebStorage")
        || name.eq_ignore_ascii_case("Session Storage")
        || name.eq_ignore_ascii_case("Local Storage")
        || name.eq_ignore_ascii_case("INetCache")
        || name.eq_ignore_ascii_case("ScriptCache")
}

fn pop_task_prioritized<T>(
    local: &Worker<T>,
    tier0: &Injector<T>,
    tier1: &Injector<T>,
    tier2: &Injector<T>,
    stealers: &[Stealer<T>],
    worker_idx: usize,
    allow_tier2: bool,
) -> Option<T> {
    // 1. Strict FIFO priority for Tier 0 (shallow BFS + high-value user/app folders)
    loop {
        match tier0.steal() {
            Steal::Success(t) => return Some(t),
            Steal::Empty => break,
            Steal::Retry => continue,
        }
    }
    // 2. Local worker LIFO queue (Tier 1)
    if let Some(t) = local.pop() {
        return Some(t);
    }
    // 3. Shared Tier 1 global injector
    loop {
        match tier1.steal_batch_and_pop(local) {
            Steal::Success(t) => return Some(t),
            Steal::Empty => break,
            Steal::Retry => continue,
        }
    }
    // 4. Steal Tier 1 work from peers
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
    // 5. Only drain Tier 2 deferred tarpits once Tier 0 & Tier 1 permit it
    if allow_tier2 {
        loop {
            match tier2.steal() {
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
    if (attrs
        & (FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
            | FILE_ATTRIBUTE_RECALL_ON_OPEN))
        != 0
    {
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
        let tree =
            scan_win32_parallel(manifest_dir, false, false, SizeMetric::Logical, &progress, &cancel)
                .expect("scan project directory");
        assert!(tree.nodes[0].file_count >= 10);
        assert!(tree.nodes[0].dir_count >= 3);
        assert!(tree.nodes[0].size > 10_000);
        assert!(tree.nodes[0].allocated >= tree.nodes[0].size);
        let found_cargo = tree
            .children(0)
            .any(|cid| tree.node_name(cid).eq_ignore_ascii_case("Cargo.toml"));
        assert!(found_cargo);
    }

    #[test]
    fn priority_classifier_defers_tarpits_and_promotes_user_data() {
        // Top-level Users -> High priority + user_data flag
        let (t_users, u_users) = classify_child_dir("Users", 1, TaskTier::High, false);
        assert_eq!(t_users, TaskTier::High);
        assert!(u_users);

        // Users\Alex\Downloads -> High priority even at depth 3
        let (t_dl, _) = classify_child_dir("Downloads", 3, TaskTier::High, true);
        assert_eq!(t_dl, TaskTier::High);

        // Windows\WinSxS -> Deferred even at depth 2, and children inherit Deferred!
        let (t_sxs, _) = classify_child_dir("WinSxS", 2, TaskTier::High, false);
        assert_eq!(t_sxs, TaskTier::Deferred);
        let (t_sxs_child, _) = classify_child_dir("Documents", 3, TaskTier::Deferred, false);
        assert_eq!(t_sxs_child, TaskTier::Deferred);

        // node_modules inside Users\Alex\Projects -> Deferred!
        let (t_nm, _) = classify_child_dir("node_modules", 4, TaskTier::High, true);
        assert_eq!(t_nm, TaskTier::Deferred);

        // Very deep folder (depth >= 8) -> Deferred
        let (t_deep, _) = classify_child_dir("Subfolder", 8, TaskTier::Normal, false);
        assert_eq!(t_deep, TaskTier::Deferred);
    }

    #[test]
    fn fast_mode_skips_tarpits_and_stop_returns_finalized_tree() {
        let base = std::env::temp_dir().join(format!(
            "diskpulse_test_fast_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&base);
        let docs = base.join("Users").join("Alice").join("Documents");
        let nm = base.join("Users").join("Alice").join("node_modules").join("pkg");
        let sxs = base.join("Windows").join("WinSxS").join("amd64_pkg");
        std::fs::create_dir_all(&docs).unwrap();
        std::fs::create_dir_all(&nm).unwrap();
        std::fs::create_dir_all(&sxs).unwrap();
        std::fs::write(docs.join("report.bin"), vec![1u8; 64 * 1024]).unwrap();
        std::fs::write(nm.join("tiny.js"), vec![2u8; 4096]).unwrap();
        std::fs::write(sxs.join("manifest.xml"), vec![3u8; 4096]).unwrap();

        let base_str = base.to_string_lossy().to_string();

        // 1. Full mode scans everything including WinSxS and node_modules
        let p_full = ScanProgress::new();
        let c_full = AtomicBool::new(false);
        let full_tree =
            scan_win32_parallel(&base_str, true, false, SizeMetric::Logical, &p_full, &c_full)
                .expect("full scan");
        assert_eq!(full_tree.skipped_fast_count, 0);
        assert_eq!(full_tree.nodes[0].file_count, 3);
        assert_eq!(full_tree.nodes[0].size, 64 * 1024 + 8192);

        // 2. Fast mode skips WinSxS and node_modules cleanly while keeping Users/Documents!
        let p_fast = ScanProgress::new();
        let c_fast = AtomicBool::new(false);
        let fast_tree =
            scan_win32_parallel(&base_str, true, true, SizeMetric::Logical, &p_fast, &c_fast)
                .expect("fast scan");
        assert_eq!(fast_tree.skipped_fast_count, 2);
        assert_eq!(fast_tree.nodes[0].file_count, 1);
        assert_eq!(fast_tree.nodes[0].size, 64 * 1024);
        let skipped_nodes = fast_tree
            .nodes
            .iter()
            .filter(|n| n.is_skipped_fast())
            .count();
        assert_eq!(skipped_nodes, 2);

        let _ = std::fs::remove_dir_all(&base);
    }
}
