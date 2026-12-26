//! Notes: a small notepad window with several notes. The notes are saved to
//! notes.json in the config folder; the bar button shows the current note.
//!
//! The notes window wakes the bar after each save (`host::request_pump()`), so
//! the button reads the changed note in `poll` and needs no timer of its own.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};

use serde::{Deserialize, Serialize};
use slint::ComponentHandle;

use super::Module;
use crate::ui::{NotesState, PanelWindow};

/// The most notes the window keeps. New notes stop at this count.
pub const NOTES_MAX: usize = 8;

/// One note: a title and its text. A note the user has not named yet takes
/// its title from its first line.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Note {
    pub title: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Store {
    current: usize,
    notes: Vec<Note>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

fn notes_json() -> std::path::PathBuf {
    crate::config::config_dir().join("notes.json")
}

fn notes_txt() -> std::path::PathBuf {
    crate::config::config_dir().join("notes.txt")
}

/// The title a note shows: its first line of text, or its name ("Note 2")
/// while it is empty.
pub fn title_of(note: &Note) -> String {
    let first = note
        .text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let source = if first.is_empty() {
        let name = note.title.trim();
        if name.is_empty() {
            "Note"
        } else {
            name
        }
    } else {
        first
    };
    let short: String = source.chars().take(24).collect();
    if short.is_empty() {
        "Note".to_string()
    } else {
        short
    }
}

/// Fix the stored state: always at least one note, and the current index in
/// range.
fn tidy(store: &mut Store) {
    if store.notes.is_empty() {
        store.notes.push(Note::default());
    }
    if store.current >= store.notes.len() {
        store.current = store.notes.len() - 1;
    }
    for note in &mut store.notes {
        let name: String = note.title.trim().chars().take(40).collect();
        note.title = name;
    }
}

/// The saved notes. The first read turns an old notes.txt into one note; a
/// missing file starts with one empty note.
fn store() -> MutexGuard<'static, Option<Store>> {
    let mut slot = STORE.lock().unwrap_or_else(|e| e.into_inner());
    if slot.is_none() {
        let mut store = std::fs::read_to_string(notes_json())
            .ok()
            .and_then(|text| serde_json::from_str::<Store>(&text).ok())
            .unwrap_or_else(|| {
                let old = std::fs::read_to_string(notes_txt()).unwrap_or_default();
                let mut note = Note {
                    title: String::new(),
                    text: old,
                };
                if note.title.is_empty() {
                    note.title = match note.text.trim().is_empty() {
                        true => "Note 1".to_string(),
                        false => title_of(&note),
                    };
                }
                Store {
                    current: 0,
                    notes: vec![note],
                }
            });
        tidy(&mut store);
        *slot = Some(store);
    }
    slot
}

fn save(store: &Store) {
    let dir = crate::config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    match serde_json::to_string_pretty(store) {
        Ok(text) => {
            if let Err(e) = std::fs::write(notes_json(), text) {
                crate::warn!("notes: could not save the notes: {e}");
            }
        }
        Err(e) => crate::warn!("notes: could not write the notes: {e}"),
    }
}

/// Every note and the current index, for the window and the bar button.
pub fn snapshot() -> (Vec<Note>, usize) {
    let slot = store();
    let store = slot.as_ref().expect("notes store");
    (store.notes.clone(), store.current)
}

/// The current note.
pub fn current_note() -> Note {
    let slot = store();
    let store = slot.as_ref().expect("notes store");
    store.notes[store.current].clone()
}

/// The title of the current note, for the bar button and its tooltip.
pub fn current_title() -> String {
    title_of(&current_note())
}

/// Make one note the current one.
pub fn set_current(index: usize) {
    let mut slot = store();
    let store = slot.as_mut().expect("notes store");
    if index < store.notes.len() {
        store.current = index;
        save(&store.clone());
    }
}

/// Change one note's text. Saving wakes the bar so its button reads the new
/// title.
pub fn set_text(index: usize, text: &str) {
    let mut slot = store();
    let store = slot.as_mut().expect("notes store");
    if let Some(note) = store.notes.get_mut(index) {
        if note.text == text {
            return;
        }
        note.text = text.to_string();
        save(&store.clone());
        crate::host::request_pump();
    }
}

/// Add an empty note and make it current. Returns its index, or None when
/// the list is full.
pub fn new_note() -> Option<usize> {
    let mut slot = store();
    let store = slot.as_mut().expect("notes store");
    if store.notes.len() >= NOTES_MAX {
        return None;
    }
    let name = format!("Note {}", store.notes.len() + 1);
    store.notes.push(Note {
        title: name,
        text: String::new(),
    });
    store.current = store.notes.len() - 1;
    save(&store.clone());
    crate::host::request_pump();
    Some(store.current)
}

/// Delete one note. The last note is never deleted: it is cleared instead.
pub fn delete_note(index: usize) {
    let mut slot = store();
    let store = slot.as_mut().expect("notes store");
    if index >= store.notes.len() {
        return;
    }
    if store.notes.len() == 1 {
        store.notes[0].text.clear();
        store.notes[0].title = "Note 1".to_string();
    } else {
        store.notes.remove(index);
        if store.current > index || store.current >= store.notes.len() {
            store.current = store.current.saturating_sub(1);
        }
    }
    tidy(store);
    save(&store.clone());
    crate::host::request_pump();
}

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
    let short: String = current_title().chars().take(18).collect();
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
            let note = current_note();
            let first = note
                .text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty())
                .unwrap_or("");
            let shown: String = first.chars().take(60).collect();
            if shown.is_empty() {
                format!("Notes\n{}: empty. Click to open.", title_of(&note))
            } else {
                format!("Notes\n{}: {shown}", title_of(&note))
            }
        });
    }
}
