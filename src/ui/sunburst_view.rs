use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Sense, Shape, Stroke, Vec2,
};

use crate::model::{
    format_bytes, format_count, is_collapsed_node, is_synthetic_node, is_virtual_node,
    DiffSnapshot, DiskTree, FileCategory, ParsedQuery, SizeMetric, VIRTUAL_COLLAPSED, VIRTUAL_FREE,
};
use crate::viz::{
    age_heatmap_color, category_color, darken, diff_delta_color, lighten,
    palette::folder_container_color, with_alpha, ColorMode, SunburstCache, ThemeMode, ThemeTokens,
};

use super::treemap_view::{elide_text, paint_rich_tooltip, CanvasAction};

pub struct SunburstViewParams<'a> {
    pub tree: &'a DiskTree,
    pub current_root: u32,
    pub metric: SizeMetric,
    pub generation: u64,
    pub tokens: &'a ThemeTokens,
    pub selected_node: Option<u32>,
    pub external_hover: Option<u32>,
    pub filter_category: Option<FileCategory>,
    pub search_query: &'a str,
    pub show_free_space: bool,
    pub is_live_scanning: bool,
    pub suppress_tooltip: bool,
    pub stable_ids: Option<&'a [u32]>,
    pub color_mode: ColorMode,
    pub today_days: u16,
    pub diff_snapshot: Option<&'a DiffSnapshot>,
}

