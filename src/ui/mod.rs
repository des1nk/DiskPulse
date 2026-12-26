pub mod analytics_bar;
pub mod fonts;
pub mod remote_modal;
pub mod sunburst_view;
pub mod tree_panel;
pub mod treemap_view;
pub mod widgets;

use std::collections::HashSet;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Stroke, StrokeKind, Vec2};

use crate::model::{
    export_html_report, format_bytes, format_bytes_short, format_count, format_delta_bytes,
    format_duration, format_speed, html_report::suggested_report_filename, today_epoch_days,
    DiffSnapshot, DiskTree, ExtensionStat, FileCategory, LiveSnapshot, SizeMetric, NONE,
};
use crate::scanner::remote::{enumerate_local_drives, get_disk_space, DriveInfo};
use crate::scanner::shell::{
    current_process_memory_bytes, delete_path, is_elevated, is_remote_path, open_in_terminal,
    pick_folder_dialog, relaunch_as_admin, reveal_in_explorer, save_csv_dialog, save_html_dialog,
    show_properties,
};
use crate::scanner::{ActiveScan, ActiveSubtreeScan, ScanStatus, ScanTarget, SmbProfile};
use crate::viz::{
    ColorMode, HoverTracker, LiveTileMorph, SunburstCache, ThemeMode, ThemeTokens, TreemapCache,
    ZoomDirection, ZoomTransition,
};

