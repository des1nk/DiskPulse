use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind,
    Vec2,
};

use crate::model::{
    format_bytes, format_bytes_short, format_count, format_date_age, format_delta_bytes,
    is_collapsed_node, is_synthetic_node, is_virtual_node, DiffSnapshot, DiskTree, FileCategory,
    ParsedQuery, SizeMetric, NONE, VIRTUAL_COLLAPSED, VIRTUAL_FREE,
};
use crate::scanner::shell::is_remote_path;
use crate::ui::widgets::{draw_vector_icon, VectorIcon};
use crate::viz::{
    age_heatmap_color, category_color, darken, diff_delta_color, lighten,
    palette::folder_container_color, with_alpha, CollapsedGroup, ColorMode, HoverTracker,
    LiveTileMorph, ThemeMode, ThemeTokens, TreemapCache, ZoomTransition,
};

/// User actions triggered by interacting with the Treemap, Sunburst, Tree, or Top Files views.
#[derive(Clone, Debug)]
pub enum CanvasAction {
    DrillDown { node_id: u32, origin_rect: Option<Rect> },
    GoUp,
    Select(u32),
    Hover(Option<u32>),
    OpenContextMenu {
        node_id: Option<u32>,
        pos: Pos2,
        allow_jump_to_map: bool,
    },
    JumpToMap(u32),
    RevealInExplorer(u32),
    OpenTerminal(u32),
    CopyPath(u32),
    ShowProperties(u32),
    RescanFolder(u32),
    RequestDelete(u32),
}

/// Self-contained, pixel-exact vertical context menu state (immune to egui `AreaState` stale-size
/// and ultrawide 21:9 wrapping bugs).
#[derive(Clone, Debug)]
pub struct ContextMenuState {
    pub pos: Pos2,
    pub node_id: Option<u32>,
    pub allow_jump_to_map: bool,
    pub open_seq: u64,
    pub opened_frame: u64,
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
    pub show_free_space: bool,
    pub is_live_scanning: bool,
    pub suppress_tooltip: bool,
    pub stable_ids: Option<&'a [u32]>,
    pub color_mode: ColorMode,
    pub today_days: u16,
    pub diff_snapshot: Option<&'a DiffSnapshot>,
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
        params.show_free_space,
        params.generation,
        params.stable_ids,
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

    // Hit-test against actual visually rendered positions during live morphing!
    let hit_tile_at = |pos: Pos2| {
        if params.is_live_scanning && active_zoom.is_none() {
            cache
                .tiles
                .iter()
                .rev()
                .find(|t| live_morph.visual_rect(t.stable_id, t.rect).contains(pos))
                .copied()
        } else {
            cache.hit_test(pos).copied()
        }
    };

    let pointer_pos = response.hover_pos();
    let hovered_tile = pointer_pos.and_then(&hit_tile_at);
    let hovered_node_id = hovered_tile.map(|t| t.node_id);

    if response.hovered() {
        actions.push(CanvasAction::Hover(hovered_node_id));
    }

    // Effective highlight node (either direct pointer hover or synced hover from left tree!)
    let highlight_node = hovered_node_id.or(params.external_hover);
    let highlight_stable = hovered_tile.map(|t| t.stable_id).or_else(|| {
        params.external_hover.and_then(|id| {
            cache
                .tiles
                .iter()
                .find(|t| t.node_id == id)
                .map(|t| t.stable_id)
        })
    });
    let highlight_rect = hovered_tile
        .map(|t| {
            if params.is_live_scanning {
                live_morph.visual_rect(t.stable_id, t.rect)
            } else {
                t.rect
            }
        })
        .or_else(|| {
            params.external_hover.and_then(|id| {
                cache.tiles.iter().find(|t| t.node_id == id).map(|t| {
                    if params.is_live_scanning {
                        live_morph.visual_rect(t.stable_id, t.rect)
                    } else {
                        t.rect
                    }
                })
            })
        });

    if hover_tracker.update(highlight_stable, highlight_rect) {
        animating = true;
    }

    // Handle left click -> drill into folder, select file, or open collapsed group's parent folder!
    if response.clicked() {
        let click_tile = response
            .interact_pointer_pos()
            .and_then(&hit_tile_at)
            .or(hovered_tile);
        if let Some(tile) = click_tile {
            if is_collapsed_node(tile.node_id) {
                if let Some(grp) = cache.collapsed_info(&tile).copied() {
                    if grp.parent_id != params.current_root
                        && (grp.parent_id as usize) < params.tree.nodes.len()
                    {
                        let parent_rect = cache.find_rect(grp.parent_id);
                        actions.push(CanvasAction::DrillDown {
                            node_id: grp.parent_id,
                            origin_rect: parent_rect,
                        });
                    } else if grp.first_hidden_node != NONE
                        && (grp.first_hidden_node as usize) < params.tree.nodes.len()
                    {
                        actions.push(CanvasAction::Select(grp.first_hidden_node));
                    }
                }
            } else if !is_virtual_node(tile.node_id) {
                if tile.is_dir {
                    let origin = if params.is_live_scanning {
                        live_morph.visual_rect(tile.stable_id, tile.rect)
                    } else {
                        tile.rect
                    };
                    actions.push(CanvasAction::DrillDown {
                        node_id: tile.node_id,
                        origin_rect: Some(origin),
                    });
                } else {
                    actions.push(CanvasAction::Select(tile.node_id));
                }
            }
        }
    }

    // Handle double click on file -> reveal in Explorer
    if response.double_clicked() {
        let click_tile = response
            .interact_pointer_pos()
            .and_then(&hit_tile_at)
            .or(hovered_tile);
        if let Some(tile) = click_tile {
            if !is_synthetic_node(tile.node_id) && !tile.is_dir {
                actions.push(CanvasAction::RevealInExplorer(tile.node_id));
            }
        }
    }

