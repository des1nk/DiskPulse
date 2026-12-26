use eframe::egui::{Pos2, Rect};

use crate::model::{
    is_virtual_node, DiskTree, SizeMetric, NONE, VIRTUAL_COLLAPSED, VIRTUAL_FREE,
    VIRTUAL_UNACCOUNTED,
};

/// Metadata for a single collapsed visual-noise tile representing tiny low-area sibling items.
#[derive(Clone, Copy, Debug)]
pub struct CollapsedGroup {
    pub parent_id: u32,
    pub hidden_count: u32,
    pub total_bytes: u64,
    /// First sibling node in the collapsed tail (sorted descending by size, so walking
    /// `next_sibling` from here yields the largest hidden items in O(1) for tooltip previews!).
    pub first_hidden_node: u32,
}

/// A single rendered rectangle in the nested Squarified Cushion Treemap.
#[derive(Clone, Copy, Debug)]
pub struct TreemapTile {
    pub node_id: u32,
    /// Stable node identifier across live snapshots (prevents color flicker & morph jumps).
    pub stable_id: u32,
    pub rect: Rect,
    pub depth: u8,
    pub is_dir: bool,
    pub has_rendered_children: bool,
    pub color_seed: u32,
    /// Index into `TreemapCache::collapsed_groups` when `node_id == VIRTUAL_COLLAPSED`, else `NONE`.
    pub collapsed_idx: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LayoutKey {
    root_id: u32,
    metric: SizeMetric,
    max_depth: u8,
    show_free_space: bool,
    generation: u64,
    min_x: i32,
    min_y: i32,
    w: i32,
    h: i32,
}

/// Internal encoded ID for `squarify_into` so collapsed groups carry their index cleanly.
const COLLAPSED_ITEM_TAG: u32 = 0x4000_0000;

/// Cached nested squarified treemap layout — recomputed ONLY when canvas size, folder, or metric changes!
#[derive(Default)]
pub struct TreemapCache {
    key: Option<LayoutKey>,
    pub tiles: Vec<TreemapTile>,
    pub collapsed_groups: Vec<CollapsedGroup>,
}

impl TreemapCache {
    pub fn invalidate(&mut self) {
        self.key = None;
    }

    /// Clear cached tiles and release heap memory when unloading or starting a fresh scan.
    pub fn clear(&mut self) {
        self.key = None;
        self.tiles.clear();
        self.tiles.shrink_to_fit();
        self.collapsed_groups.clear();
        self.collapsed_groups.shrink_to_fit();
    }

    /// Look up metadata for a collapsed noise tile.
    #[inline]
    pub fn collapsed_info(&self, tile: &TreemapTile) -> Option<&CollapsedGroup> {
        if tile.node_id == VIRTUAL_COLLAPSED && tile.collapsed_idx != NONE {
            self.collapsed_groups.get(tile.collapsed_idx as usize)
        } else {
            None
        }
    }

    /// Ensure cached layout matches current parameters.
    #[allow(clippy::too_many_arguments)]
    pub fn ensure_layout(
        &mut self,
        tree: &DiskTree,
        root_id: u32,
        canvas: Rect,
        metric: SizeMetric,
        max_depth: u8,
        show_free_space: bool,
        generation: u64,
        stable_ids: Option<&[u32]>,
    ) {
        let key = LayoutKey {
            root_id,
            metric,
            max_depth,
            show_free_space,
            generation,
            min_x: canvas.min.x.round() as i32,
            min_y: canvas.min.y.round() as i32,
            w: canvas.width().round() as i32,
            h: canvas.height().round() as i32,
        };
        if self.key == Some(key) {
            return;
        }

        self.tiles.clear();
        self.collapsed_groups.clear();
        if canvas.width() >= 12.0 && canvas.height() >= 12.0 && (root_id as usize) < tree.nodes.len()
        {
            let root_seed = resolve_stable(root_id, stable_ids);
            self.layout_children(
                tree,
                root_id,
                canvas,
                metric,
                0,
                max_depth,
                show_free_space,
                root_seed,
                stable_ids,
            );
        }
        self.key = Some(key);
    }

    /// Hit-test from deepest nested child back up to top-level container.
    pub fn hit_test(&self, pos: Pos2) -> Option<&TreemapTile> {
        // Tiles are emitted parent-before-children, so reverse scan naturally finds deepest leaf first!
        for tile in self.tiles.iter().rev() {
            if tile.rect.contains(pos) {
                return Some(tile);
            }
        }
        None
    }

