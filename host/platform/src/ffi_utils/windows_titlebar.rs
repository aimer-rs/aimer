//! Extends a Win32 window's client area into its titlebar while keeping the
//! native DWM frame: rounded corners, drop shadow, resize borders, and Aero Snap.
//!
//! `WM_NCCALCSIZE` delegates to the previous window procedure so Windows keeps
//! computing the invisible left, right, and bottom resize borders and maximized
//! work-area margins, then restores the top edge so the client surface covers
//! the titlebar strip. `WM_NCHITTEST` restores top-edge resize grips (`HTTOP`,
//! `HTTOPLEFT`, `HTTOPRIGHT`) over the extended top strip while leaving the rest
//! of the titlebar as `HTCLIENT` so Aimer widgets handle clicks and unclaimed
//! presses trigger native `drag_window()` / double-click maximize.

#[cfg(target_os = "windows")]
use std::cell::RefCell;
#[cfg(target_os = "windows")]
use std::collections::HashMap;
#[cfg(target_os = "windows")]
use std::ffi::c_void;

#[cfg(target_os = "windows")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
#[cfg(target_os = "windows")]
use winit::window::Window;

/// `HTCLIENT`
#[cfg(target_os = "windows")]
const HTCLIENT: isize = 1;
/// `HTTOP`
const HTTOP: isize = 12;
/// `HTTOPLEFT`
const HTTOPLEFT: isize = 13;
/// `HTTOPRIGHT`
const HTTOPRIGHT: isize = 14;

/// Minimum physical pixel thickness for the top resize border when restored.
const MIN_RESIZE_BORDER_PX: i32 = 6;

#[cfg(target_os = "windows")]
const GWL_STYLE: i32 = -16;
#[cfg(target_os = "windows")]
const GWLP_WNDPROC: i32 = -4;
#[cfg(target_os = "windows")]
const WS_THICKFRAME: isize = 0x0004_0000;
#[cfg(target_os = "windows")]
const WM_NCDESTROY: u32 = 0x0082;
#[cfg(target_os = "windows")]
const WM_NCCALCSIZE: u32 = 0x0083;
#[cfg(target_os = "windows")]
const WM_NCHITTEST: u32 = 0x0084;
#[cfg(target_os = "windows")]
const SWP_NOSIZE: u32 = 0x0001;
#[cfg(target_os = "windows")]
const SWP_NOMOVE: u32 = 0x0002;
#[cfg(target_os = "windows")]
const SWP_NOZORDER: u32 = 0x0004;
#[cfg(target_os = "windows")]
const SWP_NOACTIVATE: u32 = 0x0010;
#[cfg(target_os = "windows")]
const SWP_FRAMECHANGED: u32 = 0x0020;

#[cfg(target_os = "windows")]
type WndProc = unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> isize;

#[cfg(target_os = "windows")]
#[repr(C)]
struct Rect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct NcCalcSizeParams {
    rgrc: [Rect; 3],
    lppos: *mut c_void,
}

#[cfg(target_os = "windows")]
#[repr(C)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct ExtendedTitlebarState {
    prev_wndproc: WndProc,
    border_x: i32,
    border_y: i32,
    /// Off for a window that has its titlebar back. The procedure stays, as another one may be on top of it.
    extended: bool,
}

#[cfg(target_os = "windows")]
thread_local! {
    static HOOKED_WINDOWS: RefCell<HashMap<isize, ExtendedTitlebarState>> =
        RefCell::new(HashMap::new());
}