/// Render the interactive concentric Radial Sunburst Chart (DaisyDisk-style).
pub fn show_sunburst_canvas(
    ui: &mut egui::Ui,
    cache: &mut SunburstCache,
    params: &SunburstViewParams<'_>,
) -> Vec<CanvasAction> {
    let mut actions = Vec::new();
    let avail = ui.available_size();
    let (canvas_rect, response) = ui.allocate_exact_size(
        Vec2::new(avail.x.max(120.0), avail.y.max(120.0)),
        Sense::click(),
    );

    let center = canvas_rect.center();
    let max_radius = (canvas_rect.width().min(canvas_rect.height()) * 0.46).max(60.0);

    cache.ensure_layout(
        params.tree,
        params.current_root,
        max_radius,
        params.metric,
        params.show_free_space,
        params.generation,
        params.stable_ids,
    );

    let pointer_pos = response.hover_pos();
    let hovered_arc = pointer_pos.and_then(|p| cache.hit_test(p, center)).copied();
    let hovered_hub = pointer_pos
        .map(|p| p.distance(center) < cache.hub_radius)
        .unwrap_or(false);

    let hovered_node_id = hovered_arc.map(|a| a.node_id);
    if response.hovered() {
        actions.push(CanvasAction::Hover(hovered_node_id));
    }
    let highlight_node = hovered_node_id.or(params.external_hover);

    if response.clicked() {
        let click_pos = response.interact_pointer_pos().or(pointer_pos);
        let click_arc = click_pos.and_then(|p| cache.hit_test(p, center)).copied();
        let click_hub = click_pos
            .map(|p| p.distance(center) < cache.hub_radius)
            .unwrap_or(false);
        if let Some(arc) = click_arc {
            if is_collapsed_node(arc.node_id) {
                if let Some(grp) = cache.collapsed_info(&arc).copied() {
                    if grp.parent_id != params.current_root
                        && (grp.parent_id as usize) < params.tree.nodes.len()
                    {
                        actions.push(CanvasAction::DrillDown {
                            node_id: grp.parent_id,
                            origin_rect: None,
                        });
                    } else if grp.first_hidden_node != crate::model::NONE
                        && (grp.first_hidden_node as usize) < params.tree.nodes.len()
                    {
                        actions.push(CanvasAction::Select(grp.first_hidden_node));
                    }
                }
            } else if !is_virtual_node(arc.node_id) {
                if arc.is_dir {
                    actions.push(CanvasAction::DrillDown {
                        node_id: arc.node_id,
                        origin_rect: None,
                    });
                } else {
                    actions.push(CanvasAction::Select(arc.node_id));
                }
            }
        } else if click_hub && params.current_root != 0 {
            actions.push(CanvasAction::GoUp);
        }
    }

    // Right click opens our dedicated vertical context menu
    if response.secondary_clicked() {
        let pos = response
            .interact_pointer_pos()
            .or(pointer_pos)
            .unwrap_or(center);
        let target = cache
            .hit_test(pos, center)
            .map(|a| a.node_id)
            .filter(|&id| !is_synthetic_node(id) && (id as usize) < params.tree.nodes.len());
        if target.is_some() || params.current_root != 0 {
            actions.push(CanvasAction::OpenContextMenu {
                node_id: target,
                pos,
                allow_jump_to_map: false,
            });
        }
    }
    let arcs = &cache.arcs;

    let painter = ui.painter_at(canvas_rect);
    painter.rect_filled(canvas_rect, CornerRadius::same(8), params.tokens.bg_app);

    let mode = params.tokens.mode;
    let parsed_query = ParsedQuery::parse(params.search_query);
    let has_filter = params.filter_category.is_some() || !parsed_query.is_empty();
    let active_diff = params
        .diff_snapshot
        .filter(|s| s.matches_root(&params.tree.root_path));

    // Paint subtle concentric guide rings
    for ring in 1..=4 {
        let r = cache.hub_radius + (max_radius - cache.hub_radius) * (ring as f32 / 4.0);
        painter.circle_stroke(center, r, Stroke::new(1.0_f32, with_alpha(params.tokens.border, 90)));
    }

    // Paint all radial wedges
    for arc in arcs {
        let is_hov = highlight_node == Some(arc.node_id);
        let is_sel = params.selected_node == Some(arc.node_id);

        if is_virtual_node(arc.node_id) {
            let is_free = arc.node_id == VIRTUAL_FREE;
            let mut col = if is_free {
                Color32::from_rgba_unmultiplied(56, 201, 134, 65)
            } else {
                Color32::from_rgba_unmultiplied(245, 178, 66, 75)
            };
            if is_hov {
                col = lighten(col, 0.2);
            }
            let r_out = if is_hov { arc.r_outer + 5.0 } else { arc.r_outer };
            let stroke = if is_hov {
                Stroke::new(1.8_f32, Color32::WHITE)
            } else {
                Stroke::new(1.0_f32, params.tokens.bg_app)
            };
            paint_annular_wedge(&painter, center, arc.r_inner, r_out, arc.angle_start, arc.angle_end, col, stroke);
            let span = arc.angle_end - arc.angle_start;
            if span >= 0.34 {
                let mid_a = (arc.angle_start + arc.angle_end) * 0.5;
                let mid_r = (arc.r_inner + r_out) * 0.5;
                let pos = Pos2::new(center.x + mid_a.cos() * mid_r, center.y + mid_a.sin() * mid_r);
                painter.text(
                    pos,
                    Align2::CENTER_CENTER,
                    if is_free {
                        "Свободно"
                    } else if params.is_live_scanning {
                        "Сканируется..."
                    } else {
                        "Система"
                    },
                    FontId::proportional(10.5),
                    params.tokens.text_primary,
                );
            }
            continue;
        }

        if is_collapsed_node(arc.node_id) {
            let is_hov = hovered_arc
                .map(|h| h.node_id == VIRTUAL_COLLAPSED && h.collapsed_idx == arc.collapsed_idx)
                .unwrap_or(false);
            let mut col = match mode {
                ThemeMode::Dark => Color32::from_rgb(66, 78, 102),
                ThemeMode::Light => Color32::from_rgb(176, 188, 210),
            };
            if is_hov {
                col = lighten(col, 0.16);
            }
            let r_out = if is_hov { arc.r_outer + 5.0 } else { arc.r_outer };
            let stroke = if is_hov {
                Stroke::new(1.8_f32, Color32::WHITE)
            } else {
                Stroke::new(1.0_f32, params.tokens.bg_app)
            };
            paint_annular_wedge(&painter, center, arc.r_inner, r_out, arc.angle_start, arc.angle_end, col, stroke);
            let span = arc.angle_end - arc.angle_start;
            if span >= 0.34 {
                if let Some(grp) = cache.collapsed_info(arc) {
                    let mid_a = (arc.angle_start + arc.angle_end) * 0.5;
                    let mid_r = (arc.r_inner + r_out) * 0.5;
                    let pos = Pos2::new(center.x + mid_a.cos() * mid_r, center.y + mid_a.sin() * mid_r);
                    painter.text(
                        pos,
                        Align2::CENTER_CENTER,
                        format!("+{}", grp.hidden_count),
                        FontId::proportional(10.5),
                        params.tokens.text_primary,
                    );
                }
            }
            continue;
        }

        let node = &params.tree.nodes[arc.node_id as usize];
        let name = params.tree.node_name(arc.node_id);

        let matches_filter = if !has_filter {
            true
        } else {
            let cat_ok = params
                .filter_category
                .map(|fc| !node.is_dir() && node.category() == fc)
                .unwrap_or(true);
            let search_ok = parsed_query.is_empty()
                || parsed_query.matches_node(params.tree, arc.node_id, params.metric, params.today_days);
            cat_ok && search_ok
        };

        let mut col = match params.color_mode {
            ColorMode::Category => {
                if arc.is_dir {
                    let base = folder_container_color(arc.color_seed, arc.depth, mode);
                    lighten(base, 0.16)
                } else {
                    category_color(node.category(), mode)
                }
            }
            ColorMode::Age => age_heatmap_color(node.modified_days, params.today_days, mode),
            ColorMode::Diff => {
                if let Some(snap) = active_diff {
                    diff_delta_color(snap.delta_for(params.tree, arc.node_id), mode)
                } else {
                    category_color(node.category(), mode)
                }
            }
        };

        if has_filter && !matches_filter {
            col = match mode {
                ThemeMode::Dark => darken(col, 0.65),
                ThemeMode::Light => lighten(col, 0.55),
            };
        } else if is_hov {
            col = lighten(col, 0.18);
        }

        let r_in = arc.r_inner;
        let r_out = if is_hov { arc.r_outer + 5.0 } else { arc.r_outer };
        let stroke = if is_hov {
            Stroke::new(1.8_f32, Color32::WHITE)
        } else if is_sel {
            Stroke::new(2.0_f32, params.tokens.accent)
        } else {
            Stroke::new(1.0_f32, params.tokens.bg_app)
        };

        paint_annular_wedge(&painter, center, r_in, r_out, arc.angle_start, arc.angle_end, col, stroke);

        // Draw crisp radial label for large inner wedges
        let span = arc.angle_end - arc.angle_start;
        if arc.depth <= 1 && span >= 0.34 {
            let mid_a = (arc.angle_start + arc.angle_end) * 0.5;
            let mid_r = (r_in + r_out) * 0.5;
            let pos = Pos2::new(center.x + mid_a.cos() * mid_r, center.y + mid_a.sin() * mid_r);
            let label = elide_text(name, (r_out - r_in).max(46.0) * 1.4, 10.5);
            let luma =
                (0.299 * col.r() as f32 + 0.587 * col.g() as f32 + 0.114 * col.b() as f32) / 255.0;
            let lbl_col = if luma > 0.62 {
                Color32::from_rgb(20, 28, 44)
            } else {
                Color32::WHITE
            };
            painter.text(
                pos,
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(10.5),
                lbl_col,
            );
        }
    }

    // Paint interactive Center Hub
    let hub_fill = if hovered_hub && params.current_root != 0 {
        params.tokens.bg_hover
    } else {
        params.tokens.bg_card
    };
    painter.circle_filled(center, cache.hub_radius - 2.0, hub_fill);
    painter.circle_stroke(
        center,
        cache.hub_radius - 2.0,
        Stroke::new(
            1.5_f32,
            if hovered_hub && params.current_root != 0 {
                params.tokens.accent
            } else {
                params.tokens.border_strong
            },
        ),
    );

    // Center hub info (shows hovered item live, or current root folder)
    let display_id = highlight_node
        .filter(|&id| is_virtual_node(id) || (id as usize) < params.tree.nodes.len())
        .unwrap_or(params.current_root);
    let max_hub_w = cache.hub_radius * 1.65;
    let (hub_title, hub_size_str, hub_sub) = if let Some(h_arc) = hovered_arc.filter(|a| is_collapsed_node(a.node_id)) {
        if let Some(grp) = cache.collapsed_info(&h_arc) {
            (
                "Мелкие объекты".to_owned(),
                format_bytes(grp.total_bytes),
                format!("+ {} шт.", format_count(grp.hidden_count as u64)),
            )
        } else {
            (String::new(), String::new(), String::new())
        }
    } else if is_virtual_node(display_id) {
        let (free_b, unacc_b) = params.tree.virtual_volume_blocks(params.metric);
        if display_id == VIRTUAL_FREE {
            ("Свободно".to_owned(), format_bytes(free_b), "Свободное место".to_owned())
        } else if params.is_live_scanning {
            ("Сканируется".to_owned(), format_bytes(unacc_b), "Идёт обход диска...".to_owned())
        } else {
            ("Система".to_owned(), format_bytes(unacc_b), "Недоступно / VSS".to_owned())
        }
    } else if (display_id as usize) < params.tree.nodes.len() {
        let disp_node = &params.tree.nodes[display_id as usize];
        let disp_name = params.tree.node_name(display_id);
        let sub = if hovered_hub && params.current_root != 0 {
            "↑ Клик — наверх".to_owned()
        } else if disp_node.is_dir() {
            format!("{} файлов", format_count(disp_node.file_count as u64))
        } else {
            disp_node.category().label().to_owned()
        };
        (
            elide_text(disp_name, max_hub_w, 12.5),
            format_bytes(disp_node.metric_size(params.metric)),
            sub,
        )
    } else {
        (String::new(), String::new(), String::new())
    };

    painter.text(
        Pos2::new(center.x, center.y - 16.0),
        Align2::CENTER_CENTER,
        hub_title,
        FontId::proportional(12.5),
        params.tokens.text_primary,
    );
    painter.text(
        Pos2::new(center.x, center.y + 3.0),
        Align2::CENTER_CENTER,
        hub_size_str,
        FontId::monospace(14.0),
        params.tokens.accent,
    );
    painter.text(
        Pos2::new(center.x, center.y + 21.0),
        Align2::CENTER_CENTER,
        hub_sub,
        FontId::proportional(10.5),
        params.tokens.text_muted,
    );

    if !params.suppress_tooltip {
        if let (Some(arc), Some(ptr)) = (hovered_arc, pointer_pos) {
            if !is_collapsed_node(arc.node_id) {
                paint_rich_tooltip(
                    ui,
                    canvas_rect,
                    ptr,
                    params.tree,
                    params.current_root,
                    arc.node_id,
                    params.metric,
                    params.is_live_scanning,
                    params.today_days,
                    active_diff,
                    params.tokens,
                );
            }
        }
    }

    actions
}

