use std::f32::consts::TAU;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke,
    StrokeKind, Vec2,
};

use crate::viz::{with_alpha, ThemeTokens};

/// Shared uniform height for all Topbar & Navbar buttons so every icon and label aligns perfectly.
pub const BAR_BTN_H: f32 = 28.0;

/// Procedural cross-system vector icons drawn directly via GPU geometry.
/// 100% immune to missing-glyph tofu boxes or baseline drift across Windows 10, 11, Server & LTSC!
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VectorIcon {
    Sidebar,
    Back,
    Forward,
    Up,
    Refresh,
    Sun,
    Moon,
    Folder,
    FolderOpen,
    Network,
    Treemap,
    Sunburst,
    TopFiles,
    Metric,
    Bolt,
    Download,
    ReportHtml,
    Search,
    Terminal,
    Copy,
    Info,
    Trash,
    Warning,
    Check,
    Stop,
    Close,
    Drive,
    Clock,
    Pin,
    Compare,
}

/// Paint a crisp, mathematically centered procedural vector icon at `center` with `bg_mask`
/// (used only by `Moon` crescent cutout). `scale` defaults to `1.0` (~12-13px visual size).
pub fn draw_vector_icon(
    painter: &egui::Painter,
    center: Pos2,
    kind: VectorIcon,
    color: Color32,
    bg_mask: Color32,
    scale: f32,
) {
    let c = center;
    let s = scale;
    let stroke = Stroke::new((1.5 * s).clamp(1.1, 2.4), color);
    let thin = Stroke::new((1.25 * s).clamp(1.0, 2.0), color);

    match kind {
        VectorIcon::Sidebar => {
            for dy in [-4.0_f32, 0.0, 4.0] {
                painter.line_segment(
                    [Pos2::new(c.x - 5.5 * s, c.y + dy * s), Pos2::new(c.x + 5.5 * s, c.y + dy * s)],
                    stroke,
                );
            }
        }
        VectorIcon::Back => {
            painter.line_segment([Pos2::new(c.x + 5.0 * s, c.y), Pos2::new(c.x - 4.5 * s, c.y)], stroke);
            painter.line_segment([Pos2::new(c.x - 0.5 * s, c.y - 4.2 * s), Pos2::new(c.x - 4.7 * s, c.y)], stroke);
            painter.line_segment([Pos2::new(c.x - 0.5 * s, c.y + 4.2 * s), Pos2::new(c.x - 4.7 * s, c.y)], stroke);
        }
        VectorIcon::Forward => {
            painter.line_segment([Pos2::new(c.x - 5.0 * s, c.y), Pos2::new(c.x + 4.5 * s, c.y)], stroke);
            painter.line_segment([Pos2::new(c.x + 0.5 * s, c.y - 4.2 * s), Pos2::new(c.x + 4.7 * s, c.y)], stroke);
            painter.line_segment([Pos2::new(c.x + 0.5 * s, c.y + 4.2 * s), Pos2::new(c.x + 4.7 * s, c.y)], stroke);
        }
        VectorIcon::Up => {
            painter.line_segment([Pos2::new(c.x, c.y + 5.0 * s), Pos2::new(c.x, c.y - 4.5 * s)], stroke);
            painter.line_segment([Pos2::new(c.x - 4.2 * s, c.y - 0.5 * s), Pos2::new(c.x, c.y - 4.7 * s)], stroke);
            painter.line_segment([Pos2::new(c.x + 4.2 * s, c.y - 0.5 * s), Pos2::new(c.x, c.y - 4.7 * s)], stroke);
        }
        VectorIcon::Refresh => {
            let r = 5.2 * s;
            let start_deg = -40.0_f32;
            let sweep_deg = 285.0_f32;
            let segs = 18;
            let mut pts = Vec::with_capacity(segs + 1);
            for i in 0..=segs {
                let rad = (start_deg + sweep_deg * (i as f32 / segs as f32)).to_radians();
                pts.push(Pos2::new(c.x + rad.cos() * r, c.y + rad.sin() * r));
            }
            painter.add(Shape::line(pts, stroke));
            let tip_rad = start_deg.to_radians();
            let tip = Pos2::new(c.x + tip_rad.cos() * r, c.y + tip_rad.sin() * r);
            let arrow = vec![
                Pos2::new(tip.x + 1.5 * s, tip.y + 1.8 * s),
                Pos2::new(tip.x + 1.2 * s, tip.y - 3.5 * s),
                Pos2::new(tip.x - 3.5 * s, tip.y + 0.6 * s),
            ];
            painter.add(Shape::convex_polygon(arrow, color, Stroke::NONE));
        }
        VectorIcon::Sun => {
            painter.circle_stroke(c, 3.1 * s, stroke);
            for i in 0..8 {
                let a = (i as f32 / 8.0) * TAU;
                let (sn, cs) = a.sin_cos();
                painter.line_segment(
                    [
                        Pos2::new(c.x + cs * 5.0 * s, c.y + sn * 5.0 * s),
                        Pos2::new(c.x + cs * 6.6 * s, c.y + sn * 6.6 * s),
                    ],
                    thin,
                );
            }
        }
        VectorIcon::Moon => {
            painter.circle_filled(c, 5.2 * s, color);
            painter.circle_filled(Pos2::new(c.x + 2.5 * s, c.y - 1.7 * s), 4.4 * s, bg_mask);
        }
        VectorIcon::Folder | VectorIcon::FolderOpen => {
            // Classic sharp folder silhouette: top-left tab + rounded body
            let tab = Rect::from_min_max(
                Pos2::new(c.x - 5.6 * s, c.y - 4.6 * s),
                Pos2::new(c.x - 0.6 * s, c.y - 2.0 * s),
            );
            let body = Rect::from_min_max(
                Pos2::new(c.x - 5.6 * s, c.y - 2.5 * s),
                Pos2::new(c.x + 5.6 * s, c.y + 4.6 * s),
            );
            painter.rect_filled(tab, CornerRadius::same(1), color);
            painter.rect_stroke(body, CornerRadius::same(2), thin, StrokeKind::Inside);
            if kind == VectorIcon::FolderOpen {
                // Subtle diagonal front flap indicating open Explorer folder
                painter.line_segment(
                    [Pos2::new(c.x - 4.6 * s, c.y + 0.2 * s), Pos2::new(c.x + 4.8 * s, c.y + 0.2 * s)],
                    thin,
                );
            }
        }
        VectorIcon::Network => {
            // Crisp globe: circle + equator + vertical meridian
            let r = 5.4 * s;
            painter.circle_stroke(c, r, thin);
            painter.line_segment([Pos2::new(c.x - r, c.y), Pos2::new(c.x + r, c.y)], thin);
            painter.line_segment([Pos2::new(c.x, c.y - r), Pos2::new(c.x, c.y + r)], thin);
            // Elliptical meridian arcs approximated cleanly with 7 segments
            for sign in [-1.0_f32, 1.0] {
                let mut pts = Vec::with_capacity(9);
                for i in 0..=8 {
                    let t = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / 8.0);
                    pts.push(Pos2::new(c.x + sign * t.cos() * r * 0.52, c.y + t.sin() * r));
                }
                painter.add(Shape::line(pts, Stroke::new((1.05 * s).max(0.9), color)));
            }
        }
        VectorIcon::Treemap => {
            // 3 asymmetric treemap tiles inside a neat square
            let r1 = Rect::from_min_max(Pos2::new(c.x - 5.4 * s, c.y - 5.0 * s), Pos2::new(c.x + 0.4 * s, c.y + 5.0 * s));
            let r2 = Rect::from_min_max(Pos2::new(c.x + 1.6 * s, c.y - 5.0 * s), Pos2::new(c.x + 5.4 * s, c.y - 0.5 * s));
            let r3 = Rect::from_min_max(Pos2::new(c.x + 1.6 * s, c.y + 0.7 * s), Pos2::new(c.x + 5.4 * s, c.y + 5.0 * s));
            painter.rect_stroke(r1, CornerRadius::same(1), thin, StrokeKind::Inside);
            painter.rect_stroke(r2, CornerRadius::same(1), thin, StrokeKind::Inside);
            painter.rect_stroke(r3, CornerRadius::same(1), thin, StrokeKind::Inside);
        }
        VectorIcon::Sunburst => {
            painter.circle_stroke(c, 5.4 * s, thin);
            painter.circle_stroke(c, 2.3 * s, thin);
            painter.line_segment([Pos2::new(c.x, c.y - 5.4 * s), Pos2::new(c.x, c.y - 2.3 * s)], thin);
            painter.line_segment([Pos2::new(c.x + 2.3 * s, c.y), Pos2::new(c.x + 5.4 * s, c.y)], thin);
        }
        VectorIcon::TopFiles => {
            // 3 ranked horizontal bars (longest -> shortest)
            let bars = [(-3.6_f32, 5.2_f32), (0.0, 2.6), (3.6, 0.2)];
            for (dy, rx) in bars {
                painter.line_segment(
                    [Pos2::new(c.x - 5.2 * s, c.y + dy * s), Pos2::new(c.x + rx * s, c.y + dy * s)],
                    Stroke::new((1.9 * s).clamp(1.3, 2.6), color),
                );
            }
        }
        VectorIcon::Metric => {
            // 3 vertical equalizer/bar-chart columns
            let cols = [(-3.8_f32, 0.2_f32), (0.0, -4.6), (3.8, -2.0)];
            for (dx, top) in cols {
                painter.line_segment(
                    [Pos2::new(c.x + dx * s, c.y + 4.8 * s), Pos2::new(c.x + dx * s, c.y + top * s)],
                    Stroke::new((2.0 * s).clamp(1.4, 2.6), color),
                );
            }
        }
        VectorIcon::Bolt => {
            // Sharp lightning bolt
            let pts = vec![
                Pos2::new(c.x + 1.2 * s, c.y - 5.8 * s),
                Pos2::new(c.x - 4.0 * s, c.y + 0.6 * s),
                Pos2::new(c.x - 0.2 * s, c.y + 0.6 * s),
                Pos2::new(c.x - 1.4 * s, c.y + 5.8 * s),
                Pos2::new(c.x + 4.0 * s, c.y - 0.8 * s),
                Pos2::new(c.x + 0.2 * s, c.y - 0.8 * s),
            ];
            painter.add(Shape::line(
                pts.iter().copied().chain(std::iter::once(pts[0])).collect(),
                thin,
            ));
            // Filled center triangles for crispness at small sizes
            painter.add(Shape::convex_polygon(
                vec![pts[0], pts[1], pts[2]],
                color,
                Stroke::NONE,
            ));
            painter.add(Shape::convex_polygon(
                vec![pts[2], pts[3], pts[4], pts[5]],
                color,
                Stroke::NONE,
            ));
        }
        VectorIcon::Download => {
            painter.line_segment([Pos2::new(c.x, c.y - 5.0 * s), Pos2::new(c.x, c.y + 2.2 * s)], stroke);
            painter.line_segment([Pos2::new(c.x - 3.2 * s, c.y - 0.8 * s), Pos2::new(c.x, c.y + 2.5 * s)], stroke);
            painter.line_segment([Pos2::new(c.x + 3.2 * s, c.y - 0.8 * s), Pos2::new(c.x, c.y + 2.5 * s)], stroke);
            painter.line_segment([Pos2::new(c.x - 4.8 * s, c.y + 4.8 * s), Pos2::new(c.x + 4.8 * s, c.y + 4.8 * s)], stroke);
        }
        VectorIcon::ReportHtml => {
            // Document with folded corner & horizontal text lines
            let doc = Rect::from_min_max(
                Pos2::new(c.x - 4.5 * s, c.y - 5.4 * s),
                Pos2::new(c.x + 4.5 * s, c.y + 5.4 * s),
            );
            painter.rect_stroke(doc, CornerRadius::same(1), thin, StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x - 2.4 * s, c.y - 1.5 * s), Pos2::new(c.x + 2.4 * s, c.y - 1.5 * s)], thin);
            painter.line_segment([Pos2::new(c.x - 2.4 * s, c.y + 1.0 * s), Pos2::new(c.x + 2.4 * s, c.y + 1.0 * s)], thin);
            painter.line_segment([Pos2::new(c.x - 2.4 * s, c.y + 3.3 * s), Pos2::new(c.x + 0.8 * s, c.y + 3.3 * s)], thin);
        }
        VectorIcon::Search => {
            let lens = Pos2::new(c.x - 1.2 * s, c.y - 1.2 * s);
            painter.circle_stroke(lens, 3.8 * s, stroke);
            painter.line_segment(
                [Pos2::new(lens.x + 2.7 * s, lens.y + 2.7 * s), Pos2::new(c.x + 5.2 * s, c.y + 5.2 * s)],
                Stroke::new((1.8 * s).clamp(1.3, 2.5), color),
            );
        }
        VectorIcon::Terminal => {
            let box_r = Rect::from_min_max(
                Pos2::new(c.x - 5.6 * s, c.y - 4.4 * s),
                Pos2::new(c.x + 5.6 * s, c.y + 4.4 * s),
            );
            painter.rect_stroke(box_r, CornerRadius::same(2), thin, StrokeKind::Inside);
            // `>_` prompt
            painter.line_segment([Pos2::new(c.x - 3.4 * s, c.y - 1.8 * s), Pos2::new(c.x - 1.0 * s, c.y)], thin);
            painter.line_segment([Pos2::new(c.x - 3.4 * s, c.y + 1.8 * s), Pos2::new(c.x - 1.0 * s, c.y)], thin);
            painter.line_segment([Pos2::new(c.x + 0.6 * s, c.y + 1.8 * s), Pos2::new(c.x + 3.4 * s, c.y + 1.8 * s)], thin);
        }
        VectorIcon::Copy => {
            let back = Rect::from_min_max(
                Pos2::new(c.x - 4.6 * s, c.y - 5.0 * s),
                Pos2::new(c.x + 2.0 * s, c.y + 2.4 * s),
            );
            let front = Rect::from_min_max(
                Pos2::new(c.x - 1.6 * s, c.y - 2.0 * s),
                Pos2::new(c.x + 4.8 * s, c.y + 5.2 * s),
            );
            painter.rect_stroke(back, CornerRadius::same(1), thin, StrokeKind::Inside);
            painter.rect_filled(front, CornerRadius::same(1), bg_mask);
            painter.rect_stroke(front, CornerRadius::same(1), thin, StrokeKind::Inside);
        }
        VectorIcon::Info => {
            painter.circle_stroke(c, 5.4 * s, thin);
            painter.circle_filled(Pos2::new(c.x, c.y - 2.5 * s), 0.9 * s, color);
            painter.line_segment([Pos2::new(c.x, c.y - 0.4 * s), Pos2::new(c.x, c.y + 3.2 * s)], stroke);
        }
        VectorIcon::Trash => {
            // Lid + handle + tapered bin
            painter.line_segment([Pos2::new(c.x - 4.8 * s, c.y - 3.4 * s), Pos2::new(c.x + 4.8 * s, c.y - 3.4 * s)], thin);
            painter.line_segment([Pos2::new(c.x - 1.8 * s, c.y - 5.0 * s), Pos2::new(c.x + 1.8 * s, c.y - 5.0 * s)], thin);
            let bin = Rect::from_min_max(
                Pos2::new(c.x - 3.6 * s, c.y - 3.2 * s),
                Pos2::new(c.x + 3.6 * s, c.y + 5.0 * s),
            );
            painter.rect_stroke(bin, CornerRadius::same(1), thin, StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x - 1.2 * s, c.y - 1.2 * s), Pos2::new(c.x - 1.2 * s, c.y + 3.0 * s)], thin);
            painter.line_segment([Pos2::new(c.x + 1.2 * s, c.y - 1.2 * s), Pos2::new(c.x + 1.2 * s, c.y + 3.0 * s)], thin);
        }
        VectorIcon::Warning => {
            let tri = vec![
                Pos2::new(c.x, c.y - 5.4 * s),
                Pos2::new(c.x + 5.8 * s, c.y + 4.6 * s),
                Pos2::new(c.x - 5.8 * s, c.y + 4.6 * s),
            ];
            painter.add(Shape::closed_line(tri, thin));
            painter.line_segment([Pos2::new(c.x, c.y - 2.0 * s), Pos2::new(c.x, c.y + 1.2 * s)], stroke);
            painter.circle_filled(Pos2::new(c.x, c.y + 3.1 * s), 0.85 * s, color);
        }
        VectorIcon::Check => {
            painter.line_segment([Pos2::new(c.x - 4.8 * s, c.y + 0.2 * s), Pos2::new(c.x - 1.2 * s, c.y + 3.8 * s)], stroke);
            painter.line_segment([Pos2::new(c.x - 1.2 * s, c.y + 3.8 * s), Pos2::new(c.x + 5.0 * s, c.y - 3.8 * s)], stroke);
        }
        VectorIcon::Stop => {
            let sq = Rect::from_center_size(c, Vec2::splat(7.2 * s));
            painter.rect_filled(sq, CornerRadius::same(1), color);
        }
        VectorIcon::Close => {
            painter.line_segment([Pos2::new(c.x - 3.6 * s, c.y - 3.6 * s), Pos2::new(c.x + 3.6 * s, c.y + 3.6 * s)], stroke);
            painter.line_segment([Pos2::new(c.x + 3.6 * s, c.y - 3.6 * s), Pos2::new(c.x - 3.6 * s, c.y + 3.6 * s)], stroke);
        }
        VectorIcon::Drive => {
            let r = Rect::from_min_max(
                Pos2::new(c.x - 5.4 * s, c.y - 3.6 * s),
                Pos2::new(c.x + 5.4 * s, c.y + 3.6 * s),
            );
            painter.rect_stroke(r, CornerRadius::same(2), thin, StrokeKind::Inside);
            painter.line_segment([Pos2::new(c.x - 5.2 * s, c.y + 0.8 * s), Pos2::new(c.x + 5.2 * s, c.y + 0.8 * s)], thin);
            painter.circle_filled(Pos2::new(c.x + 3.0 * s, c.y + 2.2 * s), 0.9 * s, color);
        }
        VectorIcon::Clock => {
            painter.circle_stroke(c, 5.3 * s, thin);
            painter.line_segment([c, Pos2::new(c.x, c.y - 3.3 * s)], stroke);
            painter.line_segment([c, Pos2::new(c.x + 2.7 * s, c.y + 1.5 * s)], stroke);
        }
        VectorIcon::Pin => {
            // Crisp snapshot camera / frame with center lens dot
            let body = Rect::from_min_max(
                Pos2::new(c.x - 5.4 * s, c.y - 3.2 * s),
                Pos2::new(c.x + 5.4 * s, c.y + 4.4 * s),
            );
            let top_cap = Rect::from_min_max(
                Pos2::new(c.x - 2.3 * s, c.y - 5.0 * s),
                Pos2::new(c.x + 2.3 * s, c.y - 3.0 * s),
            );
            painter.rect_filled(top_cap, CornerRadius::same(1), color);
            painter.rect_stroke(body, CornerRadius::same(2), thin, StrokeKind::Inside);
            painter.circle_stroke(Pos2::new(c.x, c.y + 0.6 * s), 2.1 * s, thin);
        }
        VectorIcon::Compare => {
            // Crisp mathematical Delta (Δ) triangle for Before/After Diff mode
            let tri = vec![
                Pos2::new(c.x, c.y - 5.2 * s),
                Pos2::new(c.x + 5.6 * s, c.y + 4.6 * s),
                Pos2::new(c.x - 5.6 * s, c.y + 4.6 * s),
            ];
            painter.add(Shape::closed_line(tri, stroke));
        }
    }
}

