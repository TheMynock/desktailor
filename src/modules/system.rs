//! System button: a gear at the end of the bar that is always there.
//!
//! A left click opens the bar's settings window. A right click opens a small
//! panel with the power actions, the Windows pages for network and Bluetooth,
//! and the settings window. The panel is its own window (see `src/popup.rs`),
//! like the app list, so it stays small whatever the length of the bar.

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;
use windows::Win32::UI::HiDpi::GetDpiForSystem;

use super::Module;
use crate::layout::Size;
use crate::ui::{PanelWindow, SystemState};

pub struct SystemModule {
    /// Where the bar put this module, in device pixels along its main axis. The
    /// panel opens next to it.
    offset: Rc<Cell<i32>>,
    /// How long the module is along the bar. A click on the gear must not close
    /// the panel that opened from it.
    length: Rc<Cell<i32>>,
    /// True while the bell shows beside the gear.
    bell: Rc<Cell<bool>>,
}

impl SystemModule {
    pub fn new() -> Self {
        SystemModule {
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(32)),
            bell: Rc::new(Cell::new(false)),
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

    fn preferred_size(&self, dpi: i32) -> Option<Size> {
        // With a bell beside it the module needs room for two 24 px buttons
        // and a small gap between them.
        if self.bell.get() {
            Some(Size::Fixed(54 * dpi / 96))
        } else {
            None
        }
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        crate::notices::start();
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
        // A left click on the gear opens the settings window at once.
        ui.global::<SystemState>().on_settings(|| {
            crate::popup::show_settings();
        });
        // The bell opens the bar's own notification panel beside it. The
        // footer of that panel opens the Windows notification panel.
        let bell = self.bell.clone();
        let bell_offset = self.offset.clone();
        ui.global::<SystemState>().on_notifications(move || {
            if crate::popup::notifications_open() {
                crate::popup::hide_notifications();
                return;
            }
            if !bell.get() {
                return;
            }
            let dpi = dpi();
            let anchor = bell_offset.get() + 2 * dpi / 96;
            crate::popup::show_notifications(anchor, dpi);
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
        // Show the bell while Windows has notifications; make room for it.
        let count = crate::notices::count() as i32;
        if global.get_notify_count() != count {
            global.set_notify_count(count);
        }
        let bell = count > 0;
        if self.bell.replace(bell) != bell {
            if !bell && crate::popup::notifications_open() {
                crate::popup::hide_notifications();
            }
            crate::host::request_relayout();
        }
    }
}
