//! Network ping: how long a TCP connection to a fixed server takes.
//! This is not the game's own server, so it is only a rough guide.
use crate::extras;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Set while a game is in front or the detailed view is open; otherwise nothing is sent.
pub static WANTED: AtomicBool = AtomicBool::new(false);
/// Milliseconds plus one; 0 = no answer (or not measuring).
static LAST: AtomicU32 = AtomicU32::new(0);

pub fn ping() -> Option<u32> {
    LAST.load(Ordering::Relaxed).checked_sub(1)
}

fn measure(host: &str) -> Option<u32> {
    // The name is looked up first, so the lookup isn't counted.
    let address = (host, 443).to_socket_addrs().ok()?.next()?;
    let start = Instant::now();
    TcpStream::connect_timeout(&address, Duration::from_secs(1)).ok()?;
    Some(start.elapsed().as_millis() as u32)
}

/// Runs forever, measuring every two seconds while wanted.
pub fn watch() {
    loop {
        let host = extras::get("ping_host", "1.1.1.1");
        let on = WANTED.load(Ordering::Relaxed) && extras::get("ping", "on") == "on";
        let ms = if on { measure(&host) } else { None };
        LAST.store(ms.map_or(0, |ms| ms + 1), Ordering::Relaxed);
        std::thread::sleep(Duration::from_secs(2));
    }
}
