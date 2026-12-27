//! Date button: shows today's date and opens the same calendar window as the
//! clock, beside this module.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::System::SystemInformation::GetLocalTime;

use super::Module;
use crate::ui::{CalendarState, PanelWindow};

const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

pub struct CalendarModule {
    timer: Timer,
    shown: Rc<Cell<String>>,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl CalendarModule {
    pub fn new() -> Self {
        CalendarModule {
            timer: Timer::default(),
            shown: Rc::new(Cell::new(String::new())),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(80)),
        }
    }
}

fn update(ui: &PanelWindow, shown: &Rc<Cell<String>>) {
    let t = unsafe { GetLocalTime() };
    let day = DAYS[(t.wDayOfWeek as usize).min(6)];
    let month = MONTHS[(t.wMonth as usize).clamp(1, 12) - 1];
    let label = format!("{day} {} {month}", t.wDay);
    let old = shown.take();
    if old == label {
        shown.set(old);
        return;
    }
    shown.set(label.clone());
    let g = ui.global::<CalendarState>();
    g.set_label(label.into());
    g.set_day(t.wDay.min(31) as i32);
    g.set_weekday(day.into());
    g.set_month(month.into());
}

impl Module for CalendarModule {
    fn kind(&self) -> &'static str {
        "calendar"
    }

    fn preferred_size(&self, dpi: i32) -> Option<crate::layout::Size> {
        Some(crate::layout::Size::Fixed(104 * dpi / 96))
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<CalendarState>().on_open(move || {
            if crate::popup::calendar_open() {
                crate::popup::hide_calendar();
            } else {
                crate::popup::open_calendar(offset.get(), length.get());
            }
        });
        ui.global::<CalendarState>()
            .on_context(|| crate::menu::show_module("calendar"));
        update(ui, &self.shown);
        let weak = ui.as_weak();
        let shown = self.shown.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_secs(15), move || {
                if let Some(ui) = weak.upgrade() {
                    update(&ui, &shown);
                }
            });
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let label = self.shown.take();
            let text = if label.is_empty() {
                "Calendar\nClick to open the calendar".to_string()
            } else {
                format!("{label}\nClick to open the calendar")
            };
            self.shown.set(label);
            text
        });
    }
}
