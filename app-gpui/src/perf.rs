//! Opt-in UI-thread instrumentation.
//!
//! Enable with `EXILEPANEL_PERF=1`. Optional `EXILEPANEL_PERF_LOG=/path/to.log`
//! also appends the same lines to a file (besides stderr).
//!
//! Logs:
//! - first frame / first ready paint of each tab (time since process start)
//! - slow frames (>16 ms) with named spans recorded in that frame
//! - per-tab summaries every 60 frames (avg / max / p95 / slow count)
//! - named spans ≥5 ms (DB, calc, icon collect, tree load, …)

use std::cell::RefCell;
use std::fs::OpenOptions;
use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const SLOW_FRAME: Duration = Duration::from_millis(16);
const SPAN_LOG: Duration = Duration::from_millis(5);
const SUMMARY_EVERY: u64 = 60;

static ORIGIN: OnceLock<Instant> = OnceLock::new();
static ENABLED: OnceLock<bool> = OnceLock::new();
static LOG_PATH: OnceLock<Option<String>> = OnceLock::new();
static LOG_LOCK: Mutex<()> = Mutex::new(());
static INIT_DONE: AtomicBool = AtomicBool::new(false);

thread_local! {
    static FRAME_SPANS: RefCell<Vec<(String, f64)>> = const { RefCell::new(Vec::new()) };
    static ICON_MS: RefCell<f64> = const { RefCell::new(0.0) };
    static ICON_N: RefCell<u32> = const { RefCell::new(0) };
    static IN_FRAME: RefCell<bool> = const { RefCell::new(false) };
}

struct TabStats {
    frames: u64,
    slow: u64,
    total_ms: f64,
    max_ms: f64,
    samples: Vec<f64>,
    first_frame: bool,
    first_ready: bool,
}

fn tab_stats() -> &'static Mutex<std::collections::HashMap<String, TabStats>> {
    static S: OnceLock<Mutex<std::collections::HashMap<String, TabStats>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(std::collections::HashMap::new()))
}

pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| {
        matches!(
            std::env::var("EXILEPANEL_PERF").ok().as_deref(),
            Some("1") | Some("true") | Some("TRUE") | Some("yes")
        )
    })
}

fn origin() -> Instant {
    *ORIGIN.get_or_init(Instant::now)
}

pub fn origin_ms() -> f64 {
    origin().elapsed().as_secs_f64() * 1000.0
}

fn log_path() -> Option<&'static str> {
    LOG_PATH
        .get_or_init(|| std::env::var("EXILEPANEL_PERF_LOG").ok().filter(|s| !s.is_empty()))
        .as_deref()
}