    // Right click opens our dedicated vertical ContextMenuState (never stale AreaState or 21:9 wrap!)
    if response.secondary_clicked() {
        let pos = response
            .interact_pointer_pos()
            .or(pointer_pos)
            .unwrap_or_else(|| canvas_rect.center());
        let hit = hit_tile_at(pos).or_else(|| {
            // 4px tolerance fallback so right-clicking a 2px gap between tiles still targets the tile
            cache
                .tiles
                .iter()
                .rev()
                .find(|t| {
                    let r = if params.is_live_scanning && active_zoom.is_none() {
                        live_morph.visual_rect(t.stable_id, t.rect)
                    } else {
                        t.rect
                    };
                    r.expand(4.0).contains(pos)
                })
                .copied()
        });
        let target = hit.and_then(|t| {
            if is_collapsed_node(t.node_id) {
                cache
                    .collapsed_info(&t)
                    .map(|g| g.parent_id)
                    .filter(|&pid| pid != params.current_root && (pid as usize) < params.tree.nodes.len())
            } else if !is_virtual_node(t.node_id) && (t.node_id as usize) < params.tree.nodes.len() {
                Some(t.node_id)
            } else {
                None
            }
        });
        if target.is_some() || params.current_root != 0 {
            actions.push(CanvasAction::OpenContextMenu {
                node_id: target,
                pos,
                allow_jump_to_map: false,
            });
        }
    }
    let tiles = &cache.tiles;

    // Paint canvas background
    let painter = ui.painter_at(canvas_rect);
    painter.rect_filled(canvas_rect, CornerRadius::same(8), params.tokens.bg_app);

    if tiles.is_empty() {
        let empty_msg = if params.is_live_scanning {
            "Сканирование этой папки ещё выполняется — содержимое появится в реальном времени..."
        } else {
            "Папка пуста или не содержит файлов с ненулевым размером"
        };
        painter.text(
            canvas_rect.center(),
            Align2::CENTER_CENTER,
            empty_msg,
            FontId::proportional(14.0),
            params.tokens.text_muted,
        );
        return (actions, animating);
    }

    let parsed_query = ParsedQuery::parse(params.search_query);
    let has_filter = params.filter_category.is_some() || !parsed_query.is_empty();
    let active_diff = params
        .diff_snapshot
        .filter(|s| s.matches_root(&params.tree.root_path));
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
            let (morphed, moving) = live_morph.step_tile(tile.stable_id, tile.rect, morph_dt);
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

        // Render synthetic `[Свободное место]` and `[Система / Недоступно]` blocks cleanly!
        if is_virtual_node(tile.node_id) {
            paint_virtual_tile(
                &painter,
                screen_rect,
                tile.node_id,
                params.tree,
                params.metric,
                highlight_node == Some(tile.node_id),
                params.is_live_scanning,
                zoom_alpha,
                params.tokens,
            );
            continue;
        }

        // Render collapsed visual-noise tile (`+ N мелких объектов`) cleanly!
        if is_collapsed_node(tile.node_id) {
            if let Some(grp) = cache.collapsed_info(tile) {
                let is_hov = hovered_tile
                    .map(|h| h.node_id == VIRTUAL_COLLAPSED && h.collapsed_idx == tile.collapsed_idx)
                    .unwrap_or(false);
                paint_collapsed_tile(
                    &painter,
                    screen_rect,
                    grp,
                    tile.depth,
                    is_hov,
                    has_filter,
                    zoom_alpha,
                    params.tokens,
                );
            }
            continue;
        }

        let node = &params.tree.nodes[tile.node_id as usize];
        let name = params.tree.node_name(tile.node_id);

        // Determine filter match (supports smart queries: >500MB, age<7d, *.iso, -Windows;
        // leaf-rendered folders stay bright if any descendant matches so users know where to drill!)
        let matches_filter = if !has_filter {
            true
        } else if node.is_dir() && !tile.has_rendered_children {
            subtree_has_filter_match(
                params.tree,
                tile.node_id,
                params.filter_category,
                &parsed_query,
                params.metric,
                params.today_days,
                96,
            )
        } else {
            let cat_ok = params
                .filter_category
                .map(|fc| !node.is_dir() && node.category() == fc)
                .unwrap_or(true);
            let search_ok = parsed_query.is_empty()
                || parsed_query.matches_node(params.tree, tile.node_id, params.metric, params.today_days);
            cat_ok && search_ok
        };

        let is_hovered = highlight_node == Some(tile.node_id);
        let is_selected = params.selected_node == Some(tile.node_id);

        let tile_delta = if params.color_mode == ColorMode::Diff && !tile.has_rendered_children {
            active_diff.map(|s| s.delta_for(params.tree, tile.node_id))
        } else {
            None
        };

