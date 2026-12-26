use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::model::{
    format_bytes, format_bytes_short, format_count, format_date_age, format_delta_bytes,
    DiffSnapshot, DiskTree, ExtensionStat, FileCategory, ParsedQuery, SizeMetric,
};
use crate::viz::{
    age_heatmap_color, category_color, diff_delta_color, with_alpha, ColorMode, ThemeTokens,
};

use super::treemap_view::{elide_text, CanvasAction};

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
                        .small_button(egui::RichText::new("× Сбросить").color(tokens.accent))
                        .clicked()
                {
                    *active_category = None;
                }
            });
        });
}

/// Footer legend strip for File Age Heatmap mode (same compact footprint as `show_category_strip`).
pub fn show_age_legend_strip(ui: &mut egui::Ui, today_days: u16, tokens: &ThemeTokens) {
    let buckets: [(&str, u16, &str); 5] = [
        ("< 7 дн. (свежие)", today_days.saturating_sub(2), "Изменены на этой неделе"),
        ("< 30 дн.", today_days.saturating_sub(15), "Изменены за последний месяц"),
        ("< 6 мес.", today_days.saturating_sub(90), "Изменены за последние полгода"),
        ("< 1 года", today_days.saturating_sub(240), "Изменены 6–12 месяцев назад"),
        ("> 1 года (архив)", today_days.saturating_sub(500), "Не менялись больше года — кандидаты на очистку"),
    ];

    let bar_h = 8.0;
    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());
    let painter = ui.painter_at(bar_rect);
    let seg_w = bar_rect.width() / buckets.len() as f32;
    for (idx, &(_, sample_day, _)) in buckets.iter().enumerate() {
        let seg = Rect::from_min_max(
            Pos2::new(bar_rect.min.x + idx as f32 * seg_w, bar_rect.min.y),
            Pos2::new((bar_rect.min.x + (idx + 1) as f32 * seg_w - 1.5).min(bar_rect.max.x), bar_rect.max.y),
        );
        let col = age_heatmap_color(sample_day, today_days, tokens.mode);
        painter.rect_filled(seg, CornerRadius::same(2), col);
    }

    ui.add_space(4.0);
    egui::ScrollArea::horizontal()
        .id_salt("age_legend_scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
                ui.label(
                    egui::RichText::new("Возраст файлов:")
                        .size(11.0)
                        .strong()
                        .color(tokens.text_primary),
                );
                for &(label, sample_day, tip) in &buckets {
                    let col = age_heatmap_color(sample_day, today_days, tokens.mode);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        "● ",
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(11.0),
                            color: col,
                            ..Default::default()
                        },
                    );
                    job.append(
                        label,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(11.0),
                            color: tokens.text_secondary,
                            ..Default::default()
                        },
                    );
                    ui.label(job).on_hover_text(tip);
                }
            });
        });
}

/// Footer legend strip for RAM-Only Before/After Diff mode (`Было / Стало`).
pub fn show_diff_legend_strip(
    ui: &mut egui::Ui,
    tree: &DiskTree,
    current_root: u32,
    snap: &DiffSnapshot,
    tokens: &ThemeTokens,
) {
    let root_delta = snap.delta_for(tree, current_root);
    let col_grow = diff_delta_color(100_000_000, tokens.mode);
    let col_shrink = diff_delta_color(-100_000_000, tokens.mode);
    let col_same = diff_delta_color(0, tokens.mode);

    let bar_h = 8.0;
    let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), bar_h), Sense::hover());
    let painter = ui.painter_at(bar_rect);
    let third = bar_rect.width() / 3.0;
    painter.rect_filled(
        Rect::from_min_max(bar_rect.min, Pos2::new(bar_rect.min.x + third - 1.5, bar_rect.max.y)),
        CornerRadius::same(2),
        col_grow,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(bar_rect.min.x + third, bar_rect.min.y),
            Pos2::new(bar_rect.min.x + third * 2.0 - 1.5, bar_rect.max.y),
        ),
        CornerRadius::same(2),
        col_shrink,
    );
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(bar_rect.min.x + third * 2.0, bar_rect.min.y), bar_rect.max),
        CornerRadius::same(2),
        col_same,
    );

    ui.add_space(4.0);
    egui::ScrollArea::horizontal()
        .id_salt("diff_legend_scroll")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(10.0, 2.0);
                let (delta_lbl, delta_col) = if root_delta > 0 {
                    (format!("Δ здесь: {}", format_delta_bytes(root_delta)), tokens.danger)
                } else if root_delta < 0 {
                    (format!("Δ здесь: {}", format_delta_bytes(root_delta)), tokens.success)
                } else {
                    ("Δ здесь: 0 Б".to_owned(), tokens.text_secondary)
                };
                ui.label(
                    egui::RichText::new(delta_lbl)
                        .monospace()
                        .size(11.0)
                        .strong()
                        .color(delta_col),
                );
                for (col, text) in [
                    (col_grow, "Выросло"),
                    (col_shrink, "Уменьшилось"),
                    (col_same, "Без изменений"),
                ] {
                    let mut job = egui::text::LayoutJob::default();
                    job.append(
                        "● ",
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(11.0),
                            color: col,
                            ..Default::default()
                        },
                    );
                    job.append(
                        text,
                        0.0,
                        egui::TextFormat {
                            font_id: egui::FontId::proportional(11.0),
                            color: tokens.text_secondary,
                            ..Default::default()
                        },
                    );
                    ui.label(job);
                }
                ui.label(
                    egui::RichText::new("• Нажмите F5 или ПКМ → «Пересканировать папку» для сравнения")
                        .size(10.5)
                        .color(tokens.text_muted),
                );
            });
        });
}

