#![windows_subsystem = "windows"]

mod corner;
mod extras;
mod gpu;
mod monitor;
mod net;
mod panel;
use ferrisetw::{provider::Provider, trace::UserTrace, EventRecord, SchemaLocator};
use std::collections::{HashMap, VecDeque};
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows_sys::Win32::{
    Foundation::*, Graphics::Gdi::*, System::LibraryLoader::GetModuleHandleW,
    System::Threading::*, UI::Input::KeyboardAndMouse::GetAsyncKeyState,
    UI::WindowsAndMessaging::*, UI::Shell::{NIM_ADD, NIM_DELETE}, UI::HiDpi::*,
};

const DXGI: u128 = 0xCA11C036_0102_4A2D_A6AD_F03CFED5D3C9;
const D3D9: u128 = 0x783ACA0A_790E_4D7F_8451_AA850511C6B9;
const HIGH_PERF: &str = "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c";
const SESSION: &str = "EonaCat.GamingTrace";

/// Per process: event timestamps (100 ns units) and when the last one arrived.
type Frames = Arc<Mutex<HashMap<u32, (VecDeque<i64>, Instant)>>>;

#[derive(Default)]
struct App {
    paused: bool,
    tray: bool,
    sessions: HashMap<u32, extras::Session>, // one per game process still running
    gpu: Arc<Mutex<String>>,
    notice: Option<String>,
    view: panel::View,
    frames: Frames,
    mode: u8, // HIDDEN, FPS_ONLY or DETAILED
    cpu: u64,
    graphed: i64, // newest frame already in the frame time graph
    key_was_down: bool,
    ticks: u32,
    boosted: Option<(u32, u32)>, // pid, original priority class
    plan: Option<String>,        // power plan to restore
    last_game: Option<Instant>,
    lowered: Vec<u32>,           // background apps turned down
    gpu_done: std::collections::HashSet<String>,
    game: Option<(isize, u32, String)>, // window, pid and path of the last game in front
}

thread_local!(static APP: std::cell::RefCell<App> = Default::default());

const HIDDEN: u8 = 0;
const FPS_ONLY: u8 = 1;
const DETAILED: u8 = 2;

/// The overlay is on unless you turned it off; this remembers your choice.
fn save_visible(visible: bool) {
    let off = extras::file("overlay-off");
    let _ = if visible { std::fs::remove_file(off) } else { std::fs::write(off, "") };
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Runs a system tool without flashing a console window.
fn run(exe: &str, args: &[&str]) -> String {
    Command::new(exe)
        .args(args)
        .creation_flags(0x0800_0000)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default()
}

fn active_power_plan() -> Option<String> {
    run("powercfg", &["/getactivescheme"])
        .split_whitespace()
        .find(|w| w.len() == 36 && w.matches('-').count() == 4)
        .map(String::from)
}

fn start_trace(frames: Frames) -> Option<UserTrace> {
    // Clear a session left behind by a crash or forced kill.
    run("logman", &["stop", SESSION, "-ets"]);

    let provider = |guid: u128, ids: &'static [u16]| {
        let frames = frames.clone();
        Provider::by_guid(guid)
            .add_callback(move |r: &EventRecord, _: &SchemaLocator| {
                if !ids.contains(&r.event_id()) {
                    return;
                }
                let now = r.raw_timestamp();
                let mut map = frames.lock().unwrap();
                let e = map
                    .entry(r.process_id())
                    .or_insert_with(|| (VecDeque::new(), Instant::now()));
                e.0.push_back(now);
                e.1 = Instant::now();
                // Keep a one second window.
                while e.0.front().is_some_and(|t| now - t > 100_000_000) {
                    e.0.pop_front();
                }
            })
            .build()
    };

    UserTrace::new()
        .named(SESSION.to_string())
        .enable(provider(DXGI, &[42, 55])) // Present, Present1
        .enable(provider(D3D9, &[1])) // Present
        .start_and_process()
        .ok()
}

/// Full-screen programs that are not games. Add your own here (lowercase).
const NOT_GAMES: &[&str] = &[
    "explorer.exe", "chrome.exe", "msedge.exe", "firefox.exe", "brave.exe", "opera.exe",
    "vlc.exe", "mpc-hc64.exe", "powerpnt.exe", "applicationframehost.exe",
];

