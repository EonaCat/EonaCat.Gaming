use std::{fs, io::Write, path::PathBuf, sync::Mutex, time::*};
use windows_sys::Win32::{Foundation::*, System::Threading::{GetSystemTimes, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE}, UI::{Shell::*, WindowsAndMessaging::*}};

/// %LOCALAPPDATA%\EonaCat\EonaCat.Gaming holds the settings, logs and summaries.
pub fn file(name: &str) -> PathBuf {
    let env = |key: &str| PathBuf::from(std::env::var_os(key).unwrap_or_default());
    let dir = env("LOCALAPPDATA").join("EonaCat").join("EonaCat.Gaming");
    if !dir.exists() {
        let _ = fs::create_dir_all(env("LOCALAPPDATA").join("EonaCat"));
        // Bring along the files an earlier version kept in %APPDATA%.
        let _ = fs::rename(env("APPDATA").join("EonaCat.Gaming"), &dir);
        let _ = fs::create_dir_all(&dir);
    }
    dir.join(name)
}

const DEFAULTS: &str = "# position: top-center, top-left, top-right, bottom-center, bottom-left, bottom-right\r\nposition=top-center\r\n# monitor (overlay only): auto (the screen with the game), primary, or 1, 2, 3... from left to right\r\nmonitor=auto\r\nfont=15\r\n# hints: on or off (GPU limit / CPU limit)\r\nhints=off\r\n# warnings: on colours low FPS (in games) and a hot GPU\r\nwarnings=off\r\ntarget_fps=60\r\nwarn_temp=85\r\n# summary: notification after each game\r\nsummary=on\r\n# ping: on or off (detailed view, to ping_host)\r\nping=on\r\nping_host=1.1.1.1\r\n# hotkey: F1-F12, used with Alt: FPS only, detailed, hidden\r\nhotkey=F12\r\n# Add lines like these:\r\n# game=mygame.exe\r\n# notgame=player.exe\r\n";

/// Writes the default logo place back into the config file.
pub fn reset_logo_position() {
    let path = file("config.txt");
    let Ok(text) = fs::read_to_string(&path) else { return };
    let lines: String = text.lines().map(|line| {
        let key = line.split_once('=').map_or(String::new(), |l| l.0.trim().to_lowercase());
        let line = match key.as_str() {
            "logo_position" => "logo_position=bottom-right",
            "logo_x" => "logo_x=0",
            "logo_y" => "logo_y=0",
            _ => line,
        };
        format!("{line}\r\n")
    }).collect();
    let _ = fs::write(path, lines);
}

/// Adds the logo settings to the config file if it lacks them.
pub fn add_new_settings() {
    settings(); // writes the file on a first run
    let path = file("config.txt");
    let Ok(text) = fs::read_to_string(&path) else { return };
    // The logo can no longer be turned off: drop that setting if it is there.
    if text.lines().any(|l| l.starts_with("logo=")) {
        let kept: String = text.lines()
            .filter(|l| !l.starts_with("logo=") && !l.starts_with("# logo:"))
            .map(|l| format!("{l}\r\n"))
            .collect();
        let _ = fs::write(&path, kept);
    }
    if !text.contains("logo_transparency") {
        let _ = fs::write(&path, format!("{}\r\n{LOGO_DEFAULTS}", text.trim_end()));
    }
    // Read again: the file may just have changed.
    let Ok(text) = fs::read_to_string(&path) else { return };
    if !text.lines().any(|l| l.starts_with("monitor=")) {
        let _ = fs::write(path, format!("{}\r\n{MONITOR_DEFAULTS}", text.trim_end()));
    }
}

const MONITOR_DEFAULTS: &str = "# monitor (overlay only): auto (the screen with the game), primary, or 1, 2, 3... from left to right\r\nmonitor=auto\r\n";

const LOGO_DEFAULTS: &str = "# logo_position: bottom-right, bottom-left, top-right, top-left\r\nlogo_position=bottom-right\r\n# logo_x, logo_y: pixels to move it inwards from that corner\r\nlogo_x=0\r\nlogo_y=0\r\n# logo_transparency: 0 (solid) to 95 (faintest)\r\nlogo_transparency=80\r\n";

