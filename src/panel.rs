//! Draws the overlay: just the FPS, or the detailed panel with graphs.
use crate::extras;
use std::collections::VecDeque;
use windows_sys::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

/// Samples per graph: one every half second, so one minute.
const HISTORY: usize = 120;
const PAD: i32 = 8;
const NAMES: [(&str, &str); 6] = [
    ("FPS", ""), ("Frame time", " ms"), ("CPU", "%"), ("GPU", "%"), ("GPU temp", "°C"), ("VRAM", " GB"),
];
const FRAME_TIME: usize = 1;
const VRAM: usize = 5;

#[derive(Default, Clone)]
pub struct View {
    pub header: String,
    pub details: Vec<String>,
    pub expanded: bool,
    pub in_game: bool,
    pub vram_total: f32, // GB, the top of the VRAM graph
    pub dpi: u32,        // of the screen the overlay is on
    graphs: [VecDeque<Option<f32>>; 6], // same order as NAMES
}

impl View {
    /// Adds one reading per graph; None leaves a gap.
    pub fn record(&mut self, values: [Option<f32>; 6]) {
        for (graph, value) in self.graphs.iter_mut().zip(values) {
            graph.push_back(value);
            if graph.len() > HISTORY {
                graph.pop_front();
            }
        }
    }

    /// The details, three to a line.
    fn lines(&self) -> Vec<String> {
        if !self.expanded {
            return Vec::new();
        }
        self.details.chunks(3).map(|c| c.join("  |  ")).collect()
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The "font" setting, scaled for the screen. Everything else is sized from this.
fn text_size(dpi: u32) -> i32 {
    extras::get("font", "15").parse().unwrap_or(15).clamp(11, 40) * dpi.max(96) as i32 / 96
}

unsafe fn font(height: i32) -> HFONT {
    let face = wide("Segoe UI");
    CreateFontW(height, 0, 0, 0, 600, 0, 0, 0, 0, 0, 0, 5, 0, face.as_ptr())
}

unsafe fn width(dc: HDC, text: &str) -> i32 {
    let t = wide(text);
    let mut e: SIZE = std::mem::zeroed();
    GetTextExtentPoint32W(dc, t.as_ptr(), t.len() as i32 - 1, &mut e);
    e.cx
}

/// Width and height the window needs.
pub unsafe fn measure(hwnd: HWND, view: &View) -> (i32, i32) {
    let size = text_size(view.dpi);
    let dc = GetDC(hwnd);
    let f = font(size);
    let old = SelectObject(dc, f);
    let row = size + 8;
    let mut w = width(dc, &view.header) + 20 + 2 * row;
    let mut h = row;
    if view.expanded {
        let lines = view.lines();
        w = lines.iter().map(|l| width(dc, l) + 2 * PAD).fold(w.max(2 * size * 12 + 3 * PAD), i32::max);
        h += lines.len() as i32 * row + NAMES.len() as i32 / 2 * (row + size * 3 + PAD);
    }
    SelectObject(dc, old);
    DeleteObject(f);
    ReleaseDC(hwnd, dc);
    (w, h)
}

/// One centred line, drawn part by part so each can have its own warning colour.
unsafe fn line(dc: HDC, text: &str, mut rc: RECT, in_game: bool) {
    let accent = extras::color("accent", extras::ACCENT);
    rc.left += (rc.right - rc.left - width(dc, text)).max(0) / 2;
    for (i, part) in text.split("  |  ").enumerate() {
        let piece = format!("{}{part}", if i > 0 { "  |  " } else { "" });
        SetTextColor(dc, extras::warning(part, in_game).unwrap_or(accent));
        DrawTextW(dc, wide(&piece).as_ptr(), -1, &mut rc, DT_VCENTER | DT_SINGLELINE);
        rc.left += width(dc, &piece);
    }
}

unsafe fn graph(dc: HDC, index: usize, view: &View, area: RECT, row: i32) {
    let values = &view.graphs[index];
    let (name, unit) = NAMES[index];
    let now = values.back().copied().flatten().map_or("--".into(), |v| {
        let decimals = if index == FRAME_TIME || index == VRAM { 1 } else { 0 };
        format!("{v:.decimals$}{unit}")
    });
    let title = RECT { bottom: area.top + row, ..area };
    line(dc, &format!("{name} {now}"), title, false);

    let plot = RECT { top: area.top + row, ..area };
    let frame = CreateSolidBrush(0x0050_5050);
    FrameRect(dc, &plot, frame);
    DeleteObject(frame);

    // Percentages and temperatures run 0-100; FPS and frame time scale to what was seen.
    let seen = |least: f32| values.iter().flatten().fold(least, |a, &b| a.max(b));
    let top = match index {
        0 => seen(60.0) * 1.1,
        FRAME_TIME => seen(33.3) * 1.1,
        VRAM => view.vram_total.max(seen(1.0)),
        _ => 100.0,
    };
    let pen = CreatePen(PS_SOLID, 2, extras::color("accent", extras::ACCENT));
    let old = SelectObject(dc, pen);
    let (w, h) = (plot.right - plot.left - 4, plot.bottom - plot.top - 4);
    let mut drawing = false;
    for (i, value) in values.iter().enumerate() {
        let Some(v) = value else {
            drawing = false;
            continue;
        };
        // The newest sample sits on the right.
        let age = (values.len() - 1 - i) as i32;
        let x = plot.right - 2 - age * w / (HISTORY as i32 - 1);
        let y = plot.bottom - 2 - (v.clamp(0.0, top) / top * h as f32) as i32;
        if drawing {
            LineTo(dc, x, y);
        } else {
            MoveToEx(dc, x, y, std::ptr::null_mut());
            drawing = true;
        }
    }
    SelectObject(dc, old);
    DeleteObject(pen);
}

/// Draws the whole overlay into `rc`.
pub unsafe fn draw(dc: HDC, rc: RECT, view: &View) {
    let bg = CreateSolidBrush(extras::color("background", extras::BACKGROUND));
    FillRect(dc, &rc, bg);
    DeleteObject(bg);

    let size = text_size(view.dpi);
    let row = size + 8;
    let side = row - 6;
    DrawIconEx(dc, 6, 3, extras::icon(side), side, side, 0, std::ptr::null_mut(), DI_NORMAL);
    DrawIconEx(dc, rc.right - side - 6, 3, extras::icon(side), side, side, 0, std::ptr::null_mut(), DI_NORMAL);
    let f = font(size);
    let old = SelectObject(dc, f);
    SetBkMode(dc, 1); // transparent
    let header = RECT { left: side + 6, top: 0, right: rc.right - side - 6, bottom: row };
    line(dc, &view.header, header, view.in_game);

    if view.expanded {
        let mut y = row;
        for text in view.lines() {
            line(dc, &text, RECT { left: 0, top: y, right: rc.right, bottom: y + row }, view.in_game);
            y += row;
        }
        let (gw, gh) = (size * 12, row + size * 3);
        let left = (rc.right - 2 * gw - PAD) / 2;
        for i in 0..NAMES.len() {
            let x = left + (i as i32 % 2) * (gw + PAD);
            let top = y + (i as i32 / 2) * (gh + PAD);
            graph(dc, i, view, RECT { left: x, top, right: x + gw, bottom: top + gh }, row);
        }
    }
    SelectObject(dc, old);
    DeleteObject(f);
}