        let mut fill = match params.color_mode {
            ColorMode::Category => {
                if tile.is_dir {
                    folder_container_color(tile.color_seed, tile.depth, mode)
                } else {
                    let base = category_color(node.category(), mode);
                    let depth_shift = (tile.depth as f32) * 0.06;
                    match mode {
                        ThemeMode::Dark => darken(base, depth_shift),
                        ThemeMode::Light => lighten(base, depth_shift * 0.5),
                    }
                }
            }
            ColorMode::Age => {
                if tile.has_rendered_children {
                    folder_container_color(tile.color_seed, tile.depth, mode)
                } else {
                    let base = age_heatmap_color(node.modified_days, params.today_days, mode);
                    let depth_shift = (tile.depth as f32) * 0.04;
                    match mode {
                        ThemeMode::Dark => darken(base, depth_shift),
                        ThemeMode::Light => lighten(base, depth_shift * 0.35),
                    }
                }
            }
            ColorMode::Diff => {
                if tile.has_rendered_children {
                    folder_container_color(tile.color_seed, tile.depth, mode)
                } else if let Some(d) = tile_delta {
                    let base = diff_delta_color(d, mode);
                    match mode {
                        ThemeMode::Dark => darken(base, (tile.depth as f32) * 0.03),
                        ThemeMode::Light => base,
                    }
                } else {
                    folder_container_color(tile.color_seed, tile.depth, mode)
                }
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

        // Typography inside tiles (adaptive contrast works across Category, Age & Diff on both themes!)
        let size_bytes = node.metric_size(params.metric);
        let fill_luma =
            (0.299 * fill.r() as f32 + 0.587 * fill.g() as f32 + 0.114 * fill.b() as f32) / 255.0;
        let text_col = if fill_luma > 0.62 {
            Color32::from_rgba_unmultiplied(20, 28, 44, (240.0 * zoom_alpha) as u8)
        } else {
            Color32::from_rgba_unmultiplied(248, 250, 255, (244.0 * zoom_alpha) as u8)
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

            let hdr_painter = painter.with_clip_rect(header_rect);
            hdr_painter.text(
                Pos2::new(header_rect.min.x + 5.0, header_rect.center().y),
                Align2::LEFT_CENTER,
                clipped,
                FontId::proportional(font_sz),
                header_text_col,
            );
            if show_size {
                hdr_painter.text(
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
            // Leaf tile label (strictly clipped to tile rect so wide Cyrillic glyphs NEVER bleed out!)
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
            let tile_painter = painter.with_clip_rect(screen_rect.shrink(1.5));

            if screen_rect.height() >= 42.0 {
                let sz_str = if let Some(d) = tile_delta.filter(|&v| v != 0) {
                    if screen_rect.width() >= 112.0 {
                        format!("{} ({})", format_bytes_short(size_bytes), format_delta_bytes(d))
                    } else {
                        format_delta_bytes(d)
                    }
                } else {
                    format_bytes_short(size_bytes)
                };
                let center = screen_rect.center();
                tile_painter.text(
                    Pos2::new(center.x, center.y - font_sz * 0.58),
                    Align2::CENTER_CENTER,
                    clipped,
                    FontId::proportional(font_sz),
                    text_col,
                );
                tile_painter.text(
                    Pos2::new(center.x, center.y + font_sz * 0.68),
                    Align2::CENTER_CENTER,
                    sz_str,
                    FontId::monospace((font_sz - 1.2).max(8.5)),
                    with_alpha(text_col, 205),
                );
            } else {
                tile_painter.text(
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

    // Rich floating glass tooltip on hovered tile (suppressed while context menu is open!)
    if !params.suppress_tooltip {
        if let (Some(tile), Some(ptr)) = (hovered_tile, pointer_pos) {
            if active_zoom.is_none() {
                if is_collapsed_node(tile.node_id) {
                    if let Some(grp) = cache.collapsed_info(&tile) {
                        paint_collapsed_tooltip(
                            ui,
                            canvas_rect,
                            ptr,
                            params.tree,
                            params.current_root,
                            grp,
                            params.metric,
                            params.tokens,
                        );
                    }
                } else {
                    paint_rich_tooltip(
                        ui,
                        canvas_rect,
                        ptr,
                        params.tree,
                        params.current_root,
                        tile.node_id,
                        params.metric,
                        params.is_live_scanning,
                        params.today_days,
                        active_diff,
                        params.tokens,
                    );
                }
            }
        }
    }

    (actions, animating)
}

/// Fast bounded DFS check (`max_visit` nodes) to see whether a leaf-rendered folder contains
/// at least one matching descendant for the active category/smart query filter.
fn subtree_has_filter_match(
    tree: &DiskTree,
    dir_id: u32,
    filter_category: Option<FileCategory>,
    query: &ParsedQuery,
    metric: SizeMetric,
    today_days: u16,
    max_visit: usize,
) -> bool {
    if (dir_id as usize) >= tree.nodes.len() {
        return false;
    }
    let root_node = &tree.nodes[dir_id as usize];
    if query.is_excluded_dir(tree.node_name(dir_id)) {
        return false;
    }
    if let Some(min_sz) = query.min_size {
        if root_node.metric_size(metric) < min_sz {
            return false;
        }
    }
    // Plain folder-name match when no file-only filters or category filters are active
    if filter_category.is_none()
        && !query.has_file_only_filter()
        && query.matches_node(tree, dir_id, metric, today_days)
    {
        return true;
    }

    let mut stack = Vec::with_capacity(32);
    stack.push(dir_id);
    let mut visited = 0usize;
    while let Some(cur) = stack.pop() {
        for cid in tree.children(cur) {
            visited += 1;
            if visited > max_visit {
                return false;
            }
            let n = &tree.nodes[cid as usize];
            if n.is_dir() {
                if query.is_excluded_dir(tree.node_name(cid)) {
                    continue;
                }
                if let Some(min_sz) = query.min_size {
                    if n.metric_size(metric) < min_sz {
                        continue;
                    }
                }
                if filter_category.is_none()
                    && !query.has_file_only_filter()
                    && query.matches_node(tree, cid, metric, today_days)
                {
                    return true;
                }
                stack.push(cid);
            } else {
                let cat_ok = filter_category.map(|fc| n.category() == fc).unwrap_or(true);
                if cat_ok && (query.is_empty() || query.matches_node(tree, cid, metric, today_days))
                {
                    return true;
                }
            }
        }
    }
    false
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
    is_live_scanning: bool,
    today_days: u16,
    diff_snapshot: Option<&DiffSnapshot>,
    tokens: &ThemeTokens,
) {
    if is_virtual_node(node_id) {
        paint_virtual_tooltip(
            ui,
            bounds,
            pointer,
            tree,
            node_id,
            metric,
            is_live_scanning,
            tokens,
        );
        return;
    }
    if (node_id as usize) >= tree.nodes.len() || (current_root as usize) >= tree.nodes.len() {
        return;
    }

    let node = &tree.nodes[node_id as usize];
    let name = tree.node_name(node_id);
    let full_path = tree.full_path(node_id);
    let root_total = tree.nodes[0].metric_size(metric).max(1) as f64;
    let cur_total = tree.nodes[current_root as usize].metric_size(metric).max(1) as f64;
    let my_size = node.metric_size(metric);
    let pct_cur = (my_size as f64 / cur_total) * 100.0;
    let pct_root = (my_size as f64 / root_total) * 100.0;
    let has_mtime = node.modified_days > 0;
    let delta_opt = diff_snapshot
        .filter(|s| s.matches_root(&tree.root_path))
        .map(|s| s.delta_for(tree, node_id));

    let card_w = 336.0f32.min(bounds.width() - 24.0);
    let extra_h = if has_mtime { 17.0 } else { 0.0 };
    let card_h = (if node.is_dir() { 118.0 } else { 104.0 }) + extra_h;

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
    let painter = painter.with_clip_rect(card_rect.shrink(2.0));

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

    // Metrics row 2: Allocated size on disk + optional Before/After Diff delta
    painter.text(
        Pos2::new(card_rect.min.x + pad, div_y + 32.0),
        Align2::LEFT_CENTER,
        format!("На диске: {}", format_bytes(node.allocated)),
        FontId::proportional(11.5),
        tokens.text_secondary,
    );
    if let Some(delta) = delta_opt {
        let (delta_str, delta_col) = if delta > 0 {
            (format!("Δ {}", format_delta_bytes(delta)), tokens.danger)
        } else if delta < 0 {
            (format!("Δ {}", format_delta_bytes(delta)), tokens.success)
        } else {
            ("Δ 0 Б".to_owned(), tokens.text_muted)
        };
        painter.text(
            Pos2::new(card_rect.max.x - pad, div_y + 32.0),
            Align2::RIGHT_CENTER,
            delta_str,
            FontId::monospace(11.0),
            delta_col,
        );
    }

    // Optional row 3: Last modification date & human age
    if has_mtime {
        let age_str = format_date_age(node.modified_days, today_days);
        let age_col = age_heatmap_color(node.modified_days, today_days, tokens.mode);
        painter.circle_filled(
            Pos2::new(card_rect.min.x + pad + 3.5, div_y + 49.0),
            3.2,
            age_col,
        );
        painter.text(
            Pos2::new(card_rect.min.x + pad + 12.0, div_y + 49.0),
            Align2::LEFT_CENTER,
            format!("Изменён: {age_str}"),
            FontId::proportional(11.0),
            tokens.text_secondary,
        );
    }

    let foot_y = div_y + if has_mtime { 67.0 } else { 50.0 };
    if node.is_dir() {
        if node.is_skipped_fast() {
            painter.text(
                Pos2::new(card_rect.min.x + pad, foot_y),
                Align2::LEFT_CENTER,
                "Пропущено в режиме «Быстрый обзор»",
                FontId::proportional(11.0),
                tokens.accent,
            );
        } else {
            painter.text(
                Pos2::new(card_rect.min.x + pad, foot_y),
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
                Pos2::new(card_rect.max.x - pad, foot_y),
                Align2::RIGHT_CENTER,
                "Клик — открыть",
                FontId::proportional(10.5),
                tokens.success,
            );
        }
    } else {
        painter.text(
            Pos2::new(card_rect.min.x + pad, foot_y - 1.0),
            Align2::LEFT_CENTER,
            "Двойной клик — показать в Проводнике • ПКМ — меню",
            FontId::proportional(10.0),
            tokens.text_muted,
        );
    }
}

/// Render our dedicated, strictly vertical, pixel-exact context menu popup.
/// Uses a fresh Area ID per open and fixed-width vertical rows so it NEVER collapses into a
/// horizontal strip, wraps oddly, or inherits stale `AreaState` on ultrawide 21:9 monitors!
/// Returns `(actions, should_close)`.
#[allow(clippy::too_many_arguments)]
pub fn show_custom_context_menu(
    ctx: &egui::Context,
    menu: &ContextMenuState,
    tree: &DiskTree,
    current_root: u32,
    metric: SizeMetric,
    is_live_scanning: bool,
    tokens: &ThemeTokens,
) -> (Vec<CanvasAction>, bool) {
    let mut actions = Vec::new();
    let mut close = false;

    let target_node = menu
        .node_id
        .filter(|&id| (id as usize) < tree.nodes.len());

    if target_node.is_none() && current_root == 0 {
        return (actions, true);
    }

    const MENU_W: f32 = 248.0;
    const ROW_H: f32 = 28.0;
    let exact_h: f32 = if let Some(nid) = target_node {
        let node = &tree.nodes[nid as usize];
        let mut btns = 4usize; // Explorer + Terminal + Copy + Properties
        if menu.allow_jump_to_map {
            btns += 1;
        }
        if node.is_dir() {
            btns += 1;
            if !is_live_scanning {
                btns += 1; // Targeted single-folder rescan
            }
        }
        let show_del = !is_live_scanning && !node.is_system_meta() && nid != 0;
        if show_del {
            btns += 1;
        }
        12.0 + 26.0 + 9.0 + (btns as f32) * (ROW_H + 2.0) + if show_del { 9.0 } else { 0.0 }
    } else {
        12.0 + ROW_H
    };

    let screen = ctx.screen_rect().shrink(8.0);
    let mut x = menu.pos.x;
    let mut y = menu.pos.y;
    if x + MENU_W > screen.max.x {
        x = (menu.pos.x - MENU_W).max(screen.min.x);
    }
    if y + exact_h > screen.max.y {
        y = (menu.pos.y - exact_h).max(screen.min.y);
    }
    x = x.clamp(screen.min.x, (screen.max.x - MENU_W).max(screen.min.x));
    y = y.clamp(screen.min.y, (screen.max.y - exact_h).max(screen.min.y));

    let area_resp = egui::Area::new(egui::Id::new(("diskpulse_ctx_menu", menu.open_seq & 1)))
        .kind(egui::UiKind::Menu)
        .order(egui::Order::Foreground)
        .fixed_pos(Pos2::new(x, y))
        .constrain(false)
        .interactable(true)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(tokens.bg_card)
                .stroke(Stroke::new(1.0_f32, tokens.border_strong))
                .corner_radius(CornerRadius::same(8))
                .shadow(ctx.style().visuals.popup_shadow)
                .inner_margin(egui::Margin::symmetric(6, 6))
                .show(ui, |ui| {
                    let inner_w = MENU_W - 12.0;
                    ui.set_min_width(inner_w);
                    ui.set_max_width(inner_w);
                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 2.0);

                    ui.vertical(|ui| {
                        if let Some(nid) = target_node {
                            let node = &tree.nodes[nid as usize];
                            let name = tree.node_name(nid);
                            let sz_str = format_bytes_short(node.metric_size(metric));

                            // Crisp header row: icon dot + elided name + right-aligned size
                            let (hdr_rect, _) = ui.allocate_exact_size(
                                Vec2::new(inner_w, 24.0),
                                Sense::hover(),
                            );
                            let hp = ui.painter_at(hdr_rect);
                            let dot_col = category_color(node.category(), tokens.mode);
                            hp.circle_filled(
                                Pos2::new(hdr_rect.min.x + 9.0, hdr_rect.center().y),
                                3.8,
                                dot_col,
                            );
                            hp.text(
                                Pos2::new(hdr_rect.min.x + 19.0, hdr_rect.center().y),
                                Align2::LEFT_CENTER,
                                elide_text(name, inner_w - 86.0, 12.0),
                                FontId::proportional(12.0),
                                tokens.text_primary,
                            );
                            hp.text(
                                Pos2::new(hdr_rect.max.x - 6.0, hdr_rect.center().y),
                                Align2::RIGHT_CENTER,
                                sz_str,
                                FontId::monospace(10.5),
                                tokens.text_muted,
                            );

                            paint_menu_divider(ui, inner_w, tokens);

                            if menu.allow_jump_to_map
                                && menu_row_button(
                                    ui,
                                    inner_w,
                                    ROW_H,
                                    VectorIcon::Treemap,
                                    "Показать на карте плиток",
                                    tokens.accent,
                                    tokens.accent,
                                    tokens,
                                )
                            {
                                actions.push(CanvasAction::JumpToMap(nid));
                                close = true;
                            }
                            if node.is_dir()
                                && menu_row_button(
                                    ui,
                                    inner_w,
                                    ROW_H,
                                    VectorIcon::Search,
                                    "Детализировать папку",
                                    tokens.text_secondary,
                                    tokens.text_primary,
                                    tokens,
                                )
                            {
                                actions.push(CanvasAction::DrillDown {
                                    node_id: nid,
                                    origin_rect: None,
                                });
                                close = true;
                            }
                            if node.is_dir() && !is_live_scanning {
                                let (lbl, ic_col, tx_col) = if node.is_skipped_fast() {
                                    ("Досканировать папку", tokens.accent, tokens.accent)
                                } else {
                                    ("Пересканировать папку", tokens.text_secondary, tokens.text_primary)
                                };
                                if menu_row_button(
                                    ui,
                                    inner_w,
                                    ROW_H,
                                    VectorIcon::Refresh,
                                    lbl,
                                    ic_col,
                                    tx_col,
                                    tokens,
                                ) {
                                    actions.push(CanvasAction::RescanFolder(nid));
                                    close = true;
                                }
                            }
                            if menu_row_button(
                                ui,
                                inner_w,
                                ROW_H,
                                VectorIcon::FolderOpen,
                                "Показать в Проводнике",
                                tokens.text_secondary,
                                tokens.text_primary,
                                tokens,
                            ) {
                                actions.push(CanvasAction::RevealInExplorer(nid));
                                close = true;
                            }
                            if menu_row_button(
                                ui,
                                inner_w,
                                ROW_H,
                                VectorIcon::Terminal,
                                "Открыть в терминале",
                                tokens.text_secondary,
                                tokens.text_primary,
                                tokens,
                            ) {
                                actions.push(CanvasAction::OpenTerminal(nid));
                                close = true;
                            }
                            if menu_row_button(
                                ui,
                                inner_w,
                                ROW_H,
                                VectorIcon::Copy,
                                "Копировать путь",
                                tokens.text_secondary,
                                tokens.text_primary,
                                tokens,
                            ) {
                                actions.push(CanvasAction::CopyPath(nid));
                                close = true;
                            }
                            if menu_row_button(
                                ui,
                                inner_w,
                                ROW_H,
                                VectorIcon::Info,
                                "Свойства Windows",
                                tokens.text_secondary,
                                tokens.text_primary,
                                tokens,
                            ) {
                                actions.push(CanvasAction::ShowProperties(nid));
                                close = true;
                            }
                            if !is_live_scanning && !node.is_system_meta() && nid != 0 {
                                paint_menu_divider(ui, inner_w, tokens);
                                let remote = is_remote_path(&tree.full_path(nid));
                                let (del_icon, del_label) = if remote {
                                    (VectorIcon::Warning, "Удалить навсегда (SMB)")
                                } else {
                                    (VectorIcon::Trash, "Переместить в корзину")
                                };
                                if menu_row_button(
                                    ui,
                                    inner_w,
                                    ROW_H,
                                    del_icon,
                                    del_label,
                                    tokens.danger,
                                    tokens.danger,
                                    tokens,
                                ) {
                                    actions.push(CanvasAction::RequestDelete(nid));
                                    close = true;
                                }
                            }
                        } else if current_root != 0
                            && menu_row_button(
                                ui,
                                inner_w,
                                ROW_H,
                                VectorIcon::Up,
                                "Подняться на уровень выше",
                                tokens.text_secondary,
                                tokens.text_primary,
                                tokens,
                            )
                        {
                            actions.push(CanvasAction::GoUp);
                            close = true;
                        }
                    });
                });
        });

    // Close cleanly on Escape or any pointer press outside the menu (after the opening frame!)
    if !close && ctx.cumulative_pass_nr() > menu.opened_frame {
        let menu_rect = area_resp.response.rect;
        let dismiss = ctx.input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                return true;
            }
            if i.pointer.any_pressed() {
                if let Some(pos) = i.pointer.interact_pos() {
                    return !menu_rect.contains(pos);
                }
                return true;
            }
            false
        });
        if dismiss {
            close = true;
        }
    }

    (actions, close)
}

fn paint_menu_divider(ui: &mut egui::Ui, width: f32, tokens: &ThemeTokens) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 7.0), Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [Pos2::new(rect.min.x + 4.0, y), Pos2::new(rect.max.x - 4.0, y)],
        Stroke::new(1.0_f32, tokens.border),
    );
}

