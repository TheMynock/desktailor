//! System button: a gear at the end of the bar that is always there.
//!
//! A click opens a small panel with the power actions, the Windows pages for
//! network and Bluetooth, and the place where the bar's own settings window
//! will open. The panel is its own window (see `src/popup.rs`), like the app
//! list, so it stays small whatever the length of the bar.

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;
use windows::Win32::UI::HiDpi::GetDpiForSystem;

use super::Module;
use crate::ui::{PanelWindow, SystemState};

pub struct SystemModule {
    /// Where the bar put this module, in device pixels along its main axis. The
    /// panel opens next to it.
    offset: Rc<Cell<i32>>,
    /// How long the module is along the bar. A click on the gear must not close
    /// the panel that opened from it.
    length: Rc<Cell<i32>>,
}

impl SystemModule {
    pub fn new() -> Self {
        SystemModule {
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(32)),
        }
    }
}

fn dpi() -> i32 {
    (unsafe { GetDpiForSystem() } as i32).max(96)
}

impl Default for SystemModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for SystemModule {
    fn kind(&self) -> &'static str {
        "system"
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<SystemState>().on_toggle(move || {
            // The panel can close itself (pointer leave), so ask what is on
            // screen, not a flag of our own.
            if crate::popup::system_open() {
                crate::popup::hide_system();
            } else {
                crate::popup::show_system(offset.get(), length.get(), dpi());
            }
        });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // Keep the button lit while the panel is open, also when the panel
        // closed itself.
        let open = crate::popup::system_open();
        let global = ui.global::<SystemState>();
        if global.get_open() != open {
            global.set_open(open);
        }
    }
}