#[cfg(target_os = "windows")]
#[link(name = "user32")]
unsafe extern "system" {
    #[cfg(target_pointer_width = "64")]
    fn GetWindowLongPtrW(hwnd: *mut c_void, index: i32) -> isize;
    #[cfg(target_pointer_width = "64")]
    fn SetWindowLongPtrW(hwnd: *mut c_void, index: i32, new_long: isize) -> isize;
    #[cfg(target_pointer_width = "32")]
    fn GetWindowLongW(hwnd: *mut c_void, index: i32) -> isize;
    #[cfg(target_pointer_width = "32")]
    fn SetWindowLongW(hwnd: *mut c_void, index: i32, new_long: isize) -> isize;
    fn CallWindowProcW(prev: WndProc, hwnd: *mut c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn GetWindowRect(hwnd: *mut c_void, rect: *mut Rect) -> i32;
    fn IsZoomed(hwnd: *mut c_void) -> i32;
    fn SetWindowPos(hwnd: *mut c_void, insert_after: *mut c_void, x: i32, y: i32, cx: i32, cy: i32, flags: u32) -> i32;
}

#[cfg(target_os = "windows")]
#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmExtendFrameIntoClientArea(hwnd: *mut c_void, margins: *const Margins) -> i32;
}

#[cfg(target_os = "windows")]
unsafe fn get_window_long_ptr(hwnd: *mut c_void, index: i32) -> isize {
    #[cfg(target_pointer_width = "64")]
    // SAFETY: Caller guarantees `hwnd` is a valid live window handle on this thread.
    unsafe {
        GetWindowLongPtrW(hwnd, index)
    }
    #[cfg(target_pointer_width = "32")]
    // SAFETY: Caller guarantees `hwnd` is a valid live window handle on this thread.
    unsafe {
        GetWindowLongW(hwnd, index)
    }
}

#[cfg(target_os = "windows")]
unsafe fn set_window_long_ptr(hwnd: *mut c_void, index: i32, new_long: isize) -> isize {
    #[cfg(target_pointer_width = "64")]
    // SAFETY: Caller guarantees `hwnd` is a valid live window handle on this thread.
    unsafe {
        SetWindowLongPtrW(hwnd, index, new_long)
    }
    #[cfg(target_pointer_width = "32")]
    // SAFETY: Caller guarantees `hwnd` is a valid live window handle on this thread.
    unsafe {
        SetWindowLongW(hwnd, index, new_long)
    }
}

/// Computes the top client coordinate and vertical frame border thickness for
/// `WM_NCCALCSIZE` after `DefWindowProcW` has adjusted the standard frame edges.
///
/// When restored, the client area extends to `orig_top`. When maximized,
/// Windows places the window slightly outside the monitor work area by the
/// frame border thickness (`orig_bottom - default_bottom`), so the top is inset
/// by that exact amount to prevent the titlebar from clipping off-screen.
#[inline]
pub(crate) fn compute_nccalcsize_top(
    orig_top: i32,
    orig_bottom: i32,
    default_bottom: i32,
    is_maximized: bool,
) -> (i32, i32) {
    let border_y = (orig_bottom - default_bottom).max(0);
    let new_top = if is_maximized {
        orig_top.saturating_add(border_y)
    } else {
        orig_top
    };
    (new_top, border_y)
}

/// Resolves top-edge resize hit-testing when the client area covers the titlebar.
///
/// Returns `Some(HTTOPLEFT | HTTOPRIGHT | HTTOP)` when the cursor is along the
/// top resize strip of a restored, resizable window, or `None` so callers fall
/// back to `HTCLIENT`.
#[inline]
pub(crate) fn hit_test_top_border(
    cursor_x: i32,
    cursor_y: i32,
    rect: (i32, i32, i32, i32),
    border_x: i32,
    border_y: i32,
    is_maximized: bool,
    resizable: bool,
) -> Option<isize> {
    if is_maximized || !resizable {
        return None;
    }
    let (left, top, right, _bottom) = rect;
    let top_grip = border_y.max(MIN_RESIZE_BORDER_PX);
    if cursor_y < top || cursor_y >= top.saturating_add(top_grip) {
        return None;
    }
    let side_grip = border_x.max(MIN_RESIZE_BORDER_PX);
    if cursor_x < left.saturating_add(side_grip) {
        Some(HTTOPLEFT)
    } else if cursor_x >= right.saturating_sub(side_grip) {
        Some(HTTOPRIGHT)
    } else {
        Some(HTTOP)
    }
}