fn emit(line: &str) {
    eprintln!("{line}");
    if let Some(path) = log_path() {
        let _g = LOG_LOCK.lock();
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// Call once at process start (safe to call again). Prints a banner if enabled.
pub fn init() {
    let _ = origin();
    let en = enabled();
    if en && !INIT_DONE.swap(true, Ordering::SeqCst) {
        match log_path() {
            Some(p) => emit(&format!("[perf] t=0.0ms enabled=1 log={p}")),
            None => emit("[perf] t=0.0ms enabled=1 log=stderr"),
        }
    }
}

pub fn log_event(kind: &str, detail: &str) {
    if !enabled() {
        return;
    }
    if detail.is_empty() {
        emit(&format!("[perf] t={:.1}ms event {kind}", origin_ms()));
    } else {
        emit(&format!("[perf] t={:.1}ms event {kind} {detail}", origin_ms()));
    }
}

pub fn record_span(name: &str, dur: Duration) {
    if !enabled() {
        return;
    }
    let ms = dur.as_secs_f64() * 1000.0;
    let in_frame = IN_FRAME.with(|f| *f.borrow());
    if in_frame {
        FRAME_SPANS.with(|s| s.borrow_mut().push((name.to_string(), ms)));
    }
    if dur >= SPAN_LOG {
        emit(&format!("[perf] t={:.1}ms span {name} {ms:.2}ms", origin_ms()));
    }
}

pub fn record_icon_stat(dur: Duration) {
    if !enabled() {
        return;
    }
    ICON_MS.with(|s| *s.borrow_mut() += dur.as_secs_f64() * 1000.0);
    ICON_N.with(|s| *s.borrow_mut() += 1);
}

/// Time a named unit of work on the current thread (no-op when perf is off).
pub fn time<R>(name: &'static str, f: impl FnOnce() -> R) -> R {
    if !enabled() {
        return f();
    }
    let t = Instant::now();
    let r = f();
    record_span(name, t.elapsed());
    r
}

pub struct Span {
    name: &'static str,
    start: Instant,
    active: bool,
}

pub fn span(name: &'static str) -> Span {
    Span {
        name,
        start: Instant::now(),
        active: enabled(),
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if self.active {
            record_span(self.name, self.start.elapsed());
        }
    }
}

pub struct FrameGuard {
    tab: String,
    start: Instant,
    ready: bool,
    active: bool,
}

/// Start timing a UI frame. Drop (end of `render`) records first-paint / slow frames.
pub fn begin_frame(tab: &str, ready: bool) -> FrameGuard {
    let active = enabled();
    if active {
        IN_FRAME.with(|f| *f.borrow_mut() = true);
        FRAME_SPANS.with(|s| s.borrow_mut().clear());
        ICON_MS.with(|s| *s.borrow_mut() = 0.0);
        ICON_N.with(|s| *s.borrow_mut() = 0);
    }
    FrameGuard {
        tab: tab.to_string(),
        start: Instant::now(),
        ready,
        active,
    }
}

impl Drop for FrameGuard {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let ms = self.start.elapsed().as_secs_f64() * 1000.0;
        let spans = FRAME_SPANS.with(|s| s.replace(Vec::new()));
        let icon_ms = ICON_MS.with(|s| *s.borrow());
        let icon_n = ICON_N.with(|s| *s.borrow());
        IN_FRAME.with(|f| *f.borrow_mut() = false);

        let span_txt = if spans.is_empty() {
            String::new()
        } else {
            let mut parts: Vec<String> = spans
                .iter()
                .map(|(n, v)| format!("{n}={v:.2}"))
                .collect();
            // Collapse duplicate names (e.g. load_items called twice).
            // Keep raw list — it's short and shows double-loads.
            parts.sort();
            format!(" spans={}", parts.join(","))
        };
        let icon_txt = if icon_n > 0 {
            format!(" icons={icon_n}/{icon_ms:.2}ms")
        } else {
            String::new()
        };

        let mut stats_map = tab_stats().lock().unwrap();
        let st = stats_map.entry(self.tab.clone()).or_insert(TabStats {
            frames: 0,
            slow: 0,
            total_ms: 0.0,
            max_ms: 0.0,
            samples: Vec::new(),
            first_frame: false,
            first_ready: false,
        });
        let is_first = !st.first_frame;
        if is_first {
            st.first_frame = true;
        }
        let is_first_ready = self.ready && !st.first_ready;
        if is_first_ready {
            st.first_ready = true;
        }
        st.frames += 1;
        st.total_ms += ms;
        if ms > st.max_ms {
            st.max_ms = ms;
        }
        if ms > SLOW_FRAME.as_secs_f64() * 1000.0 {
            st.slow += 1;
        }
        if st.samples.len() < 4096 {
            st.samples.push(ms);
        }

        if is_first {
            emit(&format!(
                "[perf] t={:.1}ms first_frame tab={} ready={} frame={ms:.2}ms{span_txt}{icon_txt}",
                origin_ms(),
                self.tab,
                self.ready as u8
            ));
        }
        if is_first_ready {
            emit(&format!(
                "[perf] t={:.1}ms first_ready tab={} frame={ms:.2}ms{span_txt}{icon_txt}",
                origin_ms(),
                self.tab
            ));
        }
        if ms > SLOW_FRAME.as_secs_f64() * 1000.0 {
            emit(&format!(
                "[perf] t={:.1}ms slow_frame tab={} frame={ms:.2}ms{span_txt}{icon_txt}",
                origin_ms(),
                self.tab
            ));
        }

        if st.frames.is_multiple_of(SUMMARY_EVERY) {
            let mut samples = st.samples.clone();
            samples.sort_by(|a, b| a.partial_cmp(b).unwrap());
            let p95 = samples
                .get(samples.len().saturating_mul(95) / 100)
                .copied()
                .unwrap_or(0.0);
            let avg = st.total_ms / st.frames as f64;
            emit(&format!(
                "[perf] t={:.1}ms summary tab={} frames={} avg={avg:.2}ms max={:.2}ms p95={p95:.2}ms slow={}",
                origin_ms(),
                self.tab,
                st.frames,
                st.max_ms,
                st.slow
            ));
        }
    }
}
