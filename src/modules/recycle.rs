//! Recycle bin button: a small trash can that opens the Recycle Bin. A right
//! click opens a menu with Open and Empty. The icon shows when the bin has
//! items, and a tooltip shows the item count and the space they take.

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::core::w;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, SHQueryRecycleBinW, ShellExecuteW, SHQUERYRBINFO,
};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use super::Module;
use crate::ui::{PanelWindow, RecycleState};

/// What the Recycle Bin holds now.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Bin {
    items: u64,
    bytes: u64,
}

pub struct RecycleModule {
    timer: Timer,
    bin: Rc<Cell<Bin>>,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl RecycleModule {
    pub fn new() -> Self {
        RecycleModule {
            timer: Timer::default(),
            bin: Rc::new(Cell::new(Bin::default())),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
        }
    }
}

/// Open the Recycle Bin in Explorer.
pub fn open_bin() {
    unsafe {
        ShellExecuteW(
            None,
            w!("open"),
            w!("explorer.exe"),
            w!("shell:RecycleBinFolder"),
            None,
            SW_SHOWNORMAL,
        );
    }
}

/// Empty the Recycle Bin. Windows asks for confirmation first.
pub fn empty_bin() {
    if let Err(e) = unsafe { SHEmptyRecycleBinW(None, w!(""), 0) } {
        crate::warn!("recycle: could not empty the Recycle Bin: {e}");
    }
}

/// Ask Windows how many items are in the bin and how much space they take.
fn query_bin() -> Bin {
    let mut info = SHQUERYRBINFO {
        cbSize: size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    if unsafe { SHQueryRecycleBinW(None, &mut info) }.is_err() {
        return Bin::default();
    }
    Bin {
        items: info.i64NumItems.max(0) as u64,
        bytes: info.i64Size.max(0) as u64,
    }
}

/// Space in bytes, written the way Explorer writes it.
fn format_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// The text under the pointer.
fn tip_text(bin: Bin) -> String {
    if bin.items == 0 {
        "Recycle Bin is empty".to_string()
    } else {
        let noun = if bin.items == 1 { "item" } else { "items" };
        format!(
            "Recycle Bin\n{} {} ({})",
            bin.items,
            noun,
            format_size(bin.bytes)
        )
    }
}

impl Module for RecycleModule {
    fn kind(&self) -> &'static str {
        "recycle"
    }

    fn preferred_size(&self, dpi: i32) -> Option<crate::layout::Size> {
        Some(crate::layout::Size::Fixed(40 * dpi / 96))
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn pointer(&mut self, x: i32, y: i32) {
        let (offset, length) = (self.offset.get(), self.length.get());
        if length <= 0 {
            return;
        }
        let cfg = crate::current_bar();
        let horizontal = cfg.panel.edge.is_horizontal();
        let along = if horizontal { x } else { y };
        if along < offset || along >= offset + length {
            return;
        }
        let dpi = unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32;
        let scale = dpi.max(96) as f32 / 96.0;
        let inset = if cfg.panel.classic { 1.0 } else { 4.0 };
        let thick = (cfg.panel.thickness as f32 - 2.0 * inset).max(0.0);
        let (px, py, pw, ph) = if horizontal {
            (offset as f32 / scale, inset, length as f32 / scale, thick)
        } else {
            (inset, offset as f32 / scale, thick, length as f32 / scale)
        };
        let (sx, sy) =
            crate::host::to_screen((px * scale).round() as i32, (py * scale).round() as i32);
        let item = crate::tooltip::Item {
            x: sx,
            y: sy,
            width: (pw * scale).round() as i32,
            height: (ph * scale).round() as i32,
        };
        crate::tooltip::show(&tip_text(self.bin.get()), item);
    }

    fn start(&mut self, ui: &PanelWindow) {
        crate::menu::wire();
        ui.global::<RecycleState>().on_open(open_bin);
        ui.global::<RecycleState>()
            .on_context(crate::menu::show_recycle);
        let update = |ui: &PanelWindow, bin: &Rc<Cell<Bin>>| {
            let now = query_bin();
            if now != bin.get() {
                bin.set(now);
                ui.global::<RecycleState>().set_full(now.items > 0);
            }
        };
        update(ui, &self.bin);
        let weak = ui.as_weak();
        let bin = self.bin.clone();
        self.timer.start(
            TimerMode::Repeated,
            Duration::from_millis(1000),
            move || {
                if let Some(ui) = weak.upgrade() {
                    update(&ui, &bin);
                }
            },
        );
    }
}
