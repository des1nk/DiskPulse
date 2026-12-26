pub mod live;
pub mod mft;
pub mod remote;
pub mod shell;
pub mod win32_walk;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::model::{DiskTree, LiveSnapshot, SizeMetric};
use live::LivePreview;
use remote::{build_unc_path, ensure_remote_connection, sanitize_host, RemoteCredentials};

/// Corporate-safe SMB network concurrency profile.
/// Uses `GetFileInformationByHandleEx(FileFullDirectoryInfo)` (64 KiB packets, 1 SMB2 credit)
/// so packet rate (PPS) stays low and smooth for corporate NDR/IDS analyzers and 100 Mbps switches!
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum SmbProfile {
    /// Ultra-quiet: 6 threads + 2 ms inter-directory pacing (blends in like Windows Explorer, minimal NDR/HDD impact).
    Gentle,
    /// Recommended corporate default: 12 threads, smooth traffic, ~3-4x fewer SMB packets per large folder.
    #[default]
    Balanced,
    /// Faster Gigabit LAN mode: 20 threads (responsibly capped to avoid SMB burst/flood alerts).
    Fast,
}

impl SmbProfile {
    pub fn label(self) -> &'static str {
        match self {
            SmbProfile::Gentle => "Щадящий (6 пот., минимум нагрузки на сеть/NDR)",
            SmbProfile::Balanced => "Оптимальный (12 пот., авто — рекомендуется)",
            SmbProfile::Fast => "Ускоренный (20 пот., для 1 Гбит/с)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            SmbProfile::Gentle => "Щадящий (6)",
            SmbProfile::Balanced => "Оптимальный (12)",
            SmbProfile::Fast => "Ускоренный (20)",
        }
    }

    #[inline]
    pub fn worker_count(self) -> usize {
        match self {
            SmbProfile::Gentle => 6,
            SmbProfile::Balanced => 12,
            SmbProfile::Fast => 20,
        }
    }

    #[inline]
    pub fn pace_ms(self) -> u64 {
        match self {
            SmbProfile::Gentle => 2,
            SmbProfile::Balanced => 0,
            SmbProfile::Fast => 0,
        }
    }
}

/// Target to analyze.
#[derive(Clone, Debug)]
pub enum ScanTarget {
    /// Local drive root (e.g. `'C'`), eligible for NTFS `$MFT` direct scan when elevated.
    LocalDrive(char),
    /// Any local folder path (e.g. `C:\Users\Alex`).
    LocalFolder(String),
    /// Remote Windows computer inside a domain / LAN via SMB share (e.g. `\\PC-01\C$`).
    RemoteDomain {
        host: String,
        share: String,
        subpath: String,
        credentials: RemoteCredentials,
        /// Skip notorious micro-file tarpits (`WinSxS`, `DriverStore`, `node_modules`, caches) for 3-5x faster overview over slow LAN/VPN.
        fast_mode: bool,
        /// Corporate-safe SMB network load profile (Gentle 6 / Balanced 12 / Fast 20 threads).
        smb_profile: SmbProfile,
    },
}

impl ScanTarget {
    pub fn display_label(&self) -> String {
        match self {
            ScanTarget::LocalDrive(c) => format!("{}:\\", c.to_ascii_uppercase()),
            ScanTarget::LocalFolder(p) => p.clone(),
            ScanTarget::RemoteDomain {
                host,
                share,
                subpath,
                ..
            } => build_unc_path(host, share, subpath),
        }
    }

    pub fn is_remote(&self) -> bool {
        matches!(self, ScanTarget::RemoteDomain { .. })
    }
}