    /// Find the screen rect of a specific node in the current layout (used for zoom transitions!).
    pub fn find_rect(&self, node_id: u32) -> Option<Rect> {
        self.tiles
            .iter()
            .find(|t| t.node_id == node_id)
            .map(|t| t.rect)
    }

    #[allow(clippy::too_many_arguments)]
    fn layout_children(
        &mut self,
        tree: &DiskTree,
        parent_id: u32,
        bounds: Rect,
        metric: SizeMetric,
        depth: u8,
        max_depth: u8,
        show_free_space: bool,
        top_seed: u32,
        stable_ids: Option<&[u32]>,
    ) {
        let area_px = (bounds.width() as f64) * (bounds.height() as f64);
        if area_px < 120.0 || self.tiles.len() > 1100 {
            return;
        }

        // Limits for explicit tiles per container: eliminates 1-pixel visual noise while
        // preserving exact total area via a single aggregated `+ N мелких` tile!
        let max_explicit: usize = if depth == 0 { 60 } else { 22 };
        let min_item_area: f64 = if depth == 0 { 220.0 } else { 320.0 };

        // Pass 1: Scan direct positive-sized children (already sorted descending by metric).
        // We keep up to `max_explicit + 2` candidates in a tiny stack-friendly Vec while summing
        // EVERY remaining positive sibling so total area & byte counts are 100% exact!
        let mut head_items: Vec<(u32, u64)> = Vec::with_capacity(max_explicit + 2);
        let mut children_total: u64 = 0;
        let mut positive_count: u32 = 0;
        let mut overflow_first: u32 = NONE;

        for child_id in tree.children(parent_id) {
            let sz = tree.nodes[child_id as usize].metric_size(metric);
            if sz == 0 {
                // Children are sorted descending by metric: remaining siblings are also 0
                break;
            }
            children_total = children_total.saturating_add(sz);
            positive_count = positive_count.saturating_add(1);
            if head_items.len() < max_explicit + 2 {
                head_items.push((child_id, sz));
            } else if overflow_first == NONE {
                overflow_first = child_id;
            }
        }

        // Virtual volume blocks (`Свободное место`, `Система / Недоступно`) at volume root
        let mut virtual_items: Vec<(u32, u64)> = Vec::new();
        let mut virtual_total: u64 = 0;
        if depth == 0 && parent_id == 0 && show_free_space {
            let (free_b, unaccounted_b) = tree.virtual_volume_blocks(metric);
            if free_b > 0 {
                virtual_items.push((VIRTUAL_FREE, free_b));
                virtual_total = virtual_total.saturating_add(free_b);
            }
            if unaccounted_b > 0 {
                virtual_items.push((VIRTUAL_UNACCOUNTED, unaccounted_b));
                virtual_total = virtual_total.saturating_add(unaccounted_b);
            }
        }

        let grand_total = children_total.saturating_add(virtual_total);
        if grand_total == 0 {
            return;
        }

        let scale = area_px / (grand_total as f64);

        // Decide how many leading real items stay explicit vs collapse into a clean noise group.
        let mut keep_real = 0usize;
        let mut kept_real_bytes: u64 = 0;
        for (idx, &(_, sz)) in head_items.iter().enumerate() {
            if idx >= max_explicit {
                break;
            }
            let px_area = (sz as f64) * scale;
            let meets_threshold = px_area >= min_item_area
                || (depth == 0 && idx < 8 && px_area >= 36.0);
            if meets_threshold {
                keep_real += 1;
                kept_real_bytes = kept_real_bytes.saturating_add(sz);
            } else {
                break;
            }
        }

        // Never collapse a lone single remaining item into `+ 1 мелких`!
        let mut hidden_count = positive_count.saturating_sub(keep_real as u32);
        if hidden_count == 1 && keep_real < head_items.len() {
            let lone_sz = head_items[keep_real].1;
            if (lone_sz as f64) * scale >= 20.0 || (depth == 0 && keep_real == 0) {
                keep_real += 1;
                kept_real_bytes = kept_real_bytes.saturating_add(lone_sz);
                hidden_count = 0;
            }
        }

        // At depth == 0, ensure at least 1 real item is visible if there are no virtual items and only 1 child
        if depth == 0 && keep_real == 0 && positive_count == 1 && !head_items.is_empty() {
            keep_real = 1;
            kept_real_bytes = head_items[0].1;
            hidden_count = 0;
        }

        // Inside nested folder previews (depth >= 1), if ZERO individual children are big enough
        // to be readable, skip nesting so the parent renders cleanly as a single sleek folder tile!
        if depth >= 1 && keep_real == 0 {
            return;
        }

        let hidden_bytes = children_total.saturating_sub(kept_real_bytes);

        // Assemble final items for Squarified Treemap layout
        let mut items: Vec<(u32, f64)> =
            Vec::with_capacity(keep_real + virtual_items.len() + 1);
        for &(cid, sz) in &head_items[..keep_real] {
            items.push((cid, sz as f64));
        }
        for &(vid, sz) in &virtual_items {
            items.push((vid, sz as f64));
        }

        // Collapse remaining tiny siblings (`hidden_count >= 2`) into ONE clean aggregated tile
        // whenever its combined area is drawable (>= 16 px²).
        if hidden_count >= 2 && hidden_bytes > 0 && (hidden_bytes as f64) * scale >= 16.0 {
            let first_hidden_node = if keep_real < head_items.len() {
                head_items[keep_real].0
            } else {
                overflow_first
            };
            let grp_idx = self.collapsed_groups.len() as u32;
            self.collapsed_groups.push(CollapsedGroup {
                parent_id,
                hidden_count,
                total_bytes: hidden_bytes,
                first_hidden_node,
            });
            items.push((COLLAPSED_ITEM_TAG | grp_idx, hidden_bytes as f64));
        }

        if items.is_empty() {
            return;
        }

        // Keep items strictly sorted descending so Bruls squarified partitioning maintains near-1:1 aspect ratios!
        items.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
        let layout_total: f64 = items.iter().map(|&(_, s)| s).sum();
        if layout_total <= 0.0 {
            return;
        }

        let mut placed: Vec<(u32, Rect)> = Vec::with_capacity(items.len());
        squarify_into(&items, layout_total, bounds, &mut placed);

        let gap = if depth == 0 { 2.0 } else { 1.2 };

        for (raw_id, raw_rect) in placed {
            let rect = shrink_rect(raw_rect, gap);
            if rect.width() < 2.0 || rect.height() < 2.0 {
                continue;
            }

            if is_virtual_node(raw_id) {
                self.tiles.push(TreemapTile {
                    node_id: raw_id,
                    stable_id: raw_id,
                    rect,
                    depth,
                    is_dir: false,
                    has_rendered_children: false,
                    color_seed: raw_id,
                    collapsed_idx: NONE,
                });
                continue;
            }

            if (raw_id & COLLAPSED_ITEM_TAG) != 0 {
                let grp_idx = raw_id & !COLLAPSED_ITEM_TAG;
                let parent_stable = resolve_stable(parent_id, stable_ids);
                // Deterministic stable ID per parent container so collapsed tiles morph smoothly in live mode
                let stable = 0x8000_0000 | (parent_stable & 0x7FFF_FFFF);
                self.tiles.push(TreemapTile {
                    node_id: VIRTUAL_COLLAPSED,
                    stable_id: stable,
                    rect,
                    depth,
                    is_dir: false,
                    has_rendered_children: false,
                    color_seed: top_seed,
                    collapsed_idx: grp_idx,
                });
                continue;
            }

            let child_id = raw_id;
            let node = &tree.nodes[child_id as usize];
            let is_dir = node.is_dir();
            let stable = resolve_stable(child_id, stable_ids);
            let seed = if depth == 0 { stable } else { top_seed };

            // Decide if this folder is large enough to preview nested children inside it
            let header_h = if depth == 0 { 20.0 } else { 16.0 };
            let pad = if depth == 0 { 3.0 } else { 2.0 };
            let can_nest = is_dir
                && depth < max_depth
                && node.first_child != NONE
                && rect.width() >= 76.0
                && rect.height() >= (header_h + 34.0);

            let inner_rect = if can_nest {
                let inner = Rect::from_min_max(
                    Pos2::new(rect.min.x + pad, rect.min.y + header_h),
                    Pos2::new(rect.max.x - pad, rect.max.y - pad),
                );
                if inner.width() >= 24.0 && inner.height() >= 20.0 {
                    Some(inner)
                } else {
                    None
                }
            } else {
                None
            };

            let tile_idx = self.tiles.len();
            self.tiles.push(TreemapTile {
                node_id: child_id,
                stable_id: stable,
                rect,
                depth,
                is_dir,
                has_rendered_children: false,
                color_seed: seed,
                collapsed_idx: NONE,
            });

            if let Some(inner) = inner_rect {
                let before = self.tiles.len();
                self.layout_children(
                    tree,
                    child_id,
                    inner,
                    metric,
                    depth + 1,
                    max_depth,
                    false,
                    seed,
                    stable_ids,
                );
                if self.tiles.len() > before {
                    self.tiles[tile_idx].has_rendered_children = true;
                }
            }
        }
    }
}

#[inline]
fn resolve_stable(node_id: u32, stable_ids: Option<&[u32]>) -> u32 {
    if is_virtual_node(node_id) || node_id == VIRTUAL_COLLAPSED {
        return node_id;
    }
    stable_ids
        .and_then(|map| map.get(node_id as usize).copied())
        .unwrap_or(node_id)
}

/// Core Squarified Treemap partitioning algorithm (guarantees low aspect ratios near 1:1).
fn squarify_into(items: &[(u32, f64)], total_value: f64, mut rect: Rect, out: &mut Vec<(u32, Rect)>) {
    let mut remaining_val = total_value;
    let mut idx = 0usize;
    let n = items.len();

    while idx < n && rect.width() > 0.5 && rect.height() > 0.5 && remaining_val > 0.0 {
        let area_total = (rect.width() as f64) * (rect.height() as f64);
        let scale = area_total / remaining_val;
        let horizontal = rect.width() >= rect.height();
        let short_side = if horizontal {
            rect.height() as f64
        } else {
            rect.width() as f64
        };

        let mut row_end = idx + 1;
        let first_area = items[idx].1 * scale;
        let mut row_sum = first_area;
        let mut row_min = first_area;
        let row_max = first_area; // items are sorted descending!
        let mut best_worst = worst_aspect(row_max, row_min, row_sum, short_side);

        while row_end < n {
            let next_area = items[row_end].1 * scale;
            let new_sum = row_sum + next_area;
            let new_min = row_min.min(next_area);
            let candidate_worst = worst_aspect(row_max, new_min, new_sum, short_side);
            if candidate_worst <= best_worst {
                row_sum = new_sum;
                row_min = new_min;
                best_worst = candidate_worst;
                row_end += 1;
            } else {
                break;
            }
        }

        // Lay out items[idx..row_end] along `short_side`
        let strip_thickness = if short_side > 0.0 {
            (row_sum / short_side) as f32
        } else {
            0.0
        };

        if horizontal {
            let x0 = rect.min.x;
            let x1 = (x0 + strip_thickness).min(rect.max.x);
            let mut y = rect.min.y;
            for &(node_id, val) in &items[idx..row_end] {
                let frac = if row_sum > 0.0 { (val * scale) / row_sum } else { 0.0 };
                let dy = (frac as f32) * rect.height();
                let y1 = (y + dy).min(rect.max.y);
                out.push((node_id, Rect::from_min_max(Pos2::new(x0, y), Pos2::new(x1, y1))));
                y = y1;
            }
            rect.min.x = x1;
        } else {
            let y0 = rect.min.y;
            let y1 = (y0 + strip_thickness).min(rect.max.y);
            let mut x = rect.min.x;
            for &(node_id, val) in &items[idx..row_end] {
                let frac = if row_sum > 0.0 { (val * scale) / row_sum } else { 0.0 };
                let dx = (frac as f32) * rect.width();
                let x1 = (x + dx).min(rect.max.x);
                out.push((node_id, Rect::from_min_max(Pos2::new(x, y0), Pos2::new(x1, y1))));
                x = x1;
            }
            rect.min.y = y1;
        }

        let row_raw_val: f64 = items[idx..row_end].iter().map(|&(_, v)| v).sum();
        remaining_val -= row_raw_val;
        idx = row_end;
    }
}

#[inline]
fn worst_aspect(max_area: f64, min_area: f64, sum_area: f64, side: f64) -> f64 {
    if min_area <= 0.0 || sum_area <= 0.0 || side <= 0.0 {
        return f64::INFINITY;
    }
    let s2 = sum_area * sum_area;
    let w2 = side * side;
    let a = (w2 * max_area) / s2;
    let b = s2 / (w2 * min_area);
    a.max(b)
}

#[inline]
fn shrink_rect(r: Rect, margin: f32) -> Rect {
    let half = margin * 0.5;
    if r.width() <= margin * 2.0 || r.height() <= margin * 2.0 {
        r
    } else {
        Rect::from_min_max(
            Pos2::new(r.min.x + half, r.min.y + half),
            Pos2::new(r.max.x - half, r.max.y - half),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiskTree, SizeMetric, FLAG_IS_DIR};

    #[test]
    fn squarified_treemap_bounds_and_hit_test() {
        let mut tree = DiskTree::new(r"C:\".to_owned(), 16);
        let d1 = tree.add_child(0, "FolderA", 0, 0, FLAG_IS_DIR);
        let f1 = tree.add_child(d1, "big.iso", 600, 600, 0);
        let f2 = tree.add_child(d1, "mid.mp4", 400, 400, 0);
        let f3 = tree.add_child(0, "rootfile.pak", 500, 500, 0);
        tree.finalize(SizeMetric::Logical);

        let canvas = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1000.0, 600.0));
        let mut cache = TreemapCache::default();
        cache.ensure_layout(&tree, 0, canvas, SizeMetric::Logical, 2, false, 1, None);

        // Expect container FolderA + nested f1 & f2 + sibling f3
        assert_eq!(cache.tiles.len(), 4);
        assert!(cache.collapsed_groups.is_empty());
        for t in &cache.tiles {
            assert!(t.rect.min.x >= canvas.min.x - 0.1);
            assert!(t.rect.min.y >= canvas.min.y - 0.1);
            assert!(t.rect.max.x <= canvas.max.x + 0.1);
            assert!(t.rect.max.y <= canvas.max.y + 0.1);
        }

        // Hit-testing center of nested f1 returns f1 (deepest tile!), NOT its container d1
        let f1_rect = cache.find_rect(f1).expect("f1 placed");
        assert_eq!(cache.hit_test(f1_rect.center()).map(|t| t.node_id), Some(f1));

        let f2_rect = cache.find_rect(f2).expect("f2 placed");
        assert_eq!(cache.hit_test(f2_rect.center()).map(|t| t.node_id), Some(f2));

        let f3_rect = cache.find_rect(f3).expect("f3 placed");
        assert_eq!(cache.hit_test(f3_rect.center()).map(|t| t.node_id), Some(f3));
    }

    #[test]
    fn treemap_collapses_tiny_visual_noise_and_conserves_exact_bytes() {
        let mut tree = DiskTree::new(r"C:\".to_owned(), 4096);
        let big1 = tree.add_child(0, "vm.vhdx", 200_000_000, 200_000_000, 0);
        let big2 = tree.add_child(0, "backup.zip", 200_000_000, 200_000_000, 0);
        // 3,000 tiny 200 KB files = 600 MB total (60% of disk, yet each is only 0.02% -> pure noise!)
        for i in 0..3000u32 {
            tree.add_child(0, &format!("tiny_{i:04}.dll"), 200_000, 200_000, 0);
        }
        tree.finalize(SizeMetric::Logical);

        let canvas = Rect::from_min_max(Pos2::ZERO, Pos2::new(1000.0, 600.0));
        let mut cache = TreemapCache::default();
        cache.ensure_layout(&tree, 0, canvas, SizeMetric::Logical, 2, false, 1, None);

        // Must NOT explode into 180+ micro-slivers! Should keep top big files + 1 clean collapsed tile!
        assert!(cache.tiles.len() <= 15, "too many noisy tiles: {}", cache.tiles.len());
        let collapsed_tile = cache
            .tiles
            .iter()
            .find(|t| t.node_id == VIRTUAL_COLLAPSED)
            .expect("expected collapsed noise tile");
        let grp = cache.collapsed_info(collapsed_tile).expect("collapsed info");

        // Exact conservation of bytes: explicit tiles + collapsed tile == 1,000,000,000 bytes!
        let explicit_bytes: u64 = cache
            .tiles
            .iter()
            .filter(|t| t.node_id != VIRTUAL_COLLAPSED)
            .map(|t| tree.nodes[t.node_id as usize].size)
            .sum();
        assert_eq!(explicit_bytes + grp.total_bytes, 1_000_000_000);
        assert!(grp.hidden_count >= 2990);
        assert!(cache.find_rect(big1).is_some());
        assert!(cache.find_rect(big2).is_some());

        // Collapsed tile area must truthfully occupy ~60% of the canvas (not discarded!)
        let collapsed_area = collapsed_tile.rect.width() * collapsed_tile.rect.height();
        let canvas_area = canvas.width() * canvas.height();
        let ratio = collapsed_area / canvas_area;
        assert!(
            (0.55..=0.65).contains(&ratio),
            "collapsed tile area ratio expected ~0.60, got {ratio:.3}"
        );
    }
}