pub fn settings() -> Vec<(String, String)> {
    let path = file("config.txt");
    if !path.exists() {
        let _ = fs::write(&path, DEFAULTS);
    }
    fs::read_to_string(path).unwrap_or_default().lines()
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_lowercase()))
        .collect()
}

pub fn get(key: &str, default: &str) -> String {
    settings().into_iter().find(|s| s.0 == key).map_or(default.into(), |s| s.1)
}

/// Some(true) = marked as game, Some(false) = marked as not a game.
pub fn listed(name: &str) -> Option<bool> {
    settings().iter().find(|s| s.1 == name && s.0.ends_with("game")).map(|s| s.0 == "game")
}

pub fn low_1(ms: &[f32]) -> f32 {
    let mut v = ms.to_vec();
    v.sort_by(|a, b| b.total_cmp(a));
    v.truncate((v.len() / 100).max(1));
    1000.0 * v.len() as f32 / v.iter().sum::<f32>()
}

pub struct Session {
    pub name: String,
    pub boosted: bool,
    pub ms: Vec<f32>,
    pub last_stamp: i64,
    pub stats: Stats,
    process: HANDLE, // held open, so a reused pid can't be mistaken for the game
}

impl Session {
    pub fn start(pid: u32, name: &str, last_stamp: i64) -> Option<Self> {
        let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
        // `then`, not `then_some`: dropping a Session closes its handle.
        (!process.is_null()).then(|| Session {
            name: name.into(), boosted: true, ms: vec![], last_stamp, stats: Stats::default(), process,
        })
    }

    pub fn exited(&self) -> bool {
        unsafe { WaitForSingleObject(self.process, 0) == WAIT_OBJECT_0 }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.process) };
    }
}

/// Hardware readings taken while the game is in front and drawing frames.
#[derive(Default)]
pub struct Stats {
    samples: u32,
    core_sum: u64,
    gpu_samples: u32,
    load_sum: u64,
    gpu_limited: u32,
    cpu_limited: u32,
    max_temp: Option<u32>,
    max_vram: Option<f32>, // GB
    max_ram: Option<u64>,  // bytes
}

impl Stats {
    /// `gpu` is the overlay's text, such as "GPU 87% 74°C  VRAM 6.1/8 GB".
    pub fn add(&mut self, gpu: &str, core: u32, ram: Option<u64>) {
        self.samples += 1;
        self.core_sum += core as u64;
        self.max_ram = self.max_ram.max(ram);
        let Some(rest) = gpu.strip_prefix("GPU ") else { return };
        if let Some(load) = rest.split_once('%').and_then(|(l, _)| l.parse::<u32>().ok()) {
            self.gpu_samples += 1;
            self.load_sum += load as u64;
            // The same rule as the overlay's hints.
            if load >= 95 {
                self.gpu_limited += 1;
            } else if load < 80 && core >= 90 {
                self.cpu_limited += 1;
            }
        }
        let temp = rest.split_once("°C").and_then(|(t, _)| t.rsplit(' ').next()?.parse().ok());
        self.max_temp = self.max_temp.max(temp);
        let vram = rest.split_once("VRAM ").and_then(|(_, v)| v.split('/').next()?.parse::<f32>().ok());
        if let Some(v) = vram {
            self.max_vram = Some(self.max_vram.map_or(v, |m| m.max(v)));
        }
    }

    /// (log key, value) for every figure that was measured.
    fn figures(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        let n = self.gpu_samples;
        if n > 0 {
            out.push(("gpu_load", format!("{}%", self.load_sum / n as u64)));
        }
        if let Some(t) = self.max_temp {
            out.push(("gpu_temp", format!("{t}°C")));
        }
        if let Some(v) = self.max_vram {
            out.push(("vram", format!("{v:.1} GB")));
        }
        if self.samples > 0 {
            out.push(("core", format!("{}%", self.core_sum / self.samples as u64)));
        }
        if let Some(r) = self.max_ram {
            out.push(("ram", format!("{:.1} GB", r as f64 / 1_073_741_824.0)));
        }
        if n > 0 {
            out.push(("gpu_limit", format!("{}%", 100 * self.gpu_limited / n)));
            out.push(("cpu_limit", format!("{}%", 100 * self.cpu_limited / n)));
        }
        out
    }
}

