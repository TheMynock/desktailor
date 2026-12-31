//! Keep Awake button: a coffee cup on the bar. A left click turns keep awake
//! on or off; a right click opens a menu with the mode (screen stays on, or
//! only the system stays awake), the time limit (15 or 30 minutes, 1, 2 or 4
//! hours, or until turned off) and the settings page. While it is active the
//! cup takes the accent color and the tooltip says what it does.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use super::Module;
use crate::ui::{KeepAwakeState, PanelWindow};

pub struct KeepAwakeModule {
    timer: Timer,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
    shown: Rc<Cell<bool>>,
    /// The pointer's place on the bar while it is over this module, so the
    /// tooltip's countdown can follow the timer without a mouse move.
    hover: Rc<Cell<Option<(i32, i32)>>>,
    started: bool,
}

impl KeepAwakeModule {
    pub fn new() -> Self {
        KeepAwakeModule {
            timer: Timer::default(),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(40)),
            shown: Rc::new(Cell::new(false)),
            hover: Rc::new(Cell::new(None)),
            started: false,
        }
    }
}

fn push(ui: &PanelWindow, shown: &Rc<Cell<bool>>) {
    let active = crate::keepawake::status().active;
    if shown.get() == active {
        return;
    }
    shown.set(active);
    ui.global::<KeepAwakeState>().set_active(active);
}

/// True while the pointer is over this module's slot.
fn in_slot(offset: i32, length: i32, x: i32, y: i32) -> bool {
    if length <= 0 {
        return false;
    }
    let horizontal = crate::current_bar().panel.edge.is_horizontal();
    let along = if horizontal { x } else { y };
    along >= offset && along < offset + length
}

fn tip_text() -> String {
    format!(
        "Keep Awake\n{}",
        crate::keepawake::describe(crate::keepawake::status())
    )
}

impl Default for KeepAwakeModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for KeepAwakeModule {
    fn kind(&self) -> &'static str {
        "keepawake"
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        crate::keepawake::acquire();
        self.started = true;
        crate::menu::wire();
        ui.global::<KeepAwakeState>().on_toggle(|| {
            crate::keepawake::toggle();
            crate::host::request_pump();
        });
        ui.global::<KeepAwakeState>()
            .on_context(|| crate::menu::show_module("keepawake"));
        push(ui, &self.shown);
        let bar = crate::active_bar();
        let weak = ui.as_weak();
        let shown = self.shown.clone();
        let offset = self.offset.clone();
        let length = self.length.clone();
        let hover = self.hover.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                // Slint runs every bar's timer in whichever bar pumps, so make
                // this bar the active one before placing the tooltip.
                crate::with_bar(bar, || {
                    if let Some(ui) = weak.upgrade() {
                        push(&ui, &shown);
                    }
                    // Keep a tip that is up in step with the time left.
                    if let Some((x, y)) = hover.get() {
                        super::tip_in_slot(offset.get(), length.get(), x, y, tip_text);
                    }
                });
            });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        push(ui, &self.shown);
    }

    fn pointer(&mut self, x: i32, y: i32) {
        let (offset, length) = (self.offset.get(), self.length.get());
        if in_slot(offset, length, x, y) {
            self.hover.set(Some((x, y)));
        } else {
            self.hover.set(None);
        }
        super::tip_in_slot(offset, length, x, y, tip_text);
    }

    fn pointer_left(&mut self) {
        self.hover.set(None);
    }
}

impl Drop for KeepAwakeModule {
    fn drop(&mut self) {
        if self.started {
            crate::keepawake::release();
        }
    }
}
