//! Config model. Pure data + parsing; no Windows types.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde::Deserialize;

use crate::layout::{Item, Regions, Size};

/// The thinnest and thickest the bar may be, logical pixels. `validate` and the
/// settings window use the same two numbers.
pub const THICKNESS_MIN: i32 = 32;
pub const THICKNESS_MAX: i32 = 120;
/// The most places the weather module keeps saved. The module's right-click
/// menu lists all of them, so the list stays short.
pub const WEATHER_LOCATIONS_MAX: usize = 6;
/// The most a bar corner may be rounded, logical pixels.
pub const RADIUS_MAX: i32 = 40;

/// What the desktop behind the bar shows through. The bar keeps a per-pixel
/// alpha, so `opacity` decides how solid it is.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Transparency {
    /// Solid bar: the desktop never shows through.
    #[default]
    Off,
    /// See-through, showing the desktop as it is.
    Clear,
    /// See-through, keeping most of the bar's colour: the glass look.
    Glass,
    /// See-through, keeping little of the bar's colour: almost clear.
    Frosted,
}

impl Transparency {
    /// 0 off, 1 clear, 2 glass, 3 frosted: the number ui/panel.slint reads.
    pub fn code(self) -> i32 {
        match self {
            Transparency::Off => 0,
            Transparency::Clear => 1,
            Transparency::Glass => 2,
            Transparency::Frosted => 3,
        }
    }

    /// The word the config file uses for this choice.
    pub fn word(self) -> &'static str {
        match self {
            Transparency::Off => "off",
            Transparency::Clear => "clear",
            Transparency::Glass => "glass",
            Transparency::Frosted => "frosted",
        }
    }
}

pub const DEFAULT_CONFIG: &str = r##"# Officiumsera Panel configuration. Saved changes apply live.
#
# Each bar is one [[bar]] table: its own options in [bar.panel], its own
# modules and the settings of those modules. Each screen has its own four
# edges, so a screen can hold one top bar and one bottom bar, and the next
# screen can as well.

# The launcher's own list belongs to the program, not to one bar: every
# launcher, on every bar, shows the same pins.
[launcher]
# Paths to programs or shortcuts, or program names that are in PATH.
# "Friendly name|command" shows your own name under the icon.
# Example: pinned = ["File Explorer|C:\\Windows\\explorer.exe", "notepad"]
pinned = []

# Programs pinned to the task list, shared by every bar's task list. A pinned
# app shows at the front even when it is not running; clicking it starts it.
# "Friendly name|command" works as in [launcher].
[task_pins]
pinned = []
# The order of the task buttons, shared in the same way: dragging a button on
# one bar moves it on every bar. Written by the program.
order = []

# The system tray. There is one tray for the whole program, so these lists are
# shared too: they follow the tray to another bar. `order` and `hidden` are
# written when you drag icons and are best left alone. Icons that are not in
# `order` keep their place at the end; icons in `hidden` live in the popup
# behind the chevron.
[tray]
order = []
hidden = []

# The weather belongs to the whole program: every weather module, on every bar,
# shows the same place with the same units, and they read the weather together.
# A bar's own `[bar.weather]` table sets only its frame and colour. Loading
# another layout keeps this table, so the place and the saved places stay.
[weather]
# A city name, or a zip code in the United States.
city = "New York"
# "imperial" is Fahrenheit and mph; "metric" is Celsius and km/h.
units = "imperial"
# Minutes between two reads of the weather.
refresh = 30
# Places saved in the settings window. The module's right-click menu lists
# them, so one click changes the place on every bar.
locations = []

# Keys. Ctrl+Alt+Space opens the launcher and Ctrl+Alt+S opens the settings
# window. A tap of the Windows key opens the launcher too, as that key opens
# the Start menu in Windows. Set windows_key = false to keep Windows' own
# Start menu on that key; a right click on the launcher button always opens it.
[keys]
windows_key = true

[[bar]]

[bar.panel]
name = "Bar 1"              # the name the settings window shows for this bar
edge = "bottom"            # "top" | "bottom" | "left" | "right"
monitor = 1                # the screen the bar sits on: 1 is the main screen,
                           # 2 the next one, left to right
mode = "full"              # "full" (whole edge) | "dock" (shorter, floating)
autohide = false           # true = the bar leaves its edge, and comes back when
                           # the mouse touches that edge
thickness = 48             # how thick the bar is, logical pixels (32 ... 120)
dock_max_length = 0        # longest dock, logical pixels. A dock is as long as its
                           # modules need, up to this. 0 = one third of the edge;
                           # there the task list hides its extra buttons.
dock_margin = 8            # gap between dock and screen edge (dock mode)
padding = 8                # empty space at both ends of the bar
spacing = 6                # gap between items
background = "#252A30"
text_color = "#FFFFFF"     # colour of the clock and the window titles
font = "Segoe UI"          # font of the text on the bar
radius = 0                 # round the bar's corners, 0 ... 40 pixels
opacity = 100              # how solid the bar is, percent
                           # "off" | "clear" | "glass" | "frosted": what the
                           # desktop behind the bar does. "off" is solid;
                           # "clear" shows it as it is; "glass" keeps more of
                           # the bar's colour, "frosted" keeps less.
transparency = "off"

# What to do with the native Windows taskbar:
#   "off"      - leave it alone
#   "autohide" - auto-hide it (it still appears when the mouse hits the edge)
#   "full"     - auto-hide AND hide its windows so it never appears
hide_native_taskbar = "full"

# Modules are placed in three regions. size is logical pixels or "fill".
# A "fill" item in the center region takes all space between start and end.
# "spacer" is an empty module: it only takes its size.

[[bar.layout.start]]
module = "launcher"
size = 48

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 120

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 90

[[bar.layout.end]]
module = "system"
size = 36

# The task list. Its pinned apps and its button order are in [task_pins] at the
# top of this file, and every bar's task list shows them.
[bar.tasks]
# "running" shows the title of an open window beside its icon. "never"
# shows icons only.
text = "running"
# What a hover shows: "tooltip" shows the title, "live" shows a live preview
# of the window. A pinned app that is not running always shows a tooltip.
preview = "live"
# Quick Launch: pins stay in their own section, and every open window shows in
# a second section, even when its app is pinned.
quick_launch = false
# Width of the Quick Launch section, logical pixels, from the start of the
# task list to its divider. 0 fits every pinned app. Drag the divider on the
# bar to set it; the pins that do not fit move behind the chevron.
quick_launch_width = 0
# Space between two task buttons, in pixels.
spacing = 4
# true: the task buttons stay centred on the bar when windows open and close.
centered = false

# The system tray. Its `order` and `hidden` lists are in [tray] at the top of
# this file.

# The launcher shows a grid button (the app list) and then one icon per pinned
# app. It sizes itself, so the size in the layout is only a fallback. Its pins
# are in [launcher] at the top of this file.
[bar.launcher]
# How many app rows the open list shows before it scrolls.
max_rows = 14

# Clock face: "12h" (with am/pm) or "24h". The date goes "below" the time,
# "beside" it on one line, or not at all ("off").
[bar.clock]
format = "12h"
date = "below"

# A module that runs a command and shows the first line it prints. Add the
# module to a layout first (the settings window offers it), then fill in this
# table. `interval` runs it again after that many seconds; 0 runs it only when
# you click it.
# [bar.command]
# command = "ipconfig | findstr IPv4"
# interval = 0
# label = ""

# The volume module: a speaker and the volume as a number. Add it to a layout
# in the settings window. `steps` is how many percent one notch of the mouse
# wheel changes; a wheel notch over any bar changes the volume.
# `style` is "flat", "raised" or "sunken", and `background` is the colour of
# the cell.
# [bar.volume]
# steps = 1
# style = "flat"

# The media module: previous, play/pause, next and the current song. A click
# on the song opens the playlist window, where you add files, a folder, or an
# .m3u, .m3u8 or .pls playlist. `style` is "flat", "raised" or "sunken", and
# `background` is the colour of the cell.
# [bar.media]
# style = "flat"

# The weather module: the conditions and the temperature. A click opens the
# details and the week ahead; a right click reads it again, offers your saved
# places, or opens this page. The place, the units and the refresh rate are in
# the shared [weather] table at the top of this file, so every weather module
# shows the same. `style` is "flat", "raised" or "sunken", and `background`
# is the colour of the cell.
# [bar.weather]
# style = "flat"
# style = "flat"

# The system monitor: CPU, memory, disk, network, GPU and battery. Each part
# shows on the bar when true. Battery shows only on a laptop. A click opens
# the detail panel. The GPU part needs Windows' GPU performance counters; it
# shows "GPU --" when Windows reports none.
# [bar.monitor]
# cpu = true
# memory = true
# disk = false
# network = false
# gpu = false
# battery = true

# Every module can have a colour of its own. An empty word means the bar's
# colour: background = "#2E8BE0". The launcher, tasks, tray, clock, system
# and title tables all take this key.
#
"##;

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    Left,
    Top,
    Right,
    Bottom,
}

impl Edge {
    pub fn is_horizontal(self) -> bool {
        matches!(self, Edge::Top | Edge::Bottom)
    }

    /// The word the config file uses for this edge.
    pub fn word(self) -> &'static str {
        match self {
            Edge::Left => "left",
            Edge::Top => "top",
            Edge::Right => "right",
            Edge::Bottom => "bottom",
        }
    }

    /// The edge as the settings window numbers it: 0 top, 1 bottom, 2 left,
    /// 3 right.
    pub fn from_choice(v: i32) -> Edge {
        match v {
            0 => Edge::Top,
            2 => Edge::Left,
            3 => Edge::Right,
            _ => Edge::Bottom,
        }
    }

    pub fn choice(self) -> i32 {
        match self {
            Edge::Top => 0,
            Edge::Bottom => 1,
            Edge::Left => 2,
            Edge::Right => 3,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Edge::Left => "left",
            Edge::Top => "top",
            Edge::Right => "right",
            Edge::Bottom => "bottom",
        }
    }
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Full,
    Dock,
}

#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarMode {
    Off,
    Autohide,
    Full,
}

impl TaskbarMode {
    /// The word the config file uses for this mode.
    pub fn word(self) -> &'static str {
        match self {
            TaskbarMode::Off => "off",
            TaskbarMode::Autohide => "autohide",
            TaskbarMode::Full => "full",
        }
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PanelCfg {
    /// What the settings window calls this bar.
    pub name: String,
    pub edge: Edge,
    /// The screen the bar sits on: 1 is the main screen, 2 the next one, in the
    /// order the settings window lists them. A number that is not there means
    /// the main screen.
    pub monitor: i32,
    pub mode: Mode,
    /// True: the bar waits past its edge, and comes back when the pointer
    /// touches that edge.
    pub autohide: bool,
    /// How thick the bar is, logical pixels. `validate` keeps it between
    /// `THICKNESS_MIN` and `THICKNESS_MAX`.
    pub thickness: i32,
    /// Longest dock length, logical pixels. A dock is as long as its modules
    /// need, and this caps that length. 0 means one third of the screen edge:
    /// the task list moves its extra buttons behind the chevron there.
    pub dock_max_length: i32,
    pub dock_margin: i32,
    pub padding: i32,
    pub spacing: i32,
    pub background: String,
    /// Colour of the text on the bar: the clock and the window titles.
    pub text_color: String,
    /// Font of the text on the bar, as Windows names it.
    pub font: String,
    /// Round the bar's corners by this many logical pixels. 0 is square.
    pub radius: i32,
    /// How solid the bar is, percent. Only a `transparency` other than "off"
    /// shows the desktop through it.
    pub opacity: i32,
    /// What the desktop behind the bar does: nothing, plain, glass, frosted.
    pub transparency: Transparency,
    /// True: every module shows on a raised, square cell, the way the Windows
    /// 95 taskbar looked.
    pub classic: bool,
    pub hide_native_taskbar: TaskbarMode,
}

impl Default for PanelCfg {
    fn default() -> Self {
        PanelCfg {
            name: "Bar 1".into(),
            edge: Edge::Bottom,
            monitor: 1,
            mode: Mode::Full,
            autohide: false,
            thickness: 48,
            dock_max_length: 0,
            dock_margin: 8,
            padding: 8,
            spacing: 6,
            background: "#252A30".into(),
            text_color: "#FFFFFF".into(),
            font: "Segoe UI".into(),
            radius: 0,
            opacity: 100,
            transparency: Transparency::Off,
            classic: false,
            // The same as the default file: the bar takes the taskbar's place.
            // A file that says nothing about it gets a hidden taskbar, not a
            // taskbar that only slides away.
            hide_native_taskbar: TaskbarMode::Full,
        }
    }
}

/// `size = 48` or `size = "fill"`.
#[derive(Deserialize, Clone, Debug)]
#[serde(untagged)]
pub enum SizeSpec {
    Px(i32),
    Keyword(String),
}

#[derive(Deserialize, Clone, Debug)]
pub struct ItemCfg {
    pub module: String,
    #[serde(default)]
    pub size: Option<SizeSpec>,
}

impl ItemCfg {
    pub fn resolved_size(&self) -> Size {
        match &self.size {
            Some(SizeSpec::Px(v)) => Size::Fixed((*v).clamp(0, 4000)),
            Some(SizeSpec::Keyword(k)) if k.eq_ignore_ascii_case("fill") => Size::Fill,
            Some(SizeSpec::Keyword(k)) => {
                eprintln!(
                    "unknown size \"{k}\" for module \"{}\"; using 48",
                    self.module
                );
                Size::Fixed(48)
            }
            None => Size::Fixed(48),
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct LayoutCfg {
    #[serde(default)]
    pub start: Vec<ItemCfg>,
    #[serde(default)]
    pub center: Vec<ItemCfg>,
    #[serde(default)]
    pub end: Vec<ItemCfg>,
}

/// The frame under a module: the edge drawn on the bar around its content.
/// Every module can have one, so any look can be rebuilt without a theme.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum FrameStyle {
    #[default]
    Flat,
    Raised,
    /// Pressed in, as the Windows 95 clock box was.
    Sunken,
}

impl FrameStyle {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            FrameStyle::Flat => "flat",
            FrameStyle::Raised => "raised",
            FrameStyle::Sunken => "sunken",
        }
    }

    /// 0 flat, 1 raised, 2 sunken: the number ui/panel.slint draws.
    pub fn code(self) -> i32 {
        match self {
            FrameStyle::Flat => 0,
            FrameStyle::Raised => 1,
            FrameStyle::Sunken => 2,
        }
    }
}

/// Whether an open window shows its title beside the icon.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TasksText {
    #[default]
    Running,
    Never,
}

/// What a hover over a task button shows: the tooltip with the title, or a
/// live preview of the window. A pin that is not running always shows a
/// tooltip.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskPreview {
    Tooltip,
    #[default]
    Live,
}

impl TaskPreview {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            TaskPreview::Tooltip => "tooltip",
            TaskPreview::Live => "live",
        }
    }
}

/// How a task button looks: a flat shape in the bar, or the raised grey box
/// of the Windows 95 look.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TaskStyle {
    #[default]
    Flat,
    Raised,
}

impl TaskStyle {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            TaskStyle::Flat => "flat",
            TaskStyle::Raised => "raised",
        }
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct TasksCfg {
    /// Programs shown at the front of the task list, running or not.
    pub pinned: Vec<String>,
    /// Display order of task buttons, written when you drag them.
    pub order: Vec<String>,
    /// Text beside the icon of an open window, or icons only.
    pub text: TasksText,
    /// What a hover shows: the tooltip or a live window preview.
    pub preview: TaskPreview,
    /// Quick Launch: pins in their own section, and all windows in a second
    /// section.
    pub quick_launch: bool,
    /// Width of the Quick Launch section along the bar, logical pixels. 0 fits
    /// every pinned app.
    pub quick_launch_width: i32,
    /// Raised buttons without the rest of the classic look.
    pub style: TaskStyle,
    /// Space between two task buttons, logical pixels.
    pub spacing: i32,
    /// Keep the task buttons centred on the bar: the module takes only the
    /// room its buttons need, so the layout can centre it.
    pub centered: bool,
    /// Colour behind the buttons, empty for the bar's own colour.
    pub background: String,
}

