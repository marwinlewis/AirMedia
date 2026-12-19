//! Pure builder for mpv init options from user preferences.

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HdrMode {
    /// Pass HDR through when the display supports it, else tone-map.
    #[default]
    Auto,
    /// Always tone-map to SDR.
    ToneMapSdr,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlaybackPrefs {
    pub hwdec: String,
    pub smooth_motion: bool,
    pub hdr_mode: HdrMode,
}

impl Default for PlaybackPrefs {
    fn default() -> Self {
        Self { hwdec: "auto-safe".into(), smooth_motion: false, hdr_mode: HdrMode::Auto }
    }
}

/// Options for `mpv_set_option_string` before `mpv_initialize`.
/// `wid = Some(hwnd/xid)` selects the Embed backend, `None` the render-API backend.
pub fn build_init_options(p: &PlaybackPrefs, wid: Option<i64>) -> Vec<(&'static str, String)> {
    let mut o: Vec<(&'static str, String)> = Vec::new();
    match wid {
        Some(w) => {
            o.push(("wid", w.to_string()));
            o.push(("vo", "gpu-next".into()));
            o.push(("gpu-api", if cfg!(windows) { "d3d11" } else { "auto" }.into()));
            o.push(("gpu-context", "auto".into()));
        }
        None => o.push(("vo", "libmpv".into())),
    }
    push_common(&mut o, p);
    o
}

/// Options for a player without a video window (tests, audio-only/no-GUI use): `vo=null`.
pub fn build_headless_options(p: &PlaybackPrefs) -> Vec<(&'static str, String)> {
    let mut o: Vec<(&'static str, String)> = vec![("vo", "null".into())];
    push_common(&mut o, p);
    o
}

fn push_common(o: &mut Vec<(&'static str, String)>, p: &PlaybackPrefs) {
    for (k, v) in [
        ("keep-open", "yes"),
        ("idle", "yes"),
        ("force-window", "no"),
        ("input-default-bindings", "no"),
        ("input-vo-keyboard", "no"),
        ("input-cursor", "no"),
        ("osc", "no"),
        ("osd-level", "0"),
        ("cursor-autohide", "no"),
        ("ytdl", "no"),
        ("audio-display", "no"),
        ("volume-max", "200"),
    ] {
        o.push((k, v.into()));
    }
    o.push(("hwdec", p.hwdec.clone()));
    o.push(("video-sync", "display-resample".into()));
    if p.smooth_motion {
        o.push(("interpolation", "yes".into()));
        o.push(("tscale", "oversample".into()));
    }
    match p.hdr_mode {
        HdrMode::Auto => o.push(("target-colorspace-hint", "yes".into())),
        HdrMode::ToneMapSdr => {
            o.push(("tone-mapping", "auto".into()));
            o.push(("target-trc", "srgb".into()));
        }
    }
    o.push(("cache", "yes".into()));
    o.push(("demuxer-max-bytes", "150MiB".into()));
    o.push(("screenshot-format", "png".into()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(o: &'a [(&'static str, String)], k: &str) -> Option<&'a str> {
        o.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str())
    }

    #[test]
    fn headless_uses_null_vo_and_no_window_options() {
        let o = build_headless_options(&PlaybackPrefs::default());
        assert_eq!(get(&o, "vo"), Some("null"));
        assert_eq!(get(&o, "wid"), None);
        assert_eq!(get(&o, "gpu-api"), None);
        assert_eq!(get(&o, "keep-open"), Some("yes"));
        assert_eq!(get(&o, "hwdec"), Some("auto-safe"));
    }

    #[test]
    fn embed_sets_wid_and_gpu_next() {
        let o = build_init_options(&PlaybackPrefs::default(), Some(1234));
        assert_eq!(get(&o, "wid"), Some("1234"));
        assert_eq!(get(&o, "vo"), Some("gpu-next"));
        assert_eq!(get(&o, "hwdec"), Some("auto-safe"));
        assert_eq!(get(&o, "video-sync"), Some("display-resample"));
    }

    #[test]
    fn render_mode_uses_libmpv_vo_without_wid() {
        let o = build_init_options(&PlaybackPrefs::default(), None);
        assert_eq!(get(&o, "vo"), Some("libmpv"));
        assert_eq!(get(&o, "wid"), None);
        assert_eq!(get(&o, "gpu-api"), None);
    }

    #[test]
    fn smooth_motion_adds_interpolation() {
        let off = build_init_options(&PlaybackPrefs::default(), None);
        assert_eq!(get(&off, "interpolation"), None);
        let p = PlaybackPrefs { smooth_motion: true, ..Default::default() };
        let on = build_init_options(&p, None);
        assert_eq!(get(&on, "interpolation"), Some("yes"));
        assert_eq!(get(&on, "tscale"), Some("oversample"));
    }

    #[test]
    fn hdr_modes() {
        let auto = build_init_options(&PlaybackPrefs::default(), None);
        assert_eq!(get(&auto, "target-colorspace-hint"), Some("yes"));
        assert_eq!(get(&auto, "target-trc"), None);
        let p = PlaybackPrefs { hdr_mode: HdrMode::ToneMapSdr, ..Default::default() };
        let t = build_init_options(&p, None);
        assert_eq!(get(&t, "tone-mapping"), Some("auto"));
        assert_eq!(get(&t, "target-trc"), Some("srgb"));
        assert_eq!(get(&t, "target-colorspace-hint"), None);
    }

    #[test]
    fn d3d11_only_on_windows() {
        let o = build_init_options(&PlaybackPrefs::default(), Some(1));
        let expected = if cfg!(windows) { "d3d11" } else { "auto" };
        assert_eq!(get(&o, "gpu-api"), Some(expected));
    }

    #[test]
    fn custom_hwdec_is_passed_through() {
        let p = PlaybackPrefs { hwdec: "nvdec".into(), ..Default::default() };
        assert_eq!(get(&build_init_options(&p, None), "hwdec"), Some("nvdec"));
    }
}