/// What the summaries page calls each logged figure.
const LABELS: &[(&str, &str)] = &[
    ("gpu_load", "average GPU load"), ("gpu_temp", "highest GPU temp"), ("vram", "peak VRAM"),
    ("core", "average busiest core"), ("ram", "peak game RAM"),
    ("gpu_limit", "of time GPU limited"), ("cpu_limit", "of time CPU limited"),
];

/// Appends the session to the log and returns a summary compared with last time.
pub fn log(s: &Session) -> Option<String> {
    if s.ms.len() < 100 {
        return None;
    }
    let total: f32 = s.ms.iter().sum();
    let (avg, low) = (1000.0 * s.ms.len() as f32 / total, low_1(&s.ms));
    let path = file("sessions.csv");
    let name = format!("\"{}\"", s.name);
    // Columns after the name: minutes, boost, avg, low (older logs have more).
    let last = fs::read_to_string(&path).unwrap_or_default().lines().rev().find_map(|l| {
        let cols: Vec<&str> = l.split_once(&name)?.1.split(',').collect();
        Some((cols.get(3)?.parse::<f32>().ok()?, cols.get(4)?.parse::<f32>().ok()?))
    });
    let new = !path.exists();
    let figures = s.stats.figures();
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
        if new {
            let _ = writeln!(f, "unix_time,game,minutes,boost,avg_fps,low1_fps");
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        // Extra figures are written as key=value, so older rows stay readable.
        let extra: String = figures.iter().map(|(k, v)| format!(",{k}={v}")).collect();
        let _ = writeln!(f, "{now},{name},{:.1},{},{avg:.0},{low:.0}{extra}", total / 60000.0,
            if s.boosted { "on" } else { "off" });
    }
    report();
    let mut text = format!("{}: {:.0} min\nAverage {avg:.0} FPS, 1% low {low:.0}",
        s.name, total / 60000.0);
    let get = |key: &str| figures.iter().find(|f| f.0 == key).map(|f| f.1.as_str());
    // Builds "label value" pairs on one line, skipping what wasn't measured.
    let mut line = |items: &[(&str, &str)]| {
        let parts: Vec<String> = items.iter().filter_map(|&(k, label)| Some(format!("{label} {}", get(k)?))).collect();
        if !parts.is_empty() {
            text += &format!("\n{}", parts.join(", "));
        }
    };
    line(&[("gpu_load", "GPU"), ("gpu_temp", "max"), ("vram", "VRAM")]);
    line(&[("core", "Core"), ("ram", "RAM")]);
    line(&[("gpu_limit", "GPU limited"), ("cpu_limit", "CPU limited")]);
    if let Some((a, l)) = last {
        text += &format!("\nSince last time: average {:+.0}, 1% low {:+.0}", avg - a, low - l);
    }
    Some(text)
}

/// Shows a Windows notification from the tray icon.
pub unsafe fn notify(hwnd: HWND, text: &str) {
    let mut d: NOTIFYICONDATAW = std::mem::zeroed();
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_INFO;
    let info: Vec<u16> = text.encode_utf16().take(255).collect();
    d.szInfo[..info.len()].copy_from_slice(&info);
    for (to, c) in d.szInfoTitle.iter_mut().zip("EonaCat.Gaming".encode_utf16()) {
        *to = c;
    }
    Shell_NotifyIconW(NIM_MODIFY, &d);
}