/// Full-canvas analytics view: Top 150 Largest Files + Top Extensions table
/// (supports whole-disk OR scoped current-folder mode + smart query filtering!).
#[allow(clippy::too_many_arguments)]
pub fn show_top_files_view(
    ui: &mut egui::Ui,
    tree: &DiskTree,
    current_root: u32,
    metric: SizeMetric,
    selected_node: Option<u32>,
    search_query: &str,
    is_live_scanning: bool,
    top_scope_folder: &mut bool,
    scoped_files: &[u32],
    scoped_exts: &[ExtensionStat],
    today_days: u16,
    color_mode: ColorMode,
    diff_snapshot: Option<&DiffSnapshot>,
    tokens: &ThemeTokens,
) -> Vec<CanvasAction> {
    let mut actions = Vec::new();
    let parsed_query = ParsedQuery::parse(search_query);
    let active_diff = diff_snapshot.filter(|s| s.matches_root(&tree.root_path));
    let use_folder_scope = *top_scope_folder && current_root != 0;
    let scope_node_name = if current_root != 0 && (current_root as usize) < tree.nodes.len() {
        tree.node_name(current_root)
    } else {
        ""
    };

    let total_w = ui.available_width();
    let left_w = (total_w * 0.62).clamp(220.0, (total_w - 190.0).max(220.0));
    let right_w = (total_w - left_w - 12.0).max(160.0);
    let avail_h = ui.available_height();

    ui.horizontal_top(|ui| {
        // Left: Top Largest Files
        ui.allocate_ui_with_layout(
            Vec2::new(left_w, avail_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let title = if is_live_scanning {
                        "Крупнейшие файлы (в текущей ветке)".to_owned()
                    } else if use_folder_scope {
                        format!(
                            "Крупнейшие файлы: {}",
                            elide_text(scope_node_name, (left_w - 310.0).max(90.0), 13.5)
                        )
                    } else {
                        "Крупнейшие файлы".to_owned()
                    };
                    ui.label(
                        egui::RichText::new(title)
                            .strong()
                            .size(14.0)
                            .color(tokens.text_primary),
                    );

                    // Scope toggle pill (`Весь диск` <-> `Текущая папка`) when inside a subfolder
                    if current_root != 0 && !is_live_scanning {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let folder_btn = egui::Button::new(
                                egui::RichText::new("Текущая папка")
                                    .size(11.0)
                                    .color(if *top_scope_folder {
                                        Color32::WHITE
                                    } else {
                                        tokens.text_secondary
                                    }),
                            )
                            .fill(if *top_scope_folder {
                                tokens.accent
                            } else {
                                tokens.bg_elevated
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if *top_scope_folder {
                                    tokens.accent
                                } else {
                                    tokens.border
                                },
                            ))
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add(folder_btn)
                                .on_hover_text(format!(
                                    "Показать Топ файлов и расширений только внутри:\n{}",
                                    tree.full_path(current_root)
                                ))
                                .clicked()
                            {
                                *top_scope_folder = true;
                            }

                            let disk_btn = egui::Button::new(
                                egui::RichText::new("Весь диск")
                                    .size(11.0)
                                    .color(if !*top_scope_folder {
                                        Color32::WHITE
                                    } else {
                                        tokens.text_secondary
                                    }),
                            )
                            .fill(if !*top_scope_folder {
                                tokens.accent
                            } else {
                                tokens.bg_elevated
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if !*top_scope_folder {
                                    tokens.accent
                                } else {
                                    tokens.border
                                },
                            ))
                            .corner_radius(CornerRadius::same(6));
                            if ui
                                .add(disk_btn)
                                .on_hover_text("Показать Топ файлов и расширений по всему диску")
                                .clicked()
                            {
                                *top_scope_folder = false;
                            }
                        });
                    }
                });
                ui.add_space(4.0);

                let source_files: &[u32] = if use_folder_scope {
                    scoped_files
                } else {
                    &tree.largest_files
                };
                let mut filtered: Vec<u32> = source_files
                    .iter()
                    .copied()
                    .filter(|&nid| (nid as usize) < tree.nodes.len())
                    .filter(|&nid| {
                        parsed_query.is_empty()
                            || parsed_query.matches_node(tree, nid, metric, today_days)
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
                            let row_delta = active_diff.map(|s| s.delta_for(tree, nid));
                            let col = match color_mode {
                                ColorMode::Category => category_color(node.category(), tokens.mode),
                                ColorMode::Age => {
                                    age_heatmap_color(node.modified_days, today_days, tokens.mode)
                                }
                                ColorMode::Diff => row_delta
                                    .map(|d| diff_delta_color(d, tokens.mode))
                                    .unwrap_or_else(|| category_color(node.category(), tokens.mode)),
                            };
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

                            let sub_col = if is_sel {
                                tokens.text_primary
                            } else {
                                tokens.text_muted
                            };
                            p.text(
                                Pos2::new(rect.min.x + 10.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("#{rank}"),
                                egui::FontId::monospace(10.5),
                                sub_col,
                            );
                            p.circle_filled(Pos2::new(rect.min.x + 42.0, rect.center().y), 4.0, col);

                            let max_text_w = (rect.width() - 170.0).max(60.0);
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
                                sub_col,
                            );
                            let right_sub = if let Some(d) = row_delta.filter(|&v| v != 0) {
                                Some((
                                    format_delta_bytes(d),
                                    if d > 0 { tokens.danger } else { tokens.success },
                                ))
                            } else if node.modified_days > 0 {
                                Some((
                                    format_date_age(node.modified_days, today_days)
                                        .split(' ')
                                        .next()
                                        .unwrap_or("")
                                        .to_owned(),
                                    sub_col,
                                ))
                            } else {
                                None
                            };
                            if let Some((sub_txt, sub_c)) = right_sub {
                                p.text(
                                    Pos2::new(rect.max.x - 10.0, rect.min.y + 11.0),
                                    egui::Align2::RIGHT_CENTER,
                                    format_bytes(sz),
                                    egui::FontId::monospace(11.5),
                                    tokens.text_primary,
                                );
                                p.text(
                                    Pos2::new(rect.max.x - 10.0, rect.min.y + 24.0),
                                    egui::Align2::RIGHT_CENTER,
                                    sub_txt,
                                    egui::FontId::monospace(9.5),
                                    sub_c,
                                );
                            } else {
                                p.text(
                                    Pos2::new(rect.max.x - 10.0, rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    format_bytes(sz),
                                    egui::FontId::monospace(12.0),
                                    tokens.text_primary,
                                );
                            }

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
                            if resp.secondary_clicked() {
                                let pos = resp.interact_pointer_pos().unwrap_or_else(|| rect.center());
                                actions.push(CanvasAction::OpenContextMenu {
                                    node_id: Some(nid),
                                    pos,
                                    allow_jump_to_map: true,
                                });
                            }
                        }
                    });
            },
        );

        ui.add_space(10.0);

        // Right: Top Extensions breakdown (automatically respects Весь диск / Текущая папка!)
        ui.allocate_ui_with_layout(
            Vec2::new(right_w, avail_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.label(
                    egui::RichText::new(if use_folder_scope {
                        "Расширения (в папке)"
                    } else {
                        "Топ расширений"
                    })
                    .strong()
                    .size(14.0)
                    .color(tokens.text_primary),
                );
                ui.add_space(4.0);

                let scope_root_id = if use_folder_scope { current_root } else { 0 };
                let total_bytes = tree.nodes[scope_root_id as usize]
                    .metric_size(metric)
                    .max(1) as f64;
                let source_exts: &[ExtensionStat] = if use_folder_scope {
                    scoped_exts
                } else {
                    &tree.ext_stats
                };
                let mut ext_indices: Vec<usize> = (0..source_exts.len()).collect();
                ext_indices.sort_unstable_by(|&a, &b| {
                    let sa = match metric {
                        SizeMetric::Logical => source_exts[a].size,
                        SizeMetric::Allocated => source_exts[a].allocated,
                    };
                    let sb = match metric {
                        SizeMetric::Logical => source_exts[b].size,
                        SizeMetric::Allocated => source_exts[b].allocated,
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
                            let stat = &source_exts[ei];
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
                            let max_ext_w = (rect.width() - 166.0).max(44.0);
                            p.text(
                                Pos2::new(rect.min.x + 20.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                elide_text(&stat.ext, max_ext_w, 11.5),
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

    actions
}
