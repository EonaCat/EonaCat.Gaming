//! The see-through EonaCat logo in a corner of every screen. Clicks pass straight through it.
use crate::{extras, monitor};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::*, UI::WindowsAndMessaging::*,
};

const WIDTH: i32 = 131;
const HEIGHT: i32 = 129;
/// Where the visible logo sits inside that box: left, top, right, bottom.
const ART: [i32; 4] = [17, 16, 109, 107];
/// Never fully see-through, so the logo can't be switched off this way.
const MOST_SEE_THROUGH: i32 = 95;
const PIXELS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/corner.bgra"));

thread_local!(static WINDOWS: std::cell::RefCell<Vec<isize>> = Default::default());

/// Creates one (still hidden) logo window.
unsafe fn create() -> HWND {
    // Real screen pixels, so Windows display scaling doesn't stretch the logo.
    let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let class: Vec<u16> = "EonaCat.GamingLogo\0".encode_utf16().collect();
    let instance = GetModuleHandleW(null());
    let mut wc: WNDCLASSW = std::mem::zeroed();
    wc.lpfnWndProc = Some(DefWindowProcW);
    wc.hInstance = instance;
    wc.lpszClassName = class.as_ptr();
    RegisterClassW(&wc);
    let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
    let hwnd = CreateWindowExW(
        ex, class.as_ptr(), class.as_ptr(), WS_POPUP,
        0, 0, WIDTH, HEIGHT, null_mut(), null_mut(), instance, null(),
    );
    SetThreadDpiAwarenessContext(old);
    hwnd
}

/// Shows the logo on every screen. Called regularly, so changed settings and
/// screens being plugged in or out are picked up without a restart.
pub unsafe fn update() {
    let screens = monitor::all();
    WINDOWS.with(|windows| {
        let mut windows = windows.borrow_mut();
        // One window per screen.
        while windows.len() < screens.len() {
            windows.push(create() as isize);
        }
        for extra in windows.drain(screens.len()..) {
            DestroyWindow(extra as HWND);
        }
        for (window, screen) in windows.iter().zip(&screens) {
            show(*window as HWND, screen.area, screens.len() == 1);
        }
    });
}

/// Draws the logo in its corner of one screen.
unsafe fn show(hwnd: HWND, area: RECT, only_screen: bool) {
    let number = |key: &str, default: i32| extras::get(key, "").trim_end_matches('%').parse().unwrap_or(default);
    let corner = extras::get("logo_position", "bottom-right");
    let (dx, dy) = (number("logo_x", 0), number("logo_y", 0));
    let see_through = number("logo_transparency", 90).clamp(0, MOST_SEE_THROUGH);
    let alpha = ((100 - see_through) * 255 / 100) as u8;

    let old = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let (wide, high) = (area.right - area.left, area.bottom - area.top);
    // Measured from this screen's own corner.
    let mut x = if corner.ends_with("left") { dx } else { (wide - WIDTH).saturating_sub(dx) };
    let mut y = if corner.starts_with("top") { dy } else { (high - HEIGHT).saturating_sub(dy) };
    // Any part of the logo off the screen: go back to the default place.
    let off = x < -ART[0] || y < -ART[1] || x > wide - ART[2] || y > high - ART[3];
    if off && wide > 0 && high > 0 {
        (x, y) = (wide - WIDTH, high - HEIGHT);
        // With several screens the setting may well fit another one, so keep it.
        if only_screen {
            extras::reset_logo_position();
        }
    }
    let (x, y) = (area.left + x, area.top + y);

    let mut info: BITMAPINFO = std::mem::zeroed();
    info.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    info.bmiHeader.biWidth = WIDTH;
    info.bmiHeader.biHeight = -HEIGHT; // top row first
    info.bmiHeader.biPlanes = 1;
    info.bmiHeader.biBitCount = 32;
    let screen = GetDC(null_mut());
    let memory = CreateCompatibleDC(screen);
    let mut bits = null_mut();
    let bitmap = CreateDIBSection(screen, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
    if !bitmap.is_null() {
        std::ptr::copy_nonoverlapping(PIXELS.as_ptr(), bits as *mut u8, PIXELS.len());
        let previous = SelectObject(memory, bitmap);
        let at = POINT { x, y };
        let size = SIZE { cx: WIDTH, cy: HEIGHT };
        let from = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: alpha,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        UpdateLayeredWindow(hwnd, screen, &at, &size, memory, &from, 0, &blend, ULW_ALPHA);
        SelectObject(memory, previous);
        DeleteObject(bitmap);
    }
    DeleteDC(memory);
    ReleaseDC(null_mut(), screen);
    // Stay above borderless games.
    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    SetThreadDpiAwarenessContext(old);
}
