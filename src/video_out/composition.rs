//! Lets egui draw translucent UI above the native video window on Windows.
//!
//! wgpu can present through DirectComposition, which gives the UI per-pixel alpha, but it always
//! places its visual *below* the window's children, so the video child would still cover it.
//! `IDCompositionDevice::CreateTargetForHwnd` takes that choice as its `topmost` argument and wgpu
//! offers no way to set it, so [`install`] redirects that one method to pass `TRUE`.
//!
//! When any of this is unavailable [`active`] stays false and the player falls back to keeping
//! the video clear of the controls.

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use windows_sys::core::{BOOL, GUID, HRESULT};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};
use windows_sys::Win32::System::Memory::{VirtualProtect, PAGE_READWRITE};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowLongPtrW, GWL_STYLE, WS_CHILD};

type CreateDevice2 = unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
type CreateTargetForHwnd = unsafe extern "system" fn(*mut c_void, HWND, BOOL, *mut *mut c_void) -> HRESULT;
type Release = unsafe extern "system" fn(*mut c_void) -> u32;

const IID_IDCOMPOSITION_DEVICE: GUID = GUID::from_u128(0xc37ea93a_e7aa_450d_b16f_9746cb0407f3);
/// Vtable slots of `IDCompositionDevice` (`IUnknown` takes the first three).
const SLOT_RELEASE: usize = 2;
const SLOT_CREATE_TARGET_FOR_HWND: usize = 6;

static ORIGINAL: AtomicUsize = AtomicUsize::new(0);
static ACTIVE: AtomicBool = AtomicBool::new(false);

/// True once egui's surface is composited above the main window's children.
pub fn active() -> bool {
    ACTIVE.load(Ordering::Acquire)
}

unsafe extern "system" fn create_target_topmost(
    this: *mut c_void,
    hwnd: HWND,
    topmost: BOOL,
    target: *mut *mut c_void,
) -> HRESULT {
    let original: CreateTargetForHwnd = std::mem::transmute(ORIGINAL.load(Ordering::Acquire));
    let is_child = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CHILD != 0;
    if is_child {
        return original(this, hwnd, topmost, target);
    }
    let hr = original(this, hwnd, 1, target);
    if hr >= 0 {
        ACTIVE.store(true, Ordering::Release);
    }
    hr
}

/// Redirects `CreateTargetForHwnd`. Call once, before eframe creates its window.
fn install() -> Result<(), &'static str> {
    if ORIGINAL.load(Ordering::Acquire) != 0 {
        return Ok(());
    }
    unsafe {
        let name: Vec<u16> = "dcomp.dll\0".encode_utf16().collect();
        let lib = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        if lib.is_null() {
            return Err("dcomp.dll not found");
        }
        let create = GetProcAddress(lib, c"DCompositionCreateDevice2".as_ptr().cast())
            .ok_or("DCompositionCreateDevice2 not found")?;
        let create: CreateDevice2 = std::mem::transmute(create);
        let mut device: *mut c_void = null_mut();
        if create(null::<c_void>().cast_mut(), &IID_IDCOMPOSITION_DEVICE, &mut device) < 0 || device.is_null() {
            return Err("DCompositionCreateDevice2 failed");
        }
        // The vtable is shared by every device, so wgpu's own device picks the change up too.
        let vtable = *(device as *const *mut usize);
        let slot = vtable.add(SLOT_CREATE_TARGET_FOR_HWND);
        let mut old = 0;
        let ok = VirtualProtect(slot.cast(), size_of::<usize>(), PAGE_READWRITE, &mut old) != 0;
        if ok {
            ORIGINAL.store(*slot, Ordering::Release);
            slot.write_volatile(create_target_topmost as *const () as usize);
            VirtualProtect(slot.cast(), size_of::<usize>(), old, &mut old);
        }
        let release: Release = std::mem::transmute(*vtable.add(SLOT_RELEASE));
        release(device);
        if ok { Ok(()) } else { Err("VirtualProtect failed") }
    }
}

/// Prefers a hardware DX12 adapter (the only backend with a composited surface), then whatever
/// else can present to the window.
fn select_adapter(adapters: &[wgpu::Adapter], surface: Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, String> {
    adapters
        .iter()
        .filter(|a| surface.is_none_or(|s| a.is_surface_supported(s)))
        .min_by_key(|a| {
            let info = a.get_info();
            let device = match info.device_type {
                wgpu::DeviceType::DiscreteGpu => 0,
                wgpu::DeviceType::IntegratedGpu => 1,
                wgpu::DeviceType::Cpu => 3,
                _ => 2,
            };
            (device == 3, info.backend != wgpu::Backend::Dx12, device)
        })
        .cloned()
        .ok_or_else(|| "no graphics adapter can draw to the window".to_string())
}

/// Sets eframe up to draw above the video window. Leaves `options` alone if that can't work.
pub fn configure(options: &mut eframe::NativeOptions) {
    if let Err(e) = install() {
        log::warn!("UI can't be layered over the video: {e}");
        return;
    }
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    setup.native_adapter_selector = Some(std::sync::Arc::new(select_adapter));
    options.wgpu_options = WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() };
    options.viewport.transparent = Some(true);
}
