use eframe::egui::Color32;

use crate::model::FileCategory;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug)]
pub struct ThemeTokens {
    pub mode: ThemeMode,
    pub bg_app: Color32,
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub bg_elevated: Color32,
    pub bg_hover: Color32,
    pub bg_selected: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub tile_border: Color32,
    pub folder_header_bg: Color32,
    pub tooltip_bg: Color32,
}

impl ThemeTokens {
    pub fn from_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                mode,
                bg_app: Color32::from_rgb(12, 15, 21),
                bg_panel: Color32::from_rgb(18, 22, 31),
                bg_card: Color32::from_rgb(24, 30, 42),
                bg_elevated: Color32::from_rgb(31, 38, 53),
                bg_hover: Color32::from_rgb(38, 47, 66),
                bg_selected: Color32::from_rgba_unmultiplied(79, 140, 255, 42),
                border: Color32::from_rgb(38, 46, 61),
                border_strong: Color32::from_rgb(60, 72, 95),
                text_primary: Color32::from_rgb(237, 241, 248),
                text_secondary: Color32::from_rgb(163, 174, 194),
                text_muted: Color32::from_rgb(108, 120, 143),
                accent: Color32::from_rgb(82, 145, 255),
                accent_soft: Color32::from_rgba_unmultiplied(82, 145, 255, 34),
                success: Color32::from_rgb(56, 201, 134),
                warning: Color32::from_rgb(245, 178, 66),
                danger: Color32::from_rgb(242, 97, 108),
                tile_border: Color32::from_rgb(14, 17, 24),
                folder_header_bg: Color32::from_rgba_unmultiplied(15, 19, 27, 210),
                tooltip_bg: Color32::from_rgba_unmultiplied(18, 23, 33, 245),
            },
            ThemeMode::Light => Self {
                mode,
                bg_app: Color32::from_rgb(242, 245, 250),
                bg_panel: Color32::from_rgb(252, 253, 255),
                bg_card: Color32::from_rgb(255, 255, 255),
                bg_elevated: Color32::from_rgb(235, 240, 248),
                bg_hover: Color32::from_rgb(225, 233, 246),
                bg_selected: Color32::from_rgba_unmultiplied(47, 116, 245, 32),
                border: Color32::from_rgb(214, 222, 235),
                border_strong: Color32::from_rgb(180, 192, 212),
                text_primary: Color32::from_rgb(22, 29, 42),
                text_secondary: Color32::from_rgb(82, 95, 118),
                text_muted: Color32::from_rgb(132, 144, 166),
                accent: Color32::from_rgb(47, 116, 245),
                accent_soft: Color32::from_rgba_unmultiplied(47, 116, 245, 26),
                success: Color32::from_rgb(26, 158, 99),
                warning: Color32::from_rgb(212, 132, 22),
                danger: Color32::from_rgb(217, 63, 76),
                tile_border: Color32::from_rgb(246, 248, 252),
                folder_header_bg: Color32::from_rgba_unmultiplied(245, 248, 253, 225),
                tooltip_bg: Color32::from_rgba_unmultiplied(255, 255, 255, 248),
            },
        }
    }
}

/// Harmonious semantic colors per file category (tuned for clear legibility & low eye fatigue).
pub fn category_color(cat: FileCategory, mode: ThemeMode) -> Color32 {
    match mode {
        ThemeMode::Dark => match cat {
            FileCategory::Folder => Color32::from_rgb(56, 84, 134),
            FileCategory::Video => Color32::from_rgb(219, 86, 108),
            FileCategory::Image => Color32::from_rgb(52, 178, 127),
            FileCategory::Audio => Color32::from_rgb(196, 98, 198),
            FileCategory::Archive => Color32::from_rgb(45, 168, 178),
            FileCategory::Code => Color32::from_rgb(66, 153, 225),
            FileCategory::Document => Color32::from_rgb(90, 140, 214),
            FileCategory::Executable => Color32::from_rgb(104, 117, 232),
            FileCategory::DiskImage => Color32::from_rgb(227, 154, 54),
            FileCategory::Database => Color32::from_rgb(224, 116, 68),
            FileCategory::GameAsset => Color32::from_rgb(148, 102, 227),
            FileCategory::System => Color32::from_rgb(106, 118, 142),
            FileCategory::Other => Color32::from_rgb(86, 100, 122),
        },
        ThemeMode::Light => match cat {
            FileCategory::Folder => Color32::from_rgb(102, 138, 199),
            FileCategory::Video => Color32::from_rgb(227, 94, 116),
            FileCategory::Image => Color32::from_rgb(56, 181, 130),
            FileCategory::Audio => Color32::from_rgb(199, 105, 201),
            FileCategory::Archive => Color32::from_rgb(47, 171, 181),
            FileCategory::Code => Color32::from_rgb(68, 152, 224),
            FileCategory::Document => Color32::from_rgb(96, 146, 219),
            FileCategory::Executable => Color32::from_rgb(110, 123, 235),
            FileCategory::DiskImage => Color32::from_rgb(232, 158, 56),
            FileCategory::Database => Color32::from_rgb(230, 123, 74),
            FileCategory::GameAsset => Color32::from_rgb(154, 109, 232),
            FileCategory::System => Color32::from_rgb(122, 134, 158),
            FileCategory::Other => Color32::from_rgb(112, 126, 148),
        },
    }
}

/// Deterministic subtle folder accent hue based on node index so sibling top folders are visually distinct.
pub fn folder_container_color(seed: u32, depth: u8, mode: ThemeMode) -> Color32 {
    const DARK_TINTS: [(u8, u8, u8); 8] = [
        (37, 56, 86),
        (42, 64, 78),
        (56, 48, 86),
        (41, 66, 63),
        (68, 53, 46),
        (51, 55, 82),
        (38, 61, 82),
        (63, 47, 68),
    ];
    const LIGHT_TINTS: [(u8, u8, u8); 8] = [
        (178, 200, 232),
        (178, 212, 224),
        (198, 188, 230),
        (178, 214, 206),
        (224, 202, 184),
        (190, 196, 228),
        (180, 206, 230),
        (216, 192, 218),
    ];
    let idx = (seed.wrapping_mul(2654435761) >> 29) as usize & 7;
    let (r, g, b) = match mode {
        ThemeMode::Dark => DARK_TINTS[idx],
        ThemeMode::Light => LIGHT_TINTS[idx],
    };
    let base = Color32::from_rgb(r, g, b);
    let step = (depth as f32) * 0.08;
    match mode {
        ThemeMode::Dark => darken(base, step),
        ThemeMode::Light => lighten(base, step),
    }
}

#[inline]
pub fn lighten(c: Color32, amount: f32) -> Color32 {
    let a = amount.clamp(0.0, 1.0);
    let r = c.r() as f32 + (255.0 - c.r() as f32) * a;
    let g = c.g() as f32 + (255.0 - c.g() as f32) * a;
    let b = c.b() as f32 + (255.0 - c.b() as f32) * a;
    Color32::from_rgba_unmultiplied(r as u8, g as u8, b as u8, c.a())
}

#[inline]
pub fn darken(c: Color32, amount: f32) -> Color32 {
    let f = (1.0 - amount.clamp(0.0, 1.0)).max(0.0);
    Color32::from_rgba_unmultiplied(
        (c.r() as f32 * f) as u8,
        (c.g() as f32 * f) as u8,
        (c.b() as f32 * f) as u8,
        c.a(),
    )
}

#[inline]
pub fn with_alpha(c: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha)
}
