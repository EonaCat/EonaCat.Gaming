//! GPU figures from Windows itself, for AMD, Intel and any card without nvidia-smi.
use std::{collections::HashMap, ffi::c_void, mem::{size_of, zeroed}, ptr::null, sync::Mutex, time::Duration};
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use windows_sys::Win32::System::Performance::*;

#[repr(C)]
#[derive(Clone, Copy)]
struct Adapter { handle: u32, luid: [u32; 2], sources: u32, precise: i32 }
#[repr(C)]
struct Enum { count: u32, adapters: *mut Adapter }
#[repr(C)]
struct Query { handle: u32, kind: u32, data: *mut c_void, size: u32 }
#[repr(C)]
struct PerfData { index: u32, memory: [u64; 5], fan: u32, power: u32, deci_celsius: u32, state: u8 }
#[repr(C)]
struct NodeData { node: u32, index: u32, frequency: [u64; 3], voltage: [u32; 3], latency: u64 }

/// Core clock in MHz; 0 = not reported.
pub static CLOCK: AtomicU32 = AtomicU32::new(0);
/// Power draw in tenths of a watt (NVIDIA); 0 = not reported.
pub static WATTS: AtomicU32 = AtomicU32::new(0);
/// Power draw in tenths of a percent of the card's limit (other cards); 0 = not reported.
pub static POWER: AtomicU32 = AtomicU32::new(0);

#[link(name = "gdi32")]
extern "system" {
    fn D3DKMTEnumAdapters2(e: *mut Enum) -> i32;
    fn D3DKMTQueryAdapterInfo(q: *const Query) -> i32;
    fn D3DKMTCloseAdapter(handle: *const u32) -> i32;
}

/// (hottest adapter in °C, largest dedicated VRAM in bytes); 0 = not reported.
unsafe fn adapters() -> (u32, u64) {
    let mut list: [Adapter; 16] = zeroed();
    let mut e = Enum { count: 16, adapters: list.as_mut_ptr() };
    if D3DKMTEnumAdapters2(&mut e) != 0 {
        return (0, 0);
    }
    let (mut hottest, mut total) = (0, 0);
    for a in &list[..e.count.min(16) as usize] {
        let mut data: PerfData = zeroed();
        let q = Query {
            handle: a.handle,
            kind: 62, // KMTQAITYPE_ADAPTERPERFDATA
            data: &mut data as *mut _ as *mut c_void,
            size: size_of::<PerfData>() as u32,
        };
        if D3DKMTQueryAdapterInfo(&q) == 0 {
            hottest = hottest.max(data.deci_celsius / 10);
            // The adapter that reports a temperature is the real card.
            if data.deci_celsius > 0 {
                POWER.store(data.power, Relaxed);
                let mut node: NodeData = zeroed(); // node 0 is the 3D engine
                let q = Query {
                    handle: a.handle,
                    kind: 61, // KMTQAITYPE_NODEPERFDATA
                    data: &mut node as *mut _ as *mut c_void,
                    size: size_of::<NodeData>() as u32,
                };
                if D3DKMTQueryAdapterInfo(&q) == 0 {
                    CLOCK.store((node.frequency[0] / 1_000_000) as u32, Relaxed);
                }
            }
        }
        let mut segments = [0u64; 3]; // dedicated video, dedicated system, shared
        let q = Query {
            handle: a.handle,
            kind: 3, // KMTQAITYPE_GETSEGMENTSIZE
            data: segments.as_mut_ptr() as *mut c_void,
            size: size_of::<[u64; 3]>() as u32,
        };
        if D3DKMTQueryAdapterInfo(&q) == 0 {
            total = total.max(segments[0]);
        }
        D3DKMTCloseAdapter(&a.handle);
    }
    (hottest, total)
}

/// All instances of a wildcard counter as (name, value).
macro_rules! read {
    ($counter:expr) => {{
        let (mut size, mut count) = (0u32, 0u32);
        PdhGetFormattedCounterArrayW($counter, PDH_FMT_DOUBLE, &mut size, &mut count, std::ptr::null_mut());
        let mut buf = vec![0u64; size as usize / 8 + 1];
        let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
        let mut out: Vec<(String, f64)> = Vec::new();
        if PdhGetFormattedCounterArrayW($counter, PDH_FMT_DOUBLE, &mut size, &mut count, items) == 0 {
            for i in 0..count as usize {
                let item = &*items.add(i);
                let len = (0..).take_while(|&n| *item.szName.add(n) != 0).count();
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(item.szName, len));
                out.push((name, item.FmtValue.Anonymous.doubleValue));
            }
        }
        out
    }};
}

/// Runs forever, refreshing the overlay's GPU text every two seconds.
pub fn watch(out: &Mutex<String>) {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let mut query = zeroed();
        if PdhOpenQueryW(null(), 0, &mut query) != 0 {
            return;
        }
        let (mut load, mut vram) = (zeroed(), zeroed());
        // The English variant also works on Dutch and other localised Windows.
        PdhAddEnglishCounterW(query, wide(r"\GPU Engine(*engtype_3D)\Utilization Percentage").as_ptr(), 0, &mut load);
        PdhAddEnglishCounterW(query, wide(r"\GPU Adapter Memory(*)\Dedicated Usage").as_ptr(), 0, &mut vram);
        loop {
            PdhCollectQueryData(query);
            std::thread::sleep(Duration::from_secs(2));
            PdhCollectQueryData(query);
            // Add up all processes per engine, then show the busiest engine.
            let mut engines: HashMap<String, f64> = HashMap::new();
            for (name, value) in read!(load) {
                let engine = name.find("_luid_").map_or(name.as_str(), |i| &name[i..]);
                *engines.entry(engine.to_string()).or_default() += value;
            }
            let busy = engines.values().fold(0.0f64, |a, &b| a.max(b)).min(100.0);
            let used = read!(vram).iter().fold(0.0f64, |a, b| a.max(b.1));
            let (celsius, total) = adapters();
            let temp = match celsius {
                0 => String::new(),
                t => format!(" {t}°C"),
            };
            *out.lock().unwrap() = format!("GPU {busy:.0}%{temp}  VRAM {:.1}/{:.0} GB", used / 1_073_741_824.0, total as f64 / 1_073_741_824.0);
        }
    }
}

/// Load of the busiest logical processor, in percent.
pub static CORE: AtomicU32 = AtomicU32::new(0);

pub fn watch_core() {
    let path: Vec<u16> = r"\Processor(*)\% Processor Time".encode_utf16().chain([0]).collect();
    unsafe {
        let mut query = zeroed();
        if PdhOpenQueryW(null(), 0, &mut query) != 0 {
            return;
        }
        let mut counter = zeroed();
        PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter);
        loop {
            PdhCollectQueryData(query);
            std::thread::sleep(Duration::from_secs(1));
            PdhCollectQueryData(query);
            let busiest = read!(counter).iter()
                .filter(|c| c.0 != "_Total")
                .fold(0.0f64, |a, c| a.max(c.1));
            CORE.store(busiest.round() as u32, Relaxed);
        }
    }
}
