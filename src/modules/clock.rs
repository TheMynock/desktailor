use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::Module;
use crate::config::{BarCfg, ClockFormat};
use crate::ui::{ClockState, PanelWindow};

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub struct ClockModule {
    timer: Timer, // stops automatically when the module is dropped
    /// Clock face from the config. Shared with the timer, which outlives a
    /// config reload.
    format: Rc<Cell<ClockFormat>>,
}

impl ClockModule {
    pub fn new() -> Self {
        ClockModule {
            timer: Timer::default(),
            format: Rc::new(Cell::new(ClockFormat::default())),
        }
    }
}

impl Module for ClockModule {
    fn kind(&self) -> &'static str {
        "clock"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        self.format.set(cfg.clock.format);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let format = self.format.clone();
        update(ui, format.get());
        let weak = ui.as_weak();
        // Setting an unchanged property doesn't trigger a repaint, so polling
        // twice a second costs essentially nothing while the minute is stable.
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                if let Some(ui) = weak.upgrade() {
                    update(&ui, format.get());
                }
            });
    }
}

fn update(ui: &PanelWindow, format: ClockFormat) {
    let t = unsafe { GetLocalTime() };
    let day = DAYS[(t.wDayOfWeek as usize).min(6)];
    let month = MONTHS[(t.wMonth as usize).clamp(1, 12) - 1];

    // 12-hour clock with am/pm, or 24-hour with no suffix.
    let (hours, ampm) = if format.is_24h() {
        (format!("{:02}", t.wHour), String::new())
    } else {
        let hour12 = match t.wHour % 12 {
            0 => 12,
            h => h,
        };
        let ampm = if t.wHour < 12 { "am" } else { "pm" };
        (hour12.to_string(), ampm.to_string())
    };

    let state = ui.global::<ClockState>();
    state.set_hours(hours.into());
    state.set_minutes(format!("{:02}", t.wMinute).into());
    state.set_ampm(ampm.into());
    state.set_date(format!("{day} {} {month}", t.wDay).into());
}
