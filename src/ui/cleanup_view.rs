use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::model::cleanup::{CleanupItem, CleanupReport, CleanupSafety};
use crate::model::{format_bytes, format_bytes_short, format_count, DiskTree, SizeMetric, NONE};
use crate::viz::{with_alpha, ThemeTokens};

use super::treemap_view::{elide_text, show_node_context_menu, CanvasAction};

/// Render the Smart Cleanup Insights tab («Очистка» — safe caches, dev caches, and large VM/AI containers).
pub fn show_cleanup_view(
    ui: &mut egui::Ui,
    tree: &DiskTree,
    report: &CleanupReport,
    metric: SizeMetric,
    safety_filter: &mut Option<CleanupSafety>,
    is_live_scanning: bool,
    tokens: &ThemeTokens,
) -> (Vec<CanvasAction>, bool) {
    let mut actions = Vec::new();
    let mut jump_to_treemap = false;

    // 1. Summary KPI filter cards row
    let avail_w = ui.available_width();
    let card_gap = 8.0_f32;
    let card_w = ((avail_w - card_gap * 3.0) / 4.0).max(145.0);
    let card_h = 68.0_f32;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = card_gap;

        let cards: [(Option<CleanupSafety>, &str, Color32, &str); 4] = [
            (
                None,
                "Всего найдено",
                tokens.accent,
                "Показать все рекомендации",
            ),
            (
                Some(CleanupSafety::Safe),
                "Безопасно",
                tokens.success,
                CleanupSafety::Safe.description(),
            ),
            (
                Some(CleanupSafety::DevCache),
                "Кэши разработки",
                tokens.warning,
                CleanupSafety::DevCache.description(),
            ),
            (
                Some(CleanupSafety::ReviewLarge),
                "ВМ, образы и ИИ",
                Color32::from_rgb(232, 128, 72),
                CleanupSafety::ReviewLarge.description(),
            ),
        ];

        for (filter_opt, title, accent, tip) in cards {
            let selected = *safety_filter == filter_opt;
            let bytes = report.bytes_for(filter_opt);
            let count = report.count_for(filter_opt);

            let (rect, resp) = ui.allocate_exact_size(Vec2::new(card_w, card_h), Sense::click());
            let p = ui.painter_at(rect);

            let bg = if selected {
                with_alpha(accent, 34)
            } else if resp.hovered() {
                tokens.bg_hover
            } else {
                tokens.bg_card
            };
            let border = if selected || resp.hovered() {
                accent
            } else {
                tokens.border
            };

            p.rect_filled(rect, CornerRadius::same(8), bg);
            p.rect_stroke(
                rect,
                CornerRadius::same(8),
                Stroke::new(if selected { 1.6_f32 } else { 1.0_f32 }, border),
                StrokeKind::Inside,
            );
            // Top colored accent stripe
            p.rect_filled(
                Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + 3.0)),
                CornerRadius {
                    nw: 8,
                    ne: 8,
                    sw: 0,
                    se: 0,
                },
                accent,
            );

            p.circle_filled(Pos2::new(rect.min.x + 12.0, rect.min.y + 18.0), 3.8, accent);
            p.text(
                Pos2::new(rect.min.x + 22.0, rect.min.y + 18.0),
                Align2::LEFT_CENTER,
                elide_text(title, card_w - 30.0, 12.0),
                FontId::proportional(12.0),
                tokens.text_secondary,
            );
            p.text(
                Pos2::new(rect.min.x + 12.0, rect.min.y + 42.0),
                Align2::LEFT_CENTER,
                format_bytes(bytes),
                FontId::monospace(16.0),
                tokens.text_primary,
            );
            p.text(
                Pos2::new(rect.max.x - 10.0, rect.min.y + 44.0),
                Align2::RIGHT_CENTER,
                format!("{count} поз."),
                FontId::proportional(11.0),
                tokens.text_muted,
            );

            if resp.on_hover_text(tip).clicked() {
                *safety_filter = filter_opt;
            }
        }
    });

    ui.add_space(10.0);

    // 2. Filtered items list
    let filtered: Vec<&CleanupItem> = report
        .items
        .iter()
        .filter(|it| {
            let sz = it.metric_size(metric);
            sz > 0 && safety_filter.map(|f| it.safety == f).unwrap_or(true)
        })
        .collect();

    if filtered.is_empty() {
        ui.add_space(28.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new(if is_live_scanning {
                    "Идёт сканирование — рекомендации появятся автоматически по завершении обхода..."
                } else {
                    "Крупного мусора и кэшей в выбранной категории не найдено"
                })
                .size(14.0)
                .color(tokens.text_muted),
            );
        });
        return (actions, jump_to_treemap);
    }

    let max_sz = filtered
        .first()
        .map(|it| it.metric_size(metric))
        .unwrap_or(1)
        .max(1);

    let row_h = 58.0_f32;
    egui::ScrollArea::vertical()
        .id_salt("cleanup_items_scroll")
        .auto_shrink([false, false])
        .show_rows(ui, row_h + 6.0, filtered.len(), |ui, range| {
            for item in &filtered[range] {
                let sz = item.metric_size(metric);
                let frac = (sz as f64 / max_sz as f64).clamp(0.0, 1.0) as f32;
                let path = tree.full_path(item.node_id);
                let accent = safety_color(item.safety, tokens);

                let frame = egui::Frame::new()
                    .fill(tokens.bg_card)
                    .stroke(Stroke::new(1.0_f32, tokens.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(12, 8));

                let frame_resp = frame.show(ui, |ui| {
                    ui.set_min_height(row_h - 16.0);
                    let full_w = ui.available_width();
                    let right_controls_w = 320.0_f32;
                    let left_w = (full_w - right_controls_w - 8.0).max(150.0);

                    ui.horizontal(|ui| {
                        // Left info: badge + group + path + hint
                        ui.allocate_ui_with_layout(
                            Vec2::new(left_w, row_h - 16.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.horizontal(|ui| {
                                    // Safety pill badge
                                    egui::Frame::new()
                                        .fill(with_alpha(accent, 32))
                                        .stroke(Stroke::new(1.0_f32, accent))
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(egui::Margin::symmetric(7, 1))
                                        .show(ui, |ui| {
                                            ui.label(
                                                egui::RichText::new(item.safety.label())
                                                    .size(10.5)
                                                    .strong()
                                                    .color(accent),
                                            );
                                        });
                                    ui.label(
                                        egui::RichText::new(item.group)
                                            .strong()
                                            .size(13.0)
                                            .color(tokens.text_primary),
                                    );
                                    if item.file_count > 1 {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "({} файлов)",
                                                format_count(item.file_count as u64)
                                            ))
                                            .size(11.0)
                                            .color(tokens.text_muted),
                                        );
                                    }
                                });
                                ui.label(
                                    egui::RichText::new(elide_text(&path, left_w - 8.0, 10.5))
                                        .monospace()
                                        .size(10.5)
                                        .color(tokens.accent),
                                )
                                .on_hover_text(&path);
                                ui.label(
                                    egui::RichText::new(elide_text(item.hint, left_w - 8.0, 11.0))
                                        .size(11.0)
                                        .color(tokens.text_secondary),
                                );
                            },
                        );

                        // Right zone: size + mini bar + action buttons
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;

                            if item.can_recycle && !is_live_scanning {
                                if ui
                                    .add(
                                        egui::Button::new(
                                            egui::RichText::new("🗑 В корзину")
                                                .size(11.5)
                                                .color(Color32::WHITE),
                                        )
                                        .fill(tokens.danger),
                                    )
                                    .on_hover_text("Безопасно переместить в Корзину Windows")
                                    .clicked()
                                {
                                    actions.push(CanvasAction::RequestDelete(item.node_id));
                                }
                            } else {
                                ui.add_enabled(
                                    false,
                                    egui::Button::new(
                                        egui::RichText::new("Вручную")
                                            .size(11.0)
                                            .color(tokens.text_muted),
                                    ),
                                )
                                .on_hover_text(item.hint);
                            }

                            if ui
                                .button("📂")
                                .on_hover_text("Показать в Проводнике Windows")
                                .clicked()
                            {
                                actions.push(CanvasAction::RevealInExplorer(item.node_id));
                            }

                            if ui
                                .button("⊞ Карта")
                                .on_hover_text("Показать этот объект на плиточной карте")
                                .clicked()
                            {
                                let node = &tree.nodes[item.node_id as usize];
                                let dir_target = if node.is_dir() {
                                    item.node_id
                                } else {
                                    node.parent
                                };
                                if dir_target != NONE {
                                    actions.push(CanvasAction::DrillDown {
                                        node_id: dir_target,
                                        origin_rect: None,
                                    });
                                }
                                actions.push(CanvasAction::Select(item.node_id));
                                jump_to_treemap = true;
                            }

                            // Fixed-width non-wrapping size label + relative proportion bar
                            ui.allocate_ui_with_layout(
                                Vec2::new(78.0, 28.0),
                                egui::Layout::top_down(egui::Align::RIGHT),
                                |ui| {
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(format_bytes_short(sz))
                                                .monospace()
                                                .strong()
                                                .size(13.0)
                                                .color(tokens.text_primary),
                                        )
                                        .wrap_mode(egui::TextWrapMode::Extend),
                                    );
                                    let (bar_r, _) =
                                        ui.allocate_exact_size(Vec2::new(72.0, 4.0), Sense::hover());
                                    let bp = ui.painter_at(bar_r);
                                    bp.rect_filled(bar_r, CornerRadius::same(2), tokens.bg_app);
                                    bp.rect_filled(
                                        Rect::from_min_max(
                                            bar_r.min,
                                            Pos2::new(
                                                bar_r.min.x + (bar_r.width() * frac).max(3.0),
                                                bar_r.max.y,
                                            ),
                                        ),
                                        CornerRadius::same(2),
                                        accent,
                                    );
                                },
                            );
                        });
                    });
                });

                frame_resp.response.context_menu(|ui| {
                    show_node_context_menu(ui, tree, item.node_id, is_live_scanning, &mut actions);
                });
                ui.add_space(4.0);
            }
        });

    (actions, jump_to_treemap)
}

fn safety_color(safety: CleanupSafety, tokens: &ThemeTokens) -> Color32 {
    match safety {
        CleanupSafety::Safe => tokens.success,
        CleanupSafety::DevCache => tokens.warning,
        CleanupSafety::ReviewLarge => Color32::from_rgb(232, 128, 72),
    }
}
