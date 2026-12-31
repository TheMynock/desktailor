//! Volume: a speaker and the volume as a number. A left click opens the volume
//! panel (the output volume and one slider for each app), a middle click opens
//! the Windows volume mixer, and a right click opens the module's menu.
//!
//! The mouse wheel over any bar changes the volume too (see `mouse_hook` in
//! `src/main.rs`), whether or not this module is on a bar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use super::Module;
use crate::ui::{PanelWindow, VolumeState};
use crate::volume;

fn dpi() -> i32 {
    (unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32).max(96)
}

struct State {
    percent: i32,
    muted: bool,
}

thread_local! {
    /// The middle of the volume module on the bar, for the menu's mixer row.
    static ANCHOR: Cell<i32> = const { Cell::new(0) };
}

/// Open the Windows volume mixer beside the bar's volume module.
pub fn mixer() {
    crate::popup::open_mixer(ANCHOR.with(|a| a.get()));
}

pub struct VolumeModule {
    state: Rc<RefCell<State>>,
    /// The volume's version when this module last read it. Two bars that show
    /// the module do not fight: each one reads the same change, once.
    seen: Cell<u64>,
    /// Where the module sits along its bar, in device pixels. The mixer opens
    /// near it.
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
    /// The bar that owns this module. The volume panel belongs to it.
    bar: Cell<usize>,
    timer: Timer,
}

impl VolumeModule {
    pub fn new() -> Self {
        VolumeModule {
            state: Rc::new(RefCell::new(State {
                percent: 0,
                muted: false,
            })),
            seen: Cell::new(0),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
            bar: Cell::new(0),
            timer: Timer::default(),
        }
    }
}

impl Default for VolumeModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for VolumeModule {
    fn kind(&self) -> &'static str {
        "volume"
    }

    fn configure(&mut self, _cfg: &crate::config::BarCfg) {
        self.bar.set(crate::active_bar());
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
        ANCHOR.with(|a| a.set(offset + length / 2));
    }

    fn start(&mut self, ui: &PanelWindow) {
        // A left click opens the volume panel; a second click closes it.
        let bar = self.bar.get();
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<VolumeState>().on_panel(move || {
            if crate::popup::volume_panel_open() {
                crate::popup::hide_volume();
                return;
            }
            crate::popup::show_volume(bar, offset.get(), length.get(), dpi());
        });
        ui.global::<VolumeState>().on_mixer(mixer);
        ui.global::<VolumeState>()
            .on_context(|| crate::menu::show_module("volume"));
        read(ui, &self.state);
        // The volume can change from another program: read it again each
        // second, so the number on the bar stays true.
        let state = self.state.clone();
        let weak = ui.as_weak();
        self.timer
            .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                if let Some(ui) = weak.upgrade() {
                    read(&ui, &state);
                }
            });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // A wheel notch or another bar changed the volume: show the new number
        // at once. The version is not used up, so every bar sees the change.
        let version = volume::version();
        if self.seen.get() != version {
            self.seen.set(version);
            read(ui, &self.state);
        }
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let st = self.state.borrow();
            if st.muted {
                format!("Volume\n{}% (muted)", st.percent)
            } else {
                format!("Volume\n{}%", st.percent)
            }
        });
    }
}

/// Read the volume and put it on the bar.
fn read(ui: &PanelWindow, state: &Rc<RefCell<State>>) {
    let percent = volume::percent().unwrap_or(0);
    let muted = volume::muted().unwrap_or(false);
    {
        let mut st = state.borrow_mut();
        st.percent = percent;
        st.muted = muted;
    }
    let g = ui.global::<VolumeState>();
    if g.get_percent() != percent {
        g.set_percent(percent);
    }
    if g.get_muted() != muted {
        g.set_muted(muted);
    }
}
