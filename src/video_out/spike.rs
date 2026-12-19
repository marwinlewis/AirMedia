//! P0 spike, enabled only by `AIRMEDIA_MPV_SPIKE=<media file>`: plays one file in an
//! embedded mpv child window over the video rect. Removed once P1/P2 land.

pub const ENV_VAR: &str = "AIRMEDIA_MPV_SPIKE";

#[cfg(windows)]
pub struct Spike {
    // Field order matters: mpv must drop before the window it renders into.
    mpv: crate::media::mpv::Mpv,
    win: super::embed_win::EmbedWin,
    logged_version: bool,
}

#[cfg(windows)]
impl Spike {
    pub fn try_new(frame: &eframe::Frame, ctx: &eframe::egui::Context, path: &str) -> Option<Self> {
        use crate::media::mpv::{build_init_options, Mpv, PlaybackPrefs};
        let win = match super::embed_win::EmbedWin::new(frame) {
            Ok(w) => w,
            Err(e) => {
                log::error!("mpv spike: child window failed: {e}");
                return None;
            }
        };
        let opts = build_init_options(&PlaybackPrefs::default(), Some(win.hwnd()));
        let mpv = match Mpv::new(&opts) {
            Ok(m) => m,
            Err(e) => {
                log::error!("mpv spike disabled: {e}");
                return None;
            }
        };
        let ctx = ctx.clone();
        mpv.set_wakeup(Box::new(move || ctx.request_repaint()));
        if let Err(e) = mpv.command(&["loadfile", path]) {
            log::error!("mpv spike: loadfile failed: {e}");
        }
        Some(Self { mpv, win, logged_version: false })
    }

    /// Call once per frame with the video rect (points) and pixels-per-point.
    pub fn frame(&mut self, rect: eframe::egui::Rect, ppp: f32) {
        if !self.logged_version {
            self.logged_version = true;
            match self.mpv.get::<String>("mpv-version") {
                Ok(v) => log::info!("mpv spike: {v}"),
                Err(e) => log::warn!("mpv spike: mpv-version unavailable: {e}"),
            }
        }
        self.mpv.pump_events();
        self.win.set_visible(true);
        self.win.set_rect(rect, ppp);
    }
}

#[cfg(not(windows))]
pub struct Spike;

#[cfg(not(windows))]
impl Spike {
    pub fn try_new(_frame: &eframe::Frame, _ctx: &eframe::egui::Context, _path: &str) -> Option<Self> {
        log::warn!("{ENV_VAR} is only supported on Windows in P0");
        None
    }
    pub fn frame(&mut self, _rect: eframe::egui::Rect, _ppp: f32) {}
}