/// Red or yellow for a part of the overlay that needs attention.
pub fn warning(part: &str, in_game: bool) -> Option<u32> {
    const RED: u32 = 0x004040FF; // 0x00BBGGRR
    const YELLOW: u32 = 0x0000D7FF;
    if get("warnings", "off") != "on" {
        return None;
    }
    let limit = |key: &str, default: f32| get(key, "").parse().unwrap_or(default);
    if let Some((before, _)) = part.split_once("°C") {
        let temp: f32 = before.rsplit(' ').next()?.parse().ok()?;
        return (temp >= limit("warn_temp", 85.0)).then_some(RED);
    }
    let fps: f32 = part.split_once(" FPS")?.0.parse().ok()?;
    let target = limit("target_fps", 60.0);
    if !in_game || fps >= target {
        None
    } else {
        Some(if fps < target * 0.75 { RED } else { YELLOW })
    }
}

/// CPU load since the previous call.
pub fn cpu() -> u64 {
    static LAST: Mutex<(u64, u64)> = Mutex::new((0, 0));
    let (mut i, mut k, mut u): (FILETIME, FILETIME, FILETIME) = unsafe { std::mem::zeroed() };
    unsafe { GetSystemTimes(&mut i, &mut k, &mut u) };
    let n = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    let (idle, total) = (n(i), n(k) + n(u));
    let mut last = LAST.lock().unwrap();
    let (di, dt) = (idle - last.0, total - last.1);
    *last = (idle, total);
    100 * dt.saturating_sub(di) / dt.max(1)
}

pub unsafe fn tray(hwnd: HWND, message: u32) -> bool {
    let mut d: NOTIFYICONDATAW = std::mem::zeroed();
    d.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = hwnd;
    d.uID = 1;
    d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
    d.uCallbackMessage = WM_APP;
    d.hIcon = icon(GetSystemMetrics(SM_CXSMICON));
    for (to, c) in d.szTip.iter_mut().zip("EonaCat.Gaming".encode_utf16()) {
        *to = c;
    }
    Shell_NotifyIconW(message, &d) != 0
}

/// Shows the tray menu and returns the chosen item (0 = nothing).
pub unsafe fn menu(hwnd: HWND, paused: bool) -> i32 {
    let m = CreatePopupMenu();
    let pause = if paused { "Resume boost" } else { "Pause boost" };
    for (id, text) in [(1, pause), (2, "Show/hide overlay"), (3, "Settings"), (5, "Session summaries"), (4, "Quit")] {
        let w: Vec<u16> = text.encode_utf16().chain([0]).collect();
        AppendMenuW(m, MF_STRING, id, w.as_ptr());
    }
    let mut p: POINT = std::mem::zeroed();
    GetCursorPos(&mut p);
    SetForegroundWindow(hwnd);
    let id = TrackPopupMenu(m, TPM_RETURNCMD, p.x, p.y, 0, hwnd, std::ptr::null());
    DestroyMenu(m);
    id
}

/// RAM in use (working set) by one process, in bytes.
pub fn working_set(pid: u32) -> Option<u64> {
    use windows_sys::Win32::System::{ProcessStatus::*, Threading::*};
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut c: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let size = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        let ok = GetProcessMemoryInfo(h, &mut c, size);
        CloseHandle(h);
        (ok != 0).then_some(c.WorkingSetSize as u64)
    }
}

/// The same figure, ready for the overlay.
pub fn memory(pid: u32) -> String {
    let Some(bytes) = working_set(pid) else { return "RAM --".into() };
    let mb = bytes as f64 / 1_048_576.0;
    if mb < 1024.0 {
        format!("RAM {mb:.0} MB")
    } else {
        format!("RAM {:.1} GB", mb / 1024.0)
    }
}

/// The embedded logo at the requested size.
pub unsafe fn icon(size: i32) -> HICON {
    let module = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
    LoadImageW(module, 1 as *const u16, IMAGE_ICON, size, size, LR_SHARED)
}