#[allow(clippy::too_many_arguments)]
fn menu_row_button(
    ui: &mut egui::Ui,
    width: f32,
    height: f32,
    icon: VectorIcon,
    label: &str,
    icon_color: Color32,
    text_color: Color32,
    tokens: &ThemeTokens,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    let painter = ui.painter_at(rect);
    let bg = if resp.hovered() {
        painter.rect_filled(rect, CornerRadius::same(5), tokens.bg_hover);
        tokens.bg_hover
    } else {
        tokens.bg_card
    };
    draw_vector_icon(
        &painter,
        Pos2::new(rect.min.x + 15.0, rect.center().y),
        icon,
        icon_color,
        bg,
        0.92,
    );
    painter.text(
        Pos2::new(rect.min.x + 31.0, rect.center().y),
        Align2::LEFT_CENTER,
        elide_text(label, width - 38.0, 12.2),
        FontId::proportional(12.2),
        text_color,
    );
    resp.clicked()
}

pub fn elide_text(text: &str, max_px: f32, font_size: f32) -> String {
    let avg_char_w = (font_size * 0.59).max(4.6);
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

/// Render a sleek, low-noise aggregate tile representing collapsed tiny siblings (`+ N мелких`).
#[allow(clippy::too_many_arguments)]
fn paint_collapsed_tile(
    painter: &egui::Painter,
    rect: Rect,
    grp: &CollapsedGroup,
    depth: u8,
    is_hovered: bool,
    has_filter: bool,
    zoom_alpha: f32,
    tokens: &ThemeTokens,
) {
    let (mut base_fill, hatch_col, border_col, text_col) = match tokens.mode {
        ThemeMode::Dark => (
            Color32::from_rgb(30, 38, 52),
            Color32::from_rgba_unmultiplied(148, 168, 200, 26),
            Color32::from_rgba_unmultiplied(128, 150, 184, 110),
            Color32::from_rgb(198, 212, 232),
        ),
        ThemeMode::Light => (
            Color32::from_rgb(228, 234, 244),
            Color32::from_rgba_unmultiplied(84, 102, 134, 28),
            Color32::from_rgba_unmultiplied(110, 128, 158, 125),
            Color32::from_rgb(48, 60, 82),
        ),
    };
    if has_filter {
        base_fill = match tokens.mode {
            ThemeMode::Dark => darken(base_fill, 0.35),
            ThemeMode::Light => lighten(base_fill, 0.35),
        };
    } else if is_hovered {
        base_fill = lighten(base_fill, 0.12);
    }

    let rounding = CornerRadius::same(if depth == 0 { 5 } else { 3 });
    painter.rect_filled(rect, rounding, with_alpha(base_fill, (255.0 * zoom_alpha) as u8));

    // Subtle crisp diagonal weave pattern distinguishing collapsed noise from single files
    if rect.width() >= 14.0 && rect.height() >= 14.0 {
        let clip = painter.with_clip_rect(rect.shrink(1.0));
        let step = 10.0_f32;
        let span = rect.width() + rect.height();
        let mut d = 0.0_f32;
        let st = Stroke::new(1.0_f32, with_alpha(hatch_col, (hatch_col.a() as f32 * zoom_alpha) as u8));
        while d < span {
            clip.line_segment(
                [Pos2::new(rect.min.x + d, rect.min.y), Pos2::new(rect.min.x, rect.min.y + d)],
                st,
            );
            d += step;
        }
    }

    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(if is_hovered { 1.4_f32 } else { 1.0_f32 }, if is_hovered { tokens.accent } else { border_col }),
        StrokeKind::Inside,
    );

    if rect.width() >= 48.0 && rect.height() >= 22.0 {
        let clip = painter.with_clip_rect(rect.shrink(2.0));
        let font_sz = if rect.width() >= 115.0 && rect.height() >= 44.0 {
            11.5
        } else {
            9.8
        };
        let title = if rect.width() >= 96.0 {
            format!("+ {} мелких", format_count(grp.hidden_count as u64))
        } else {
            format!("+{}", grp.hidden_count)
        };
        let label = elide_text(&title, rect.width() - 8.0, font_sz);
        let col = with_alpha(text_col, (235.0 * zoom_alpha) as u8);
        if rect.height() >= 40.0 {
            let c = rect.center();
            clip.text(
                Pos2::new(c.x, c.y - font_sz * 0.56),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(font_sz),
                col,
            );
            clip.text(
                Pos2::new(c.x, c.y + font_sz * 0.66),
                Align2::CENTER_CENTER,
                format_bytes_short(grp.total_bytes),
                FontId::monospace((font_sz - 1.0).max(8.5)),
                with_alpha(col, 200),
            );
        } else {
            clip.text(
                rect.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(font_sz),
                col,
            );
        }
    }
}

