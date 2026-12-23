//! Floating "update available" card. Drawn by egui, so on Windows it is only shown when the
//! embedded video window isn't covering the screen (see `AirMediaApp`).

use super::theme::Theme;
use crate::update::{UpdateState, Updater};
use eframe::egui::{self, Align2, Color32, RichText, Ui, Vec2};

pub enum BannerAction {
    None,
    /// Install now and restart: the app must save its session and close.
    RestartNow,
}

pub fn show(ui: &mut Ui, updater: &mut Updater, top: f32) -> BannerAction {
    let mut action = BannerAction::None;
    if updater.dismissed {
        return action;
    }
    // Nothing to show while idle/checking, or once the user picked "Later".
    let visible = match &updater.state {
        UpdateState::Idle | UpdateState::Checking => false,
        UpdateState::Ready { later, .. } => !later,
        _ => true,
    };
    if !visible {
        return action;
    }
    let ctx = ui.ctx().clone();
    egui::Area::new(egui::Id::unique("update_banner"))
        .anchor(Align2::CENTER_TOP, Vec2::new(0.0, top + 8.0))
        .order(egui::Order::Foreground)
        .show(&ctx, |ui| {
            egui::Frame::new()
                .fill(Theme::SURFACE_HI)
                .stroke(egui::Stroke::new(1.0, Theme::BORDER))
                .corner_radius(10.0)
                .inner_margin(egui::Margin::symmetric(14, 10))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        action = body(ui, updater);
                        ui.add_space(6.0);
                        if !updater.is_busy()
                            && ui
                                .add(egui::Button::new(RichText::new("✕").color(Theme::TEXT_FAINT)).frame(false))
                                .on_hover_text("Hide until next start")
                                .clicked()
                        {
                            updater.dismissed = true;
                        }
                    });
                });
        });
    action
}

fn accent_button(ui: &mut Ui, text: &str) -> bool {
    ui.add(egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(Theme::ACCENT))
        .clicked()
}

fn body(ui: &mut Ui, updater: &mut Updater) -> BannerAction {
    let one_click = updater.kind.one_click();
    match updater.state.clone() {
        UpdateState::Available(release) => {
            ui.label(RichText::new(format!("AirMedia Player {} is available", release.version)).color(Theme::TEXT));
            let link = |ui: &mut Ui, label: &str, url: &str| {
                if ui.button(label).clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                }
            };
            match &release.asset {
                Some(_) if one_click => {
                    if accent_button(ui, "Update") {
                        updater.download();
                    }
                    link(ui, "What's new", &release.page_url);
                }
                // Android: hand the APK to the browser / system installer.
                Some(asset) => {
                    if accent_button(ui, "Download") {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(&asset.url));
                    }
                    link(ui, "What's new", &release.page_url);
                }
                None => link(ui, "View release", &release.page_url),
            }
        }
        UpdateState::Downloading { release, received, total } => {
            let frac = if total > 0 { received as f32 / total as f32 } else { 0.0 };
            ui.label(RichText::new(format!("Downloading AirMedia Player {}", release.version)).color(Theme::TEXT));
            ui.add(egui::ProgressBar::new(frac.clamp(0.0, 1.0)).desired_width(160.0).show_percentage());
        }
        UpdateState::Ready { release, .. } => {
            ui.label(RichText::new(format!("AirMedia Player {} is ready to install", release.version)).color(Theme::TEXT));
            if accent_button(ui, "Restart now") {
                return BannerAction::RestartNow;
            }
            if ui.button("Later").on_hover_text("Install when AirMedia Player closes").clicked() {
                updater.install_later();
            }
        }
        UpdateState::Error { release, message } => {
            ui.label(RichText::new(message).color(Theme::ACCENT_SOFT));
            if let Some(r) = release {
                if r.asset.is_some() && one_click && ui.button("Retry").clicked() {
                    updater.download();
                }
                if ui.button("Download manually").clicked() {
                    ui.ctx().open_url(egui::OpenUrl::new_tab(&r.page_url));
                }
            }
        }
        UpdateState::Idle | UpdateState::Checking => {}
    }
    BannerAction::None
}
