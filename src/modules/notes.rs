//! Notes: a small notepad window. The note is saved to notes.txt in the
//! config folder; the bar button shows the first line.
//!
//! The notes window wakes the bar after each save (`host::request_pump()`), so
//! the button reads the changed note in `poll` and needs no timer of its own.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use slint::ComponentHandle;

use super::Module;
use crate::ui::{NotesState, PanelWindow};

pub struct NotesModule {
    shown: Rc<RefCell<String>>,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl NotesModule {
    pub fn new() -> Self {
        NotesModule {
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
        ui.global::<NotesState>()
            .on_context(|| crate::menu::show_module("notes"));
        update(ui, &self.shown);
    }

    fn poll(&mut self, ui: &PanelWindow) {
        update(ui, &self.shown);
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let text = crate::popup::notes_text();
            let first = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let shown: String = first.chars().take(60).collect();
            if shown.is_empty() {
                "Notes\nClick to open".to_string()
            } else {
                format!("Notes\n{shown}")
            }
        });
    }
}
