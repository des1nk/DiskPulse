use eframe::egui::{Pos2, Rect};

use crate::model::{is_virtual_node, DiskTree, SizeMetric, VIRTUAL_FREE, VIRTUAL_UNACCOUNTED};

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

/// Cached nested squarified treemap layout — recomputed ONLY when canvas size, folder, or metric changes!
#[derive(Default)]
pub struct TreemapCache {
    key: Option<LayoutKey>,
    pub tiles: Vec<TreemapTile>,
    pub context_target: Option<u32>,
}

impl TreemapCache {
    pub fn invalidate(&mut self) {
        self.key = None;
    }

    pub fn clear_context_target(&mut self) {
        self.context_target = None;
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
        if area_px < 90.0 || self.tiles.len() > 1200 {
            return;
        }

        // Collect children with positive size (already sorted desc by metric in DiskTree!)
        let mut items: Vec<(u32, f64)> = Vec::with_capacity(64);
        let mut total_val: f64 = 0.0;
        for child_id in tree.children(parent_id) {
            let sz = tree.nodes[child_id as usize].metric_size(metric) as f64;
            if sz <= 0.0 {
                // Children are sorted descending by metric: remaining siblings are also 0
                break;
            }
            total_val += sz;
            items.push((child_id, sz));
            // Cap per-container rendered siblings at 180 so huge flat directories stay instant
            if items.len() >= 180 {
                break;
            }
        }

        // Inject synthetic `[Свободное место]` and `[Система / Недоступно]` blocks at volume root!
        if depth == 0 && parent_id == 0 && show_free_space {
            let (free_b, unaccounted_b) = tree.virtual_volume_blocks(metric);
            let mut added_virtual = false;
            if free_b > 0 {
                items.push((VIRTUAL_FREE, free_b as f64));
                total_val += free_b as f64;
                added_virtual = true;
            }
            if unaccounted_b > 0 {
                items.push((VIRTUAL_UNACCOUNTED, unaccounted_b as f64));
                total_val += unaccounted_b as f64;
                added_virtual = true;
            }
            if added_virtual {
                items.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
            }
        }

        if items.is_empty() || total_val <= 0.0 {
            return;
        }

        // Prune invisible sub-pixel tail items so squarify & GPU rendering stay < 2ms/frame
        let min_item_area = if depth == 0 { 28.0 } else { 48.0 };
        let scale = area_px / total_val;
        let keep_count = items
            .iter()
            .take_while(|&&(_, sz)| sz * scale >= min_item_area)
            .count()
            .max(1);
        items.truncate(keep_count);
        let kept_total: f64 = items.iter().map(|&(_, s)| s).sum();
        if kept_total <= 0.0 {
            return;
        }

        // Bruls, Huizing, van Wijk Squarified Treemap layout
        let mut placed: Vec<(u32, Rect)> = Vec::with_capacity(items.len());
        squarify_into(&items, kept_total, bounds, &mut placed);

        let gap = if depth == 0 { 2.0 } else { 1.2 };

        for (child_id, raw_rect) in placed {
            let rect = shrink_rect(raw_rect, gap);
            if rect.width() < 2.0 || rect.height() < 2.0 {
                continue;
            }

            if is_virtual_node(child_id) {
                self.tiles.push(TreemapTile {
                    node_id: child_id,
                    stable_id: child_id,
                    rect,
                    depth,
                    is_dir: false,
                    has_rendered_children: false,
                    color_seed: child_id,
                });
                continue;
            }

            let node = &tree.nodes[child_id as usize];
            let is_dir = node.is_dir();
            let stable = resolve_stable(child_id, stable_ids);
            let seed = if depth == 0 { stable } else { top_seed };

            // Decide if this folder is large enough to preview nested children inside it
            let header_h = if depth == 0 { 20.0 } else { 16.0 };
            let pad = if depth == 0 { 3.0 } else { 2.0 };
            let can_nest = is_dir
                && depth < max_depth
                && node.first_child != crate::model::NONE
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
    if is_virtual_node(node_id) {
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
}
