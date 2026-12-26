use std::sync::Arc;

use eframe::egui::{self, CornerRadius, Stroke, Vec2};
use parking_lot::Mutex;

use crate::scanner::remote::{
    build_unc_path, disconnect_remote, discover_domain_computers, enumerate_remote_shares,
    sanitize_host, RemoteCredentials, RemoteShareInfo,
};
use crate::scanner::{ScanTarget, SmbProfile};
use crate::ui::widgets::{icon_label_button, PillTone, VectorIcon};
use crate::viz::ThemeTokens;

/// Async background discovery state for the Remote Domain PC dialog.
pub struct RemoteDialogState {
    pub open: bool,
    pub host: String,
    pub share: String,
    pub subpath: String,
    pub use_custom_creds: bool,
    pub fast_mode: bool,
    pub smb_profile: SmbProfile,
    pub username: String,
    pub password: String,
    pub recent_hosts: Vec<String>,

    // Async share lookup
    pub shares_loading: bool,
    pub shares_result: Arc<Mutex<Option<Result<Vec<RemoteShareInfo>, String>>>>,
    pub discovered_shares: Vec<RemoteShareInfo>,
    pub shares_error: Option<String>,
    pub status_info: Option<String>,

    // Async domain computer browser
    pub hosts_loading: bool,
    pub hosts_result: Arc<Mutex<Option<Result<Vec<String>, String>>>>,
    pub domain_hosts: Vec<String>,
    pub hosts_error: Option<String>,
}

impl Default for RemoteDialogState {
    fn default() -> Self {
        Self {
            open: false,
            host: String::new(),
            share: "C$".to_owned(),
            subpath: String::new(),
            use_custom_creds: false,
            fast_mode: false,
            smb_profile: SmbProfile::Balanced,
            username: String::new(),
            password: String::new(),
            recent_hosts: Vec::new(),
            shares_loading: false,
            shares_result: Arc::new(Mutex::new(None)),
            discovered_shares: Vec::new(),
            shares_error: None,
            status_info: None,
            hosts_loading: false,
            hosts_result: Arc::new(Mutex::new(None)),
            domain_hosts: Vec::new(),
            hosts_error: None,
        }
    }
}

impl RemoteDialogState {
    fn build_creds(&self) -> RemoteCredentials {
        if self.use_custom_creds {
            RemoteCredentials {
                username: self.username.trim().to_owned(),
                password: self.password.clone(),
            }
        } else {
            RemoteCredentials::default()
        }
    }

    pub fn poll_async(&mut self) -> bool {
        let mut changed = false;
        if self.shares_loading {
            if let Some(res) = self.shares_result.lock().take() {
                self.shares_loading = false;
                match res {
                    Ok(list) => {
                        self.discovered_shares = list;
                        self.shares_error = None;
                    }
                    Err(e) => {
                        self.discovered_shares.clear();
                        self.shares_error = Some(e);
                    }
                }
                changed = true;
            }
        }
        if self.hosts_loading {
            if let Some(res) = self.hosts_result.lock().take() {
                self.hosts_loading = false;
                match res {
                    Ok(list) => {
                        self.domain_hosts = list;
                        self.hosts_error = None;
                    }
                    Err(e) => {
                        self.domain_hosts.clear();
                        self.hosts_error = Some(e);
                    }
                }
                changed = true;
            }
        }
        changed
    }

    fn trigger_share_discovery(&mut self) {
        let host = sanitize_host(&self.host);
        if host.is_empty() {
            self.shares_error = Some("Введите имя компьютера или IP-адрес.".to_owned());
            return;
        }
        self.shares_loading = true;
        self.shares_error = None;
        self.status_info = None;
        let creds = self.build_creds();
        let slot = Arc::clone(&self.shares_result);
        std::thread::spawn(move || {
            let res = enumerate_remote_shares(&host, &creds);
            *slot.lock() = Some(res);
        });
    }

    fn trigger_domain_discovery(&mut self) {
        self.hosts_loading = true;
        self.hosts_error = None;
        let slot = Arc::clone(&self.hosts_result);
        std::thread::spawn(move || {
            let res = discover_domain_computers();
            *slot.lock() = Some(res);
        });
    }

