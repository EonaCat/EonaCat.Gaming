//! Which screen to draw on, and how large things are there.
use crate::extras;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::HiDpi::*};

#[derive(Clone, Copy)]
pub struct Monitor {
    /// The whole screen, in desktop coordinates. Left or top can be negative.
    pub area: RECT,
    /// 96 means 100% display scaling.
    pub dpi: u32,
    primary: bool,
    handle: HMONITOR,
}

unsafe extern "system" fn collect(handle: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
    let list = &mut *(list as *mut Vec<Monitor>);
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(handle, &mut info) != 0 {
        let (mut dpi, mut dpi_y) = (96, 96);
        GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        // 1 is MONITORINFOF_PRIMARY.
        let primary = info.dwFlags & 1 != 0;
        list.push(Monitor { area: info.rcMonitor, dpi, primary, handle });
    }
    1
}

/// All screens, numbered from left to right (then top to bottom).
pub fn all() -> Vec<Monitor> {
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(collect), &mut list as *mut _ as LPARAM);
    }
    list.sort_by_key(|m| (m.area.left, m.area.top));
    list
}

/// The screen for the overlay, chosen by the "monitor" setting: auto (the game's screen),
/// primary, or a number. An unplugged or unknown choice gives the primary one.
pub fn target(game: HMONITOR) -> Option<Monitor> {
    let list = all();
    let setting = extras::get("monitor", "auto");
    let chosen = match setting.parse::<usize>() {
        Ok(n) => n.checked_sub(1).and_then(|i| list.get(i)),
        Err(_) if setting == "auto" => list.iter().find(|m| m.handle == game),
        Err(_) => None,
    };
    chosen.or_else(|| list.iter().find(|m| m.primary)).or_else(|| list.first()).copied()
}
