//! Stopwatch and timer: a button on the bar shows the running time and opens a
//! small window with both controls.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use super::Module;
use crate::ui::{PanelWindow, StopwatchState};

pub struct StopwatchModule {
    timer: Timer,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
    shown: Rc<RefCell<(String, bool)>>,
}

impl StopwatchModule {
    pub fn new() -> Self {
        StopwatchModule {
            timer: Timer::default(),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(80)),
            shown: Rc::new(RefCell::new((String::new(), false))),
        }
    }
}

fn push(ui: &PanelWindow, shown: &Rc<RefCell<(String, bool)>>) {
    let (label, running) = crate::popup::stopwatch_bar();
    let mut last = shown.borrow_mut();
    if last.0 == label && last.1 == running {
        return;
    }
    *last = (label.clone(), running);
    let g = ui.global::<StopwatchState>();
    g.set_label(label.into());
    g.set_running(running);
}

impl Module for StopwatchModule {
    fn kind(&self) -> &'static str {
        "stopwatch"
    }

    fn preferred_size(&self, dpi: i32) -> Option<crate::layout::Size> {
        Some(crate::layout::Size::Fixed(84 * dpi / 96))
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<StopwatchState>().on_open(move || {
            if crate::popup::stopwatch_open() {
                crate::popup::hide_stopwatch();
            } else {
                crate::popup::open_stopwatch(offset.get(), length.get());
            }
        });
        ui.global::<StopwatchState>()
            .on_context(|| crate::menu::show_module("stopwatch"));
        push(ui, &self.shown);
        let weak = ui.as_weak();
        let shown = self.shown.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(200), move || {
                if let Some(ui) = weak.upgrade() {
                    push(&ui, &shown);
                }
            });
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let (label, running) = crate::popup::stopwatch_bar();
            if running {
                format!("Stopwatch (running)\n{label}")
            } else {
                format!("Stopwatch\n{label}")
            }
        });
    }
}