/// Background apps that yield to the game. Add your own here (lowercase).
const BACKGROUND: &[&str] = &[
    "onedrive.exe", "dropbox.exe", "googledrivefs.exe", "ms-teams.exe",
    "phoneexperiencehost.exe", "adobearm.exe", "creative cloud.exe",
];
const GPU_KEY: &str = r"HKCU\Software\Microsoft\DirectX\UserGpuPreferences";

/// Moves a process from one priority class to another, and only from that one.
unsafe fn shift(pid: u32, from: u32, to: u32) -> bool {
    let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h.is_null() {
        return false;
    }
    let ok = GetPriorityClass(h) == from && SetPriorityClass(h, to) != 0;
    CloseHandle(h);
    ok
}

fn lower_background(app: &mut App) {
    // Each line looks like "name.exe","1234",...
    for line in run("tasklist", &["/fo", "csv", "/nh"]).lines() {
        let mut cols = line.split("\",\"");
        let name = cols.next().unwrap_or("").trim_start_matches('"').to_lowercase();
        let pid = cols.next().and_then(|p| p.parse::<u32>().ok());
        if let Some(pid) = pid.filter(|_| BACKGROUND.contains(&name.as_str())) {
            if unsafe { shift(pid, NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS) } {
                app.lowered.push(pid);
            }
        }
    }
}

/// Asks Windows to use the fast GPU for this game from its next launch.
/// A choice that already exists is left alone.
fn prefer_fast_gpu(app: &mut App, path: &str) {
    if !app.gpu_done.insert(path.to_string()) {
        return;
    }
    if !run("reg", &["query", GPU_KEY, "/v", path]).is_empty() {
        return;
    }
    // Record it first, so the uninstaller can always remove it.
    let Ok(exe) = std::env::current_exe() else { return };
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(exe.with_file_name("gpu-added.txt"));
    if log.and_then(|mut f| std::io::Write::write_all(&mut f, format!("{path}\r\n").as_bytes())).is_ok() {
        run("reg", &["add", GPU_KEY, "/v", path, "/t", "REG_SZ", "/d", "GpuPreference=2;", "/f"]);
    }
}

/// A game is a borderless window covering its whole monitor that isn't listed above.
unsafe fn game_path(hwnd: HWND, pid: u32) -> Option<String> {
    let mut win: RECT = std::mem::zeroed();
    let mut mon: MONITORINFO = std::mem::zeroed();
    mon.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetWindowRect(hwnd, &mut win) == 0
        || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mon) == 0
    {
        return None;
    }
    let m = mon.rcMonitor;
    let covers = win.left <= m.left && win.top <= m.top
        && win.right >= m.right && win.bottom >= m.bottom;
    let titled = GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION;
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
    if h.is_null() {
        return None;
    }
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
    CloseHandle(h);
    let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
    let name = path.rsplit('\\').next().unwrap_or("");
    (ok != 0 && extras::listed(name).unwrap_or(covers && !titled && !NOT_GAMES.contains(&name))).then(|| path.clone())
}

/// The game to act on, as (pid, path): the one in front, or else one still showing
/// on another screen while you use something next to it.
unsafe fn current_game(app: &mut App) -> (u32, Option<String>) {
    let front = GetForegroundWindow();
    let mut pid = 0;
    GetWindowThreadProcessId(front, &mut pid);
    if let Some(path) = game_path(front, pid) {
        app.game = Some((front as isize, pid, path.clone()));
        return (pid, Some(path));
    }
    if let Some((window, game_pid, path)) = &app.game {
        let window = *window as HWND;
        let mut owner = 0;
        GetWindowThreadProcessId(window, &mut owner);
        // A minimized or covered-over game no longer counts.
        let beside = owner == *game_pid
            && IsWindowVisible(window) != 0
            && IsIconic(window) == 0
            && MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST)
                != MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST);
        if beside && game_path(window, *game_pid).is_some() {
            return (*game_pid, Some(path.clone()));
        }
    }
    (pid, None)
}

