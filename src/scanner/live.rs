use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::model::{DiskTree, LiveSnapshot, SizeMetric};

/// Direct live snapshot controller backed by the real scanning `DiskTree` arena.
///
/// Instead of duplicating nodes into a capped separate buffer (which gets starved by huge folders
/// like `C:\Windows\WinSxS` with 25K+ subdirectories), this extracts a compact, focused snapshot
/// (< 0.4 ms) directly from the live `DiskTree` centered on whichever folder the user clicked —
/// at ANY nesting depth!
pub struct LivePreview {
    backing_tree: Arc<Mutex<Option<DiskTree>>>,
    engine_name: String,
    dirty: AtomicBool,
    last_publish_ms: AtomicU64,
    generation: AtomicU64,
    started_at: Instant,
}

impl LivePreview {
    pub fn new(backing_tree: Arc<Mutex<Option<DiskTree>>>, engine_name: &str) -> Self {
        Self {
            backing_tree,
            engine_name: engine_name.to_owned(),
            dirty: AtomicBool::new(false),
            last_publish_ms: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            started_at: Instant::now(),
        }
    }

    /// Lock-free notification that new files or directories were committed into the backing tree.
    #[inline]
    pub fn mark_dirty(&self) {
        self.dirty.store(true, Ordering::Release);
    }

    /// Periodic throttled snapshot poll (~6.5 Hz) for smooth live tile growth.
    pub fn poll_snapshot(
        &self,
        focus_source_id: u32,
        expanded_source_ids: &HashSet<u32>,
        metric: SizeMetric,
        min_interval: Duration,
    ) -> Option<(LiveSnapshot, u64)> {
        if !self.dirty.load(Ordering::Acquire) {
            return None;
        }
        let now_ms = self.started_at.elapsed().as_millis() as u64;
        let prev_ms = self.last_publish_ms.load(Ordering::Relaxed);
        if now_ms.saturating_sub(prev_ms) < min_interval.as_millis() as u64 {
            return None;
        }

        let guard = self.backing_tree.lock();
        let tree = guard.as_ref()?;
        if tree.nodes.first().map(|n| n.size).unwrap_or(0) == 0 && tree.nodes.len() <= 1 {
            return None;
        }

        self.dirty.store(false, Ordering::Release);
        self.last_publish_ms.store(now_ms, Ordering::Relaxed);
        let gen = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let elapsed = self.started_at.elapsed().as_secs_f64();

        let snap = tree.build_live_snapshot(
            focus_source_id,
            expanded_source_ids,
            metric,
            elapsed,
            &self.engine_name,
        );
        Some((snap, gen))
    }

    /// Immediate unthrottled snapshot extraction — called the instant the user clicks into a folder,
    /// navigates Back/Forward/Up, expands a tree node, or toggles the size metric during a live scan!
    pub fn take_snapshot_now(
        &self,
        focus_source_id: u32,
        expanded_source_ids: &HashSet<u32>,
        metric: SizeMetric,
    ) -> Option<(LiveSnapshot, u64)> {
        let guard = self.backing_tree.lock();
        let tree = guard.as_ref()?;
        if tree.nodes.is_empty() {
            return None;
        }

        let now_ms = self.started_at.elapsed().as_millis() as u64;
        self.dirty.store(false, Ordering::Release);
        self.last_publish_ms.store(now_ms, Ordering::Relaxed);
        let gen = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let elapsed = self.started_at.elapsed().as_secs_f64();

        let snap = tree.build_live_snapshot(
            focus_source_id,
            expanded_source_ids,
            metric,
            elapsed,
            &self.engine_name,
        );
        Some((snap, gen))
    }
}
