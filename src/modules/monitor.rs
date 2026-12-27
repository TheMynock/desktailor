//! System monitor: CPU, memory, disk, network, GPU and battery on the bar.
//! A click opens a small detail panel beside the module.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::Duration;

use slint::{ComponentHandle, ModelRc, Timer, TimerMode, VecModel};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use super::Module;
use crate::layout::Size;
use crate::monitor::{self, BarMode, PartKind, Parts, Snapshot};
use crate::ui::{MonitorCell, MonitorState, PanelWindow};

/// How many recent readings the small graphs keep.
const HISTORY_LEN: usize = 16;

#[derive(Default)]
struct Series {
    values: VecDeque<f32>,
}

impl Series {
    fn push(&mut self, value: f32) {
        if self.values.len() == HISTORY_LEN {
            self.values.pop_front();
        }
        self.values.push_back(value);
    }

    fn max(&self) -> f32 {
        self.values.iter().copied().fold(0.0, f32::max)
    }

    /// The values scaled from 0 to 1, padded on the left with the oldest
    /// reading so a new module shows a full graph at once.
    fn normalized(&self, scale: f32) -> Vec<f32> {
        if self.values.is_empty() {
            return vec![0.0; HISTORY_LEN];
        }
        let scale = scale.max(0.0001);
        let first = self.values.front().copied().unwrap_or(0.0);
        let mut out = vec![(first / scale).clamp(0.0, 1.0); HISTORY_LEN - self.values.len()];
        out.extend(self.values.iter().map(|v| (v / scale).clamp(0.0, 1.0)));
        out
    }
}

#[derive(Default)]
struct History {
    cpu: Series,
    memory: Series,
    disk: Series,
    net_down: Series,
    net_up: Series,
    gpu: Series,
    battery: Series,
}

impl History {
    fn push(&mut self, snapshot: &Snapshot) {
        let memory = if snapshot.mem_total > 0 {
            snapshot.mem_used as f32 / snapshot.mem_total as f32 * 100.0
        } else {
            0.0
        };
        let disk = if snapshot.disk_total > 0 {
            snapshot.disk_used as f32 / snapshot.disk_total as f32 * 100.0
        } else {
            0.0
        };
        let battery = snapshot
            .battery
            .as_ref()
            .and_then(|b| b.percent)
            .map(|p| p as f32)
            .unwrap_or(0.0);
        self.cpu.push(snapshot.cpu.unwrap_or(0.0));
        self.memory.push(memory);
        self.disk.push(disk);
        self.net_down.push(snapshot.net_down.max(0.0) as f32);
        self.net_up.push(snapshot.net_up.max(0.0) as f32);
        self.gpu.push(snapshot.gpu.unwrap_or(0.0));
        self.battery.push(battery);
    }

    /// The graph data for one cell. Network keeps two series, download and
    /// upload, each scaled to the busiest reading in its window.
    fn graph_for(&self, kind: PartKind) -> (Vec<f32>, Vec<f32>) {
        let one = |series: &Series| (series.normalized(100.0), Vec::new());
        match kind {
            PartKind::Cpu => one(&self.cpu),
            PartKind::Memory => one(&self.memory),
            PartKind::Disk => one(&self.disk),
            PartKind::Network => (
                self.net_down.normalized(self.net_down.max().max(1024.0)),
                self.net_up.normalized(self.net_up.max().max(1024.0)),
            ),
            PartKind::Gpu => one(&self.gpu),
            PartKind::Battery => one(&self.battery),
        }
    }
}

pub struct MonitorModule {
    parts: Rc<RefCell<Parts>>,
    mode: Rc<Cell<BarMode>>,
    history: Rc<RefCell<History>>,
    /// Where the bar put this module, in device pixels along its main axis.
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
    /// The bar that owns this monitor.
    bar: usize,
    timer: Timer,
    /// True while this module holds a share of the shared sampler.
    sampler: bool,
    /// The summary the tooltip shows, updated with each reading.
    tip: Rc<RefCell<String>>,
}

impl MonitorModule {
    pub fn new() -> Self {
        MonitorModule {
            parts: Rc::new(RefCell::new(Parts::default())),
            mode: Rc::new(Cell::new(BarMode::Stacked)),
            history: Rc::new(RefCell::new(History::default())),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(200)),
            bar: 0,
            timer: Timer::default(),
            sampler: false,
            tip: Rc::new(RefCell::new(String::new())),
        }
    }
}

impl Drop for MonitorModule {
    fn drop(&mut self) {
        if self.sampler {
            crate::monitor::release();
        }
    }
}

impl Default for MonitorModule {
    fn default() -> Self {
        Self::new()
    }
}

fn dpi() -> i32 {
    (unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32).max(96)
}

