//! Recycle bin button: a small trash can that opens the Recycle Bin. A right
//! click opens a menu with Open and Empty. The icon shows when the bin has
//! items, and a tooltip shows the item count and the space they take.
//!
//! Asking Windows about the bin can take a while on a full bin or a slow
//! drive, so the question runs on a worker thread.

use std::cell::Cell;
use std::mem::size_of;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::core::w;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Shell::{
    SHEmptyRecycleBinW, SHQueryRecycleBinW, ShellExecuteW, SHERB_NOCONFIRMATION,
    SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHQUERYRBINFO,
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

/// What the worker last found.
static RESULT: Mutex<Option<Bin>> = Mutex::new(None);
/// Goes up each time the worker finishes.
static VERSION: AtomicU64 = AtomicU64::new(0);
/// One question to the shell at a time.
static BUSY: AtomicBool = AtomicBool::new(false);

pub struct RecycleModule {
    timer: Timer,
    bin: Rc<Cell<Bin>>,
    /// The worker version this bar last showed.
    seen: Rc<Cell<u64>>,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl RecycleModule {
    pub fn new() -> Self {
        RecycleModule {
            timer: Timer::default(),
            bin: Rc::new(Cell::new(Bin::default())),
            seen: Rc::new(Cell::new(0)),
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

/// Empty the Recycle Bin at once, without Windows' confirmation dialog or
/// progress bar. The caller has already asked the user.
pub fn empty_bin_now() {
    let flags = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
    if let Err(e) = unsafe { SHEmptyRecycleBinW(HWND::default(), w!(""), flags) } {
        crate::warn!("recycle: could not empty the Recycle Bin: {e}");
    }
}

/// Empty the Recycle Bin on a worker thread, so a large bin does not stop
/// the bar while Windows deletes its items.
pub fn empty_bin_now_async() {
    let spawned = std::thread::Builder::new()
        .name("desktailor-empty-bin".into())
        .spawn(|| {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            empty_bin_now();
        });
    if spawned.is_err() {
        empty_bin_now();
    }
}

/// Ask Windows how many items are in the bin and how much space they take.
/// Runs on the worker thread.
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

/// Ask the worker for the bin's contents now, unless it is still busy with the
/// last question.
fn request_update() {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("desktailor-recycle".into())
        .spawn(|| {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let bin = query_bin();
            if let Ok(mut slot) = RESULT.lock() {
                *slot = Some(bin);
            }
            VERSION.fetch_add(1, Ordering::Release);
            BUSY.store(false, Ordering::SeqCst);
            crate::host::request_pump();
        });
    if spawned.is_err() {
        BUSY.store(false, Ordering::SeqCst);
    }
}

/// Show what the worker last found, once per answer.
fn show(ui: &PanelWindow, bin: &Rc<Cell<Bin>>, seen: &Rc<Cell<u64>>) {
    let version = VERSION.load(Ordering::Acquire);
    if seen.get() == version {
        return;
    }
    seen.set(version);
    let Some(now) = RESULT.lock().ok().and_then(|slot| *slot) else {
        return;
    };
    if now != bin.get() {
        bin.set(now);
        ui.global::<RecycleState>().set_full(now.items > 0);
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
        request_update();
        let weak = ui.as_weak();
        let bin = self.bin.clone();
        let seen = self.seen.clone();
        self.timer.start(
            TimerMode::Repeated,
            Duration::from_millis(1000),
            move || {
                // The last question may still be running; then this is a no-op.
                request_update();
                if let Some(ui) = weak.upgrade() {
                    show(&ui, &bin, &seen);
                }
            },
        );
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // The worker woke the bar with a new answer.
        show(ui, &self.bin, &self.seen);
    }
}
