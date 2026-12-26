#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod model;
mod scanner;
mod ui;
mod viz;

use eframe::egui;

fn main() -> eframe::Result<()> {
    let mut initial_path: Option<String> = None;
    let mut initial_fast = false;
    let mut initial_smb_profile = scanner::SmbProfile::Balanced;
    for arg in std::env::args().skip(1) {
        if arg.eq_ignore_ascii_case("--fast")
            || arg.eq_ignore_ascii_case("-f")
            || arg.eq_ignore_ascii_case("/fast")
        {
            initial_fast = true;
        } else if arg.eq_ignore_ascii_case("--gentle")
            || arg.eq_ignore_ascii_case("--quiet")
            || arg.eq_ignore_ascii_case("-g")
        {
            initial_smb_profile = scanner::SmbProfile::Gentle;
        } else if arg.eq_ignore_ascii_case("--turbo-smb") {
            initial_smb_profile = scanner::SmbProfile::Fast;
        } else if initial_path.is_none() {
            initial_path = Some(arg);
        }
    }

    let icon = build_app_icon();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("DiskPulse — Анализ дискового пространства")
        .with_inner_size([1280.0, 800.0])
        .with_min_inner_size([900.0, 560.0]);
    if let Some(ic) = icon {
        viewport = viewport.with_icon(ic);
    }

    let options = eframe::NativeOptions {
        viewport,
        renderer: eframe::Renderer::Glow,
        vsync: true,
        ..Default::default()
    };

    eframe::run_native(
        "DiskPulse",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ui::DiskPulseApp::new(
                cc,
                initial_path,
                initial_fast,
                initial_smb_profile,
            )))
        }),
    )
}

/// Generate a crisp 32x32 procedural RGBA app icon (treemap tile motif) embedded directly in the binary.
fn build_app_icon() -> Option<egui::IconData> {
    const W: usize = 32;
    const H: usize = 32;
    let mut rgba = vec![0u8; W * H * 4];

    let set_px = |buf: &mut [u8], x: usize, y: usize, r: u8, g: u8, b: u8, a: u8| {
        let i = (y * W + x) * 4;
        buf[i] = r;
        buf[i + 1] = g;
        buf[i + 2] = b;
        buf[i + 3] = a;
    };

    // Dark obsidian rounded base
    for y in 0..H {
        for x in 0..W {
            let dx = if x < 5 { 5 - x } else if x >= W - 5 { x - (W - 6) } else { 0 };
            let dy = if y < 5 { 5 - y } else if y >= H - 5 { y - (H - 6) } else { 0 };
            if dx * dx + dy * dy <= 28 {
                set_px(&mut rgba, x, y, 16, 21, 32, 255);
            }
        }
    }

    // Stylized colorful treemap tiles inside icon
    let rects: [(usize, usize, usize, usize, u8, u8, u8); 4] = [
        (4, 4, 17, 19, 82, 145, 255),  // Blue large tile
        (19, 4, 28, 14, 227, 154, 54), // Amber tile
        (19, 16, 28, 28, 52, 178, 127), // Emerald tile
        (4, 21, 17, 28, 219, 86, 108), // Coral tile
    ];
    for (x0, y0, x1, y1, r, g, b) in rects {
        for y in y0..y1 {
            for x in x0..x1 {
                set_px(&mut rgba, x, y, r, g, b, 255);
            }
        }
    }

    Some(egui::IconData {
        rgba,
        width: W as u32,
        height: H as u32,
    })
}
