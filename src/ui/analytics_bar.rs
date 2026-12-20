use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::model::{
    format_bytes, format_bytes_short, format_count, DiskTree, FileCategory, SizeMetric,
};
use crate::viz::{category_color, with_alpha, ThemeTokens};

use super::treemap_view::{elide_text, show_node_context_menu, CanvasAction};

/// Render the interactive file-category breakdown bar + clickable filter chips.
pub fn show_category_strip(
    ui: &mut egui::Ui,
    tree: &DiskTree,
    metric: SizeMetric,
    active_category: &mut Option<FileCategory>,
    tokens: &ThemeTokens,
) {
    // Collect non-zero categories sorted by selected metric desc
    let mut cats: Vec<(FileCategory, u64, u64)> = FileCategory::ALL
        .iter()
        .skip(1) // skip Folder
        .filter_map(|&cat| {
            let st = tree.category_stats[cat as usize];
            let sz = match metric {
                SizeMetric::Logical => st.size,
                SizeMetric::Allocated => st.allocated,
            };
            if sz > 0 {
                Some((cat, sz, st.count))
            } else {
                None
            }
        })
        .collect();
    cats.sort_unstable_by(|a, b| b.1.cmp(&a.1));

    let total: u64 = cats.iter().map(|c| c.1).sum();
    if total == 0 {
        return;
    }

    // Stacked proportional bar
    let bar_h = 8.0;
    let (bar_rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), bar_h),
        Sense::click(),
    );
    let painter = ui.painter_at(bar_rect);
    painter.rect_filled(bar_rect, CornerRadius::same(4), tokens.bg_elevated);

    let mut x = bar_rect.min.x;
    for &(cat, sz, _) in &cats {
        let w = (bar_rect.width() * (sz as f64 / total as f64) as f32).max(1.0);
        let seg = Rect::from_min_max(
            Pos2::new(x, bar_rect.min.y),
            Pos2::new((x + w).min(bar_rect.max.x), bar_rect.max.y),
        );
        let mut col = category_color(cat, tokens.mode);
        if let Some(active) = *active_category {
            if active != cat {
                col = with_alpha(col, 70);
            }
        }
        painter.rect_filled(seg, CornerRadius::same(2), col);

        if resp.clicked() {
            if let Some(ptr) = resp.interact_pointer_pos() {
                if seg.contains(ptr) {
                    *active_category = if *active_category == Some(cat) {
                        None
                    } else {
                        Some(cat)
                    };
                }
            }
        }
        x += w + 1.0;
        if x >= bar_rect.max.x {
            break;
        }
    }

    ui.add_space(4.0);

    // Single-row horizontally scrollable legend chips (never expands footer vertically!)
    egui::ScrollArea::horizontal()
        .id_salt("cat_legend_scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 2.0);
                for &(cat, sz, count) in cats.iter().take(9) {
                    let pct = (sz as f64 / total as f64) * 100.0;
                    let selected = *active_category == Some(cat);
                    let col = category_color(cat, tokens.mode);

                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        "● ",
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(11.0),
                            color: if selected { Color32::WHITE } else { col },
                            ..Default::default()
                        },
                    );
                    job.append(
                        &format!("{} {} ({pct:.0}%)", cat.label(), format_bytes_short(sz)),
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(11.0),
                            color: if selected { Color32::WHITE } else { tokens.text_secondary },
                            ..Default::default()
                        },
                    );
                    let btn = egui::Button::new(job)
                        .fill(if selected { col } else { tokens.bg_elevated })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if selected { col } else { tokens.border },
                        ))
                        .corner_radius(CornerRadius::same(12));

                    let r = ui.add(btn).on_hover_text(format!(
                        "{}: {} файлов ({})\nКлик — подсветить на карте",
                        cat.label(),
                        format_count(count),
                        format_bytes(sz)
                    ));
                    if r.clicked() {
                        *active_category = if selected { None } else { Some(cat) };
                    }
                }
                if active_category.is_some()
                    && ui
                        .small_button(egui::RichText::new("✕ Сбросить").color(tokens.accent))
                        .clicked()
                {
                    *active_category = None;
                }
            });
        });
}