impl Default for TasksCfg {
    fn default() -> Self {
        TasksCfg {
            pinned: Vec::new(),
            order: Vec::new(),
            text: TasksText::Running,
            preview: TaskPreview::Live,
            quick_launch: false,
            quick_launch_width: 0,
            style: TaskStyle::Flat,
            spacing: 4,
            centered: false,
            background: String::new(),
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct TrayCfg {
    /// Display order of tray icons, written when you drag them.
    pub order: Vec<String>,
    /// Icons that live in the popup instead of the bar.
    pub hidden: Vec<String>,
    /// The frame under the tray icons.
    pub style: FrameStyle,
    /// Colour of the tray cell, empty for the bar's own colour.
    pub background: String,
}

/// The gear button that opens the system panel.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SystemCfg {
    /// The frame under the gear.
    pub style: FrameStyle,
    /// Colour of the gear cell, empty for the bar's own colour.
    pub background: String,
}

/// The picture on the launcher button: nine dots, or four panes in the shape
/// of a waving flag.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LauncherIcon {
    #[default]
    Grid,
    Flag,
    /// A rainbow apple, in the shape of the old System 7 mark.
    Apple,
    /// A solid black apple, as the macOS menu bar shows it.
    #[serde(rename = "apple_black")]
    AppleBlack,
    /// A magnifying glass, for an "Applications" button.
    Search,
    /// The four panes in one shade of blue.
    Blue,
}

impl LauncherIcon {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            LauncherIcon::Grid => "grid",
            LauncherIcon::Flag => "flag",
            LauncherIcon::Apple => "apple",
            LauncherIcon::AppleBlack => "apple_black",
            LauncherIcon::Search => "search",
            LauncherIcon::Blue => "blue",
        }
    }

    /// The number ui/panel.slint draws. It is also the place of the picture in
    /// the settings list, so the two must stay in the same order.
    pub fn code(self) -> i32 {
        match self {
            LauncherIcon::Grid => 0,
            LauncherIcon::Flag => 1,
            LauncherIcon::Apple => 2,
            LauncherIcon::AppleBlack => 3,
            LauncherIcon::Search => 4,
            LauncherIcon::Blue => 5,
        }
    }
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct LauncherCfg {
    /// Programs pinned to the bar: paths, or names found in PATH.
    pub pinned: Vec<String>,
    /// A word beside the icon, as on a Start button. Empty for a bare button.
    pub label: String,
    /// The picture on the button.
    pub icon: LauncherIcon,
    /// A raised button around the icon and the word.
    pub raised: bool,
    /// A circle behind the picture, so a flag becomes an orb.
    pub orb: bool,
    /// Colour of the button, empty for the bar's own colour.
    pub background: String,
    /// Rows in the open app list before it scrolls.
    pub max_rows: i32,
}

impl Default for LauncherCfg {
    fn default() -> Self {
        LauncherCfg {
            pinned: Vec::new(),
            label: String::new(),
            icon: LauncherIcon::Grid,
            raised: false,
            orb: false,
            background: String::new(),
            max_rows: 14,
        }
    }
}

/// The task list's pins, from the top-level `[task_pins]` table. They are
/// shared: every bar's task list shows the same pinned apps.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct TaskPinsCfg {
    pub pinned: Vec<String>,
    /// Display order of the task buttons, written when a button is dragged.
    /// Shared like the pins: every bar's task list shows the same order.
    pub order: Vec<String>,
}

/// Clock face: a 12-hour clock with am/pm, or a 24-hour clock.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClockFormat {
    #[default]
    #[serde(rename = "12h")]
    H12,
    #[serde(rename = "24h")]
    H24,
}

impl ClockFormat {
    pub fn is_24h(self) -> bool {
        matches!(self, ClockFormat::H24)
    }
}

/// Where the date goes beside the time.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum DateMode {
    /// No date, only the time.
    Off,
    /// The date on a second line under the time.
    #[default]
    Below,
    /// The date beside the time, on one line.
    Beside,
}

impl DateMode {
    /// 0 off, 1 below, 2 beside: the number ui/panel.slint reads.
    pub fn code(self) -> i32 {
        match self {
            DateMode::Off => 0,
            DateMode::Below => 1,
            DateMode::Beside => 2,
        }
    }
}

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ClockCfg {
    pub format: ClockFormat,
    /// A pressed-in box behind the time, as the Windows 95 clock had.
    pub sunken: bool,
    /// Where the date goes, if it shows at all.
    pub date: DateMode,
    /// Colour of the clock cell, empty for the bar's own colour.
    pub background: String,
}

/// The window title module: the name of the focused window.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct TitleCfg {
    /// Colour of the title cell, empty for the bar's own colour.
    pub background: String,
}

/// A module that runs a command and shows the first line it prints.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct CommandCfg {
    /// The command line to run, as the Windows command prompt takes it.
    pub command: String,
    /// Run it again after this many seconds. 0 runs it only on a click.
    pub interval: i32,
    /// A word before the output.
    pub label: String,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Colour of the cell, empty for the bar's own colour.
    pub background: String,
}

/// The media module: controls for the bar's own music player.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct MediaCfg {
    /// The frame under the module.
    pub style: FrameStyle,
    /// Colour of the cell, empty for the bar's own colour.
    pub background: String,
}

impl Default for MediaCfg {
    fn default() -> Self {
        MediaCfg {
            style: FrameStyle::Flat,
            background: String::new(),
        }
    }
}

/// The volume module: a speaker and the volume as a number.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct VolumeCfg {
    /// Percent one notch of the mouse wheel changes.
    pub steps: i32,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Colour of the cell, empty for the bar's own colour.
    pub background: String,
}

impl Default for VolumeCfg {
    fn default() -> Self {
        VolumeCfg {
            steps: 1,
            style: FrameStyle::Flat,
            background: String::new(),
        }
    }
}

/// Fahrenheit and miles per hour, or Celsius and kilometres per hour.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WeatherUnits {
    #[default]
    Imperial,
    Metric,
}

impl WeatherUnits {
    pub fn is_metric(self) -> bool {
        self == WeatherUnits::Metric
    }

    /// The word the config file uses for this choice.
    pub fn word(self) -> &'static str {
        match self {
            WeatherUnits::Imperial => "imperial",
            WeatherUnits::Metric => "metric",
        }
    }
}

/// The weather module: the conditions and the temperature on the bar.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct WeatherCfg {
    /// A city name, or a zip code in the United States. Copied from the shared
    /// `[weather]` table.
    pub city: String,
    /// Fahrenheit and mph, or Celsius and km/h. Copied from `[weather]`.
    pub units: WeatherUnits,
    /// Minutes between two reads of the weather. Copied from `[weather]`.
    pub refresh: i32,
    /// Saved places. Copied from `[weather]`.
    pub locations: Vec<String>,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Colour of the cell, empty for the bar's own colour.
    pub background: String,
}

impl Default for WeatherCfg {
    fn default() -> Self {
        WeatherCfg {
            city: "New York".to_string(),
            units: WeatherUnits::Imperial,
            refresh: 30,
            locations: Vec::new(),
            style: FrameStyle::Flat,
            background: String::new(),
        }
    }
}

/// The weather belongs to the whole program: every weather module, on every
/// bar, shows the same place with the same units, and they read the weather
/// together. This is the top-level `[weather]` table. Each bar's own
/// `[bar.weather]` table sets only its frame and its colour.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct WeatherSharedCfg {
    /// A city name, or a zip code in the United States.
    pub city: String,
    /// Fahrenheit and mph, or Celsius and km/h.
    pub units: WeatherUnits,
    /// Minutes between two reads of the weather.
    pub refresh: i32,
    /// Saved places, offered on the settings page and in the module's menu.
    pub locations: Vec<String>,
}

impl Default for WeatherSharedCfg {
    fn default() -> Self {
        WeatherSharedCfg {
            city: WeatherCfg::default().city,
            units: WeatherUnits::Imperial,
            refresh: 30,
            locations: Vec::new(),
        }
    }
}

/// The system monitor module: which parts show on the bar and in the panel.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct MonitorCfg {
    pub cpu: bool,
    pub memory: bool,
    pub disk: bool,
    pub network: bool,
    pub gpu: bool,
    pub battery: bool,
}

impl Default for MonitorCfg {
    fn default() -> Self {
        MonitorCfg {
            cpu: true,
            memory: true,
            disk: false,
            network: false,
            gpu: false,
            battery: true,
        }
    }
}

/// The keys that open the panel's own windows, from the top-level `[keys]`
/// table.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct KeysCfg {
    /// A tap of the Windows key opens the launcher, as that key opens the
    /// Start menu in Windows. False leaves the Start menu on the key.
    pub windows_key: bool,
}

impl Default for KeysCfg {
    fn default() -> Self {
        KeysCfg { windows_key: true }
    }
}

/// One bar: its options, its own modules, and the settings of those modules.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct BarCfg {
    pub panel: PanelCfg,
    pub layout: LayoutCfg,
    pub launcher: LauncherCfg,
    pub tasks: TasksCfg,
    pub clock: ClockCfg,
    pub tray: TrayCfg,
    pub system: SystemCfg,
    pub title: TitleCfg,
    pub command: CommandCfg,
    pub media: MediaCfg,
    pub volume: VolumeCfg,
    pub weather: WeatherCfg,
    pub monitor: MonitorCfg,
}

impl BarCfg {
    /// True when this bar's layout holds a module of that kind.
    pub fn shows(&self, kind: &str) -> bool {
        self.layout
            .start
            .iter()
            .chain(&self.layout.center)
            .chain(&self.layout.end)
            .any(|item| item.module.eq_ignore_ascii_case(kind))
    }

    /// The frame a module shows, from its own `[bar.<module>]` settings. The
    /// launcher and the task list draw their own buttons, so they are flat. A
    /// new module with a frame adds a `style` field and a line here.
    pub fn frame(&self, kind: &str) -> FrameStyle {
        match kind {
            "tray" => self.tray.style,
            "system" => self.system.style,
            "command" => self.command.style,
            "media" => self.media.style,
            "volume" => self.volume.style,
            "weather" => self.weather.style,
            "clock" if self.clock.sunken => FrameStyle::Sunken,
            _ => FrameStyle::Flat,
        }
    }

    /// The colour behind a module, when the module's own setting gives one.
    /// An empty setting means the bar's colour shows through.
    pub fn tint(&self, kind: &str) -> Option<(u8, u8, u8)> {
        let text = match kind {
            "launcher" => &self.launcher.background,
            "tasks" => &self.tasks.background,
            "tray" => &self.tray.background,
            "clock" => &self.clock.background,
            "system" => &self.system.background,
            "title" => &self.title.background,
            "command" => &self.command.background,
            "media" => &self.media.background,
            "volume" => &self.volume.background,
            "weather" => &self.weather.background,
            _ => return None,
        };
        if text.trim().is_empty() {
            None
        } else {
            parse_color(text)
        }
    }

    /// The alpha of the bar itself: 255 when the desktop must not show through,
    /// 0 for a clear bar, which uses no colour at all. A glass bar keeps most of
    /// its colour, so the desktop shows softly through it; a frosted bar keeps
    /// less, so it looks almost clear.
    pub fn alpha(&self) -> u8 {
        let solid = self.panel.opacity.clamp(0, 100) as u32;
        let percent = match self.panel.transparency {
            Transparency::Off => 100,
            Transparency::Clear => 0,
            Transparency::Glass => solid * 7 / 10,
            Transparency::Frosted => solid * 4 / 10,
        };
        (percent * 255 / 100) as u8
    }

    fn validate(&mut self) {
        {
            let p = &mut self.panel;
            if p.name.trim().is_empty() {
                p.name = PanelCfg::default().name;
            }
            p.monitor = p.monitor.max(1);
            p.thickness = p.thickness.clamp(THICKNESS_MIN, THICKNESS_MAX);
            p.dock_max_length = p.dock_max_length.clamp(0, 10_000);
            p.dock_margin = p.dock_margin.clamp(0, 200);
            p.padding = p.padding.clamp(0, 200);
            p.spacing = p.spacing.clamp(0, 200);
            p.radius = p.radius.clamp(0, RADIUS_MAX);
            p.opacity = p.opacity.clamp(20, 100);
        }
        let p = &mut self.panel;
        self.launcher.max_rows = self.launcher.max_rows.clamp(3, 40);
        self.tasks.spacing = self.tasks.spacing.clamp(0, 24);
        self.tasks.quick_launch_width = self.tasks.quick_launch_width.clamp(0, 10_000);
        self.command.interval = self.command.interval.clamp(0, 86_400);
        self.volume.steps = self.volume.steps.clamp(1, 10);
        if self.weather.city.trim().is_empty() {
            self.weather.city = WeatherCfg::default().city;
        }
        // A read every few seconds would only cost network and power.
        self.weather.refresh = self.weather.refresh.clamp(5, 1440);
        if parse_color(&p.background).is_none() {
            eprintln!("bad background color \"{}\"; using default", p.background);
            p.background = PanelCfg::default().background;
        }
        if parse_color(&p.text_color).is_none() {
            p.text_color = PanelCfg::default().text_color;
        }
        if p.font.trim().is_empty() {
            p.font = PanelCfg::default().font;
        }
    }

    /// The length a dock needs for the modules in the config: padding, the
    /// modules at their configured size, and the gaps between them. A module
    /// that sizes itself (the task list) makes the bar longer at run time: see
    /// `crate::set_dock_want`. A "fill" item counts as one button here, which
    /// is only the size the dock has before that module asked.
    pub fn content_length(&self, dpi: i32) -> i32 {
        let s = |v: i32| v * dpi / 96;
        let items: Vec<&ItemCfg> = self
            .layout
            .start
            .iter()
            .chain(&self.layout.center)
            .chain(&self.layout.end)
            .collect();
        let mut total = s(self.panel.padding) * 2;
        for item in &items {
            total += match item.resolved_size() {
                Size::Fixed(n) => s(n),
                Size::Fill => s(48),
            };
        }
        total + s(self.panel.spacing) * (items.len() as i32 - 1).max(0)
    }

    /// Convert to layout input, scaling logical sizes to device pixels.
    pub fn regions(&self, dpi: i32) -> Regions {
        let conv = |v: &Vec<ItemCfg>| -> Vec<Item> {
            v.iter()
                .map(|i| Item {
                    name: i.module.clone(),
                    size: i.resolved_size().scaled(dpi),
                })
                .collect()
        };
        Regions {
            start: conv(&self.layout.start),
            center: conv(&self.layout.center),
            end: conv(&self.layout.end),
        }
    }
}

/// The whole file: the bars, in file order. One `[[bar]]` table per bar.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Config {
    /// One `[[bar]]` table per bar.
    #[serde(rename = "bar")]
    pub bars: Vec<BarCfg>,
    /// The launcher's pins, from the top-level `[launcher]` table. They are
    /// shared: every bar's launcher gets a copy, so a pin made on one bar
    /// shows on all of them.
    pub launcher: LauncherCfg,
    /// The task list's pinned apps, from the top-level `[task_pins]` table.
    /// Also shared, for the same reason as the launcher's lists.
    pub task_pins: TaskPinsCfg,
    /// The tray's order and hidden list, from the top-level `[tray]` table.
    /// There is one tray, so it keeps its lists when it moves to another bar.
    pub tray: TrayCfg,
    /// The weather's place, units, refresh rate and saved places, from the
    /// top-level `[weather]` table. The weather belongs to the whole program,
    /// so every weather module shows the same place.
    pub weather: WeatherSharedCfg,
    /// The keys that open the launcher and the settings window, from the
    /// top-level `[keys]` table.
    pub keys: KeysCfg,
}

impl Config {
    pub fn builtin() -> Config {
        Config::parse(DEFAULT_CONFIG).expect("built-in default config must parse")
    }

    /// Read the text. A file from an older build holds one bar in `[panel]`;
    /// it reads as one bar here, and `load` writes the new shape back.
    pub fn parse(text: &str) -> Result<Config, String> {
        let mut cfg = Config::parse_raw(text)?;
        cfg.validate();
        Ok(cfg)
    }

