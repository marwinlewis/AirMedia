//! Windows child-HWND video output. mpv renders into this window via `wid`.

use super::{OutputKind, VideoOutput};
use crate::media::mpv::Mpv;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::{null, null_mut};
use std::sync::Once;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, DeleteObject, GetStockObject, SetWindowRgn, BLACK_BRUSH, RGN_DIFF,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const CLASS_NAME: &[u16] = &[
    b'A' as u16, b'i' as u16, b'r' as u16, b'M' as u16, b'e' as u16, b'd' as u16, b'i' as u16,
    b'a' as u16, b'V' as u16, b'i' as u16, b'd' as u16, b'e' as u16, b'o' as u16, 0,
];

static REGISTER: Once = Once::new();

unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCHITTEST {
        // Let the parent (egui) receive mouse input and drag-drop.
        return HTTRANSPARENT as LRESULT;
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn register_class() {
    REGISTER.call_once(|| unsafe {
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(null()),
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: GetStockObject(BLACK_BRUSH) as _,
            lpszMenuName: null(),
            lpszClassName: CLASS_NAME.as_ptr(),
        };
        RegisterClassW(&wc);
    });
}

/// Window size and the rects (child pixels) cut out of it.
type Region = ((i32, i32), Vec<(i32, i32, i32, i32)>);

/// Larger than any window; the parent clips it.
const BACKDROP_SIZE: i32 = 16384;

pub struct EmbedWin {
    hwnd: HWND,
    /// Always-visible black window under the video. Where egui is see-through it hides the
    /// desktop while the video window or egui's surface lags behind a resize or screen change.
    backdrop: Option<HWND>,
    last: Option<(i32, i32, i32, i32)>,
    visible: bool,
    /// Window size and cut-out rects (child pixels) of the region last applied.
    region: Option<Region>,
}

impl EmbedWin {
    /// Creates the child window inside the eframe main window.
    pub fn new(window: &impl HasWindowHandle) -> Result<Self, String> {
        let parent = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get() as HWND,
            other => return Err(format!("unsupported window handle: {other:?}")),
        };
        register_class();
        let create = |size: i32| unsafe {
            let hwnd = CreateWindowExW(
                0,
                CLASS_NAME.as_ptr(),
                null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                size,
                size,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            (!hwnd.is_null()).then_some(hwnd)
        };
        let hwnd = create(1).ok_or("CreateWindowExW failed")?;
        let backdrop = super::ui_above_video().then(|| create(BACKDROP_SIZE)).flatten();
        if let Some(b) = backdrop {
            unsafe {
                SetWindowPos(b, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        Ok(Self { hwnd, backdrop, last: None, visible: true, region: None })
    }

    /// Native handle for mpv's `wid` option.
    pub fn hwnd(&self) -> i64 {
        self.hwnd as isize as i64
    }

    /// Moves/resizes the child to `rect` (egui points) in physical pixels; no-op if unchanged.
    pub fn set_rect(&mut self, rect: eframe::egui::Rect, ppp: f32) {
        let x = (rect.min.x * ppp).round() as i32;
        let y = (rect.min.y * ppp).round() as i32;
        let w = (rect.width() * ppp).round() as i32;
        let h = (rect.height() * ppp).round() as i32;
        if w <= 0 || h <= 0 {
            self.set_visible(false);
            return;
        }
        if self.last == Some((x, y, w, h)) {
            return;
        }
        self.last = Some((x, y, w, h));
        unsafe {
            SetWindowPos(self.hwnd, null_mut(), x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        }
    }

    /// Cuts `holes` (egui points, window coordinates) out of the video so egui overlays drawn
    /// there show through. Call after [`Self::set_rect`]; no-op if nothing changed.
    pub fn set_holes(&mut self, holes: &[eframe::egui::Rect], ppp: f32) {
        let Some((x, y, w, h)) = self.last else { return };
        let px: Vec<(i32, i32, i32, i32)> = holes
            .iter()
            .map(|r| {
                (
                    (r.min.x * ppp).floor() as i32 - x,
                    (r.min.y * ppp).floor() as i32 - y,
                    (r.max.x * ppp).ceil() as i32 - x,
                    (r.max.y * ppp).ceil() as i32 - y,
                )
            })
            .filter(|&(l, t, r, b)| r > l && b > t)
            .collect();
        let key = (if px.is_empty() { (0, 0) } else { (w, h) }, px);
        if self.region.as_ref() == Some(&key) {
            return;
        }
        unsafe {
            if key.1.is_empty() {
                SetWindowRgn(self.hwnd, null_mut(), 1);
            } else {
                let rgn = CreateRectRgn(0, 0, w, h);
                for &(l, t, r, b) in &key.1 {
                    let hole = CreateRectRgn(l, t, r, b);
                    CombineRgn(rgn, rgn, hole, RGN_DIFF);
                    DeleteObject(hole);
                }
                // The system owns `rgn` from here on.
                if SetWindowRgn(self.hwnd, rgn, 1) == 0 {
                    DeleteObject(rgn);
                }
            }
        }
        self.region = Some(key);
    }

    pub fn set_visible(&mut self, v: bool) {
        if v == self.visible {
            return;
        }
        self.visible = v;
        unsafe {
            ShowWindow(self.hwnd, if v { SW_SHOWNA } else { SW_HIDE });
        }
    }
}

impl VideoOutput for EmbedWin {
    fn attach(&mut self, _mpv: &Mpv, _frame: &eframe::Frame) -> Result<(), String> {
        Ok(()) // mpv is bound through the `wid` init option; nothing further to do.
    }
    fn update(&mut self, _ui: &mut eframe::egui::Ui, rect: eframe::egui::Rect, ppp: f32) {
        self.set_visible(true);
        self.set_rect(rect, ppp);
    }
    fn set_visible(&mut self, v: bool) {
        EmbedWin::set_visible(self, v)
    }
    fn kind(&self) -> OutputKind {
        OutputKind::Embed
    }
}

impl Drop for EmbedWin {
    fn drop(&mut self) {
        // Owners must drop `Mpv` first so mpv stops rendering into this window.
        unsafe {
            DestroyWindow(self.hwnd);
            if let Some(b) = self.backdrop {
                DestroyWindow(b);
            }
        }
    }
}
