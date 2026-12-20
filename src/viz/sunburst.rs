use std::f32::consts::{FRAC_PI_2, TAU};

use eframe::egui::Pos2;

use crate::model::{
    is_virtual_node, DiskTree, SizeMetric, VIRTUAL_FREE, VIRTUAL_UNACCOUNTED,
};

/// A single radial wedge in the concentric Sunburst chart.
#[derive(Clone, Copy, Debug)]
pub struct SunburstArc {
    pub node_id: u32,
    pub depth: u8, // 0 = innermost ring around center hub
    pub angle_start: f32,
    pub angle_end: f32,
    pub r_inner: f32,
    pub r_outer: f32,
    pub is_dir: bool,
    pub color_seed: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct SunburstKey {
    root_id: u32,
    metric: SizeMetric,
    show_free_space: bool,
    generation: u64,
    radius_px: i32,
}

/// Cached multi-ring Sunburst radial chart layout (DaisyDisk style).
#[derive(Default)]
pub struct SunburstCache {
    key: Option<SunburstKey>,
    pub arcs: Vec<SunburstArc>,
    pub hub_radius: f32,
    pub context_target: Option<u32>,
}

impl SunburstCache {
    pub fn invalidate(&mut self) {
        self.key = None;
    }

    pub fn clear_context_target(&mut self) {
        self.context_target = None;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ensure_layout(
        &mut self,
        tree: &DiskTree,
        root_id: u32,
        max_radius: f32,
        metric: SizeMetric,
        show_free_space: bool,
        generation: u64,
        stable_ids: Option<&[u32]>,
    ) {
        let key = SunburstKey {
            root_id,
            metric,
            show_free_space,
            generation,
            radius_px: max_radius.round() as i32,
        };
        if self.key == Some(key) {
            return;
        }

        self.arcs.clear();
        const MAX_RINGS: usize = 4;
        self.hub_radius = (max_radius * 0.25).clamp(44.0, 110.0);
        let ring_thickness = ((max_radius - self.hub_radius) / MAX_RINGS as f32).max(16.0);

        if max_radius >= 70.0 && (root_id as usize) < tree.nodes.len() {
            let root_seed = resolve_stable(root_id, stable_ids);
            self.build_ring(
                tree,
                root_id,
                0,
                MAX_RINGS as u8,
                -FRAC_PI_2,
                -FRAC_PI_2 + TAU,
                self.hub_radius,
                ring_thickness,
                metric,
                show_free_space,
                root_seed,
                stable_ids,
            );
        }

        self.key = Some(key);
    }

    /// Hit-test pointer position relative to `center`. Returns `None` if inside hub or outside chart.
    pub fn hit_test(&self, pos: Pos2, center: Pos2) -> Option<&SunburstArc> {
        let dx = pos.x - center.x;
        let dy = pos.y - center.y;
        let r = (dx * dx + dy * dy).sqrt();
        if r < self.hub_radius {
            return None;
        }
        // Normalize angle to [-PI/2, -PI/2 + TAU)
        let mut angle = dy.atan2(dx);
        if angle < -FRAC_PI_2 {
            angle += TAU;
        }
        self.arcs.iter().find(|arc| {
            r >= arc.r_inner && r <= arc.r_outer && angle >= arc.angle_start && angle <= arc.angle_end
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn build_ring(
        &mut self,
        tree: &DiskTree,
        parent_id: u32,
        depth: u8,
        max_rings: u8,
        start_angle: f32,
        end_angle: f32,
        hub_r: f32,
        ring_w: f32,
        metric: SizeMetric,
        show_free_space: bool,
        top_seed: u32,
        stable_ids: Option<&[u32]>,
    ) {
        if depth >= max_rings || self.arcs.len() > 1500 {
            return;
        }
        let span = end_angle - start_angle;
        if span < 0.022 {
            return;
        }

        let mut items: Vec<(u32, f64)> = Vec::with_capacity(32);
        let mut total_size: f64 = 0.0;
        for child_id in tree.children(parent_id) {
            let sz = tree.nodes[child_id as usize].metric_size(metric) as f64;
            if sz <= 0.0 {
                break;
            }
            items.push((child_id, sz));
            total_size += sz;
        }

        if depth == 0 && parent_id == 0 && show_free_space {
            let (free_b, unaccounted_b) = tree.virtual_volume_blocks(metric);
            let mut added = false;
            if free_b > 0 {
                items.push((VIRTUAL_FREE, free_b as f64));
                total_size += free_b as f64;
                added = true;
            }
            if unaccounted_b > 0 {
                items.push((VIRTUAL_UNACCOUNTED, unaccounted_b as f64));
                total_size += unaccounted_b as f64;
                added = true;
            }
            if added {
                items.sort_unstable_by(|a, b| b.1.total_cmp(&a.1));
            }
        }

        if total_size <= 0.0 {
            return;
        }

        let r_inner = hub_r + (depth as f32) * ring_w + 2.0;
        let r_outer = hub_r + ((depth + 1) as f32) * ring_w - 2.0;

        let mut cursor = start_angle;
        let min_angle = if depth == 0 { 0.014 } else { 0.020 };

        for (child_id, sz) in items {
            let frac = (sz / total_size) as f32;
            let arc_span = span * frac;
            if arc_span < min_angle {
                break;
            }

            let a0 = cursor;
            let a1 = (cursor + arc_span).min(end_angle);
            cursor = a1;

            if is_virtual_node(child_id) {
                self.arcs.push(SunburstArc {
                    node_id: child_id,
                    depth,
                    angle_start: a0,
                    angle_end: a1,
                    r_inner,
                    r_outer,
                    is_dir: false,
                    color_seed: child_id,
                });
                continue;
            }

            let node = &tree.nodes[child_id as usize];
            let stable = resolve_stable(child_id, stable_ids);
            let seed = if depth == 0 { stable } else { top_seed };
            let is_dir = node.is_dir();

            self.arcs.push(SunburstArc {
                node_id: child_id,
                depth,
                angle_start: a0,
                angle_end: a1,
                r_inner,
                r_outer,
                is_dir,
                color_seed: seed,
            });

            if is_dir && depth + 1 < max_rings {
                self.build_ring(
                    tree,
                    child_id,
                    depth + 1,
                    max_rings,
                    a0,
                    a1,
                    hub_r,
                    ring_w,
                    metric,
                    false,
                    seed,
                    stable_ids,
                );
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