/// The screen the last game is on; null once its window is gone.
unsafe fn game_monitor(app: &App) -> HMONITOR {
    match &app.game {
        Some((window, ..)) if IsWindow(*window as HWND) != 0 => {
            MonitorFromWindow(*window as HWND, MONITOR_DEFAULTTONEAREST)
        }
        _ => null_mut(),
    }
}

/// High performance while gaming; the old plan returns 15 s after leaving.
fn power(app: &mut App, game: bool) {
    if game {
        app.last_game = Some(Instant::now());
        if app.plan.is_none() {
            app.plan = active_power_plan();
            if let Some(plan) = &app.plan {
                let _ = std::fs::write(extras::file("restore.txt"), plan);
            }
            run("powercfg", &["/setactive", HIGH_PERF]);
            lower_background(app);
        }
    } else if app.last_game.is_some_and(|t| t.elapsed().as_secs() >= 15) {
        restore_plan(app);
    }
}

fn restore_plan(app: &mut App) {
    if let Some(plan) = app.plan.take() {
        run("powercfg", &["/setactive", &plan]);
        let _ = std::fs::remove_file(extras::file("restore.txt"));
    }
    for pid in app.lowered.drain(..) {
        unsafe { shift(pid, BELOW_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS) };
    }
    app.last_game = None;
}

/// Logs a finished session. One too short to count leaves any waiting notice alone.
fn end_session(app: &mut App, pid: u32) {
    if let Some(text) = app.sessions.remove(&pid).and_then(|s| extras::log(&s)) {
        app.notice = Some(text);
    }
}

