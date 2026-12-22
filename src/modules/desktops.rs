//! Virtual desktops: two buttons that switch to the desktop before or after
//! this one, and a number that shows where you are.
//!
//! Windows keeps the desktops. The bar only sends Windows' own keys
//! (Win+Ctrl+Left and Win+Ctrl+Right) and reads the desktop list from the
//! registry to show "2 / 4".

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};

use super::Module;
use crate::config::BarCfg;
use crate::ui::{DesktopsState, PanelWindow};

const KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops");

pub struct DesktopsModule {
    timer: Timer,
    last: Rc<RefCell<String>>,
    names: Rc<RefCell<Vec<String>>>,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl DesktopsModule {
    pub fn new() -> Self {
        DesktopsModule {
            timer: Timer::default(),
            last: Rc::new(RefCell::new(String::from("x"))),
            names: Rc::new(RefCell::new(Vec::new())),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
        }
    }
}

fn read_binary(name: &str) -> Option<Vec<u8>> {
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = [0u8; 512];
    let mut size = buf.len() as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            KEY,
            PCWSTR(wide.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r == ERROR_SUCCESS && size > 0 && size as usize <= buf.len() {
        Some(buf[..size as usize].to_vec())
    } else {
        None
    }
}

/// "2 / 4", or the desktop's name from the config; empty when Windows does
/// not list the desktops.
fn desktop_label(names: &[String]) -> String {
    let Some(ids) = read_binary("VirtualDesktopIDs") else {
        return String::new();
    };
    let count = ids.len() / 16;
    if count == 0 {
        return String::new();
    }
    let current = read_binary("CurrentVirtualDesktop").unwrap_or_default();
    if current.len() != 16 {
        return String::new();
    }
    for i in 0..count {
        if ids[i * 16..i * 16 + 16] == current[..] {
            if let Some(name) = names.get(i).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                return name.to_string();
            }
            return format!("{} / {}", i + 1, count);
        }
    }
    String::new()
}

fn push(ui: &PanelWindow, last: &Rc<RefCell<String>>, names: &Rc<RefCell<Vec<String>>>) {
    let label = desktop_label(&names.borrow());
    if *last.borrow() == label {
        return;
    }
    *last.borrow_mut() = label.clone();
    ui.global::<DesktopsState>().set_label(label.into());
}

impl Module for DesktopsModule {
    fn kind(&self) -> &'static str {
        "desktops"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        *self.names.borrow_mut() = cfg.desktops.names.clone();
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        ui.global::<DesktopsState>()
            .on_prev(|| crate::keys::switch_desktop(-1));
        ui.global::<DesktopsState>()
            .on_next(|| crate::keys::switch_desktop(1));
        ui.global::<DesktopsState>()
            .on_context(|| crate::menu::show_module("desktops"));
        push(ui, &self.last, &self.names);
        let weak = ui.as_weak();
        let last = self.last.clone();
        let names = self.names.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(500), move || {
                if let Some(ui) = weak.upgrade() {
                    push(&ui, &last, &names);
                }
            });
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let label = self.last.borrow();
            if label.is_empty() {
                "Virtual desktops".to_string()
            } else {
                format!("Virtual desktops\n{label}")
            }
        });
    }
}
