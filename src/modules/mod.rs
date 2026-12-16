//! Panel modules.
//!
//! A module has two halves:
//!  * a Slint component in `ui/panel.slint` that draws it (and adapts to
//!    horizontal/vertical via the `vertical` property), and
//!  * a Rust struct here that feeds it data (timers, background services).
//!
//! The host creates a module when its name first appears in the config and
//! drops it when it disappears, so dropping a module must stop everything it
//! started (a `slint::Timer` stops automatically; OS hooks go in `Drop`).
//!
//! To add a module:
//!  1. add a `global XState` and a component to `ui/panel.slint`,
//!     and one `if slot.kind == "x"` line in `PanelWindow`;
//!  2. add `src/modules/x.rs` implementing `Module`;
//!  3. add it to `create()` and `is_builtin()` below.

mod clock;
mod command;
mod desktops;
mod icons;
pub mod launcher;
pub mod media;
mod monitor;
mod system;
mod tasks;
pub mod title;
pub mod tray;
mod volume;
pub mod weather;

use crate::config::BarCfg;
use crate::layout::Size;
use crate::ui::PanelWindow;

pub trait Module {
    /// The name used in `module = "..."` in the config.
    fn kind(&self) -> &'static str;
    /// Called at startup and on every config reload, before `start()` the
    /// first time. Re-read anything the module takes from the config here.
    fn configure(&mut self, _cfg: &BarCfg) {}
    /// Size the module needs instead of the one in the config, in device
    /// pixels (already scaled by `dpi`). `None` keeps the configured size.
    fn preferred_size(&self, _dpi: i32) -> Option<Size> {
        None
    }
    /// Called once when the module becomes active. Push initial data into the
    /// UI and start any timers.
    fn start(&mut self, ui: &PanelWindow);
    /// Called on every host wake-up (timers, input, `host::request_pump()`).
    /// Must be cheap when there is nothing to do.
    fn poll(&mut self, _ui: &PanelWindow) {}
    /// The host placed the module on the bar. `offset` and `length` are device
    /// pixels along the bar's main axis. A module that lays its content out
    /// itself (so it can follow a drag) needs this.
    fn set_slot(&mut self, _offset: i32, _length: i32) {}
    /// The pointer moved over the bar, in device pixels of the panel window.
    fn pointer(&mut self, _x: i32, _y: i32) {}
    /// A mouse button came up. A module that follows a drag ends it here, so it
    /// also ends when the pointer is outside the module.
    fn released(&mut self) {}
}

pub fn create(kind: &str) -> Option<Box<dyn Module>> {
    match kind {
        "clock" => Some(Box::new(clock::ClockModule::new())),
        "command" => Some(Box::new(command::CommandModule::new())),
        "desktops" => Some(Box::new(desktops::DesktopsModule::new())),
        "launcher" => Some(Box::new(launcher::LauncherModule::new())),
        "media" => Some(Box::new(media::MediaModule::new())),
        "monitor" => Some(Box::new(monitor::MonitorModule::new())),
        "tasks" => Some(Box::new(tasks::TasksModule::new())),
        "tray" => Some(Box::new(tray::TrayModule::new())),
        "system" => Some(Box::new(system::SystemModule::new())),
        "title" => Some(Box::new(title::TitleModule::new())),
        "volume" => Some(Box::new(volume::VolumeModule::new())),
        "weather" => Some(Box::new(weather::WeatherModule::new())),
        _ => None, // unknown names are drawn as placeholders by the UI
    }
}

/// Names with a real implementation. Anything else is drawn as a colored
/// placeholder box, except "spacer", which is intentionally empty.
pub fn is_builtin(kind: &str) -> bool {
    matches!(
        kind,
        "clock"
            | "command"
            | "desktops"
            | "launcher"
            | "media"
            | "monitor"
            | "tasks"
            | "tray"
            | "system"
            | "title"
            | "volume"
            | "weather"
            | "spacer"
    )
}