/// Set the lit state of the module to match the open panel.
fn sync_open(ui: &PanelWindow, open: bool) {
    let g = ui.global::<MonitorState>();
    if g.get_open() != open {
        g.set_open(open);
    }
}

/// Put the snapshot on the bar and keep the open panel in step.
fn show(
    ui: &PanelWindow,
    parts: Parts,
    snapshot: &Snapshot,
    mode: BarMode,
    history: &History,
    tip: &Rc<RefCell<String>>,
) {
    let mut lines: Vec<String> = Vec::new();
    if parts.cpu {
        if let Some(cpu) = snapshot.cpu {
            lines.push(format!("CPU {:.0}%", cpu));
        }
    }
    if parts.memory && snapshot.mem_total > 0 {
        let pct = snapshot.mem_used as f32 / snapshot.mem_total as f32 * 100.0;
        lines.push(format!("Memory {:.0}%", pct));
    }
    *tip.borrow_mut() = if lines.is_empty() {
        "System monitor\nClick for details".to_string()
    } else {
        format!("System monitor\n{}\nClick for details", lines.join(" · "))
    };
    let g = ui.global::<MonitorState>();
    let cells: Vec<MonitorCell> = monitor::bar_cells(parts, snapshot, mode)
        .into_iter()
        .map(|cell| {
            let (first, second) = if mode == BarMode::Graph {
                history.graph_for(cell.kind)
            } else {
                (Vec::new(), Vec::new())
            };
            MonitorCell {
                label: cell.label.into(),
                value: cell.value.into(),
                value2: cell.value2.into(),
                two: cell.two,
                x: cell.x,
                y: cell.y,
                width: cell.width,
                height: cell.height,
                history: ModelRc::new(VecModel::from(first)),
                history2: ModelRc::new(VecModel::from(second)),
            }
        })
        .collect();
    g.set_cells(ModelRc::new(VecModel::from(cells)));
    sync_open(ui, crate::popup::monitor_open());
}

impl Module for MonitorModule {
    fn kind(&self) -> &'static str {
        "monitor"
    }

    fn configure(&mut self, cfg: &crate::config::BarCfg) {
        self.bar = crate::active_bar();
        *self.parts.borrow_mut() = cfg.monitor.clone();
        let inset = if cfg.panel.classic { 1.0 } else { 4.0 };
        let content = (cfg.panel.thickness as f32 - 2.0 * inset).max(0.0);
        self.mode
            .set(monitor::bar_mode(!cfg.panel.edge.is_horizontal(), content));
    }

    fn preferred_size(&self, dpi: i32) -> Option<Size> {
        Some(Size::Fixed(monitor::preferred_size(
            self.parts.borrow().clone(),
            self.mode.get(),
            dpi,
        )))
    }

    fn on_bar(&self) -> bool {
        monitor::has_content(self.parts.borrow().clone())
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        if !self.sampler {
            crate::monitor::acquire();
            self.sampler = true;
        }
        let offset = self.offset.clone();
        let length = self.length.clone();
        let parts = self.parts.clone();
        let bar = self.bar;
        ui.global::<MonitorState>().on_toggle(move || {
            if crate::popup::monitor_open() {
                crate::popup::hide_monitor();
                return;
            }
            let snapshot = monitor::sample();
            crate::popup::show_monitor(
                bar,
                parts.borrow().clone(),
                &snapshot,
                offset.get(),
                length.get(),
                dpi(),
            );
        });
        ui.global::<MonitorState>()
            .on_context(|| crate::menu::show_module("monitor"));

        let snapshot = monitor::sample();
        self.history.borrow_mut().push(&snapshot);
        show(
            ui,
            self.parts.borrow().clone(),
            &snapshot,
            self.mode.get(),
            &self.history.borrow(),
            &self.tip,
        );

        let weak = ui.as_weak();
        let parts = self.parts.clone();
        let mode = self.mode.clone();
        let history = self.history.clone();
        let tip = self.tip.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                // Slint runs every bar's timer in whichever bar pumps, so
                // make this bar the active one for the work below.
                crate::with_bar(bar, || {
                    let snapshot = monitor::sample();
                    history.borrow_mut().push(&snapshot);
                    show(
                        &ui,
                        parts.borrow().clone(),
                        &snapshot,
                        mode.get(),
                        &history.borrow(),
                        &tip,
                    );
                    if crate::popup::monitor_open() {
                        crate::popup::set_monitor(bar, parts.borrow().clone(), &snapshot);
                    }
                });
            });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // The panel closes itself when the pointer leaves: clear the lit state.
        sync_open(ui, crate::popup::monitor_open());
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            self.tip.borrow().clone()
        });
    }
}