use analytics_bar::{
    show_age_legend_strip, show_category_strip, show_diff_legend_strip, show_top_files_view,
};
use remote_modal::RemoteDialogState;
use sunburst_view::{show_sunburst_canvas, SunburstViewParams};
use tree_panel::show_tree_panel;
use treemap_view::{
    show_custom_context_menu, show_treemap_canvas, CanvasAction, ContextMenuState,
    TreemapViewParams,
};
use widgets::{
    depth_pill_button, draw_vector_icon, drive_pill_button, icon_label_button, vector_icon_button,
    PillTone, VectorIcon, BAR_BTN_H,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewMode {
    Treemap,
    Sunburst,
    TopFiles,
}

struct Toast {
    message: String,
    is_error: bool,
    expires_at: Instant,
}

pub struct DiskPulseApp {
    // Theme & UI state
    theme_mode: ThemeMode,
    theme_dirty: bool,
    view_mode: ViewMode,
    color_mode: ColorMode,
    size_metric: SizeMetric,
    treemap_depth: u8,
    show_free_space: bool,
    show_sidebar: bool,
    search_query: String,
    filter_category: Option<FileCategory>,
    ui_zoom: f32,
    today_days: u16,

    // RAM-only Before/After Diff baseline & scoped Top cache
    diff_snapshot: Option<DiffSnapshot>,
    top_scope_folder: bool,
    top_scope_cache_key: Option<(u64, u32, SizeMetric)>,
    top_scope_files: Vec<u32>,
    top_scope_exts: Vec<ExtensionStat>,

    // Environment
    is_admin: bool,
    drives: Vec<DriveInfo>,
    last_mem_poll: Instant,
    process_ram_bytes: u64,

    // Active scan & loaded tree
    active_scan: Option<ActiveScan>,
    active_subtree_scan: Option<ActiveSubtreeScan>,
    last_target: Option<ScanTarget>,
    tree: Option<Box<DiskTree>>,
    is_live_preview: bool,
    tree_generation: u64,
    live_snap_to_source: Vec<u32>,
    live_focus_source: u32,
    live_back_sources: Vec<u32>,
    live_forward_sources: Vec<u32>,
    live_expanded_sources: HashSet<u32>,

    // Navigation & selection
    current_root: u32,
    back_stack: Vec<u32>,
    forward_stack: Vec<u32>,
    selected_node: Option<u32>,
    hovered_node: Option<u32>,
    expanded_tree_nodes: HashSet<u32>,

    // Visualization caches & motion physics
    treemap_cache: TreemapCache,
    sunburst_cache: SunburstCache,
    zoom_transition: Option<ZoomTransition>,
    hover_tracker: HoverTracker,
    live_morph: LiveTileMorph,

    // Modals, custom context menu & transient feedback
    remote_dialog: RemoteDialogState,
    context_menu: Option<ContextMenuState>,
    context_menu_seq: u64,
    pending_delete_node: Option<u32>,
    toast: Option<Toast>,
}

impl DiskPulseApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        initial_path: Option<String>,
        initial_fast: bool,
        initial_smb_profile: SmbProfile,
    ) -> Self {
        fonts::configure_fonts(&cc.egui_ctx);
        let theme_mode = ThemeMode::Dark;
        let tokens = ThemeTokens::from_mode(theme_mode);
        fonts::apply_theme(&cc.egui_ctx, &tokens);

        let is_admin = is_elevated();
        let drives = enumerate_local_drives();

        let mut app = Self {
            theme_mode,
            theme_dirty: false,
            view_mode: ViewMode::Treemap,
            color_mode: ColorMode::Category,
            size_metric: SizeMetric::Logical,
            treemap_depth: 2,
            show_free_space: true,
            show_sidebar: true,
            search_query: String::new(),
            filter_category: None,
            ui_zoom: 1.0,
            today_days: today_epoch_days(),
            diff_snapshot: None,
            top_scope_folder: false,
            top_scope_cache_key: None,
            top_scope_files: Vec::new(),
            top_scope_exts: Vec::new(),
            is_admin,
            drives,
            last_mem_poll: Instant::now(),
            process_ram_bytes: current_process_memory_bytes(),
            active_scan: None,
            active_subtree_scan: None,
            last_target: None,
            tree: None,
            is_live_preview: false,
            tree_generation: 0,
            live_snap_to_source: Vec::new(),
            live_focus_source: 0,
            live_back_sources: Vec::new(),
            live_forward_sources: Vec::new(),
            live_expanded_sources: HashSet::new(),
            current_root: 0,
            back_stack: Vec::new(),
            forward_stack: Vec::new(),
            selected_node: None,
            hovered_node: None,
            expanded_tree_nodes: HashSet::new(),
            treemap_cache: TreemapCache::default(),
            sunburst_cache: SunburstCache::default(),
            zoom_transition: None,
            hover_tracker: HoverTracker::default(),
            live_morph: LiveTileMorph::default(),
            remote_dialog: RemoteDialogState::default(),
            context_menu: None,
            context_menu_seq: 0,
            pending_delete_node: None,
            toast: None,
        };

        // Support launching directly with a target path (e.g. CLI or after UAC elevation relaunch!)
        if let Some(p) = initial_path {
            let trimmed = p.trim();
            if trimmed.starts_with(r"\\") {
                let rest = trimmed.trim_start_matches('\\');
                let mut parts = rest.splitn(3, '\\');
                if let (Some(host), Some(share)) = (parts.next(), parts.next()) {
                    let subpath = parts.next().unwrap_or("").to_owned();
                    app.start_scan(ScanTarget::RemoteDomain {
                        host: host.to_owned(),
                        share: share.to_owned(),
                        subpath,
                        credentials: Default::default(),
                        fast_mode: initial_fast,
                        smb_profile: initial_smb_profile,
                    });
                }
            } else if trimmed.len() <= 3 && trimmed.len() >= 2 && trimmed.as_bytes()[1] == b':' {
                let ch = trimmed.chars().next().unwrap();
                app.start_scan(ScanTarget::LocalDrive(ch));
            } else if !trimmed.is_empty() {
                app.start_scan(ScanTarget::LocalFolder(trimmed.to_owned()));
            }
        }

        app
    }

    fn notify(&mut self, message: impl Into<String>, is_error: bool) {
        self.toast = Some(Toast {
            message: message.into(),
            is_error,
            expires_at: Instant::now() + Duration::from_secs(if is_error { 5 } else { 3 }),
        });
    }

    fn start_scan(&mut self, target: ScanTarget) {
        if let Some(prev) = self.active_scan.take() {
            prev.cancel();
        }
        if let Some(prev_sub) = self.active_subtree_scan.take() {
            prev_sub.cancel();
        }
        self.last_target = Some(target.clone());
        self.active_scan = Some(ActiveScan::start(target, self.size_metric, self.is_admin));
        self.tree = None;
        self.is_live_preview = true;
        self.live_snap_to_source = Vec::new();
        self.live_focus_source = 0;
        self.live_back_sources.clear();
        self.live_forward_sources.clear();
        self.live_expanded_sources.clear();
        self.current_root = 0;
        self.back_stack.clear();
        self.forward_stack.clear();
        self.selected_node = None;
        self.hovered_node = None;
        self.expanded_tree_nodes.clear();
        self.filter_category = None;
        self.search_query.clear();
        self.top_scope_cache_key = None;
        self.top_scope_files.clear();
        self.top_scope_files.shrink_to_fit();
        self.top_scope_exts.clear();
        self.top_scope_exts.shrink_to_fit();
        self.zoom_transition = None;
        self.live_morph.reset();
        self.context_menu = None;
        self.treemap_cache.clear();
        self.sunburst_cache.clear();
    }

    fn apply_live_snapshot(&mut self, snap: LiveSnapshot) {
        let sel_source = self
            .selected_node
            .and_then(|id| self.live_snap_to_source.get(id as usize).copied());
        let ctx_source = self
            .context_menu
            .as_ref()
            .and_then(|m| m.node_id)
            .and_then(|id| self.live_snap_to_source.get(id as usize).copied());

        let mut source_to_snap =
            rustc_hash::FxHashMap::with_capacity_and_hasher(snap.snap_to_source.len(), Default::default());
        for (snap_id, &src_id) in snap.snap_to_source.iter().enumerate() {
            source_to_snap.insert(src_id, snap_id as u32);
        }

        self.tree = Some(snap.tree);
        self.live_snap_to_source = snap.snap_to_source;
        self.current_root = snap.focus_snap_id;
        self.is_live_preview = true;
        self.tree_generation += 1;

        self.selected_node = sel_source.and_then(|s| source_to_snap.get(&s).copied());
        self.hovered_node = None;
        if let Some(ref mut menu) = self.context_menu {
            if menu.node_id.is_some() {
                menu.node_id = ctx_source.and_then(|s| source_to_snap.get(&s).copied());
            }
        }
        self.expanded_tree_nodes = self
            .live_expanded_sources
            .iter()
            .filter_map(|s| source_to_snap.get(s).copied())
            .collect();

        self.treemap_cache.invalidate();
        self.sunburst_cache.invalidate();
    }

    fn refresh_live_snapshot_now(&mut self) {
        if let Some(ref scan) = self.active_scan {
            if let Some((snap, _gen)) = scan.progress.take_live_snapshot_now(
                self.live_focus_source,
                &self.live_expanded_sources,
                self.size_metric,
            ) {
                self.apply_live_snapshot(snap);
            }
        }
    }

    fn navigate_to(&mut self, target_id: u32, origin_rect: Option<Rect>, record_history: bool) {
        if target_id == self.current_root {
            return;
        }
        let Some(ref tree) = self.tree else {
            return;
        };
        if (target_id as usize) >= tree.nodes.len() || !tree.nodes[target_id as usize].is_dir() {
            return;
        }

        // Determine zoom direction
        let is_going_up = is_ancestor(tree, target_id, self.current_root);
        let dir = if is_going_up {
            ZoomDirection::Out
        } else {
            ZoomDirection::In
        };
        if let Some(rect) = origin_rect.or_else(|| self.treemap_cache.find_rect(target_id)) {
            self.zoom_transition = Some(ZoomTransition::start(rect, dir));
        } else if is_going_up {
            self.zoom_transition = Some(ZoomTransition::start(Rect::NOTHING, ZoomDirection::Out));
        }

        // During live scan, re-focus immediately on the backing tree's permanent node ID!
        if self.active_scan.is_some() && !self.live_snap_to_source.is_empty() {
            if let Some(&target_src) = self.live_snap_to_source.get(target_id as usize) {
                if record_history && target_src != self.live_focus_source {
                    self.live_back_sources.push(self.live_focus_source);
                    self.live_forward_sources.clear();
                }
                self.live_focus_source = target_src;
                self.live_expanded_sources.clear();
                self.expanded_tree_nodes.clear();
                self.selected_node = None;
                self.hovered_node = None;
                self.context_menu = None;
                self.live_morph.reset();
                self.refresh_live_snapshot_now();
                return;
            }
        }

        if record_history {
            self.back_stack.push(self.current_root);
            self.forward_stack.clear();
        }
        self.current_root = target_id;
        self.selected_node = None;
        self.hovered_node = None;
        self.context_menu = None;
        self.expanded_tree_nodes.clear();
        self.live_morph.reset();
        self.treemap_cache.invalidate();
        self.sunburst_cache.invalidate();
    }

    fn go_up(&mut self) {
        if self.current_root == 0 {
            return;
        }
        let parent = self
            .tree
            .as_ref()
            .and_then(|t| t.nodes.get(self.current_root as usize))
            .map(|n| n.parent)
            .unwrap_or(NONE);
        if parent != NONE {
            self.navigate_to(parent, None, true);
        }
    }

    fn go_back(&mut self) {
        if self.active_scan.is_some() {
            if let Some(prev_src) = self.live_back_sources.pop() {
                self.live_forward_sources.push(self.live_focus_source);
                self.live_focus_source = prev_src;
                self.live_expanded_sources.clear();
                self.expanded_tree_nodes.clear();
                self.selected_node = None;
                self.hovered_node = None;
                self.context_menu = None;
                self.zoom_transition =
                    Some(ZoomTransition::start(Rect::NOTHING, ZoomDirection::Out));
                self.live_morph.reset();
                self.refresh_live_snapshot_now();
            } else {
                self.go_up();
            }
            return;
        }
        if let Some(prev) = self.back_stack.pop() {
            self.forward_stack.push(self.current_root);
            self.navigate_to(prev, None, false);
        } else {
            self.go_up();
        }
    }

    fn go_forward(&mut self) {
        if self.active_scan.is_some() {
            if let Some(next_src) = self.live_forward_sources.pop() {
                self.live_back_sources.push(self.live_focus_source);
                self.live_focus_source = next_src;
                self.live_expanded_sources.clear();
                self.expanded_tree_nodes.clear();
                self.selected_node = None;
                self.hovered_node = None;
                self.context_menu = None;
                self.live_morph.reset();
                self.refresh_live_snapshot_now();
            }
            return;
        }
        if let Some(next) = self.forward_stack.pop() {
            self.back_stack.push(self.current_root);
            self.navigate_to(next, None, false);
        }
    }

    fn handle_actions(&mut self, ctx: &egui::Context, actions: Vec<CanvasAction>) {
        for act in actions {
            match act {
                CanvasAction::DrillDown {
                    node_id,
                    origin_rect,
                } => {
                    self.navigate_to(node_id, origin_rect, true);
                }
                CanvasAction::GoUp => self.go_up(),
                CanvasAction::Select(nid) => {
                    self.selected_node = Some(nid);
                }
                CanvasAction::Hover(opt) => {
                    self.hovered_node = opt;
                }
                CanvasAction::OpenContextMenu {
                    node_id,
                    pos,
                    allow_jump_to_map,
                } => {
                    self.context_menu_seq = self.context_menu_seq.wrapping_add(1);
                    self.context_menu = Some(ContextMenuState {
                        pos,
                        node_id,
                        allow_jump_to_map,
                        open_seq: self.context_menu_seq,
                        opened_frame: ctx.cumulative_pass_nr(),
                    });
                }
                CanvasAction::JumpToMap(nid) => {
                    let target_dir = self.tree.as_ref().and_then(|tree| {
                        let node = tree.nodes.get(nid as usize)?;
                        if node.is_dir() {
                            Some(nid)
                        } else if node.parent != NONE {
                            Some(node.parent)
                        } else {
                            Some(0)
                        }
                    });
                    if let Some(dir_id) = target_dir {
                        self.navigate_to(dir_id, None, true);
                    }
                    self.selected_node = Some(nid);
                    self.view_mode = ViewMode::Treemap;
                }
                CanvasAction::RevealInExplorer(nid) => {
                    if let Some(ref tree) = self.tree {
                        if (nid as usize) < tree.nodes.len() {
                            reveal_in_explorer(&tree.full_path(nid));
                        }
                    }
                }
                CanvasAction::OpenTerminal(nid) => {
                    if let Some(ref tree) = self.tree {
                        if (nid as usize) < tree.nodes.len() {
                            let is_dir = tree.nodes[nid as usize].is_dir();
                            open_in_terminal(&tree.full_path(nid), is_dir);
                        }
                    }
                }
                CanvasAction::CopyPath(nid) => {
                    if let Some(ref tree) = self.tree {
                        if (nid as usize) < tree.nodes.len() {
                            let path = tree.full_path(nid);
                            ctx.copy_text(path.clone());
                            self.notify(format!("Скопировано: {path}"), false);
                        }
                    }
                }
                CanvasAction::ShowProperties(nid) => {
                    if let Some(ref tree) = self.tree {
                        if (nid as usize) < tree.nodes.len() {
                            show_properties(&tree.full_path(nid));
                        }
                    }
                }
                CanvasAction::RescanFolder(nid) => {
                    self.start_subtree_rescan(nid);
                }
                CanvasAction::RequestDelete(nid) => {
                    self.pending_delete_node = Some(nid);
                }
            }
        }
    }

    /// Launch a lightweight targeted background refresh for a single folder (`nid`) without
    /// rescanning the entire drive or remote PC (cuts corporate SMB traffic by 99%!).
    fn start_subtree_rescan(&mut self, nid: u32) {
        if self.active_scan.is_some() {
            return;
        }
        if nid == 0 {
            if let Some(t) = self.last_target.clone() {
                self.start_scan(t);
            }
            return;
        }
        let Some(ref tree) = self.tree else {
            return;
        };
        if (nid as usize) >= tree.nodes.len() || !tree.nodes[nid as usize].is_dir() {
            return;
        }
        if let Some(prev_sub) = self.active_subtree_scan.take() {
            prev_sub.cancel();
        }
        let path = tree.full_path(nid);
        let remote = is_remote_path(&path);
        let smb_profile = match self.last_target {
            Some(ScanTarget::RemoteDomain { smb_profile, .. }) => smb_profile,
            _ => self.remote_dialog.smb_profile,
        };
        self.active_subtree_scan = Some(ActiveSubtreeScan::start(
            nid,
            path,
            remote,
            smb_profile,
            self.size_metric,
        ));
    }

    /// Execute deletion (safe Recycle Bin locally, explicit permanent delete on remote SMB)
    /// and immediately refresh in-memory arena, analytics, and free volume space!
    fn confirm_delete_node(&mut self, nid: u32) {
        let Some(ref mut tree) = self.tree else {
            return;
        };
        if nid == 0 || (nid as usize) >= tree.nodes.len() {
            return;
        }
        let path = tree.full_path(nid);
        let remote = is_remote_path(&path);
        let del_alloc = tree.nodes[nid as usize].allocated;
        match delete_path(&path, remote) {
            Ok(()) => {
                tree.mark_subtree_deleted(nid);
                tree.sort_children_by(self.size_metric);
                if tree.is_volume_root {
                    if let Some((vol_total, vol_free)) = get_disk_space(&tree.root_path) {
                        tree.volume_total_bytes = Some(vol_total);
                        tree.volume_free_bytes = Some(vol_free);
                    } else if let Some(prev_free) = tree.volume_free_bytes {
                        tree.volume_free_bytes = Some(prev_free.saturating_add(del_alloc));
                    }
                }
                self.tree_generation += 1;
                self.treemap_cache.invalidate();
                self.sunburst_cache.invalidate();
                if self.selected_node == Some(nid) {
                    self.selected_node = None;
                }
                if remote {
                    self.notify(format!("Удалено с удалённого ПК (безвозвратно): {path}"), false);
                } else {
                    self.notify(format!("Перемещено в корзину: {path}"), false);
                }
            }
            Err(err) => {
                self.notify(err, true);
            }
        }
    }

    fn show_topbar(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) {
        let mut scan_drive: Option<char> = None;
        let mut do_pick_folder = false;
        let mut do_rescan = false;
        let mut toggle_metric = false;
        let mut do_export_html = false;
        let mut do_export_csv = false;
        let mut do_elevate = false;

        egui::TopBottomPanel::top("diskpulse_topbar")
            .frame(
                egui::Frame::new()
                    .fill(tokens.bg_panel)
                    .inner_margin(egui::Margin::symmetric(10, 7))
                    .stroke(Stroke::new(1.0_f32, tokens.border)),
            )
            .show(ctx, |ui| {
                let extra_drives = self.drives.len().saturating_sub(2) as f32;
                let compact = ui.available_width() < (1030.0 + extra_drives * 42.0);
                egui::Sides::new().show(
                    ui,
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        // Brand mark with custom crisp 4-tile vector logo
                        let (logo_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(18.0), egui::Sense::hover());
                        let lp = ui.painter_at(logo_rect);
                        let r = CornerRadius::same(2);
                        let x0 = logo_rect.min.x;
                        let y0 = logo_rect.min.y;
                        lp.rect_filled(Rect::from_min_size(Pos2::new(x0, y0), Vec2::new(9.5, 10.5)), r, Color32::from_rgb(82, 145, 255));
                        lp.rect_filled(Rect::from_min_size(Pos2::new(x0 + 11.0, y0), Vec2::new(7.0, 7.0)), r, Color32::from_rgb(227, 154, 54));
                        lp.rect_filled(Rect::from_min_size(Pos2::new(x0 + 11.0, y0 + 8.5), Vec2::new(7.0, 9.5)), r, Color32::from_rgb(52, 178, 127));
                        lp.rect_filled(Rect::from_min_size(Pos2::new(x0, y0 + 12.0), Vec2::new(9.5, 6.0)), r, Color32::from_rgb(219, 86, 108));
                        if !compact {
                            ui.label(
                                egui::RichText::new("DiskPulse")
                                    .strong()
                                    .size(15.5)
                                    .color(tokens.text_primary),
                            );
                        }
                        ui.separator();

                        // Quick local drive buttons (pixel-centered 36x28 pills!)
                        let drives_snapshot = self.drives.clone();
                        for drv in &drives_snapshot {
                            let is_current = matches!(self.last_target, Some(ScanTarget::LocalDrive(c)) if c.eq_ignore_ascii_case(&drv.letter));
                            let label = format!("{}:", drv.letter);
                            let tip = format!(
                                "{} ({}) — занято {} из {}",
                                drv.root,
                                if drv.filesystem.is_empty() { drv.kind.label() } else { &drv.filesystem },
                                format_bytes(drv.used_bytes()),
                                format_bytes(drv.total_bytes),
                            );
                            if drive_pill_button(ui, &label, is_current, tokens)
                                .on_hover_text(tip)
                                .clicked()
                            {
                                scan_drive = Some(drv.letter);
                            }
                        }

                        if icon_label_button(
                            ui,
                            VectorIcon::Folder,
                            if compact { None } else { Some("Папка") },
                            PillTone::Normal,
                            tokens,
                        )
                        .on_hover_text("Выбрать любую локальную папку для анализа")
                        .clicked()
                        {
                            do_pick_folder = true;
                        }

                        if icon_label_button(
                            ui,
                            VectorIcon::Network,
                            if compact { Some("ПК") } else { Some("Удалённый ПК") },
                            if self.remote_dialog.open {
                                PillTone::Active
                            } else {
                                PillTone::Normal
                            },
                            tokens,
                        )
                        .on_hover_text("Анализ диска C$ / D$ на удалённом компьютере внутри домена")
                        .clicked()
                        {
                            self.remote_dialog.open = true;
                        }

                        ui.separator();

                        // View mode switcher (pixel-aligned vector icons, uniform BAR_BTN_H height!)
                        for (mode, icon, full_lbl) in [
                            (ViewMode::Treemap, VectorIcon::Treemap, "Плитки"),
                            (ViewMode::Sunburst, VectorIcon::Sunburst, "Кольца"),
                            (ViewMode::TopFiles, VectorIcon::TopFiles, "Топ"),
                        ] {
                            let active = self.view_mode == mode;
                            if icon_label_button(
                                ui,
                                icon,
                                if compact { None } else { Some(full_lbl) },
                                if active { PillTone::Active } else { PillTone::Normal },
                                tokens,
                            )
                            .on_hover_text(full_lbl)
                            .clicked()
                            {
                                self.view_mode = mode;
                            }
                        }
                    },
                    |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;

                        // Right closure in egui::Sides lays out right-to-left, so emit rightmost item first!
                        // Dark/Light theme toggle (pixel-centered vector Sun/Moon icon!)
                        let theme_vec = if self.theme_mode == ThemeMode::Dark {
                            VectorIcon::Sun
                        } else {
                            VectorIcon::Moon
                        };
                        if vector_icon_button(ui, theme_vec, false, true, tokens)
                            .on_hover_text("Переключить тему (Тёмная / Светлая)")
                            .clicked()
                        {
                            self.theme_mode = match self.theme_mode {
                                ThemeMode::Dark => ThemeMode::Light,
                                ThemeMode::Light => ThemeMode::Dark,
                            };
                            self.theme_dirty = true;
                        }

                        // Export CSV & Interactive HTML report (1 click!)
                        if self.tree.is_some() && !self.is_live_preview {
                            if icon_label_button(
                                ui,
                                VectorIcon::Download,
                                Some("CSV"),
                                PillTone::Normal,
                                tokens,
                            )
                            .on_hover_text("Экспортировать текущую папку в CSV (Excel UTF-8)")
                            .clicked()
                            {
                                do_export_csv = true;
                            }

                            if icon_label_button(
                                ui,
                                VectorIcon::ReportHtml,
                                Some("HTML"),
                                PillTone::Normal,
                                tokens,
                            )
                            .on_hover_text("Сохранить автономный интерактивный HTML-отчёт (карта, дерево, Топ-100 файлов, расширения)")
                            .clicked()
                            {
                                do_export_html = true;
                            }
                        }

                        // MFT Admin Turbo badge / button
                        if self.is_admin {
                            let (rect, resp) =
                                ui.allocate_exact_size(Vec2::new(62.0, BAR_BTN_H), egui::Sense::hover());
                            let p = ui.painter_at(rect);
                            let fill = Color32::from_rgba_unmultiplied(56, 201, 134, 28);
                            p.rect_filled(rect, CornerRadius::same(14), fill);
                            p.rect_stroke(
                                rect,
                                CornerRadius::same(14),
                                Stroke::new(1.0_f32, tokens.success),
                                StrokeKind::Inside,
                            );
                            draw_vector_icon(
                                &p,
                                Pos2::new(rect.min.x + 15.0, rect.center().y),
                                VectorIcon::Bolt,
                                tokens.success,
                                fill,
                                0.86,
                            );
                            p.text(
                                Pos2::new(rect.min.x + 26.0, rect.center().y),
                                Align2::LEFT_CENTER,
                                "MFT",
                                FontId::proportional(11.5),
                                tokens.success,
                            );
                            resp.on_hover_text(
                                "Запущено от имени администратора: прямое чтение NTFS $MFT активно",
                            );
                        } else if icon_label_button(
                            ui,
                            VectorIcon::Bolt,
                            Some(if compact { "MFT" } else { "MFT (Админ)" }),
                            PillTone::WarningOutline,
                            tokens,
                        )
                        .on_hover_text(
                            "Перезапустить с правами администратора для мгновенного чтения таблицы NTFS $MFT (как в WizTree)",
                        )
                        .clicked()
                        {
                            do_elevate = true;
                        }

                        // Logical vs Allocated metric toggle
                        if icon_label_button(
                            ui,
                            VectorIcon::Metric,
                            Some(self.size_metric.label()),
                            PillTone::Normal,
                            tokens,
                        )
                        .on_hover_text("Переключить: Логический размер <-> Реальное место на диске (сжатые/sparse/OneDrive)")
                        .clicked()
                        {
                            toggle_metric = true;
                        }

                        // Rescan button (pixel-centered vector Refresh icon!)
                        if self.last_target.is_some() && self.active_scan.is_none() {
                            if vector_icon_button(ui, VectorIcon::Refresh, false, true, tokens)
                                .on_hover_text("Пересканировать (F5)")
                                .clicked()
                            {
                                do_rescan = true;
                            }
                        }
                    },
                );
            });

        if let Some(letter) = scan_drive {
            self.start_scan(ScanTarget::LocalDrive(letter));
        } else if do_pick_folder {
            if let Some(folder) = pick_folder_dialog() {
                self.start_scan(ScanTarget::LocalFolder(folder));
            }
        } else if do_rescan {
            if let Some(t) = self.last_target.clone() {
                self.start_scan(t);
            }
        } else if toggle_metric {
            self.size_metric = match self.size_metric {
                SizeMetric::Logical => SizeMetric::Allocated,
                SizeMetric::Allocated => SizeMetric::Logical,
            };
            if self.active_scan.is_some() {
                self.refresh_live_snapshot_now();
            } else if let Some(ref mut tree) = self.tree {
                tree.sort_children_by(self.size_metric);
                self.tree_generation += 1;
                self.treemap_cache.invalidate();
                self.sunburst_cache.invalidate();
            }
        } else if do_export_html {
            if let Some(ref tree) = self.tree {
                let scope_path = tree.full_path(self.current_root);
                let default_name = suggested_report_filename(&scope_path, "html");
                let html = export_html_report(
                    tree,
                    self.current_root,
                    self.size_metric,
                    self.theme_mode == ThemeMode::Dark,
                );
                match save_html_dialog(&default_name, &html) {
                    Ok(Some(path)) => self.notify(format!("HTML-отчёт сохранён: {path}"), false),
                    Ok(None) => {}
                    Err(e) => self.notify(e, true),
                }
            }
        } else if do_export_csv {
            if let Some(ref tree) = self.tree {
                let scope_path = tree.full_path(self.current_root);
                let default_name = suggested_report_filename(&scope_path, "csv");
                let csv = tree.export_csv(self.current_root, self.size_metric);
                match save_csv_dialog(&default_name, &csv) {
                    Ok(Some(path)) => self.notify(format!("CSV-отчёт сохранён: {path}"), false),
                    Ok(None) => {}
                    Err(e) => self.notify(e, true),
                }
            }
        } else if do_elevate {
            let arg = self.last_target.as_ref().map(|t| t.display_label());
            match relaunch_as_admin(arg.as_deref()) {
                Ok(()) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                Err(e) => self.notify(e, true),
            }
        }
    }

    /// Slim, docked, non-blocking live scanning status bar directly below the topbar.
    /// Never covers the live growing Treemap canvas or overlaps the footer!
    fn show_scan_banner(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) {
        if let Some(ref sub) = self.active_subtree_scan {
            let files = sub.progress.files.load(Ordering::Relaxed);
            let bytes = sub.progress.bytes.load(Ordering::Relaxed);
            let elapsed = sub.progress.started_at.elapsed();
            let path_label = sub.target_path.clone();
            let mut cancel_sub = false;

            egui::TopBottomPanel::top("diskpulse_scan_bar")
                .frame(
                    egui::Frame::new()
                        .fill(tokens.bg_card)
                        .inner_margin(egui::Margin::symmetric(12, 6))
                        .stroke(Stroke::new(1.0_f32, tokens.accent)),
                )
                .show(ctx, |ui| {
                    let total_w = ui.available_width();
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new((total_w - 160.0).max(200.0), BAR_BTN_H),
                            egui::Layout::left_to_right(egui::Align::Center),
                            |ui| {
                                ui.set_clip_rect(ui.max_rect());
                                let (ic_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                                draw_vector_icon(
                                    &ui.painter_at(ic_rect),
                                    ic_rect.center(),
                                    if sub.is_remote {
                                        VectorIcon::Network
                                    } else {
                                        VectorIcon::Refresh
                                    },
                                    tokens.accent,
                                    tokens.bg_card,
                                    0.92,
                                );
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Обновление папки: {}",
                                        treemap_view::elide_text(&path_label, 380.0, 12.0)
                                    ))
                                    .strong()
                                    .size(12.0)
                                    .color(tokens.accent),
                                );
                                ui.separator();
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} файлов • {}",
                                        format_count(files),
                                        format_bytes(bytes),
                                    ))
                                    .monospace()
                                    .size(11.5)
                                    .color(tokens.text_primary),
                                );
                            },
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if icon_label_button(
                                ui,
                                VectorIcon::Stop,
                                Some("Отмена"),
                                PillTone::DangerFilled,
                                tokens,
                            )
                            .clicked()
                            {
                                cancel_sub = true;
                            }
                            ui.label(
                                egui::RichText::new(format_duration(elapsed))
                                    .monospace()
                                    .size(11.5)
                                    .color(tokens.text_secondary),
                            );
                        });
                    });
                });

            if cancel_sub {
                if let Some(ref s) = self.active_subtree_scan {
                    s.cancel();
                }
            }
            return;
        }

        let Some(ref scan) = self.active_scan else {
            return;
        };

        let files = scan.progress.files.load(Ordering::Relaxed);
        let dirs = scan.progress.dirs.load(Ordering::Relaxed);
        let bytes = scan.progress.bytes.load(Ordering::Relaxed);
        let frac = scan.progress.progress_fraction();
        let elapsed = scan.progress.started_at.elapsed();
        let speed = (files + dirs) as f64 / elapsed.as_secs_f64().max(0.05);
        let cur_path = scan.progress.current_path();
        let target_label = scan.target.display_label();
        let is_remote = scan.target.is_remote();
        let primary_done = scan.progress.is_primary_done();
        let mut cancel_clicked = false;

        let bar_accent = if primary_done {
            tokens.success
        } else {
            tokens.accent
        };

        egui::TopBottomPanel::top("diskpulse_scan_bar")
            .frame(
                egui::Frame::new()
                    .fill(tokens.bg_card)
                    .inner_margin(egui::Margin::symmetric(12, 6))
                    .stroke(Stroke::new(1.0_f32, bar_accent)),
            )
            .show(ctx, |ui| {
                let total_w = ui.available_width();
                let right_reserved = if primary_done { 196.0_f32 } else { 164.0_f32 };
                ui.horizontal(|ui| {
                    // Left live stats cleanly clipped so they NEVER touch the Stop button!
                    ui.allocate_ui_with_layout(
                        Vec2::new((total_w - right_reserved).max(200.0), BAR_BTN_H),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.set_clip_rect(ui.max_rect());
                            let (ic_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(16.0), egui::Sense::hover());
                            let lead_icon = if primary_done {
                                VectorIcon::Check
                            } else if is_remote {
                                VectorIcon::Network
                            } else {
                                VectorIcon::Bolt
                            };
                            draw_vector_icon(
                                &ui.painter_at(ic_rect),
                                ic_rect.center(),
                                lead_icon,
                                bar_accent,
                                tokens.bg_card,
                                0.92,
                            );
                            let lead_text = if primary_done {
                                format!("Основные папки готовы ({target_label}) • кэши:")
                            } else {
                                format!("Live: {target_label}")
                            };
                            ui.label(
                                egui::RichText::new(lead_text)
                                    .strong()
                                    .size(12.0)
                                    .color(bar_accent),
                            );
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} файлов • {} • {}",
                                    format_count(files),
                                    format_bytes(bytes),
                                    format_speed(speed),
                                ))
                                .monospace()
                                .size(11.5)
                                .color(tokens.text_primary),
                            );
                            if !cur_path.is_empty() && ui.available_width() > 140.0 {
                                ui.separator();
                                let max_px = (ui.available_width() - 12.0).max(60.0);
                                ui.label(
                                    egui::RichText::new(treemap_view::elide_text(&cur_path, max_px, 10.5))
                                        .monospace()
                                        .size(10.5)
                                        .color(tokens.text_muted),
                                );
                            }
                        },
                    );

                    // Right timer + Stop/Finish button strictly anchored to far right
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (btn_icon, btn_lbl, btn_tone, btn_tip) = if primary_done {
                            (
                                VectorIcon::Check,
                                "Завершить",
                                PillTone::SuccessFilled,
                                "Все основные папки (Users, Program Files, данные) уже просканированы!\nСейчас обходятся только мелкие кэши (WinSxS, node_modules, кэши браузеров).\nНажмите, чтобы сразу зафиксировать полную карту без ожидания.",
                            )
                        } else {
                            (
                                VectorIcon::Stop,
                                "Стоп",
                                PillTone::DangerFilled,
                                "Остановить сканирование и сохранить все уже собранные папки на карте",
                            )
                        };
                        if icon_label_button(ui, btn_icon, Some(btn_lbl), btn_tone, tokens)
                            .on_hover_text(btn_tip)
                            .clicked()
                        {
                            cancel_clicked = true;
                        }
                        ui.label(
                            egui::RichText::new(format_duration(elapsed))
                                .monospace()
                                .size(11.5)
                                .color(tokens.text_secondary),
                        );
                    });
                });

                ui.add_space(4.0);
                // Crisp full-width animated progress rail
                let (p_rect, _) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), 4.0),
                    egui::Sense::hover(),
                );
                let pp = ui.painter_at(p_rect);
                pp.rect_filled(p_rect, CornerRadius::same(2), tokens.bg_app);

                let t = ui.ctx().input(|i| i.time as f32);
                if frac > 0.01 {
                    let fill_w = (p_rect.width() * frac).max(12.0);
                    let fill_rect = Rect::from_min_max(
                        p_rect.min,
                        Pos2::new(p_rect.min.x + fill_w, p_rect.max.y),
                    );
                    pp.rect_filled(fill_rect, CornerRadius::same(2), bar_accent);
                    let shimmer_x = p_rect.min.x + ((t * 1.25).fract() * fill_w);
                    let shimmer_rect = Rect::from_min_max(
                        Pos2::new((shimmer_x - 36.0).max(fill_rect.min.x), p_rect.min.y),
                        Pos2::new((shimmer_x + 36.0).min(fill_rect.max.x), p_rect.max.y),
                    );
                    pp.rect_filled(
                        shimmer_rect,
                        CornerRadius::same(2),
                        Color32::from_rgba_unmultiplied(255, 255, 255, 95),
                    );
                } else {
                    let wave_w = p_rect.width() * 0.25;
                    let pos = ((t * 1.1).sin() * 0.5 + 0.5) * (p_rect.width() - wave_w);
                    pp.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(p_rect.min.x + pos, p_rect.min.y),
                            Vec2::new(wave_w, p_rect.height()),
                        ),
                        CornerRadius::same(2),
                        bar_accent,
                    );
                }
            });

        if cancel_clicked {
            if let Some(ref s) = self.active_scan {
                s.cancel();
            }
        }
    }

    fn ensure_scoped_top_cache(&mut self) {
        if self.view_mode != ViewMode::TopFiles
            || !self.top_scope_folder
            || self.current_root == 0
            || self.is_live_preview
        {
            return;
        }
        let key = (self.tree_generation, self.current_root, self.size_metric);
        if self.top_scope_cache_key == Some(key) {
            return;
        }
        if let Some(ref tree) = self.tree {
            let (files, exts) =
                tree.scoped_top_files_and_exts(self.current_root, self.size_metric, 150);
            self.top_scope_files = files;
            self.top_scope_exts = exts;
            self.top_scope_cache_key = Some(key);
        }
    }

    fn show_nav_bar(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) {
        let Some(ref tree) = self.tree else {
            return;
        };
        let chain = tree.breadcrumb_chain(self.current_root);
        let cur_node = tree.nodes[self.current_root as usize];
        let cur_sz = cur_node.metric_size(self.size_metric);
        let has_matching_diff = self
            .diff_snapshot
            .as_ref()
            .map(|s| s.matches_root(&tree.root_path))
            .unwrap_or(false);
        let active_diff_info = if has_matching_diff {
            self.diff_snapshot.as_ref().map(|s| {
                (
                    s.delta_for(tree, self.current_root),
                    s.entry_count(),
                    s.root_size,
                    s.metric.label(),
                )
            })
        } else {
            None
        };
        let can_show_free_toggle = tree.is_volume_root
            && self.current_root == 0
            && matches!(self.view_mode, ViewMode::Treemap | ViewMode::Sunburst);

        let mut nav_target: Option<u32> = None;
        let mut do_back = false;
        let mut do_fwd = false;
        let mut do_up = false;
        let mut do_capture_snapshot = false;
        let mut do_clear_snapshot = false;

        egui::TopBottomPanel::top("diskpulse_navbar")
            .frame(
                egui::Frame::new()
                    .fill(tokens.bg_app)
                    .inner_margin(egui::Margin::symmetric(10, 5))
                    .stroke(Stroke::new(1.0_f32, tokens.border)),
            )
            .show(ctx, |ui| {
                let total_w = ui.available_width();
                let compact_nav = total_w < 990.0;
                let search_w = if compact_nav { 126.0 } else { 150.0 };

                let mut right_w: f32 = search_w + 16.0;
                if !self.search_query.is_empty() {
                    right_w += 36.0;
                }
                if self.view_mode == ViewMode::Treemap {
                    right_w += if compact_nav { 108.0 } else { 156.0 };
                }
                // ColorMode (Age Heatmap) toggle
                right_w += if compact_nav { 44.0 } else { 98.0 };
                // RAM Diff snapshot button / active Δ chip
                if !self.is_live_preview {
                    right_w += if has_matching_diff {
                        146.0
                    } else if compact_nav {
                        44.0
                    } else {
                        92.0
                    };
                }
                if can_show_free_toggle {
                    right_w += 86.0;
                }
                let left_w = (total_w - right_w - 10.0).max(180.0);

                ui.horizontal(|ui| {
                    // Left zone: pixel-centered vector navigation buttons + strictly-clipped scrollable breadcrumbs
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, BAR_BTN_H),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            if vector_icon_button(ui, VectorIcon::Sidebar, self.show_sidebar, true, tokens)
                                .on_hover_text("Показать / скрыть дерево папок")
                                .clicked()
                            {
                                self.show_sidebar = !self.show_sidebar;
                            }

                            let can_back = if self.active_scan.is_some() {
                                !self.live_back_sources.is_empty()
                            } else {
                                !self.back_stack.is_empty()
                            };
                            let can_fwd = if self.active_scan.is_some() {
                                !self.live_forward_sources.is_empty()
                            } else {
                                !self.forward_stack.is_empty()
                            };
                            if vector_icon_button(ui, VectorIcon::Back, false, can_back, tokens)
                                .on_hover_text("Назад (Alt+←)")
                                .clicked()
                            {
                                do_back = true;
                            }
                            if vector_icon_button(ui, VectorIcon::Forward, false, can_fwd, tokens)
                                .on_hover_text("Вперёд (Alt+→)")
                                .clicked()
                            {
                                do_fwd = true;
                            }
                            if vector_icon_button(ui, VectorIcon::Up, false, self.current_root != 0, tokens)
                                .on_hover_text("Уровень выше (Backspace)")
                                .clicked()
                            {
                                do_up = true;
                            }

                            ui.separator();

                            let crumb_w = ui.available_width().max(60.0);
                            egui::ScrollArea::horizontal()
                                .id_salt("breadcrumb_scroll")
                                .max_width(crumb_w)
                                .scroll_bar_visibility(
                                    egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                                )
                                .show(ui, |ui| {
                                    ui.horizontal_centered(|ui| {
                                        ui.spacing_mut().item_spacing.x = 3.0;
                                        for (idx, &nid) in chain.iter().enumerate() {
                                            if idx > 0 {
                                                ui.label(
                                                    egui::RichText::new("›")
                                                        .size(13.0)
                                                        .color(tokens.text_muted),
                                                );
                                            }
                                            let is_last = idx + 1 == chain.len();
                                            let label = tree.node_name(nid);
                                            let text = egui::RichText::new(label)
                                                .size(12.0)
                                                .color(if is_last {
                                                    tokens.text_primary
                                                } else {
                                                    tokens.text_secondary
                                                });
                                            let resp = ui.selectable_label(
                                                is_last,
                                                if is_last { text.strong() } else { text },
                                            );
                                            if resp.clicked() && !is_last {
                                                nav_target = Some(nid);
                                            }
                                        }
                                        ui.add_space(6.0);
                                        ui.label(
                                            egui::RichText::new(format!("({})", format_bytes(cur_sz)))
                                                .monospace()
                                                .size(11.5)
                                                .color(tokens.accent),
                                        );
                                    });
                                });
                        },
                    );

                    // Right zone: Smart Filter + Depth + Age Heatmap + RAM Diff Snapshot + Free Space
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        if !self.search_query.is_empty()
                            && vector_icon_button(ui, VectorIcon::Close, false, true, tokens)
                                .on_hover_text("Очистить фильтр")
                                .clicked()
                        {
                            self.search_query.clear();
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut self.search_query)
                                .desired_width(search_w)
                                .hint_text("Фильтр / >500MB..."),
                        )
                        .on_hover_text(
                            "Умный фильтр (можно комбинировать через пробел):\n  *.iso — по расширению\n  >500MB, <10KB — по размеру\n  age<7d, age>1y — по возрасту файла\n  -Windows — исключить из результатов\nПример: >100MB age<30d -Windows",
                        );

                        if self.view_mode == ViewMode::Treemap {
                            ui.separator();
                            for d in [3u8, 2, 1] {
                                let active = self.treemap_depth == d;
                                if depth_pill_button(ui, &format!("{d}x"), active, tokens)
                                    .on_hover_text(format!("Глубина вложенности плиток: {d}"))
                                    .clicked()
                                {
                                    self.treemap_depth = d;
                                    self.treemap_cache.invalidate();
                                }
                            }
                            if !compact_nav {
                                ui.label(
                                    egui::RichText::new("Глубина:")
                                        .size(11.0)
                                        .color(tokens.text_muted),
                                );
                            }
                        }

                        // ColorMode: File Age Heatmap toggle (`Типы` <-> `Возраст`)
                        ui.separator();
                        let age_active = self.color_mode == ColorMode::Age;
                        if icon_label_button(
                            ui,
                            VectorIcon::Clock,
                            if compact_nav { None } else { Some("Возраст") },
                            if age_active {
                                PillTone::Active
                            } else {
                                PillTone::Normal
                            },
                            tokens,
                        )
                        .on_hover_text(
                            "Тепловая карта возраста файлов (Типы ↔ Возраст)\nКрасный — свежие (<7 дн.), янтарь (<30 дн.), бирюза (<6 мес.), синий (>1 года)",
                        )
                        .clicked()
                        {
                            self.color_mode = if age_active {
                                ColorMode::Category
                            } else {
                                ColorMode::Age
                            };
                        }

                        // RAM-Only Before/After Snapshot Diff (`Снимок` / `Δ +XX ГБ`)
                        if !self.is_live_preview {
                            if has_matching_diff {
                                if vector_icon_button(ui, VectorIcon::Close, false, true, tokens)
                                    .on_hover_text("Удалить снимок «Было / Стало» из RAM")
                                    .clicked()
                                {
                                    do_clear_snapshot = true;
                                }
                                let diff_active = self.color_mode == ColorMode::Diff;
                                let (delta_val, entries_cnt, base_root_sz, snap_metric_lbl) =
                                    active_diff_info.unwrap_or((0, 0, 0, ""));
                                let diff_label = if delta_val != 0 {
                                    format_delta_bytes(delta_val)
                                } else {
                                    "Снимок ✓".to_owned()
                                };
                                let diff_tone = if diff_active {
                                    PillTone::Active
                                } else if delta_val > 0 {
                                    PillTone::WarningOutline
                                } else {
                                    PillTone::Normal
                                };
                                if icon_label_button(
                                    ui,
                                    VectorIcon::Compare,
                                    Some(&diff_label),
                                    diff_tone,
                                    tokens,
                                )
                                .on_hover_text(format!(
                                    "Сравнение «Было / Стало» (только RAM, {} объектов, 0 байт на диске)\nСнимок ({snap_metric_lbl}): {} • Текущая дельта: {}\nКлик — включить/выключить режим подсветки изменений.\nПосле очистки или установки программ нажмите F5 или ПКМ → «Пересканировать папку».",
                                    format_count(entries_cnt as u64),
                                    format_bytes(base_root_sz),
                                    format_delta_bytes(delta_val),
                                ))
                                .clicked()
                                {
                                    self.color_mode = if diff_active {
                                        ColorMode::Category
                                    } else {
                                        ColorMode::Diff
                                    };
                                }
                            } else if icon_label_button(
                                ui,
                                VectorIcon::Pin,
                                if compact_nav { None } else { Some("Снимок") },
                                PillTone::Normal,
                                tokens,
                            )
                            .on_hover_text(
                                "Зафиксировать снимок «Было / Стало» в оперативной памяти (0 байт на диске)\nЗатем нажмите F5 или ПКМ → «Пересканировать папку», чтобы увидеть, что выросло или уменьшилось.",
                            )
                            .clicked()
                            {
                                do_capture_snapshot = true;
                            }
                        }

                        if can_show_free_toggle {
                            ui.separator();
                            let active = self.show_free_space;
                            let btn = egui::Button::new(
                                egui::RichText::new("Свободно")
                                    .size(11.5)
                                    .color(if active {
                                        tokens.success
                                    } else {
                                        tokens.text_muted
                                    }),
                            )
                            .fill(if active {
                                Color32::from_rgba_unmultiplied(56, 201, 134, 28)
                            } else {
                                tokens.bg_elevated
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if active { tokens.success } else { tokens.border },
                            ))
                            .min_size(Vec2::new(0.0, BAR_BTN_H));
                            if ui
                                .add(btn)
                                .on_hover_text("Показать / скрыть блоки «Свободное место» и «Система / Недоступно» на карте диска")
                                .clicked()
                            {
                                self.show_free_space = !self.show_free_space;
                                self.treemap_cache.invalidate();
                                self.sunburst_cache.invalidate();
                            }
                        }
                    });
                });
            });

        if do_capture_snapshot {
            if let Some(ref tree) = self.tree {
                let snap = DiffSnapshot::capture(tree, self.size_metric);
                let cnt = snap.entry_count();
                self.diff_snapshot = Some(snap);
                self.notify(
                    format!(
                        "Снимок зафиксирован в RAM ({} объектов, 0 Б на диске). Нажмите F5 или ПКМ → Пересканировать папку",
                        format_count(cnt as u64)
                    ),
                    false,
                );
            }
        } else if do_clear_snapshot {
            self.diff_snapshot = None;
            if self.color_mode == ColorMode::Diff {
                self.color_mode = ColorMode::Category;
            }
            self.notify("Снимок «Было / Стало» удалён из RAM", false);
        }

        if do_back {
            self.go_back();
        } else if do_fwd {
            self.go_forward();
        } else if do_up {
            self.go_up();
        } else if let Some(target) = nav_target {
            self.navigate_to(target, None, true);
        }
    }

    fn show_welcome_launchpad(&mut self, ui: &mut egui::Ui, tokens: &ThemeTokens) {
        let mut launch_target: Option<ScanTarget> = None;
        let mut open_remote = false;
        let mut pick_folder = false;
        let mut refresh_drives = false;

        egui::ScrollArea::vertical().show(ui, |ui| {
            let max_w = 880.0f32.min(ui.available_width() - 32.0);
            let pad_x = ((ui.available_width() - max_w) * 0.5).max(12.0);

            ui.add_space(28.0);
            ui.horizontal(|ui| {
                ui.add_space(pad_x);
                ui.allocate_ui_with_layout(
                    Vec2::new(max_w, 0.0),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        // Hero title
                        ui.label(
                            egui::RichText::new("Анализатор дискового пространства нового поколения")
                                .strong()
                                .size(22.0)
                                .color(tokens.text_primary),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "Мгновенное чтение NTFS $MFT, параллельное сканирование папок и анализ удалённых ПК внутри Windows-домена.",
                            )
                            .size(13.0)
                            .color(tokens.text_secondary),
                        );
                        ui.add_space(20.0);

                        // Local Drives section header
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Локальные накопители")
                                    .strong()
                                    .size(14.0)
                                    .color(tokens.text_primary),
                            );
                            if icon_label_button(
                                ui,
                                VectorIcon::Refresh,
                                Some("Обновить диски"),
                                PillTone::Normal,
                                tokens,
                            )
                            .clicked()
                            {
                                refresh_drives = true;
                            }
                        });
                        ui.add_space(8.0);

                        // Drive cards grid
                        let drives_clone = self.drives.clone();
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                            for drv in &drives_clone {
                                let card_w = ((max_w - 24.0) / 2.0).clamp(260.0, 420.0);
                                let (rect, resp) = ui.allocate_exact_size(
                                    Vec2::new(card_w, 108.0),
                                    egui::Sense::click(),
                                );
                                let p = ui.painter_at(rect);
                                let bg = if resp.hovered() {
                                    tokens.bg_hover
                                } else {
                                    tokens.bg_card
                                };
                                let border = if resp.hovered() {
                                    tokens.accent
                                } else {
                                    tokens.border
                                };
                                p.rect_filled(rect, CornerRadius::same(10), bg);
                                p.rect_stroke(
                                    rect,
                                    CornerRadius::same(10),
                                    Stroke::new(if resp.hovered() { 1.5_f32 } else { 1.0_f32 }, border),
                                    StrokeKind::Inside,
                                );

                                // Drive letter badge
                                let badge_rect = Rect::from_min_size(
                                    Pos2::new(rect.min.x + 14.0, rect.min.y + 14.0),
                                    Vec2::new(42.0, 42.0),
                                );
                                p.rect_filled(badge_rect, CornerRadius::same(8), tokens.accent_soft);
                                p.text(
                                    badge_rect.center(),
                                    Align2::CENTER_CENTER,
                                    format!("{}:", drv.letter),
                                    FontId::monospace(18.0),
                                    tokens.accent,
                                );

                                let title = if drv.label.is_empty() {
                                    format!("Локальный диск ({}:)", drv.letter)
                                } else {
                                    format!("{} ({}:)", drv.label, drv.letter)
                                };
                                p.text(
                                    Pos2::new(rect.min.x + 68.0, rect.min.y + 24.0),
                                    Align2::LEFT_CENTER,
                                    title,
                                    FontId::proportional(14.5),
                                    tokens.text_primary,
                                );

                                let fs_badge = if drv.is_ntfs() && self.is_admin {
                                    format!("{} • MFT Turbo", drv.filesystem)
                                } else if !drv.filesystem.is_empty() {
                                    format!("{} • {}", drv.filesystem, drv.kind.label())
                                } else {
                                    drv.kind.label().to_owned()
                                };
                                p.text(
                                    Pos2::new(rect.min.x + 68.0, rect.min.y + 44.0),
                                    Align2::LEFT_CENTER,
                                    fs_badge,
                                    FontId::proportional(11.5),
                                    if drv.is_ntfs() && self.is_admin {
                                        tokens.success
                                    } else {
                                        tokens.text_muted
                                    },
                                );

                                // Capacity bar
                                let bar_rect = Rect::from_min_max(
                                    Pos2::new(rect.min.x + 14.0, rect.min.y + 68.0),
                                    Pos2::new(rect.max.x - 14.0, rect.min.y + 76.0),
                                );
                                p.rect_filled(bar_rect, CornerRadius::same(4), tokens.bg_app);
                                let ratio = drv.used_ratio().clamp(0.0, 1.0);
                                let bar_col = if ratio > 0.90 {
                                    tokens.danger
                                } else if ratio > 0.78 {
                                    tokens.warning
                                } else {
                                    tokens.accent
                                };
                                if ratio > 0.0 {
                                    p.rect_filled(
                                        Rect::from_min_max(
                                            bar_rect.min,
                                            Pos2::new(
                                                bar_rect.min.x + bar_rect.width() * ratio,
                                                bar_rect.max.y,
                                            ),
                                        ),
                                        CornerRadius::same(4),
                                        bar_col,
                                    );
                                }

                                p.text(
                                    Pos2::new(rect.min.x + 14.0, rect.max.y - 16.0),
                                    Align2::LEFT_CENTER,
                                    format!(
                                        "Занято {} из {} ({:.0}%)",
                                        format_bytes(drv.used_bytes()),
                                        format_bytes(drv.total_bytes),
                                        ratio * 100.0
                                    ),
                                    FontId::proportional(11.5),
                                    tokens.text_secondary,
                                );
                                p.text(
                                    Pos2::new(rect.max.x - 14.0, rect.max.y - 16.0),
                                    Align2::RIGHT_CENTER,
                                    format!("Свободно {}", format_bytes(drv.free_bytes)),
                                    FontId::proportional(11.5),
                                    tokens.text_muted,
                                );

                                if resp.clicked() {
                                    launch_target = Some(ScanTarget::LocalDrive(drv.letter));
                                }
                            }
                        });

                        ui.add_space(22.0);
                        ui.label(
                            egui::RichText::new("Сеть домена и произвольные папки")
                                .strong()
                                .size(14.0)
                                .color(tokens.text_primary),
                        );
                        ui.add_space(8.0);

                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(12.0, 12.0);
                            let card_w = ((max_w - 24.0) / 2.0).clamp(260.0, 420.0);

                            // Remote Domain PC card with matching 42x42 vector icon badge
                            let (r_rect, r_resp) = ui.allocate_exact_size(
                                Vec2::new(card_w, 96.0),
                                egui::Sense::click(),
                            );
                            let p = ui.painter_at(r_rect);
                            p.rect_filled(
                                r_rect,
                                CornerRadius::same(10),
                                if r_resp.hovered() { tokens.bg_hover } else { tokens.bg_card },
                            );
                            p.rect_stroke(
                                r_rect,
                                CornerRadius::same(10),
                                Stroke::new(
                                    if r_resp.hovered() { 1.5_f32 } else { 1.0_f32 },
                                    if r_resp.hovered() { tokens.accent } else { tokens.border },
                                ),
                                StrokeKind::Inside,
                            );
                            let r_badge = Rect::from_min_size(
                                Pos2::new(r_rect.min.x + 14.0, r_rect.min.y + 14.0),
                                Vec2::new(42.0, 42.0),
                            );
                            p.rect_filled(r_badge, CornerRadius::same(8), tokens.accent_soft);
                            draw_vector_icon(
                                &p,
                                r_badge.center(),
                                VectorIcon::Network,
                                tokens.accent,
                                tokens.accent_soft,
                                1.5,
                            );
                            p.text(
                                Pos2::new(r_rect.min.x + 68.0, r_rect.min.y + 25.0),
                                Align2::LEFT_CENTER,
                                "Удалённый компьютер в домене",
                                FontId::proportional(14.2),
                                tokens.text_primary,
                            );
                            p.text(
                                Pos2::new(r_rect.min.x + 68.0, r_rect.min.y + 46.0),
                                Align2::LEFT_CENTER,
                                r"Анализ \\COMPUTER\C$, поиск шар и обзор ПК",
                                FontId::proportional(11.3),
                                tokens.text_secondary,
                            );
                            p.text(
                                Pos2::new(r_rect.min.x + 16.0, r_rect.max.y - 17.0),
                                Align2::LEFT_CENTER,
                                "Оптимальный SMB-режим (авто), Kerberos SSO и поиск шар →",
                                FontId::proportional(11.0),
                                tokens.accent,
                            );
                            if r_resp.clicked() {
                                open_remote = true;
                            }

                            // Pick Folder card with matching 42x42 vector icon badge
                            let (f_rect, f_resp) = ui.allocate_exact_size(
                                Vec2::new(card_w, 96.0),
                                egui::Sense::click(),
                            );
                            let pf = ui.painter_at(f_rect);
                            pf.rect_filled(
                                f_rect,
                                CornerRadius::same(10),
                                if f_resp.hovered() { tokens.bg_hover } else { tokens.bg_card },
                            );
                            pf.rect_stroke(
                                f_rect,
                                CornerRadius::same(10),
                                Stroke::new(
                                    if f_resp.hovered() { 1.5_f32 } else { 1.0_f32 },
                                    if f_resp.hovered() { tokens.accent } else { tokens.border },
                                ),
                                StrokeKind::Inside,
                            );
                            let f_badge = Rect::from_min_size(
                                Pos2::new(f_rect.min.x + 14.0, f_rect.min.y + 14.0),
                                Vec2::new(42.0, 42.0),
                            );
                            pf.rect_filled(f_badge, CornerRadius::same(8), tokens.accent_soft);
                            draw_vector_icon(
                                &pf,
                                f_badge.center(),
                                VectorIcon::Folder,
                                tokens.accent,
                                tokens.accent_soft,
                                1.5,
                            );
                            pf.text(
                                Pos2::new(f_rect.min.x + 68.0, f_rect.min.y + 25.0),
                                Align2::LEFT_CENTER,
                                "Выбрать конкретную папку",
                                FontId::proportional(14.2),
                                tokens.text_primary,
                            );
                            pf.text(
                                Pos2::new(f_rect.min.x + 68.0, f_rect.min.y + 46.0),
                                Align2::LEFT_CENTER,
                                "Быстрый многопоточный разбор каталога",
                                FontId::proportional(11.3),
                                tokens.text_secondary,
                            );
                            pf.text(
                                Pos2::new(f_rect.min.x + 16.0, f_rect.max.y - 17.0),
                                Align2::LEFT_CENTER,
                                "Открыть диалог выбора папки →",
                                FontId::proportional(11.0),
                                tokens.accent,
                            );
                            if f_resp.clicked() {
                                pick_folder = true;
                            }
                        });
                    },
                );
            });
        });

        if refresh_drives {
            self.drives = enumerate_local_drives();
        }
        if open_remote {
            self.remote_dialog.open = true;
        }
        if pick_folder {
            if let Some(folder) = pick_folder_dialog() {
                self.start_scan(ScanTarget::LocalFolder(folder));
            }
        }
        if let Some(target) = launch_target {
            self.start_scan(target);
        }
    }

    fn show_footer(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) {
        let mut reset_zoom = false;
        egui::TopBottomPanel::bottom("diskpulse_footer")
            .frame(
                egui::Frame::new()
                    .fill(tokens.bg_panel)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .stroke(Stroke::new(1.0_f32, tokens.border)),
            )
            .show(ctx, |ui| {
                // Interactive single-row breakdown strip matching active ColorMode (0 extra vertical height!)
                if let Some(ref tree) = self.tree {
                    let matching_diff = self
                        .diff_snapshot
                        .as_ref()
                        .filter(|s| s.matches_root(&tree.root_path));
                    match self.color_mode {
                        ColorMode::Age => show_age_legend_strip(ui, self.today_days, tokens),
                        ColorMode::Diff => {
                            if let Some(snap) = matching_diff {
                                show_diff_legend_strip(
                                    ui,
                                    tree,
                                    self.current_root,
                                    snap,
                                    tokens,
                                );
                            } else {
                                show_category_strip(
                                    ui,
                                    tree,
                                    self.size_metric,
                                    &mut self.filter_category,
                                    tokens,
                                );
                            }
                        }
                        ColorMode::Category => {
                            show_category_strip(
                                ui,
                                tree,
                                self.size_metric,
                                &mut self.filter_category,
                                tokens,
                            );
                        }
                    }
                    ui.add_space(4.0);
                }

                // Non-overlapping telemetry footer with strictly clipped left scroll + fixed right RAM/Zoom badges
                let zoomed = (self.ui_zoom - 1.0).abs() > 0.01;
                let total_w = ui.available_width();
                let left_w = (total_w - if zoomed { 148.0 } else { 96.0 }).max(160.0);
                ui.horizontal(|ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt("footer_telemetry_scroll")
                        .max_width(left_w)
                        .scroll_bar_visibility(
                            egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                        )
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if let Some(ref tree) = self.tree {
                                    let root = &tree.nodes[0];
                                    let total_sz = root.metric_size(self.size_metric);
                                    let engine_col = if tree.fallback_note.is_some() && self.is_admin {
                                        tokens.warning
                                    } else {
                                        tokens.accent
                                    };
                                    let engine_resp = ui.label(
                                        egui::RichText::new(&tree.engine_name)
                                            .size(11.0)
                                            .strong()
                                            .color(engine_col),
                                    );
                                    if let Some(ref note) = tree.fallback_note {
                                        engine_resp.on_hover_text(note);
                                    }
                                    ui.separator();
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{:.2} с",
                                            tree.scan_duration_secs
                                        ))
                                        .size(11.0)
                                        .color(tokens.text_secondary),
                                    );
                                    ui.separator();
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} файлов • {} папок",
                                            format_count(root.file_count as u64),
                                            format_count(root.dir_count as u64),
                                        ))
                                        .size(11.0)
                                        .color(tokens.text_secondary),
                                    );
                                    ui.separator();
                                    if let (Some(vol_total), Some(vol_free)) =
                                        (tree.volume_total_bytes, tree.volume_free_bytes)
                                    {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "Найдено {} • Свободно {} из {}",
                                                format_bytes(total_sz),
                                                format_bytes(vol_free),
                                                format_bytes(vol_total),
                                            ))
                                            .size(11.0)
                                            .color(tokens.text_secondary),
                                        );
                                    } else {
                                        ui.label(
                                            egui::RichText::new(format!("Всего: {}", format_bytes(total_sz)))
                                                .size(11.0)
                                                .color(tokens.text_secondary),
                                        );
                                    }

                                    if tree.skipped_fast_count > 0 {
                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "Пропущено кэшей: {}",
                                                tree.skipped_fast_count
                                            ))
                                            .size(11.0)
                                            .color(tokens.accent),
                                        )
                                        .on_hover_text(
                                            "Включён режим «Быстрый обзор»: системные и мелкие кэш-папки (WinSxS, DriverStore, node_modules, кэши браузеров) пропущены для максимальной скорости по сети.",
                                        );
                                    }

                                    if tree.access_denied_count > 0 {
                                        ui.separator();
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "Нет доступа: {}",
                                                tree.access_denied_count
                                            ))
                                            .size(11.0)
                                            .color(tokens.warning),
                                        )
                                        .on_hover_text(
                                            "Часть системных папок защищена правами доступа. Нажмите 'MFT (Админ)' для полного анализа.",
                                        );
                                    }
                                } else {
                                    ui.label(
                                        egui::RichText::new("Выберите диск, папку или удалённый ПК в домене для начала анализа")
                                            .size(11.0)
                                            .color(tokens.text_muted),
                                    );
                                }
                            });
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tree_ram = self
                            .tree
                            .as_ref()
                            .map(|t| t.memory_usage_bytes() as u64)
                            .unwrap_or(0);
                        ui.label(
                            egui::RichText::new(format!(
                                "RAM: {}",
                                format_bytes_short(self.process_ram_bytes)
                            ))
                            .monospace()
                            .size(11.0)
                            .color(tokens.text_muted),
                        )
                        .on_hover_text(format!(
                            "Рабочий набор процесса: {}\nПамять дерева файлов (Arena): {}",
                            format_bytes(self.process_ram_bytes),
                            format_bytes(tree_ram),
                        ));

                        if zoomed {
                            if ui
                                .small_button(
                                    egui::RichText::new(format!("{:.0}%", self.ui_zoom * 100.0))
                                        .monospace()
                                        .size(10.5)
                                        .color(tokens.accent),
                                )
                                .on_hover_text("Масштаб интерфейса (Ctrl+ / Ctrl- / Ctrl+0) — клик сбрасывает на 100%")
                                .clicked()
                            {
                                reset_zoom = true;
                            }
                        }
                    });
                });
            });
        if reset_zoom {
            self.ui_zoom = 1.0;
            ctx.set_zoom_factor(1.0);
            self.hover_tracker = HoverTracker::default();
            self.treemap_cache.invalidate();
            self.sunburst_cache.invalidate();
        }
    }

    fn show_delete_modal(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) {
        let Some(nid) = self.pending_delete_node else {
            return;
        };
        let Some(ref tree) = self.tree else {
            self.pending_delete_node = None;
            return;
        };
        if (nid as usize) >= tree.nodes.len() {
            self.pending_delete_node = None;
            return;
        }
        let path = tree.full_path(nid);
        let remote = is_remote_path(&path);
        let node = tree.nodes[nid as usize];
        let mut confirm = false;
        let mut close = false;

        let win_title = if remote {
            "Безвозвратное удаление по сети (SMB)"
        } else {
            "Подтверждение удаления в корзину"
        };

        egui::Window::new(win_title)
            .collapsible(false)
            .resizable(false)
            .auto_sized()
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .max_width(500.0)
            .show(ctx, |ui| {
                ui.set_min_width(450.0);
                ui.set_max_width(480.0);
                if remote {
                    let banner_fill = Color32::from_rgba_unmultiplied(236, 98, 118, 28);
                    egui::Frame::new()
                        .fill(banner_fill)
                        .stroke(Stroke::new(1.2_f32, tokens.danger))
                        .corner_radius(CornerRadius::same(8))
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (ic_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(20.0), egui::Sense::hover());
                                draw_vector_icon(
                                    &ui.painter_at(ic_rect),
                                    ic_rect.center(),
                                    VectorIcon::Warning,
                                    tokens.danger,
                                    banner_fill,
                                    1.25,
                                );
                                ui.vertical(|ui| {
                                    ui.label(
                                        egui::RichText::new("Сетевой путь (SMB): Корзина Windows недоступна!")
                                            .strong()
                                            .size(12.5)
                                            .color(tokens.danger),
                                    );
                                    ui.label(
                                        egui::RichText::new(
                                            "Объект будет удалён с удалённого компьютера НАВСЕГДА без возможности восстановления.",
                                        )
                                        .size(11.5)
                                        .color(tokens.text_primary),
                                    );
                                });
                            });
                        });
                    ui.add_space(10.0);
                } else {
                    ui.label(
                        egui::RichText::new("Переместить выбранный объект в Корзину Windows?")
                            .strong()
                            .size(13.5),
                    );
                    ui.add_space(6.0);
                }

                egui::Frame::new()
                    .fill(tokens.bg_app)
                    .stroke(Stroke::new(1.0_f32, tokens.border))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(8.0)
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&path)
                                    .monospace()
                                    .size(11.5)
                                    .color(if remote { tokens.danger } else { tokens.accent }),
                            )
                            .wrap(),
                        );
                    });

                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new(format!(
                        "Освободит: {} ({})",
                        format_bytes(node.size),
                        if node.is_dir() {
                            format!("{} файлов", format_count(node.file_count as u64))
                        } else {
                            "файл".to_owned()
                        }
                    ))
                    .size(12.0)
                    .color(tokens.text_secondary),
                );

                ui.add_space(14.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), BAR_BTN_H),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let (btn_icon, btn_text) = if remote {
                            (VectorIcon::Warning, "Удалить навсегда")
                        } else {
                            (VectorIcon::Trash, "В корзину")
                        };
                        if icon_label_button(ui, btn_icon, Some(btn_text), PillTone::DangerFilled, tokens)
                            .clicked()
                        {
                            confirm = true;
                            close = true;
                        }
                        if ui
                            .add(egui::Button::new("Отмена").min_size(Vec2::new(82.0, BAR_BTN_H)))
                            .clicked()
                        {
                            close = true;
                        }
                    },
                );
            });

        if close {
            self.pending_delete_node = None;
        }
        if confirm {
            self.confirm_delete_node(nid);
        }
    }

    fn paint_toast(&mut self, ctx: &egui::Context, tokens: &ThemeTokens) {
        let Some(ref toast) = self.toast else {
            return;
        };
        if Instant::now() >= toast.expires_at {
            self.toast = None;
            return;
        }
        let rem = toast.expires_at.saturating_duration_since(Instant::now()).as_secs_f32();
        let alpha = (rem.min(0.4) / 0.4).clamp(0.0, 1.0);
        let screen = ctx.screen_rect();
        let w = 380.0f32.min(screen.width() - 32.0);
        // Anchored cleanly below topbar + optional scan bar + navbar so it NEVER overlaps controls or footer!
        let top_y = match (
            self.active_scan.is_some() || self.active_subtree_scan.is_some(),
            self.tree.is_some(),
        ) {
            (true, true) => 138.0,
            (true, false) => 96.0,
            (false, true) => 94.0,
            (false, false) => 54.0,
        };
        let rect = Rect::from_min_size(
            Pos2::new(screen.max.x - w - 16.0, screen.min.y + top_y),
            Vec2::new(w, 36.0),
        );
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("diskpulse_toast"),
        ));
        let accent = if toast.is_error {
            tokens.danger
        } else {
            tokens.success
        };
        painter.rect_filled(
            rect,
            CornerRadius::same(8),
            Color32::from_rgba_unmultiplied(
                tokens.bg_card.r(),
                tokens.bg_card.g(),
                tokens.bg_card.b(),
                (245.0 * alpha) as u8,
            ),
        );
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(
                1.2_f32,
                Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), (240.0 * alpha) as u8),
            ),
            StrokeKind::Inside,
        );
        painter.text(
            Pos2::new(rect.min.x + 12.0, rect.center().y),
            Align2::LEFT_CENTER,
            treemap_view::elide_text(&toast.message, w - 24.0, 12.0),
            FontId::proportional(12.0),
            Color32::from_rgba_unmultiplied(
                tokens.text_primary.r(),
                tokens.text_primary.g(),
                tokens.text_primary.b(),
                (255.0 * alpha) as u8,
            ),
        );
        ctx.request_repaint_after(Duration::from_millis(50));
    }
}