    /// Show modal dialog. Returns `Some(ScanTarget)` when user confirms starting a remote scan.
    pub fn show(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) -> Option<ScanTarget> {
        if !self.open {
            return None;
        }
        self.poll_async();
        if self.shares_loading || self.hosts_loading {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }

        let mut start_target: Option<ScanTarget> = None;
        let mut keep_open = self.open;
        let mut cancel_clicked = false;

        let max_scroll_h = (ctx.screen_rect().height() - 108.0).clamp(240.0, 640.0);
        egui::Window::new("Анализ удалённого ПК в домене")
            .open(&mut keep_open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .default_width(520.0)
            .max_width(560.0)
            .show(ctx, |ui| {
                let can_submit =
                    !sanitize_host(&self.host).is_empty() && !self.share.trim().is_empty();
                let mut enter_submit = false;
                egui::ScrollArea::vertical()
                    .id_salt("remote_modal_scroll")
                    .max_height(max_scroll_h)
                    .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(
                        "Подключение по протоколу SMB к административным дискам (C$, D$) или сетевым папкам компьютера в домене Windows.",
                    )
                    .size(12.0)
                    .color(tokens.text_secondary),
                );
                ui.add_space(8.0);

                // Hostname + Domain scan button
                ui.label(
                    egui::RichText::new("Имя компьютера (Hostname / FQDN / IP)")
                        .strong()
                        .size(12.0)
                        .color(tokens.text_primary),
                );
                ui.horizontal(|ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut self.host)
                            .desired_width(310.0)
                            .hint_text("Например: WS-OFFICE01 или 192.168.1.45"),
                    );
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        enter_submit = true;
                    }

                    let browse_btn = ui.add_enabled_ui(!self.hosts_loading, |ui| {
                        icon_label_button(
                            ui,
                            VectorIcon::Network,
                            Some(if self.hosts_loading { "Поиск..." } else { "ПК в домене" }),
                            PillTone::Normal,
                            tokens,
                        )
                    });
                    if browse_btn.inner.clicked() {
                        self.trigger_domain_discovery();
                    }
                });

                // Recent hosts quick chips
                if !self.recent_hosts.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(egui::RichText::new("Недавние:").size(11.0).color(tokens.text_muted));
                        let recents = self.recent_hosts.clone();
                        for h in recents {
                            if ui.small_button(&h).clicked() {
                                self.host = h;
                            }
                        }
                    });
                }

                // Discovered domain computers selector
                if !self.domain_hosts.is_empty() {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(tokens.bg_app)
                        .stroke(Stroke::new(1.0_f32, tokens.border))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(6.0)
                        .show(ui, |ui| {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Найдено в сети/домене ({}):",
                                    self.domain_hosts.len()
                                ))
                                .size(11.0)
                                .color(tokens.text_muted),
                            );
                            egui::ScrollArea::vertical()
                                .max_height(68.0)
                                .show(ui, |ui| {
                                    ui.horizontal_wrapped(|ui| {
                                        let list = self.domain_hosts.clone();
                                        for h in list {
                                            if ui.small_button(&h).clicked() {
                                                self.host = h;
                                            }
                                        }
                                    });
                                });
                        });
                }
                if let Some(ref err) = self.hosts_error {
                    ui.label(egui::RichText::new(err).size(11.0).color(tokens.warning));
                }

                ui.add_space(8.0);

                // Drive / Share selector
                ui.label(
                    egui::RichText::new("Диск / Шара на удалённом ПК")
                        .strong()
                        .size(12.0)
                        .color(tokens.text_primary),
                );
                ui.horizontal(|ui| {
                    let share_ed = ui.add(
                        egui::TextEdit::singleline(&mut self.share)
                            .desired_width(110.0)
                            .hint_text("C$"),
                    );
                    if share_ed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        enter_submit = true;
                    }
                    for quick in ["C$", "D$", "E$"] {
                        let active = self.share.eq_ignore_ascii_case(quick);
                        if ui
                            .selectable_label(active, egui::RichText::new(quick).monospace())
                            .clicked()
                        {
                            self.share = quick.to_owned();
                        }
                    }
                    let find_shares = ui.add_enabled_ui(!self.shares_loading, |ui| {
                        icon_label_button(
                            ui,
                            VectorIcon::Search,
                            Some(if self.shares_loading { "Опрос..." } else { "Найти диски/шары" }),
                            PillTone::Normal,
                            tokens,
                        )
                    });
                    if find_shares.inner.clicked() {
                        self.trigger_share_discovery();
                    }
                });

                if !self.discovered_shares.is_empty() {
                    ui.horizontal_wrapped(|ui| {
                        let shares = self.discovered_shares.clone();
                        for sh in shares {
                            let resp = icon_label_button(
                                ui,
                                if sh.is_admin_drive {
                                    VectorIcon::Drive
                                } else {
                                    VectorIcon::Folder
                                },
                                Some(&sh.name),
                                PillTone::Normal,
                                tokens,
                            );
                            if resp.on_hover_text(sh.remark).clicked() {
                                self.share = sh.name;
                            }
                        }
                    });
                }
                if let Some(ref err) = self.shares_error {
                    ui.label(egui::RichText::new(err).size(11.0).color(tokens.danger));
                }
                if let Some(ref info) = self.status_info {
                    ui.label(egui::RichText::new(info).size(11.0).color(tokens.success));
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Подпапка (необязательно):").size(12.0).color(tokens.text_secondary));
                    let sub_ed = ui.add(
                        egui::TextEdit::singleline(&mut self.subpath)
                            .desired_width(280.0)
                            .hint_text("Например: Users или ProgramData"),
                    );
                    if sub_ed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        enter_submit = true;
                    }
                });

                ui.add_space(8.0);
                // Clean automatic optimal-mode summary (no clutter by default!)
                let mode_summary = match (self.smb_profile, self.fast_mode) {
                    (SmbProfile::Balanced, false) => {
                        "Оптимальный (авто — быстро, точно и безопасно для сети)"
                    }
                    (SmbProfile::Balanced, true) => "Оптимальный + Быстрый обзор (без кэшей)",
                    (SmbProfile::Gentle, false) => "Щадящий (6 потоков, минимум нагрузки на сеть)",
                    (SmbProfile::Gentle, true) => "Щадящий + Быстрый обзор (без кэшей)",
                    (SmbProfile::Fast, false) => "Ускоренный (20 потоков, для 1 Гбит/с LAN)",
                    (SmbProfile::Fast, true) => "Ускоренный + Быстрый обзор (без кэшей)",
                };
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Режим:")
                            .strong()
                            .size(12.0)
                            .color(tokens.text_primary),
                    );
                    ui.label(
                        egui::RichText::new(mode_summary)
                            .size(11.5)
                            .color(tokens.success),
                    );
                });

                egui::CollapsingHeader::new(
                    egui::RichText::new("Дополнительные параметры сети и скорости")
                        .size(11.5)
                        .color(tokens.text_secondary),
                )
                .id_salt("remote_adv_opts")
                .default_open(false)
                .show(ui, |ui| {
                    ui.add_space(3.0);
                    ui.checkbox(
                        &mut self.fast_mode,
                        "Быстрый обзор (пропустить WinSxS, DriverStore, node_modules и мелкие кэши)",
                    );
                    ui.label(
                        egui::RichText::new(
                            "В 3–5× меньше сетевых запросов на 100 Мбит/с. Пропущенную папку можно досканировать отдельно через ПКМ.",
                        )
                        .size(10.8)
                        .color(tokens.text_muted),
                    );

                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("Профиль нагрузки на сеть (SMB / корпоративный NDR)")
                            .strong()
                            .size(11.5)
                            .color(tokens.text_primary),
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        for prof in [SmbProfile::Gentle, SmbProfile::Balanced, SmbProfile::Fast] {
                            let active = self.smb_profile == prof;
                            let resp = ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(prof.short_label())
                                            .size(11.5)
                                            .color(if active {
                                                egui::Color32::WHITE
                                            } else {
                                                tokens.text_primary
                                            }),
                                    )
                                    .fill(if active {
                                        tokens.accent
                                    } else {
                                        tokens.bg_elevated
                                    })
                                    .min_size(Vec2::new(124.0, crate::ui::widgets::BAR_BTN_H)),
                                )
                                .on_hover_text(prof.label());
                            if resp.clicked() {
                                self.smb_profile = prof;
                            }
                        }
                    });
                    let prof_hint = match self.smb_profile {
                        SmbProfile::Gentle => "6 потоков + мягкая пауза 2 мс: минимум пакетов/с, незаметно для NDR/IDS и диска пользователя.",
                        SmbProfile::Balanced => "Оптимальный выбор по умолчанию: 12 потоков с крупными 64 КБ пакетами FileFullDirectoryInfo — быстро и без сетевых всплесков.",
                        SmbProfile::Fast => "20 потоков с 64 КБ пакетами: быстрее на 1 Гбит/с LAN при стандартной политике сети.",
                    };
                    ui.label(
                        egui::RichText::new(prof_hint)
                            .size(10.8)
                            .color(tokens.text_muted),
                    );
                });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // Credentials block (Domain SSO by default)
                let prev_creds = self.use_custom_creds;
                ui.checkbox(
                    &mut self.use_custom_creds,
                    "Указать учётные данные вручную (по умолчанию используется доменный SSO)",
                );
                if prev_creds && !self.use_custom_creds {
                    self.password.clear();
                }
                if self.use_custom_creds {
                    ui.add_space(4.0);
                    egui::Grid::new("remote_creds_grid")
                        .num_columns(2)
                        .spacing([10.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Логин (DOMAIN\\User):");
                            let u_ed = ui.add(
                                egui::TextEdit::singleline(&mut self.username)
                                    .desired_width(270.0)
                                    .hint_text(r"CORP\Administrator"),
                            );
                            if u_ed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                enter_submit = true;
                            }
                            ui.end_row();

                            ui.label("Пароль:");
                            let p_ed = ui.add(
                                egui::TextEdit::singleline(&mut self.password)
                                    .password(true)
                                    .desired_width(270.0)
                                    .hint_text("Не сохраняется на диск"),
                            );
                            if p_ed.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                enter_submit = true;
                            }
                            ui.end_row();
                        });
                }

                ui.add_space(10.0);

                // Live UNC preview
                let preview = if sanitize_host(&self.host).is_empty() {
                    r"\\<ИМЯ_ПК>\C$".to_owned()
                } else {
                    build_unc_path(&self.host, &self.share, &self.subpath)
                };
                egui::Frame::new()
                    .fill(tokens.bg_app)
                    .stroke(Stroke::new(1.0_f32, tokens.border))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(egui::RichText::new("Целевой путь:").size(11.5).color(tokens.text_muted));
                            ui.label(
                                egui::RichText::new(&preview)
                                    .monospace()
                                    .strong()
                                    .color(tokens.accent),
                            );
                        });
                    });

                ui.add_space(8.0);
                }); // end ScrollArea

                ui.add_space(6.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), crate::ui::widgets::BAR_BTN_H),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let go = ui.add_enabled_ui(can_submit, |ui| {
                            icon_label_button(
                                ui,
                                VectorIcon::Network,
                                Some("Сканировать удалённый ПК"),
                                PillTone::Active,
                                tokens,
                            )
                        });
                        if go.inner.clicked() || (enter_submit && can_submit) {
                            start_target = Some(self.commit_target());
                        }
                        if ui
                            .add(egui::Button::new("Отмена").min_size(Vec2::new(72.0, 28.0)))
                            .clicked()
                        {
                            cancel_clicked = true;
                        }
                        let clean_h = sanitize_host(&self.host);
                        if !clean_h.is_empty()
                            && icon_label_button(
                                ui,
                                VectorIcon::Close,
                                Some("Сбросить SMB"),
                                PillTone::Normal,
                                tokens,
                            )
                            .on_hover_text("Закрыть кэшированную SMB-сессию Windows к этому ПК (помогает при смене логина)")
                            .clicked()
                        {
                            let unc = build_unc_path(&clean_h, &self.share, "");
                            disconnect_remote(&unc);
                            disconnect_remote(&format!(r"\\{clean_h}\IPC$"));
                            self.shares_error = None;
                            self.status_info = Some("SMB-сессия сброшена.".to_owned());
                        }
                    },
                );
            });

        if cancel_clicked {
            self.password.clear();
        }
        if start_target.is_some() || cancel_clicked {
            keep_open = false;
        }
        self.open = keep_open;
        start_target
    }

    fn commit_target(&mut self) -> ScanTarget {
        let host = sanitize_host(&self.host);
        if !host.is_empty() && !self.recent_hosts.iter().any(|h| h.eq_ignore_ascii_case(&host)) {
            self.recent_hosts.insert(0, host.clone());
            self.recent_hosts.truncate(6);
        }
        ScanTarget::RemoteDomain {
            host,
            share: self.share.trim().to_owned(),
            subpath: self.subpath.trim().to_owned(),
            credentials: self.build_creds(),
            fast_mode: self.fast_mode,
            smb_profile: self.smb_profile,
        }
    }
}