/// Lock-free live progress telemetry shared between background scanner and 60fps UI.
pub struct ScanProgress {
    pub files: AtomicU64,
    pub dirs: AtomicU64,
    pub bytes: AtomicU64,
    /// Progress in basis points (`0..=10000`, i.e. `0.00%..=100.00%`).
    pub progress_bp: AtomicU32,
    /// Pending primary-tier (Tier 0 + Tier 1) directory tasks.
    pub tier01_pending: AtomicUsize,
    /// Pending deferred micro-file tarpit (Tier 2: WinSxS, node_modules, caches) directory tasks.
    pub tier2_pending: AtomicUsize,
    pub started_at: Instant,
    last_path_ms: AtomicU64,
    phase: Mutex<String>,
    current_path: Mutex<String>,
    live_preview: Mutex<Option<Arc<LivePreview>>>,
}

impl ScanProgress {
    pub fn new() -> Self {
        Self {
            files: AtomicU64::new(0),
            dirs: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            progress_bp: AtomicU32::new(0),
            tier01_pending: AtomicUsize::new(0),
            tier2_pending: AtomicUsize::new(0),
            started_at: Instant::now(),
            last_path_ms: AtomicU64::new(0),
            phase: Mutex::new("Подготовка сканирования...".to_owned()),
            current_path: Mutex::new(String::new()),
            live_preview: Mutex::new(None),
        }
    }

    /// True when all primary user/app folders (Tier 0 & Tier 1) are complete and only deferred
    /// micro-file caches (`WinSxS`, `DriverStore`, `node_modules`, browser caches) remain.
    #[inline]
    pub fn is_primary_done(&self) -> bool {
        self.tier01_pending.load(Ordering::Acquire) == 0
            && self.tier2_pending.load(Ordering::Acquire) > 0
    }

    pub fn attach_live_preview(&self, preview: Arc<LivePreview>) {
        *self.live_preview.lock() = Some(preview);
    }

    pub fn detach_live_preview(&self) {
        *self.live_preview.lock() = None;
    }

    /// Poll a focused sorted snapshot for live growing treemap tiles (throttled to ~6.5 Hz).
    pub fn poll_live_snapshot(
        &self,
        focus_source_id: u32,
        expanded_source_ids: &HashSet<u32>,
        metric: SizeMetric,
    ) -> Option<(LiveSnapshot, u64)> {
        let preview = self.live_preview.lock().clone()?;
        preview.poll_snapshot(
            focus_source_id,
            expanded_source_ids,
            metric,
            Duration::from_millis(150),
        )
    }

    /// Immediately pull a focused live snapshot (zero latency when clicking a folder during scan!).
    pub fn take_live_snapshot_now(
        &self,
        focus_source_id: u32,
        expanded_source_ids: &HashSet<u32>,
        metric: SizeMetric,
    ) -> Option<(LiveSnapshot, u64)> {
        let preview = self.live_preview.lock().clone()?;
        preview.take_snapshot_now(focus_source_id, expanded_source_ids, metric)
    }

    pub fn set_phase(&self, text: &str) {
        *self.phase.lock() = text.to_owned();
    }

    pub fn set_current_path(&self, path: &str) {
        let mut g = self.current_path.lock();
        g.clear();
        g.push_str(path);
    }

    /// Lock-free throttled path update (~12 Hz across all workers so UI never stalls if worker 0 is busy).
    #[inline]
    pub fn maybe_set_current_path(&self, path: &str) {
        let now_ms = self.started_at.elapsed().as_millis() as u64;
        let prev = self.last_path_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(prev) >= 80
            && self
                .last_path_ms
                .compare_exchange(prev, now_ms, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            self.set_current_path(path);
        }
    }

    pub fn phase(&self) -> String {
        self.phase.lock().clone()
    }

    pub fn current_path(&self) -> String {
        self.current_path.lock().clone()
    }

    pub fn progress_fraction(&self) -> f32 {
        (self.progress_bp.load(Ordering::Relaxed) as f32 / 10000.0).clamp(0.0, 1.0)
    }
}

pub enum ScanStatus {
    Finished(Box<DiskTree>),
    /// User clicked Stop early: carries the full finalized partial `DiskTree` collected so far!
    Stopped(Option<Box<DiskTree>>),
    Failed(String),
}

