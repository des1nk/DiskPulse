use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    Vec2,
};

use crate::model::{format_bytes, format_bytes_short, format_count, DiskTree, FileCategory, SizeMetric};
use crate::viz::{
    category_color, darken, lighten, palette::folder_container_color, with_alpha, HoverTracker,
    LiveTileMorph, ThemeMode, ThemeTokens, TreemapCache, ZoomTransition,
};

/// User actions triggered by interacting with the Treemap or Sunburst canvas.
#[derive(Clone, Debug)]
pub enum CanvasAction {
    DrillDown { node_id: u32, origin_rect: Option<Rect> },
    GoUp,
    Select(u32),
    Hover(Option<u32>),
    RevealInExplorer(u32),
    OpenTerminal(u32),
    CopyPath(u32),
    ShowProperties(u32),
    RequestDelete(u32),
}

pub struct TreemapViewParams<'a> {
    pub tree: &'a DiskTree,
    pub current_root: u32,
    pub metric: SizeMetric,
    pub max_depth: u8,
    pub generation: u64,
    pub tokens: &'a ThemeTokens,
    pub selected_node: Option<u32>,
    pub external_hover: Option<u32>,
    pub filter_category: Option<FileCategory>,
    pub search_query: &'a str,
    pub is_live_scanning: bool,
}