/// Collects frame times and builds the overlay text.
fn update_text(app: &mut App, pid: u32, path: Option<&str>, sample: bool) {
    let (stamps, fresh): (Vec<i64>, bool) = app.frames.lock().unwrap().get(&pid)
        .map_or((vec![], false), |(q, seen)| (q.iter().copied().collect(), seen.elapsed().as_secs() < 2));
    // A session ends only when its process does, not when you switch away.
    let exited: Vec<u32> = app.sessions.iter().filter(|(_, s)| s.exited()).map(|(&pid, _)| pid).collect();
    for old in exited {
        end_session(app, old);
    }
    if let Some(path) = path {
        if !app.sessions.contains_key(&pid) {
            let name = path.rsplit('\\').next().unwrap_or("");
            let last = stamps.last().copied().unwrap_or(0);
            if let Some(s) = extras::Session::start(pid, name, last) {
                app.sessions.insert(pid, s);
            }
        }
        if let Some(s) = app.sessions.get_mut(&pid) {
            s.boosted &= !app.paused;
            if fresh {
                let core = gpu::CORE.load(std::sync::atomic::Ordering::Relaxed);
                s.stats.add(&app.gpu.lock().unwrap(), core, extras::working_set(pid));
            }
            for w in stamps.windows(2) {
                if w[1] > s.last_stamp && w[1] - w[0] < 10_000_000 {
                    s.ms.push((w[1] - w[0]) as f32 / 10_000.0);
                }
            }
            s.last_stamp = stamps.last().copied().unwrap_or(s.last_stamp);
        }
    }

    let ms: Vec<f32> = stamps.windows(2).map(|w| (w[1] - w[0]) as f32 / 10_000.0).collect();
    let end = stamps.last().copied().unwrap_or(0);
    let recent = stamps.iter().filter(|t| end - **t <= 10_000_000).count();
    let fps = match stamps.iter().rev().nth(recent.saturating_sub(1)) {
        Some(&start) if fresh && recent > 1 && end > start => Some((recent - 1) as f64 * 1e7 / (end - start) as f64),
        _ => None,
    };
    let gpu_text = app.gpu.lock().unwrap().clone();
    let core = gpu::CORE.load(std::sync::atomic::Ordering::Relaxed);
    let load: Option<u32> = gpu_text.strip_prefix("GPU ").and_then(|t| t.split('%').next()?.parse().ok());
    let temp: Option<f32> = gpu_text.split_once("°C").and_then(|(t, _)| t.rsplit(' ').next()?.parse().ok());
    // Graphs record in every mode, so they are already filled when opened.
    if sample {
        app.cpu = extras::cpu();
        // The slowest frame since the last reading, so short hitches stay visible.
        let slowest = stamps.windows(2)
            .filter(|w| w[1] > app.graphed && w[1] - w[0] < 10_000_000)
            .map(|w| (w[1] - w[0]) as f32 / 10_000.0)
            .reduce(f32::max);
        app.graphed = end.max(app.graphed);
        // "VRAM used/total GB"
        let vram = gpu_text.split_once("VRAM ")
            .and_then(|(_, v)| v.strip_suffix(" GB")?.split_once('/'))
            .and_then(|(used, total)| Some((used.parse::<f32>().ok()?, total.parse::<f32>().ok()?)));
        app.view.vram_total = vram.map_or(0.0, |v| v.1);
        app.view.record([
            fps.map(|f| f as f32), slowest.filter(|_| fresh), Some(app.cpu as f32),
            load.map(|l| l as f32), temp, vram.map(|v| v.0),
        ]);
    }

    let mut details: Vec<String> = Vec::new();
    if let Some(f) = fps {
        details.push(format!("1% {:.0}", extras::low_1(&ms)));
        details.push(format!("{:.1} ms", 1000.0 / f));
    }
    // CPU, GPU load and temperature are shown by their graphs.
    details.push(format!("core {core}%"));
    if let Some((_, vram)) = gpu_text.split_once("VRAM ") {
        details.push(format!("VRAM {vram}"));
    }
    details.push(extras::memory(pid));
    let read = |value: &std::sync::atomic::AtomicU32| value.load(std::sync::atomic::Ordering::Relaxed);
    let (clock, watts, power) = (read(&gpu::CLOCK), read(&gpu::WATTS), read(&gpu::POWER));
    if clock > 0 {
        details.push(format!("GPU clock {clock} MHz"));
    }
    if watts > 0 {
        details.push(format!("GPU power {:.0} W", watts as f32 / 10.0));
    } else if power > 0 {
        details.push(format!("GPU power {:.0}%", power as f32 / 10.0));
    }
    net::WANTED.store(path.is_some() || app.mode == DETAILED, std::sync::atomic::Ordering::Relaxed);
    if let Some(ms) = net::ping() {
        details.push(format!("ping {ms} ms"));
    }
    details.extend(extras::details(app.sessions.get(&pid)).split("  |  ").filter(|p| !p.is_empty()).map(String::from));
    // A rough hint, only while a game is drawing frames.
    if path.is_some() && fresh && extras::get("hints", "off") == "on" {
        match load {
            Some(gpu) if gpu >= 95 => details.push("GPU limit".into()),
            Some(gpu) if gpu < 80 && core >= 90 => details.push("CPU limit".into()),
            _ => {}
        }
    }

    app.view.in_game = path.is_some();
    app.view.expanded = app.mode == DETAILED;
    app.view.details = details;
    if app.view.header != "RUN AS ADMIN" {
        app.view.header = fps.map_or("-- FPS".into(), |f| format!("{f:.0} FPS"));
    }
}

/// Sizes the overlay to fit its contents and moves it to the chosen corner of a screen.
unsafe fn place(hwnd: HWND, view: &mut panel::View, game: HMONITOR) {
    let Some(screen) = monitor::target(game) else { return };
    view.dpi = screen.dpi;
    let (w, h) = panel::measure(hwnd, view);
    let corner = extras::get("position", "top-center");
    let scale = |v: i32| v * screen.dpi as i32 / 96;
    let area = screen.area;
    let x = if corner.ends_with("right") {
        area.right - w - scale(8)
    } else if corner.ends_with("left") {
        area.left + scale(8)
    } else {
        area.left + (area.right - area.left - w) / 2
    };
    let y = if corner.starts_with("bottom") { area.bottom - h - scale(48) } else { area.top + scale(8) };
    SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE);
    SetWindowRgn(hwnd, CreateRoundRectRgn(0, 0, w, h, scale(8), scale(8)), 1);
}