/// Full-canvas analytics view: Top 150 Largest Files + Top Extensions table.
/// Returns `(actions, jump_to_treemap)`.
pub fn show_top_files_view(
    ui: &mut egui::Ui,
    tree: &DiskTree,
    metric: SizeMetric,
    selected_node: Option<u32>,
    search_query: &str,
    is_live_scanning: bool,
    tokens: &ThemeTokens,
) -> (Vec<CanvasAction>, bool) {
    let mut actions = Vec::new();
    let mut jump_to_map = false;
    let q = search_query.trim().to_ascii_lowercase();

    let total_w = ui.available_width();
    let left_w = (total_w * 0.64).max(320.0);
    let right_w = (total_w - left_w - 14.0).max(200.0);
    let avail_h = ui.available_height();

    ui.horizontal_top(|ui| {
        // Left: Top Largest Files
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, avail_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.label(
                    egui::RichText::new(if is_live_scanning {
                        "Крупнейшие файлы (найденные в текущей ветке)"
                    } else {
                        "Крупнейшие файлы"
                    })
                    .strong()
                    .size(14.0)
                    .color(tokens.text_primary),
                );
                ui.add_space(4.0);

                let mut filtered: Vec<u32> = tree
                    .largest_files
                    .iter()
                    .copied()
                    .filter(|&nid| (nid as usize) < tree.nodes.len())
                    .filter(|&nid| {
                        if q.is_empty() {
                            return true;
                        }
                        if let Some(ext) = q.strip_prefix("*.") {
                            tree.node_ext(nid) == ext
                        } else {
                            tree.node_name(nid).to_lowercase().contains(&q)
                        }
                    })
                    .collect();
                filtered.sort_unstable_by(|&a, &b| {
                    tree.nodes[b as usize]
                        .metric_size(metric)
                        .cmp(&tree.nodes[a as usize].metric_size(metric))
                });

                if filtered.is_empty() {
                    ui.add_space(16.0);
                    ui.label(
                        egui::RichText::new(if is_live_scanning {
                            "Идёт сбор крупных файлов..."
                        } else {
                            "Файлы не найдены по текущему фильтру"
                        })
                        .size(12.5)
                        .color(tokens.text_muted),
                    );
                    return;
                }

                let max_sz = filtered
                    .first()
                    .map(|&id| tree.nodes[id as usize].metric_size(metric))
                    .unwrap_or(1)
                    .max(1);

                egui::ScrollArea::vertical()
                    .id_salt("top_files_scroll")
                    .auto_shrink([false, false])
                    .show_rows(ui, 36.0, filtered.len(), |ui, range| {
                        for (idx, &nid) in filtered[range.clone()].iter().enumerate() {
                            let rank = range.start + idx + 1;
                            let node = &tree.nodes[nid as usize];
                            let name = tree.node_name(nid);
                            let full_path = tree.full_path(nid);
                            let sz = node.metric_size(metric);
                            let frac = (sz as f64 / max_sz as f64) as f32;
                            let col = category_color(node.category(), tokens.mode);
                            let is_sel = selected_node == Some(nid);

                            let (rect, resp) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 34.0),
                                Sense::click(),
                            );
                            let p = ui.painter_at(rect);
                            let bg = if is_sel {
                                tokens.bg_selected
                            } else if resp.hovered() {
                                tokens.bg_hover
                            } else {
                                tokens.bg_card
                            };
                            p.rect_filled(rect, CornerRadius::same(6), bg);
                            p.rect_stroke(
                                rect,
                                CornerRadius::same(6),
                                Stroke::new(
                                    1.0_f32,
                                    if is_sel { tokens.accent } else { tokens.border },
                                ),
                                StrokeKind::Inside,
                            );

                            // Bottom progress indicator
                            let bar = Rect::from_min_max(
                                Pos2::new(rect.min.x + 2.0, rect.max.y - 3.0),
                                Pos2::new(
                                    rect.min.x + 2.0 + (rect.width() - 4.0) * frac,
                                    rect.max.y - 1.0,
                                ),
                            );
                            p.rect_filled(bar, CornerRadius::same(1), col);

                            p.text(
                                Pos2::new(rect.min.x + 10.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("#{rank}"),
                                egui::FontId::monospace(10.5),
                                tokens.text_muted,
                            );
                            p.circle_filled(Pos2::new(rect.min.x + 42.0, rect.center().y), 4.0, col);

                            let max_text_w = (rect.width() - 160.0).max(60.0);
                            p.text(
                                Pos2::new(rect.min.x + 54.0, rect.min.y + 11.0),
                                egui::Align2::LEFT_CENTER,
                                elide_text(name, max_text_w, 12.0),
                                egui::FontId::proportional(12.0),
                                tokens.text_primary,
                            );
                            p.text(
                                Pos2::new(rect.min.x + 54.0, rect.min.y + 24.0),
                                egui::Align2::LEFT_CENTER,
                                elide_text(&full_path, max_text_w, 9.8),
                                egui::FontId::monospace(9.8),
                                tokens.text_muted,
                            );
                            p.text(
                                Pos2::new(rect.max.x - 10.0, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                format_bytes(sz),
                                egui::FontId::monospace(12.0),
                                tokens.text_primary,
                            );

                            if resp.clicked() {
                                let parent = node.parent;
                                if parent != crate::model::NONE {
                                    actions.push(CanvasAction::DrillDown {
                                        node_id: parent,
                                        origin_rect: None,
                                    });
                                }
                                actions.push(CanvasAction::Select(nid));
                            }
                            if resp.double_clicked() {
                                actions.push(CanvasAction::RevealInExplorer(nid));
                            }
                            resp.context_menu(|ui| {
                                if ui.button("⊞ Показать на карте плиток").clicked() {
                                    let parent = node.parent;
                                    if parent != crate::model::NONE {
                                        actions.push(CanvasAction::DrillDown {
                                            node_id: parent,
                                            origin_rect: None,
                                        });
                                    }
                                    actions.push(CanvasAction::Select(nid));
                                    jump_to_map = true;
                                    ui.close_menu();
                                }
                                ui.separator();
                                show_node_context_menu(
                                    ui,
                                    tree,
                                    nid,
                                    is_live_scanning,
                                    &mut actions,
                                );
                            });
                        }
                    });
            },
        );

        ui.add_space(10.0);

        // Right: Top Extensions breakdown
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, avail_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.label(
                    egui::RichText::new("Топ расширений")
                        .strong()
                        .size(14.0)
                        .color(tokens.text_primary),
                );
                ui.add_space(4.0);

                let total_bytes = tree.nodes[0].metric_size(metric).max(1) as f64;
                let mut ext_indices: Vec<usize> = (0..tree.ext_stats.len()).collect();
                ext_indices.sort_unstable_by(|&a, &b| {
                    let sa = match metric {
                        SizeMetric::Logical => tree.ext_stats[a].size,
                        SizeMetric::Allocated => tree.ext_stats[a].allocated,
                    };
                    let sb = match metric {
                        SizeMetric::Logical => tree.ext_stats[b].size,
                        SizeMetric::Allocated => tree.ext_stats[b].allocated,
                    };
                    sb.cmp(&sa)
                });
                ext_indices.truncate(80);

                if ext_indices.is_empty() {
                    ui.add_space(16.0);
                    ui.label(
                        egui::RichText::new("Нет данных по расширениям")
                            .size(12.0)
                            .color(tokens.text_muted),
                    );
                    return;
                }

                egui::ScrollArea::vertical()
                    .id_salt("top_exts_scroll")
                    .auto_shrink([false, false])
                    .show_rows(ui, 28.0, ext_indices.len(), |ui, range| {
                        for &ei in &ext_indices[range] {
                            let stat = &tree.ext_stats[ei];
                            let sz = match metric {
                                SizeMetric::Logical => stat.size,
                                SizeMetric::Allocated => stat.allocated,
                            };
                            let pct = (sz as f64 / total_bytes) * 100.0;
                            let col = category_color(stat.category, tokens.mode);

                            let (rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 26.0),
                                Sense::hover(),
                            );
                            let p = ui.painter_at(rect);
                            p.rect_filled(rect, CornerRadius::same(5), tokens.bg_card);
                            let fill_w = (rect.width() * (pct as f32 / 100.0)).max(2.0);
                            p.rect_filled(
                                Rect::from_min_max(
                                    rect.min,
                                    Pos2::new(rect.min.x + fill_w, rect.max.y),
                                ),
                                CornerRadius::same(5),
                                with_alpha(col, 38),
                            );
                            p.circle_filled(Pos2::new(rect.min.x + 10.0, rect.center().y), 3.5, col);
                            p.text(
                                Pos2::new(rect.min.x + 20.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                &stat.ext,
                                egui::FontId::monospace(11.5),
                                tokens.text_primary,
                            );
                            p.text(
                                Pos2::new(rect.max.x - 86.0, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                format!("{} шт.", format_count(stat.count)),
                                egui::FontId::proportional(10.0),
                                tokens.text_muted,
                            );
                            p.text(
                                Pos2::new(rect.max.x - 8.0, rect.center().y),
                                egui::Align2::RIGHT_CENTER,
                                format_bytes_short(sz),
                                egui::FontId::monospace(11.0),
                                tokens.text_primary,
                            );
                        }
                    });
            },
        );
    });

    (actions, jump_to_map)
}
