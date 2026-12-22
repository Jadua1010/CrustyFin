//! Opt-in render counters for benchmarking. Off unless `CRUSTYFIN_PERF_FILE` names a file; then
//! a background thread rewrites that file every 200 ms with one `name count total_ns max_ns` line
//! per span, so an outside script can diff two snapshots around a workload.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub enum Span {
    App,
    Player,
    Pip,
}

const NAMES: [&str; 3] = ["app_render", "player_render", "pip_render"];

struct Slot {
    count: AtomicU64,
    total_ns: AtomicU64,
    max_ns: AtomicU64,
}

static SLOTS: [Slot; 3] = [const {
    Slot {
        count: AtomicU64::new(0),
        total_ns: AtomicU64::new(0),
        max_ns: AtomicU64::new(0),
    }
}; 3];
static ENABLED: OnceLock<bool> = OnceLock::new();

fn enabled() -> bool {
    *ENABLED.get_or_init(|| {
        let Some(path) = std::env::var_os("CRUSTYFIN_PERF_FILE") else {
            return false;
        };
        let path = std::path::PathBuf::from(path);
        std::thread::Builder::new()
            .name("perf-writer".into())
            .spawn(move || {
                // "<file>.tmp" beside it, so the rename stays atomic and touches nothing else.
                let mut tmp = path.clone().into_os_string();
                tmp.push(".tmp");
                let tmp = std::path::PathBuf::from(tmp);
                loop {
                    let mut out = String::new();
                    for (name, slot) in NAMES.iter().zip(SLOTS.iter()) {
                        out.push_str(&format!(
                            "{name} {} {} {}\n",
                            slot.count.load(Ordering::Relaxed),
                            slot.total_ns.load(Ordering::Relaxed),
                            slot.max_ns.load(Ordering::Relaxed)
                        ));
                    }
                    if std::fs::write(&tmp, out).is_ok() {
                        let _ = std::fs::rename(&tmp, &path);
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            })
            .is_ok()
    })
}

pub struct Guard(Option<(Span, Instant)>);

/// Times the caller's scope when counters are on; a no-op otherwise.
pub fn span(span: Span) -> Guard {
    Guard(enabled().then(|| (span, Instant::now())))
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some((span, start)) = self.0 {
            let ns = start.elapsed().as_nanos() as u64;
            let slot = &SLOTS[span as usize];
            slot.count.fetch_add(1, Ordering::Relaxed);
            slot.total_ns.fetch_add(ns, Ordering::Relaxed);
            slot.max_ns.fetch_max(ns, Ordering::Relaxed);
        }
    }
}
