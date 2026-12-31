//! TEMPORARY main-thread timing (remove after the scroll investigation).
//!
//! Enabled by `GALLERY_PROFILE=1`. Each `update` and `view` call is timed, and
//! a line is printed to stderr every 120 calls with the average per call. Time
//! spent outside these two calls is iced's layout and drawing.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

pub struct Stat {
    nanos: AtomicU64,
    calls: AtomicU64,
    name: &'static str,
}

pub static UPDATE: Stat = Stat {
    nanos: AtomicU64::new(0),
    calls: AtomicU64::new(0),
    name: "update",
};
pub static VIEW: Stat = Stat {
    nanos: AtomicU64::new(0),
    calls: AtomicU64::new(0),
    name: "view",
};

fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("GALLERY_PROFILE").is_some())
}

pub struct Scope {
    stat: &'static Stat,
    start: Option<Instant>,
}

pub fn scope(stat: &'static Stat) -> Scope {
    Scope {
        stat,
        start: enabled().then(Instant::now),
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        let Some(start) = self.start else {
            return;
        };
        let ns = start.elapsed().as_nanos() as u64;
        self.stat.nanos.fetch_add(ns, Ordering::Relaxed);
        let calls = self.stat.calls.fetch_add(1, Ordering::Relaxed) + 1;
        if calls % 120 == 0 {
            let total = self.stat.nanos.swap(0, Ordering::Relaxed);
            self.stat.calls.store(0, Ordering::Relaxed);
            eprintln!(
                "[profile] {}: {} calls, avg {:.2} ms per call",
                self.stat.name,
                calls,
                total as f64 / calls as f64 / 1e6
            );
        }
    }
}
