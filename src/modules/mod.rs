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

mod calendar;
pub mod clipboard;
mod clock;
mod command;
mod desktops;
mod icons;
mod keyboard;
pub mod launcher;
pub mod media;
mod monitor;
mod notes;
pub mod pet;
pub mod recycle;
mod showdesktop;
mod stopwatch;
mod system;
mod tasks;
pub mod title;
pub mod tray;
mod volume;
pub mod wallpaper;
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

/// One module's settings metadata: the config word, the name it shows in the
/// settings window and the size it gets when added to a bar. Every list of
/// module names reads this table.
pub struct ModuleInfo {
    pub kind: &'static str,
    pub title: &'static str,
    /// The config size literal for a newly added module.
    pub size: &'static str,
    /// True when it can be added from the settings mini bar.
    pub in_settings: bool,
}

pub const MODULES: &[ModuleInfo] = &[
    ModuleInfo {
        kind: "launcher",
        title: "Launcher",
        size: "48",
        in_settings: true,
    },
    ModuleInfo {
        kind: "tasks",
        title: "Tasks",
        size: "\"fill\"",
        in_settings: true,
    },
    ModuleInfo {
        kind: "tray",
        title: "Tray",
        size: "120",
        in_settings: true,
    },
    ModuleInfo {
        kind: "clock",
        title: "Clock",
        size: "90",
        in_settings: true,
    },
    ModuleInfo {
        kind: "calendar",
        title: "Date",
        size: "100",
        in_settings: true,
    },
    ModuleInfo {
        kind: "system",
        title: "Gear menu",
        size: "36",
        in_settings: true,
    },
    ModuleInfo {
        kind: "title",
        title: "Title",
        size: "\"fill\"",
        in_settings: true,
    },
    ModuleInfo {
        kind: "media",
        title: "Media",
        size: "170",
        in_settings: true,
    },
    ModuleInfo {
        kind: "volume",
        title: "Volume",
        size: "46",
        in_settings: true,
    },
    ModuleInfo {
        kind: "weather",
        title: "Weather",
        size: "78",
        in_settings: true,
    },
    ModuleInfo {
        kind: "wallpaper",
        title: "Wallpaper",
        size: "40",
        in_settings: true,
    },
    ModuleInfo {
        kind: "monitor",
        title: "Monitors",
        size: "200",
        in_settings: true,
    },
    ModuleInfo {
        kind: "desktops",
        title: "Virtual desktops",
        size: "105",
        in_settings: true,
    },
    ModuleInfo {
        kind: "keyboard",
        title: "Keyboard layout",
        size: "46",
        in_settings: true,
    },
    ModuleInfo {
        kind: "recycle",
        title: "Recycle bin",
        size: "40",
        in_settings: true,
    },
    ModuleInfo {
        kind: "notes",
        title: "Notes",
        size: "48",
        in_settings: true,
    },
    ModuleInfo {
        kind: "clipboard",
        title: "Clipboard",
        size: "40",
        in_settings: true,
    },
    ModuleInfo {
        kind: "pet",
        title: "Virtual pet",
        size: "44",
        in_settings: true,
    },
    ModuleInfo {
        kind: "stopwatch",
        title: "Stopwatch",
        size: "84",
        in_settings: true,
    },
    ModuleInfo {
        kind: "showdesktop",
        title: "Show Desktop",
        size: "40",
        in_settings: true,
    },
    ModuleInfo {
        kind: "spacer",
        title: "Spacer",
        size: "24",
        in_settings: true,
    },
    ModuleInfo {
        kind: "command",
        title: "Command",
        size: "48",
        in_settings: false,
    },
];

/// The settings name of a module, or None for a module the table does not know.
pub fn title(kind: &str) -> Option<&'static str> {
    MODULES.iter().find(|m| m.kind == kind).map(|m| m.title)
}

/// The size a module gets when it is added to a bar.
pub fn default_size(kind: &str) -> &'static str {
    MODULES
        .iter()
        .find(|m| m.kind == kind)
        .map(|m| m.size)
        .unwrap_or("48")
}

pub fn create(kind: &str) -> Option<Box<dyn Module>> {
    match kind {
        "calendar" => Some(Box::new(calendar::CalendarModule::new())),
        "clipboard" => Some(Box::new(clipboard::ClipboardModule::new())),
        "clock" => Some(Box::new(clock::ClockModule::new())),
        "command" => Some(Box::new(command::CommandModule::new())),
        "desktops" => Some(Box::new(desktops::DesktopsModule::new())),
        "keyboard" => Some(Box::new(keyboard::KeyboardModule::new())),
        "launcher" => Some(Box::new(launcher::LauncherModule::new())),
        "media" => Some(Box::new(media::MediaModule::new())),
        "monitor" => Some(Box::new(monitor::MonitorModule::new())),
        "notes" => Some(Box::new(notes::NotesModule::new())),
        "pet" => Some(Box::new(pet::PetModule::new())),
        "recycle" => Some(Box::new(recycle::RecycleModule::new())),
        "showdesktop" => Some(Box::new(showdesktop::ShowDesktopModule::new())),
        "stopwatch" => Some(Box::new(stopwatch::StopwatchModule::new())),
        "tasks" => Some(Box::new(tasks::TasksModule::new())),
        "tray" => Some(Box::new(tray::TrayModule::new())),
        "system" => Some(Box::new(system::SystemModule::new())),
        "title" => Some(Box::new(title::TitleModule::new())),
        "volume" => Some(Box::new(volume::VolumeModule::new())),
        "wallpaper" => Some(Box::new(wallpaper::WallpaperModule::new())),
        "weather" => Some(Box::new(weather::WeatherModule::new())),
        _ => None, // unknown names are drawn as placeholders by the UI
    }
}

/// Names with a real implementation. Anything else is drawn as a colored
/// placeholder box, except "spacer", which is intentionally empty.
pub fn is_builtin(kind: &str) -> bool {
    MODULES.iter().any(|m| m.kind == kind)
}
