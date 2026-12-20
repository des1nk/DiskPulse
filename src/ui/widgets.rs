use std::f32::consts::TAU;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Response, Sense, Shape, Stroke,
    StrokeKind, Vec2,
};

use crate::viz::{with_alpha, ThemeTokens};

/// Shared uniform height for all Topbar & Navbar buttons so every icon and label aligns perfectly.
pub const BAR_BTN_H: f32 = 28.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorIcon {
    Sidebar,
    Back,
    Forward,
    Up,
    Refresh,
    Sun,
    Moon,
}

/// Pixel-perfect square/pill button with mathematically centered custom vector icon.
pub fn vector_icon_button(
    ui: &mut egui::Ui,
    kind: VectorIcon,
    active: bool,
    enabled: bool,
    tokens: &ThemeTokens,
) -> Response {
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, BAR_BTN_H), sense);
    let painter = ui.painter_at(rect);

    let (bg, border, fg) = if !enabled {
        (
            with_alpha(tokens.bg_elevated, 120),
            with_alpha(tokens.border, 120),
            with_alpha(tokens.text_muted, 110),
        )
    } else if active {
        (tokens.accent, tokens.accent, Color32::WHITE)
    } else if resp.hovered() {
        (tokens.bg_hover, tokens.accent, tokens.text_primary)
    } else {
        (tokens.bg_elevated, tokens.border, tokens.text_primary)
    };

    painter.rect_filled(rect, CornerRadius::same(6), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );

    let c = rect.center();
    let stroke = Stroke::new(1.6_f32, fg);

    match kind {
        VectorIcon::Sidebar => {
            for dy in [-4.0_f32, 0.0, 4.0] {
                painter.line_segment(
                    [Pos2::new(c.x - 5.5, c.y + dy), Pos2::new(c.x + 5.5, c.y + dy)],
                    stroke,
                );
            }
        }
        VectorIcon::Back => {
            painter.line_segment([Pos2::new(c.x + 5.0, c.y), Pos2::new(c.x - 4.5, c.y)], stroke);
            painter.line_segment(
                [Pos2::new(c.x - 0.5, c.y - 4.2), Pos2::new(c.x - 4.7, c.y)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x - 0.5, c.y + 4.2), Pos2::new(c.x - 4.7, c.y)],
                stroke,
            );
        }
        VectorIcon::Forward => {
            painter.line_segment([Pos2::new(c.x - 5.0, c.y), Pos2::new(c.x + 4.5, c.y)], stroke);
            painter.line_segment(
                [Pos2::new(c.x + 0.5, c.y - 4.2), Pos2::new(c.x + 4.7, c.y)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x + 0.5, c.y + 4.2), Pos2::new(c.x + 4.7, c.y)],
                stroke,
            );
        }
        VectorIcon::Up => {
            painter.line_segment([Pos2::new(c.x, c.y + 5.0), Pos2::new(c.x, c.y - 4.5)], stroke);
            painter.line_segment(
                [Pos2::new(c.x - 4.2, c.y - 0.5), Pos2::new(c.x, c.y - 4.7)],
                stroke,
            );
            painter.line_segment(
                [Pos2::new(c.x + 4.2, c.y - 0.5), Pos2::new(c.x, c.y - 4.7)],
                stroke,
            );
        }
        VectorIcon::Refresh => {
            // Crisp 275-degree circular arc centered at `c` + arrowhead at top-right
            let r = 5.4_f32;
            let start_deg = -40.0_f32;
            let sweep_deg = 285.0_f32;
            let segs = 18;
            let mut pts = Vec::with_capacity(segs + 1);
            for i in 0..=segs {
                let rad = (start_deg + sweep_deg * (i as f32 / segs as f32)).to_radians();
                pts.push(Pos2::new(c.x + rad.cos() * r, c.y + rad.sin() * r));
            }
            painter.add(Shape::line(pts, stroke));

            // Arrowhead at the start of the arc (clockwise pointing right-down)
            let tip_rad = start_deg.to_radians();
            let tip = Pos2::new(c.x + tip_rad.cos() * r, c.y + tip_rad.sin() * r);
            let arrow = vec![
                Pos2::new(tip.x + 1.5, tip.y + 1.8),
                Pos2::new(tip.x + 1.2, tip.y - 3.6),
                Pos2::new(tip.x - 3.6, tip.y + 0.6),
            ];
            painter.add(Shape::convex_polygon(arrow, fg, Stroke::NONE));
        }
        VectorIcon::Sun => {
            painter.circle_stroke(c, 3.2, Stroke::new(1.5_f32, fg));
            for i in 0..8 {
                let a = (i as f32 / 8.0) * TAU;
                let (s, cs) = a.sin_cos();
                painter.line_segment(
                    [
                        Pos2::new(c.x + cs * 5.2, c.y + s * 5.2),
                        Pos2::new(c.x + cs * 6.8, c.y + s * 6.8),
                    ],
                    Stroke::new(1.4_f32, fg),
                );
            }
        }
        VectorIcon::Moon => {
            // Crisp crescent drawn cleanly with outer arc + inner offset circle mask matching button bg
            painter.circle_filled(c, 5.4, fg);
            painter.circle_filled(Pos2::new(c.x + 2.6, c.y - 1.8), 4.6, bg);
        }
    }

    resp
}

/// Pixel-centered drive pill (`C:`, `D:`, ...) with exact `BAR_BTN_H` height and subpixel-centered text.
pub fn drive_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: &ThemeTokens,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(36.0, BAR_BTN_H), Sense::click());
    let painter = ui.painter_at(rect);

    let (bg, border, fg) = if active {
        (tokens.accent, tokens.accent, Color32::WHITE)
    } else if resp.hovered() {
        (tokens.bg_hover, tokens.accent, tokens.text_primary)
    } else {
        (tokens.bg_elevated, tokens.border, tokens.text_primary)
    };

    painter.rect_filled(rect, CornerRadius::same(6), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    painter.text(
        Pos2::new(rect.center().x, rect.center().y),
        Align2::CENTER_CENTER,
        label,
        FontId::monospace(13.0),
        fg,
    );
    resp
}

/// Crisp segmented depth pill (`1x`, `2x`, `3x`) with exact vertical centering.
pub fn depth_pill_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    tokens: &ThemeTokens,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, BAR_BTN_H), Sense::click());
    let painter = ui.painter_at(rect);

    let (bg, border, fg) = if active {
        (tokens.accent, tokens.accent, Color32::WHITE)
    } else if resp.hovered() {
        (tokens.bg_hover, tokens.accent, tokens.text_primary)
    } else {
        (Color32::TRANSPARENT, Color32::TRANSPARENT, tokens.text_secondary)
    };

    if bg != Color32::TRANSPARENT {
        painter.rect_filled(rect, CornerRadius::same(6), bg);
    }
    if border != Color32::TRANSPARENT {
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
    }
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.0),
        fg,
    );
    resp
}
