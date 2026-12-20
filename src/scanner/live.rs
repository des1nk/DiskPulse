use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::model::{DiskTree, SizeMetric, FLAG_IS_DIR, NONE};

/// Maximum depth tracked individually in the live interactive preview tree.
/// Allows users to click and drill down up to 5 folder levels deep WHILE scanning is still running!
pub const LIVE_MAX_DEPTH: u8 = 5;

/// Lightweight live preview tree with monotonic, stable node IDs updated in real time during scanning.
/// Because node IDs are append-only, the user can drill into any folder, expand tree items, and browse
/// live growing tiles without losing their position as new snapshots stream in!
pub struct LivePreview {
    inner: Mutex<LivePreviewInner>,
    last_publish_ms: AtomicU64,
    started_at: Instant,
}

struct LivePreviewInner {
    tree: DiskTree,
    dirty: bool,
    generation: u64,
    max_nodes: usize,
}

impl LivePreview {
    pub fn new(root_path: String, volume_space: Option<(u64, u64)>, engine_name: &str) -> Self {
        let mut tree = DiskTree::new(root_path, 4096);
        if let Some((total, free)) = volume_space {
            tree.volume_total_bytes = Some(total);
            tree.volume_free_bytes = Some(free);
        }
        tree.engine_name = format!("{engine_name} (в реальном времени)");
        Self {
            inner: Mutex::new(LivePreviewInner {
                tree,
                dirty: false,
                generation: 0,
                max_nodes: 18_000,
            }),
            last_publish_ms: AtomicU64::new(0),
            started_at: Instant::now(),
        }
    }

    /// Add a directory node (up to `LIVE_MAX_DEPTH`) into the live preview tree and return its stable node id.
    /// Deeper directories roll their bytes cleanly into their depth-5 ancestor.
    pub fn register_dir(&self, parent_preview_id: u32, depth: u8, name: &str) -> u32 {
        if depth > LIVE_MAX_DEPTH {
            return parent_preview_id;
        }
        let mut g = self.inner.lock();
        if g.tree.nodes.len() >= g.max_nodes {
            return parent_preview_id;
        }
        let id = g.tree.add_child(parent_preview_id, name, 0, 0, FLAG_IS_DIR);
        g.dirty = true;
        id
    }

    /// Commit scanned bytes/counts from a directory batch into `preview_node_id`,
    /// bubbling totals up <= 6 ancestors to root in nanoseconds.
    /// Also adds individual files up to depth 4 so drilling into folders during a scan immediately shows real files!
    pub fn record_batch(
        &self,
        preview_node_id: u32,
        depth: u8,
        added_size: u64,
        added_alloc: u64,
        added_files: u32,
        added_dirs: u32,
        notable_files: &[(&str, u64, u64)],
    ) {
        if added_size == 0 && added_files == 0 && added_dirs == 0 && notable_files.is_empty() {
            return;
        }
        let mut g = self.inner.lock();

        if depth <= LIVE_MAX_DEPTH && !notable_files.is_empty() && g.tree.nodes.len() < g.max_nodes {
            for &(fname, fsz, fal) in notable_files {
                if g.tree.nodes.len() >= g.max_nodes {
                    break;
                }
                g.tree.add_child(preview_node_id, fname, fsz, fal, 0);
            }
        }

        // Propagate total directory delta up to root (at most LIVE_MAX_DEPTH + 1 hops!)
        let mut cur = preview_node_id;
        let mut guard = 0;
        while cur != NONE && (cur as usize) < g.tree.nodes.len() && guard < 16 {
            let n = &mut g.tree.nodes[cur as usize];
            n.size = n.size.saturating_add(added_size);
            n.allocated = n.allocated.saturating_add(added_alloc);
            n.file_count = n.file_count.saturating_add(added_files);
            n.dir_count = n.dir_count.saturating_add(added_dirs);
            cur = n.parent;
            guard += 1;
        }

        g.dirty = true;
    }

    /// Take a sorted snapshot clone if new data arrived and at least `min_interval` elapsed.
    pub fn poll_snapshot(
        &self,
        metric: SizeMetric,
        min_interval: Duration,
    ) -> Option<(Box<DiskTree>, u64)> {
        let now_ms = self.started_at.elapsed().as_millis() as u64;
        let prev_ms = self.last_publish_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(prev_ms) < min_interval.as_millis() as u64 {
            return None;
        }

        let mut g = self.inner.lock();
        if !g.dirty || g.tree.nodes[0].size == 0 {
            return None;
        }
        g.dirty = false;
        g.generation += 1;
        let gen = g.generation;
        self.last_publish_ms.store(now_ms, Ordering::Relaxed);

        g.tree.scan_duration_secs = self.started_at.elapsed().as_secs_f64();
        g.tree.sort_children_by(metric);

        let mut snap = g.tree.clone_shallow();
        snap.compute_category_quick();
        Some((Box::new(snap), gen))
    }

    #[allow(dead_code)]
    pub fn should_publish(&self, cancel: &AtomicBool) -> bool {
        !cancel.load(Ordering::Relaxed)
    }
}
