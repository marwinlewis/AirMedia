pub mod ab_loop;
pub mod app;
pub mod app_info;
pub mod clip;
pub mod library;
pub mod media;
pub mod online;
pub mod persistence;
pub mod playlist;
pub mod shortcuts;
pub mod ui;
pub mod update;
pub mod video_out;

#[cfg(target_os = "android")]
use android_activity::AndroidApp;

#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(app: AndroidApp) {
    let mut native_options = eframe::NativeOptions::default();
    native_options.android_app = Some(app);

    let _ = eframe::run_native(
        app_info::APP_NAME,
        native_options,
        Box::new(|cc| {
            ui::theme::Theme::install(&cc.egui_ctx);
            let app = app::AirMediaApp::new(false);
            Ok(Box::new(app))
        }),
    );
}
