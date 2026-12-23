#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use airmedia::app::AirMediaApp;
use airmedia::app_info::{APP_ID, APP_NAME};
use airmedia::media::is_url;
use airmedia::ui;
use eframe::egui;
use std::env;
use std::path::PathBuf;
use std::sync::Arc;

fn load_app_icon() -> egui::IconData {
    let size = 256u32;
    let rgba = ui::logo::render_unmultiplied_rgba(ui::logo::LogoVariant::Badge, size);
    egui::IconData {
        rgba,
        width: size,
        height: size,
    }
}

fn main() -> eframe::Result<()> {
    // `--incognito`: a private window that records no history (see `AirMediaApp::incognito`).
    let incognito = env::args_os().skip(1).any(|a| a == airmedia::app::INCOGNITO_FLAG);

    // Every argument is a file, folder, playlist or stream URL ("Open with" can pass many).
    // Flag-like arguments (e.g. macOS's -psn_*) are ignored.
    let cli_inputs: Vec<PathBuf> = env::args_os()
        .skip(1)
        .filter(|a| !a.to_string_lossy().starts_with('-'))
        .map(PathBuf::from)
        // Store absolute paths so the restored playlist works from any working directory.
        .map(|p| if is_url(&p) { p } else { std::path::absolute(&p).unwrap_or(p) })
        .collect();

    let viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280.0, 780.0])
        .with_min_inner_size([480.0, 400.0])
        .with_title(if incognito { format!("{APP_NAME} (Incognito)") } else { APP_NAME.to_string() })
        // Must match StartupWMClass / the .desktop file name, not the display name.
        .with_app_id(APP_ID)
        .with_decorations(false)
        .with_active(true)
        .with_drag_and_drop(true)
        .with_icon(Arc::new(load_app_icon()));

    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    #[cfg(windows)]
    airmedia::video_out::composition::configure(&mut native_options);

    eframe::run_native(
        APP_NAME,
        native_options,
        Box::new(move |cc| {
            ui::theme::Theme::install(&cc.egui_ctx);

            let mut app = AirMediaApp::new(incognito);
            app.attach_video_window(cc, &cc.egui_ctx);
            app.open_paths(cli_inputs, true);

            Ok(Box::new(app))
        }),
    )
}
