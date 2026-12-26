//! Keyboard layout: a short label (EN, DE, ...) and a click to switch to the
//! next installed layout of the foreground window. The right-click menu lists
//! every installed layout by name.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::Globalization::GetLocaleInfoW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, GetKeyboardLayoutList, HKL};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetWindowThreadProcessId, PostMessageW,
};

use super::Module;
use crate::ui::{KeyboardState, PanelWindow};

/// WM_INPUTLANGCHANGEREQUEST: ask a window to switch its keyboard layout.
const WM_INPUTLANGCHANGEREQUEST: u32 = 0x0050;

pub struct KeyboardModule {
    timer: Timer,
    last: Rc<RefCell<String>>,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl KeyboardModule {
    pub fn new() -> Self {
        KeyboardModule {
            timer: Timer::default(),
            last: Rc::new(RefCell::new(String::from("?"))),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
        }
    }
}

fn label_for(hkl: HKL) -> String {
    let lang = (hkl.0 as usize) & 0x3FF;
    let code = match lang {
        0x09 => "EN",
        0x07 => "DE",
        0x0C => "FR",
        0x0A => "ES",
        0x10 => "IT",
        0x11 => "JA",
        0x19 => "RU",
        0x16 => "PT",
        0x13 => "NL",
        0x15 => "PL",
        0x1D => "SV",
        0x0E => "HU",
        0x05 => "CS",
        0x12 => "KO",
        0x04 => "ZH",
        0x22 => "UK",
        0x2B => "HY",
        _ => "",
    };
    if !code.is_empty() {
        return code.to_string();
    }
    let langid = (hkl.0 as usize) & 0xFFFF;
    format!("{:04X}", langid)
}

/// LOCALE_SLOCALIZEDDISPLAYNAME: the language name in the Windows display
/// language, for example "English (United States)".
const LOCALE_SLOCALIZEDDISPLAYNAME: u32 = 0x00000002;

/// The language of one layout, for its menu row.
fn language_name(hkl: HKL) -> Option<String> {
    let langid = ((hkl.0 as usize) & 0xFFFF) as u32;
    let mut buf = [0u16; 256];
    let len = unsafe { GetLocaleInfoW(langid, LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut buf)) };
    if len <= 1 {
        return None;
    }
    let len = (len as usize - 1).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

/// The name of one layout: the language, then its short code, so two layouts
/// of the same language can be told apart (for example "[EN]" and "[EN]").
fn name_for(hkl: HKL) -> String {
    let code = label_for(hkl);
    match (language_name(hkl), code.is_empty()) {
        (Some(language), false) => format!("{language} [{code}]"),
        (Some(language), true) => language,
        (None, _) => code,
    }
}

/// Every installed keyboard layout: its handle and its name, in the order
/// Windows lists them.
pub fn layouts() -> Vec<(isize, String)> {
    unsafe {
        let count = GetKeyboardLayoutList(None);
        if count <= 0 {
            return Vec::new();
        }
        let mut list = vec![HKL::default(); count as usize];
        let got = GetKeyboardLayoutList(Some(&mut list));
        if got <= 0 {
            return Vec::new();
        }
        list.truncate(got as usize);
        list.into_iter()
            .map(|hkl| (hkl.0 as isize, name_for(hkl)))
            .collect()
    }
}

/// The handle of the layout the foreground window uses now.
pub fn current_handle() -> isize {
    current_layout().0 as isize
}

/// Ask the foreground window to switch to one installed layout.
pub fn switch_to(hkl: isize) {
    unsafe {
        let hwnd = GetForegroundWindow();
        if !hwnd.0.is_null() {
            let _ = PostMessageW(hwnd, WM_INPUTLANGCHANGEREQUEST, WPARAM(0), LPARAM(hkl));
        }
    }
}

fn current_layout() -> HKL {
    unsafe {
        let hwnd = GetForegroundWindow();
        let thread = if hwnd.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(hwnd, None)
        };
        let hkl = GetKeyboardLayout(thread);
        if hkl.0.is_null() {
            GetKeyboardLayout(0)
        } else {
            hkl
        }
    }
}

fn push(ui: &PanelWindow, last: &Rc<RefCell<String>>) {
    let label = label_for(current_layout());
    if *last.borrow() == label {
        return;
    }
    *last.borrow_mut() = label.clone();
    ui.global::<KeyboardState>().set_label(label.into());
}

fn switch_next() {
    unsafe {
        let hwnd = GetForegroundWindow();
        let thread = if hwnd.0.is_null() {
            0
        } else {
            GetWindowThreadProcessId(hwnd, None)
        };
        let current = GetKeyboardLayout(thread);
        let count = GetKeyboardLayoutList(None);
        if count <= 0 {
            return;
        }
        let mut list = vec![HKL::default(); count as usize];
        let got = GetKeyboardLayoutList(Some(&mut list));
        if got <= 0 {
            return;
        }
        list.truncate(got as usize);
        let index = list.iter().position(|h| h.0 == current.0).unwrap_or(0);
        let next = list[(index + 1) % list.len()];
        if !hwnd.0.is_null() {
            let _ = PostMessageW(
                hwnd,
                WM_INPUTLANGCHANGEREQUEST,
                WPARAM(0),
                LPARAM(next.0 as isize),
            );
        }
    }
}

impl Module for KeyboardModule {
    fn kind(&self) -> &'static str {
        "keyboard"
    }

    fn preferred_size(&self, _dpi: i32) -> Option<crate::layout::Size> {
        Some(crate::layout::Size::Fixed(46 * _dpi / 96))
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        ui.global::<KeyboardState>().on_next(switch_next);
        ui.global::<KeyboardState>()
            .on_context(crate::menu::show_keyboard);
        push(ui, &self.last);
        let weak = ui.as_weak();
        let last = self.last.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(400), move || {
                if let Some(ui) = weak.upgrade() {
                    push(&ui, &last);
                }
            });
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            format!(
                "Keyboard layout\n{}\nClick to switch\nRight-click for the list",
                self.last.borrow()
            )
        });
    }
}
