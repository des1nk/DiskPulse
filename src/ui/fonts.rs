use eframe::egui::{self, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, Visuals};

use crate::viz::{ThemeMode, ThemeTokens};

/// Load crisp Windows system fonts (`Segoe UI` for full Cyrillic UI + `Cascadia Mono`/`Consolas` for monospace).
/// Resolves `%WINDIR%\Fonts` dynamically so systems installed on non-`C:` drives also load crisp native fonts.
pub fn configure_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_owned());
    let fonts_dir = format!(r"{}\Fonts", windir.trim_end_matches('\\'));

    let proportional_candidates = ["segoeui.ttf", "SegUIVar.ttf", "arial.ttf", "tahoma.ttf"];
    for file in proportional_candidates {
        let path = format!(r"{fonts_dir}\{file}");
        if let Ok(bytes) = std::fs::read(&path) {
            fonts
                .font_data
                .insert("win_ui".to_owned(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "win_ui".to_owned());
            break;
        }
    }

    // Secondary symbol fallback so any technical glyphs in paths/filenames render cleanly without tofu boxes
    if let Ok(bytes) = std::fs::read(format!(r"{fonts_dir}\seguisym.ttf")) {
        fonts
            .font_data
            .insert("win_sym".to_owned(), FontData::from_owned(bytes).into());
        let fam = fonts.families.entry(FontFamily::Proportional).or_default();
        let insert_pos = usize::min(1, fam.len());
        fam.insert(insert_pos, "win_sym".to_owned());
    }

    let mono_candidates = ["CascadiaMono.ttf", "consola.ttf", "lucon.ttf"];
    for file in mono_candidates {
        let path = format!(r"{fonts_dir}\{file}");
        if let Ok(bytes) = std::fs::read(&path) {
            fonts
                .font_data
                .insert("win_mono".to_owned(), FontData::from_owned(bytes).into());
            fonts
                .families
                .entry(FontFamily::Monospace)
                .or_default()
                .insert(0, "win_mono".to_owned());
            break;
        }
    }

    ctx.set_fonts(fonts);
}

/// Apply curated dark/light `ThemeTokens` to the global `egui::Style`.
pub fn apply_theme(ctx: &egui::Context, tokens: &ThemeTokens) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = match tokens.mode {
        ThemeMode::Dark => Visuals::dark(),
        ThemeMode::Light => Visuals::light(),
    };

    visuals.panel_fill = tokens.bg_panel;
    visuals.window_fill = tokens.bg_card;
    visuals.extreme_bg_color = tokens.bg_app;
    visuals.faint_bg_color = tokens.bg_elevated;
    visuals.override_text_color = Some(tokens.text_primary);
    visuals.selection.bg_fill = tokens.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0_f32, tokens.accent);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.window_stroke = Stroke::new(1.0_f32, tokens.border_strong);

    visuals.widgets.noninteractive.bg_fill = tokens.bg_panel;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, tokens.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, tokens.text_secondary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);

    visuals.widgets.inactive.bg_fill = tokens.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = tokens.bg_elevated;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, tokens.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, tokens.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);

    visuals.widgets.hovered.bg_fill = tokens.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = tokens.bg_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, tokens.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, tokens.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);

    visuals.widgets.active.bg_fill = tokens.accent;
    visuals.widgets.active.weak_bg_fill = tokens.accent;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, tokens.accent);
    // Note: egui `RichText::strong()` uses `widgets.active.fg_stroke.color`! Keep it `text_primary`
    // so `.strong()` headings stay high-contrast in BOTH Dark and Light themes!
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, tokens.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(7.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.scroll.bar_width = 7.0;
    style.spacing.scroll.floating = true;

    ctx.set_style(style);
}
