use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::Module;
use crate::config::{BarCfg, ClockFormat};
use crate::layout::Size;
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
    /// The width the date and the time need on one line, in logical pixels.
    /// Zero when the date is not beside the time.
    need: Rc<Cell<i32>>,
    /// The width the layout gives the clock, in logical pixels. The module
    /// asks for more only when that width is too small.
    given: Rc<Cell<i32>>,
    /// Where the module sits on the bar, for the calendar panel.
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
    /// The time and date, for the tooltip.
    tip: Rc<RefCell<String>>,
}

impl ClockModule {
    pub fn new() -> Self {
        ClockModule {
            timer: Timer::default(),
            format: Rc::new(Cell::new(ClockFormat::default())),
            need: Rc::new(Cell::new(0)),
            given: Rc::new(Cell::new(0)),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(48)),
            tip: Rc::new(RefCell::new(String::new())),
        }
    }
}

/// The room the date and the time need on one line: about 6.8 pixels for each
/// letter of the date, 7.2 for the bold time, the gap between them, and slack
/// for a wide font. The sizes follow the `date-mode == 2` line in panel.slint.
/// A bar of 40px or more gets the wider letters, as that line does.
fn beside_need(cfg: &BarCfg) -> i32 {
    let tight = cfg.panel.thickness < 40;
    let letters: f32 = if tight { 12.0 } else { 13.0 };
    let gap: f32 = if tight { 6.0 } else { 10.0 };
    // The longest date the clock writes: "Sun 14 Dec".
    let date = 10.0 * letters * 0.52;
    let time_chars: f32 = if cfg.clock.format.is_24h() { 5.0 } else { 8.0 };
    let time = time_chars * letters * 0.55;
    (date + gap + time + 14.0).ceil() as i32
}

impl Module for ClockModule {
    fn kind(&self) -> &'static str {
        "clock"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        self.format.set(cfg.clock.format);
        // A side bar stacks the digits, so the date never sits beside them.
        self.need.set(
            if cfg.clock.date == crate::config::DateMode::Beside && cfg.panel.edge.is_horizontal() {
                beside_need(cfg)
            } else {
                0
            },
        );
        let given = cfg
            .layout
            .start
            .iter()
            .chain(&cfg.layout.center)
            .chain(&cfg.layout.end)
            .find(|item| item.module.eq_ignore_ascii_case("clock"))
            .map(|item| match item.resolved_size() {
                Size::Fixed(v) => v,
                Size::Fill => 0,
            })
            .unwrap_or(0);
        self.given.set(given);
    }

    fn preferred_size(&self, dpi: i32) -> Option<Size> {
        // A narrow clock cuts the time short. The layout may give more room.
        if self.need.get() <= self.given.get() {
            return None;
        }
        Some(Size::Fixed(self.need.get() * dpi / 96))
    }

    fn start(&mut self, ui: &PanelWindow) {
        let format = self.format.clone();
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<ClockState>().on_toggle(move || {
            if crate::popup::calendar_open() {
                crate::popup::hide_calendar();
            } else {
                crate::popup::open_calendar(offset.get(), length.get());
            }
        });
        ui.global::<ClockState>()
            .on_context(|| crate::menu::show_module("clock"));
        // What the marks were read for: today's date and the reminders revision.
        let seen = Rc::new(Cell::new((0i32, 0u32, 0u32, u64::MAX)));
        let marks = Rc::new(Cell::new((false, false)));
        let fired = Rc::new(RefCell::new(Vec::<String>::new()));
        refresh_marks(&seen, &marks);
        update(ui, format.get(), marks.get(), &self.tip);
        let weak = ui.as_weak();
        let tip = self.tip.clone();
        // Setting an unchanged property doesn't trigger a repaint, so polling
        // twice a second costs essentially nothing while the minute is stable.
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                if let Some(ui) = weak.upgrade() {
                    refresh_marks(&seen, &marks);
                    update(&ui, format.get(), marks.get(), &tip);
                }
                check_alarms(&fired);
            });
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            self.tip.borrow().clone()
        });
    }
}

/// Ring any alarm whose time is now. Each alarm rings once a minute, and a
/// one-time alarm is taken off the list when it rings.
fn check_alarms(fired: &Rc<RefCell<Vec<String>>>) {
    let t = unsafe { GetLocalTime() };
    let hm = format!("{:02}:{:02}", t.wHour, t.wMinute);
    let day = crate::calendar::date_key(t.wYear as i32, t.wMonth as u32, t.wDay as u32);
    for alarm in crate::calendar::load_alarms() {
        if alarm.time != hm {
            continue;
        }
        let key = format!(
            "{day} {hm} {} {}",
            if alarm.daily { "daily" } else { "once" },
            alarm.label
        );
        if fired.borrow().iter().any(|k| k == &key) {
            continue;
        }
        {
            let mut list = fired.borrow_mut();
            list.push(key);
            if list.len() > 32 {
                list.remove(0);
            }
        }
        if !alarm.daily {
            crate::calendar::remove_one_time_alarm(&alarm.time, &alarm.label);
            crate::popup::refresh_calendar_alarms();
        }
        let label = alarm.label;
        crate::popup::alert_ring("Desktailor alarm", &format!("Alarm: {label}"), Some(label));
    }
}

/// Re-read today's reminders and holiday only when the day or the reminders
/// file changed.
fn refresh_marks(seen: &Rc<Cell<(i32, u32, u32, u64)>>, marks: &Rc<Cell<(bool, bool)>>) {
    let (y, m, d) = crate::calendar::today();
    let rev = crate::calendar::revision();
    if seen.get() == (y, m, d, rev) {
        return;
    }
    seen.set((y, m, d, rev));
    let list = crate::calendar::load_reminders();
    let key = crate::calendar::date_key(y, m, d);
    marks.set((
        crate::calendar::has_reminder(&key, &list),
        crate::calendar::is_holiday(y, m, d),
    ));
}

fn update(ui: &PanelWindow, format: ClockFormat, marks: (bool, bool), tip: &Rc<RefCell<String>>) {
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
    let minutes = format!("{:02}", t.wMinute);
    let date = format!("{day} {} {month}", t.wDay);
    let time = if ampm.is_empty() {
        format!("{hours}:{minutes}")
    } else {
        format!("{hours}:{minutes} {ampm}")
    };
    *tip.borrow_mut() = format!("{time}\n{date}");

    let state = ui.global::<ClockState>();
    state.set_hours(hours.into());
    state.set_minutes(minutes.into());
    state.set_ampm(ampm.into());
    state.set_date(date.into());
    if state.get_reminder_mark() != marks.0 {
        state.set_reminder_mark(marks.0);
    }
    if state.get_holiday_mark() != marks.1 {
        state.set_holiday_mark(marks.1);
    }
}