impl eframe::App for DiskPulseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let tokens = ThemeTokens::from_mode(self.theme_mode);
        if self.theme_dirty {
            fonts::apply_theme(ctx, &tokens);
            self.theme_dirty = false;
        }

        // Refresh process RAM telemetry periodically (low overhead: once every 1.5s)
        if self.last_mem_poll.elapsed() >= Duration::from_millis(1500) {
            self.process_ram_bytes = current_process_memory_bytes();
            self.last_mem_poll = Instant::now();
        }

        // Poll background scan status AND stream live growing treemap snapshots!
        if let Some(ref scan) = self.active_scan {
            if let Some(status) = scan.poll() {
                self.active_scan = None;
                self.is_live_preview = false;
                self.live_morph.reset();
                match status {
                    ScanStatus::Finished(new_tree) => {
                        // Preserve user's drilled-down location seamlessly from live preview into final tree!
                        let prev_chain = self
                            .tree
                            .as_ref()
                            .map(|t| t.name_chain(self.current_root))
                            .unwrap_or_default();

                        let dur = new_tree.scan_duration_secs;
                        let files = new_tree.nodes[0].file_count;
                        let engine = new_tree.engine_name.clone();

                        // For Win32 Parallel, `live_focus_source` is the EXACT node index in `new_tree`!
                        let restored_root = if self.live_focus_source != 0
                            && (self.live_focus_source as usize) < new_tree.nodes.len()
                            && new_tree.nodes[self.live_focus_source as usize].is_dir()
                            && prev_chain
                                .last()
                                .map(|nm| {
                                    new_tree
                                        .node_name(self.live_focus_source)
                                        .eq_ignore_ascii_case(nm)
                                })
                                .unwrap_or(true)
                        {
                            self.live_focus_source
                        } else {
                            new_tree.find_node_by_chain(&prev_chain)
                        };

                        let restored_back: Vec<u32> = self
                            .live_back_sources
                            .iter()
                            .copied()
                            .filter(|&id| {
                                (id as usize) < new_tree.nodes.len()
                                    && new_tree.nodes[id as usize].is_dir()
                                    && id != restored_root
                            })
                            .collect();
                        let restored_fwd: Vec<u32> = self
                            .live_forward_sources
                            .iter()
                            .copied()
                            .filter(|&id| {
                                (id as usize) < new_tree.nodes.len()
                                    && new_tree.nodes[id as usize].is_dir()
                                    && id != restored_root
                            })
                            .collect();

                        self.live_snap_to_source = Vec::new();
                        self.live_focus_source = 0;
                        self.live_back_sources.clear();
                        self.live_forward_sources.clear();
                        self.live_expanded_sources.clear();

                        self.tree = Some(new_tree);
                        self.today_days = today_epoch_days();
                        self.tree_generation += 1;
                        self.top_scope_cache_key = None;
                        if self.color_mode == ColorMode::Diff {
                            let matches = self
                                .diff_snapshot
                                .as_ref()
                                .zip(self.tree.as_ref())
                                .map(|(s, t)| s.matches_root(&t.root_path))
                                .unwrap_or(false);
                            if !matches {
                                self.color_mode = ColorMode::Category;
                            }
                        }
                        self.current_root = restored_root;
                        self.back_stack = restored_back;
                        self.forward_stack = restored_fwd;
                        self.selected_node = None;
                        self.hovered_node = None;
                        self.context_menu = None;
                        self.expanded_tree_nodes.clear();
                        self.treemap_cache.invalidate();
                        self.sunburst_cache.invalidate();
                        self.notify(
                            format!(
                                "Готово за {dur:.2} с ({} файлов • {engine})",
                                format_count(files as u64)
                            ),
                            false,
                        );
                    }
                    ScanStatus::Failed(err) => {
                        self.tree = None;
                        self.live_snap_to_source = Vec::new();
                        self.live_focus_source = 0;
                        self.live_back_sources.clear();
                        self.live_forward_sources.clear();
                        self.live_expanded_sources.clear();
                        self.top_scope_cache_key = None;
                        self.top_scope_files.clear();
                        self.top_scope_files.shrink_to_fit();
                        self.top_scope_exts.clear();
                        self.top_scope_exts.shrink_to_fit();
                        self.treemap_cache.clear();
                        self.sunburst_cache.clear();
                        self.context_menu = None;
                        self.notify(err, true);
                    }
                    ScanStatus::Stopped(Some(partial_tree)) => {
                        // Full finalized partial DiskTree collected up to Stop!
                        let prev_chain = self
                            .tree
                            .as_ref()
                            .map(|t| t.name_chain(self.current_root))
                            .unwrap_or_default();

                        let dur = partial_tree.scan_duration_secs;
                        let files = partial_tree.nodes[0].file_count;

                        let restored_root = if self.live_focus_source != 0
                            && (self.live_focus_source as usize) < partial_tree.nodes.len()
                            && partial_tree.nodes[self.live_focus_source as usize].is_dir()
                            && prev_chain
                                .last()
                                .map(|nm| {
                                    partial_tree
                                        .node_name(self.live_focus_source)
                                        .eq_ignore_ascii_case(nm)
                                })
                                .unwrap_or(true)
                        {
                            self.live_focus_source
                        } else {
                            partial_tree.find_node_by_chain(&prev_chain)
                        };

                        let restored_back: Vec<u32> = self
                            .live_back_sources
                            .iter()
                            .copied()
                            .filter(|&id| {
                                (id as usize) < partial_tree.nodes.len()
                                    && partial_tree.nodes[id as usize].is_dir()
                                    && id != restored_root
                            })
                            .collect();
                        let restored_fwd: Vec<u32> = self
                            .live_forward_sources
                            .iter()
                            .copied()
                            .filter(|&id| {
                                (id as usize) < partial_tree.nodes.len()
                                    && partial_tree.nodes[id as usize].is_dir()
                                    && id != restored_root
                            })
                            .collect();

                        self.live_snap_to_source = Vec::new();
                        self.live_focus_source = 0;
                        self.live_back_sources.clear();
                        self.live_forward_sources.clear();
                        self.live_expanded_sources.clear();

                        self.tree = Some(partial_tree);
                        self.tree_generation += 1;
                        self.current_root = restored_root;
                        self.back_stack = restored_back;
                        self.forward_stack = restored_fwd;
                        self.selected_node = None;
                        self.hovered_node = None;
                        self.context_menu = None;
                        self.expanded_tree_nodes.clear();
                        self.treemap_cache.invalidate();
                        self.sunburst_cache.invalidate();
                        self.notify(
                            format!(
                                "Остановлено — сохранено {} файлов ({dur:.1} с)",
                                format_count(files as u64)
                            ),
                            false,
                        );
                    }
                    ScanStatus::Stopped(None) => {
                        // Remap live history into static snapshot IDs so Back/Forward keep working
                        let mut source_to_snap = rustc_hash::FxHashMap::default();
                        for (snap_id, &src_id) in self.live_snap_to_source.iter().enumerate() {
                            source_to_snap.insert(src_id, snap_id as u32);
                        }
                        self.back_stack = self
                            .live_back_sources
                            .iter()
                            .filter_map(|s| source_to_snap.get(s).copied())
                            .filter(|&id| id != self.current_root)
                            .collect();
                        self.forward_stack = self
                            .live_forward_sources
                            .iter()
                            .filter_map(|s| source_to_snap.get(s).copied())
                            .filter(|&id| id != self.current_root)
                            .collect();
                        if let Some(ref mut tree) = self.tree {
                            tree.engine_name = tree
                                .engine_name
                                .replace("(в реальном времени)", "(остановлено)");
                        }
                        self.live_snap_to_source.clear();
                        self.live_focus_source = 0;
                        self.live_back_sources.clear();
                        self.live_forward_sources.clear();
                        self.live_expanded_sources.clear();
                        self.context_menu = None;
                        self.treemap_cache.invalidate();
                        self.sunburst_cache.invalidate();
                        self.notify("Сканирование остановлено (показаны собранные данные)", false);
                    }
                }
            } else {
                // Stream focused live snapshot centered on whichever folder the user is browsing!
                if let Some((snap, _gen)) = scan.progress.poll_live_snapshot(
                    self.live_focus_source,
                    &self.live_expanded_sources,
                    self.size_metric,
                ) {
                    self.apply_live_snapshot(snap);
                }
                ctx.request_repaint_after(Duration::from_millis(33));
            }
        }

        // Poll targeted single-folder background refresh (if active)
        if let Some(ref sub) = self.active_subtree_scan {
            if let Some(res) = sub.poll() {
                let target_nid = sub.target_node_id;
                self.active_subtree_scan = None;
                match res {
                    Ok(sub_tree) => {
                        let dur = sub_tree.scan_duration_secs;
                        let files = sub_tree.nodes[0].file_count;
                        if let Some(ref mut tree) = self.tree {
                            let remap = tree.replace_subtree(target_nid, &sub_tree, self.size_metric);
                            if let Some(ref map) = remap {
                                let map_id = |id: u32| -> u32 {
                                    map.get(id as usize).copied().filter(|&v| v != NONE).unwrap_or(0)
                                };
                                self.current_root = map_id(self.current_root);
                                self.back_stack = self
                                    .back_stack
                                    .iter()
                                    .filter_map(|&id| map.get(id as usize).copied().filter(|&v| v != NONE))
                                    .collect();
                                self.forward_stack = self
                                    .forward_stack
                                    .iter()
                                    .filter_map(|&id| map.get(id as usize).copied().filter(|&v| v != NONE))
                                    .collect();
                                self.selected_node = self
                                    .selected_node
                                    .and_then(|id| map.get(id as usize).copied().filter(|&v| v != NONE));
                                self.hovered_node = None;
                                self.pending_delete_node = self
                                    .pending_delete_node
                                    .and_then(|id| map.get(id as usize).copied().filter(|&v| v != NONE));
                                self.expanded_tree_nodes = self
                                    .expanded_tree_nodes
                                    .iter()
                                    .filter_map(|&id| map.get(id as usize).copied().filter(|&v| v != NONE))
                                    .collect();
                            }
                            if tree.is_volume_root {
                                if let Some((vt, vf)) = get_disk_space(&tree.root_path) {
                                    tree.volume_total_bytes = Some(vt);
                                    tree.volume_free_bytes = Some(vf);
                                }
                            }
                            self.tree_generation += 1;
                            self.top_scope_cache_key = None;
                            self.treemap_cache.invalidate();
                            self.sunburst_cache.invalidate();
                            self.notify(
                                format!(
                                    "Папка обновлена за {dur:.2} с ({} файлов)",
                                    format_count(files as u64)
                                ),
                                false,
                            );
                        }
                    }
                    Err(e) => {
                        if e.contains("отменено") {
                            self.notify("Обновление папки отменено", false);
                        } else {
                            self.notify(e, true);
                        }
                    }
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }

        // Global UI Zoom shortcuts (`Ctrl+` / `Ctrl-` / `Ctrl+0`) for laptop HiDPI <-> 34" 21:9 ultrawide
        let zoom_delta = ctx.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            if !ctrl {
                return None;
            }
            if i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) {
                Some(0.1_f32)
            } else if i.key_pressed(egui::Key::Minus) {
                Some(-0.1_f32)
            } else if i.key_pressed(egui::Key::Num0) {
                Some(0.0_f32)
            } else {
                None
            }
        });
        if let Some(zd) = zoom_delta {
            let next_zoom = if zd == 0.0 {
                1.0
            } else {
                ((self.ui_zoom + zd) * 10.0).round() / 10.0
            }
            .clamp(0.8, 1.5);
            if (next_zoom - self.ui_zoom).abs() > 0.005 {
                self.ui_zoom = next_zoom;
                ctx.set_zoom_factor(self.ui_zoom);
                self.hover_tracker = HoverTracker::default();
                self.treemap_cache.invalidate();
                self.sunburst_cache.invalidate();
                self.notify(format!("Масштаб интерфейса: {:.0}%", self.ui_zoom * 100.0), false);
            }
        }

        // Keyboard & mouse navigation shortcuts (only when no text box owns keyboard focus)
        if !ctx.wants_keyboard_input() {
            let (back, fwd, up, rescan, esc) = ctx.input(|i| {
                let alt = i.modifiers.alt;
                (
                    (alt && i.key_pressed(egui::Key::ArrowLeft))
                        || i.pointer.button_clicked(egui::PointerButton::Extra1),
                    (alt && i.key_pressed(egui::Key::ArrowRight))
                        || i.pointer.button_clicked(egui::PointerButton::Extra2),
                    i.key_pressed(egui::Key::Backspace),
                    i.key_pressed(egui::Key::F5),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            if back {
                self.go_back();
            } else if fwd {
                self.go_forward();
            } else if up {
                self.go_up();
            } else if rescan && self.active_scan.is_none() {
                if let Some(t) = self.last_target.clone() {
                    self.start_scan(t);
                }
            } else if esc {
                if self.context_menu.is_some() {
                    self.context_menu = None;
                } else {
                    self.filter_category = None;
                    self.search_query.clear();
                    self.remote_dialog.open = false;
                    self.pending_delete_node = None;
                }
            }
        }

        // Docked non-overlapping panels: Topbar -> Optional Live Scan Bar -> Breadcrumbs -> Bottom Footer
        self.show_topbar(ctx, &tokens);
        self.show_scan_banner(ctx, &tokens);
        self.show_nav_bar(ctx, &tokens);
        self.show_footer(ctx, &tokens);

        // Left synchronized Tree Panel (collapsible)
        let mut collected_actions = Vec::new();
        let mut live_expanded_grew = false;
        if self.show_sidebar && self.tree.is_some() {
            let prev_exp_count = self.expanded_tree_nodes.len();
            let prev_exp_copy = if self.active_scan.is_some() {
                Some(self.expanded_tree_nodes.clone())
            } else {
                None
            };
            let tree_ref = self.tree.as_ref().unwrap();
            egui::SidePanel::left("diskpulse_tree_sidebar")
                .resizable(true)
                .default_width(290.0)
                .min_width(200.0)
                .max_width(480.0)
                .frame(
                    egui::Frame::new()
                        .fill(tokens.bg_panel)
                        .inner_margin(egui::Margin::symmetric(8, 8))
                        .stroke(Stroke::new(1.0_f32, tokens.border)),
                )
                .show(ctx, |ui| {
                    let acts = show_tree_panel(
                        ui,
                        tree_ref,
                        self.current_root,
                        self.size_metric,
                        &mut self.expanded_tree_nodes,
                        self.selected_node,
                        self.hovered_node,
                        &self.search_query,
                        self.color_mode,
                        self.today_days,
                        self.diff_snapshot.as_ref(),
                        &tokens,
                    );
                    collected_actions.extend(acts);
                });
            if let Some(prev) = prev_exp_copy {
                if prev != self.expanded_tree_nodes && !self.live_snap_to_source.is_empty() {
                    self.live_expanded_sources = self
                        .expanded_tree_nodes
                        .iter()
                        .filter_map(|&snap_id| self.live_snap_to_source.get(snap_id as usize).copied())
                        .collect();
                    if self.expanded_tree_nodes.len() > prev_exp_count {
                        live_expanded_grew = true;
                    }
                }
            }
        }

        // Prepare scoped Top Files / Extensions cache lazily before rendering CentralPanel
        self.ensure_scoped_top_cache();

        // Main Visualization Canvas
        let mut needs_motion_repaint = false;
        let was_context_menu_open = self.context_menu.is_some();
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(tokens.bg_app)
                    .inner_margin(egui::Margin::same(8)),
            )
            .show(ctx, |ui| {
                if self.tree.is_none() {
                    if let Some(ref scan) = self.active_scan {
                        // Clean centered first-100ms initializer (never overlaps Welcome cards!)
                        let phase = scan.progress.phase();
                        let rect = ui.available_rect_before_wrap();
                        let p = ui.painter_at(rect);
                        p.text(
                            Pos2::new(rect.center().x, rect.center().y - 10.0),
                            Align2::CENTER_CENTER,
                            &phase,
                            FontId::proportional(15.0),
                            tokens.text_primary,
                        );
                        p.text(
                            Pos2::new(rect.center().x, rect.center().y + 14.0),
                            Align2::CENTER_CENTER,
                            "Плитки появятся на полотне в реальном времени по мере обхода...",
                            FontId::proportional(12.0),
                            tokens.text_muted,
                        );
                    } else {
                        self.show_welcome_launchpad(ui, &tokens);
                    }
                } else {
                    let tree_ref = self.tree.as_ref().unwrap();
                    let stable_ids = if self.live_snap_to_source.is_empty() {
                        None
                    } else {
                        Some(self.live_snap_to_source.as_slice())
                    };
                    match self.view_mode {
                        ViewMode::Treemap => {
                            let params = TreemapViewParams {
                                tree: tree_ref,
                                current_root: self.current_root,
                                metric: self.size_metric,
                                max_depth: self.treemap_depth,
                                generation: self.tree_generation,
                                tokens: &tokens,
                                selected_node: self.selected_node,
                                external_hover: self.hovered_node,
                                filter_category: self.filter_category,
                                search_query: &self.search_query,
                                show_free_space: self.show_free_space,
                                is_live_scanning: self.is_live_preview,
                                suppress_tooltip: was_context_menu_open,
                                stable_ids,
                                color_mode: self.color_mode,
                                today_days: self.today_days,
                                diff_snapshot: self.diff_snapshot.as_ref(),
                            };
                            let (acts, animating) = show_treemap_canvas(
                                ui,
                                &mut self.treemap_cache,
                                &mut self.zoom_transition,
                                &mut self.hover_tracker,
                                &mut self.live_morph,
                                &params,
                            );
                            collected_actions.extend(acts);
                            needs_motion_repaint |= animating;
                        }
                        ViewMode::Sunburst => {
                            let params = SunburstViewParams {
                                tree: tree_ref,
                                current_root: self.current_root,
                                metric: self.size_metric,
                                generation: self.tree_generation,
                                tokens: &tokens,
                                selected_node: self.selected_node,
                                external_hover: self.hovered_node,
                                filter_category: self.filter_category,
                                search_query: &self.search_query,
                                show_free_space: self.show_free_space,
                                is_live_scanning: self.is_live_preview,
                                suppress_tooltip: was_context_menu_open,
                                stable_ids,
                                color_mode: self.color_mode,
                                today_days: self.today_days,
                                diff_snapshot: self.diff_snapshot.as_ref(),
                            };
                            let acts = show_sunburst_canvas(ui, &mut self.sunburst_cache, &params);
                            collected_actions.extend(acts);
                        }
                        ViewMode::TopFiles => {
                            let acts = show_top_files_view(
                                ui,
                                tree_ref,
                                self.current_root,
                                self.size_metric,
                                self.selected_node,
                                &self.search_query,
                                self.is_live_preview,
                                &mut self.top_scope_folder,
                                &self.top_scope_files,
                                &self.top_scope_exts,
                                self.today_days,
                                self.color_mode,
                                self.diff_snapshot.as_ref(),
                                &tokens,
                            );
                            collected_actions.extend(acts);
                        }
                    }
                }
            });

        // If a context menu was already open, ignore accidental background DrillDown on a dismiss click
        if was_context_menu_open {
            collected_actions.retain(|a| !matches!(a, CanvasAction::DrillDown { .. }));
        }
        self.handle_actions(ctx, collected_actions);

        // Render self-contained pixel-exact vertical context menu on top of canvas (21:9 safe!)
        if let (Some(menu), Some(tree_ref)) = (self.context_menu.clone(), self.tree.as_ref()) {
            let (menu_actions, should_close) = show_custom_context_menu(
                ctx,
                &menu,
                tree_ref,
                self.current_root,
                self.size_metric,
                self.is_live_preview,
                &tokens,
            );
            if should_close {
                self.context_menu = None;
            }
            if !menu_actions.is_empty() {
                self.handle_actions(ctx, menu_actions);
            }
        }

        if live_expanded_grew && !self.live_expanded_sources.is_empty() {
            self.refresh_live_snapshot_now();
        }

        // Remote Domain PC Modal
        if let Some(remote_target) = self.remote_dialog.show(ctx, &tokens) {
            self.start_scan(remote_target);
        }

        // Safe delete confirmation modal & transient toast
        self.show_delete_modal(ctx, &tokens);
        self.paint_toast(ctx, &tokens);

        if needs_motion_repaint {
            ctx.request_repaint();
        }
    }
}

fn is_ancestor(tree: &DiskTree, candidate_ancestor: u32, node_id: u32) -> bool {
    let mut cur = node_id;
    let mut guard = 0;
    while cur != NONE && guard < 256 {
        if cur == candidate_ancestor {
            return true;
        }
        cur = tree.nodes[cur as usize].parent;
        guard += 1;
    }
    false
}