/// Render the interactive, nested, cushion-shaded Squarified Treemap with smooth motion transitions.
/// Returns `(actions, needs_animation_repaint)`.
pub fn show_treemap_canvas(
    ui: &mut egui::Ui,
    cache: &mut TreemapCache,
    zoom: &mut Option<ZoomTransition>,
    hover_tracker: &mut HoverTracker,
    live_morph: &mut LiveTileMorph,
    params: &TreemapViewParams<'_>,
) -> (Vec<CanvasAction>, bool) {
    let mut actions = Vec::new();
    let mut animating = false;

    let avail = ui.available_size();
    let (canvas_rect, response) = ui.allocate_exact_size(
        Vec2::new(avail.x.max(80.0), avail.y.max(80.0)),
        Sense::click(),
    );

    cache.ensure_layout(
        params.tree,
        params.current_root,
        canvas_rect,
        params.metric,
        params.max_depth,
        params.generation,
    );

    // Check active zoom animation
    let active_zoom = if let Some(z) = zoom.as_ref() {
        if z.is_finished() {
            *zoom = None;
            None
        } else {
            animating = true;
            Some(z.clone())
        }
    } else {
        None
    };

    // Hit-test pointer
    let pointer_pos = response.hover_pos();
    let hovered_tile = pointer_pos.and_then(|p| cache.hit_test(p)).copied();
    let hovered_node_id = hovered_tile.map(|t| t.node_id);

    if response.hovered() {
        actions.push(CanvasAction::Hover(hovered_node_id));
    }

    // Effective highlight node (either direct pointer hover or synced hover from left tree!)
    let highlight_node = hovered_node_id.or(params.external_hover);
    let highlight_rect = hovered_tile
        .map(|t| t.rect)
        .or_else(|| params.external_hover.and_then(|id| cache.find_rect(id)));

    if hover_tracker.update(highlight_node, highlight_rect) {
        animating = true;
    }

    // Handle left click -> drill into folder or select file (works BOTH live during scan AND after!)
    if response.clicked() {
        if let Some(tile) = hovered_tile {
            if tile.is_dir {
                actions.push(CanvasAction::DrillDown {
                    node_id: tile.node_id,
                    origin_rect: Some(tile.rect),
                });
            } else {
                actions.push(CanvasAction::Select(tile.node_id));
            }
        }
    }

    // Handle double click on file -> reveal in Explorer
    if response.double_clicked() {
        if let Some(tile) = hovered_tile {
            if !tile.is_dir {
                actions.push(CanvasAction::RevealInExplorer(tile.node_id));
            }
        }
    }

    // Context menu on right click (NEVER call response methods inside ui.memory_mut -> deadlock!)
    if response.secondary_clicked() {
        cache.context_target = response
            .interact_pointer_pos()
            .and_then(|p| cache.hit_test(p))
            .map(|t| t.node_id);
    }
    let context_target_id = cache.context_target;
    let tiles = &cache.tiles;

    response.context_menu(|ui| {
        if let Some(nid) = context_target_id {
            show_node_context_menu(ui, params.tree, nid, params.is_live_scanning, &mut actions);
        } else if params.current_root != 0 {
            if ui.button("⬆ Подняться на уровень выше").clicked() {
                actions.push(CanvasAction::GoUp);
                ui.close_menu();
            }
        }
    });

    // Paint canvas background
    let painter = ui.painter_at(canvas_rect);
    painter.rect_filled(canvas_rect, CornerRadius::same(8), params.tokens.bg_app);

    if tiles.is_empty() {
        painter.text(
            canvas_rect.center(),
            Align2::CENTER_CENTER,
            "Папка пуста или не содержит файлов с ненулевым размером",
            FontId::proportional(14.0),
            params.tokens.text_muted,
        );
        return (actions, animating);
    }

    let query_lower = params.search_query.trim().to_ascii_lowercase();
    let has_filter = params.filter_category.is_some() || !query_lower.is_empty();
    let zoom_alpha = active_zoom
        .as_ref()
        .map(|z| z.content_alpha())
        .unwrap_or(1.0);

    let mode = params.tokens.mode;
    let morph_dt = if params.is_live_scanning {
        live_morph.prune_if_large();
        live_morph.begin_frame()
    } else {
        0.0
    };

    // Draw all treemap tiles (parent containers first, then nested child tiles)
    for tile in tiles {
        let screen_rect = if let Some(ref z) = active_zoom {
            z.transform_rect(tile.rect, canvas_rect)
        } else if params.is_live_scanning {
            let (morphed, moving) = live_morph.step_tile(tile.node_id, tile.rect, morph_dt);
            if moving {
                animating = true;
            }
            morphed
        } else {
            tile.rect
        };
        if !screen_rect.intersects(canvas_rect)
            || screen_rect.width() < 2.0
            || screen_rect.height() < 2.0
        {
            continue;
        }

        let node = &params.tree.nodes[tile.node_id as usize];
        let name = params.tree.node_name(tile.node_id);

        // Determine filter match
        let matches_filter = if !has_filter {
            true
        } else {
            let cat_ok = params
                .filter_category
                .map(|fc| !node.is_dir() && node.category() == fc)
                .unwrap_or(true);
            let search_ok = if query_lower.is_empty() {
                true
            } else if let Some(ext) = query_lower.strip_prefix("*.") {
                !node.is_dir() && params.tree.node_ext(tile.node_id) == ext
            } else {
                name.to_lowercase().contains(&query_lower)
            };
            cat_ok && search_ok
        };

        let is_hovered = highlight_node == Some(tile.node_id);
        let is_selected = params.selected_node == Some(tile.node_id);

        let mut fill = if tile.is_dir {
            folder_container_color(tile.color_seed, tile.depth, mode)
        } else {
            let base = category_color(node.category(), mode);
            let depth_shift = (tile.depth as f32) * 0.06;
            match mode {
                ThemeMode::Dark => darken(base, depth_shift),
                ThemeMode::Light => lighten(base, depth_shift * 0.5),
            }
        };

        if has_filter && !matches_filter && !tile.has_rendered_children {
            fill = match mode {
                ThemeMode::Dark => darken(fill, 0.65),
                ThemeMode::Light => lighten(fill, 0.55),
            };
        } else if is_hovered {
            fill = lighten(fill, 0.14);
        }

        if zoom_alpha < 0.99 {
            fill = with_alpha(fill, (fill.a() as f32 * zoom_alpha) as u8);
        }

        let rounding = if screen_rect.width() >= 20.0 && screen_rect.height() >= 20.0 {
            CornerRadius::same(if tile.depth == 0 { 5 } else { 3 })
        } else {
            CornerRadius::ZERO
        };

        // Main tile body
        painter.rect_filled(screen_rect, rounding, fill);

        // Subtle cushion bevel highlight (top edge gleam + bottom shadow) on readable tiles
        if !tile.has_rendered_children && screen_rect.width() >= 22.0 && screen_rect.height() >= 18.0 {
            let top_gleam = Rect::from_min_max(
                Pos2::new(screen_rect.min.x + 1.0, screen_rect.min.y + 1.0),
                Pos2::new(
                    screen_rect.max.x - 1.0,
                    (screen_rect.min.y + screen_rect.height() * 0.28).min(screen_rect.min.y + 14.0),
                ),
            );
            painter.rect_filled(
                top_gleam,
                CornerRadius::same(2),
                Color32::from_rgba_unmultiplied(255, 255, 255, if mode == ThemeMode::Dark { 22 } else { 42 }),
            );

            let bot_shadow = Rect::from_min_max(
                Pos2::new(
                    screen_rect.min.x + 1.0,
                    (screen_rect.max.y - 5.0).max(screen_rect.min.y + 1.0),
                ),
                Pos2::new(screen_rect.max.x - 1.0, screen_rect.max.y - 1.0),
            );
            painter.rect_filled(
                bot_shadow,
                CornerRadius::same(2),
                Color32::from_rgba_unmultiplied(0, 0, 0, if mode == ThemeMode::Dark { 42 } else { 20 }),
            );
        }

        // Border stroke
        let border_col = if is_selected {
            params.tokens.accent
        } else if has_filter && matches_filter && !tile.is_dir {
            Color32::from_rgba_unmultiplied(255, 255, 255, 190)
        } else {
            params.tokens.tile_border
        };
        let border_w: f32 = if is_selected {
            2.0
        } else if tile.depth == 0 {
            1.2
        } else {
            0.8
        };
        painter.rect_stroke(
            screen_rect,
            rounding,
            Stroke::new(border_w, border_col),
            StrokeKind::Inside,
        );

        // Typography inside tiles
        let size_bytes = node.metric_size(params.metric);
        let text_col = match mode {
            ThemeMode::Dark => Color32::from_rgba_unmultiplied(245, 248, 255, (238.0 * zoom_alpha) as u8),
            ThemeMode::Light => {
                if tile.is_dir {
                    Color32::from_rgba_unmultiplied(20, 28, 44, (235.0 * zoom_alpha) as u8)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, (245.0 * zoom_alpha) as u8)
                }
            }
        };

        if tile.has_rendered_children {
            // Crisp folder container header bar
            let header_h = if tile.depth == 0 { 19.0 } else { 15.0 };
            let header_rect = Rect::from_min_max(
                screen_rect.min,
                Pos2::new(screen_rect.max.x, (screen_rect.min.y + header_h).min(screen_rect.max.y)),
            );
            painter.rect_filled(
                header_rect,
                CornerRadius {
                    nw: 4,
                    ne: 4,
                    sw: 0,
                    se: 0,
                },
                params.tokens.folder_header_bg,
            );

            let font_sz = if tile.depth == 0 { 11.5 } else { 10.0 };
            let size_label = format_bytes_short(size_bytes);
            let show_size = header_rect.width() >= 115.0;
            let name_max_px = if show_size {
                header_rect.width() - 62.0
            } else {
                header_rect.width() - 10.0
            };

            let clipped = elide_text(name, name_max_px, font_sz);
            let header_text_col = if mode == ThemeMode::Dark {
                params.tokens.text_primary
            } else {
                Color32::from_rgb(24, 32, 48)
            };

            painter.text(
                Pos2::new(header_rect.min.x + 5.0, header_rect.center().y),
                Align2::LEFT_CENTER,
                clipped,
                FontId::proportional(font_sz),
                header_text_col,
            );
            if show_size {
                painter.text(
                    Pos2::new(header_rect.max.x - 5.0, header_rect.center().y),
                    Align2::RIGHT_CENTER,
                    size_label,
                    FontId::monospace(font_sz - 0.8),
                    params.tokens.text_secondary,
                );
            }
        } else if screen_rect.width() >= if active_zoom.is_some() { 64.0 } else { 44.0 }
            && screen_rect.height() >= 22.0
        {
            // Leaf tile label (name + optional size below)
            let font_sz = if screen_rect.width() >= 120.0 && screen_rect.height() >= 48.0 {
                12.5
            } else if screen_rect.width() >= 70.0 && screen_rect.height() >= 30.0 {
                11.0
            } else {
                9.8
            };
            let prefix = if tile.is_dir { "› " } else { "" };
            let full_label = format!("{prefix}{name}");
            let clipped = elide_text(&full_label, screen_rect.width() - 10.0, font_sz);

            if screen_rect.height() >= 42.0 {
                let sz_str = format_bytes_short(size_bytes);
                let center = screen_rect.center();
                painter.text(
                    Pos2::new(center.x, center.y - font_sz * 0.58),
                    Align2::CENTER_CENTER,
                    clipped,
                    FontId::proportional(font_sz),
                    text_col,
                );
                painter.text(
                    Pos2::new(center.x, center.y + font_sz * 0.68),
                    Align2::CENTER_CENTER,
                    sz_str,
                    FontId::monospace((font_sz - 1.2).max(8.5)),
                    with_alpha(text_col, 205),
                );
            } else {
                painter.text(
                    screen_rect.center(),
                    Align2::CENTER_CENTER,
                    clipped,
                    FontId::proportional(font_sz),
                    text_col,
                );
            }
        }
    }

    // Smooth animated luminous hover outline
    if active_zoom.is_none() {
        if let Some(hrect) = hover_tracker.smooth_rect {
            if hover_tracker.intensity > 0.02 {
                let alpha = (hover_tracker.intensity * 235.0) as u8;
                let glow_alpha = (hover_tracker.intensity * 52.0) as u8;
                let glow_rect = hrect.expand(2.0);
                painter.rect_stroke(
                    glow_rect,
                    CornerRadius::same(5),
                    Stroke::new(3.5_f32, with_alpha(params.tokens.accent, glow_alpha)),
                    StrokeKind::Outside,
                );
                painter.rect_stroke(
                    hrect,
                    CornerRadius::same(4),
                    Stroke::new(2.0_f32, with_alpha(Color32::WHITE, alpha)),
                    StrokeKind::Inside,
                );
            }
        }
    }

    // Rich floating glass tooltip on hovered tile
    if let (Some(tile), Some(ptr)) = (hovered_tile, pointer_pos) {
        if active_zoom.is_none() {
            paint_rich_tooltip(
                ui,
                canvas_rect,
                ptr,
                params.tree,
                params.current_root,
                tile.node_id,
                params.metric,
                params.tokens,
            );
        }
    }

    (actions, animating)
}

