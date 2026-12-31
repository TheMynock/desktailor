//! Keep Awake: stop Windows from sleeping and, if asked, from turning the
//! screen off.
//!
//! Windows keeps that request per thread (`SetThreadExecutionState`). A small
//! worker thread holds the lock, asks for the state that matches what the
//! module wants, and waits for a change or for the timer to run out. Each bar
//! with a keep awake module holds one claim; the state clears when the last
//! claim is dropped, and Windows clears it when the program exits.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use windows::Win32::System::Power::{
    SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, EXECUTION_STATE,
};

/// The time limits the menu offers, in seconds, with the words it shows.
pub const LIMITS: &[(u64, &str)] = &[
    (15 * 60, "15 minutes"),
    (30 * 60, "30 minutes"),
    (60 * 60, "1 hour"),
    (2 * 60 * 60, "2 hours"),
    (4 * 60 * 60, "4 hours"),
];

/// What the module and its menu show now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub active: bool,
    /// True when the screen stays on too.
    pub screen: bool,
    /// The chosen time limit in seconds, or None for "until I turn it off".
    pub limit: Option<u64>,
    /// The time left while active with a limit.
    pub remaining: Option<Duration>,
}

struct Inner {
    active: bool,
    screen: bool,
    limit: Option<u64>,
    ends_at: Option<Instant>,
}

impl Inner {
    const fn new() -> Inner {
        Inner {
            active: false,
            screen: true,
            limit: None,
            ends_at: None,
        }
    }

    /// Turn the timer off when its time has passed.
    fn expire(&mut self, now: Instant) {
        if self.ends_at.is_some_and(|end| now >= end) {
            self.active = false;
            self.ends_at = None;
        }
    }

    /// Start (or restart) the timer with the current mode and limit.
    fn start(&mut self, now: Instant) {
        self.active = true;
        self.ends_at = self
            .limit
            .map(|secs| now + Duration::from_secs(secs));
    }
}

static STATE: Mutex<Inner> = Mutex::new(Inner::new());
static WAKE: Condvar = Condvar::new();
/// Bars that hold a keep awake module.
static CLAIMS: AtomicUsize = AtomicUsize::new(0);
static WORKER: OnceLock<()> = OnceLock::new();

fn lock() -> std::sync::MutexGuard<'static, Inner> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Start the worker thread once, when something first needs it.
fn ensure_worker() {
    WORKER.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("desktailor-keep-awake".into())
            .spawn(worker);
    });
}

/// A bar started showing a keep awake module.
pub fn acquire() {
    CLAIMS.fetch_add(1, Ordering::SeqCst);
    ensure_worker();
}

/// A bar stopped showing the module. The last one turns the state off.
pub fn release() {
    if CLAIMS.fetch_sub(1, Ordering::SeqCst) == 1 {
        let mut st = lock();
        st.active = false;
        st.ends_at = None;
        drop(st);
        WAKE.notify_all();
    }
}

/// What Windows is asked for right now.
fn flags_for(st: &Inner) -> u32 {
    if !st.active {
        return ES_CONTINUOUS.0;
    }
    let mut flags = ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0;
    if st.screen {
        flags |= ES_DISPLAY_REQUIRED.0;
    }
    flags
}

/// Hold the Windows request while the state asks for it, and wake at the
/// end of a time limit.
fn worker() {
    let mut last = u32::MAX;
    let mut st = lock();
    loop {
        let now = Instant::now();
        st.expire(now);
        let flags = flags_for(&st);
        if flags != last {
            unsafe {
                SetThreadExecutionState(EXECUTION_STATE(flags));
            }
            last = flags;
        }
        let wait = if st.active {
            st.ends_at
                .map(|end| end.saturating_duration_since(now))
                .unwrap_or(Duration::from_secs(3600))
                .min(Duration::from_secs(3600))
        } else {
            Duration::from_secs(3600)
        };
        if wait.is_zero() {
            continue;
        }
        let (guard, _) = WAKE
            .wait_timeout(st, wait)
            .unwrap_or_else(|e| e.into_inner());
        st = guard;
    }
}

/// The state now.
pub fn status() -> Status {
    let now = Instant::now();
    let expired = {
        let mut st = lock();
        let was = st.active;
        st.expire(now);
        let now_expired = was && !st.active;
        let remaining = if st.active {
            st.ends_at.map(|end| end.saturating_duration_since(now))
        } else {
            None
        };
        let status = Status {
            active: st.active,
            screen: st.screen,
            limit: st.limit,
            remaining,
        };
        (status, now_expired)
    };
    if expired.1 {
        WAKE.notify_all();
    }
    expired.0
}

