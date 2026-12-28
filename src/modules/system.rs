//! System button: a gear at the end of the bar that is always there.
//!
//! A left click opens the command center: Wi-Fi, Bluetooth, the volume slider
//! and the buttons for settings and power. A right click opens a small panel
//! with the power actions, the Windows pages for network and Bluetooth, and
//! the settings window. The panels are their own windows (see `src/popup.rs`),
//! like the app list, so they stay small whatever the length of the bar.

use std::cell::Cell;
use std::rc::Rc;

use slint::ComponentHandle;
use windows::Win32::UI::HiDpi::{GetDpiForSystem, GetDpiForWindow};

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
        // A left click on the gear opens the command center beside it, or
        // closes the panel when it is already open.
        let gear_offset = self.offset.clone();
        let gear_length = self.length.clone();
        ui.global::<SystemState>().on_command(move || {
            if crate::popup::command_center_open() {
                crate::popup::hide_cc();
            } else {
                crate::popup::show_command_center(gear_offset.get(), gear_length.get(), dpi());
            }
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

    fn pointer(&mut self, x: i32, y: i32) {
        let offset = self.offset.get();
        let length = self.length.get();
        if length <= 0 {
            return;
        }
        let cfg = crate::current_bar();
        let horizontal = cfg.panel.edge.is_horizontal();
        let bell = self.bell.get();
        let dpi = unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32;
        let scale = dpi.max(96) as f32 / 96.0;
        let inset = if cfg.panel.classic { 1.0 } else { 4.0 };
        let thick = (cfg.panel.thickness as f32 - 2.0 * inset).max(0.0);
        let slot_w = if horizontal {
            length as f32 / scale
        } else {
            thick
        };
        let slot_h = if horizontal {
            thick
        } else {
            length as f32 / scale
        };
        // The places of the two buttons, as SystemModule draws them in
        // panel.slint: the bell first, the gear at the end.
        let icon = 24.0_f32;
        let bell_rect = if horizontal {
            (2.0, (slot_h - icon) / 2.0, icon, icon)
        } else {
            ((slot_w - icon) / 2.0, 2.0, icon, icon)
        };
        let gear_x = if horizontal {
            if bell {
                slot_w - 26.0
            } else {
                (slot_w - icon) / 2.0
            }
        } else {
            (slot_w - icon) / 2.0
        };
        let gear_y = if horizontal {
            (slot_h - icon) / 2.0
        } else if bell {
            slot_h - 26.0
        } else {
            (slot_h - icon) / 2.0
        };
        let gear_rect = (gear_x, gear_y, icon, icon);
        if bell {
            super::tip_in_part(offset, length, x, y, Some(bell_rect), || {
                let count = crate::notices::count();
                if count == 1 {
                    "Notifications\n1 notification".to_string()
                } else {
                    format!("Notifications\n{count} notifications")
                }
            });
        }
        super::tip_in_part(offset, length, x, y, Some(gear_rect), || {
            "Command center\nRight click: system menu".to_string()
        });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // Keep the button lit while the panel is open, also when the panel
        // closed itself.
        let open = crate::popup::system_open() || crate::popup::command_center_open();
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
