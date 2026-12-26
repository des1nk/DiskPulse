use std::time::Instant;

use eframe::egui::{Pos2, Rect};
use rustc_hash::FxHashMap;

/// Smooth cubic ease-out (`0..1 -> 0..1`).
#[inline]
pub fn ease_out_cubic(t: f32) -> f32 {
    let inv = 1.0 - t.clamp(0.0, 1.0);
    1.0 - inv * inv * inv
}

/// Snappy exponential ease-out for crisp zoom transitions.
#[inline]
pub fn ease_out_expo(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x >= 1.0 {
        1.0
    } else {
        1.0 - 2.0f32.powf(-9.0 * x)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ZoomDirection {
    /// Drilling down into a child folder: tile expands to fill the canvas.
    In,
    /// Stepping back up to parent: canvas contracts smoothly back to the child's rect.
    Out,
}

/// Smooth rect-to-rect animated drill-down transition for the Treemap canvas.
#[derive(Clone, Debug)]
pub struct ZoomTransition {
    pub started_at: Instant,
    pub duration_secs: f32,
    pub origin_rect: Rect,
    pub direction: ZoomDirection,
}

impl ZoomTransition {
    pub fn start(origin_rect: Rect, direction: ZoomDirection) -> Self {
        Self {
            started_at: Instant::now(),
            duration_secs: 0.25,
            origin_rect,
            direction,
        }
    }

    /// Raw progress `0.0..=1.0`.
    pub fn progress(&self) -> f32 {
        let dt = self.started_at.elapsed().as_secs_f32();
        (dt / self.duration_secs).clamp(0.0, 1.0)
    }

    pub fn is_finished(&self) -> bool {
        self.progress() >= 1.0
    }

    /// Map a final layout `tile_rect` (computed inside `canvas`) to its interpolated screen rect.
    pub fn transform_rect(&self, tile_rect: Rect, canvas: Rect) -> Rect {
        let p = ease_out_expo(self.progress());
        let w = canvas.width().max(1.0);
        let h = canvas.height().max(1.0);

        let container = match self.direction {
            ZoomDirection::In => lerp_rect(self.origin_rect, canvas, p),
            ZoomDirection::Out => {
                // Start zoomed-in slightly (1.06x) and settle cleanly into `canvas`
                let expanded = Rect::from_center_size(canvas.center(), canvas.size() * 1.06);
                lerp_rect(expanded, canvas, p)
            }
        };

        let u0 = (tile_rect.min.x - canvas.min.x) / w;
        let v0 = (tile_rect.min.y - canvas.min.y) / h;
        let u1 = (tile_rect.max.x - canvas.min.x) / w;
        let v1 = (tile_rect.max.y - canvas.min.y) / h;

        Rect::from_min_max(
            Pos2::new(
                container.min.x + u0 * container.width(),
                container.min.y + v0 * container.height(),
            ),
            Pos2::new(
                container.min.x + u1 * container.width(),
                container.min.y + v1 * container.height(),
            ),
        )
    }

    /// Opacity ramp for newly revealed inner details during zoom-in.
    pub fn content_alpha(&self) -> f32 {
        let p = ease_out_cubic(self.progress());
        0.35 + 0.65 * p
    }
}

#[inline]
pub fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    let k = t.clamp(0.0, 1.0);
    Rect::from_min_max(
        Pos2::new(
            a.min.x + (b.min.x - a.min.x) * k,
            a.min.y + (b.min.y - a.min.y) * k,
        ),
        Pos2::new(
            a.max.x + (b.max.x - a.max.x) * k,
            a.max.y + (b.max.y - a.max.y) * k,
        ),
    )
}

/// Smoothly interpolates hover glow & highlight frame position across tiles.
#[derive(Clone, Debug)]
pub struct HoverTracker {
    pub current_node: Option<u32>,
    pub smooth_rect: Option<Rect>,
    pub intensity: f32,
    last_frame: Instant,
}

impl Default for HoverTracker {
    fn default() -> Self {
        Self {
            current_node: None,
            smooth_rect: None,
            intensity: 0.0,
            last_frame: Instant::now(),
        }
    }
}

impl HoverTracker {
    /// Update hover state for this frame; returns `true` if animation is still active (needs repaint).
    pub fn update(&mut self, target_node: Option<u32>, target_rect: Option<Rect>) -> bool {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;

        let mut animating = false;
        let speed = 1.0 - (-22.0 * dt).exp();

        if let (Some(node), Some(trect)) = (target_node, target_rect) {
            self.current_node = Some(node);
            if let Some(prev) = self.smooth_rect {
                let next = lerp_rect(prev, trect, speed);
                let delta = (next.min - trect.min).length() + (next.max - trect.max).length();
                if delta > 0.4 {
                    self.smooth_rect = Some(next);
                    animating = true;
                } else {
                    self.smooth_rect = Some(trect);
                }
            } else {
                self.smooth_rect = Some(trect);
            }

            if self.intensity < 0.995 {
                self.intensity = (self.intensity + (1.0 - self.intensity) * speed).min(1.0);
                animating = true;
            } else {
                self.intensity = 1.0;
            }
        } else {
            self.current_node = None;
            if self.intensity > 0.01 {
                self.intensity = (self.intensity * (1.0 - speed)).max(0.0);
                animating = true;
            } else {
                self.intensity = 0.0;
                self.smooth_rect = None;
            }
        }
        animating
    }
}

/// Smoothly interpolates tile rects during live scanning updates so tiles visibly grow & glide in real time!
#[derive(Default)]
pub struct LiveTileMorph {
    displayed: FxHashMap<u32, Rect>,
    last_frame: Option<Instant>,
}

impl LiveTileMorph {
    pub fn reset(&mut self) {
        self.displayed.clear();
        self.displayed.shrink_to_fit();
        self.last_frame = None;
    }

    /// Current visually displayed rect of a tile (for pixel-accurate live hit-testing & hover glow).
    #[inline]
    pub fn visual_rect(&self, stable_id: u32, fallback: Rect) -> Rect {
        self.displayed.get(&stable_id).copied().unwrap_or(fallback)
    }

    /// Advance smooth interpolation for a live tile; returns `(screen_rect, still_moving)`.
    pub fn step_tile(&mut self, node_id: u32, target: Rect, dt: f32) -> (Rect, bool) {
        let speed = 1.0 - (-16.0 * dt).exp();
        if let Some(prev) = self.displayed.get_mut(&node_id) {
            let next = lerp_rect(*prev, target, speed);
            let delta = (next.min - target.min).length() + (next.max - target.max).length();
            if delta > 0.6 {
                *prev = next;
                (next, true)
            } else {
                *prev = target;
                (target, false)
            }
        } else {
            // Newly discovered tile smoothly grows from 65% around its center!
            let seed = Rect::from_center_size(target.center(), target.size() * 0.65);
            let next = lerp_rect(seed, target, speed);
            self.displayed.insert(node_id, next);
            (next, true)
        }
    }

    pub fn begin_frame(&mut self) -> f32 {
        let now = Instant::now();
        let dt = self
            .last_frame
            .map(|prev| now.duration_since(prev).as_secs_f32().clamp(0.004, 0.05))
            .unwrap_or(0.016);
        self.last_frame = Some(now);
        dt
    }

    pub fn prune_if_large(&mut self) {
        if self.displayed.len() > 4000 {
            self.displayed.clear();
        }
    }
}