/// Draw a sleek floating glass tooltip card that stays cleanly inside `bounds`.
#[allow(clippy::too_many_arguments)]
pub fn paint_rich_tooltip(
    ui: &egui::Ui,
    bounds: Rect,
    pointer: Pos2,
    tree: &DiskTree,
    current_root: u32,
    node_id: u32,
    metric: SizeMetric,
    tokens: &ThemeTokens,
) {
    let node = &tree.nodes[node_id as usize];
    let name = tree.node_name(node_id);
    let full_path = tree.full_path(node_id);
    let root_total = tree.nodes[0].metric_size(metric).max(1) as f64;
    let cur_total = tree.nodes[current_root as usize].metric_size(metric).max(1) as f64;
    let my_size = node.metric_size(metric);
    let pct_cur = (my_size as f64 / cur_total) * 100.0;
    let pct_root = (my_size as f64 / root_total) * 100.0;

    let card_w = 320.0f32.min(bounds.width() - 24.0);
    let card_h = if node.is_dir() { 118.0 } else { 104.0 };

    let mut x = pointer.x + 16.0;
    let mut y = pointer.y + 18.0;
    if x + card_w > bounds.max.x - 8.0 {
        x = (pointer.x - card_w - 14.0).max(bounds.min.x + 8.0);
    }
    if y + card_h > bounds.max.y - 8.0 {
        y = (pointer.y - card_h - 14.0).max(bounds.min.y + 8.0);
    }
    let card_rect = Rect::from_min_size(Pos2::new(x, y), Vec2::new(card_w, card_h));

    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("diskpulse_canvas_tooltip"),
    ));

    // Soft drop shadow
    painter.rect_filled(
        card_rect.translate(Vec2::new(0.0, 4.0)).expand(2.0),
        CornerRadius::same(10),
        Color32::from_rgba_unmultiplied(0, 0, 0, 85),
    );
    painter.rect_filled(card_rect, CornerRadius::same(8), tokens.tooltip_bg);
    painter.rect_stroke(
        card_rect,
        CornerRadius::same(8),
        Stroke::new(1.0_f32, tokens.border_strong),
        StrokeKind::Inside,
    );

    let pad = 11.0;
    let cat_col = category_color(node.category(), tokens.mode);
    painter.circle_filled(Pos2::new(card_rect.min.x + pad + 4.0, card_rect.min.y + pad + 7.0), 4.5, cat_col);

    let title = elide_text(name, card_w - 86.0, 13.0);
    painter.text(
        Pos2::new(card_rect.min.x + pad + 15.0, card_rect.min.y + pad + 7.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.0),
        tokens.text_primary,
    );

    let badge = if node.is_dir() {
        "Папка"
    } else {
        node.category().label()
    };
    painter.text(
        Pos2::new(card_rect.max.x - pad, card_rect.min.y + pad + 7.0),
        Align2::RIGHT_CENTER,
        badge,
        FontId::proportional(10.5),
        cat_col,
    );

    // Path line
    let path_elided = elide_middle(&full_path, 46);
    painter.text(
        Pos2::new(card_rect.min.x + pad, card_rect.min.y + pad + 24.0),
        Align2::LEFT_CENTER,
        path_elided,
        FontId::monospace(10.0),
        tokens.text_muted,
    );

    // Subtle divider
    let div_y = card_rect.min.y + pad + 35.0;
    painter.add(Shape::line_segment(
        [
            Pos2::new(card_rect.min.x + pad, div_y),
            Pos2::new(card_rect.max.x - pad, div_y),
        ],
        Stroke::new(1.0_f32, tokens.border),
    ));

    // Metrics row 1: Logical & % share
    painter.text(
        Pos2::new(card_rect.min.x + pad, div_y + 14.0),
        Align2::LEFT_CENTER,
        format!("Размер: {}", format_bytes(node.size)),
        FontId::proportional(12.0),
        tokens.text_primary,
    );
    painter.text(
        Pos2::new(card_rect.max.x - pad, div_y + 14.0),
        Align2::RIGHT_CENTER,
        format!("{pct_cur:.1}% здесь • {pct_root:.1}% всего"),
        FontId::monospace(10.5),
        tokens.accent,
    );

    // Metrics row 2: Allocated size on disk
    painter.text(
        Pos2::new(card_rect.min.x + pad, div_y + 32.0),
        Align2::LEFT_CENTER,
        format!("На диске: {}", format_bytes(node.allocated)),
        FontId::proportional(11.5),
        tokens.text_secondary,
    );

    if node.is_dir() {
        painter.text(
            Pos2::new(card_rect.min.x + pad, div_y + 50.0),
            Align2::LEFT_CENTER,
            format!(
                "{} файлов • {} подпапок",
                format_count(node.file_count as u64),
                format_count(node.dir_count as u64)
            ),
            FontId::proportional(11.0),
            tokens.text_muted,
        );
        painter.text(
            Pos2::new(card_rect.max.x - pad, div_y + 50.0),
            Align2::RIGHT_CENTER,
            "Клик — открыть",
            FontId::proportional(10.5),
            tokens.success,
        );
    } else {
        painter.text(
            Pos2::new(card_rect.min.x + pad, div_y + 49.0),
            Align2::LEFT_CENTER,
            "Двойной клик — показать в Проводнике • ПКМ — меню",
            FontId::proportional(10.0),
            tokens.text_muted,
        );
    }
}