/// Extracts signed screen `(x, y)` coordinates from a Win32 `WM_NCHITTEST` `lParam`.
#[inline]
pub(crate) fn unpack_screen_coords(lparam: isize) -> (i32, i32) {
    let bits = lparam as u32;
    let x = (bits & 0xFFFF) as i16 as i32;
    let y = ((bits >> 16) & 0xFFFF) as i16 as i32;
    (x, y)
}

/// Extends `window`'s client area into its titlebar on Windows while keeping
/// native DWM shadows, rounded corners, and resize borders.
///
/// Must be called on the UI thread that owns `window`. Idempotent per window.
#[cfg(target_os = "windows")]
pub fn install(window: &Window) -> bool {
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let hwnd = handle.hwnd.get() as *mut c_void;
    let key = hwnd as isize;

    let already_installed = HOOKED_WINDOWS.with(|map| map.borrow().contains_key(&key));
    if already_installed {
        return true;
    }

    // SAFETY: `hwnd` is a valid live Win32 window created on this thread. We
    // install `extended_titlebar_wndproc` and store the previous procedure for
    // forwarding before triggering `SWP_FRAMECHANGED`.
    unsafe {
        let prev_raw = set_window_long_ptr(hwnd, GWLP_WNDPROC, extended_titlebar_wndproc as *const () as isize);
        if prev_raw == 0 {
            return false;
        }
        let prev_wndproc: WndProc = std::mem::transmute(prev_raw);
        HOOKED_WINDOWS.with(|map| {
            map.borrow_mut().insert(
                key,
                ExtendedTitlebarState {
                    prev_wndproc,
                    border_x: 8,
                    border_y: 8,
                    extended: true,
                },
            );
        });

        frame_changed(hwnd, 1);
    }
    true
}

/// Extends `window`'s client area into its titlebar like [`install`], or gives it an ordinary titlebar again.
///
/// Must be called on the UI thread that owns `window`. Returns whether the window is as asked for.
#[cfg(target_os = "windows")]
pub fn set_extended(window: &Window, extended: bool) -> bool {
    let Ok(handle) = window.window_handle() else {
        return false;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return false;
    };
    let hwnd = handle.hwnd.get() as *mut c_void;
    let was = HOOKED_WINDOWS.with(|map| {
        let mut map = map.borrow_mut();
        map.get_mut(&(hwnd as isize))
            .map(|state| std::mem::replace(&mut state.extended, extended))
    });
    match was {
        None if extended => return install(window),
        None => {}
        Some(was) if was == extended => {}
        // SAFETY: `hwnd` is a valid live Win32 window of this thread. No borrow is held, as this calls its procedure.
        Some(_) => unsafe { frame_changed(hwnd, i32::from(extended)) },
    }
    true
}