    /// Read the text without the repairs that change values, so `load` can see
    /// what the file itself says.
    fn parse_raw(text: &str) -> Result<Config, String> {
        let migrated;
        let text = match upgrade_to_bars(text) {
            Some(new) => {
                migrated = new;
                migrated.as_str()
            }
            None => text,
        };
        // One set of launcher and task lists for the whole program, even when
        // the text still keeps them in its bar tables.
        let shared = upgrade_shared_lists(text);
        let text = shared.as_deref().unwrap_or(text);
        let mut cfg = parse_toml(text)?;
        // Before the shared `[weather]` table, each bar kept its own copy of
        // the place. The first bar that shows the module says what the file
        // means, and every bar follows it.
        if !text.lines().any(|l| l.trim() == "[weather]") {
            let first = cfg
                .bars
                .iter()
                .position(|b| b.shows("weather"))
                .unwrap_or(0);
            if let Some(bar) = cfg.bars.get(first) {
                cfg.weather = WeatherSharedCfg {
                    city: bar.weather.city.clone(),
                    units: bar.weather.units,
                    refresh: bar.weather.refresh,
                    locations: bar.weather.locations.clone(),
                };
            }
        }
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut fixed = text.clone();
        // An older build wrote several modules under one `[[layout.*]]` table.
        // TOML reads that as a duplicate key, so the modules are split into one
        // table each before the file is read.
        if let Some(f) = repair_layout(&fixed) {
            fixed = f;
        }
        // Older files set `use_24h`; write the new `format` key in place, so
        // the setting is always in the file.
        if let Some(f) = upgrade_clock_format(&fixed) {
            fixed = f;
        }
        // Older files hold one bar, under `[panel]`.
        if let Some(f) = upgrade_to_bars(&fixed) {
            fixed = f;
        }
        // A partly upgraded file keeps a bare `[clock]` and the like.
        if let Some(f) = repair_stray_tables(&fixed) {
            fixed = f;
        }
        // An older layout save copied the comment lines above the modules.
        if let Some(f) = tidy_layout_comments(&fixed) {
            fixed = f;
        }
        // The launcher's pins, and the task list's pins, move into one table
        // each, so all bars share them.
        if let Some(f) = upgrade_shared_lists(&fixed) {
            fixed = f;
        }
        // The file must read back: a repair that does not read is not saved.
        let mut cfg = Config::parse_raw(&fixed)?;
        let before: Vec<Edge> = cfg.bars.iter().map(|b| b.panel.edge).collect();
        cfg.validate();
        if fixed != text {
            if let Err(e) = std::fs::write(path, &fixed) {
                eprintln!("could not save {}: {e}", path.display());
            }
        }
        // A bar that had to move to another edge is written down too, so the
        // file says where the bar is.
        for (i, bar) in cfg.bars.iter().enumerate() {
            if before.get(i) != Some(&bar.panel.edge) {
                let value = toml_string(bar.panel.edge.word());
                if let Err(e) = set_bar_key(path, i, "panel", "edge", &value) {
                    eprintln!("could not save the edge of bar {i}: {e}");
                }
            }
        }
        Ok(cfg)
    }

    /// An edge of one screen that no bar uses yet, in the order a new bar tries
    /// them.
    pub fn free_edge(&self, monitor: i32) -> Option<Edge> {
        let monitor = monitor.max(1);
        [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right]
            .into_iter()
            .find(|e| {
                !self
                    .bars
                    .iter()
                    .any(|b| b.panel.monitor.max(1) == monitor && b.panel.edge == *e)
            })
    }

    /// The first screen that still has a free edge, with that edge. A screen
    /// takes a new bar before the next screen does. `screens` is how many
    /// screens the panel knows.
    pub fn free_spot(&self, screens: i32) -> Option<(i32, Edge)> {
        (1..=screens.max(1)).find_map(|n| self.free_edge(n).map(|e| (n, e)))
    }

    fn validate(&mut self) {
        // A file always has a bar, so the program has something to show.
        if self.bars.is_empty() {
            self.bars.push(BarCfg::default());
        }
        // One bar per edge of each screen: two bars on one edge of one screen
        // would sit on top of each other. Each screen has its own four edges,
        // so the same edge on another screen is free. The first bar keeps its
        // edge; a later one moves to a free edge of its own screen.
        let mut taken: Vec<(i32, Edge)> = Vec::new();
        for bar in &mut self.bars {
            let screen = bar.panel.monitor.max(1);
            if taken.contains(&(screen, bar.panel.edge)) {
                if let Some(free) = [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right]
                    .into_iter()
                    .find(|e| !taken.contains(&(screen, *e)))
                {
                    bar.panel.edge = free;
                }
            }
            let key = (screen, bar.panel.edge);
            if !taken.contains(&key) {
                taken.push(key);
            }
        }
        for bar in &mut self.bars {
            bar.validate();
        }
        // The weather belongs to the whole program too: every bar shows the
        // same place with the same units, and they read it together. The place
        // and the saved places are made clean here, once.
        self.weather.city = self.weather.city.trim().to_string();
        if self.weather.city.is_empty() {
            self.weather.city = WeatherSharedCfg::default().city;
        }
        self.weather.refresh = self.weather.refresh.clamp(5, 1440);
        let mut places: Vec<String> = Vec::new();
        for place in &self.weather.locations {
            let place = place.trim();
            if !place.is_empty() && !places.iter().any(|p| p.eq_ignore_ascii_case(place)) {
                places.push(place.to_string());
            }
        }
        places.truncate(WEATHER_LOCATIONS_MAX);
        self.weather.locations = places;
        // One set of lists for the whole program: every bar's launcher gets the
        // shared pins, and every task list gets the same pins. The bar keeps
        // its own `max_rows`, which is only how tall the app list is.
        for bar in &mut self.bars {
            bar.launcher.pinned = self.launcher.pinned.clone();
            bar.tasks.pinned = self.task_pins.pinned.clone();
            bar.tasks.order = self.task_pins.order.clone();
            bar.tray.order = self.tray.order.clone();
            bar.tray.hidden = self.tray.hidden.clone();
            bar.weather.city = self.weather.city.clone();
            bar.weather.units = self.weather.units;
            bar.weather.refresh = self.weather.refresh;
            bar.weather.locations = self.weather.locations.clone();
        }
    }

    /// The first bar. The parts of the program that are not bar aware yet use
    /// it.
    pub fn bar(&self) -> &BarCfg {
        static FALLBACK: OnceLock<BarCfg> = OnceLock::new();
        self.bars
            .first()
            .unwrap_or_else(|| FALLBACK.get_or_init(BarCfg::default))
    }
}

/// Code that is not bar aware yet reads the first bar's settings as if they
/// were the whole config.
impl std::ops::Deref for Config {
    type Target = BarCfg;

    fn deref(&self) -> &BarCfg {
        self.bar()
    }
}

impl std::ops::DerefMut for Config {
    fn deref_mut(&mut self) -> &mut BarCfg {
        if self.bars.is_empty() {
            self.bars.push(BarCfg::default());
        }
        &mut self.bars[0]
    }
}

/// Quote a string for the config file.
fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The line range of one bar in the file: from its `[[bar]]` header to the line
/// before the next bar's header, the next table of the whole file, or the end
/// of the file.
///
/// The shared tables (`[launcher]`, `[task_pins]`, `[tray]`) can sit between
/// two bars, or after the last one. They belong to the program, not to the bar
/// before them: without this, removing a bar took them with it, and the pinned
/// apps and hidden tray icons were gone.
fn bar_block(lines: &[String], index: usize) -> Option<(usize, usize)> {
    let headers: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| l.trim() == "[[bar]]")
        .map(|(i, _)| i)
        .collect();
    let start = *headers.get(index)?;
    let mut end = lines.len();
    for (at, line) in lines.iter().enumerate().skip(start + 1) {
        let line = line.trim();
        if !line.starts_with('[') {
            continue;
        }
        // `[[bar]]` for the next bar, `[bar.panel]` and `[[bar.layout.end]]`
        // for this one; any other table is no part of a bar.
        let name = line.trim_start_matches('[').trim_end_matches(']');
        if name == "bar" || !name.starts_with("bar.") {
            end = at;
            break;
        }
    }
    Some((start, end))
}

fn join_lines(lines: &[String], newline: &str) -> String {
    let mut out = lines.join(newline);
    out.push_str(newline);
    out
}

/// Replace one value of one bar: a key of the bar's own table when `table` is
/// empty, or a key of one of its sub-tables ("tasks", "launcher", ...). The
/// rest of the file (comments, other bars) stays as it is. `value` is written
/// as it is, so a string keeps its quotes.
fn set_bar_key(
    path: &Path,
    index: usize,
    table: &str,
    key: &str,
    value: &str,
) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_bar_key_in(&old, index, table, key, value)?;
    write_config(path, &old, new)
}

/// The text work of `set_bar_key`, so several keys can be set before the file
/// is written once.
fn set_bar_key_in(
    text: &str,
    index: usize,
    table: &str,
    key: &str,
    value: &str,
) -> Result<String, String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    let (bs, be) =
        bar_block(&lines, index).ok_or_else(|| format!("the config file has no bar {index}"))?;
    let line = format!("{key} = {value}");

    // Where the keys of this table are. The bar's own keys end at its first
    // sub-table; a sub-table ends at the next table.
    let (start, end) = if table.is_empty() {
        let end = lines[bs + 1..be]
            .iter()
            .position(|l| l.trim_start().starts_with('['))
            .map(|i| bs + 1 + i)
            .unwrap_or(be);
        (bs, end)
    } else {
        let header = format!("[bar.{table}]");
        match lines[bs..be].iter().position(|l| l.trim() == header) {
            Some(i) => {
                let start = bs + i;
                let end = lines[start + 1..be]
                    .iter()
                    .position(|l| l.trim_start().starts_with('['))
                    .map(|j| start + 1 + j)
                    .unwrap_or(be);
                (start, end)
            }
            None => {
                // The bar has no such table yet: add it after its modules.
                let mut out = lines.clone();
                let mut at = be;
                while at > bs + 1 && out[at - 1].trim().is_empty() {
                    at -= 1;
                }
                out.insert(at, String::new());
                out.insert(at + 1, header);
                out.insert(at + 2, line);
                return Ok(join_lines(&out, newline));
            }
        }
    };

    let found = lines[start + 1..end]
        .iter()
        .position(|l| {
            let t = l.trim_start();
            t.starts_with(key) && t[key.len()..].trim_start().starts_with('=')
        })
        .map(|i| start + 1 + i);

    match found {
        Some(i) => {
            // An array can span several lines; find where it closes.
            let mut last = i;
            if value.starts_with('[') {
                let mut depth = 0i32;
                for (j, l) in lines.iter().enumerate().skip(i) {
                    for c in l.chars() {
                        match c {
                            '[' => depth += 1,
                            ']' => depth -= 1,
                            _ => {}
                        }
                    }
                    last = j;
                    if depth <= 0 {
                        break;
                    }
                }
            }
            lines.splice(i..=last, [line]);
        }
        None => lines.insert(start + 1, line),
    }
    Ok(join_lines(&lines, newline))
}

/// Write the config file only when the new text still parses. If it does not,
/// put the old text back and report the error: the bar must never read a file
/// that its own settings window broke.
fn write_config(path: &Path, old: &str, new: String) -> Result<(), String> {
    match Config::parse(&new) {
        Ok(_) => std::fs::write(path, new).map_err(|e| e.to_string()),
        Err(e) => {
            let _ = std::fs::write(path, old);
            Err(format!("the new config does not parse: {e}"))
        }
    }
}

/// Replace one value inside `[bar.section]` of the first bar, and keep the rest
/// of the file exactly as it is. The bar's own options are in `panel`.
pub fn set_value(
    path: &Path,
    bar: usize,
    section: &str,
    key: &str,
    value: &str,
) -> Result<(), String> {
    set_bar_key(path, bar, section, key, value)
}

/// The config as the file holds it now. A quick series of changes builds on
/// the file, not on the copy the bar loaded: the watcher can reload the bars
/// between two of them.
pub fn file_config() -> Config {
    Config::load(&config_path()).unwrap_or_else(|_| crate::current_config())
}

/// Replace the pinned apps of the task list in the top-level `[task_pins]`
/// table, keeping the rest of the file. Every bar's task list reads it.
pub fn set_task_pins(path: &Path, entries: &[String]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "task_pins", "pinned", &list_literal(entries))?;
    write_config(path, &old, new)
}

/// Replace the display order of the task buttons in the top-level `[task_pins]`
/// table. Every bar's task list reads it, so a drag on one bar shows on all.
pub fn set_task_order(path: &Path, entries: &[String]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "task_pins", "order", &list_literal(entries))?;
    write_config(path, &old, new)
}

/// True when the `[header]` table of the text holds `key`.
fn table_has_key(text: &str, header: &str, key: &str) -> bool {
    let mut inside = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == header;
            continue;
        }
        if inside && line.split('=').next().unwrap_or("").trim() == key {
            return true;
        }
    }
    false
}

/// Replace several lists inside the top-level `[table]` with one write. The
/// config watcher reloads the file after every write, so two writes would let a
/// reload come between them and put the first list back (the tray's order and
/// hidden list are saved together for this reason).
pub fn set_shared_lists(
    path: &Path,
    table: &str,
    lists: &[(&str, Vec<String>)],
) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut text = old.clone();
    for (key, entries) in lists {
        text = set_table_key(&text, table, key, &list_literal(entries))?;
    }
    write_config(path, &old, text)
}

