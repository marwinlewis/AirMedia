//! Video output backends: where mpv's picture ends up inside the egui window.

use crate::media::mpv::Mpv;

#[cfg(windows)]
pub mod embed_win;
pub mod spike;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// mpv draws into a native child window (`wid`).
    Embed,
    /// mpv renders through its OpenGL render API into a texture egui shows.
    RenderGl,
}

pub trait VideoOutput {
    fn attach(&mut self, mpv: &Mpv, frame: &eframe::Frame) -> Result<(), String>;
    /// Reposition or draw. `rect` is in egui points, `ppp` is pixels per point.
    fn update(&mut self, ui: &mut eframe::egui::Ui, rect: eframe::egui::Rect, ppp: f32);
    fn set_visible(&mut self, v: bool);
    fn kind(&self) -> OutputKind;
}