/// Active background scan controller.
pub struct ActiveScan {
    pub target: ScanTarget,
    pub progress: Arc<ScanProgress>,
    cancel: Arc<AtomicBool>,
    result_slot: Arc<Mutex<Option<ScanStatus>>>,
    _join: Option<JoinHandle<()>>,
}

impl ActiveScan {
    pub fn start(target: ScanTarget, sort_metric: SizeMetric, prefer_mft: bool) -> Self {
        let progress = Arc::new(ScanProgress::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let result_slot = Arc::new(Mutex::new(None));

        let p_clone = Arc::clone(&progress);
        let c_clone = Arc::clone(&cancel);
        let r_clone = Arc::clone(&result_slot);
        let t_clone = target.clone();

        let join = std::thread::Builder::new()
            .name("diskpulse-scanner".to_owned())
            .spawn(move || {
                let res = execute_scan(&t_clone, sort_metric, prefer_mft, &p_clone, &c_clone);
                let final_status = if c_clone.load(Ordering::Relaxed) {
                    match res {
                        Ok(tree) => ScanStatus::Stopped(Some(Box::new(tree))),
                        Err(_) => ScanStatus::Stopped(None),
                    }
                } else {
                    match res {
                        Ok(tree) => ScanStatus::Finished(Box::new(tree)),
                        Err(e) => ScanStatus::Failed(e),
                    }
                };
                *r_clone.lock() = Some(final_status);
            })
            .ok();

        Self {
            target,
            progress,
            cancel,
            result_slot,
            _join: join,
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn poll(&self) -> Option<ScanStatus> {
        self.result_slot.lock().take()
    }
}

impl Drop for ActiveScan {
    fn drop(&mut self) {
        self.cancel();
    }
}

/// Targeted background refresh for a SINGLE folder inside an already-loaded `DiskTree`.
/// Avoids rescanning an entire remote `\\PC\C$` over corporate LAN (cuts traffic by 99%!).
pub struct ActiveSubtreeScan {
    pub target_node_id: u32,
    pub target_path: String,
    pub is_remote: bool,
    pub progress: Arc<ScanProgress>,
    cancel: Arc<AtomicBool>,
    result_slot: Arc<Mutex<Option<Result<Box<DiskTree>, String>>>>,
    _join: Option<JoinHandle<()>>,
}

impl ActiveSubtreeScan {
    pub fn start(
        target_node_id: u32,
        target_path: String,
        is_remote: bool,
        smb_profile: SmbProfile,
        sort_metric: SizeMetric,
    ) -> Self {
        let progress = Arc::new(ScanProgress::new());
        let cancel = Arc::new(AtomicBool::new(false));
        let result_slot = Arc::new(Mutex::new(None));

        let p_clone = Arc::clone(&progress);
        let c_clone = Arc::clone(&cancel);
        let r_clone = Arc::clone(&result_slot);
        let path_clone = target_path.clone();

        let join = std::thread::Builder::new()
            .name("diskpulse-subtree-rescan".to_owned())
            .spawn(move || {
                // Single-folder refresh always scans THAT folder completely (`fast_mode = false`),
                // so right-clicking a fast-skipped cache folder (`WinSxS`/`node_modules`) fills it on demand!
                let res = win32_walk::scan_win32_parallel(
                    &path_clone,
                    is_remote,
                    false,
                    smb_profile,
                    sort_metric,
                    &p_clone,
                    &c_clone,
                )
                .map(Box::new);
                *r_clone.lock() = Some(res);
            })
            .ok();

        Self {
            target_node_id,
            target_path,
            is_remote,
            progress,
            cancel,
            result_slot,
            _join: join,
        }
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn poll(&self) -> Option<Result<Box<DiskTree>, String>> {
        self.result_slot.lock().take()
    }
}

impl Drop for ActiveSubtreeScan {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn execute_scan(
    target: &ScanTarget,
    sort_metric: SizeMetric,
    prefer_mft: bool,
    progress: &ScanProgress,
    cancel: &AtomicBool,
) -> Result<DiskTree, String> {
    match target {
        ScanTarget::LocalDrive(letter) => {
            let mut fallback_note: Option<String> = None;
            if prefer_mft {
                match mft::scan_ntfs_mft(*letter, sort_metric, progress, cancel) {
                    Ok(tree) => return Ok(tree),
                    Err(_) if cancel.load(Ordering::Relaxed) => {
                        return Err("Сканирование отменено".to_owned());
                    }
                    Err(mft_err) => {
                        fallback_note = Some(format_mft_fallback_note(&mft_err));
                        // Seamless fallback to parallel Win32 scanner (e.g. non-admin or non-NTFS drive)
                        progress.files.store(0, Ordering::Relaxed);
                        progress.dirs.store(0, Ordering::Relaxed);
                        progress.bytes.store(0, Ordering::Relaxed);
                        progress.progress_bp.store(0, Ordering::Relaxed);
                    }
                }
            }
            let root = format!("{}:\\", letter.to_ascii_uppercase());
            let mut tree = win32_walk::scan_win32_parallel(
                &root,
                false,
                false,
                SmbProfile::Balanced,
                sort_metric,
                progress,
                cancel,
            )?;
            tree.fallback_note = fallback_note;
            Ok(tree)
        }
        ScanTarget::LocalFolder(path) => {
            // If user selected a full drive root like `C:\`, try MFT when elevated!
            let trimmed = path.trim();
            let mut fallback_note: Option<String> = None;
            if prefer_mft
                && trimmed.len() <= 3
                && trimmed.len() >= 2
                && trimmed.as_bytes()[1] == b':'
                && (trimmed.len() == 2 || trimmed.ends_with('\\'))
            {
                let letter = trimmed.chars().next().unwrap();
                match mft::scan_ntfs_mft(letter, sort_metric, progress, cancel) {
                    Ok(tree) => return Ok(tree),
                    Err(_) if cancel.load(Ordering::Relaxed) => {
                        return Err("Сканирование отменено".to_owned());
                    }
                    Err(mft_err) => {
                        fallback_note = Some(format_mft_fallback_note(&mft_err));
                        progress.files.store(0, Ordering::Relaxed);
                        progress.dirs.store(0, Ordering::Relaxed);
                        progress.bytes.store(0, Ordering::Relaxed);
                        progress.progress_bp.store(0, Ordering::Relaxed);
                    }
                }
            }
            let mut tree = win32_walk::scan_win32_parallel(
                trimmed,
                false,
                false,
                SmbProfile::Balanced,
                sort_metric,
                progress,
                cancel,
            )?;
            tree.fallback_note = fallback_note;
            Ok(tree)
        }
        ScanTarget::RemoteDomain {
            host,
            share,
            subpath,
            credentials,
            fast_mode,
            smb_profile,
        } => {
            let clean_host = sanitize_host(host);
            if clean_host.is_empty() {
                return Err("Укажите имя удалённого компьютера или IP-адрес.".to_owned());
            }
            let unc_share_root = build_unc_path(&clean_host, share, "");
            let unc_full = build_unc_path(&clean_host, share, subpath);

            if !credentials.is_empty() {
                progress.set_phase("Аутентификация SMB в домене...");
                ensure_remote_connection(&unc_share_root, credentials)?;
            } else {
                progress.set_phase("Подключение к удалённому ПК (SSO домена)...");
            }

            win32_walk::scan_win32_parallel(
                &unc_full,
                true,
                *fast_mode,
                *smb_profile,
                sort_metric,
                progress,
                cancel,
            )
        }
    }
}

fn format_mft_fallback_note(mft_err: &str) -> String {
    if mft_err.contains("код 5") {
        "Прямой $MFT требует прав администратора — выполнен Win32-обход (запустите от администратора для сканирования диска за 2–4 сек.)".to_owned()
    } else {
        format!("Прямой $MFT недоступен ({mft_err}) — выполнен Win32-обход")
    }
}
