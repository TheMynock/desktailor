//! Notes: a small notepad window. The note is saved to notes.txt in the
//! config folder; the bar button shows the first line.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use super::Module;
use crate::ui::{NotesState, PanelWindow};

pub struct NotesModule {
    timer: Timer,
    shown: Rc<RefCell<String>>,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl NotesModule {
    pub fn new() -> Self {
        NotesModule {
            timer: Timer::default(),
            shown: Rc::new(RefCell::new(String::new())),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(48)),
        }
    }
}

fn label() -> String {
    let text = crate::popup::notes_text();
    let first = text
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or("Notes");
    let short: String = first.chars().take(18).collect();
    if short.is_empty() {
        "Notes".to_string()
    } else {
        short
    }
}

fn update(ui: &PanelWindow, shown: &Rc<RefCell<String>>) {
    let next = label();
    let mut last = shown.borrow_mut();
    if *last == next {
        return;
    }
    *last = next.clone();
    ui.global::<NotesState>().set_label(next.into());
}

impl Module for NotesModule {
    fn kind(&self) -> &'static str {
        "notes"
    }

    fn preferred_size(&self, dpi: i32) -> Option<crate::layout::Size> {
        Some(crate::layout::Size::Fixed(48 * dpi / 96))
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<NotesState>().on_open(move || {
            if crate::popup::notes_open() {
                crate::popup::hide_notes();
            } else {
                crate::popup::open_notes(offset.get(), length.get());
            }
        });
        update(ui, &self.shown);
        let weak = ui.as_weak();
        let shown = self.shown.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                if let Some(ui) = weak.upgrade() {
                    update(&ui, &shown);
                }
            });
    }
}