/// Replace one list in the top-level `[launcher]` table, keeping the rest of
/// the file. Every bar's launcher reads this list.
pub fn set_launcher_list(path: &Path, key: &str, entries: &[String]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "launcher", key, &list_literal(entries))?;
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[weather]` table, keeping the rest of
/// the file. Every weather module reads it, so one change reaches them all.
pub fn set_weather_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "weather", key, value)?;
    write_config(path, &old, new)
}

/// Replace the saved places in the shared `[weather]` table.
pub fn set_weather_places(path: &Path, places: &[String]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "weather", "locations", &list_literal(places))?;
    write_config(path, &old, new)
}

/// Keep the shared weather when another layout becomes the config. The place,
/// the units, how often the weather reads again and the saved places belong to
/// the whole program, so a layout switch does not change them.
fn keep_weather(path: &Path, old: &WeatherSharedCfg) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut new = text.clone();
    let pairs = [
        ("city", toml_string(&old.city)),
        ("units", toml_string(old.units.word())),
        ("refresh", old.refresh.to_string()),
        ("locations", list_literal(&old.locations)),
    ];
    for (key, value) in pairs {
        new = set_table_key(&new, "weather", key, &value)?;
    }
    write_config(path, &text, new)
}

/// Set one key in the shared top-level `[keys]` table, keeping the rest of the
/// file. The settings window writes the Windows key option here.
pub fn set_keys_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "keys", key, value)?;
    write_config(path, &old, new)
}

/// Keep the keys option when another layout becomes the config. It belongs to
/// the whole program, like the weather, so a layout switch does not turn the
/// Windows key back on.
fn keep_keys(path: &Path, old: &KeysCfg) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&text, "keys", "windows_key", &old.windows_key.to_string())?;
    write_config(path, &text, new)
}

/// Set one key inside the top-level `[table]` of the file, and add the table at
/// the end when it is not there yet.
fn set_table_key(text: &str, table: &str, key: &str, value: &str) -> Result<String, String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    let header = format!("[{table}]");
    let line = format!("{key} = {value}");
    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        lines.push(String::new());
        lines.push(header);
        lines.push(line);
        lines.push(String::new());
        return Ok(join_lines(&lines, newline));
    };
    let end = lines[start + 1..]
        .iter()
        .position(|l| l.trim_start().starts_with('['))
        .map(|i| start + 1 + i)
        .unwrap_or(lines.len());
    let found = lines[start + 1..end]
        .iter()
        .position(|l| {
            let t = l.trim_start();
            t.starts_with(key) && t[key.len()..].trim_start().starts_with('=')
        })
        .map(|i| start + 1 + i);
    match found {
        Some(i) => {
            // An array can span several lines; find where it closes.
            let mut last = i;
            if value.starts_with('[') {
                let mut depth = 0i32;
                for (j, l) in lines.iter().enumerate().skip(i) {
                    for c in l.chars() {
                        match c {
                            '[' => depth += 1,
                            ']' => depth -= 1,
                            _ => {}
                        }
                    }
                    last = j;
                    if depth <= 0 {
                        break;
                    }
                }
            }
            lines.splice(i..=last, [line]);
        }
        None => lines.insert(start + 1, line),
    }
    Ok(join_lines(&lines, newline))
}

/// Replace one string list inside `[section]`, keeping the rest of the file.
/// The bar lists are shared now, so only the tests still write one bar's list.
#[cfg(test)]
pub fn set_list(
    path: &Path,
    bar: usize,
    section: &str,
    key: &str,
    entries: &[String],
) -> Result<(), String> {
    let value = format!(
        "[{}]",
        entries
            .iter()
            .map(|e| toml_string(e))
            .collect::<Vec<_>>()
            .join(", ")
    );
    set_bar_key(path, bar, section, key, &value)
}

/// Replace the three `[[bar.layout.*]]` tables of the first bar, and keep the
/// rest of the file as it is. Each entry is the module name and its size as the
/// file writes it: `"48"`, or `"\"fill\""` for a fill item.
pub fn set_layout(
    path: &Path,
    bar: usize,
    start: &[(String, String)],
    center: &[(String, String)],
    end: &[(String, String)],
) -> Result<(), String> {
    set_bar_layout(path, bar, start, center, end)
}

/// Append a new bar at the end of the file: a launcher, a clock and a gear, so
/// it is useful and the settings window can always be reached. The caller picks
/// a screen and an edge that no bar on that screen uses.
pub fn add_bar(
    path: &Path,
    name: &str,
    edge: Edge,
    monitor: i32,
    taskbar: TaskbarMode,
) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let old = text.clone();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text;
    if !out.ends_with('\n') {
        out.push_str(newline);
    }
    out.push_str(newline);
    for line in [
        "[[bar]]".to_string(),
        String::new(),
        "[bar.panel]".to_string(),
        format!("name = {}", toml_string(name)),
        format!("edge = {}", toml_string(edge.word())),
        format!("monitor = {}", monitor.max(1)),
        // The new bar does what the program does now; a bar without this line
        // would set the taskbar back to what the built-in default says.
        format!("hide_native_taskbar = {}", toml_string(taskbar.word())),
        String::new(),
        "[[bar.layout.start]]".to_string(),
        "module = \"launcher\"".to_string(),
        "size = 48".to_string(),
        String::new(),
        "[[bar.layout.end]]".to_string(),
        "module = \"clock\"".to_string(),
        "size = 90".to_string(),
        String::new(),
        "[[bar.layout.end]]".to_string(),
        "module = \"system\"".to_string(),
        "size = 36".to_string(),
    ] {
        out.push_str(&line);
        out.push_str(newline);
    }
    write_config(path, &old, out)
}

/// Remove one bar from the file. The last bar stays: the program must always
/// have a bar to show.
pub fn remove_bar(path: &Path, index: usize) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let old = text.clone();
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    let bars = lines.iter().filter(|l| l.trim() == "[[bar]]").count();
    if bars <= 1 {
        return Err("the last bar stays".to_string());
    }
    let (start, end) =
        bar_block(&lines, index).ok_or_else(|| format!("the config file has no bar {index}"))?;
    lines.drain(start..end);
    // A bar that is now last can leave an empty gap at the end of the file.
    while lines.len() > 1 && lines.last().is_some_and(|l| l.trim().is_empty()) {
        lines.pop();
    }
    write_config(path, &old, join_lines(&lines, newline))
}

/// The layout tables of one bar, in the shape the file writes them.
fn set_bar_layout(
    path: &Path,
    index: usize,
    start: &[(String, String)],
    center: &[(String, String)],
    end: &[(String, String)],
) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_bar_layout_in(&old, index, start, center, end)?;
    write_config(path, &old, new)
}

/// The text work of `set_bar_layout`, so a copy can write the modules and the
/// bar's options together.
fn set_bar_layout_in(
    text: &str,
    index: usize,
    start: &[(String, String)],
    center: &[(String, String)],
    end: &[(String, String)],
) -> Result<String, String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    let (bs, be) =
        bar_block(&lines, index).ok_or_else(|| format!("the config file has no bar {index}"))?;

    // Each module is a table of its own: TOML has no list of tables under one
    // header, so two modules under one header would be a duplicate key.
    let mut tables = vec![
        String::new(),
        "# Modules are placed in three regions. size is logical pixels or \"fill\".".to_string(),
        "# A \"fill\" item in the center region takes all space between start and end.".to_string(),
    ];
    for (name, items) in [("start", start), ("center", center), ("end", end)] {
        for (module, size) in items {
            tables.push(String::new());
            tables.push(format!("[[bar.layout.{name}]]"));
            tables.push(format!("module = \"{module}\""));
            tables.push(format!("size = {size}"));
        }
    }

    let first = lines[bs..be]
        .iter()
        .position(|l| l.trim_start().starts_with("[[bar.layout."))
        .map(|i| bs + i);
    let last = lines[bs..be]
        .iter()
        .rposition(|l| l.trim_start().starts_with("[[bar.layout."))
        .map(|i| bs + i);
    match (first, last) {
        (Some(f), Some(l)) => {
            // The empty and comment lines above the first table belong to the
            // block, so the new block replaces them instead of adding to them.
            let mut from = f;
            while from > bs + 1 {
                let t = lines[from - 1].trim_start();
                if t.is_empty() || t.starts_with('#') {
                    from -= 1;
                } else {
                    break;
                }
            }
            let mut to = l + 1;
            while to < be && !lines[to].trim_start().starts_with('[') {
                to += 1;
            }
            lines.splice(from..to, tables);
        }
        _ => {
            // No modules yet: put them between the bar's keys and its tables.
            let at = lines[bs + 1..be]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map(|i| bs + 1 + i)
                .unwrap_or(be);
            lines.splice(at..at, tables);
        }
    }
    Ok(join_lines(&lines, newline))
}

/// Copy bar `from` onto bar `to`: its modules and where they sit, and every
/// setting that makes it look the way it does (mode, thickness, dock margin and
/// limit, padding, spacing, colours, font, the taskbar mode). The edge stays:
/// that is where the bar is, and no two bars may share it. The name stays too,
/// so the sidebar can tell the bars apart. The tray works on one bar only, so it
/// is left out of the copy: `true` says that happened.
pub fn copy_bar(path: &Path, from: usize, to: usize) -> Result<bool, String> {
    if from == to {
        return Ok(false);
    }
    let cfg = Config::load(path)?;
    let src = cfg
        .bars
        .get(from)
        .ok_or_else(|| format!("the config file has no bar {from}"))?;
    let (start, center, end) = layout_tables(src);
    let mut tray = false;
    let mut without_tray = |list: Vec<(String, String)>| -> Vec<(String, String)> {
        list.into_iter()
            .filter(|(name, _)| {
                if name == "tray" {
                    tray = true;
                    false
                } else {
                    true
                }
            })
            .collect()
    };
    let start = without_tray(start);
    let center = without_tray(center);
    let end = without_tray(end);

    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut text = old.clone();
    let p = &src.panel;
    let mode = match p.mode {
        Mode::Full => "full",
        Mode::Dock => "dock",
    };
    let taskbar = p.hide_native_taskbar.word();
    // The screen and the edge belong to the bar, not to the copy: a bar keeps
    // its place, so a bar on the second screen stays there.
    let values = [
        ("mode", toml_string(mode)),
        ("autohide", p.autohide.to_string()),
        ("thickness", p.thickness.to_string()),
        ("dock_max_length", p.dock_max_length.to_string()),
        ("dock_margin", p.dock_margin.to_string()),
        ("padding", p.padding.to_string()),
        ("spacing", p.spacing.to_string()),
        ("background", toml_string(&p.background)),
        ("text_color", toml_string(&p.text_color)),
        ("font", toml_string(&p.font)),
        ("radius", p.radius.to_string()),
        ("opacity", p.opacity.to_string()),
        ("transparency", toml_string(p.transparency.word())),
        ("hide_native_taskbar", toml_string(taskbar)),
    ];
    for (key, value) in values {
        text = set_bar_key_in(&text, to, "panel", key, &value)?;
    }
    // The modules' own options too, so the copy is the same bar in every way
    // that shows: the launcher's picture, word and button, the task list's
    // style, the frames, and the clock's sunken box. The launcher's and the
    // task list's pin lists are shared by the whole program, so only the
    // per-bar options of a module are here.
    let clock = if src.clock.format.is_24h() {
        "24h"
    } else {
        "12h"
    };
    let text_mode = match src.tasks.text {
        TasksText::Running => "running",
        TasksText::Never => "never",
    };
    let date = match src.clock.date {
        crate::config::DateMode::Off => "off",
        crate::config::DateMode::Below => "below",
        crate::config::DateMode::Beside => "beside",
    };
    let modules = [
        ("clock", "format", toml_string(clock)),
        ("clock", "date", toml_string(date)),
        ("clock", "sunken", src.clock.sunken.to_string()),
        ("clock", "background", toml_string(&src.clock.background)),
        ("tasks", "text", toml_string(text_mode)),
        ("tasks", "preview", toml_string(src.tasks.preview.word())),
        ("tasks", "quick_launch", src.tasks.quick_launch.to_string()),
        (
            "tasks",
            "quick_launch_width",
            src.tasks.quick_launch_width.to_string(),
        ),
        ("tasks", "style", toml_string(src.tasks.style.word())),
        ("tasks", "spacing", src.tasks.spacing.to_string()),
        ("tasks", "centered", src.tasks.centered.to_string()),
        ("tasks", "background", toml_string(&src.tasks.background)),
        ("launcher", "label", toml_string(&src.launcher.label)),
        ("launcher", "icon", toml_string(src.launcher.icon.word())),
        ("launcher", "raised", src.launcher.raised.to_string()),
        ("launcher", "max_rows", src.launcher.max_rows.to_string()),
        ("launcher", "orb", src.launcher.orb.to_string()),
        (
            "launcher",
            "background",
            toml_string(&src.launcher.background),
        ),
        ("tray", "style", toml_string(src.tray.style.word())),
        ("tray", "background", toml_string(&src.tray.background)),
        ("system", "style", toml_string(src.system.style.word())),
        ("system", "background", toml_string(&src.system.background)),
        ("title", "background", toml_string(&src.title.background)),
        ("media", "style", toml_string(src.media.style.word())),
        ("media", "background", toml_string(&src.media.background)),
        ("monitor", "cpu", src.monitor.cpu.to_string()),
        ("monitor", "memory", src.monitor.memory.to_string()),
        ("monitor", "disk", src.monitor.disk.to_string()),
        ("monitor", "network", src.monitor.network.to_string()),
        ("monitor", "gpu", src.monitor.gpu.to_string()),
        ("monitor", "battery", src.monitor.battery.to_string()),
    ];
    for (table, key, value) in modules {
        text = set_bar_key_in(&text, to, table, key, &value)?;
    }
    text = set_bar_layout_in(&text, to, &start, &center, &end)?;
    write_config(path, &old, text)?;
    Ok(tray)
}

/// One region of a layout, as the file writes it: the module, then its size.
type LayoutTable = Vec<(String, String)>;

/// One bar's layout, in the shape the file writes it.
fn layout_tables(bar: &BarCfg) -> (LayoutTable, LayoutTable, LayoutTable) {
    let conv = |items: &Vec<ItemCfg>| -> Vec<(String, String)> {
        items
            .iter()
            .map(|item| (item.module.clone(), size_literal(item)))
            .collect()
    };
    (
        conv(&bar.layout.start),
        conv(&bar.layout.center),
        conv(&bar.layout.end),
    )
}

/// A module's size as the config file writes it.
fn size_literal(item: &ItemCfg) -> String {
    match &item.size {
        Some(SizeSpec::Px(v)) => v.to_string(),
        Some(SizeSpec::Keyword(k)) => toml_string(k),
        None => "48".to_string(),
    }
}

/// An older build copied the two comment lines above the module tables on
/// every layout save. Keep the first copy and drop the repeats. Returns `None`
/// when there is nothing to remove.
fn tidy_layout_comments(text: &str) -> Option<String> {
    const LINES: [&str; 2] = [
        "# Modules are placed in three regions. size is logical pixels or \"fill\".",
        "# A \"fill\" item in the center region takes all space between start and end.",
    ];
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    let mut changed = false;
    for line in text.lines() {
        let known = LINES.iter().any(|l| line.trim() == *l);
        if known && out.iter().any(|l| l.trim() == line.trim()) {
            changed = true;
            continue;
        }
        out.push(line.to_string());
    }
    if !changed {
        return None;
    }
    Some(join_lines(&out, newline))
}

/// Old files hold one bar in `[panel]` and its modules in `[[layout.*]]`,
/// `[tasks]` and the like. Open a `[[bar]]` table and give those sections its
/// headers, and keep every comment and value.
fn upgrade_to_bars(text: &str) -> Option<String> {
    let has_bar = text.lines().any(|l| l.trim() == "[[bar]]");
    let has_old = text.lines().any(|l| {
        matches!(
            l.trim(),
            "[panel]"
                | "[[layout.start]]"
                | "[[layout.center]]"
                | "[[layout.end]]"
                | "[tasks]"
                | "[tray]"
                | "[clock]"
        )
    });
    if has_bar || !has_old {
        return None;
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    // The bar table must open before any of its own tables.
    let mut opened = false;
    for line in text.lines() {
        let header = match line.trim() {
            "[panel]" => Some("[bar.panel]".to_string()),
            "[[layout.start]]" => Some("[[bar.layout.start]]".to_string()),
            "[[layout.center]]" => Some("[[bar.layout.center]]".to_string()),
            "[[layout.end]]" => Some("[[bar.layout.end]]".to_string()),
            "[tasks]" => Some("[bar.tasks]".to_string()),
            "[tray]" => Some("[bar.tray]".to_string()),
            "[clock]" => Some("[bar.clock]".to_string()),
            _ => None,
        };
        if header.is_some() && !opened {
            opened = true;
            out.push("[[bar]]".to_string());
            out.push(String::new());
        }
        out.push(header.unwrap_or_else(|| line.to_string()));
    }
    Some(join_lines(&out, newline))
}

/// The launcher's pins and the task list's pins belong to the program, not to
/// one bar. A file that keeps them in its bar
/// tables gets top-level `[launcher]` and `[task_pins]` tables with every bar's
/// entries, and the bar tables are emptied so the values are not read twice.
/// Returns `None` once the file has both tables.
fn upgrade_shared_lists(text: &str) -> Option<String> {
    let has = |header: &str| text.lines().any(|l| l.trim() == header);
    let has_tray = has("[tray]");
    let (has_launcher, has_pins) = (has("[launcher]"), has("[task_pins]"));
    // The task order became shared after the pins did, so a file can hold the
    // table without the key.
    let has_order = table_has_key(text, "[task_pins]", "order");
    if has_launcher && has_pins && has_tray && has_order {
        return None;
    }
    // The plain reader: this runs before the shared lists exist.
    let cfg = parse_toml(text).ok()?;

    let mut launcher_pinned: Vec<String> = Vec::new();
    let mut task_pins: Vec<String> = Vec::new();
    let mut task_order: Vec<String> = Vec::new();
    if has_launcher {
        // The table is there already: the bars read it, so it says what is
        // shared.
        launcher_pinned = cfg.launcher.pinned.clone();
    } else {
        for bar in &cfg.bars {
            add_unique(&mut launcher_pinned, &bar.launcher.pinned);
        }
    }
    if has_pins {
        task_pins = cfg.task_pins.pinned.clone();
    } else {
        for bar in &cfg.bars {
            add_unique(&mut task_pins, &bar.tasks.pinned);
        }
    }
    // Every bar's task list may hold the same order; the first one wins.
    if has_order {
        task_order = cfg.task_pins.order.clone();
    } else {
        for bar in &cfg.bars {
            add_unique(&mut task_order, &bar.tasks.order);
        }
    }
    let mut tray_order: Vec<String> = Vec::new();
    let mut tray_hidden: Vec<String> = Vec::new();
    if has_tray {
        tray_order = cfg.tray.order.clone();
        tray_hidden = cfg.tray.hidden.clone();
    } else {
        for bar in &cfg.bars {
            add_unique(&mut tray_order, &bar.tray.order);
            add_unique(&mut tray_hidden, &bar.tray.hidden);
        }
    }
    let launcher_empty = launcher_pinned.is_empty();
    let tray_empty = tray_order.is_empty() && tray_hidden.is_empty();
    if (has_launcher || launcher_empty)
        && (has_pins || task_pins.is_empty())
        && (has_order || task_order.is_empty())
        && (has_tray || tray_empty)
    {
        return None;
    }

    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_string();
    if !out.ends_with(newline) {
        out.push_str(newline);
    }
    // An absolute header: even at the end of the file it is a table of the
    // whole file, not of the last bar.
    let mut lines: Vec<String> = Vec::new();
    if !has_launcher {
        lines.push(String::new());
        lines.push("# The launcher's own lists, shared by every bar's launcher.".to_string());
        lines.push("[launcher]".to_string());
        lines.push(format!("pinned = {}", list_literal(&launcher_pinned)));
    }
    if !has_pins {
        lines.push(String::new());
        lines.push("# The task list's pins and button order, shared by every".to_string());
        lines.push("# bar's task list.".to_string());
        lines.push("[task_pins]".to_string());
        lines.push(format!("pinned = {}", list_literal(&task_pins)));
        lines.push(format!("order = {}", list_literal(&task_order)));
    }
    if !has_tray {
        lines.push(String::new());
        lines.push("# The tray's order and hidden icons, shared by the whole program.".to_string());
        lines.push("[tray]".to_string());
        lines.push(format!("order = {}", list_literal(&tray_order)));
        lines.push(format!("hidden = {}", list_literal(&tray_hidden)));
    }
    for line in lines {
        out.push_str(&line);
        out.push_str(newline);
    }
    // The table is there but the order is not: put it in.
    if has_pins && !has_order {
        out = set_table_key(&out, "task_pins", "order", &list_literal(&task_order)).ok()?;
    }
    // The old lists would come back if an older build read this file.
    for (i, bar) in cfg.bars.iter().enumerate() {
        if !has_launcher && !bar.launcher.pinned.is_empty() {
            out = set_bar_key_in(&out, i, "launcher", "pinned", "[]").ok()?;
        }
        if !has_pins && !bar.tasks.pinned.is_empty() {
            out = set_bar_key_in(&out, i, "tasks", "pinned", "[]").ok()?;
        }
        if !has_order && !bar.tasks.order.is_empty() {
            out = set_bar_key_in(&out, i, "tasks", "order", "[]").ok()?;
        }
        if !has_tray {
            for (key, empty) in [
                ("order", bar.tray.order.is_empty()),
                ("hidden", bar.tray.hidden.is_empty()),
            ] {
                if empty {
                    continue;
                }
                out = set_bar_key_in(&out, i, "tray", key, "[]").ok()?;
            }
        }
    }
    Some(out)
}

/// Read the text as TOML, with no repairs.
fn parse_toml(text: &str) -> Result<Config, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// Add each entry that `to` does not have yet, in order.
fn add_unique(to: &mut Vec<String>, from: &[String]) {
    for entry in from {
        if !to.iter().any(|e| e == entry) {
            to.push(entry.clone());
        }
    }
}

/// A string list as the config file writes it.
fn list_literal(entries: &[String]) -> String {
    format!(
        "[{}]",
        entries
            .iter()
            .map(|e| toml_string(e))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

/// A file that an older build partly upgraded can keep a bare `[clock]`,
/// `[tasks]`, `[tray]` or `[launcher]` table after its `[[bar]]` table. TOML
/// reads that as a table of the whole file, so the bar never sees the setting,
/// and a save that later puts a `[bar.*]` table there may not read back. Give
/// such a table the header of the bar it sits in. A table that the bar already
/// has is left alone, so no key is written twice.
fn repair_stray_tables(text: &str) -> Option<String> {
    // "launcher" and "tray" are not here: a top-level `[launcher]` or `[tray]`
    // is now a table the whole program shares, not a table of the bar.
    const NAMES: [&str; 2] = ["clock", "tasks"];
    if !text.lines().any(|l| l.trim() == "[[bar]]") {
        return None;
    }
    let has = |header: &str| text.lines().any(|l| l.trim() == header);
    let fix: Vec<&str> = NAMES
        .into_iter()
        .filter(|n| has(&format!("[{n}]")) && !has(&format!("[bar.{n}]")))
        .collect();
    if fix.is_empty() {
        return None;
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        match fix.iter().find(|n| t == format!("[{n}]")) {
            Some(n) => out.push(format!("[bar.{n}]")),
            None => out.push(line.to_string()),
        }
    }
    Some(join_lines(&out, newline))
}

/// Split a `[[layout.*]]` table that holds more than one module into one table
/// per module. Returns `None` when the file has nothing to repair.
fn repair_layout(text: &str) -> Option<String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    // The layout table we are in, and whether it already holds a module.
    let mut table: Option<String> = None;
    let mut seen = false;
    let mut changed = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            table = if t.starts_with("[[layout.") {
                Some(t.to_string())
            } else {
                None
            };
            seen = false;
            out.push(line.to_string());
            continue;
        }
        if table.is_some() && t.starts_with("module") && t.contains('=') {
            if seen {
                if let Some(header) = &table {
                    out.push(header.clone());
                    changed = true;
                }
            }
            seen = true;
        }
        out.push(line.to_string());
    }
    if !changed {
        return None;
    }
    let mut fixed = out.join(newline);
    fixed.push_str(newline);
    Some(fixed)
}

/// Add `format` to the clock section that lacks it, and keep the old `use_24h`
/// choice. Returns `None` when nothing needs to change. An old single-bar file
/// has `[clock]`; a file with bars needs `[bar.clock]` for its first bar.
fn upgrade_clock_format(text: &str) -> Option<String> {
    let mut in_clock = false;
    let mut has_format = false;
    let mut old_24h = false;
    let mut has_table = false;
    let mut has_bar_table = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_clock = t == "[clock]" || t == "[bar.clock]";
            has_table |= in_clock;
            has_bar_table |= t == "[bar.clock]";
            continue;
        }
        if !in_clock {
            continue;
        }
        let key = t.split('=').next().unwrap_or("").trim();
        match key {
            "format" => has_format = true,
            "use_24h" => old_24h = t.split('=').nth(1).is_some_and(|v| v.trim() == "true"),
            _ => {}
        }
    }
    if has_format {
        return None;
    }
    let face = if old_24h { "24h" } else { "12h" };
    let line = format!("# Clock face: \"12h\" (with am/pm) or \"24h\".\nformat = \"{face}\"");
    if has_table {
        // The table is there and only the key is missing.
        let header = if has_bar_table {
            "[bar.clock]"
        } else {
            "[clock]"
        };
        let at = text.find(header)?;
        let end = at + header.len();
        let mut out = String::with_capacity(text.len() + line.len() + 2);
        out.push_str(&text[..end]);
        out.push('\n');
        out.push_str(&line);
        out.push_str(&text[end..]);
        return Some(out);
    }
    // A file with bars: the first bar gets a clock table of its own.
    if let Some(at) = text.find("[[bar]]") {
        let end = at + "[[bar]]".len();
        let mut out = String::with_capacity(text.len() + line.len() + 16);
        out.push_str(&text[..end]);
        out.push_str("\n\n[bar.clock]\n");
        out.push_str(&line);
        out.push_str(&text[end..]);
        return Some(out);
    }
    // An old single-bar file: the upgrade to bars renames this header.
    Some(format!("{text}\n[clock]\n{line}\n"))
}

/// "#RRGGBB" -> (r, g, b)
pub fn parse_color(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some(((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

/// Gold for holidays and reminders that stays readable on a bar or popup of
/// this background colour: dark amber on a light background, bright gold on a
/// dark one.
pub fn holiday_color(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let luma = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000;
    if luma > 140 {
        (0x8A, 0x4F, 0x00)
    } else {
        (0xFF, 0xD1, 0x66)
    }
}

/// The folders of older builds, newest first, under the old names of the
/// program. Their files are taken over once, so the bars and their settings are
/// not lost.
const OLD_DIRS: [&str; 2] = ["edgewright", "plasma-panel"];

pub fn config_dir() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(appdata) => {
            let dir = PathBuf::from(&appdata).join("officiumsera");
            if !dir.exists() {
                let old = OLD_DIRS
                    .into_iter()
                    .map(|name| PathBuf::from(&appdata).join(name))
                    .find(|p| p.is_dir());
                if let Some(old) = old {
                    let _ = std::fs::create_dir_all(&dir);
                    if let Ok(entries) = std::fs::read_dir(&old) {
                        for entry in entries.flatten() {
                            let to = dir.join(entry.file_name());
                            if !to.exists() {
                                let _ = std::fs::copy(entry.path(), to);
                            }
                        }
                    }
                }
            }
            dir
        }
        None => PathBuf::from("."),
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Create the config file with defaults if it doesn't exist yet. Returns true
/// when the file was made, so the first start can add what Windows has.
pub fn ensure_default_config(path: &Path) -> bool {
    if path.exists() {
        return false;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::write(path, DEFAULT_CONFIG) {
        Ok(()) => true,
        Err(e) => {
            eprintln!("could not write default config to {}: {e}", path.display());
            false
        }
    }
}

// ---------------------------------------------------------------- layouts ---

/// The folder that holds saved layouts: `layouts`, next to the config file.
pub fn layouts_dir() -> PathBuf {
    config_dir().join("layouts")
}

/// The saved layouts, by name, in the order the folder lists them.
pub fn layout_names() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(layouts_dir()) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("toml"))
        })
        .filter_map(|p| p.file_stem().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names
}

/// Save the config file as a layout under `name`. The whole file is kept: the
/// bars, the modules and the shared lists. Returns the name as saved.
pub fn save_layout(name: &str) -> Result<String, String> {
    let clean = clean_layout_name(name);
    if clean.is_empty() {
        return Err("a layout needs a name".into());
    }
    let text = std::fs::read_to_string(config_path()).map_err(|e| e.to_string())?;
    // A layout that does not read would fail when it is loaded, not now.
    Config::parse(&text).map_err(|e| format!("the config does not read: {e}"))?;
    let dir = layouts_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{clean}.toml")), text).map_err(|e| e.to_string())?;
    set_current_layout(Some(&clean));
    Ok(clean)
}

/// Make a saved layout the config. A file that does not read is refused, so a
/// broken layout never reaches the bars.
pub fn load_layout(name: &str) -> Result<String, String> {
    let clean = clean_layout_name(name);
    let file = layouts_dir().join(format!("{clean}.toml"));
    let text =
        std::fs::read_to_string(&file).map_err(|e| format!("could not read {clean}: {e}"))?;
    Config::parse(&text).map_err(|e| format!("{clean} does not read: {e}"))?;
    // The weather is the same on every layout, so it stays as it is now.
    let old = Config::load(&config_path()).ok();
    std::fs::write(config_path(), text).map_err(|e| e.to_string())?;
    if let Some(old) = old {
        if let Err(e) = keep_weather(&config_path(), &old.weather) {
            eprintln!("could not keep the weather: {e}");
        }
        if let Err(e) = keep_keys(&config_path(), &old.keys) {
            eprintln!("could not keep the keys: {e}");
        }
    }
    set_current_layout(Some(&clean));
    Ok(clean)
}

pub fn remove_layout(name: &str) -> Result<String, String> {
    let clean = clean_layout_name(name);
    let file = layouts_dir().join(format!("{clean}.toml"));
    std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    if current_layout().as_deref() == Some(clean.as_str()) {
        set_current_layout(None);
    }
    Ok(clean)
}

/// The saved layout that the config came from, if it came from one. The
/// settings window shows a Save button on that layout, so a change can go back
/// into it.
pub fn current_layout() -> Option<String> {
    let name = std::fs::read_to_string(layouts_dir().join("current")).ok()?;
    let name = name.trim().to_string();
    if name.is_empty() || !layouts_dir().join(format!("{name}.toml")).is_file() {
        return None;
    }
    Some(name)
}

/// Remember which saved layout the config came from. A built-in layout and a
/// hand-written config belong to no saved layout, so the name is cleared.
fn set_current_layout(name: Option<&str>) {
    let path = layouts_dir().join("current");
    match name {
        Some(name) => {
            let _ = std::fs::create_dir_all(layouts_dir());
            let _ = std::fs::write(path, name);
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Make a built-in layout the config. The pins and the tray lists are the
/// user's own, so they stay as they are: only the bars come from the built-in.
pub fn load_builtin(index: usize) -> Result<String, String> {
    let Some((name, text)) = BUILTIN_LAYOUTS.get(index) else {
        return Err("no such layout".into());
    };
    Config::parse(text).map_err(|e| format!("{name} does not read: {e}"))?;
    let old = Config::load(&config_path()).ok();
    std::fs::write(config_path(), *text).map_err(|e| e.to_string())?;
    // A built-in is a starting point, not a saved layout.
    set_current_layout(None);
    if let Some(old) = old {
        let path = config_path();
        let _ = set_task_pins(&path, &old.task_pins.pinned);
        let _ = set_task_order(&path, &old.task_pins.order);
        let _ = set_launcher_list(&path, "pinned", &old.launcher.pinned);
        let lists: [(&str, Vec<String>); 2] = [
            ("order", old.tray.order.clone()),
            ("hidden", old.tray.hidden.clone()),
        ];
        let _ = set_shared_lists(&path, "tray", &lists);
        // The weather and the keys belong to the whole program too.
        let _ = keep_weather(&path, &old.weather);
        let _ = keep_keys(&path, &old.keys);
    }
    Ok((*name).to_string())
}

/// The name as a file name: the characters Windows does not allow are left
/// out, and so are the spaces at the ends.
fn clean_layout_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

/// The layouts that come with the program. Loading one keeps the user's pins
/// and tray lists, so a look can be tried without losing them.
pub const BUILTIN_LAYOUTS: &[(&str, &str)] = &[
    ("Default", DEFAULT_CONFIG),
    ("Apple System 7", SYS7_LAYOUT),
    ("macOS", MACOS_LAYOUT),
    ("Windows 9X", WIN9X_LAYOUT),
    ("Windows XP", WINXP_LAYOUT),
    ("Windows 7", WIN7_LAYOUT),
    ("Windows 10 (dark)", WIN10_LAYOUT),
    ("Windows 10 (light)", WIN10_LIGHT_LAYOUT),
    ("Windows 11 (dark)", WIN11_LAYOUT),
    ("Windows 11 (light)", WIN11_LIGHT_LAYOUT),
    ("GNOME", GNOME_LAYOUT),
    ("elementary", ELEMENTARY_LAYOUT),
];

const WIN9X_LAYOUT: &str = r##"# The Windows 95 and 98 taskbar: grey, small, square, with a raised edge
# around every module, and Quick Launch beside the running windows. Change it
# like any other bar.
[[bar]]

[bar.panel]
name = "Taskbar"
edge = "bottom"
monitor = 1
mode = "full"
thickness = 34
padding = 2
spacing = 2
background = "#C0C0C0"
text_color = "#000000"
font = "Tahoma"
classic = true
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 80

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 130

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 80

[[bar.layout.end]]
module = "system"
size = 36

[bar.tasks]
style = "raised"
quick_launch = true
preview = "tooltip"

[bar.launcher]
label = "Start"
icon = "flag"
raised = true

[bar.tray]
style = "sunken"

# The speaker sits in the same pressed-in box as the tray icons.
[bar.volume]
style = "sunken"

[bar.system]
style = "raised"

[bar.clock]
sunken = true
"##;

/// Apple System 7: a light menu bar at the top with the rainbow apple, and a
/// dock at the bottom that shows the open windows as icons.
const SYS7_LAYOUT: &str = r##"# Apple System 7: a light menu bar at the top, and a dock at the bottom
# where the open windows show as icons. Two bars, as the file shows.
[[bar]]

[bar.panel]
name = "Menu bar"
edge = "top"
monitor = 1
mode = "full"
thickness = 32
padding = 6
spacing = 8
background = "#F2F2F2"
text_color = "#000000"
font = "Arial"
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 40

[[bar.layout.center]]
module = "title"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 100

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 136

[[bar.layout.end]]
module = "system"
size = 28

[bar.launcher]
icon = "apple"

# The date sits beside the time on one line, as the System 7 menu bar shows it.
[bar.clock]
date = "beside"

[[bar]]

[bar.panel]
name = "Dock"
edge = "bottom"
monitor = 1
mode = "dock"
thickness = 34
dock_margin = 4
padding = 6
spacing = 4
background = "#F2F2F2"
text_color = "#000000"
font = "Arial"
hide_native_taskbar = "full"

[[bar.layout.center]]
module = "tasks"
size = "fill"

[bar.tasks]
text = "never"
preview = "tooltip"
"##;

/// macOS: a light menu bar at the top with the window title, and a rounded,
/// frosted dock at the bottom with large app icons.
const MACOS_LAYOUT: &str = r##"# macOS: a light menu bar at the top, and a rounded frosted dock below.
[[bar]]

[bar.panel]
name = "Menu bar"
edge = "top"
monitor = 1
mode = "full"
thickness = 32
padding = 8
spacing = 10
background = "#F2F2F2"
text_color = "#1D1D1F"
font = "Segoe UI"
transparency = "glass"
opacity = 88
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 40

[[bar.layout.center]]
module = "title"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 100

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 136

[[bar.layout.end]]
module = "system"
size = 28

[bar.launcher]
icon = "apple_black"

# The date sits beside the time on one line, as the macOS menu bar shows it.
[bar.clock]
date = "beside"

[[bar]]

[bar.panel]
name = "Dock"
edge = "bottom"
monitor = 1
mode = "dock"
thickness = 64
dock_margin = 8
padding = 10
spacing = 8
radius = 18
background = "#FFFFFF"
text_color = "#1D1D1F"
font = "Segoe UI"
transparency = "frosted"
opacity = 72
hide_native_taskbar = "full"

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "system"
size = 32

[bar.tasks]
text = "never"
preview = "live"
"##;

/// Windows XP: the blue Luna taskbar, a green Start button, and a light blue
/// tray and clock, all flat.
const WINXP_LAYOUT: &str = r##"# Windows XP: the blue Luna taskbar with a green Start button.
[[bar]]

[bar.panel]
name = "Taskbar"
edge = "bottom"
monitor = 1
mode = "full"
thickness = 40
padding = 2
spacing = 3
background = "#245EDB"
text_color = "#FFFFFF"
font = "Tahoma"
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 92

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 130

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 80

[[bar.layout.end]]
module = "system"
size = 34

[bar.tasks]
style = "raised"
quick_launch = true
preview = "tooltip"

[bar.launcher]
label = "start"
icon = "flag"
raised = true
background = "#3C9F3C"

[bar.tray]
background = "#2E8BE0"

[bar.volume]
background = "#2E8BE0"

[bar.system]
background = "#2E8BE0"

[bar.clock]
date = "off"
background = "#2E8BE0"
"##;

/// Windows 7: near-black glass, a tall bar, the flag in a round orb, and the
/// date under the time.
const WIN7_LAYOUT: &str = r##"# Windows 7: a tall, near-black glass taskbar with a round Start orb.
[[bar]]

[bar.panel]
name = "Taskbar"
edge = "bottom"
monitor = 1
mode = "full"
thickness = 48
padding = 4
spacing = 4
background = "#0A1A2A"
text_color = "#FFFFFF"
font = "Segoe UI"
transparency = "glass"
opacity = 80
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 52

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 130

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 92

[[bar.layout.end]]
module = "system"
size = 36

[bar.launcher]
icon = "flag"
orb = true

[bar.tasks]
style = "flat"
preview = "live"
text = "never"

[bar.clock]
date = "below"
"##;

/// Windows 10, dark: the flat dark taskbar with a blue flag.
const WIN10_LAYOUT: &str = r##"# Windows 10 (dark): a flat, dark taskbar with a blue flag.
[[bar]]

[bar.panel]
name = "Taskbar"
edge = "bottom"
monitor = 1
mode = "full"
thickness = 40
padding = 6
spacing = 4
background = "#202020"
text_color = "#FFFFFF"
font = "Segoe UI"
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 48

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 130

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 90

[[bar.layout.end]]
module = "system"
size = 36

[bar.tasks]
preview = "live"
text = "never"

[bar.launcher]
icon = "blue"

[bar.clock]
date = "below"
"##;

/// Windows 10, light: the same bar in white.
const WIN10_LIGHT_LAYOUT: &str = r##"# Windows 10 (light): a white taskbar with a blue flag.
[[bar]]

[bar.panel]
name = "Taskbar"
edge = "bottom"
monitor = 1
mode = "full"
thickness = 40
padding = 6
spacing = 4
background = "#F3F3F3"
text_color = "#000000"
font = "Segoe UI"
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 48

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 130

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 90

[[bar.layout.end]]
module = "system"
size = 36

[bar.tasks]
preview = "live"
text = "never"

[bar.launcher]
icon = "blue"

[bar.clock]
date = "below"
"##;

/// Windows 11, dark: a taller bar, round corners, a little glass, and the
/// clock in the middle of the right side.
const WIN11_LAYOUT: &str = r##"# Windows 11 (dark): a taller bar with round corners and a little glass.
[[bar]]

[bar.panel]
name = "Taskbar"
edge = "bottom"
monitor = 1
mode = "full"
thickness = 44
padding = 8
spacing = 6
radius = 8
background = "#1C1C1C"
text_color = "#FFFFFF"
font = "Segoe UI"
transparency = "glass"
opacity = 92
hide_native_taskbar = "full"

# Weather on the left, the launcher and the task icons together in the middle,
# and the tray, clock and gear on the right.
[[bar.layout.start]]
module = "weather"
size = 78

[[bar.layout.center]]
module = "launcher"
size = 48

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 130

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 90

[[bar.layout.end]]
module = "system"
size = 36

[bar.tasks]
preview = "live"
text = "never"
centered = true

[bar.launcher]
icon = "blue"

[bar.clock]
date = "below"
"##;

/// Windows 11, light: the same bar in white.
const WIN11_LIGHT_LAYOUT: &str = r##"# Windows 11 (light): a taller white bar with round corners.
[[bar]]

[bar.panel]
name = "Taskbar"
edge = "bottom"
monitor = 1
mode = "full"
thickness = 44
padding = 8
spacing = 6
radius = 8
background = "#F0F0F0"
text_color = "#000000"
font = "Segoe UI"
transparency = "glass"
opacity = 92
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "weather"
size = 78

[[bar.layout.center]]
module = "launcher"
size = 48

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "tray"
size = 130

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "clock"
size = 90

[[bar.layout.end]]
module = "system"
size = 36

[bar.tasks]
preview = "live"
text = "never"
centered = true

[bar.launcher]
icon = "blue"

[bar.clock]
date = "below"
"##;

/// GNOME: a dark, slightly glassy top bar with the clock in the middle, and a
/// dark dock on the left with the open windows.
const GNOME_LAYOUT: &str = r##"# GNOME (Adwaita dark): a dark top bar, and a dark dock on the left.
[[bar]]

[bar.panel]
name = "Top bar"
edge = "top"
monitor = 1
mode = "full"
thickness = 34
padding = 10
spacing = 8
background = "#242424"
text_color = "#FFFFFF"
font = "Segoe UI"
transparency = "glass"
opacity = 92
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "title"
size = "fill"

[[bar.layout.center]]
module = "clock"
size = 150

[[bar.layout.end]]
module = "tray"
size = 110

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "system"
size = 32

[bar.clock]
format = "12h"
date = "beside"

[[bar]]

[bar.panel]
name = "Dock"
edge = "left"
monitor = 1
mode = "dock"
thickness = 64
dock_margin = 4
padding = 8
spacing = 6
radius = 12
background = "#242424"
text_color = "#FFFFFF"
font = "Segoe UI"
transparency = "glass"
opacity = 92
hide_native_taskbar = "full"

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "launcher"
size = 48

[bar.tasks]
text = "never"
preview = "tooltip"
"##;

/// elementary: a clear top bar with the Applications button and the date beside
/// the time, and a white frosted dock below.
const ELEMENTARY_LAYOUT: &str = r##"# elementary: a clear top bar, and a white frosted dock below it.
[[bar]]

[bar.panel]
name = "Top bar"
edge = "top"
monitor = 1
mode = "full"
thickness = 34
padding = 8
spacing = 8
background = "#FAFAFA"
text_color = "#1D1D1F"
font = "Segoe UI"
transparency = "clear"
opacity = 70
hide_native_taskbar = "full"

[[bar.layout.start]]
module = "launcher"
size = 130

[[bar.layout.center]]
module = "clock"
size = 170

[[bar.layout.end]]
module = "tray"
size = 100

[[bar.layout.end]]
module = "volume"
size = 46

[[bar.layout.end]]
module = "system"
size = 32

[bar.launcher]
label = "Applications"
icon = "search"

[bar.clock]
date = "beside"

[[bar]]

[bar.panel]
name = "Dock"
edge = "bottom"
monitor = 1
mode = "dock"
thickness = 56
dock_margin = 6
padding = 10
spacing = 8
radius = 16
background = "#FFFFFF"
text_color = "#1D1D1F"
font = "Segoe UI"
transparency = "frosted"
opacity = 60
hide_native_taskbar = "full"

[[bar.layout.center]]
module = "tasks"
size = "fill"

[[bar.layout.end]]
module = "system"
size = 30

[bar.tasks]
text = "never"
preview = "tooltip"
"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_bar_uses_no_colour_and_a_frosted_one_less_than_glass() {
        let clear = Config::parse("[panel]\ntransparency = \"clear\"\nopacity = 100\n").unwrap();
        assert_eq!(clear.bars[0].alpha(), 0);
        let glass = Config::parse("[panel]\ntransparency = \"glass\"\nopacity = 100\n").unwrap();
        let frosted =
            Config::parse("[panel]\ntransparency = \"frosted\"\nopacity = 100\n").unwrap();
        assert!(glass.bars[0].alpha() > frosted.bars[0].alpha());
        assert!(frosted.bars[0].alpha() > 0);
        let off = Config::parse("[panel]\ntransparency = \"off\"\n").unwrap();
        assert_eq!(off.bars[0].alpha(), 255);
    }

    #[test]
    fn a_bar_can_be_clear_and_a_module_can_have_its_own_colour() {
        let text = "[[bar]]\n\n[bar.panel]\ntransparency = \"glass\"\nopacity = 50\n\n[bar.launcher]\nbackground = \"#3C9F3C\"\n";
        let c = Config::parse(text).unwrap();
        let bar = &c.bars[0];
        assert_eq!(bar.panel.transparency, Transparency::Glass);
        assert_eq!(bar.alpha(), 89);
        assert_eq!(bar.tint("launcher"), Some((0x3C, 0x9F, 0x3C)));
        assert_eq!(bar.tint("clock"), None);
    }

    #[test]
    fn the_menu_bar_layouts_put_the_task_list_in_a_dock() {
        for name in ["Apple System 7", "macOS", "GNOME", "elementary"] {
            let text = BUILTIN_LAYOUTS
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("no {name} layout"))
                .1;
            let c = Config::parse(text).unwrap();
            assert!(c.bars.len() >= 2, "{name} needs a menu bar and a dock");
            let dock = c
                .bars
                .iter()
                .find(|b| b.panel.mode == Mode::Dock)
                .unwrap_or_else(|| panic!("{name} has no dock"));
            let items = dock
                .layout
                .start
                .iter()
                .chain(&dock.layout.center)
                .chain(&dock.layout.end);
            assert!(
                items.into_iter().any(|i| i.module == "tasks"),
                "{name} dock has no task list"
            );
            assert_eq!(
                dock.tasks.text,
                TasksText::Never,
                "{name} dock shows titles"
            );
        }
    }

    #[test]
    fn the_macos_menu_bar_has_a_black_apple() {
        let layout = |name: &str| {
            BUILTIN_LAYOUTS
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("no {name} layout"))
                .1
        };
        let mac = Config::parse(layout("macOS")).unwrap();
        assert_eq!(mac.bars[0].launcher.icon, LauncherIcon::AppleBlack);
        // System 7 keeps the rainbow one.
        let sys7 = Config::parse(layout("Apple System 7")).unwrap();
        assert_eq!(sys7.bars[0].launcher.icon, LauncherIcon::Apple);
    }

    #[test]
    fn every_builtin_layout_reads() {
        for (name, text) in BUILTIN_LAYOUTS {
            let c = Config::parse(text).unwrap_or_else(|e| panic!("{name} does not read: {e}"));
            assert!(!c.bars.is_empty(), "{name} has no bar");
        }
    }

    #[test]
    fn monitor_parts_have_their_defaults_and_read_back() {
        let default = Config::builtin();
        let m = &default.bars[0].monitor;
        assert!(m.cpu);
        assert!(m.memory);
        assert!(!m.disk);
        assert!(!m.network);
        assert!(!m.gpu);
        assert!(m.battery);
        let c = Config::parse(
            "[[bar]]\n\n[bar.monitor]\ncpu = false\ndisk = true\nnetwork = true\ngpu = true\nbattery = false\n",
        )
        .unwrap();
        let m = &c.bars[0].monitor;
        assert!(!m.cpu);
        assert!(m.memory);
        assert!(m.disk);
        assert!(m.network);
        assert!(m.gpu);
        assert!(!m.battery);
    }

    #[test]
    fn builtin_layout_names_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for (name, _) in BUILTIN_LAYOUTS {
            assert!(seen.insert(*name), "the name {name} is used twice");
        }
    }

    #[test]
    fn every_builtin_layout_has_a_system_module() {
        for (name, text) in BUILTIN_LAYOUTS {
            let c = Config::parse(text).unwrap();
            // One gear per layout is enough: the menu bar carries it, so a
            // dock that belongs to it does not need a second one.
            let found = c.bars.iter().any(|bar| {
                bar.layout
                    .start
                    .iter()
                    .chain(bar.layout.center.iter())
                    .chain(bar.layout.end.iter())
                    .any(|i| i.module == "system")
            });
            assert!(found, "{name} has no system module");
        }
    }

    #[test]
    fn the_windows_9x_layout_is_the_classic_look() {
        let text = BUILTIN_LAYOUTS
            .iter()
            .find(|(name, _)| *name == "Windows 9X")
            .expect("no Windows 9X layout")
            .1;
        let c = Config::parse(text).unwrap();
        let p = &c.bars[0].panel;
        assert!(c.bars[0].tasks.quick_launch);
        assert_eq!(c.bars[0].tasks.preview, TaskPreview::Tooltip);
        assert!(p.classic);
        assert_eq!(p.font, "Tahoma");
        assert_eq!(p.background, "#C0C0C0");
        assert_eq!(p.edge, Edge::Bottom);
        assert_eq!(c.bars[0].layout.start[0].module, "launcher");
        assert_eq!(c.bars[0].tasks.style, TaskStyle::Raised);
        assert_eq!(c.bars[0].launcher.label, "Start");
        assert_eq!(c.bars[0].launcher.icon, LauncherIcon::Flag);
        assert!(c.bars[0].launcher.raised);
        assert!(c.bars[0].clock.sunken);
        assert_eq!(c.bars[0].tray.style, FrameStyle::Sunken);
        assert_eq!(c.bars[0].system.style, FrameStyle::Raised);
        assert_eq!(c.bars[0].frame("clock"), FrameStyle::Sunken);
        assert_eq!(c.bars[0].frame("tasks"), FrameStyle::Flat);
    }

    #[test]
    fn a_layout_name_becomes_a_file_name() {
        assert_eq!(clean_layout_name("  My bar  "), "My bar");
        assert_eq!(clean_layout_name("a/b:c"), "abc");
        assert_eq!(clean_layout_name("   "), "");
    }

    #[test]
    fn builtin_default_parses() {
        let c = Config::builtin();
        assert_eq!(c.panel.edge, Edge::Bottom);
        assert_eq!(c.panel.hide_native_taskbar, TaskbarMode::Full);
        assert_eq!(c.layout.start.len(), 1);
        assert_eq!(c.layout.end.len(), 4);
        // The volume module sits between the tray and the clock by default.
        assert_eq!(c.layout.end[0].module, "tray");
        assert_eq!(c.layout.end[1].module, "volume");
        assert_eq!(c.layout.end[2].module, "clock");
        assert_eq!(c.layout.center[0].resolved_size(), Size::Fill);
        assert_eq!(c.layout.end[0].resolved_size(), Size::Fixed(120));
        assert_eq!(c.panel.dock_max_length, 0);
        assert_eq!(c.panel.text_color, "#FFFFFF");
        assert_eq!(c.panel.font, "Segoe UI");
        assert_eq!(c.panel.name, "Bar 1");
    }

    #[test]
    fn a_dock_needs_the_length_of_its_modules() {
        // Default layout: 48 + 120 + 90 + 36 px of modules, a fill item that
        // counts as one button, 16 px of padding and 4 gaps of 6 px.
        let c = Config::builtin();
        assert_eq!(c.content_length(96), 434);
        // The same layout at 150% is 1.5 times as long.
        assert_eq!(c.content_length(144), 651);
    }

    #[test]
    fn a_dock_limit_of_zero_means_no_limit_of_its_own() {
        let c = Config::parse("[panel]\ndock_max_length = 500\n").unwrap();
        assert_eq!(c.panel.dock_max_length, 500);
        let c = Config::parse("[panel]\ndock_max_length = 0\n").unwrap();
        assert_eq!(c.panel.dock_max_length, 0);
        // An old file with the retired dock minimum still parses.
        let c = Config::parse("[panel]\ndock_length = 900\n").unwrap();
        assert_eq!(c.panel.dock_max_length, 0);
    }

    #[test]
    fn a_bad_text_color_falls_back() {
        let c = Config::parse("[panel]\ntext_color = \"blue\"\nfont = \"  \"\n").unwrap();
        assert_eq!(c.panel.text_color, "#FFFFFF");
        assert_eq!(c.panel.font, "Segoe UI");
    }

    #[test]
    fn the_default_file_explains_the_dock_limit() {
        // The key is there, at 0, with the note that 0 is one third.
        assert!(DEFAULT_CONFIG.contains("dock_max_length = 0"));
        assert!(DEFAULT_CONFIG.contains("0 = one third of the edge"));
        // The dock minimum is gone.
        assert!(!DEFAULT_CONFIG.contains("dock_length"));
        assert!(DEFAULT_CONFIG.contains("autohide = false"));
    }

    #[test]
    fn a_bar_can_hide_by_itself() {
        let c = Config::parse("[panel]\nautohide = true\n").unwrap();
        assert!(c.panel.autohide);
        let c = Config::parse("[panel]\n").unwrap();
        assert!(!c.panel.autohide);
    }

    #[test]
    fn a_bar_can_choose_its_screen() {
        let c = Config::parse("[[bar]]\n\n[bar.panel]\nmonitor = 2\n").unwrap();
        assert_eq!(c.bars[0].panel.monitor, 2);
        // The main screen is the one a bar sits on until it says otherwise,
        // and no bar may ask for screen 0.
        let c = Config::parse("[[bar]]\n\n[bar.panel]\nmonitor = 0\n").unwrap();
        assert_eq!(c.bars[0].panel.monitor, 1);
        let c = Config::parse("[[bar]]\n\n[bar.panel]\n").unwrap();
        assert_eq!(c.bars[0].panel.monitor, 1);
    }

    #[test]
    fn dock_max_length_is_a_limit_or_zero() {
        let c = Config::parse("[panel]\ndock_max_length = 1800\n").unwrap();
        assert_eq!(c.panel.dock_max_length, 1800);
        // A negative value means "no limit", like 0.
        let c = Config::parse("[panel]\ndock_max_length = -5\n").unwrap();
        assert_eq!(c.panel.dock_max_length, 0);
    }

    #[test]
    fn partial_config_uses_defaults() {
        let c = Config::parse("[panel]\nedge = \"left\"\n").unwrap();
        assert_eq!(c.panel.edge, Edge::Left);
        assert_eq!(c.panel.thickness, 48);
        assert!(c.layout.start.is_empty());
    }

    #[test]
    fn values_are_clamped() {
        let c = Config::parse("[panel]\nthickness = 5000\n").unwrap();
        assert_eq!(c.panel.thickness, THICKNESS_MAX);
        let c = Config::parse("[panel]\nthickness = 2\n").unwrap();
        assert_eq!(c.panel.thickness, THICKNESS_MIN);
    }

    #[test]
    fn bad_values_are_errors_not_panics() {
        assert!(Config::parse("[panel]\nedge = \"diagonal\"\n").is_err());
        assert!(Config::parse("this is not toml [[[").is_err());
    }

    #[test]
    fn the_settings_window_can_turn_the_windows_key_off() {
        let path = temp_config("officiumsera-keys.toml", "[[bar]]\n");
        set_keys_value(&path, "windows_key", "false").unwrap();
        let c = Config::load(&path).unwrap();
        assert!(!c.keys.windows_key);
        assert!(c.bars.len() == 1);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_windows_key_option_is_on_and_can_be_turned_off() {
        assert!(Config::builtin().keys.windows_key);
        let c = Config::parse("[[bar]]\n\n[keys]\nwindows_key = false\n").unwrap();
        assert!(!c.keys.windows_key);
    }

    #[test]
    fn clock_format_setting() {
        let c = Config::builtin();
        assert_eq!(c.clock.format, ClockFormat::H12);
        let c = Config::parse("[clock]\nformat = \"24h\"\n").unwrap();
        assert_eq!(c.clock.format, ClockFormat::H24);
        assert!(Config::parse("[clock]\nformat = \"13h\"\n").is_err());
    }

    #[test]
    fn an_old_clock_section_gains_the_new_setting() {
        let old = "[panel]\nedge = \"top\"\n\n[clock]\nuse_24h = true\n";
        let new = upgrade_clock_format(old).unwrap();
        assert!(new.contains("format = \"24h\""), "{new}");
        let c = Config::parse(&new).unwrap();
        assert_eq!(c.panel.edge, Edge::Top);
        assert_eq!(c.clock.format, ClockFormat::H24);
        // A file that has the setting is left alone.
        assert!(upgrade_clock_format(&new).is_none());
        // A file without a clock section gets one.
        let new = upgrade_clock_format("[panel]\n").unwrap();
        assert_eq!(Config::parse(&new).unwrap().clock.format, ClockFormat::H12);
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#FF8000"), Some((255, 128, 0)));
        assert_eq!(parse_color("FF8000"), None);
        assert_eq!(parse_color("#FFF"), None);
    }

    #[test]
    fn regions_scale_with_dpi() {
        let c = Config::builtin();
        let r = c.regions(192);
        assert_eq!(r.start[0].size, Size::Fixed(96));
    }

    fn temp_config(name: &str, text: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn set_value_keeps_the_rest_of_the_file() {
        let path = temp_config(
            "officiumsera_test_value1.toml",
            "[[bar]]\n\n[bar.panel]\n# a comment\nedge = \"top\"\nthickness = 48\n\n[bar.clock]\nformat = \"24h\"\n",
        );
        set_value(&path, 0, "panel", "edge", "\"left\"").unwrap();
        set_value(&path, 0, "panel", "thickness", "60").unwrap();
        // A key that is not there yet goes at the start of its section.
        set_value(&path, 0, "panel", "padding", "12").unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# a comment"), "comment kept: {text}");
        assert!(text.contains("format = \"24h\""), "other section kept");
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.panel.edge, Edge::Left);
        assert_eq!(c.panel.thickness, 60);
        assert_eq!(c.panel.padding, 12);
        assert_eq!(c.clock.format, ClockFormat::H24);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn one_table_per_module_is_repaired() {
        // What a broken build wrote: three modules under one header.
        let broken = "[panel]\nedge = \"bottom\"\n\n# Modules\n[[layout.end]]\nmodule = \"tray\"\nsize = 120\nmodule = \"clock\"\nsize = 90\nmodule = \"system\"\nsize = 36\n";
        assert!(Config::parse(broken).is_err(), "this file does not parse");
        let fixed = repair_layout(broken).unwrap();
        let c = Config::parse(&fixed).unwrap();
        assert_eq!(c.layout.end.len(), 3);
        assert_eq!(c.layout.end[1].module, "clock");
        assert_eq!(c.layout.end[2].resolved_size(), Size::Fixed(36));
        // A good file is left alone.
        assert!(repair_layout(&fixed).is_none());
        assert!(repair_layout("[panel]\nedge = \"top\"\n").is_none());
    }

    #[test]
    fn set_layout_replaces_the_module_tables() {
        let path = temp_config(
            "officiumsera_test_layout1.toml",
            "[[bar]]\n\n[bar.panel]\n# keep me\nedge = \"top\"\n\n# Modules\n[[bar.layout.start]]\nmodule = \"launcher\"\nsize = 48\n\n[[bar.layout.end]]\nmodule = \"clock\"\nsize = 90\n\n[bar.tasks]\npinned = []\n",
        );
        set_layout(
            &path,
            0,
            &[],
            &[("tasks".to_string(), "\"fill\"".to_string())],
            &[("clock".to_string(), "90".to_string())],
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# keep me"), "comment kept: {text}");
        assert!(text.contains("[bar.tasks]"), "other table kept: {text}");
        assert!(!text.contains("launcher"), "old module gone: {text}");
        let c = Config::parse(&text).unwrap();
        assert!(c.layout.start.is_empty());
        assert_eq!(c.layout.center[0].module, "tasks");
        assert_eq!(c.layout.center[0].resolved_size(), Size::Fill);
        assert_eq!(c.layout.end[0].module, "clock");
        assert_eq!(c.layout.end[0].resolved_size(), Size::Fixed(90));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn set_pinned_replaces_the_key() {
        let path = temp_config(
            "officiumsera_test_pin1.toml",
            "[[bar]]\n\n[bar.tasks]\n# my comment\npinned = [\"a.exe\"]\n\n[bar.launcher]\npinned = []\n",
        );
        set_list(&path, 0, "tasks", "pinned", &["C:\\x\\b.exe".to_string()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my comment"), "comment kept");
        assert!(text.contains("pinned = [\"C:\\\\x\\\\b.exe\"]"), "{text}");
        assert!(
            text.contains("[bar.launcher]\npinned = []"),
            "other section untouched"
        );
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.tasks.pinned, vec!["C:\\x\\b.exe".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn set_pinned_adds_a_missing_section() {
        let path = temp_config(
            "officiumsera_test_pin2.toml",
            "[[bar]]\n\n[bar.panel]\nedge = \"top\"\n",
        );
        set_list(&path, 0, "tasks", "pinned", &["notepad".to_string()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.panel.edge, Edge::Top);
        assert_eq!(c.tasks.pinned, vec!["notepad".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_launcher_pin_goes_into_the_shared_table() {
        // A file from an older build, with a bare `[clock]` after the bar.
        let path = temp_config(
            "officiumsera_test_pin_old.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"Taskbar\"\nedge = \"bottom\"\n\n[[bar.layout.end]]\nmodule = \"launcher\"\nsize = 48\n\n[clock]\nformat = \"12h\"\n",
        );
        set_launcher_list(&path, "pinned", &["notepad".to_string()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[launcher]"), "table added: {text}");
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].launcher.pinned, vec!["notepad".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_copy_brings_the_bar_over_but_keeps_its_edge() {
        let path = temp_config(
            "officiumsera_test_copy_layout.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\nmonitor = 1\nmode = \"dock\"\nthickness = 80\ndock_max_length = 600\ndock_margin = 20\npadding = 14\nspacing = 10\nbackground = \"#112233\"\ntext_color = \"#FFCC00\"\nfont = \"Arial\"\nhide_native_taskbar = \"autohide\"\n\n[bar.clock]\nformat = \"24h\"\nsunken = true\n\n[bar.tasks]\ntext = \"never\"\nstyle = \"raised\"\nspacing = 7\norder = [\"a.exe\"]\n\n[bar.system]\nstyle = \"raised\"\n\n[bar.launcher]\nlabel = \"Start\"\nicon = \"apple_black\"\nraised = true\nmax_rows = 9\n\n[[bar.layout.start]]\nmodule = \"launcher\"\nsize = 48\n\n[[bar.layout.center]]\nmodule = \"tasks\"\nsize = \"fill\"\n\n[[bar.layout.end]]\nmodule = \"tray\"\nsize = 120\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\nmonitor = 2\nthickness = 48\n",
        );
        // The tray works on one bar only, so it stays out of the copy.
        assert!(copy_bar(&path, 0, 1).unwrap());
        let c = Config::load(&path).unwrap();
        // The edge, the name and the screen stay with bar 2.
        assert_eq!(c.bars[1].panel.edge, Edge::Top);
        assert_eq!(c.bars[1].panel.name, "Two");
        assert_eq!(c.bars[1].panel.monitor, 2);
        // Everything else comes over.
        let p = &c.bars[1].panel;
        assert_eq!(p.mode, Mode::Dock);
        assert_eq!(p.thickness, 80);
        assert_eq!(p.dock_max_length, 600);
        assert_eq!(p.dock_margin, 20);
        assert_eq!(p.padding, 14);
        assert_eq!(p.spacing, 10);
        assert_eq!(p.background, "#112233");
        assert_eq!(p.text_color, "#FFCC00");
        assert_eq!(p.font, "Arial");
        assert_eq!(p.hide_native_taskbar, TaskbarMode::Autohide);
        // The modules' own options come over too.
        assert!(c.bars[1].clock.format.is_24h());
        assert_eq!(c.bars[1].tasks.text, TasksText::Never);
        assert_eq!(c.bars[1].tasks.spacing, 7);
        assert_eq!(c.bars[1].tasks.order, vec!["a.exe".to_string()]);
        assert!(c.bars[1].clock.sunken);
        assert_eq!(c.bars[1].tasks.style, TaskStyle::Raised);
        assert_eq!(c.bars[1].system.style, FrameStyle::Raised);
        // The launcher's picture and word come over with the rest.
        assert_eq!(c.bars[1].launcher.icon, LauncherIcon::AppleBlack);
        assert_eq!(c.bars[1].launcher.label, "Start");
        assert!(c.bars[1].launcher.raised);
        assert_eq!(c.bars[1].launcher.max_rows, 9);
        assert_eq!(c.bars[1].layout.start[0].module, "launcher");
        assert_eq!(c.bars[1].layout.center[0].resolved_size(), Size::Fill);
        assert!(c.bars[1].layout.end.is_empty());
        // The bar that gave the layout keeps its own.
        assert_eq!(c.bars[0].layout.end[0].module, "tray");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_tray_lists_are_shared_and_follow_it_to_another_bar() {
        let path = temp_config(
            "officiumsera_test_tray_shared.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[bar.tray]\norder = [\"a\"]\nhidden = [\"b\"]\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n",
        );
        // The tray is one, so its lists move out of the bar and every bar reads
        // them: a new tray on another bar keeps the hidden icons.
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].tray.hidden, vec!["b".to_string()]);
        assert_eq!(c.bars[1].tray.hidden, vec!["b".to_string()]);
        assert_eq!(c.bars[1].tray.order, vec!["a".to_string()]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[tray]"), "{text}");
        set_shared_lists(&path, "tray", &[("hidden", vec!["c".to_string()])]).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].tray.hidden, vec!["c".to_string()]);
        assert_eq!(c.bars[1].tray.hidden, vec!["c".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_task_lists_share_one_pin_list() {
        let path = temp_config(
            "officiumsera_test_task_pins.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[bar.tasks]\npinned = [\"a.exe\"]\ntext = \"never\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n\n[bar.tasks]\npinned = [\"b.exe\"]\n",
        );
        let c = Config::load(&path).unwrap();
        let both = vec!["a.exe".to_string(), "b.exe".to_string()];
        assert_eq!(c.bars[0].tasks.pinned, both);
        assert_eq!(c.bars[1].tasks.pinned, both);
        // The rest of the task list settings stay with their bar.
        assert_eq!(c.bars[0].tasks.text, TasksText::Never);
        assert_eq!(c.bars[1].tasks.text, TasksText::Running);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[task_pins]"), "{text}");
        assert!(!text.contains("[\"a.exe\"]"), "{text}");
        // One pin list, written once, for every task list.
        set_task_pins(&path, &["c.exe".to_string()]).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].tasks.pinned, vec!["c.exe".to_string()]);
        assert_eq!(c.bars[1].tasks.pinned, vec!["c.exe".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_bars_share_one_launcher_list() {
        let path = temp_config(
            "officiumsera_test_pin_bars.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[bar.launcher]\npinned = [\"a.exe\"]\ncategories = [\"Games\"]\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n\n[bar.launcher]\npinned = [\"b.exe\"]\n",
        );
        // Loading moves both pins into one table that both bars read.
        let c = Config::load(&path).unwrap();
        let both = vec!["a.exe".to_string(), "b.exe".to_string()];
        assert_eq!(c.bars[0].launcher.pinned, both);
        assert_eq!(c.bars[1].launcher.pinned, both);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[launcher]"), "{text}");
        assert!(
            !text.contains("[\"a.exe\"]"),
            "the bar's list is emptied: {text}"
        );
        // A pin written once shows on every bar.
        set_launcher_list(&path, "pinned", &["c.exe".to_string()]).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].launcher.pinned, vec!["c.exe".to_string()]);
        assert_eq!(c.bars[1].launcher.pinned, vec!["c.exe".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn set_pinned_replaces_a_multi_line_array() {
        let path = temp_config(
            "officiumsera_test_pin3.toml",
            "[[bar]]\n\n[bar.tasks]\npinned = [\n  \"a\",\n  \"b\",\n]\nsize = 3\n",
        );
        set_list(&path, 0, "tasks", "pinned", &[]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("pinned = []"), "{text}");
        assert!(text.contains("size = 3"));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn an_old_file_becomes_one_bar_with_its_settings() {
        let old = "[panel]\nedge = \"top\"\nthickness = 60\n\n[[layout.end]]\nmodule = \"clock\"\nsize = 90\n\n[tasks]\npinned = [\"notepad\"]\n";
        let new = upgrade_to_bars(old).unwrap();
        assert!(new.contains("[[bar]]"), "{new}");
        assert!(new.contains("[bar.panel]"), "{new}");
        let c = Config::parse(&new).unwrap();
        assert_eq!(c.bars.len(), 1);
        assert_eq!(c.panel.edge, Edge::Top);
        assert_eq!(c.panel.thickness, 60);
        assert_eq!(c.layout.end[0].module, "clock");
        assert_eq!(c.tasks.pinned, vec!["notepad".to_string()]);
        // A file in the new shape is left alone.
        assert!(upgrade_to_bars(&new).is_none());
    }

    #[test]
    fn saving_the_layout_twice_keeps_one_comment_block() {
        let path = temp_config("officiumsera_test_layout2.toml", DEFAULT_CONFIG);
        let modules = vec![("clock".to_string(), "90".to_string())];
        set_layout(&path, 0, &modules, &[], &[]).unwrap();
        set_layout(&path, 0, &modules, &[], &[]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            text.matches("# Modules are placed in three regions")
                .count(),
            1,
            "{text}"
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn repeated_layout_comments_are_cleaned() {
        let comment = "# Modules are placed in three regions. size is logical pixels or \"fill\".";
        let text = format!(
            "[[bar]]\n\n{comment}\n{comment}\n\n[[bar.layout.end]]\nmodule = \"clock\"\nsize = 90\n"
        );
        let fixed = tidy_layout_comments(&text).unwrap();
        assert_eq!(fixed.matches(comment).count(), 1, "{fixed}");
        assert!(Config::parse(&fixed).is_ok());
        assert!(tidy_layout_comments(&fixed).is_none());
    }

    #[test]
    fn an_old_file_in_any_order_still_reads() {
        // A file can list its module tables before the bar table.
        let old = "[tasks]\npinned = [\"notepad\"]\n\n[panel]\nedge = \"left\"\n";
        let new = upgrade_to_bars(old).unwrap();
        let c = Config::parse(&new).unwrap();
        assert_eq!(c.panel.edge, Edge::Left);
        assert_eq!(c.tasks.pinned, vec!["notepad".to_string()]);
    }

    #[test]
    fn a_bar_can_be_added_and_removed() {
        let path = temp_config("officiumsera_test_bars2.toml", DEFAULT_CONFIG);
        add_bar(&path, "Bar 2", Edge::Top, 1, TaskbarMode::Full).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars.len(), 2);
        assert_eq!(c.bars[0].panel.name, "Bar 1");
        assert_eq!(c.bars[1].panel.name, "Bar 2");
        // The new bar can open the settings window.
        assert!(c.bars[1].layout.end.iter().any(|i| i.module == "system"));
        // The first bar keeps its modules and its name.
        assert_eq!(c.bars[0].layout.center[0].module, "tasks");
        remove_bar(&path, 1).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars.len(), 1);
        // The last bar stays.
        assert!(remove_bar(&path, 0).is_err());
        assert!(Config::load(&path).is_ok());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn two_bars_hold_their_own_settings() {
        let text = "[[bar]]\n\n[bar.panel]\nname = \"Top\"\nedge = \"top\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Bottom\"\nedge = \"bottom\"\nthickness = 60\n";
        let c = Config::parse(text).unwrap();
        assert_eq!(c.bars.len(), 2);
        assert_eq!(c.bars[0].panel.name, "Top");
        assert_eq!(c.bars[0].panel.thickness, 48);
        assert_eq!(c.bars[1].panel.name, "Bottom");
        assert_eq!(c.bars[1].panel.edge, Edge::Bottom);
        assert_eq!(c.bars[1].panel.thickness, 60);
        // The code that is not bar aware yet sees the first bar.
        assert_eq!(c.bar().panel.name, "Top");
    }

    #[test]
    fn a_value_goes_into_the_first_bar_only() {
        let path = temp_config(
            "officiumsera_test_bars1.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"Top\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Bottom\"\n",
        );
        set_value(&path, 0, "panel", "thickness", "64").unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].panel.thickness, 64);
        assert_eq!(c.bars[1].panel.thickness, 48);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn two_bars_cannot_share_an_edge() {
        let path = temp_config(
            "officiumsera_test_edges.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"Low\"\nedge = \"bottom\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Also low\"\nedge = \"bottom\"\n",
        );
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].panel.edge, Edge::Bottom);
        assert_ne!(c.bars[1].panel.edge, Edge::Bottom);
        // The file says where the second bar went, so the settings show it.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("edge = \"top\""), "{text}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_new_bar_takes_a_free_edge() {
        let path = temp_config(
            "officiumsera_test_add_bar.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n",
        );
        let c = Config::load(&path).unwrap();
        assert_eq!(c.free_edge(1), Some(Edge::Top));
        add_bar(&path, "Bar 2", Edge::Top, 1, TaskbarMode::Full).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[1].panel.edge, Edge::Top);
        assert_eq!(c.bars[1].panel.monitor, 1);
        assert_eq!(c.free_edge(1), Some(Edge::Left));
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn removing_a_bar_keeps_the_shared_tables() {
        // The shared tables belong to the program, wherever the file has them.
        let path = temp_config(
            "officiumsera_test_remove_shared.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n\n[launcher]\npinned = [\"notepad\"]\n\n[tray]\nhidden = [\"x\"]\n",
        );
        remove_bar(&path, 1).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars.len(), 1);
        assert_eq!(c.bars[0].panel.name, "One");
        assert_eq!(c.launcher.pinned, vec!["notepad".to_string()]);
        assert_eq!(c.tray.hidden, vec!["x".to_string()]);
        let _ = std::fs::remove_file(&path);

        // The same when the table sits between two bars.
        let path = temp_config(
            "officiumsera_test_remove_between.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[launcher]\npinned = [\"notepad\"]\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n",
        );
        remove_bar(&path, 0).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars.len(), 1);
        assert_eq!(c.bars[0].panel.name, "Two");
        assert_eq!(c.launcher.pinned, vec!["notepad".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_task_order_is_shared_by_every_bar() {
        let path = temp_config(
            "officiumsera_test_shared_order.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n",
        );
        let c = Config::load(&path).unwrap();
        assert!(c.bars[0].tasks.order.is_empty());
        // A drag on one bar writes the order once, for every bar.
        set_task_order(&path, &["b.exe".to_string(), "a.exe".to_string()]).unwrap();
        let c = Config::load(&path).unwrap();
        for bar in &c.bars {
            assert_eq!(
                bar.tasks.order,
                vec!["b.exe".to_string(), "a.exe".to_string()]
            );
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[task_pins]"), "{text}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn every_screen_has_its_own_edges() {
        // The same edge on another screen is free: a top bar on each screen is
        // two bars, and neither moves.
        let c = Config::parse(
            "[[bar]]\n\n[bar.panel]\nedge = \"top\"\n\n[[bar]]\n\n[bar.panel]\nedge = \"top\"\nmonitor = 2\n",
        )
        .unwrap();
        assert_eq!(c.bars[0].panel.edge, Edge::Top);
        assert_eq!(c.bars[1].panel.edge, Edge::Top);
        assert_eq!(c.free_edge(2), Some(Edge::Bottom));
        // A new bar goes to the first screen with a free edge.
        assert_eq!(c.free_spot(2), Some((1, Edge::Bottom)));
        // Two bars on one edge of one screen still may not stay there.
        let c = Config::parse(
            "[[bar]]\n\n[bar.panel]\nedge = \"top\"\n\n[[bar]]\n\n[bar.panel]\nedge = \"top\"\n",
        )
        .unwrap();
        assert_ne!(c.bars[1].panel.edge, Edge::Top);
    }

    #[test]
    fn a_bare_clock_table_moves_into_its_bar() {
        let path = temp_config(
            "officiumsera_test_stray.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[[bar.layout.end]]\nmodule = \"clock\"\nsize = 90\n\n[clock]\nformat = \"24h\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n",
        );
        let c = Config::load(&path).unwrap();
        assert!(c.bars[0].clock.format.is_24h());
        assert!(!c.bars[1].clock.format.is_24h());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[bar.clock]"), "{text}");
        assert!(!text.lines().any(|l| l.trim() == "[clock]"), "{text}");
        assert!(repair_stray_tables(&text).is_none());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_pin_and_a_hidden_icon_save_in_a_half_upgraded_file() {
        // The shape of a real file: two bars, and a bare `[clock]` table
        // between them.
        let path = temp_config(
            "officiumsera_test_pin_hidden.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[[bar.layout.end]]\nmodule = \"tray\"\nsize = 120\n\n[clock]\nformat = \"12h\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"top\"\n",
        );
        set_list(
            &path,
            0,
            "launcher",
            "pinned",
            &["C:\\Windows\\notepad.exe".to_string()],
        )
        .unwrap();
        set_list(&path, 0, "tray", "hidden", &["key:one".to_string()]).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(
            c.bars[0].launcher.pinned,
            vec!["C:\\Windows\\notepad.exe".to_string()]
        );
        assert_eq!(c.bars[0].tray.hidden, vec!["key:one".to_string()]);
        // The launcher list is one list for every bar.
        assert_eq!(
            c.bars[1].launcher.pinned,
            vec!["C:\\Windows\\notepad.exe".to_string()]
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_bar_without_a_clock_table_gets_it_inside_the_bar() {
        let path = temp_config(
            "officiumsera_test_clock_bar.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\n",
        );
        let c = Config::load(&path).unwrap();
        assert!(!c.bars[0].clock.format.is_24h());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[bar.clock]"), "{text}");
        assert!(!text.lines().any(|l| l.trim() == "[clock]"), "{text}");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_command_table_is_read() {
        let c = Config::parse(
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\n\n[bar.command]\n\
             command = \"echo hi\"\ninterval = 999999\nlabel = \"Now\"\n",
        )
        .unwrap();
        assert_eq!(c.bars[0].command.command, "echo hi");
        assert_eq!(c.bars[0].command.label, "Now");
        // One day is long enough for any command.
        assert_eq!(c.bars[0].command.interval, 86_400);
    }

    #[test]
    fn a_volume_table_is_read() {
        let c =
            Config::parse("[[bar]]\n\n[bar.panel]\nname = \"One\"\n\n[bar.volume]\nsteps = 40\n")
                .unwrap();
        // Ten percent is the most one notch may change.
        assert_eq!(c.bars[0].volume.steps, 10);
    }

    #[test]
    fn a_weather_table_is_read() {
        let c = Config::parse(
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\n\n[bar.weather]\ncity = \"10001\"\nunits = \"metric\"\n",
        )
        .unwrap();
        assert_eq!(c.bars[0].weather.city, "10001");
        assert_eq!(c.bars[0].weather.units, WeatherUnits::Metric);
        // The default is New York, in Fahrenheit, read every 30 minutes.
        let d = Config::builtin();
        assert_eq!(d.bars[0].weather.city, "New York");
        assert_eq!(d.bars[0].weather.units, WeatherUnits::Imperial);
        assert_eq!(d.bars[0].weather.refresh, 30);
        assert_eq!(d.bars[0].weather.style, FrameStyle::Flat);
    }

    #[test]
    fn a_weather_refresh_is_kept_above_five_minutes() {
        let c = Config::parse("[[bar]]\n\n[bar.weather]\nrefresh = 0\n").unwrap();
        assert_eq!(c.bars[0].weather.refresh, 5);
        // The settings window offers 15, 30, 60 and 120 minutes.
        let c =
            Config::parse("[[bar]]\n\n[bar.weather]\nrefresh = 60\nstyle = \"raised\"\n").unwrap();
        assert_eq!(c.bars[0].weather.refresh, 60);
        assert_eq!(c.bars[0].frame("weather"), FrameStyle::Raised);
    }

    #[test]
    fn every_bar_shows_the_weather_of_the_shared_table() {
        let c = Config::parse(
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\n\n[weather]\ncity = \"90210\"\nunits = \"metric\"\nrefresh = 60\nlocations = [\"90210\", \"Paris\"]\n",
        )
        .unwrap();
        for bar in &c.bars {
            assert_eq!(bar.weather.city, "90210");
            assert_eq!(bar.weather.units, WeatherUnits::Metric);
            assert_eq!(bar.weather.refresh, 60);
            assert_eq!(bar.weather.locations, vec!["90210", "Paris"]);
        }
    }

    #[test]
    fn a_layout_switch_keeps_the_weather() {
        // A layout has its own place and saved places. Loading it must keep
        // the ones in use, because they belong to the whole program.
        let path = std::env::temp_dir().join(format!(
            "officiumsera-weather-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(
            &path,
            "[[bar]]\n\n[bar.weather]\ncity = \"New York\"\n\n[weather]\ncity = \"New York\"\nlocations = []\n",
        )
        .unwrap();
        let old = WeatherSharedCfg {
            city: "Paris".into(),
            units: WeatherUnits::Metric,
            refresh: 60,
            locations: vec!["Paris".into(), "Rome".into()],
        };
        keep_weather(&path, &old).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.weather.city, "Paris");
        assert_eq!(c.weather.units, WeatherUnits::Metric);
        assert_eq!(c.weather.refresh, 60);
        assert_eq!(c.weather.locations, vec!["Paris", "Rome"]);
        // A layout without the table gains one.
        std::fs::write(&path, "[[bar]]\n").unwrap();
        keep_weather(&path, &old).unwrap();
        assert_eq!(Config::load(&path).unwrap().weather.city, "Paris");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_place_list_keeps_six_places_and_drops_repeats() {
        let text = "[[bar]]\n\n[weather]\nlocations = [\"Paris\", \"paris\", \"Rome\", \"Oslo\", \"Kyiv\", \"Lima\", \"Cairo\", \"Delhi\"]\n";
        let c = Config::parse(text).unwrap();
        assert_eq!(
            c.weather.locations,
            vec!["Paris", "Rome", "Oslo", "Kyiv", "Lima", "Cairo"]
        );
    }

    #[test]
    fn a_file_without_the_shared_weather_table_keeps_its_bar_place() {
        let text = "[[bar]]\n\n[[bar.layout.end]]\nmodule = \"weather\"\nsize = 70\n\n[bar.weather]\ncity = \"10001\"\n";
        let c = Config::parse(text).unwrap();
        assert_eq!(c.weather.city, "10001");
        assert_eq!(c.bars[0].weather.city, "10001");
    }

    #[test]
    fn the_volume_has_the_frame_of_the_tray_in_every_premade_layout() {
        for (name, text) in BUILTIN_LAYOUTS {
            let c = Config::parse(text).unwrap();
            for bar in &c.bars {
                if bar.layout.end.iter().any(|i| i.module == "volume") {
                    assert_eq!(
                        bar.frame("volume"),
                        bar.frame("tray"),
                        "{name}: the speaker's frame is not the tray's"
                    );
                }
            }
        }
    }

    #[test]
    fn the_volume_module_sits_right_of_the_tray_in_every_premade_layout() {
        for (name, text) in BUILTIN_LAYOUTS {
            let c = Config::parse(text).unwrap();
            for bar in &c.bars {
                let end = &bar.layout.end;
                let tray = end.iter().position(|i| i.module == "tray");
                if let Some(at) = tray {
                    assert_eq!(
                        end[at + 1].module,
                        "volume",
                        "{name}: the volume module is not right of the tray"
                    );
                }
            }
        }
    }
}