/// Lets Windows compute the frame of a window again, of which `top` pixels are drawn below the client area.
///
/// # Safety
/// `hwnd` is a live window of this thread.
#[cfg(target_os = "windows")]
unsafe fn frame_changed(hwnd: *mut c_void, top: i32) {
    let margins = Margins {
        left: 0,
        right: 0,
        top,
        bottom: 0,
    };
    // SAFETY: as above, and `margins` outlives the call.
    unsafe {
        let _ = DwmExtendFrameIntoClientArea(hwnd, &margins);
        let _ = SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn extended_titlebar_wndproc(
    hwnd: *mut c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let key = hwnd as isize;
    let Some(state) = HOOKED_WINDOWS.with(|map| map.borrow().get(&key).copied()) else {
        return 0;
    };

    match msg {
        WM_NCCALCSIZE if state.extended && wparam != 0 && lparam != 0 => {
            // SAFETY: When `wparam != 0`, Win32 guarantees `lparam` points to a
            // valid, writable `NCCALCSIZE_PARAMS` for the duration of the call.
            let params = unsafe { &mut *(lparam as *mut NcCalcSizeParams) };
            let orig_left = params.rgrc[0].left;
            let orig_top = params.rgrc[0].top;
            let orig_bottom = params.rgrc[0].bottom;

            // SAFETY: Forwarding to the original window procedure with the exact
            // arguments passed by Windows; no `RefCell` borrow is held.
            let _ = unsafe { CallWindowProcW(state.prev_wndproc, hwnd, msg, wparam, lparam) };

            let border_x = (params.rgrc[0].left - orig_left).max(0);
            // SAFETY: `hwnd` is a valid live window handle on this thread.
            let is_maximized = unsafe { IsZoomed(hwnd) != 0 };
            let (new_top, border_y) =
                compute_nccalcsize_top(orig_top, orig_bottom, params.rgrc[0].bottom, is_maximized);
            params.rgrc[0].top = new_top;

            HOOKED_WINDOWS.with(|map| {
                if let Some(entry) = map.borrow_mut().get_mut(&key) {
                    entry.border_x = border_x;
                    entry.border_y = border_y;
                }
            });
            0
        }
        WM_NCHITTEST if state.extended => {
            // SAFETY: Forwarding to the original window procedure with no borrow held.
            let hit = unsafe { CallWindowProcW(state.prev_wndproc, hwnd, msg, wparam, lparam) };
            if hit != HTCLIENT {
                return hit;
            }
            // SAFETY: `hwnd` is a valid live window handle; `rect` is initialized by `GetWindowRect`.
            let (rect, is_maximized, resizable) = unsafe {
                let mut rect = Rect {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if GetWindowRect(hwnd, &mut rect) == 0 {
                    return hit;
                }
                let style = get_window_long_ptr(hwnd, GWL_STYLE);
                (
                    (rect.left, rect.top, rect.right, rect.bottom),
                    IsZoomed(hwnd) != 0,
                    (style & WS_THICKFRAME) != 0,
                )
            };
            let (cx, cy) = unpack_screen_coords(lparam);
            hit_test_top_border(cx, cy, rect, state.border_x, state.border_y, is_maximized, resizable).unwrap_or(hit)
        }
        WM_NCDESTROY => {
            HOOKED_WINDOWS.with(|map| {
                map.borrow_mut().remove(&key);
            });
            // SAFETY: Forwarding destruction to the original window procedure.
            unsafe { CallWindowProcW(state.prev_wndproc, hwnd, msg, wparam, lparam) }
        }
        _ => {
            // SAFETY: Forwarding unhandled messages to the original window procedure.
            unsafe { CallWindowProcW(state.prev_wndproc, hwnd, msg, wparam, lparam) }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nccalcsize_extends_to_top_when_restored_and_insets_frame_when_maximized() {
        assert_eq!(compute_nccalcsize_top(100, 600, 592, false), (100, 8));
        assert_eq!(compute_nccalcsize_top(-8, 1088, 1080, true), (0, 8));
        assert_eq!(compute_nccalcsize_top(-12, 1092, 1080, true), (0, 12));
        // Defensive clamp when default bottom is unexpectedly below original bottom.
        assert_eq!(compute_nccalcsize_top(0, 500, 504, true), (0, 0));
    }

    #[test]
    fn hit_test_top_border_reports_corners_and_top_edge_for_restored_resizable_window() {
        let rect = (100, 200, 900, 700);
        assert_eq!(hit_test_top_border(104, 202, rect, 8, 8, false, true), Some(HTTOPLEFT));
        assert_eq!(hit_test_top_border(896, 202, rect, 8, 8, false, true), Some(HTTOPRIGHT));
        assert_eq!(hit_test_top_border(500, 204, rect, 8, 8, false, true), Some(HTTOP));
        assert_eq!(hit_test_top_border(500, 210, rect, 8, 8, false, true), None);
        // Maximized or non-resizable windows do not expose a top resize grip.
        assert_eq!(hit_test_top_border(500, 202, rect, 8, 8, true, true), None);
        assert_eq!(hit_test_top_border(500, 202, rect, 8, 8, false, false), None);
    }

    #[test]
    fn unpack_screen_coords_preserves_negative_multi_monitor_coordinates() {
        let lparam = ((-150i16 as u16 as u32) | ((-40i16 as u16 as u32) << 16)) as isize;
        assert_eq!(unpack_screen_coords(lparam), (-150, -40));

        let pos = ((640i16 as u16 as u32) | ((320i16 as u16 as u32) << 16)) as isize;
        assert_eq!(unpack_screen_coords(pos), (640, 320));
    }
}