/// Floating glass tooltip for collapsed visual-noise groups, listing the top 4 hidden items in O(1)!
#[allow(clippy::too_many_arguments)]
fn paint_collapsed_tooltip(
    ui: &egui::Ui,
    bounds: Rect,
    pointer: Pos2,
    tree: &DiskTree,
    current_root: u32,
    grp: &CollapsedGroup,
    metric: SizeMetric,
    tokens: &ThemeTokens,
) {
    if (grp.parent_id as usize) >= tree.nodes.len() || (current_root as usize) >= tree.nodes.len() {
        return;
    }

    // Collect top 4 largest hidden items directly from sorted sibling chain (O(4), zero alloc!)
    let mut preview: [(u32, u64); 4] = [(NONE, 0); 4];
    let mut preview_len = 0usize;
    let mut cur = grp.first_hidden_node;
    while cur != NONE && (cur as usize) < tree.nodes.len() && preview_len < 4 {
        let sz = tree.nodes[cur as usize].metric_size(metric);
        if sz == 0 {
            break;
        }
        preview[preview_len] = (cur, sz);
        preview_len += 1;
        cur = tree.nodes[cur as usize].next_sibling;
    }

    let parent_total = tree.nodes[grp.parent_id as usize].metric_size(metric).max(1) as f64;
    let pct_parent = (grp.total_bytes as f64 / parent_total) * 100.0;
    let is_nested = grp.parent_id != current_root;

    let card_w = 330.0f32.min(bounds.width() - 24.0);
    let card_h = 84.0 + (preview_len as f32) * 16.0 + 22.0;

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
    let painter = painter.with_clip_rect(card_rect.shrink(2.0));

    let pad = 11.0;
    painter.circle_filled(
        Pos2::new(card_rect.min.x + pad + 4.0, card_rect.min.y + pad + 7.0),
        4.5,
        tokens.text_muted,
    );
    painter.text(
        Pos2::new(card_rect.min.x + pad + 15.0, card_rect.min.y + pad + 7.0),
        Align2::LEFT_CENTER,
        format!("+ {} мелких объектов", format_count(grp.hidden_count as u64)),
        FontId::proportional(13.0),
        tokens.text_primary,
    );
    painter.text(
        Pos2::new(card_rect.max.x - pad, card_rect.min.y + pad + 7.0),
        Align2::RIGHT_CENTER,
        format!("{pct_parent:.1}% папки"),
        FontId::monospace(10.8),
        tokens.accent,
    );

    let parent_path = tree.full_path(grp.parent_id);
    painter.text(
        Pos2::new(card_rect.min.x + pad, card_rect.min.y + pad + 24.0),
        Align2::LEFT_CENTER,
        elide_middle(&parent_path, 45),
        FontId::monospace(10.0),
        tokens.text_muted,
    );

    let div_y = card_rect.min.y + pad + 35.0;
    painter.add(Shape::line_segment(
        [Pos2::new(card_rect.min.x + pad, div_y), Pos2::new(card_rect.max.x - pad, div_y)],
        Stroke::new(1.0_f32, tokens.border),
    ));

    painter.text(
        Pos2::new(card_rect.min.x + pad, div_y + 14.0),
        Align2::LEFT_CENTER,
        format!("Суммарный объём: {}", format_bytes(grp.total_bytes)),
        FontId::proportional(12.0),
        tokens.text_primary,
    );

    let mut row_y = div_y + 33.0;
    for &(nid, sz) in &preview[..preview_len] {
        let nm = tree.node_name(nid);
        let is_d = tree.nodes[nid as usize].is_dir();
        let line = format!("{} {}", if is_d { "›" } else { "•" }, elide_text(nm, card_w - 110.0, 10.5));
        painter.text(
            Pos2::new(card_rect.min.x + pad + 2.0, row_y),
            Align2::LEFT_CENTER,
            line,
            FontId::proportional(10.5),
            tokens.text_secondary,
        );
        painter.text(
            Pos2::new(card_rect.max.x - pad, row_y),
            Align2::RIGHT_CENTER,
            format_bytes_short(sz),
            FontId::monospace(10.2),
            tokens.text_muted,
        );
        row_y += 16.0;
    }

    let hint = if is_nested {
        "Клик — открыть папку и увидеть подробнее"
    } else {
        "Клик — выделить первый объект в дереве слева"
    };
    painter.text(
        Pos2::new(card_rect.min.x + pad, card_rect.max.y - 12.0),
        Align2::LEFT_CENTER,
        hint,
        FontId::proportional(10.3),
        tokens.success,
    );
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

/// Render hatched virtual tile for `[Свободное место]` or `[Система / Недоступно]`.
#[allow(clippy::too_many_arguments)]
fn paint_virtual_tile(
    painter: &egui::Painter,
    rect: Rect,
    node_id: u32,
    tree: &DiskTree,
    metric: SizeMetric,
    is_hovered: bool,
    is_live_scanning: bool,
    zoom_alpha: f32,
    tokens: &ThemeTokens,
) {
    let (free_b, unaccounted_b) = tree.virtual_volume_blocks(metric);
    let is_free = node_id == VIRTUAL_FREE;
    let bytes = if is_free { free_b } else { unaccounted_b };
    let vol_total = tree.volume_total_bytes.unwrap_or(1).max(1) as f64;
    let pct = (bytes as f64 / vol_total) * 100.0;
    let unacc_label = if is_live_scanning {
        "Сканируется..."
    } else {
        "Система / Недоступно"
    };

    let (base_fill, hatch_col, border_col, title_col, title) = if is_free {
        match tokens.mode {
            ThemeMode::Dark => (
                Color32::from_rgb(19, 32, 34),
                Color32::from_rgba_unmultiplied(56, 201, 134, 24),
                Color32::from_rgba_unmultiplied(56, 201, 134, 105),
                Color32::from_rgb(138, 224, 182),
                "Свободное место",
            ),
            ThemeMode::Light => (
                Color32::from_rgb(230, 247, 239),
                Color32::from_rgba_unmultiplied(26, 158, 99, 28),
                Color32::from_rgba_unmultiplied(26, 158, 99, 120),
                Color32::from_rgb(20, 122, 76),
                "Свободное место",
            ),
        }
    } else {
        match tokens.mode {
            ThemeMode::Dark => (
                Color32::from_rgb(33, 31, 38),
                Color32::from_rgba_unmultiplied(245, 178, 66, 24),
                Color32::from_rgba_unmultiplied(245, 178, 66, 95),
                Color32::from_rgb(235, 193, 118),
                unacc_label,
            ),
            ThemeMode::Light => (
                Color32::from_rgb(248, 241, 228),
                Color32::from_rgba_unmultiplied(212, 132, 22, 26),
                Color32::from_rgba_unmultiplied(212, 132, 22, 115),
                Color32::from_rgb(156, 98, 16),
                unacc_label,
            ),
        }
    };

    let fill = if is_hovered {
        lighten(base_fill, 0.08)
    } else {
        base_fill
    };
    let rounding = CornerRadius::same(5);
    painter.rect_filled(rect, rounding, with_alpha(fill, (255.0 * zoom_alpha) as u8));

    // Crisp clipped diagonal hatching pattern
    let clipped_painter = painter.with_clip_rect(rect.shrink(1.0));
    let step = 14.0_f32;
    let span = rect.width() + rect.height();
    let mut d = 0.0_f32;
    let stroke = Stroke::new(1.1_f32, with_alpha(hatch_col, (hatch_col.a() as f32 * zoom_alpha) as u8));
    while d < span {
        let p0 = Pos2::new(rect.min.x + d, rect.min.y);
        let p1 = Pos2::new(rect.min.x, rect.min.y + d);
        clipped_painter.line_segment([p0, p1], stroke);
        d += step;
    }

    painter.rect_stroke(
        rect,
        rounding,
        Stroke::new(1.2_f32, border_col),
        StrokeKind::Inside,
    );

    if rect.width() >= 70.0 && rect.height() >= 30.0 {
        let center = rect.center();
        let font_sz = if rect.width() >= 160.0 && rect.height() >= 64.0 {
            13.5
        } else {
            11.0
        };
        let label = elide_text(title, rect.width() - 16.0, font_sz);
        if rect.height() >= 48.0 {
            painter.text(
                Pos2::new(center.x, center.y - font_sz * 0.65),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(font_sz),
                title_col,
            );
            painter.text(
                Pos2::new(center.x, center.y + font_sz * 0.65),
                Align2::CENTER_CENTER,
                format!("{} ({pct:.1}%)", format_bytes_short(bytes)),
                FontId::monospace((font_sz - 1.0).max(9.5)),
                with_alpha(title_col, 215),
            );
        } else {
            painter.text(
                center,
                Align2::CENTER_CENTER,
                format!("{label}  {}", format_bytes_short(bytes)),
                FontId::proportional(font_sz),
                title_col,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_virtual_tooltip(
    ui: &egui::Ui,
    bounds: Rect,
    pointer: Pos2,
    tree: &DiskTree,
    node_id: u32,
    metric: SizeMetric,
    is_live_scanning: bool,
    tokens: &ThemeTokens,
) {
    let (free_b, unaccounted_b) = tree.virtual_volume_blocks(metric);
    let vol_total = tree.volume_total_bytes.unwrap_or(1).max(1);
    let is_free = node_id == VIRTUAL_FREE;
    let bytes = if is_free { free_b } else { unaccounted_b };
    let pct = (bytes as f64 / vol_total as f64) * 100.0;

    let card_w = 380.0f32.min(bounds.width() - 24.0);
    let card_h = if is_free { 92.0 } else { 114.0 };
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
    let painter = painter.with_clip_rect(card_rect.shrink(2.0));

    let pad = 11.0;
    let dot_col = if is_free { tokens.success } else { tokens.warning };
    painter.circle_filled(Pos2::new(card_rect.min.x + pad + 4.0, card_rect.min.y + pad + 7.0), 4.5, dot_col);
    let title = if is_free {
        "Свободное место на томе"
    } else if is_live_scanning {
        "Сканируется (оставшийся объём)"
    } else {
        "Система / Недоступно"
    };
    painter.text(
        Pos2::new(card_rect.min.x + pad + 15.0, card_rect.min.y + pad + 7.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.0),
        tokens.text_primary,
    );
    painter.text(
        Pos2::new(card_rect.max.x - pad, card_rect.min.y + pad + 7.0),
        Align2::RIGHT_CENTER,
        format!("{pct:.1}% тома"),
        FontId::monospace(11.0),
        dot_col,
    );

    let div_y = card_rect.min.y + pad + 24.0;
    painter.add(Shape::line_segment(
        [Pos2::new(card_rect.min.x + pad, div_y), Pos2::new(card_rect.max.x - pad, div_y)],
        Stroke::new(1.0_f32, tokens.border),
    ));

    painter.text(
        Pos2::new(card_rect.min.x + pad, div_y + 16.0),
        Align2::LEFT_CENTER,
        format!("Объём: {} из {}", format_bytes(bytes), format_bytes(vol_total)),
        FontId::proportional(12.0),
        tokens.text_primary,
    );

    if is_free {
        let used = vol_total.saturating_sub(free_b);
        painter.text(
            Pos2::new(card_rect.min.x + pad, div_y + 35.0),
            Align2::LEFT_CENTER,
            format!("Занято на диске: {} ({:.1}%)", format_bytes(used), (used as f64 / vol_total as f64) * 100.0),
            FontId::proportional(11.0),
            tokens.text_secondary,
        );
    } else if is_live_scanning {
        painter.text(
            Pos2::new(card_rect.min.x + pad, div_y + 35.0),
            Align2::LEFT_CENTER,
            "Область ещё обходится сканером — размер уменьшается в live-режиме.",
            FontId::proportional(10.6),
            tokens.text_secondary,
        );
        painter.text(
            Pos2::new(card_rect.min.x + pad, div_y + 52.0),
            Align2::LEFT_CENTER,
            "Кликайте по уже найденным папкам, чтобы сразу смотреть их содержимое.",
            FontId::proportional(10.6),
            tokens.accent,
        );
    } else {
        painter.text(
            Pos2::new(card_rect.min.x + pad, div_y + 35.0),
            Align2::LEFT_CENTER,
            "Защищённые папки, теневые копии (VSS), $Recycle.Bin, NTFS.",
            FontId::proportional(10.8),
            tokens.text_secondary,
        );
        painter.text(
            Pos2::new(card_rect.min.x + pad, div_y + 52.0),
            Align2::LEFT_CENTER,
            "Совет: нажмите «MFT (Админ)» для полного доступа.",
            FontId::proportional(10.8),
            tokens.warning,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::FLAG_IS_DIR;

    #[test]
    fn context_menu_layout_is_strictly_vertical_on_ultrawide_21_9() {
        let mut tree = DiskTree::new(r"C:\".to_owned(), 16);
        let users = tree.add_child(0, "Users", 0, 0, FLAG_IS_DIR);
        let docs = tree.add_child(users, "Documents", 0, 0, FLAG_IS_DIR);
        let video = tree.add_child(docs, "demo.mkv", 500_000_000, 500_000_000, 0);
        tree.finalize(SizeMetric::Logical);

        let tokens = ThemeTokens::from_mode(ThemeMode::Dark);
        let screen = Rect::from_min_size(Pos2::ZERO, Vec2::new(3440.0, 1440.0));
        let ctx = egui::Context::default();

        // Simulate sequence:
        // 1) Root level right-click on folder
        // 2) Drilled down into Users -> right-click on nested folder near center
        // 3) Drilled down into Documents -> right-click on file at bottom-right corner of 21:9 monitor
        // 4) Drilled down into Documents -> right-click on background gap (node_id = None -> GoUp only)
        let cases = [
            (0u32, Some(users), Pos2::new(900.0, 420.0), 1u64, 180.0f32),
            (users, Some(docs), Pos2::new(1900.0, 600.0), 2u64, 180.0f32),
            (docs, Some(video), Pos2::new(3425.0, 1425.0), 3u64, 150.0f32),
            (docs, None, Pos2::new(3410.0, 1410.0), 4u64, 34.0f32),
        ];

        for (cur_root, nid, click_pos, seq, min_h) in cases {
            let menu = ContextMenuState {
                pos: click_pos,
                node_id: nid,
                allow_jump_to_map: false,
                open_seq: seq,
                opened_frame: ctx.cumulative_pass_nr(),
            };
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                let (_acts, closed) = show_custom_context_menu(
                    ctx,
                    &menu,
                    &tree,
                    cur_root,
                    SizeMetric::Logical,
                    false,
                    &tokens,
                );
                assert!(!closed, "menu should stay open on frame of creation (case {seq})");
            });

            let area_id = egui::Id::new(("diskpulse_ctx_menu", seq & 1));
            let rect = ctx
                .memory(|m| m.area_rect(area_id))
                .expect("context menu area rect must exist");

            assert!(
                rect.width() >= 240.0 && rect.width() <= 260.0,
                "case {seq}: expected fixed ~248px width, got {:?}",
                rect
            );
            assert!(
                rect.height() >= min_h,
                "case {seq}: expected vertical menu height >= {min_h}, got {:?}",
                rect
            );
            assert!(
                screen.contains_rect(rect),
                "case {seq}: menu rect {:?} overflowed 3440x1440 screen {:?}",
                rect,
                screen
            );
        }
    }
}