/// Left click: turn keep awake on with the last mode and limit, or off.
pub fn toggle() {
    ensure_worker();
    {
        let mut st = lock();
        if st.active {
            st.active = false;
            st.ends_at = None;
        } else {
            st.start(Instant::now());
        }
    }
    WAKE.notify_all();
}

/// Choose the mode. While it is off, this also turns it on.
pub fn set_screen(screen: bool) {
    ensure_worker();
    {
        let mut st = lock();
        st.screen = screen;
        if !st.active {
            st.start(Instant::now());
        }
    }
    WAKE.notify_all();
}

/// Choose the time limit. While it is off, this also turns it on; while it
/// runs, the new limit starts from now.
pub fn set_limit(limit: Option<u64>) {
    ensure_worker();
    {
        let mut st = lock();
        st.limit = limit;
        if st.active {
            st.ends_at = limit.map(|secs| Instant::now() + Duration::from_secs(secs));
        } else if limit.is_some() {
            st.start(Instant::now());
        }
        // Picking "until I turn it off" while off only sets the choice; the
        // next click on the bar turns it on.
    }
    WAKE.notify_all();
}

/// Turn it off now. The mode and limit stay for the next time.
pub fn turn_off() {
    {
        let mut st = lock();
        st.active = false;
        st.ends_at = None;
    }
    WAKE.notify_all();
}

/// The time left as the bar shows it: "14:59" or "1:59:59".
pub fn format_remaining(remaining: Duration) -> String {
    let secs = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// One line that says what the module does now.
pub fn describe(status: Status) -> String {
    if !status.active {
        return "Off".into();
    }
    let mode = if status.screen {
        "Screen stays on"
    } else {
        "System stays awake (screen may turn off)"
    };
    match status.remaining {
        Some(left) => format!("{mode} · {} left", format_remaining(left)),
        None => format!("{mode} · until turned off"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_include_15_and_30_minutes() {
        let labels: Vec<&str> = LIMITS.iter().map(|(_, label)| *label).collect();
        assert_eq!(
            labels,
            ["15 minutes", "30 minutes", "1 hour", "2 hours", "4 hours"]
        );
        assert_eq!(LIMITS[0].0, 900);
        assert_eq!(LIMITS[1].0, 1800);
        assert!(LIMITS.windows(2).all(|w| w[0].0 < w[1].0));
    }

    #[test]
    fn remaining_time_is_rounded_up() {
        assert_eq!(format_remaining(Duration::from_secs(0)), "0:00");
        assert_eq!(format_remaining(Duration::from_millis(1)), "0:01");
        assert_eq!(format_remaining(Duration::from_secs(59)), "0:59");
        assert_eq!(format_remaining(Duration::from_secs(60)), "1:00");
        assert_eq!(format_remaining(Duration::from_secs(15 * 60)), "15:00");
        assert_eq!(format_remaining(Duration::from_secs(3600)), "1:00:00");
        assert_eq!(
            format_remaining(Duration::from_secs(4 * 3600 + 5)),
            "4:00:05"
        );
    }

    #[test]
    fn expired_timers_turn_off() {
        let mut st = Inner::new();
        st.limit = Some(900);
        let start = Instant::now();
        st.start(start);
        assert!(st.active);
        assert_eq!(st.ends_at, Some(start + Duration::from_secs(900)));
        st.expire(start + Duration::from_secs(899));
        assert!(st.active);
        st.expire(start + Duration::from_secs(900));
        assert!(!st.active);
        assert!(st.ends_at.is_none());
        // The chosen limit stays for the next start.
        assert_eq!(st.limit, Some(900));
    }

    #[test]
    fn flags_show_screen_only_when_asked() {
        let mut st = Inner::new();
        assert_eq!(flags_for(&st), ES_CONTINUOUS.0);
        st.active = true;
        st.screen = true;
        assert_eq!(
            flags_for(&st),
            ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0 | ES_DISPLAY_REQUIRED.0
        );
        st.screen = false;
        assert_eq!(flags_for(&st), ES_CONTINUOUS.0 | ES_SYSTEM_REQUIRED.0);
    }

    #[test]
    fn describe_names_mode_and_time() {
        let off = Status {
            active: false,
            screen: true,
            limit: None,
            remaining: None,
        };
        assert_eq!(describe(off), "Off");
        let on = Status {
            active: true,
            screen: true,
            limit: Some(900),
            remaining: Some(Duration::from_secs(125)),
        };
        assert_eq!(describe(on), "Screen stays on · 2:05 left");
        let system = Status {
            active: true,
            screen: false,
            limit: None,
            remaining: None,
        };
        assert_eq!(
            describe(system),
            "System stays awake (screen may turn off) · until turned off"
        );
    }
}