/// Shared right-click context menu for Treemap, Sunburst, and Tree Table items.
pub fn show_node_context_menu(
    ui: &mut egui::Ui,
    tree: &DiskTree,
    node_id: u32,
    is_live_scanning: bool,
    actions: &mut Vec<CanvasAction>,
) {
    let node = &tree.nodes[node_id as usize];
    let name = tree.node_name(node_id);
    ui.label(
        egui::RichText::new(elide_text(name, 200.0, 12.0))
            .strong()
            .size(12.0),
    );
    ui.separator();

    if node.is_dir() && ui.button("🔍 Детализировать папку").clicked() {
        actions.push(CanvasAction::DrillDown {
            node_id,
            origin_rect: None,
        });
        ui.close_menu();
    }
    if ui.button("📂 Показать в Проводнике").clicked() {
        actions.push(CanvasAction::RevealInExplorer(node_id));
        ui.close_menu();
    }
    if ui.button("💻 Открыть в терминале").clicked() {
        actions.push(CanvasAction::OpenTerminal(node_id));
        ui.close_menu();
    }
    if ui.button("📋 Копировать путь").clicked() {
        actions.push(CanvasAction::CopyPath(node_id));
        ui.close_menu();
    }
    if ui.button("ℹ Свойства Windows").clicked() {
        actions.push(CanvasAction::ShowProperties(node_id));
        ui.close_menu();
    }
    if !is_live_scanning && !node.is_system_meta() && node_id != 0 {
        ui.separator();
        if ui
            .button(egui::RichText::new("🗑 Переместить в корзину").color(Color32::from_rgb(242, 97, 108)))
            .clicked()
        {
            actions.push(CanvasAction::RequestDelete(node_id));
            ui.close_menu();
        }
    }
}

pub fn elide_text(text: &str, max_px: f32, font_size: f32) -> String {
    let avg_char_w = (font_size * 0.56).max(4.5);
    let max_chars = (max_px / avg_char_w).floor().max(1.0) as usize;
    let count = text.chars().count();
    if count <= max_chars {
        text.to_owned()
    } else if max_chars <= 2 {
        "…".to_owned()
    } else {
        let mut s: String = text.chars().take(max_chars - 1).collect();
        s.push('…');
        s
    }
}

fn elide_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 8 {
        return text.to_owned();
    }
    let left = (max_chars - 1) / 2;
    let right = max_chars - 1 - left;
    let mut out = String::with_capacity(text.len());
    for &c in &chars[..left] {
        out.push(c);
    }
    out.push('…');
    for &c in &chars[chars.len() - right..] {
        out.push(c);
    }
    out
}
