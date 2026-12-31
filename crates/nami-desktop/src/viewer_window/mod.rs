//! Native frameless window chrome helpers (Windows 11 DWM rounded corners, dark title
//! styling, and borderless edge-resize hit testing).

use winit::window::{CursorIcon, ResizeDirection, Window};

/// Logical pixel margin around the outer window edge that initiates frameless resizing.
pub(crate) const RESIZE_BORDER: f32 = 5.0;

/// Applies native OS window corner preference and dark chrome attributes.
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
pub(crate) fn apply_window_chrome(window: &Window, dark: bool) {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::{
        DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
        DWMWCP_ROUND, DwmSetWindowAttribute,
    };
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd: HWND = win32.hwnd.get() as HWND;
    let dark_val: i32 = i32::from(dark);
    let corner_pref: u32 = if window.is_maximized() {
        DWMWCP_DONOTROUND as u32
    } else {
        DWMWCP_ROUND as u32
    };

    // SAFETY: `hwnd` is a live Win32 window handle owned by `window` for the duration of this call;
    // both attribute values are stack-allocated POD integers with exact byte sizes passed to DWM.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&raw const dark_val).cast::<c_void>(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&raw const corner_pref).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Applies native OS window corner preference and dark chrome attributes.
#[cfg(not(target_os = "windows"))]
pub(crate) fn apply_window_chrome(_window: &Window, _dark: bool) {}

/// Detects whether logical cursor position `(x, y)` lies on a frameless resize border.
pub(crate) fn resize_direction(
    (w, h): (f32, f32),
    (x, y): (f32, f32),
    maximized: bool,
) -> Option<ResizeDirection> {
    if maximized || w < 64.0 || h < 64.0 {
        return None;
    }
    let left = x < RESIZE_BORDER;
    let right = x >= w - RESIZE_BORDER;
    let top = y < RESIZE_BORDER;
    let bottom = y >= h - RESIZE_BORDER;
    match (left, right, top, bottom) {
        (true, _, true, _) => Some(ResizeDirection::NorthWest),
        (_, true, true, _) => Some(ResizeDirection::NorthEast),
        (true, _, _, true) => Some(ResizeDirection::SouthWest),
        (_, true, _, true) => Some(ResizeDirection::SouthEast),
        (true, _, _, _) => Some(ResizeDirection::West),
        (_, true, _, _) => Some(ResizeDirection::East),
        (_, _, true, _) => Some(ResizeDirection::North),
        (_, _, _, true) => Some(ResizeDirection::South),
        _ => None,
    }
}

/// Maps a frameless window resize direction to its standard OS resize cursor.
pub(crate) fn resize_cursor(dir: ResizeDirection) -> CursorIcon {
    match dir {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::NsResize,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::EwResize,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::NwseResize,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::NeswResize,
    }
}