#[allow(clippy::too_many_arguments)]
fn paint_annular_wedge(
    painter: &egui::Painter,
    center: Pos2,
    r_inner: f32,
    r_outer: f32,
    a0: f32,
    a1: f32,
    fill: Color32,
    stroke: Stroke,
) {
    let span = (a1 - a0).max(0.001);
    let steps = ((span * r_outer / 7.0).ceil() as usize).clamp(3, 48);

    // Subdivide convex quads cleanly into triangles via egui Mesh so concave rings NEVER distort!
    let mut mesh = egui::Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let a = a0 + span * t;
        let (sin, cos) = a.sin_cos();
        let p_in = Pos2::new(center.x + cos * r_inner, center.y + sin * r_inner);
        let p_out = Pos2::new(center.x + cos * r_outer, center.y + sin * r_outer);
        mesh.colored_vertex(p_in, fill);
        mesh.colored_vertex(p_out, fill);
    }
    for i in 0..steps {
        let base = (i * 2) as u32;
        mesh.add_triangle(base, base + 1, base + 3);
        mesh.add_triangle(base, base + 3, base + 2);
    }
    painter.add(Shape::mesh(mesh));

    // Crisp outer boundary stroke
    if stroke.width > 0.0 {
        let mut outline = Vec::with_capacity((steps + 1) * 2 + 1);
        for i in 0..=steps {
            let a = a0 + span * (i as f32 / steps as f32);
            outline.push(Pos2::new(center.x + a.cos() * r_outer, center.y + a.sin() * r_outer));
        }
        for i in (0..=steps).rev() {
            let a = a0 + span * (i as f32 / steps as f32);
            outline.push(Pos2::new(center.x + a.cos() * r_inner, center.y + a.sin() * r_inner));
        }
        painter.add(Shape::closed_line(outline, stroke));
    }
}