/// Gives the focused app above-normal priority and restores the previous one.
fn boost(app: &mut App, pid: u32) {
    if app.boosted.map(|b| b.0) == Some(pid) {
        return;
    }
    unsafe {
        let set = |pid: u32, class: u32| -> Option<u32> {
            let access = PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION;
            let h = OpenProcess(access, 0, pid);
            if h.is_null() {
                return None;
            }
            let old = GetPriorityClass(h);
            // Only raise normal processes; always allow restoring.
            if class != ABOVE_NORMAL_PRIORITY_CLASS || old == NORMAL_PRIORITY_CLASS {
                SetPriorityClass(h, class);
            }
            CloseHandle(h);
            Some(old)
        };
        if let Some((old_pid, class)) = app.boosted.take() {
            set(old_pid, class);
        }
        if pid != 0 {
            app.boosted = set(pid, ABOVE_NORMAL_PRIORITY_CLASS).map(|old| (pid, old));
        }
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let down = |vk: i32| GetAsyncKeyState(vk) < 0;
            let key = extras::get("hotkey", "f12").trim_start_matches('f').parse::<i32>().unwrap_or(12);
            let f12 = down(0x6F + key.clamp(1, 12)) && down(0x12); // Alt + hotkey
            if f12 && down(0x11) {
                DestroyWindow(hwnd); // Ctrl + Alt + F12 quits
                return 0;
            }
            let (toggled, mode, redraw) = APP.with(|a| {
                let mut a = a.borrow_mut();
                let toggled = f12 && !a.key_was_down;
                a.key_was_down = f12;
                // Each press: FPS only -> detailed -> hidden -> FPS only.
                if toggled {
                    a.mode = match a.mode {
                        FPS_ONLY => DETAILED,
                        DETAILED => HIDDEN,
                        _ => FPS_ONLY,
                    };
                }
                a.ticks += 1;
                let sample = a.ticks % 10 == 0;
                let redraw = sample || toggled;
                if redraw {
                    let (pid, path) = current_game(&mut a);
                    let game = path.is_some() && !a.paused;
                    if let Some(path) = path.as_ref().filter(|_| game) {
                        prefer_fast_gpu(&mut a, path);
                    }
                    boost(&mut a, if game { pid } else { 0 });
                    if !a.paused {
                        power(&mut a, game);
                    }
                    update_text(&mut a, pid, path.as_deref(), sample);
                    let screen = game_monitor(&a);
                    place(hwnd, &mut a.view, screen);
                    if a.ticks % 100 == 0 {
                        if !a.tray {
                            a.tray = extras::tray(hwnd, NIM_ADD);
                        }
                    }
                }
                (toggled, a.mode, redraw)
            });
            if toggled {
                ShowWindow(hwnd, if mode != HIDDEN { SW_SHOWNOACTIVATE } else { SW_HIDE });
                save_visible(mode != HIDDEN);
            }
            if let Some(text) = APP.with(|a| a.borrow_mut().notice.take()) {
                if extras::get("summary", "on") == "on" {
                    extras::notify(hwnd, &text);
                }
            }
            if redraw {
                corner::update();
            }
            if mode != HIDDEN && redraw {
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut rc: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut rc);
            let view = APP.with(|a| a.borrow().view.clone());
            // Drawn off screen first, so the graphs don't flicker.
            let memory = CreateCompatibleDC(dc);
            let bitmap = CreateCompatibleBitmap(dc, rc.right, rc.bottom);
            let old = SelectObject(memory, bitmap);
            panel::draw(memory, rc, &view);
            BitBlt(dc, 0, 0, rc.right, rc.bottom, memory, 0, 0, SRCCOPY);
            SelectObject(memory, old);
            DeleteObject(bitmap);
            DeleteDC(memory);
            EndPaint(hwnd, &ps);
            0
        }
        WM_APP if lp as u32 == WM_RBUTTONUP || lp as u32 == WM_LBUTTONUP => {
            let paused = APP.with(|a| a.borrow().paused);
            match extras::menu(hwnd, paused) {
                1 => APP.with(|a| {
                    let mut a = a.borrow_mut();
                    a.paused = !paused;
                    boost(&mut a, 0);
                    restore_plan(&mut a);
                }),
                2 => {
                    let visible = APP.with(|a| {
                        let mut a = a.borrow_mut();
                        a.mode = if a.mode == HIDDEN { FPS_ONLY } else { HIDDEN };
                        a.mode != HIDDEN
                    });
                    ShowWindow(hwnd, if visible { SW_SHOWNOACTIVATE } else { SW_HIDE });
                    save_visible(visible);
                }
                3 => {
                    extras::settings();
                    let _ = Command::new("notepad").arg(extras::file("config.txt")).spawn();
                }
                5 => {
                    // Explorer opens it in your browser without admin rights.
                    let _ = Command::new("explorer").arg(extras::report()).spawn();
                }
                4 => {
                    DestroyWindow(hwnd);
                }
                _ => {}
            }
            0
        }
        WM_DESTROY => {
            extras::tray(hwnd, NIM_DELETE);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

fn main() {
    // Real pixels on every screen, whatever each one's display scaling is.
    // Must come before any window or coordinate call.
    unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    extras::add_new_settings();
    // Crash recovery: restore the plan a previous run never put back.
    if let Ok(plan) = std::fs::read_to_string(extras::file("restore.txt")) {
        run("powercfg", &["/setactive", plan.trim()]);
        let _ = std::fs::remove_file(extras::file("restore.txt"));
    }
    let gpu = Arc::new(Mutex::new(String::new()));
    let out = gpu.clone();
    std::thread::spawn(move || {
    // NVIDIA cards answer nvidia-smi; everything else uses Windows counters.
    loop {
        let query = ["--query-gpu=utilization.gpu,temperature.gpu,memory.used,memory.total,clocks.gr,power.draw", "--format=csv,noheader,nounits"];
        let text = run("nvidia-smi", &query);
        let v: Vec<&str> = text.lines().next().unwrap_or("").split(", ").collect();
        let [load, temp, vram, total, clock, watts] = v[..] else { break };
        // Some cards answer "[N/A]" for the last two; that reads as not reported.
        let tenths = |t: &str, scale: f32| (t.trim().parse::<f32>().unwrap_or(0.0) * scale) as u32;
        gpu::CLOCK.store(tenths(clock, 1.0), std::sync::atomic::Ordering::Relaxed);
        gpu::WATTS.store(tenths(watts, 10.0), std::sync::atomic::Ordering::Relaxed);
        *out.lock().unwrap() = format!("GPU {load}% {temp}°C  VRAM {:.1}/{:.0} GB", vram.trim().parse::<f32>().unwrap_or(0.0) / 1024.0, total.trim().parse::<f32>().unwrap_or(0.0) / 1024.0);
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    gpu::watch(&out);
    });
    std::thread::spawn(gpu::watch_core);
    std::thread::spawn(net::watch);
    let frames = Frames::default();
    let trace = start_trace(frames.clone());
    APP.with(|a| {
        let mut a = a.borrow_mut();
        a.frames = frames;
        a.gpu = gpu;
        a.mode = if extras::file("overlay-off").exists() { HIDDEN } else { FPS_ONLY };
        if a.view.header.is_empty() {
            a.view.header = "-- FPS".into();
        }
        if trace.is_none() {
            a.view.header = "RUN AS ADMIN".into();
        }
    });

    unsafe {
        let class = wide("EonaCat.GamingOverlay");
        let instance = GetModuleHandleW(null());
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wndproc);
        wc.hInstance = instance;
        wc.hIcon = extras::icon(32);
        wc.lpszClassName = class.as_ptr();
        RegisterClassW(&wc);

        let ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TRANSPARENT
            | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(
            ex, class.as_ptr(), class.as_ptr(), WS_POPUP,
            16, 16, 190, 52,
            null_mut(), null_mut(), instance, null(),
        );
        SetLayeredWindowAttributes(hwnd, 0, 170, LWA_ALPHA);
        APP.with(|a| place(hwnd, &mut a.borrow_mut().view, null_mut()));
        ChangeWindowMessageFilterEx(hwnd, WM_APP, MSGFLT_ALLOW, null_mut());
        if APP.with(|a| a.borrow().mode != HIDDEN) {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        corner::update();
        SetTimer(hwnd, 1, 50, None);

        let mut msg: MSG = std::mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    }

    // Undo the tweaks.
    APP.with(|a| {
        let mut a = a.borrow_mut();
        // Save what was measured; no popup when quitting.
        let running: Vec<u32> = a.sessions.keys().copied().collect();
        for pid in running {
            end_session(&mut a, pid);
        }
        boost(&mut a, 0);
        restore_plan(&mut a);
    });
    drop(trace);
}
