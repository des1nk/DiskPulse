use std::collections::HashSet;

use eframe::egui::{self, Align2, CornerRadius, FontId, Pos2, Rect, Sense, Vec2};

use crate::model::{
    format_bytes_short, format_delta_bytes, DiffSnapshot, DiskTree, SizeMetric,
};
use crate::viz::{
    age_heatmap_color, category_color, diff_delta_color, with_alpha, ColorMode, ThemeTokens,
};

use super::treemap_view::{elide_text, CanvasAction};

struct FlatRow {
    node_id: u32,
    depth: u16,
    parent_size: u64,
}

/// Synchronized, virtualized hierarchical directory tree sidebar (TreeSize / WizTree style),
/// plus instant deep subtree search results when `search_query` is non-empty!
#[allow(clippy::too_many_arguments)]
pub fn show_tree_panel(
    ui: &mut egui::Ui,
    tree: &DiskTree,
    current_root: u32,
    metric: SizeMetric,
    expanded: &mut HashSet<u32>,
    selected_node: Option<u32>,
    hovered_node: Option<u32>,
    search_query: &str,
    color_mode: ColorMode,
    today_days: u16,
    diff_snapshot: Option<&DiffSnapshot>,
    tokens: &ThemeTokens,
) -> Vec<CanvasAction> {
    let mut actions = Vec::new();
    if (current_root as usize) >= tree.nodes.len() {
        return actions;
    }
    let active_diff = diff_snapshot.filter(|s| s.matches_root(&tree.root_path));
    let trimmed_q = search_query.trim();

    if !trimmed_q.is_empty() {
        let matches = tree.search_in_subtree(current_root, trimmed_q, metric, 250);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Поиск: {} найдено", matches.len()))
                    .strong()
                    .size(12.5)
                    .color(tokens.accent),
            );
        });
        ui.add_space(4.0);

        if matches.is_empty() {
            ui.label(
                egui::RichText::new("Совпадений в текущей папке не найдено")
                    .size(12.0)
                    .color(tokens.text_muted),
            );
            return actions;
        }

        let max_sz = matches
            .first()
            .map(|&id| tree.nodes[id as usize].metric_size(metric))
            .unwrap_or(1)
            .max(1);
        let row_h = 34.0;
        egui::ScrollArea::vertical()
            .id_salt("search_results_scroll")
            .auto_shrink([false, false])
            .show_rows(ui, row_h, matches.len(), |ui, range| {
                for &nid in &matches[range] {
                    let node = &tree.nodes[nid as usize];
                    let name = tree.node_name(nid);
                    let path = tree.full_path(nid);
                    let sz = node.metric_size(metric);
                    let share = (sz as f64 / max_sz as f64).clamp(0.0, 1.0) as f32;
                    let cat_col = category_color(node.category(), tokens.mode);

                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), row_h - 2.0),
                        Sense::click(),
                    );
                    let p = ui.painter_at(rect);
                    if selected_node == Some(nid) {
                        p.rect_filled(rect, CornerRadius::same(4), tokens.bg_selected);
                    } else if resp.hovered() {
                        p.rect_filled(rect, CornerRadius::same(4), tokens.bg_hover);
                    }

                    let bar_w = (rect.width() * share).max(2.0);
                    p.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(rect.min.x, rect.max.y - 2.0),
                            Pos2::new(rect.min.x + bar_w, rect.max.y),
                        ),
                        CornerRadius::same(1),
                        with_alpha(cat_col, 180),
                    );

                    p.circle_filled(Pos2::new(rect.min.x + 9.0, rect.min.y + 11.0), 3.6, cat_col);
                    let max_w = (rect.width() - 88.0).max(32.0);
                    p.text(
                        Pos2::new(rect.min.x + 19.0, rect.min.y + 11.0),
                        Align2::LEFT_CENTER,
                        elide_text(name, max_w, 12.0),
                        FontId::proportional(12.0),
                        tokens.text_primary,
                    );
                    p.text(
                        Pos2::new(rect.min.x + 19.0, rect.min.y + 24.0),
                        Align2::LEFT_CENTER,
                        elide_text(&path, rect.width() - 26.0, 9.5),
                        FontId::monospace(9.5),
                        tokens.text_muted,
                    );
                    p.text(
                        Pos2::new(rect.max.x - 6.0, rect.min.y + 11.0),
                        Align2::RIGHT_CENTER,
                        format_bytes_short(sz),
                        FontId::monospace(11.0),
                        tokens.text_primary,
                    );

                    if resp.clicked() {
                        let target_dir = if node.is_dir() { nid } else { node.parent };
                        if target_dir != crate::model::NONE && target_dir != current_root {
                            actions.push(CanvasAction::DrillDown {
                                node_id: target_dir,
                                origin_rect: None,
                            });
                        }
                        actions.push(CanvasAction::Select(nid));
                    }
                    if resp.double_clicked() {
                        actions.push(CanvasAction::RevealInExplorer(nid));
                    }
                    if resp.secondary_clicked() {
                        let pos = resp.interact_pointer_pos().unwrap_or_else(|| rect.center());
                        actions.push(CanvasAction::OpenContextMenu {
                            node_id: Some(nid),
                            pos,
                            allow_jump_to_map: false,
                        });
                    }
                }
            });
        return actions;
    }

    // Header row
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Структура папок")
                .strong()
                .size(12.5)
                .color(tokens.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !expanded.is_empty() && ui.small_button("Свернуть").clicked() {
                expanded.clear();
            }
        });
    });
    ui.add_space(2.0);

    // Flatten visible rows starting from `current_root` children (fast, bounded to visible expanded tree)
    let mut rows = Vec::with_capacity(256);
    let root_size = tree.nodes[current_root as usize].metric_size(metric).max(1);
    collect_visible_rows(tree, current_root, 0, root_size, metric, expanded, &mut rows, 4000);

    if rows.is_empty() {
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("Нет вложенных элементов")
                .size(12.0)
                .color(tokens.text_muted),
        );
        return actions;
    }

    let row_height = 25.0;
    egui::ScrollArea::vertical()
        .id_salt("tree_sidebar_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_height, rows.len(), |ui, range| {
            for row in &rows[range] {
                let node = &tree.nodes[row.node_id as usize];
                let name = tree.node_name(row.node_id);
                let sz = node.metric_size(metric);
                let share = (sz as f64 / row.parent_size.max(1) as f64).clamp(0.0, 1.0) as f32;

                let is_sel = selected_node == Some(row.node_id);
                let is_hov = hovered_node == Some(row.node_id);
                let is_exp = expanded.contains(&row.node_id);

                let (rect, resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), row_height),
                    Sense::click(),
                );

                if resp.hovered() {
                    actions.push(CanvasAction::Hover(Some(row.node_id)));
                }

                let painter = ui.painter_at(rect);

                // Row background
                if is_sel {
                    painter.rect_filled(rect, CornerRadius::same(4), tokens.bg_selected);
                } else if resp.hovered() || is_hov {
                    painter.rect_filled(rect, CornerRadius::same(4), tokens.bg_hover);
                }

                // Inline proportional heatbar along bottom/background of row
                let row_delta = if color_mode == ColorMode::Diff {
                    active_diff.map(|s| s.delta_for(tree, row.node_id))
                } else {
                    None
                };
                let cat_col = match color_mode {
                    ColorMode::Category => category_color(node.category(), tokens.mode),
                    ColorMode::Age => age_heatmap_color(node.modified_days, today_days, tokens.mode),
                    ColorMode::Diff => row_delta
                        .map(|d| diff_delta_color(d, tokens.mode))
                        .unwrap_or_else(|| category_color(node.category(), tokens.mode)),
                };
                let bar_w = (rect.width() * share).max(if sz > 0 { 2.0 } else { 0.0 });
                let bar_rect = Rect::from_min_max(
                    Pos2::new(rect.min.x, rect.max.y - 2.5),
                    Pos2::new(rect.min.x + bar_w, rect.max.y),
                );
                painter.rect_filled(bar_rect, CornerRadius::same(1), with_alpha(cat_col, 175));

                let indent = (row.depth as f32 * 14.0).min(112.0);
                let mut x = rect.min.x + 6.0 + indent;

                // Expand/collapse crisp vector chevron for directories
                let chevron_rect = Rect::from_min_size(
                    Pos2::new(x - 2.0, rect.min.y),
                    Vec2::new(16.0, row_height),
                );
                let has_children = node.is_dir()
                    && (node.first_child != crate::model::NONE
                        || node.file_count > 0
                        || node.dir_count > 0);
                if has_children {
                    let c = chevron_rect.center();
                    let pts = if is_exp {
                        vec![
                            Pos2::new(c.x - 4.0, c.y - 2.0),
                            Pos2::new(c.x + 4.0, c.y - 2.0),
                            Pos2::new(c.x, c.y + 3.0),
                        ]
                    } else {
                        vec![
                            Pos2::new(c.x - 2.5, c.y - 4.0),
                            Pos2::new(c.x + 3.0, c.y),
                            Pos2::new(c.x - 2.5, c.y + 4.0),
                        ]
                    };
                    painter.add(egui::Shape::convex_polygon(
                        pts,
                        tokens.text_secondary,
                        egui::Stroke::NONE,
                    ));
                }
                x += 16.0;

                // Category color dot
                painter.circle_filled(Pos2::new(x + 3.0, rect.center().y), 3.6, cat_col);
                x += 12.0;

                // Right-aligned size + percentage (or Δ delta in Diff mode!)
                let size_str = if node.is_skipped_fast() {
                    "[кэш]".to_owned()
                } else {
                    format_bytes_short(sz)
                };
                let (right_col_str, right_col_color, right_reserved) =
                    if let Some(d) = row_delta.filter(|&v| v != 0) {
                        let col = if d > 0 { tokens.danger } else { tokens.success };
                        (format_delta_bytes(d), col, 128.0_f32)
                    } else if node.is_skipped_fast() {
                        ("—".to_owned(), tokens.text_muted, 94.0_f32)
                    } else {
                        (format!("{:.0}%", share * 100.0), tokens.text_muted, 94.0_f32)
                    };
                let max_name_w = (rect.max.x - right_reserved - x).max(24.0);
                let label = elide_text(name, max_name_w, 12.0);

                painter.text(
                    Pos2::new(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(12.0),
                    if node.is_access_denied() {
                        tokens.warning
                    } else if node.is_skipped_fast() {
                        tokens.text_muted
                    } else {
                        tokens.text_primary
                    },
                );

                let size_x = if right_reserved > 100.0 {
                    rect.max.x - 68.0
                } else {
                    rect.max.x - 36.0
                };
                painter.text(
                    Pos2::new(size_x, rect.center().y),
                    Align2::RIGHT_CENTER,
                    size_str,
                    FontId::monospace(11.0),
                    if node.is_skipped_fast() {
                        tokens.accent
                    } else {
                        tokens.text_primary
                    },
                );
                painter.text(
                    Pos2::new(rect.max.x - 6.0, rect.center().y),
                    Align2::RIGHT_CENTER,
                    right_col_str,
                    FontId::monospace(10.0),
                    right_col_color,
                );

                // Click handling: chevron toggles expand; clicking row selects; double-click drills down!
                if resp.clicked() {
                    let clicked_chevron = resp
                        .interact_pointer_pos()
                        .map(|p| chevron_rect.contains(p))
                        .unwrap_or(false);
                    if clicked_chevron && has_children {
                        if is_exp {
                            expanded.remove(&row.node_id);
                        } else {
                            expanded.insert(row.node_id);
                        }
                    } else {
                        actions.push(CanvasAction::Select(row.node_id));
                    }
                }
                if resp.double_clicked() {
                    if node.is_dir() {
                        actions.push(CanvasAction::DrillDown {
                            node_id: row.node_id,
                            origin_rect: None,
                        });
                    } else {
                        actions.push(CanvasAction::RevealInExplorer(row.node_id));
                    }
                }

                if resp.secondary_clicked() {
                    let pos = resp.interact_pointer_pos().unwrap_or_else(|| rect.center());
                    actions.push(CanvasAction::OpenContextMenu {
                        node_id: Some(row.node_id),
                        pos,
                        allow_jump_to_map: false,
                    });
                }
            }
        });

    actions
}

#[allow(clippy::too_many_arguments)]
fn collect_visible_rows(
    tree: &DiskTree,
    parent_id: u32,
    depth: u16,
    parent_size: u64,
    metric: SizeMetric,
    expanded: &HashSet<u32>,
    out: &mut Vec<FlatRow>,
    max_rows: usize,
) {
    if out.len() >= max_rows {
        return;
    }
    let mut shown = 0usize;
    for child in tree.children(parent_id) {
        if out.len() >= max_rows || shown >= 400 {
            break;
        }
        out.push(FlatRow {
            node_id: child,
            depth,
            parent_size,
        });
        shown += 1;
        let node = &tree.nodes[child as usize];
        if node.is_dir() && expanded.contains(&child) {
            let child_sz = node.metric_size(metric).max(1);
            collect_visible_rows(tree, child, depth + 1, child_sz, metric, expanded, out, max_rows);
        }
    }
}