/// Visual tone for `icon_label_button`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PillTone {
    Normal,
    Active,
    WarningOutline,
    SuccessFilled,
    DangerFilled,
}

/// Crisp, mathematically aligned toolbar/modal button with a custom vector icon + optional label.
/// Always uses exact `BAR_BTN_H` height and pixel-centered icon + baseline-centered text on ALL Windows versions!
pub fn icon_label_button(
    ui: &mut egui::Ui,
    icon: VectorIcon,
    label: Option<&str>,
    tone: PillTone,
    tokens: &ThemeTokens,
) -> Response {
    let font = FontId::proportional(12.0);
    let text_galley = label.filter(|s| !s.is_empty()).map(|s| {
        ui.painter()
            .layout_no_wrap(s.to_owned(), font.clone(), Color32::WHITE)
    });

    let pad_x = if text_galley.is_some() { 9.0 } else { 0.0 };
    let icon_slot = 14.0;
    let gap = if text_galley.is_some() { 5.0 } else { 0.0 };
    let text_w = text_galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let total_w = if text_galley.is_some() {
        (pad_x * 2.0 + icon_slot + gap + text_w).ceil()
    } else {
        30.0
    };

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, BAR_BTN_H), Sense::click());
    let painter = ui.painter_at(rect);

    let (bg, border, icon_col, text_col) = match tone {
        PillTone::Active => (tokens.accent, tokens.accent, Color32::WHITE, Color32::WHITE),
        PillTone::WarningOutline => {
            let bg = if resp.hovered() {
                Color32::from_rgba_unmultiplied(245, 178, 66, 42)
            } else {
                Color32::from_rgba_unmultiplied(245, 178, 66, 22)
            };
            (bg, tokens.warning, tokens.warning, tokens.warning)
        }
        PillTone::SuccessFilled => {
            let bg = if resp.hovered() {
                crate::viz::lighten(tokens.success, 0.08)
            } else {
                tokens.success
            };
            (bg, bg, Color32::WHITE, Color32::WHITE)
        }
        PillTone::DangerFilled => {
            let bg = if resp.hovered() {
                crate::viz::lighten(tokens.danger, 0.08)
            } else {
                tokens.danger
            };
            (bg, bg, Color32::WHITE, Color32::WHITE)
        }
        PillTone::Normal => {
            if resp.hovered() {
                (tokens.bg_hover, tokens.accent, tokens.text_primary, tokens.text_primary)
            } else {
                (tokens.bg_elevated, tokens.border, tokens.text_secondary, tokens.text_primary)
            }
        }
    };

    painter.rect_filled(rect, CornerRadius::same(6), bg);
    painter.rect_stroke(
        rect,
        CornerRadius::same(6),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );

    if let Some(galley) = text_galley {
        let icon_center = Pos2::new(rect.min.x + pad_x + icon_slot * 0.5, rect.center().y);
        draw_vector_icon(&painter, icon_center, icon, icon_col, bg, 0.92);
        let text_pos = Pos2::new(
            rect.min.x + pad_x + icon_slot + gap,
            rect.center().y - galley.size().y * 0.5,
        );
        // Re-layout with exact text_col (galley color)
        painter.text(
            Pos2::new(text_pos.x, rect.center().y),
            Align2::LEFT_CENTER,
            label.unwrap_or(""),
            font,
            text_col,
        );
    } else {
        draw_vector_icon(&painter, rect.center(), icon, icon_col, bg, 0.96);
    }

    resp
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
            with_alpha(tokens.bg_elevated, 150),
            with_alpha(tokens.border, 150),
            with_alpha(tokens.text_muted, 160),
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

    draw_vector_icon(&painter, rect.center(), kind, fg, bg, 1.0);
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
        rect.center(),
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
