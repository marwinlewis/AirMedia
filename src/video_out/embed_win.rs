//! Windows child-HWND video output. mpv renders into this window via `wid`.

use super::{OutputKind, VideoOutput};
use crate::media::mpv::Mpv;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ptr::{null, null_mut};
use std::sync::Once;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{GetStockObject, BLACK_BRUSH};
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

pub struct EmbedWin {
    hwnd: HWND,
    last: Option<(i32, i32, i32, i32)>,
    visible: bool,
}

impl EmbedWin {
    /// Creates the child window inside the eframe main window.
    pub fn new(window: &impl HasWindowHandle) -> Result<Self, String> {
        let parent = match window.window_handle().map_err(|e| e.to_string())?.as_raw() {
            RawWindowHandle::Win32(h) => h.hwnd.get() as HWND,
            other => return Err(format!("unsupported window handle: {other:?}")),
        };
        register_class();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                CLASS_NAME.as_ptr(),
                null(),
                WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                parent,
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err("CreateWindowExW failed".into());
        }
        Ok(Self { hwnd, last: None, visible: true })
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
        }
    }
}