/// Whole-PC memory, battery (laptops), session figures and clock.
pub fn details(session: Option<&Session>) -> String {
    use windows_sys::Win32::System::{Power::*, SystemInformation::*};
    let mut out = String::new();
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) != 0 {
            out += &format!("  |  PC RAM {}%", m.dwMemoryLoad);
        }
        let mut p: SYSTEM_POWER_STATUS = std::mem::zeroed();
        if GetSystemPowerStatus(&mut p) != 0 && p.BatteryFlag & 128 == 0 && p.BatteryLifePercent <= 100 {
            let plug = if p.ACLineStatus == 1 { " (plugged in)" } else { "" };
            out += &format!("  |  Battery {}%{plug}", p.BatteryLifePercent);
        }
        if let Some(s) = session.filter(|s| !s.ms.is_empty()) {
            let total: f32 = s.ms.iter().sum();
            out += &format!("  |  Avg {:.0}  {:.0} min", 1000.0 * s.ms.len() as f32 / total, total / 60000.0);
        }
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        out += &format!("  |  {:02}:{:02}", t.wHour, t.wMinute);
    }
    out
}

include!(concat!(env!("OUT_DIR"), "/palette.rs"));

/// A "#rrggbb" colour from the settings, or the logo's colour.
pub fn color(key: &str, default: u32) -> u32 {
    u32::from_str_radix(get(key, "").trim_start_matches('#'), 16)
        .map_or(default, |rgb| (rgb & 0xFF) << 16 | (rgb & 0xFF00) | rgb >> 16 & 0xFF)
}

/// Rebuilds summaries.html with the last 10 sessions; older ones roll off.
pub fn report() -> PathBuf {
    let css = |c: u32| format!("#{:02x}{:02x}{:02x}", c & 255, c >> 8 & 255, c >> 16 & 255);
    let (accent, back) = (css(color("accent", ACCENT)), css(color("background", BACKGROUND)));
    let csv = fs::read_to_string(file("sessions.csv")).unwrap_or_default();
    let cards: String = csv.lines().skip(1).collect::<Vec<_>>().iter().rev().take(10)
        .filter_map(|line| {
            let (time, rest) = line.split_once(",\"")?;
            let (game, rest) = rest.split_once("\",")?;
            let c: Vec<&str> = rest.split(',').collect();
            let time: u64 = time.parse().ok()?;
            let game = game.replace('&', "&amp;").replace('<', "&lt;");
            let extra: String = c.iter().filter_map(|col| {
                let (key, value) = col.split_once('=')?;
                let label = LABELS.iter().find(|l| l.0 == key)?.1;
                Some(format!("<p><b>{value}</b>{label}</p>"))
            }).collect();
            Some(format!(
                "<section><h2>{game}</h2><small data-t=\"{time}\"></small><div>\
                 <p><b>{}</b>average FPS</p><p><b>{}</b>1% low</p>\
                 <p><b>{}</b>minutes</p><p><b>{}</b>boost</p>{extra}</div></section>",
                c.get(2)?, c.get(3)?, c.first()?, c.get(1)?))
        })
        .collect();
    let cards = if cards.is_empty() { "<p>No sessions yet. Play a game first.</p>".into() } else { cards };
    let html = format!(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\">\
         <title>EonaCat.Gaming sessions</title><style>\
         body{{font:15px 'Segoe UI',sans-serif;background:{back};color:#eee;max-width:720px;margin:32px auto;padding:0 16px}}\
         h1{{color:{accent}}}h2{{margin:0;font-size:18px}}small{{color:#999}}\
         section{{border:1px solid #ffffff22;border-left:4px solid {accent};border-radius:10px;padding:14px 18px;margin:12px 0}}\
         div{{display:flex;flex-wrap:wrap;gap:28px}}p{{margin:10px 0 0;color:#999}}\
         b{{display:block;font-size:24px;color:{accent}}}</style>\
         <h1>Last 10 game sessions</h1>{cards}\
         <script>for(const e of document.querySelectorAll('[data-t]'))\
         e.textContent=new Date(e.dataset.t*1000).toLocaleString()</script>");
    let path = file("summaries.html");
    let _ = fs::write(&path, html);
    path
}
