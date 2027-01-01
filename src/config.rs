//! Config model. Pure data + parsing; no Windows types.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::Deserialize;

use crate::layout::{Item, Regions, Size};

/// The thinnest and thickest the bar may be, logical pixels. `validate` and the
/// settings window use the same two numbers.
pub const THICKNESS_MIN: i32 = 32;
pub const THICKNESS_MAX: i32 = 120;
/// The thickness of a closed island capsule, logical pixels. The bar's
/// `thickness` sets only the height of the expanded row.
pub const ISLAND_CAPSULE: i32 = 32;
/// The default gap between an island and its screen edge.
pub const ISLAND_MARGIN: i32 = 3;
/// The most places the weather module keeps saved. The module's right-click
/// menu lists all of them, so the list stays short.
pub const WEATHER_LOCATIONS_MAX: usize = 6;
/// The most letters a pet's name may have. The settings box and `validate`
/// share the limit.
pub const PET_NAME_MAX: usize = 24;
/// The clipboard manager keeps this many recent text items (3 to 10) and this
/// many pinned items (1 to 5). `validate` and the settings window share the
/// limits.
pub const CLIPBOARD_ITEMS_MIN: i32 = 3;
pub const CLIPBOARD_ITEMS_MAX: i32 = 10;
pub const CLIPBOARD_PINS_MIN: i32 = 1;
pub const CLIPBOARD_PINS_MAX: i32 = 5;
/// The most a bar corner may be rounded, logical pixels.
pub const RADIUS_MAX: i32 = 40;
/// The most a custom title bar window corner may be rounded, logical pixels.
pub const TITLEBAR_RADIUS_MAX: i32 = 24;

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
    /// See-through, keeping most of the bar's color: the glass look.
    Glass,
    /// See-through, keeping little of the bar's color: almost clear.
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

pub const DEFAULT_CONFIG: &str = include_str!("../assets/default.toml");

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
    Island,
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
    /// Color of the text on the bar: the clock and the window titles.
    pub text_color: String,
    /// Font of the text on the bar, as Windows names it.
    pub font: String,
    /// Round the bar's corners by this many logical pixels. 0 is square.
    pub radius: i32,
    /// Per-corner rounding, logical pixels. None uses `radius`.
    pub radius_top_left: Option<i32>,
    pub radius_top_right: Option<i32>,
    pub radius_bottom_left: Option<i32>,
    pub radius_bottom_right: Option<i32>,
    /// How solid the bar is, percent. Only a `transparency` other than "off"
    /// shows the desktop through it.
    pub opacity: i32,
    /// What the desktop behind the bar does: nothing, plain, glass, frosted.
    pub transparency: Transparency,
    /// True: every module shows on a raised, square cell, the way the Windows
    /// 95 taskbar looked.
    pub classic: bool,
    pub hide_native_taskbar: TaskbarMode,
    /// True: the focused task button gets an accent tint as well as the accent
    /// line.
    pub accent_tasks: bool,
    /// True: the launcher button shows the accent color when it is open or
    /// pressed.
    pub accent_launcher: bool,
    /// True: hover highlights on the bar's buttons use the accent color.
    pub accent_hover: bool,
    /// The shape of each module on the bar.
    pub module_style: ModuleStyle,
    /// True: a thin line between modules.
    pub dividers: bool,
}

/// The shape of the modules on the bar: plain, a rounded pill behind each
/// module, or a short line under each module.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ModuleStyle {
    #[default]
    Plain,
    Pills,
    Underline,
}

impl ModuleStyle {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            ModuleStyle::Plain => "plain",
            ModuleStyle::Pills => "pills",
            ModuleStyle::Underline => "underline",
        }
    }

    /// The number ui/panel.slint draws.
    pub fn code(self) -> i32 {
        match self {
            ModuleStyle::Plain => 0,
            ModuleStyle::Pills => 1,
            ModuleStyle::Underline => 2,
        }
    }

    /// The style a choice in the settings window picks.
    pub fn from_choice(value: i32) -> Self {
        match value {
            1 => ModuleStyle::Pills,
            2 => ModuleStyle::Underline,
            _ => ModuleStyle::Plain,
        }
    }
}

impl PanelCfg {
    /// The four corner radii: top left, top right, bottom left, bottom right.
    /// A corner with no value of its own uses `radius`.
    pub fn radii(&self) -> [i32; 4] {
        [
            self.radius_top_left.unwrap_or(self.radius),
            self.radius_top_right.unwrap_or(self.radius),
            self.radius_bottom_left.unwrap_or(self.radius),
            self.radius_bottom_right.unwrap_or(self.radius),
        ]
    }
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
            radius_top_left: None,
            radius_top_right: None,
            radius_bottom_left: None,
            radius_bottom_right: None,
            opacity: 100,
            transparency: Transparency::Off,
            classic: false,
            // The same as the default file: the bar takes the taskbar's place.
            // A file that says nothing about it gets a hidden taskbar, not a
            // taskbar that only slides away.
            hide_native_taskbar: TaskbarMode::Full,
            accent_tasks: false,
            accent_launcher: false,
            accent_hover: false,
            module_style: ModuleStyle::Plain,
            dividers: false,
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
                crate::warn!(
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

/// How a task button looks: a flat shape in the bar, or the raised gray box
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
    /// True: in a dock, a task button grows as the pointer nears it, like the
    /// macOS dock.
    pub zoom: bool,
    /// One button per program: the other windows of the program are listed
    /// in the button's menu.
    pub group: bool,
    /// Size of the task icons, logical pixels (12 ... 32). 0 uses half the
    /// bar's thickness. An icon never gets bigger than the bar.
    pub icon_size: i32,
    /// Show only the windows on the bar's own screen. Pinned apps still show.
    pub only_this_screen: bool,
    /// Color behind the buttons, empty for the bar's own color.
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
            zoom: false,
            group: false,
            icon_size: 0,
            only_this_screen: false,
            background: String::new(),
        }
    }
}

impl TasksCfg {
    /// The task icon size in logical pixels for a bar `thickness` pixels
    /// thick: the chosen size, or half the thickness when it is 0. The icon
    /// never gets bigger than the bar, with room for the padding around it.
    pub fn icon_logical(&self, thickness: i32) -> f32 {
        let cap = (thickness as f32 - 8.0).clamp(12.0, 32.0);
        let want = if self.icon_size > 0 {
            self.icon_size as f32
        } else {
            thickness as f32 * 0.5
        };
        want.clamp(12.0, cap)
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
    /// Color of the tray cell, empty for the bar's own color.
    pub background: String,
}

/// The virtual desktops module.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct DesktopsCfg {
    /// Names for the desktops, in Windows' order. An empty name shows the
    /// number instead.
    pub names: Vec<String>,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Color of the cell, empty for the bar's own color.
    pub background: String,
}

/// The frame and background of a module cell with no other options of its own,
/// from its `[bar.<module>]` table.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct CellCfg {
    /// The frame under the module.
    pub style: FrameStyle,
    /// Color of the cell, empty for the bar's own color.
    pub background: String,
}

/// The gear button that opens the command center and the system menu.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SystemCfg {
    /// The frame under the gear.
    pub style: FrameStyle,
    /// Color of the gear cell, empty for the bar's own color.
    pub background: String,
}

/// The picture the Show Desktop button draws: a transparent clickable area, or
/// a visible button. The names describe the picture, not a Windows version:
/// Windows 7 and later used a thin strip at the end of the taskbar, and older
/// Windows used an icon beside the Start button.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ShowDesktopIcon {
    /// No picture: the whole cell is a transparent click target.
    None,
    /// An outlined window with a title strip.
    #[default]
    #[serde(alias = "win7")]
    Window,
    /// A monitor and its stand.
    #[serde(alias = "win10")]
    Monitor,
    /// Two overlapping windows.
    #[serde(alias = "win11")]
    Overlap,
    /// A window with a blue desktop screen.
    #[serde(alias = "winxp")]
    Desktop,
    /// A small beveled gray button with a blue screen.
    Classic,
}

impl ShowDesktopIcon {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            ShowDesktopIcon::None => "none",
            ShowDesktopIcon::Window => "window",
            ShowDesktopIcon::Monitor => "monitor",
            ShowDesktopIcon::Overlap => "overlap",
            ShowDesktopIcon::Desktop => "desktop",
            ShowDesktopIcon::Classic => "classic",
        }
    }

    /// The number ui/panel.slint draws. It is also the place of the picture
    /// in the settings list, so the two must stay in the same order.
    pub fn code(self) -> i32 {
        match self {
            ShowDesktopIcon::None => 0,
            ShowDesktopIcon::Window => 1,
            ShowDesktopIcon::Monitor => 2,
            ShowDesktopIcon::Overlap => 3,
            ShowDesktopIcon::Desktop => 4,
            ShowDesktopIcon::Classic => 5,
        }
    }

    /// The choice at that place in the settings list.
    pub fn from_choice(value: i32) -> Self {
        match value {
            1 => ShowDesktopIcon::Window,
            2 => ShowDesktopIcon::Monitor,
            3 => ShowDesktopIcon::Overlap,
            4 => ShowDesktopIcon::Desktop,
            5 => ShowDesktopIcon::Classic,
            _ => ShowDesktopIcon::None,
        }
    }
}

/// The Show Desktop button: a click minimizes every window, and a second click
/// brings them back, like the corner of the Windows taskbar.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ShowDesktopCfg {
    /// What the button draws.
    pub icon: ShowDesktopIcon,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Color of the cell, empty for the bar's own color.
    pub background: String,
}

/// The picture on the launcher button. The icon style can draw any of them in
/// one color or two colors, so the list offers no black apple or blue flag of
/// its own. The old names stay, so old configs and saved layouts still load.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LauncherIcon {
    #[default]
    Grid,
    Flag,
    /// The rainbow apple, in the shape of the old System 7 mark.
    Apple,
    /// Old configs: the solid apple. The icon style draws it in color now.
    #[serde(rename = "apple_black")]
    AppleBlack,
    /// A magnifying glass, for an "Applications" button.
    Search,
    /// Old configs: the four panes in one shade of blue.
    Blue,
    /// Four equal squares in a 2x2 grid.
    Squares,
    /// Four equal circles in a 2x2 grid.
    Circles,
    /// A checker ball, after the Amiga Workbench ball.
    Ball,
    /// A feather, after the BeOS Deskbar mark.
    Feather,
    /// A box with three faces, after the NeXTSTEP cube.
    Cube,
    /// A cog wheel, for KDE.
    Gear,
    /// A small window with a title bar, for CDE.
    Window,
    /// An oval ring, after the OS/2 mark.
    Ring,
    /// A rocket, for a launcher such as Launchpad.
    Rocket,
    /// A footprint, after the GNOME mark.
    Footprint,
    /// A leaf, after the MATE mark.
    Leaf,
    /// A folder.
    Folder,
    /// A five-point star.
    Star,
    /// The power symbol: a ring with a bar at the top.
    Power,
}

/// The launcher icons the settings window lists, in order.
pub const LAUNCHER_ICON_CHOICES: [LauncherIcon; 18] = [
    LauncherIcon::Grid,
    LauncherIcon::Flag,
    LauncherIcon::Apple,
    LauncherIcon::Search,
    LauncherIcon::Squares,
    LauncherIcon::Circles,
    LauncherIcon::Ball,
    LauncherIcon::Feather,
    LauncherIcon::Cube,
    LauncherIcon::Gear,
    LauncherIcon::Window,
    LauncherIcon::Ring,
    LauncherIcon::Rocket,
    LauncherIcon::Footprint,
    LauncherIcon::Leaf,
    LauncherIcon::Folder,
    LauncherIcon::Star,
    LauncherIcon::Power,
];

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
            LauncherIcon::Squares => "squares",
            LauncherIcon::Circles => "circles",
            LauncherIcon::Ball => "ball",
            LauncherIcon::Feather => "feather",
            LauncherIcon::Cube => "cube",
            LauncherIcon::Gear => "gear",
            LauncherIcon::Window => "window",
            LauncherIcon::Ring => "ring",
            LauncherIcon::Rocket => "rocket",
            LauncherIcon::Footprint => "footprint",
            LauncherIcon::Leaf => "leaf",
            LauncherIcon::Folder => "folder",
            LauncherIcon::Star => "star",
            LauncherIcon::Power => "power",
        }
    }

    /// The number ui/panel.slint draws.
    pub fn code(self) -> i32 {
        match self {
            LauncherIcon::Grid => 0,
            LauncherIcon::Flag => 1,
            LauncherIcon::Apple => 2,
            LauncherIcon::AppleBlack => 3,
            LauncherIcon::Search => 4,
            LauncherIcon::Blue => 5,
            LauncherIcon::Squares => 6,
            LauncherIcon::Circles => 7,
            LauncherIcon::Ball => 8,
            LauncherIcon::Feather => 9,
            LauncherIcon::Cube => 10,
            LauncherIcon::Gear => 11,
            LauncherIcon::Window => 12,
            LauncherIcon::Ring => 13,
            LauncherIcon::Rocket => 14,
            LauncherIcon::Footprint => 15,
            LauncherIcon::Leaf => 16,
            LauncherIcon::Folder => 17,
            LauncherIcon::Star => 18,
            LauncherIcon::Power => 19,
        }
    }

    /// The place of the icon in the settings list. The old apple and blue flag
    /// are not in the list, so they show no choice.
    pub fn choice(self) -> i32 {
        match self {
            LauncherIcon::AppleBlack | LauncherIcon::Blue => -1,
            other => LAUNCHER_ICON_CHOICES
                .iter()
                .position(|icon| *icon == other)
                .map_or(-1, |i| i as i32),
        }
    }

    /// The icon a choice in the settings list picks.
    pub fn from_choice(value: i32) -> LauncherIcon {
        LAUNCHER_ICON_CHOICES
            .get(value.max(0) as usize)
            .copied()
            .unwrap_or(LauncherIcon::Grid)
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
    /// Color of the button, empty for the bar's own color.
    pub background: String,
    /// Rows in the open app list before it scrolls.
    pub max_rows: i32,
    /// Show recent apps and documents in the open list.
    pub recent: bool,
    /// Show the user header (picture and name) in the open list.
    pub show_user: bool,
    /// Show the search box in the open list. It needs the all-apps list.
    pub show_search: bool,
    /// Show the pinned apps section in the open list.
    pub show_pinned: bool,
    /// Show the shortcuts section (folders, Settings, Run) in the open list.
    pub show_shortcuts: bool,
    /// Show the all-apps section in the open list.
    pub show_apps: bool,
    /// Show the Power button along the bottom of the open list.
    pub show_power: bool,
    /// Shortcuts the open list shows, by name from LAUNCHER_SHORTCUTS. Empty
    /// gives the default set.
    pub shortcuts: Vec<String>,
    /// Width in pixels of a line around each section of the open list: 0 off,
    /// 1 or 2.
    pub outline: i32,
    /// Custom placement of the open list's sections on the panel grid, one
    /// "name x y width height" entry per section in grid cells. Empty gives
    /// the automatic layout.
    pub sections: Vec<String>,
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
            recent: false,
            show_user: true,
            show_search: true,
            show_pinned: true,
            show_shortcuts: true,
            show_apps: true,
            show_power: true,
            shortcuts: Vec::new(),
            outline: 0,
            sections: Vec::new(),
        }
    }
}

/// The open launcher panel is laid out on a grid. A section takes one
/// rectangle of cells, so a custom layout can move sections and change their
/// size.
pub const LAUNCHER_GRID_COLS: i32 = 20;
pub const LAUNCHER_GRID_ROWS: i32 = 18;
/// Side of one grid cell, in logical pixels.
pub const LAUNCHER_CELL: i32 = 32;
/// The number of sections of the open launcher panel.
pub const LAUNCHER_SECTION_COUNT: usize = 7;
/// The sections of the open launcher panel, in layout order.
pub const LAUNCHER_SECTIONS: [&str; LAUNCHER_SECTION_COUNT] = [
    "search",
    "user",
    "pinned",
    "recent",
    "shortcuts",
    "apps",
    "power",
];

/// A folder or system shortcut of the open launcher panel. `target` is the
/// shell address or command that opens it. `settings` and `run` have special
/// launch code in src/modules/launcher.rs; the others open their target with
/// the shell.
pub struct LauncherShortcut {
    pub word: &'static str,
    pub title: &'static str,
    pub target: &'static str,
}

/// Every shortcut the config file can name, with its default title.
pub const LAUNCHER_SHORTCUTS: [LauncherShortcut; 10] = [
    LauncherShortcut {
        word: "documents",
        title: "Documents",
        target: "shell:::{FDD39AD0-238F-46AF-ADB4-6C85480369C7}",
    },
    LauncherShortcut {
        word: "downloads",
        title: "Downloads",
        target: "shell:::{374DE290-123F-4565-9164-39C4925E467B}",
    },
    LauncherShortcut {
        word: "pictures",
        title: "Pictures",
        target: "shell:::{33E28130-4E1E-4676-835A-98395C3BC3BB}",
    },
    LauncherShortcut {
        word: "music",
        title: "Music",
        target: "shell:::{4BD8D571-6D19-48D3-BE97-422220080E43}",
    },
    LauncherShortcut {
        word: "videos",
        title: "Videos",
        target: "shell:::{18989B1D-99B5-455B-841C-AB7C74E4DDFC}",
    },
    LauncherShortcut {
        word: "desktop",
        title: "Desktop",
        target: "shell:::{B4BFCC3A-DB2C-424C-B029-7FE99A87C641}",
    },
    LauncherShortcut {
        word: "computer",
        title: "This PC",
        target: "shell:MyComputerFolder",
    },
    LauncherShortcut {
        word: "control_panel",
        title: "Control Panel",
        target: "shell:::{26EE0668-A00A-44D7-9371-BEB064C98683}",
    },
    LauncherShortcut {
        word: "settings",
        title: "Settings",
        target: "ms-settings:",
    },
    LauncherShortcut {
        word: "run",
        title: "Run",
        target: "shell:::{2559a1f3-21d7-11d4-bdaf-00c04f60b9f0}",
    },
];

/// The shortcuts the panel shows when the config list is empty.
pub const LAUNCHER_SHORTCUTS_DEFAULT: [&str; 8] = [
    "documents",
    "downloads",
    "pictures",
    "music",
    "videos",
    "desktop",
    "settings",
    "run",
];

/// Where one section of the open launcher panel sits, in grid cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LauncherRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl LauncherRect {
    /// Clamp a rectangle to the grid, at least one cell in each direction.
    pub fn fit(x: i32, y: i32, w: i32, h: i32) -> LauncherRect {
        let w = w.clamp(1, LAUNCHER_GRID_COLS);
        let h = h.clamp(1, LAUNCHER_GRID_ROWS);
        let x = x.clamp(0, LAUNCHER_GRID_COLS - w);
        let y = y.clamp(0, LAUNCHER_GRID_ROWS - h);
        LauncherRect { x, y, w, h }
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    /// True when the two rectangles share at least one grid cell.
    pub fn overlaps(self, other: LauncherRect) -> bool {
        self.x < other.right()
            && self.right() > other.x
            && self.y < other.bottom()
            && self.bottom() > other.y
    }
}

/// The layout of the open launcher panel: where each section sits and whether
/// it shows. `custom` is true when the config file holds a layout of the
/// user's own; otherwise the rectangles are the automatic ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LauncherLayout {
    pub rects: [LauncherRect; LAUNCHER_SECTION_COUNT],
    pub visible: [bool; LAUNCHER_SECTION_COUNT],
    pub custom: bool,
}

/// Read custom section placements. `None` when no entry is a valid section.
pub fn parse_launcher_sections(
    list: &[String],
) -> Option<[Option<LauncherRect>; LAUNCHER_SECTION_COUNT]> {
    let mut out = [None; LAUNCHER_SECTION_COUNT];
    let mut any = false;
    for entry in list {
        let mut parts = entry.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        let Some(i) = LAUNCHER_SECTIONS
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
        else {
            continue;
        };
        let x = parts.next().and_then(|v| v.parse::<i32>().ok());
        let y = parts.next().and_then(|v| v.parse::<i32>().ok());
        let w = parts.next().and_then(|v| v.parse::<i32>().ok());
        let h = parts.next().and_then(|v| v.parse::<i32>().ok());
        let (Some(x), Some(y), Some(w), Some(h)) = (x, y, w, h) else {
            continue;
        };
        if parts.next().is_some() {
            continue;
        }
        out[i] = Some(LauncherRect::fit(x, y, w, h));
        any = true;
    }
    any.then_some(out)
}

/// The config key that turns one section of the open launcher panel on or off.
pub fn launcher_section_key(kind: &str) -> Option<&'static str> {
    match kind {
        "search" => Some("show_search"),
        "user" => Some("show_user"),
        "pinned" => Some("show_pinned"),
        "recent" => Some("recent"),
        "shortcuts" => Some("show_shortcuts"),
        "apps" => Some("show_apps"),
        "power" => Some("show_power"),
        _ => None,
    }
}

/// The rectangle a section gets when it is dragged onto the panel grid from
/// the list of sections that are off.
pub fn launcher_default_rect(kind: &str) -> LauncherRect {
    match kind {
        "search" => LauncherRect {
            x: 0,
            y: 0,
            w: 12,
            h: 1,
        },
        "user" => LauncherRect {
            x: 0,
            y: 0,
            w: 9,
            h: 2,
        },
        "pinned" => LauncherRect {
            x: 0,
            y: 0,
            w: 9,
            h: 8,
        },
        "recent" => LauncherRect {
            x: 0,
            y: 0,
            w: 9,
            h: 4,
        },
        "shortcuts" => LauncherRect {
            x: 0,
            y: 0,
            w: 11,
            h: 1,
        },
        "apps" => LauncherRect {
            x: 0,
            y: 0,
            w: 11,
            h: 8,
        },
        _ => LauncherRect {
            x: 0,
            y: 0,
            w: 8,
            h: 1,
        },
    }
}

/// Write the rectangles as the config file's section list. A section with no
/// place (it is off in the automatic layout) is left out.
pub fn launcher_layout_entries(rects: &[LauncherRect; LAUNCHER_SECTION_COUNT]) -> Vec<String> {
    LAUNCHER_SECTIONS
        .iter()
        .zip(rects.iter())
        .filter(|(_, r)| r.w > 0 && r.h > 0)
        .map(|(name, r)| format!("{name} {} {} {} {}", r.x, r.y, r.w, r.h))
        .collect()
}

/// One built-in layout of the open launcher panel. A preset shows a set of
/// sections in a shape that fits a desktop style: the Windows Start menus,
/// the macOS Launchpad or the KDE Kickoff menu. `flags`
/// are the section switches in section order; `rects` are the cells of the
/// sections that are on, zero for the others.
pub struct LauncherPanelPreset {
    pub label: &'static str,
    pub flags: [bool; LAUNCHER_SECTION_COUNT],
    pub rects: [LauncherRect; LAUNCHER_SECTION_COUNT],
}

const NO_CELL: LauncherRect = LauncherRect {
    x: 0,
    y: 0,
    w: 0,
    h: 0,
};

const fn lr(x: i32, y: i32, w: i32, h: i32) -> LauncherRect {
    LauncherRect { x, y, w, h }
}

/// The built-in launcher panel layouts. They go in the same order as the
/// settings choices. The order of the rectangles is the section order:
/// search, user, pinned, recent, shortcuts, apps, power.
pub const LAUNCHER_PANEL_PRESETS: [LauncherPanelPreset; 7] = [
    // Windows 11 Start: search across the top, pinned apps across the width,
    // the app list under them, and a bottom row with the user at the left and
    // Power at the right.
    LauncherPanelPreset {
        label: "Win 11 Start",
        flags: [true, true, true, false, false, true, true],
        rects: [
            lr(0, 0, 20, 1),
            lr(0, 17, 12, 1),
            lr(0, 1, 20, 6),
            NO_CELL,
            NO_CELL,
            lr(0, 7, 20, 10),
            lr(12, 17, 8, 1),
        ],
    },
    // Windows 7 and Vista Start: pinned apps and the app list in the main
    // area, the user in the top right corner, a strip of shortcut icons down
    // the right edge, search under the app list and Power at the bottom right.
    LauncherPanelPreset {
        label: "Win 7 Start",
        flags: [true, true, true, false, true, true, true],
        rects: [
            lr(0, 15, 10, 1),
            lr(11, 0, 2, 3),
            lr(0, 0, 11, 3),
            NO_CELL,
            lr(12, 3, 1, 12),
            lr(0, 3, 12, 12),
            lr(10, 15, 3, 1),
        ],
    },
    // Windows XP Start: the user header across the top left, pinned apps and
    // the app list under it, and recent items, shortcut icons and Power down
    // the right side.
    LauncherPanelPreset {
        label: "Win XP Start",
        flags: [true, true, true, true, true, true, true],
        rects: [
            lr(0, 15, 11, 1),
            lr(0, 0, 17, 2),
            lr(0, 2, 11, 3),
            lr(11, 2, 6, 7),
            lr(11, 9, 6, 6),
            lr(0, 5, 11, 10),
            lr(11, 15, 6, 1),
        ],
    },
    // Classic Start menus (Windows 95, 98, 3.1, OS/2, KDE 1, CDE and the old
    // Mac Apple menu): one narrow column with pinned apps, the app list and
    // Power. It is a simple menu for the old panel styles.
    LauncherPanelPreset {
        label: "Classic Start",
        flags: [false, false, true, false, false, true, true],
        rects: [
            NO_CELL,
            NO_CELL,
            lr(0, 0, 10, 3),
            NO_CELL,
            NO_CELL,
            lr(0, 3, 10, 12),
            lr(0, 15, 10, 1),
        ],
    },
    // macOS Launchpad: a large grid of pinned apps, a centered search box on
    // top, the app list under the grid and Power along the bottom. It keeps
    // the search, app grid, app list and Power of the full-screen app grid.
    LauncherPanelPreset {
        label: "Launchpad",
        flags: [true, false, true, false, false, true, true],
        rects: [
            lr(3, 0, 14, 1),
            NO_CELL,
            lr(0, 1, 20, 10),
            NO_CELL,
            NO_CELL,
            lr(0, 11, 20, 6),
            lr(0, 17, 20, 1),
        ],
    },
    // KDE Kickoff: the user and the pinned app grid in the left column, the
    // app list as tall as both in the right column, search beside the user at
    // the top right, and Power across the bottom.
    LauncherPanelPreset {
        label: "KDE Kickoff",
        flags: [true, true, true, false, false, true, true],
        rects: [
            lr(10, 0, 10, 2),
            lr(0, 0, 10, 2),
            lr(0, 2, 10, 14),
            NO_CELL,
            NO_CELL,
            lr(10, 2, 10, 14),
            lr(0, 16, 20, 1),
        ],
    },
    // Compact: a small menu with search, a tall app list with its alphabet,
    // shortcuts and Power on one row under it. It fits bars without much room.
    LauncherPanelPreset {
        label: "Compact",
        flags: [true, false, false, false, true, true, true],
        rects: [
            lr(0, 0, 10, 1),
            NO_CELL,
            NO_CELL,
            NO_CELL,
            lr(0, 12, 6, 1),
            lr(0, 1, 10, 11),
            lr(6, 12, 4, 1),
        ],
    },
];

/// The section switches that save a preset: one entry per section, in section
/// order, for `set_launcher_panel`.
pub fn launcher_preset_flags(preset: &LauncherPanelPreset) -> Vec<(&'static str, bool)> {
    LAUNCHER_SECTIONS
        .iter()
        .zip(preset.flags.iter())
        .filter_map(|(kind, on)| launcher_section_key(kind).map(|key| (key, *on)))
        .collect()
}

/// The preset that the panel layout of a bar matches: 0 for the automatic
/// layout, 1 for the first preset in `LAUNCHER_PANEL_PRESETS`, and so on, or
/// -1 for a custom layout of the user's own.
pub fn launcher_preset_index(cfg: &LauncherCfg) -> i32 {
    let layout = cfg.section_layout();
    if !layout.custom {
        return 0;
    }
    for (i, preset) in LAUNCHER_PANEL_PRESETS.iter().enumerate() {
        if preset.flags == layout.visible && preset.rects == layout.rects {
            return i as i32 + 1;
        }
    }
    -1
}

impl LauncherCfg {
    /// The shortcuts to show: the config list, or the default set when the
    /// list is empty. Unknown names are left out.
    pub fn shortcut_defs(&self) -> Vec<&'static LauncherShortcut> {
        let words: Vec<&str> = if self.shortcuts.is_empty() {
            LAUNCHER_SHORTCUTS_DEFAULT.to_vec()
        } else {
            self.shortcuts.iter().map(|s| s.as_str()).collect()
        };
        let mut out: Vec<&'static LauncherShortcut> = Vec::new();
        for word in words {
            if let Some(def) = LAUNCHER_SHORTCUTS
                .iter()
                .find(|d| d.word.eq_ignore_ascii_case(word.trim()))
            {
                if !out.iter().any(|d| d.word == def.word) {
                    out.push(def);
                }
            }
        }
        out
    }

    /// The automatic layout: user header, pinned apps and recent in the left
    /// column, all apps and shortcuts in the right column, search across the
    /// top and power along the bottom. A column that is off lets the other
    /// use the room.
    fn auto_layout(&self) -> [LauncherRect; LAUNCHER_SECTION_COUNT] {
        let right = self.show_apps || self.show_shortcuts;
        let left = self.show_user || self.show_pinned || self.recent;
        let search = self.show_search && self.show_apps;
        let left_w = if right { 9 } else { 10 };
        let right_w = if left { 11 } else { 12 };
        let total_w = if left && right {
            LAUNCHER_GRID_COLS
        } else if right {
            right_w
        } else if left {
            left_w
        } else {
            10
        };
        let top = if search { 1 } else { 0 };
        let main_h = (self.max_rows.max(3) + 1).clamp(4, LAUNCHER_GRID_ROWS - 2);
        let mut r = [LauncherRect::default(); LAUNCHER_SECTION_COUNT];
        if search {
            r[0] = LauncherRect {
                x: 0,
                y: 0,
                w: total_w,
                h: 1,
            };
        }
        if left {
            let mut y = top;
            if self.show_user {
                let h = 2.min(main_h);
                r[1] = LauncherRect {
                    x: 0,
                    y,
                    w: left_w,
                    h,
                };
                y += h;
            }
            let rest = (top + main_h - y).max(1);
            if self.show_pinned && self.recent {
                let recent_h = 4.min(rest.saturating_sub(2)).max(1);
                let pin_h = (rest - recent_h).max(1);
                r[2] = LauncherRect {
                    x: 0,
                    y,
                    w: left_w,
                    h: pin_h,
                };
                r[3] = LauncherRect {
                    x: 0,
                    y: y + pin_h,
                    w: left_w,
                    h: recent_h,
                };
            } else if self.show_pinned {
                r[2] = LauncherRect {
                    x: 0,
                    y,
                    w: left_w,
                    h: rest,
                };
            } else if self.recent {
                r[3] = LauncherRect {
                    x: 0,
                    y,
                    w: left_w,
                    h: rest,
                };
            }
        }
        if right {
            let x = if left { left_w } else { 0 };
            if self.show_apps && self.show_shortcuts {
                // The shortcuts are small icon tiles: one row holds the set.
                let shortcuts_h = 1;
                let apps_h = (main_h - shortcuts_h).max(1);
                r[5] = LauncherRect {
                    x,
                    y: top,
                    w: right_w,
                    h: apps_h,
                };
                r[4] = LauncherRect {
                    x,
                    y: top + apps_h,
                    w: right_w,
                    h: shortcuts_h,
                };
            } else if self.show_apps {
                r[5] = LauncherRect {
                    x,
                    y: top,
                    w: right_w,
                    h: main_h,
                };
            } else if self.show_shortcuts {
                r[4] = LauncherRect {
                    x,
                    y: top,
                    w: right_w,
                    h: main_h,
                };
            }
        }
        let w = if left || right { total_w } else { 10 };
        let y = if left || right { top + main_h } else { 0 };
        r[6] = LauncherRect { x: 0, y, w, h: 1 };
        r
    }

    /// Where each section sits and whether it shows. Search needs all apps.
    /// A section that is off has no rectangle. A custom layout holds the
    /// rectangles of the sections that are on; a section that is on but left
    /// out of the list keeps its automatic place.
    pub fn section_layout(&self) -> LauncherLayout {
        let visible = [
            self.show_search && self.show_apps,
            self.show_user,
            self.show_pinned,
            self.recent,
            self.show_shortcuts,
            self.show_apps,
            self.show_power,
        ];
        let mut auto = self.auto_layout();
        for i in 0..LAUNCHER_SECTION_COUNT {
            if !visible[i] {
                auto[i] = LauncherRect::default();
            }
        }
        let mut rects = auto;
        let mut custom = false;
        if !self.sections.is_empty() {
            if let Some(own) = parse_launcher_sections(&self.sections) {
                let mut merged = [LauncherRect::default(); LAUNCHER_SECTION_COUNT];
                for i in 0..LAUNCHER_SECTION_COUNT {
                    if visible[i] {
                        merged[i] = own[i].unwrap_or(auto[i]);
                    }
                }
                // A layout with two sections on the same cells is not kept.
                // This also drops a layout from an older version that lacks
                // the newer sections, so the automatic layout takes over.
                let mut clear = merged.iter().any(|r| r.w > 0 && r.h > 0);
                for i in 0..LAUNCHER_SECTION_COUNT {
                    if merged[i].w <= 0 || merged[i].h <= 0 {
                        continue;
                    }
                    for j in i + 1..LAUNCHER_SECTION_COUNT {
                        if merged[j].w <= 0 || merged[j].h <= 0 {
                            continue;
                        }
                        if merged[i].overlaps(merged[j]) {
                            clear = false;
                        }
                    }
                }
                if clear {
                    rects = merged;
                    custom = true;
                }
            }
        }
        LauncherLayout {
            rects,
            visible,
            custom,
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
    /// The frame under the clock.
    pub style: FrameStyle,
    /// Where the date goes, if it shows at all.
    pub date: DateMode,
    /// Color of the clock cell, empty for the bar's own color.
    pub background: String,
}

/// The window title module: the name of the focused window.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct TitleCfg {
    /// The frame under the module.
    pub style: FrameStyle,
    /// Color of the title cell, empty for the bar's own color.
    pub background: String,
    /// Show the icon of the focused window beside its name.
    pub show_icon: bool,
}

impl Default for TitleCfg {
    fn default() -> Self {
        Self {
            style: FrameStyle::default(),
            background: String::new(),
            show_icon: true,
        }
    }
}

/// Where the media module gets the song and where its buttons go.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum MediaSource {
    /// The bar's own player and its playlist.
    #[default]
    Local,
    /// The Windows media session: a browser tab or another player that
    /// shows in the Windows media controls.
    Session,
}

impl MediaSource {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            MediaSource::Local => "local",
            MediaSource::Session => "session",
        }
    }

    /// The choice at that place in the settings list.
    pub fn from_choice(value: i32) -> Self {
        if value == 1 {
            MediaSource::Session
        } else {
            MediaSource::Local
        }
    }

    /// The place in the settings list.
    pub fn choice(self) -> i32 {
        match self {
            MediaSource::Local => 0,
            MediaSource::Session => 1,
        }
    }
}

/// The media module: controls for the bar's own music player or the
/// Windows media session.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct MediaCfg {
    /// The bar's own player, or the Windows media session. Copied from the
    /// shared `[media]` table.
    pub source: MediaSource,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Color of the cell, empty for the bar's own color.
    pub background: String,
}

impl Default for MediaCfg {
    fn default() -> Self {
        MediaCfg {
            source: MediaSource::Local,
            style: FrameStyle::Flat,
            background: String::new(),
        }
    }
}

/// The source of every media module, from the top-level `[media]` table.
/// The media belongs to the whole program: every media module, on every
/// bar, shows the same song from the same player.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct MediaSharedCfg {
    /// The bar's own player, or the Windows media session.
    pub source: MediaSource,
}

impl Default for MediaSharedCfg {
    fn default() -> Self {
        MediaSharedCfg {
            source: MediaSource::Local,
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
    /// Color of the cell, empty for the bar's own color.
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

/// The volume options, from the top-level `[volume]` table: the mouse wheel
/// control and the small volume display. They belong to the whole program and
/// work over any bar, whether or not a bar shows the volume module.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct VolumeOptionsCfg {
    /// True: a wheel notch over a bar changes the volume.
    pub enabled: bool,
    /// Percent one notch of the mouse wheel changes.
    pub steps: i32,
    /// True: a small panel shows the volume when the wheel changes it or the
    /// speaker is muted.
    pub osd: bool,
    /// Where the volume display appears: a place on the screen, or `mouse`
    /// for beside the pointer.
    pub osd_position: String,
}

impl Default for VolumeOptionsCfg {
    fn default() -> Self {
        VolumeOptionsCfg {
            enabled: true,
            steps: 1,
            osd: true,
            osd_position: "mouse".to_string(),
        }
    }
}

/// The places of the volume display, in grid order: the three places on the
/// upper edge, the three on the lower edge, then beside the pointer.
pub const VOLUME_OSD_WORDS: [&str; 7] = [
    "upper_left",
    "upper_middle",
    "upper_right",
    "lower_left",
    "lower_middle",
    "lower_right",
    "mouse",
];

/// The place of the volume display as a number: 0 upper left, 1 upper middle,
/// 2 upper right, 3 lower left, 4 lower middle, 5 lower right, 6 near the
/// mouse. An unknown word means near the mouse.
pub fn volume_osd_index(word: &str) -> i32 {
    VOLUME_OSD_WORDS
        .iter()
        .position(|w| *w == word.trim())
        .unwrap_or(6) as i32
}

/// The word the config file uses for a place of the volume display.
pub fn volume_osd_word(index: i32) -> &'static str {
    VOLUME_OSD_WORDS[index.clamp(0, 6) as usize]
}

/// The most drop areas the program keeps. The settings page stops adding new
/// ones at this number.
pub const DROP_ZONES_MAX: usize = 12;
/// The most letters in a drop area's name.
pub const DROP_ZONE_NAME_MAX: usize = 24;
/// The smallest drop area, as a part of the screen's free area.
pub const DROP_ZONE_MIN: f64 = 0.05;
// The settings preview snaps to the other areas with one check each, because
// Slint functions have no loops. Raise that count when this number grows.
const _: () = assert!(
    DROP_ZONES_MAX == 12,
    "update test-others in ui/settings.slint"
);

/// One window drop area, from a `[[drop_zones.zone]]` table: a rectangle on
/// one screen that a window fits into when it is dropped there with Ctrl held.
/// `x`, `y`, `w` and `h` are parts of the screen's free area, from 0.0 to 1.0.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct DropZoneCfg {
    /// The name shown in the overlay and on the settings page.
    pub name: String,
    /// The screen, in the same order the config file numbers screens: 1 is the
    /// main screen, 2 the next one.
    pub screen: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Default for DropZoneCfg {
    fn default() -> Self {
        DropZoneCfg {
            name: "Area".to_string(),
            screen: 1,
            x: 0.0,
            y: 0.0,
            w: 0.5,
            h: 0.5,
        }
    }
}

/// The window drop areas, from the top-level `[drop_zones]` table. They
/// belong to the whole program and start off: a Ctrl+drag of a window fits it
/// into an area only when `enabled` is true and there is at least one area.
#[derive(Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct DropZonesCfg {
    /// True: hold Ctrl while you drag a window by its title bar, and drop it
    /// in an area.
    pub enabled: bool,
    /// The areas, from `[[drop_zones.zone]]` tables.
    #[serde(rename = "zone")]
    pub zones: Vec<DropZoneCfg>,
}

/// A part of the screen area for the config file: "0.5", "0.25", "0.0".
fn frac_literal(v: f64) -> String {
    let mut text = format!("{:.4}", v.clamp(0.0, 1.0));
    while text.ends_with('0') && !text.ends_with(".0") {
        text.pop();
    }
    text
}

/// Make the drop areas clean: a name with letters, a size and place inside
/// the screen, and no more than `DROP_ZONES_MAX` of them.
fn clean_drop_zones(zones: &mut Vec<DropZoneCfg>) {
    zones.truncate(DROP_ZONES_MAX);
    for z in zones.iter_mut() {
        z.name = z
            .name
            .trim()
            .chars()
            .take(DROP_ZONE_NAME_MAX)
            .collect::<String>();
        if z.name.is_empty() {
            z.name = DropZoneCfg::default().name;
        }
        z.screen = z.screen.max(1);
        z.w = z.w.clamp(DROP_ZONE_MIN, 1.0);
        z.h = z.h.clamp(DROP_ZONE_MIN, 1.0);
        z.w = (z.w * 10_000.0).round() / 10_000.0;
        z.h = (z.h * 10_000.0).round() / 10_000.0;
        z.x = z.x.clamp(0.0, (1.0 - z.w).max(0.0));
        z.y = z.y.clamp(0.0, (1.0 - z.h).max(0.0));
        z.x = (z.x * 10_000.0).round() / 10_000.0;
        z.y = (z.y * 10_000.0).round() / 10_000.0;
        // The rounding can move an edge past 1.0 by a ten-thousandth.
        z.x = z.x.clamp(0.0, (1.0 - z.w).max(0.0));
        z.y = z.y.clamp(0.0, (1.0 - z.h).max(0.0));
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

/// Where the weather comes from.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum WeatherProvider {
    /// NWS in the United States, Open-Meteo elsewhere.
    #[default]
    Auto,
    /// Open-Meteo everywhere.
    OpenMeteo,
    /// National Weather Service (United States only).
    Nws,
}

impl WeatherProvider {
    pub fn word(self) -> &'static str {
        match self {
            WeatherProvider::Auto => "auto",
            WeatherProvider::OpenMeteo => "open-meteo",
            WeatherProvider::Nws => "nws",
        }
    }

    /// The order the settings choices show: Auto, Open-Meteo, NWS.
    pub fn from_choice(value: i32) -> WeatherProvider {
        match value {
            1 => WeatherProvider::OpenMeteo,
            2 => WeatherProvider::Nws,
            _ => WeatherProvider::Auto,
        }
    }

    pub fn choice(self) -> i32 {
        match self {
            WeatherProvider::Auto => 0,
            WeatherProvider::OpenMeteo => 1,
            WeatherProvider::Nws => 2,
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
    /// Where the forecast comes from. Copied from `[weather]`.
    pub provider: WeatherProvider,
    /// Show severe weather alerts from NWS. Copied from `[weather]`.
    pub alerts: bool,
    /// Find the place from the network connection. Copied from `[weather]`.
    pub auto_location: bool,
    /// Saved places. Copied from `[weather]`.
    pub locations: Vec<String>,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Color of the cell, empty for the bar's own color.
    pub background: String,
}

impl Default for WeatherCfg {
    fn default() -> Self {
        WeatherCfg {
            city: "New York".to_string(),
            units: WeatherUnits::Imperial,
            refresh: 30,
            provider: WeatherProvider::Auto,
            alerts: true,
            auto_location: false,
            locations: Vec::new(),
            style: FrameStyle::Flat,
            background: String::new(),
        }
    }
}

/// The kind of virtual pet the bar shows. The numbers match ui/panel.slint:
/// 0 cat, 1 dog, 2 robot, 3 bunny, 4 fox, 5 panda, 6 penguin.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PetKind {
    #[default]
    Cat,
    Dog,
    Robot,
    Bunny,
    Fox,
    Panda,
    Penguin,
}

impl PetKind {
    /// Every kind, in the order the settings page lists them.
    pub const ALL: [PetKind; 7] = [
        PetKind::Cat,
        PetKind::Dog,
        PetKind::Robot,
        PetKind::Bunny,
        PetKind::Fox,
        PetKind::Panda,
        PetKind::Penguin,
    ];

    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            PetKind::Cat => "cat",
            PetKind::Dog => "dog",
            PetKind::Robot => "robot",
            PetKind::Bunny => "bunny",
            PetKind::Fox => "fox",
            PetKind::Panda => "panda",
            PetKind::Penguin => "penguin",
        }
    }

    /// The name the settings page shows for this kind.
    pub fn label(self) -> &'static str {
        match self {
            PetKind::Cat => "Cat",
            PetKind::Dog => "Dog",
            PetKind::Robot => "Robot",
            PetKind::Bunny => "Bunny",
            PetKind::Fox => "Fox",
            PetKind::Panda => "Panda",
            PetKind::Penguin => "Penguin",
        }
    }

    /// The drawing code of the kind: the number ui/panel.slint reads.
    pub fn code(self) -> i32 {
        match self {
            PetKind::Cat => 0,
            PetKind::Dog => 1,
            PetKind::Robot => 2,
            PetKind::Bunny => 3,
            PetKind::Fox => 4,
            PetKind::Panda => 5,
            PetKind::Penguin => 6,
        }
    }

    /// The kind to show for a number from the settings page.
    pub fn from_choice(value: i32) -> PetKind {
        PetKind::ALL
            .get(value.max(0) as usize)
            .copied()
            .unwrap_or_default()
    }

    /// The name a new pet of this kind starts with.
    pub fn default_name(self) -> &'static str {
        match self {
            PetKind::Cat => "Mochi",
            PetKind::Dog => "Biscuit",
            PetKind::Robot => "Bolt",
            PetKind::Bunny => "Clover",
            PetKind::Fox => "Maple",
            PetKind::Panda => "Bao",
            PetKind::Penguin => "Pip",
        }
    }
}

/// How big the pet draws on the bar. 0 small, 1 normal, 2 large; the
/// numbers match ui/panel.slint.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PetSize {
    Small,
    #[default]
    Normal,
    Large,
}

impl PetSize {
    pub fn word(self) -> &'static str {
        match self {
            PetSize::Small => "small",
            PetSize::Normal => "normal",
            PetSize::Large => "large",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            PetSize::Small => 0,
            PetSize::Normal => 1,
            PetSize::Large => 2,
        }
    }

    pub fn from_choice(value: i32) -> PetSize {
        match value {
            0 => PetSize::Small,
            2 => PetSize::Large,
            _ => PetSize::Normal,
        }
    }
}

/// The virtual pet: its kind and its name, on the bar. Copied from the shared
/// `[pet]` table.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PetCfg {
    /// The kind of pet: "cat", "dog", "robot", "bunny" or "fox". Copied
    /// from `[pet]`.
    pub kind: PetKind,
    /// The pet's name. Copied from `[pet]`.
    pub name: String,
    /// How big the pet draws on the bar. Copied from `[pet]`.
    pub size: PetSize,
    /// The virtual pet game: fullness, joy, energy and levels. Copied from
    /// `[pet]`.
    pub needs: bool,
    /// The frame under the module.
    pub style: FrameStyle,
    /// Color of the cell, empty for the bar's own color.
    pub background: String,
}

impl Default for PetCfg {
    fn default() -> Self {
        PetCfg {
            kind: PetKind::Cat,
            name: PetKind::Cat.default_name().to_string(),
            size: PetSize::Normal,
            needs: false,
            style: FrameStyle::Flat,
            background: String::new(),
        }
    }
}

/// The pet belongs to the whole program: every pet module, on every bar, shows
/// the same pet. This is the top-level `[pet]` table. Each bar's own
/// `[bar.pet]` table sets only its frame and its color.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct PetSharedCfg {
    /// The kind of pet.
    pub kind: PetKind,
    /// The pet's name.
    pub name: String,
    /// How big the pet draws on the bar.
    pub size: PetSize,
    /// The virtual pet game: fullness, joy, energy and levels.
    pub needs: bool,
}

/// How the wallpaper fills each screen.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperStyle {
    Center,
    Tile,
    Stretch,
    Fit,
    #[default]
    Fill,
    Span,
}

impl WallpaperStyle {
    pub fn word(self) -> &'static str {
        match self {
            WallpaperStyle::Center => "center",
            WallpaperStyle::Tile => "tile",
            WallpaperStyle::Stretch => "stretch",
            WallpaperStyle::Fit => "fit",
            WallpaperStyle::Fill => "fill",
            WallpaperStyle::Span => "span",
        }
    }

    /// The order the settings choices show: Fill, Fit, Stretch, Tile, Center,
    /// Span.
    pub fn from_choice(value: i32) -> WallpaperStyle {
        match value {
            1 => WallpaperStyle::Fit,
            2 => WallpaperStyle::Stretch,
            3 => WallpaperStyle::Tile,
            4 => WallpaperStyle::Center,
            5 => WallpaperStyle::Span,
            _ => WallpaperStyle::Fill,
        }
    }

    pub fn choice(self) -> i32 {
        match self {
            WallpaperStyle::Fill => 0,
            WallpaperStyle::Fit => 1,
            WallpaperStyle::Stretch => 2,
            WallpaperStyle::Tile => 3,
            WallpaperStyle::Center => 4,
            WallpaperStyle::Span => 5,
        }
    }
}

/// A picture, a solid color or a folder slideshow.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WallpaperMode {
    #[default]
    Picture,
    Solid,
    Slideshow,
}

impl WallpaperMode {
    pub fn word(self) -> &'static str {
        match self {
            WallpaperMode::Picture => "picture",
            WallpaperMode::Solid => "solid",
            WallpaperMode::Slideshow => "slideshow",
        }
    }

    /// The order the settings choices show: Picture, Solid color, Slideshow.
    pub fn from_choice(value: i32) -> WallpaperMode {
        match value {
            1 => WallpaperMode::Solid,
            2 => WallpaperMode::Slideshow,
            _ => WallpaperMode::Picture,
        }
    }

    pub fn choice(self) -> i32 {
        match self {
            WallpaperMode::Picture => 0,
            WallpaperMode::Solid => 1,
            WallpaperMode::Slideshow => 2,
        }
    }
}

/// One screen's own wallpaper, in the shared `[wallpaper]` table.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct WallpaperMonitorCfg {
    /// The screen number: 1 is the main screen.
    pub monitor: i32,
    pub mode: WallpaperMode,
    pub picture: String,
    /// The name of a built-in wallpaper, empty when a picture is used.
    pub preset: String,
    pub color: String,
    /// This screen's own style. Span belongs to all screens, so it is not
    /// used here.
    pub style: WallpaperStyle,
}

impl Default for WallpaperMonitorCfg {
    fn default() -> Self {
        WallpaperMonitorCfg {
            monitor: 1,
            mode: WallpaperMode::Picture,
            picture: String::new(),
            preset: String::new(),
            color: "#2B4C7E".to_string(),
            style: WallpaperStyle::Fill,
        }
    }
}

/// The desktop wallpaper, from the top-level `[wallpaper]` table. Saved
/// layouts keep their own copy; a built-in layout brings its own preset.
/// A slideshow folder drives the shared screens in Slideshow mode; a screen
/// with its own entry in `monitors` keeps its own picture, preset or color.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct WallpaperCfg {
    pub mode: WallpaperMode,
    pub picture: String,
    /// The folder whose thumbnails the Picture mode shows.
    pub picture_folder: String,
    /// The name of a built-in wallpaper, empty when a picture is used.
    pub preset: String,
    pub color: String,
    pub style: WallpaperStyle,
    pub folder: String,
    /// Slideshow mode also plays the built-in wallpapers.
    pub include_presets: bool,
    /// Minutes between slideshow pictures.
    pub interval: i32,
    pub random: bool,
    pub monitors: Vec<WallpaperMonitorCfg>,
}

impl Default for WallpaperCfg {
    fn default() -> Self {
        WallpaperCfg {
            mode: WallpaperMode::Picture,
            picture: String::new(),
            picture_folder: String::new(),
            preset: String::new(),
            color: "#2B4C7E".to_string(),
            style: WallpaperStyle::Fill,
            folder: String::new(),
            include_presets: false,
            interval: 30,
            random: false,
            monitors: Vec::new(),
        }
    }
}

/// The mouse pointer set, from the top-level `[cursors]` table. Each layout
/// saves its own choice; an empty name means the Windows default cursors.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct CursorCfg {
    pub scheme: String,
}

/// The weather belongs to the whole program: every weather module, on every
/// bar, shows the same place with the same units, and they read the weather
/// together. This is the top-level `[weather]` table. Each bar's own
/// `[bar.weather]` table sets only its frame and its color.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct WeatherSharedCfg {
    /// A city name, or a zip code in the United States.
    pub city: String,
    /// Fahrenheit and mph, or Celsius and km/h.
    pub units: WeatherUnits,
    /// Minutes between two reads of the weather.
    pub refresh: i32,
    /// Where the forecast comes from: "auto", "open-meteo" or "nws".
    pub provider: WeatherProvider,
    /// Show severe weather alerts from NWS (United States only).
    pub alerts: bool,
    /// Find the place from the network connection instead of the city.
    pub auto_location: bool,
    /// Saved places, offered on the settings page and in the module's menu.
    pub locations: Vec<String>,
}

impl Default for WeatherSharedCfg {
    fn default() -> Self {
        WeatherSharedCfg {
            city: WeatherCfg::default().city,
            units: WeatherUnits::Imperial,
            refresh: 30,
            provider: WeatherProvider::Auto,
            alerts: true,
            auto_location: false,
            locations: Vec::new(),
        }
    }
}

/// The clipboard manager belongs to the whole program: every clipboard module
/// shows the same list. This is the top-level `[clipboard]` table. Pinned and
/// recent items are kept in `clipboard.json` beside the config file.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct ClipboardCfg {
    /// How many recent items the menu keeps.
    pub items: i32,
    /// How many items can be pinned.
    pub pins: i32,
    /// Save the recent items between restarts.
    pub save_recent: bool,
}

impl Default for ClipboardCfg {
    fn default() -> Self {
        ClipboardCfg {
            items: 8,
            pins: 5,
            save_recent: false,
        }
    }
}

/// How a finished timer or alarm tells the user, from the top-level `[alerts]`
/// table. The timer and the clock alarms on every bar share it.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct AlertsCfg {
    /// Play the Windows notification sound.
    pub sound: bool,
    /// Show a small toast in the corner of the screen instead of a message box.
    pub toast: bool,
    /// Minutes a snoozed alarm waits before it rings again.
    pub snooze: i32,
}

impl Default for AlertsCfg {
    fn default() -> Self {
        AlertsCfg {
            sound: true,
            toast: false,
            snooze: 5,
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

/// Automatic updates, from the top-level `[update]` table.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct UpdateCfg {
    /// Check GitHub when the program starts, download a newer version, and
    /// ask the user to restart.
    pub automatic: bool,
}

/// World clocks in the calendar panel, from the top-level `[world_clocks]`
/// table. They belong to the whole program.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct WorldClocksCfg {
    /// Show the world clock column in the calendar panel.
    pub enabled: bool,
    /// The cities shown, in order.
    pub clocks: Vec<String>,
}

impl Default for WorldClocksCfg {
    fn default() -> Self {
        WorldClocksCfg {
            enabled: true,
            clocks: crate::world_clock::DEFAULT_CLOCKS
                .iter()
                .map(|name| name.to_string())
                .collect(),
        }
    }
}

/// How the bar draws the icons that programs provide, from the top-level
/// `[icons]` table. A layout with its own `[icons]` table brings those
/// settings; one without it keeps the settings in use.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(default)]
pub struct IconsCfg {
    /// "color" keeps the colors of the icons, "greyscale" draws them in
    /// shades of gray, and "single" draws them in shades of one color.
    pub style: IconStyle,
    /// The color of the "single" style, "#RRGGBB". Used when `follow_text`
    /// is false.
    pub color: String,
    /// The color of the dark parts in the "two" style, "#RRGGBB". Used when
    /// `follow_text` is false.
    pub dark: String,
    /// The color of the light parts in the "two" style, "#RRGGBB". Used when
    /// `follow_text` is false.
    pub light: String,
    /// How sharply the "two" style changes from the dark color to the light
    /// color, 0 to 100. Each 20 points doubles the sharpness: 0 blends them
    /// smoothly, 100 makes a hard cut.
    pub contrast: i32,
    /// True: the "single" style uses the text color of the bar, and the "two"
    /// style uses the text and background colors of the bar.
    pub follow_text: bool,
    /// Apply the style to the task list icons.
    pub tasks: bool,
    /// Apply the style to the tray icons.
    pub tray: bool,
    /// Apply the style to the launcher panel icons.
    pub launcher: bool,
    /// Apply the style to the launcher button on the bar.
    pub launcher_button: bool,
}

impl Default for IconsCfg {
    fn default() -> Self {
        IconsCfg {
            style: IconStyle::Color,
            color: "#FFFFFF".into(),
            dark: "#000000".into(),
            light: "#FFFFFF".into(),
            contrast: 50,
            follow_text: true,
            tasks: false,
            tray: false,
            launcher: false,
            launcher_button: false,
        }
    }
}

/// How one place draws its icons after the style and the bar's text color are
/// taken into account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconLook {
    /// The colors of the icons, as the programs draw them.
    #[default]
    Color,
    /// Shades of gray: the color is removed, the light and dark parts stay.
    Greyscale,
    /// Shades of one color: the light and dark parts stay, in that color.
    Tint(u8, u8, u8),
    /// Two colors: dark parts take `dark`, light parts take `light`.
    /// `contrast` sharpens the change from one to the other.
    Duo {
        dark: (u8, u8, u8),
        light: (u8, u8, u8),
        contrast: u8,
    },
}

/// The limits of the two-color contrast slider.
pub const ICON_CONTRAST_MIN: i32 = 0;
pub const ICON_CONTRAST_MAX: i32 = 100;

/// One built-in pair of colors for the two-color style.
pub struct IconPreset {
    pub label: &'static str,
    pub dark: &'static str,
    pub light: &'static str,
}

/// The built-in color pairs of the two-color style, in the order the
/// settings presets list them.
pub const ICON_PRESETS: [IconPreset; 3] = [
    IconPreset {
        label: "Black & White",
        dark: "#000000",
        light: "#FFFFFF",
    },
    IconPreset {
        label: "White & Black",
        dark: "#FFFFFF",
        light: "#000000",
    },
    IconPreset {
        label: "Charcoal & White",
        dark: "#202020",
        light: "#F5F5F5",
    },
];

impl IconsCfg {
    /// The look for icons of a bar with the text color `text_color` and the
    /// background color `background`.
    pub fn look(&self, text_color: &str, background: &str) -> IconLook {
        match self.style {
            IconStyle::Color => IconLook::Color,
            IconStyle::Greyscale => IconLook::Greyscale,
            IconStyle::Single => {
                let rgb = if self.follow_text {
                    parse_color(text_color)
                } else {
                    None
                }
                .or_else(|| parse_color(&self.color))
                .unwrap_or((0xFF, 0xFF, 0xFF));
                IconLook::Tint(rgb.0, rgb.1, rgb.2)
            }
            IconStyle::Two => {
                let contrast = self.contrast.clamp(ICON_CONTRAST_MIN, ICON_CONTRAST_MAX) as u8;
                let (dark, light) = if self.follow_text {
                    let text = parse_color(text_color).unwrap_or((0xFF, 0xFF, 0xFF));
                    let bg = parse_color(background).unwrap_or((0x25, 0x2A, 0x30));
                    // Dark parts: a muted mix of the text color and the bar
                    // color, so they stay visible on the bar. Light parts: the
                    // text color.
                    let mix = |t: u8, b: u8| ((t as u16 * 45 + b as u16 * 55) / 100) as u8;
                    (
                        (mix(text.0, bg.0), mix(text.1, bg.1), mix(text.2, bg.2)),
                        text,
                    )
                } else {
                    (
                        parse_color(&self.dark).unwrap_or((0, 0, 0)),
                        parse_color(&self.light).unwrap_or((0xFF, 0xFF, 0xFF)),
                    )
                };
                IconLook::Duo {
                    dark,
                    light,
                    contrast,
                }
            }
        }
    }

    /// The look for the task list icons of a bar with the text color
    /// `text_color` and the background color `background`. Color when the
    /// task list box is off.
    pub fn look_for_tasks(&self, text_color: &str, background: &str) -> IconLook {
        if self.tasks {
            self.look(text_color, background)
        } else {
            IconLook::Color
        }
    }

    /// The look for the tray icons of a bar with the text color `text_color`
    /// and the background color `background`. Color when the tray box is off.
    pub fn look_for_tray(&self, text_color: &str, background: &str) -> IconLook {
        if self.tray {
            self.look(text_color, background)
        } else {
            IconLook::Color
        }
    }

    /// The look for the launcher panel icons of a bar with the text color
    /// `text_color` and the background color `background`. Color when the
    /// launcher box is off.
    pub fn look_for_launcher(&self, text_color: &str, background: &str) -> IconLook {
        if self.launcher {
            self.look(text_color, background)
        } else {
            IconLook::Color
        }
    }

    /// The look for the launcher button on the bar with the text color
    /// `text_color` and the background color `background`. Color when the
    /// button box is off.
    pub fn look_for_launcher_button(&self, text_color: &str, background: &str) -> IconLook {
        if self.launcher_button {
            self.look(text_color, background)
        } else {
            IconLook::Color
        }
    }
}

/// The icon style the settings window picks: "color", "greyscale",
/// "single" or "two".
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum IconStyle {
    /// The colors of the icons, as the programs draw them.
    #[default]
    Color,
    /// Shades of gray: the color is removed, the light and dark parts stay.
    #[serde(alias = "gray", alias = "grayscale")]
    Greyscale,
    /// Shades of one color: the light and dark parts stay, in that color.
    #[serde(alias = "tint", alias = "single_color", alias = "mono")]
    Single,
    /// Two colors: dark parts take one color, light parts take the other.
    #[serde(alias = "two_color", alias = "duo", alias = "twotone")]
    Two,
}

impl IconStyle {
    /// The word the config file uses.
    pub fn word(self) -> &'static str {
        match self {
            IconStyle::Color => "color",
            IconStyle::Greyscale => "greyscale",
            IconStyle::Single => "single",
            IconStyle::Two => "two",
        }
    }

    /// The style a choice on the Icons page picks: 0 Color, 1 Greyscale,
    /// 2 Single color, 3 Two color.
    pub fn from_choice(value: i32) -> Self {
        match value {
            1 => IconStyle::Greyscale,
            2 => IconStyle::Single,
            3 => IconStyle::Two,
            _ => IconStyle::Color,
        }
    }

    /// The choice on the Icons page that picks this style.
    pub fn choice(self) -> i32 {
        match self {
            IconStyle::Color => 0,
            IconStyle::Greyscale => 1,
            IconStyle::Single => 2,
            IconStyle::Two => 3,
        }
    }
}

/// Windows light and dark mode, from the top-level `[theme]` table.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ThemeCfg {
    /// True: a layout that follows Windows mode (a paired built-in layout, or
    /// a custom layout based on one) switches between the dark and light halves
    /// with the Windows light and dark mode.
    pub follow_windows: bool,
    /// The paired built-in layout this layout is based on, or empty when it is
    /// not based on a pair. A saved layout keeps the pair it was saved with.
    pub pair: String,
    /// The Windows mode this layout uses: "dark" or "light" sets Windows to
    /// that mode when the layout is loaded. "follow" switches between the dark
    /// and light halves of `pair` with the Windows mode. Empty takes the mode
    /// of the layout's look, or "follow" when it is based on a pair.
    pub windows_mode: String,
    /// Where the accent color comes from: "layout" uses `accent`, "windows"
    /// uses the Windows accent color, and "wallpaper" picks a prominent color
    /// from the current wallpaper. The source belongs to the program, like
    /// `follow_windows`; a layout brings its own `accent`.
    pub accent_source: String,
    /// The accent color of this layout, "#RRGGBB". Empty falls back to the
    /// Windows accent color.
    pub accent: String,
}

impl ThemeCfg {
    /// True when the layout switches between its pair's dark and light halves
    /// with the Windows mode. It needs a pair, and the "follow" mode; an empty
    /// mode takes the pair's side too, for older files.
    pub fn follows_pair(&self) -> bool {
        builtin_pair(&self.pair).is_some()
            && (self.windows_mode.is_empty() || self.windows_mode == "follow")
    }

    /// The accent source as the program uses it: "layout", "windows" or
    /// "wallpaper".
    pub fn accent_source(&self) -> &str {
        match self.accent_source.trim().to_ascii_lowercase().as_str() {
            "windows" => "windows",
            "wallpaper" => "wallpaper",
            _ => "layout",
        }
    }
}

/// The accent source a choice on the Options page picks: 0 Layout, 1 Windows,
/// 2 Wallpaper.
pub fn accent_source_word(index: i32) -> &'static str {
    match index {
        1 => "windows",
        2 => "wallpaper",
        _ => "layout",
    }
}

/// The choice index of an accent source word.
pub fn accent_source_index(word: &str) -> i32 {
    match word.trim().to_ascii_lowercase().as_str() {
        "windows" => 1,
        "wallpaper" => 2,
        _ => 0,
    }
}

/// The picture a skinned title bar draws. The numbers match skins::list().
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarSkin {
    #[default]
    #[serde(rename = "win9x", alias = "win95")]
    Win9x,
    #[serde(rename = "system7")]
    System7,
    #[serde(rename = "winxp")]
    WinXp,
    #[serde(rename = "win7")]
    Win7,
    #[serde(rename = "win10", alias = "win10_light")]
    Win10,
    #[serde(rename = "win10_dark")]
    Win10Dark,
    #[serde(rename = "aqua")]
    Aqua,
    #[serde(rename = "elementary")]
    Elementary,
    #[serde(rename = "gnome")]
    Gnome,
    #[serde(rename = "slate")]
    Slate,
    #[serde(rename = "beos")]
    BeOS,
    #[serde(rename = "nextstep")]
    NextStep,
    #[serde(rename = "win31")]
    Win31,
    #[serde(rename = "cde")]
    Cde,
    #[serde(rename = "amiga")]
    Amiga,
    #[serde(rename = "kde1")]
    Kde1,
    #[serde(rename = "platinum")]
    Platinum,
    #[serde(rename = "vista")]
    Vista,
    #[serde(rename = "plate")]
    Plate,
    #[serde(rename = "dock")]
    Dock,
    #[serde(rename = "ink")]
    Ink,
    #[serde(rename = "whistler", alias = "watercolor")]
    Whistler,
    #[serde(rename = "longhorn")]
    Longhorn,
    #[serde(rename = "win8", alias = "windows8")]
    Win8,
    #[serde(rename = "breeze")]
    Breeze,
    #[serde(rename = "ambiance")]
    Ambiance,
    #[serde(rename = "radiance")]
    Radiance,
    #[serde(rename = "os2", alias = "os/2")]
    Os2,
    #[serde(rename = "custom")]
    Custom,
    #[serde(rename = "gruvbox_dark")]
    GruvboxDark,
    #[serde(rename = "gruvbox_light")]
    GruvboxLight,
    #[serde(rename = "dracula")]
    Dracula,
    #[serde(rename = "slate_light")]
    SlateLight,
}

impl TitleBarSkin {
    /// Every skin, in the same order as the settings choices and skins::list().
    pub const ALL: [TitleBarSkin; 33] = [
        TitleBarSkin::Win9x,
        TitleBarSkin::System7,
        TitleBarSkin::WinXp,
        TitleBarSkin::Win7,
        TitleBarSkin::Win10,
        TitleBarSkin::Win10Dark,
        TitleBarSkin::Aqua,
        TitleBarSkin::Elementary,
        TitleBarSkin::Gnome,
        TitleBarSkin::Slate,
        TitleBarSkin::BeOS,
        TitleBarSkin::NextStep,
        TitleBarSkin::Win31,
        TitleBarSkin::Cde,
        TitleBarSkin::Amiga,
        TitleBarSkin::Kde1,
        TitleBarSkin::Platinum,
        TitleBarSkin::Vista,
        TitleBarSkin::Plate,
        TitleBarSkin::Dock,
        TitleBarSkin::Ink,
        TitleBarSkin::Whistler,
        TitleBarSkin::Longhorn,
        TitleBarSkin::Win8,
        TitleBarSkin::Breeze,
        TitleBarSkin::Ambiance,
        TitleBarSkin::Radiance,
        TitleBarSkin::Os2,
        TitleBarSkin::Custom,
        TitleBarSkin::GruvboxDark,
        TitleBarSkin::GruvboxLight,
        TitleBarSkin::Dracula,
        TitleBarSkin::SlateLight,
    ];

    /// The name the settings window shows for this skin.
    pub fn label(self) -> &'static str {
        match self {
            TitleBarSkin::Win9x => "Windows 9X",
            TitleBarSkin::System7 => "System 7",
            TitleBarSkin::WinXp => "Windows XP",
            TitleBarSkin::Win7 => "Windows 7",
            TitleBarSkin::Win10 => "Windows 10 Light",
            TitleBarSkin::Win10Dark => "Windows 10 Dark",
            TitleBarSkin::Aqua => "Mac OS X",
            TitleBarSkin::Elementary => "elementary",
            TitleBarSkin::Gnome => "GNOME",
            TitleBarSkin::Slate => "Slate Line",
            TitleBarSkin::BeOS => "BeOS",
            TitleBarSkin::NextStep => "NeXTSTEP",
            TitleBarSkin::Win31 => "Windows 3.1",
            TitleBarSkin::Cde => "CDE",
            TitleBarSkin::Amiga => "Amiga Workbench",
            TitleBarSkin::Kde1 => "KDE 1 / 2",
            TitleBarSkin::Platinum => "Mac OS 8 / 9",
            TitleBarSkin::Vista => "Windows Vista Aero",
            TitleBarSkin::Plate => "Plate",
            TitleBarSkin::Dock => "Dock",
            TitleBarSkin::Ink => "Ink",
            TitleBarSkin::Whistler => "Windows Whistler",
            TitleBarSkin::Longhorn => "Windows Longhorn",
            TitleBarSkin::Win8 => "Windows 8",
            TitleBarSkin::Breeze => "KDE Breeze",
            TitleBarSkin::Ambiance => "Ubuntu Ambiance",
            TitleBarSkin::Radiance => "Ubuntu Radiance",
            TitleBarSkin::Os2 => "OS/2 Warp",
            TitleBarSkin::Custom => "Custom",
            TitleBarSkin::GruvboxDark => "Gruvbox Dark",
            TitleBarSkin::GruvboxLight => "Gruvbox Light",
            TitleBarSkin::Dracula => "Dracula",
            TitleBarSkin::SlateLight => "Slate Light",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TitleBarSkin::Win9x => "win9x",
            TitleBarSkin::System7 => "system7",
            TitleBarSkin::WinXp => "winxp",
            TitleBarSkin::Win7 => "win7",
            TitleBarSkin::Win10 => "win10",
            TitleBarSkin::Win10Dark => "win10_dark",
            TitleBarSkin::Aqua => "aqua",
            TitleBarSkin::Elementary => "elementary",
            TitleBarSkin::Gnome => "gnome",
            TitleBarSkin::Slate => "slate",
            TitleBarSkin::BeOS => "beos",
            TitleBarSkin::NextStep => "nextstep",
            TitleBarSkin::Win31 => "win31",
            TitleBarSkin::Cde => "cde",
            TitleBarSkin::Amiga => "amiga",
            TitleBarSkin::Kde1 => "kde1",
            TitleBarSkin::Platinum => "platinum",
            TitleBarSkin::Vista => "vista",
            TitleBarSkin::Plate => "plate",
            TitleBarSkin::Dock => "dock",
            TitleBarSkin::Ink => "ink",
            TitleBarSkin::Whistler => "whistler",
            TitleBarSkin::Longhorn => "longhorn",
            TitleBarSkin::Win8 => "win8",
            TitleBarSkin::Breeze => "breeze",
            TitleBarSkin::Ambiance => "ambiance",
            TitleBarSkin::Radiance => "radiance",
            TitleBarSkin::Os2 => "os2",
            TitleBarSkin::Custom => "custom",
            TitleBarSkin::GruvboxDark => "gruvbox_dark",
            TitleBarSkin::GruvboxLight => "gruvbox_light",
            TitleBarSkin::Dracula => "dracula",
            TitleBarSkin::SlateLight => "slate_light",
        }
    }

    /// Index in the hook's skin list.
    pub fn code(self) -> i32 {
        match self {
            TitleBarSkin::Win9x => 0,
            TitleBarSkin::System7 => 1,
            TitleBarSkin::WinXp => 2,
            TitleBarSkin::Win7 => 3,
            TitleBarSkin::Win10 => 4,
            TitleBarSkin::Win10Dark => 5,
            TitleBarSkin::Aqua => 6,
            TitleBarSkin::Elementary => 7,
            TitleBarSkin::Gnome => 8,
            TitleBarSkin::Slate => 9,
            TitleBarSkin::BeOS => 10,
            TitleBarSkin::NextStep => 11,
            TitleBarSkin::Win31 => 12,
            TitleBarSkin::Cde => 13,
            TitleBarSkin::Amiga => 14,
            TitleBarSkin::Kde1 => 15,
            TitleBarSkin::Platinum => 16,
            TitleBarSkin::Vista => 17,
            TitleBarSkin::Plate => 18,
            TitleBarSkin::Dock => 19,
            TitleBarSkin::Ink => 20,
            TitleBarSkin::Whistler => 21,
            TitleBarSkin::Longhorn => 22,
            TitleBarSkin::Win8 => 23,
            TitleBarSkin::Breeze => 24,
            TitleBarSkin::Ambiance => 25,
            TitleBarSkin::Radiance => 26,
            TitleBarSkin::Os2 => 27,
            TitleBarSkin::Custom => 28,
            TitleBarSkin::GruvboxDark => 29,
            TitleBarSkin::GruvboxLight => 30,
            TitleBarSkin::Dracula => 31,
            TitleBarSkin::SlateLight => 32,
        }
    }

    /// The skin at a settings choice number.
    pub fn from_choice(value: i32) -> TitleBarSkin {
        if value < 0 {
            return TitleBarSkin::default();
        }
        Self::ALL.get(value as usize).copied().unwrap_or_default()
    }
}

/// The button glyph style of the custom title bar skin. The numbers match
/// skins/custom.rs.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarGlyphs {
    #[default]
    Lines,
    Bold,
    Classic,
    Triangles,
}

impl TitleBarGlyphs {
    pub const ALL: [TitleBarGlyphs; 4] = [
        TitleBarGlyphs::Lines,
        TitleBarGlyphs::Bold,
        TitleBarGlyphs::Classic,
        TitleBarGlyphs::Triangles,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TitleBarGlyphs::Lines => "Lines",
            TitleBarGlyphs::Bold => "Bold",
            TitleBarGlyphs::Classic => "Classic",
            TitleBarGlyphs::Triangles => "Triangles",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TitleBarGlyphs::Lines => "lines",
            TitleBarGlyphs::Bold => "bold",
            TitleBarGlyphs::Classic => "classic",
            TitleBarGlyphs::Triangles => "triangles",
        }
    }

    /// Index in the hook's glyph style list.
    pub fn code(self) -> i32 {
        match self {
            TitleBarGlyphs::Lines => 0,
            TitleBarGlyphs::Bold => 1,
            TitleBarGlyphs::Classic => 2,
            TitleBarGlyphs::Triangles => 3,
        }
    }

    pub fn from_choice(value: i32) -> TitleBarGlyphs {
        if value < 0 {
            return TitleBarGlyphs::default();
        }
        Self::ALL.get(value as usize).copied().unwrap_or_default()
    }
}

/// When the custom title bar buttons show their glyphs.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarGlyphMode {
    #[default]
    Always,
    Hover,
    None,
}

impl TitleBarGlyphMode {
    pub fn word(self) -> &'static str {
        match self {
            TitleBarGlyphMode::Always => "always",
            TitleBarGlyphMode::Hover => "hover",
            TitleBarGlyphMode::None => "none",
        }
    }

    /// Index in the hook's glyph mode list.
    pub fn code(self) -> i32 {
        match self {
            TitleBarGlyphMode::Always => 0,
            TitleBarGlyphMode::Hover => 1,
            TitleBarGlyphMode::None => 2,
        }
    }

    pub fn from_choice(value: i32) -> TitleBarGlyphMode {
        match value {
            1 => TitleBarGlyphMode::Hover,
            2 => TitleBarGlyphMode::None,
            _ => TitleBarGlyphMode::Always,
        }
    }
}

/// Where the title text sits in the custom title bar caption.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleAlign {
    #[default]
    Left,
    Center,
}

impl TitleAlign {
    pub fn label(self) -> &'static str {
        match self {
            TitleAlign::Left => "Left",
            TitleAlign::Center => "Centered",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TitleAlign::Left => "left",
            TitleAlign::Center => "center",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            TitleAlign::Left => 0,
            TitleAlign::Center => 1,
        }
    }

    pub fn from_choice(value: i32) -> TitleAlign {
        if value == 1 {
            TitleAlign::Center
        } else {
            TitleAlign::Left
        }
    }
}

/// The side of the caption where the custom title bar buttons sit.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ButtonSide {
    #[default]
    Right,
    Left,
}

impl ButtonSide {
    pub fn label(self) -> &'static str {
        match self {
            ButtonSide::Right => "Right side",
            ButtonSide::Left => "Left side",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            ButtonSide::Right => "right",
            ButtonSide::Left => "left",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            ButtonSide::Right => 0,
            ButtonSide::Left => 1,
        }
    }

    pub fn from_choice(value: i32) -> ButtonSide {
        if value == 1 {
            ButtonSide::Left
        } else {
            ButtonSide::Right
        }
    }
}

/// The look of the custom title bar buttons: full boxes, round stop lights,
/// small square buttons or vertical bars that hang from the top edge.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ButtonStyle {
    #[default]
    Box,
    Lights,
    Squares,
    Bars,
}

impl ButtonStyle {
    pub fn label(self) -> &'static str {
        match self {
            ButtonStyle::Box => "Box buttons",
            ButtonStyle::Lights => "Stop lights",
            ButtonStyle::Squares => "Squares",
            ButtonStyle::Bars => "Vertical bars",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            ButtonStyle::Box => "box",
            ButtonStyle::Lights => "lights",
            ButtonStyle::Squares => "squares",
            ButtonStyle::Bars => "bars",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            ButtonStyle::Box => 0,
            ButtonStyle::Lights => 1,
            ButtonStyle::Squares => 2,
            ButtonStyle::Bars => 3,
        }
    }

    pub fn from_choice(value: i32) -> ButtonStyle {
        match value {
            1 => ButtonStyle::Lights,
            2 => ButtonStyle::Squares,
            3 => ButtonStyle::Bars,
            _ => ButtonStyle::Box,
        }
    }
}

/// The direction of the custom title bar color gradient.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarGradient {
    #[default]
    None,
    Horizontal,
    Vertical,
}

impl TitleBarGradient {
    pub fn label(self) -> &'static str {
        match self {
            TitleBarGradient::None => "Solid color",
            TitleBarGradient::Horizontal => "Left to right",
            TitleBarGradient::Vertical => "Top to bottom",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TitleBarGradient::None => "none",
            TitleBarGradient::Horizontal => "horizontal",
            TitleBarGradient::Vertical => "vertical",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            TitleBarGradient::None => 0,
            TitleBarGradient::Horizontal => 1,
            TitleBarGradient::Vertical => 2,
        }
    }

    pub fn from_choice(value: i32) -> TitleBarGradient {
        match value {
            1 => TitleBarGradient::Horizontal,
            2 => TitleBarGradient::Vertical,
            _ => TitleBarGradient::None,
        }
    }
}

/// The tab shape of the custom title bar: full width, or a tab on one side
/// with the rest of the top strip made transparent.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarTab {
    #[default]
    None,
    Left,
    Right,
}

impl TitleBarTab {
    pub fn label(self) -> &'static str {
        match self {
            TitleBarTab::None => "Full width",
            TitleBarTab::Left => "Tab on left",
            TitleBarTab::Right => "Tab on right",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TitleBarTab::None => "none",
            TitleBarTab::Left => "left",
            TitleBarTab::Right => "right",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            TitleBarTab::None => 0,
            TitleBarTab::Left => 1,
            TitleBarTab::Right => 2,
        }
    }

    pub fn from_choice(value: i32) -> TitleBarTab {
        match value {
            1 => TitleBarTab::Left,
            2 => TitleBarTab::Right,
            _ => TitleBarTab::None,
        }
    }
}

/// The surface finish of the custom title bar: plain, glass or frosted.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarSurface {
    #[default]
    Solid,
    Glass,
    Frosted,
}

impl TitleBarSurface {
    pub fn label(self) -> &'static str {
        match self {
            TitleBarSurface::Solid => "Solid",
            TitleBarSurface::Glass => "Glass",
            TitleBarSurface::Frosted => "Frosted",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TitleBarSurface::Solid => "solid",
            TitleBarSurface::Glass => "glass",
            TitleBarSurface::Frosted => "frosted",
        }
    }

    pub fn code(self) -> i32 {
        match self {
            TitleBarSurface::Solid => 0,
            TitleBarSurface::Glass => 1,
            TitleBarSurface::Frosted => 2,
        }
    }

    pub fn from_choice(value: i32) -> TitleBarSurface {
        match value {
            1 => TitleBarSurface::Glass,
            2 => TitleBarSurface::Frosted,
            _ => TitleBarSurface::Solid,
        }
    }
}

/// What a double click on a window title bar does.
#[derive(Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TitleBarDoubleClick {
    #[default]
    Maximize,
    Rollup,
    Minimize,
    Nothing,
}

impl TitleBarDoubleClick {
    pub const ALL: [TitleBarDoubleClick; 4] = [
        TitleBarDoubleClick::Maximize,
        TitleBarDoubleClick::Rollup,
        TitleBarDoubleClick::Minimize,
        TitleBarDoubleClick::Nothing,
    ];

    pub fn label(self) -> &'static str {
        match self {
            TitleBarDoubleClick::Maximize => "Maximize or restore",
            TitleBarDoubleClick::Rollup => "Roll up",
            TitleBarDoubleClick::Minimize => "Minimize",
            TitleBarDoubleClick::Nothing => "Nothing",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            TitleBarDoubleClick::Maximize => "maximize",
            TitleBarDoubleClick::Rollup => "rollup",
            TitleBarDoubleClick::Minimize => "minimize",
            TitleBarDoubleClick::Nothing => "nothing",
        }
    }

    /// Index in the hook's double-click list.
    pub fn code(self) -> i32 {
        match self {
            TitleBarDoubleClick::Maximize => 0,
            TitleBarDoubleClick::Rollup => 1,
            TitleBarDoubleClick::Minimize => 2,
            TitleBarDoubleClick::Nothing => 3,
        }
    }

    pub fn from_choice(value: i32) -> TitleBarDoubleClick {
        match value {
            1 => TitleBarDoubleClick::Rollup,
            2 => TitleBarDoubleClick::Minimize,
            3 => TitleBarDoubleClick::Nothing,
            _ => TitleBarDoubleClick::Maximize,
        }
    }
}

/// The button orders the custom title bar offers, as config words and labels.
pub const TITLEBAR_BUTTON_ORDERS: [(&str, &str); 6] = [
    ("min,max,close", "Minimize, Maximize, Close"),
    ("min,close,max", "Minimize, Close, Maximize"),
    ("max,min,close", "Maximize, Minimize, Close"),
    ("max,close,min", "Maximize, Close, Minimize"),
    ("close,min,max", "Close, Minimize, Maximize"),
    ("close,max,min", "Close, Maximize, Minimize"),
];

/// The place of a button order in TITLEBAR_BUTTON_ORDERS. Names may be short
/// (min, max, close) or full (minimize, maximize, close), with commas or
/// spaces between them. An unknown order is the Windows order.
pub fn titlebar_button_order_index(order: &str) -> i32 {
    let mut parts: Vec<&str> = Vec::new();
    for part in order.split(|c: char| c == ',' || c.is_whitespace()) {
        let p = part.trim().to_lowercase();
        let short = match p.as_str() {
            "min" | "minimize" | "minimise" => "min",
            "max" | "maximize" | "maximise" => "max",
            "close" => "close",
            _ => continue,
        };
        if !parts.contains(&short) {
            parts.push(short);
        }
    }
    for name in ["min", "max", "close"] {
        if !parts.contains(&name) {
            parts.push(name);
        }
    }
    let joined = parts.join(",");
    TITLEBAR_BUTTON_ORDERS
        .iter()
        .position(|(word, _)| *word == joined)
        .unwrap_or(0) as i32
}

/// The parts a custom title bar can hold, as config words and labels.
pub const TITLEBAR_PARTS: [(&str, &str); 10] = [
    ("title", "Title"),
    ("min", "Minimize"),
    ("max", "Maximize"),
    ("close", "Close"),
    ("pin", "Pin"),
    ("rollup", "Roll up"),
    ("icon", "App icon"),
    ("menu", "Menu"),
    ("help", "Help"),
    ("below", "Always below"),
];

/// The config word of a title bar part, or empty for an unknown word.
pub fn clean_titlebar_part(word: &str) -> &'static str {
    match word.trim().to_lowercase().as_str() {
        "title" => "title",
        "min" | "minimize" | "minimise" => "min",
        "max" | "maximize" | "maximise" => "max",
        "close" => "close",
        "pin" | "pinned" => "pin",
        "rollup" | "roll-up" | "roll_up" | "shade" => "rollup",
        "icon" | "app" | "appicon" | "app_icon" => "icon",
        "menu" | "windowmenu" | "window_menu" | "sysmenu" => "menu",
        "help" => "help",
        "below" | "bottom" | "alwaysbelow" | "always_below" => "below",
        _ => "",
    }
}

/// Make the three title bar zones clean: known parts only, each part once,
/// and the close button always present.
pub fn clean_titlebar_layout(
    left: &[String],
    center: &[String],
    right: &[String],
) -> [Vec<String>; 3] {
    let mut out: [Vec<String>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut seen: Vec<&str> = Vec::new();
    for (i, zone) in [left, center, right].iter().enumerate() {
        for word in zone.iter() {
            let part = clean_titlebar_part(word);
            if part.is_empty() || seen.contains(&part) {
                continue;
            }
            seen.push(part);
            out[i].push(part.to_string());
        }
    }
    if !seen.contains(&"close") {
        out[2].push("close".to_string());
    }
    out
}

/// The fonts the custom title bar can use. The numbers match skins/custom.rs.
pub const TITLEBAR_FONTS: [&str; 4] = ["Segoe UI", "Arial", "Tahoma", "Verdana"];

/// The place of a font name in `TITLEBAR_FONTS`; an unknown name is Segoe UI.
pub fn titlebar_font_index(name: &str) -> i32 {
    TITLEBAR_FONTS
        .iter()
        .position(|f| f.eq_ignore_ascii_case(name.trim()))
        .unwrap_or(0) as i32
}

/// The custom title bar skin: colors, sizes, title font, button glyphs,
/// placement, gradient and tab shape. The config file keeps the current look,
/// so it is saved with a layout. Saved looks live in the title bars folder,
/// one file per name.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct TitleBarCustomCfg {
    pub caption: String,
    pub caption_inactive: String,
    pub text: String,
    pub text_inactive: String,
    pub border: String,
    pub button: String,
    pub glyph: String,
    pub close: String,
    pub close_glyph: String,
    /// The second caption color of a gradient.
    pub caption_end: String,
    pub caption_end_inactive: String,
    /// The colors of the stop light buttons and the vertical bars: minimize,
    /// maximize, close.
    pub light_min: String,
    pub light_max: String,
    pub light_close: String,
    /// Caption height in logical pixels, 18 to 48.
    pub height: i32,
    /// Frame thickness in logical pixels, 1 to 4.
    pub thickness: i32,
    /// Title font: Segoe UI, Arial, Tahoma or Verdana.
    pub font: String,
    pub bold: bool,
    pub glyphs: TitleBarGlyphs,
    /// Show button glyphs always, only on hover, or not at all.
    pub glyph_mode: TitleBarGlyphMode,
    /// The title bar layout: parts in the left, center and right zones. None
    /// in an older file, which set title_align, button_side and button_order.
    pub layout_left: Option<Vec<String>>,
    pub layout_center: Option<Vec<String>>,
    pub layout_right: Option<Vec<String>>,
    /// Older files: title on the left or centered.
    pub title_align: TitleAlign,
    /// Older files: buttons on the right side or the left side.
    pub button_side: ButtonSide,
    /// Older files: button order, left to right.
    pub button_order: String,
    /// Box buttons, round stop lights, small square buttons or vertical bars.
    pub button_style: ButtonStyle,
    /// False draws the glyphs directly on the caption, with no button box.
    pub button_bg: bool,
    /// Solid caption or a gradient left to right or top to bottom.
    pub gradient: TitleBarGradient,
    /// Plain, glass or frosted surface finish on the caption.
    pub surface: TitleBarSurface,
    /// Full width caption, or a tab on the left or the right.
    pub tab: TitleBarTab,
    /// Round the window's corners by this many logical pixels, 0 to 24.
    pub corner_radius: i32,
    /// Per-corner rounding, logical pixels. None uses `corner_radius`.
    pub corner_radius_top_left: Option<i32>,
    pub corner_radius_top_right: Option<i32>,
    pub corner_radius_bottom_left: Option<i32>,
    pub corner_radius_bottom_right: Option<i32>,
    /// True: draw a shadow under the title text.
    pub title_shadow: bool,
    /// True: a click on the app icon opens the window menu.
    pub icon_menu: bool,
    /// Button width in logical pixels, 24 to 80.
    pub button_width: i32,
    /// Empty space between buttons in logical pixels, 0 to 16.
    pub button_gap: i32,
    /// Button color on hover.
    pub hover: String,
    /// Button color while pressed.
    pub pressed: String,
    /// True: the window frame uses the accent color when the window is active.
    pub accent_border: bool,
    /// True: a thin accent line runs along the top of the caption or tab.
    pub accent_line: bool,
    /// True: the title text uses the accent color when the window is active.
    pub accent_title: bool,
    /// True: the button hover fill uses the accent color.
    pub accent_hover: bool,
}

impl Default for TitleBarCustomCfg {
    fn default() -> Self {
        TitleBarCustomCfg {
            caption: "#252A30".to_string(),
            caption_inactive: "#20252A".to_string(),
            text: "#FFFFFF".to_string(),
            text_inactive: "#8D99A6".to_string(),
            border: "#3A424B".to_string(),
            button: "#2E353D".to_string(),
            glyph: "#DBE3EB".to_string(),
            close: "#C4423A".to_string(),
            close_glyph: "#FFFFFF".to_string(),
            caption_end: "#3A444F".to_string(),
            caption_end_inactive: "#2A3138".to_string(),
            light_min: "#FEBC2E".to_string(),
            light_max: "#28C840".to_string(),
            light_close: "#FF5F57".to_string(),
            height: 29,
            thickness: 1,
            font: "Segoe UI".to_string(),
            bold: true,
            glyphs: TitleBarGlyphs::Lines,
            glyph_mode: TitleBarGlyphMode::Always,
            layout_left: None,
            layout_center: None,
            layout_right: None,
            title_align: TitleAlign::Left,
            button_side: ButtonSide::Right,
            button_order: "min,max,close".to_string(),
            button_style: ButtonStyle::Box,
            button_bg: true,
            gradient: TitleBarGradient::None,
            surface: TitleBarSurface::Solid,
            tab: TitleBarTab::None,
            corner_radius: 0,
            corner_radius_top_left: None,
            corner_radius_top_right: None,
            corner_radius_bottom_left: None,
            corner_radius_bottom_right: None,
            title_shadow: false,
            icon_menu: true,
            button_width: 44,
            button_gap: 0,
            hover: "#3D4852".to_string(),
            pressed: "#1B2026".to_string(),
            accent_border: false,
            accent_line: false,
            accent_title: false,
            accent_hover: false,
        }
    }
}

impl TitleBarCustomCfg {
    /// The four corner radii: top left, top right, bottom left, bottom right.
    /// A corner with no value of its own uses `corner_radius`.
    pub fn corner_radii(&self) -> [i32; 4] {
        let base = self.corner_radius.clamp(0, TITLEBAR_RADIUS_MAX);
        [
            self.corner_radius_top_left.unwrap_or(base),
            self.corner_radius_top_right.unwrap_or(base),
            self.corner_radius_bottom_left.unwrap_or(base),
            self.corner_radius_bottom_right.unwrap_or(base),
        ]
        .map(|v| v.clamp(0, TITLEBAR_RADIUS_MAX))
    }

    /// True when the look keeps the three-zone layout keys.
    pub fn has_layout_keys(&self) -> bool {
        self.layout_left.is_some() || self.layout_center.is_some() || self.layout_right.is_some()
    }

    /// The three zones of the title bar: left, center and right. New files
    /// keep them in `layout_left`, `layout_center` and `layout_right`. Older
    /// files keep a title alignment, a button side and a button order; those
    /// read as a layout here.
    pub fn layout(&self) -> [Vec<String>; 3] {
        if self.has_layout_keys() {
            return clean_titlebar_layout(
                self.layout_left.as_deref().unwrap_or(&[]),
                self.layout_center.as_deref().unwrap_or(&[]),
                self.layout_right.as_deref().unwrap_or(&[]),
            );
        }
        let mut order: Vec<String> = TITLEBAR_BUTTON_ORDERS
            [titlebar_button_order_index(&self.button_order).clamp(0, 5) as usize]
            .0
            .split(',')
            .map(|s| s.to_string())
            .collect();
        let (left, center, right) = match (self.button_side, self.title_align) {
            (ButtonSide::Left, TitleAlign::Center) => {
                (order, vec!["title".to_string()], Vec::new())
            }
            (ButtonSide::Left, TitleAlign::Left) => {
                order.push("title".to_string());
                (order, Vec::new(), Vec::new())
            }
            (ButtonSide::Right, TitleAlign::Center) => {
                (Vec::new(), vec!["title".to_string()], order)
            }
            (ButtonSide::Right, TitleAlign::Left) => (vec!["title".to_string()], Vec::new(), order),
        };
        clean_titlebar_layout(&left, &center, &right)
    }
}

/// The title bar skin: another look for the frames of other windows, from the
/// top-level `[titlebar]` table. The on/off switch and the skin are saved with
/// each layout. The blacklist is shared: it applies on every layout while a
/// skin is on.
#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct TitleBarCfg {
    pub enabled: bool,
    pub skin: TitleBarSkin,
    /// Programs to leave as they are, by their .exe name. Shared by layouts.
    pub blacklist: Vec<String>,
    /// The look of the "custom" skin. Shared by layouts.
    pub custom: TitleBarCustomCfg,
    /// What a double click on a title bar does.
    pub double_click: TitleBarDoubleClick,
}

impl Default for TitleBarCfg {
    fn default() -> Self {
        TitleBarCfg {
            enabled: false,
            skin: TitleBarSkin::Win9x,
            blacklist: Vec::new(),
            custom: TitleBarCustomCfg::default(),
            double_click: TitleBarDoubleClick::Maximize,
        }
    }
}

/// A program name in the title bar blacklist: lower case, with `.exe`.
pub fn clean_exe_name(name: &str) -> String {
    let name = name.trim().to_lowercase();
    if name.is_empty() || name.ends_with(".exe") {
        name
    } else {
        format!("{name}.exe")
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
    pub media: MediaCfg,
    pub volume: VolumeCfg,
    pub weather: WeatherCfg,
    pub pet: PetCfg,
    pub monitor: crate::monitor::Parts,
    pub desktops: DesktopsCfg,
    pub showdesktop: ShowDesktopCfg,
    pub keepawake: CellCfg,
    pub keyboard: CellCfg,
    pub calendar: CellCfg,
    pub recycle: CellCfg,
    pub wallpaper: CellCfg,
    pub stopwatch: CellCfg,
    pub notes: CellCfg,
    pub clipboard: CellCfg,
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
            "media" => self.media.style,
            "volume" => self.volume.style,
            "weather" => self.weather.style,
            "pet" => self.pet.style,
            "title" => self.title.style,
            "monitor" => self.monitor.style,
            "desktops" => self.desktops.style,
            "showdesktop" => self.showdesktop.style,
            "keepawake" => self.keepawake.style,
            "keyboard" => self.keyboard.style,
            "calendar" => self.calendar.style,
            "recycle" => self.recycle.style,
            "wallpaper" => self.wallpaper.style,
            "stopwatch" => self.stopwatch.style,
            "notes" => self.notes.style,
            "clipboard" => self.clipboard.style,
            "clock" => {
                if self.clock.sunken {
                    FrameStyle::Sunken
                } else {
                    self.clock.style
                }
            }
            _ => FrameStyle::Flat,
        }
    }

    /// The color text of a module's cell, from its `[bar.<module>]` table.
    /// None for a module with no color setting. `tint` and the settings
    /// window's color picker share this list, so a new module adds one line
    /// here.
    pub fn module_background(&self, kind: &str) -> Option<&str> {
        Some(match kind {
            "launcher" => self.launcher.background.as_str(),
            "tasks" => self.tasks.background.as_str(),
            "tray" => self.tray.background.as_str(),
            "clock" => self.clock.background.as_str(),
            "system" => self.system.background.as_str(),
            "title" => self.title.background.as_str(),
            "media" => self.media.background.as_str(),
            "volume" => self.volume.background.as_str(),
            "weather" => self.weather.background.as_str(),
            "pet" => self.pet.background.as_str(),
            "showdesktop" => self.showdesktop.background.as_str(),
            "keepawake" => self.keepawake.background.as_str(),
            "desktops" => self.desktops.background.as_str(),
            "monitor" => self.monitor.background.as_str(),
            "keyboard" => self.keyboard.background.as_str(),
            "calendar" => self.calendar.background.as_str(),
            "recycle" => self.recycle.background.as_str(),
            "wallpaper" => self.wallpaper.background.as_str(),
            "stopwatch" => self.stopwatch.background.as_str(),
            "notes" => self.notes.background.as_str(),
            "clipboard" => self.clipboard.background.as_str(),
            _ => return None,
        })
    }

    /// The color behind a module, when the module's own setting gives one.
    /// An empty setting means the bar's color shows through.
    pub fn tint(&self, kind: &str) -> Option<(u8, u8, u8)> {
        let text = self.module_background(kind)?;
        if text.trim().is_empty() {
            None
        } else {
            parse_color(text)
        }
    }

    /// The alpha of the bar itself: 255 when the desktop must not show through,
    /// 0 for a clear bar, which uses no color at all. A glass bar keeps most of
    /// its color, so the desktop shows softly through it; a frosted bar keeps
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
            p.radius_top_left = p.radius_top_left.map(|v| v.clamp(0, RADIUS_MAX));
            p.radius_top_right = p.radius_top_right.map(|v| v.clamp(0, RADIUS_MAX));
            p.radius_bottom_left = p.radius_bottom_left.map(|v| v.clamp(0, RADIUS_MAX));
            p.radius_bottom_right = p.radius_bottom_right.map(|v| v.clamp(0, RADIUS_MAX));
            p.opacity = p.opacity.clamp(20, 100);
        }
        let p = &mut self.panel;
        self.launcher.max_rows = self.launcher.max_rows.clamp(3, 40);
        self.launcher.outline = self.launcher.outline.clamp(0, 2);
        if !self.launcher.sections.is_empty() {
            let layout = self.launcher.section_layout();
            if layout.custom {
                self.launcher.sections = launcher_layout_entries(&layout.rects);
            } else {
                self.launcher.sections.clear();
            }
        }
        self.tasks.spacing = self.tasks.spacing.clamp(0, 24);
        self.tasks.icon_size = self.tasks.icon_size.clamp(0, 32);
        self.tasks.quick_launch_width = self.tasks.quick_launch_width.clamp(0, 10_000);
        self.volume.steps = self.volume.steps.clamp(1, 10);
        if self.weather.city.trim().is_empty() {
            self.weather.city = WeatherCfg::default().city;
        }
        // A read every few seconds would only cost network and power.
        self.weather.refresh = self.weather.refresh.clamp(5, 1440);
        if self.pet.name.trim().is_empty() {
            self.pet.name = PetCfg::default().name;
        }
        if parse_color(&p.background).is_none() {
            crate::warn!("bad background color \"{}\"; using default", p.background);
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
                    spacer: i.module == "spacer",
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

/// One time-of-day row, from a top-level `[[schedule]]` table: load a layout
/// at a set time each day.
#[derive(Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct ScheduleEntry {
    /// The time of day, "HH:MM" on the 24-hour clock.
    pub time: String,
    /// The name of a saved layout or a built-in layout.
    pub layout: String,
    /// True for a built-in layout, false for a saved layout.
    pub builtin: bool,
    /// The Windows mode for this time: "dark", "light", "windows" (the
    /// mode Windows has now) or "layout" (the mode the layout asks for).
    /// The first three override the layout's own mode.
    pub mode: String,
}

/// The choice index of a schedule mode: 0 dark, 1 light, 2 Windows, 3 layout.
pub fn schedule_mode_index(mode: &str) -> i32 {
    match mode.trim().to_ascii_lowercase().as_str() {
        "dark" => 0,
        "light" => 1,
        "windows" => 2,
        _ => 3,
    }
}

/// The config word of a schedule mode choice.
pub fn schedule_mode_word(index: i32) -> &'static str {
    match index {
        0 => "dark",
        1 => "light",
        2 => "windows",
        _ => "layout",
    }
}

/// Read a time of day as "HH:MM" on the 24-hour clock. "8:05" is accepted
/// too and reads as 08:05.
pub fn parse_schedule_time(text: &str) -> Option<(u8, u8)> {
    let text = text.trim();
    let (h, m) = text.split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    if !h.bytes().all(|b| b.is_ascii_digit()) || !m.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let h: u8 = h.parse().ok()?;
    let m: u8 = m.parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some((h, m))
}

/// Write a time of day as "HH:MM".
pub fn format_schedule_time(h: u8, m: u8) -> String {
    format!("{h:02}:{m:02}")
}

/// Make the schedule rows clean: drop rows with a bad time or no layout,
/// write each time as "HH:MM", keep the last row for a time, and sort the
/// rows by time.
pub fn normalize_schedule(rows: &[ScheduleEntry]) -> Vec<ScheduleEntry> {
    let mut out: Vec<ScheduleEntry> = Vec::new();
    for row in rows {
        let Some((h, m)) = parse_schedule_time(&row.time) else {
            continue;
        };
        let layout = row.layout.trim();
        if layout.is_empty() {
            continue;
        }
        let entry = ScheduleEntry {
            time: format_schedule_time(h, m),
            layout: layout.to_string(),
            builtin: row.builtin,
            mode: schedule_mode_word(schedule_mode_index(&row.mode)).to_string(),
        };
        if let Some(pos) = out.iter().position(|r| r.time == entry.time) {
            out[pos] = entry;
        } else {
            out.push(entry);
        }
    }
    out.sort_by(|a, b| a.time.cmp(&b.time));
    out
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
    /// The pet's kind and name, from the top-level `[pet]` table. The pet
    /// belongs to the whole program, so every pet module shows the same pet.
    pub pet: PetSharedCfg,
    /// The clipboard limits, from the top-level `[clipboard]` table.
    pub clipboard: ClipboardCfg,
    /// The media source, from the top-level `[media]` table. Every media
    /// module, on every bar, shows the same song from it.
    pub media: MediaSharedCfg,
    /// The wallpaper, from the top-level `[wallpaper]` table. It belongs to the
    /// whole program, not to one bar.
    pub wallpaper: WallpaperCfg,
    /// The keys that open the launcher and the settings window, from the
    /// top-level `[keys]` table.
    pub keys: KeysCfg,
    /// The mouse wheel and volume display options, from the top-level
    /// `[volume]` table. They belong to the whole program.
    pub volume: VolumeOptionsCfg,
    /// The window drop areas, from the top-level `[drop_zones]` tables. They
    /// belong to the whole program and start off.
    pub drop_zones: DropZonesCfg,
    /// Automatic updates from GitHub releases, from the top-level `[update]`
    /// table.
    pub update: UpdateCfg,
    /// The world clocks of the calendar panel, from the top-level
    /// `[world_clocks]` table. They belong to the whole program.
    pub world_clocks: WorldClocksCfg,
    /// The icon style and where it applies, from the top-level `[icons]`
    /// table.
    pub icons: IconsCfg,
    /// Timer and alarm notices, from the top-level `[alerts]` table.
    pub alerts: AlertsCfg,
    /// Windows light and dark mode, from the top-level `[theme]` table.
    pub theme: ThemeCfg,
    /// Times of day that load a layout, from the top-level `[[schedule]]`
    /// tables. The schedule belongs to the whole program, so loading a layout
    /// does not change it.
    #[serde(rename = "schedule")]
    pub schedule: Vec<ScheduleEntry>,
    /// The mouse pointer set, from the top-level `[cursors]` table. It is
    /// saved with each layout.
    pub cursors: CursorCfg,
    /// The window title bar skin, from the top-level `[titlebar]` table.
    pub titlebar: TitleBarCfg,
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
                    provider: bar.weather.provider,
                    alerts: bar.weather.alerts,
                    auto_location: bar.weather.auto_location,
                    locations: bar.weather.locations.clone(),
                };
            }
        }
        // Before the shared `[pet]` table, each bar kept its own copy of the
        // name. The first bar that shows the pet says what the file means.
        if !text.lines().any(|l| l.trim() == "[pet]") {
            let first = cfg.bars.iter().position(|b| b.shows("pet")).unwrap_or(0);
            if let Some(bar) = cfg.bars.get(first) {
                cfg.pet = PetSharedCfg {
                    kind: bar.pet.kind,
                    name: bar.pet.name.clone(),
                    size: bar.pet.size,
                    needs: bar.pet.needs,
                };
            }
        }
        // Before the shared `[media]` table, each bar kept its own source.
        // The first bar that shows the media module says what the file means.
        if !text.lines().any(|l| l.trim() == "[media]") {
            let first = cfg.bars.iter().position(|b| b.shows("media")).unwrap_or(0);
            if let Some(bar) = cfg.bars.get(first) {
                cfg.media.source = bar.media.source;
            }
        }
        Ok(cfg)
    }

    /// True when the active paired layout must change to match the Windows
    /// mode. The bar colors follow the Windows mode (the taskbar's side), and
    /// the title bar skin follows the app mode. Returns true when a value
    /// changed.
    pub fn apply_pair_side(&mut self, system_light: bool, apps_light: bool) -> bool {
        if !self.theme.follows_pair() {
            return false;
        }
        let Some(pair) = builtin_pair(&self.theme.pair) else {
            return false;
        };
        let (Ok(dark), Ok(light)) = (Config::parse(pair.dark), Config::parse(pair.light)) else {
            return false;
        };
        let bar = if system_light { &light } else { &dark };
        let title = if apps_light { &light } else { &dark };
        let mut changed = false;
        for (i, bar_cfg) in self.bars.iter_mut().enumerate() {
            let Some(src) = bar.bars.get(i).or_else(|| bar.bars.first()) else {
                continue;
            };
            if bar_cfg.panel.background != src.panel.background {
                bar_cfg.panel.background = src.panel.background.clone();
                changed = true;
            }
            if bar_cfg.panel.text_color != src.panel.text_color {
                bar_cfg.panel.text_color = src.panel.text_color.clone();
                changed = true;
            }
        }
        // A pair whose halves draw icons differently switches them with the
        // bar: Gruvbox dark uses warm gray and cream, the light half dark gray
        // and tan. A style the user chose stays.
        let own_icons = self.icons == dark.icons || self.icons == light.icons;
        if dark.icons != light.icons && own_icons && self.icons != bar.icons {
            self.icons = bar.icons.clone();
            changed = true;
        }
        if self.titlebar.skin != title.titlebar.skin {
            self.titlebar.skin = title.titlebar.skin;
            changed = true;
        }
        // The accent color follows the pair too: a light half can use a darker
        // shade of the same accent for its light backgrounds.
        if self.theme.accent != title.theme.accent {
            self.theme.accent = title.theme.accent.clone();
            changed = true;
        }
        // A pair with the custom title bar (Island) also brings that half's
        // custom colors and size.
        if self.titlebar.skin == TitleBarSkin::Custom
            && self.titlebar.custom != title.titlebar.custom
        {
            self.titlebar.custom = title.titlebar.custom.clone();
            changed = true;
        }
        // The wallpaper follows the pair too, as long as it is still one of
        // the pair's own built-in wallpapers. A picture the user chose stays.
        let target = if system_light {
            pair.light_style
        } else {
            pair.dark_style
        };
        let own = self.wallpaper.mode == WallpaperMode::Picture
            && (self.wallpaper.preset == pair.dark_style
                || self.wallpaper.preset == pair.light_style);
        if own && self.wallpaper.preset != target {
            self.wallpaper.preset = target.to_string();
            changed = true;
        }
        changed
    }

    /// The Windows mode this layout uses. Some(true) is light and Some(false)
    /// is dark: loading the layout sets Windows to that mode. None means the
    /// layout follows Windows mode between its pair's dark and light halves.
    pub fn layout_windows_mode(&self) -> Option<bool> {
        if self.theme.follows_pair() {
            return None;
        }
        match self.theme.windows_mode.as_str() {
            "light" => Some(true),
            "dark" => Some(false),
            // No choice yet: the mode of the first bar's look. A light bar is
            // light mode; a dark bar is dark mode.
            _ => Some(self.look_is_light()),
        }
    }

    /// True when the first bar's background is light.
    fn look_is_light(&self) -> bool {
        self.bars
            .first()
            .and_then(|b| parse_color(&b.panel.background))
            .map(|(r, g, b)| relative_luminance(r, g, b) >= 0.4)
            .unwrap_or(false)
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
        // An island sits closer to its edge than a dock. The bar's thickness
        // sets only the open row, so a bar made an island with the first
        // island capsule thickness (32) goes back to the default thickness.
        let mut island_fix: Vec<usize> = Vec::new();
        for (i, bar) in cfg.bars.iter_mut().enumerate() {
            if bar.panel.mode != Mode::Island {
                continue;
            }
            let d = PanelCfg::default();
            let mut changed = false;
            if bar.panel.dock_margin == d.dock_margin {
                bar.panel.dock_margin = ISLAND_MARGIN;
                changed = true;
            }
            if bar.panel.thickness == ISLAND_CAPSULE && bar.panel.dock_margin == ISLAND_MARGIN {
                bar.panel.thickness = d.thickness;
                changed = true;
            }
            if changed {
                island_fix.push(i);
            }
        }
        let before: Vec<Edge> = cfg.bars.iter().map(|b| b.panel.edge).collect();
        cfg.validate();
        if fixed != text {
            if let Err(e) = std::fs::write(path, &fixed) {
                crate::warn!("could not save {}: {e}", path.display());
            }
        }
        // A bar that had to move to another edge is written down too, so the
        // file says where the bar is.
        for (i, bar) in cfg.bars.iter().enumerate() {
            if before.get(i) != Some(&bar.panel.edge) {
                let value = toml_string(bar.panel.edge.word());
                if let Err(e) = set_bar_key(path, i, "panel", "edge", &value) {
                    crate::warn!("could not save the edge of bar {i}: {e}");
                }
            }
        }
        for i in island_fix {
            for (key, value) in [
                ("thickness", cfg.bars[i].panel.thickness.to_string()),
                ("dock_margin", cfg.bars[i].panel.dock_margin.to_string()),
            ] {
                if let Err(e) = set_bar_key(path, i, "panel", key, &value) {
                    crate::warn!("could not save the island {key} of bar {i}: {e}");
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
        self.volume.steps = self.volume.steps.clamp(1, 10);
        clean_drop_zones(&mut self.drop_zones.zones);
        self.world_clocks.clocks = crate::world_clock::clean_clocks(&self.world_clocks.clocks);
        {
            let c = &mut self.titlebar.custom;
            c.corner_radius = c.corner_radius.clamp(0, TITLEBAR_RADIUS_MAX);
            c.corner_radius_top_left = c
                .corner_radius_top_left
                .map(|v| v.clamp(0, TITLEBAR_RADIUS_MAX));
            c.corner_radius_top_right = c
                .corner_radius_top_right
                .map(|v| v.clamp(0, TITLEBAR_RADIUS_MAX));
            c.corner_radius_bottom_left = c
                .corner_radius_bottom_left
                .map(|v| v.clamp(0, TITLEBAR_RADIUS_MAX));
            c.corner_radius_bottom_right = c
                .corner_radius_bottom_right
                .map(|v| v.clamp(0, TITLEBAR_RADIUS_MAX));
        }
        self.volume.osd_position =
            volume_osd_word(volume_osd_index(&self.volume.osd_position)).to_string();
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
        // The pet: one name for the whole program, cut to the length the
        // settings box allows, and the kind's own name when it is empty.
        self.pet.name = self.pet.name.trim().chars().take(PET_NAME_MAX).collect();
        if self.pet.name.is_empty() {
            self.pet.name = self.pet.kind.default_name().to_string();
        }
        // The clipboard: keep the two limits inside the range the menu fits.
        self.clipboard.items = self
            .clipboard
            .items
            .clamp(CLIPBOARD_ITEMS_MIN, CLIPBOARD_ITEMS_MAX);
        self.clipboard.pins = self
            .clipboard
            .pins
            .clamp(CLIPBOARD_PINS_MIN, CLIPBOARD_PINS_MAX);
        // The snooze time: a few minutes, and no more than an hour.
        self.alerts.snooze = self.alerts.snooze.clamp(1, 60);
        // The paired layout must be one of the built-in pairs, and the layout's
        // Windows mode must be one the program knows.
        self.theme.pair = self.theme.pair.trim().to_string();
        if builtin_pair(&self.theme.pair).is_none() {
            self.theme.pair.clear();
        }
        self.theme.windows_mode = self.theme.windows_mode.trim().to_ascii_lowercase();
        if !matches!(
            self.theme.windows_mode.as_str(),
            "" | "dark" | "light" | "follow"
        ) {
            self.theme.windows_mode.clear();
        }
        self.theme.accent_source = self.theme.accent_source().to_string();
        self.theme.accent = self.theme.accent.trim().to_string();
        let no_pair = self.theme.pair.is_empty();
        if no_pair && self.theme.windows_mode == "follow" {
            self.theme.windows_mode.clear();
        } else if !no_pair && self.theme.windows_mode.is_empty() {
            // Older files that name a pair follow it.
            self.theme.windows_mode = "follow".to_string();
        }
        // The wallpaper: make each field clean, and keep the screen list
        // short.
        self.wallpaper.picture = self.wallpaper.picture.trim().to_string();
        self.wallpaper.picture_folder = self.wallpaper.picture_folder.trim().to_string();
        self.wallpaper.preset = self.wallpaper.preset.trim().to_string();
        self.wallpaper.folder = self.wallpaper.folder.trim().to_string();
        self.wallpaper.interval = self.wallpaper.interval.clamp(1, 1440);
        if parse_color(&self.wallpaper.color).is_none() {
            self.wallpaper.color = WallpaperCfg::default().color;
        }
        self.cursors.scheme = self.cursors.scheme.trim().to_string();
        // The schedule belongs to the whole program: clean the times and sort
        // the rows.
        self.schedule = normalize_schedule(&self.schedule);
        let mut monitors: Vec<WallpaperMonitorCfg> = Vec::new();
        for entry in &self.wallpaper.monitors {
            if entry.monitor < 1 {
                continue;
            }
            let mut entry = entry.clone();
            entry.picture = entry.picture.trim().to_string();
            entry.preset = entry.preset.trim().to_string();
            if parse_color(&entry.color).is_none() {
                entry.color = WallpaperCfg::default().color;
            }
            if let Some(old) = monitors.iter_mut().find(|m| m.monitor == entry.monitor) {
                *old = entry;
            } else {
                monitors.push(entry);
            }
        }
        monitors.sort_by_key(|m| m.monitor);
        monitors.truncate(16);
        self.wallpaper.monitors = monitors;
        // The title bar blacklist: lower-case program names, no repeats.
        let mut blocked: Vec<String> = Vec::new();
        for name in &self.titlebar.blacklist {
            let name = clean_exe_name(name);
            if !name.is_empty() && !blocked.contains(&name) {
                blocked.push(name);
            }
        }
        blocked.truncate(200);
        self.titlebar.blacklist = blocked;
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
            bar.weather.provider = self.weather.provider;
            bar.weather.alerts = self.weather.alerts;
            bar.weather.auto_location = self.weather.auto_location;
            bar.weather.locations = self.weather.locations.clone();
            bar.pet.kind = self.pet.kind;
            bar.pet.name = self.pet.name.clone();
            bar.pet.size = self.pet.size;
            bar.pet.needs = self.pet.needs;
            bar.media.source = self.media.source;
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
/// How many earlier config files are kept beside the current one. A bad save
/// or an unwanted layout change is undone by copying a backup over the file.
const CONFIG_BACKUPS: u8 = 3;

/// Keep the file as it was before a write: the newest backup is `.bak1`, the
/// oldest `.bak3`. An unchanged file is not backed up again.
fn backup_config(path: &Path, old: &str) {
    if old.trim().is_empty() {
        return;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let backup = |i: u8| path.with_file_name(format!("{name}.bak{i}"));
    for i in (1..CONFIG_BACKUPS).rev() {
        let _ = std::fs::remove_file(backup(i + 1));
        let _ = std::fs::rename(backup(i), backup(i + 1));
    }
    if let Err(e) = std::fs::write(backup(1), old) {
        crate::warn!("config: could not keep a backup: {e}");
    }
}

fn write_config(path: &Path, old: &str, new: String) -> Result<(), String> {
    invalidate_config_cache();
    match Config::parse(&new) {
        Ok(_) => {
            if old != new {
                backup_config(path, old);
            }
            std::fs::write(path, new).map_err(|e| e.to_string())
        }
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

/// One parsed config, with the file stamp it was read at.
struct ConfigCacheEntry {
    path: PathBuf,
    stamp: (u64, u128),
    cfg: Config,
}

static CONFIG_CACHE: Mutex<Option<ConfigCacheEntry>> = Mutex::new(None);

/// The file stamp `load_cached` uses: its length and a hash of its bytes. The
/// reload code compares it to skip a reload when the file has not changed.
/// The bytes matter: Windows can give two quick writes of the same length the
/// same modified time, and a style word like "raised" and "sunken" has the
/// same length, so the size and the time alone would miss the change.
pub fn file_stamp_of(path: &Path) -> Option<(u64, u128)> {
    let bytes = std::fs::read(path).ok()?;
    Some(stamp_of(&bytes))
}

/// The stamp of a file's bytes: the length, and a 64-bit FNV-1a hash.
fn stamp_of(bytes: &[u8]) -> (u64, u128) {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    (bytes.len() as u64, hash as u128)
}

fn invalidate_config_cache() {
    *CONFIG_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Read the config, reusing the last parse when the file has not changed.
/// Most settings changes ask for the same file several times in a row.
pub fn load_cached(path: &Path) -> Result<Config, String> {
    let stamp = file_stamp_of(path);
    if let Some(stamp) = stamp {
        let cache = CONFIG_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = cache.as_ref() {
            if entry.path == path && entry.stamp == stamp {
                return Ok(entry.cfg.clone());
            }
        }
    }
    let cfg = Config::load(path)?;
    // The load can repair the file: stamp the file as it is now, so the next
    // call reuses this parse.
    if let Some(stamp) = file_stamp_of(path).or(stamp) {
        *CONFIG_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = Some(ConfigCacheEntry {
            path: path.to_path_buf(),
            stamp,
            cfg: cfg.clone(),
        });
    }
    Ok(cfg)
}

/// The config as the file holds it now. A quick series of changes builds on
/// the file, not on the copy the bar loaded: the watcher can reload the bars
/// between two of them.
pub fn file_config() -> Config {
    load_cached(&config_path()).unwrap_or_else(|_| crate::current_config())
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

/// Replace the open launcher panel's custom section layout for one bar. An
/// empty list puts the automatic layout back.
pub fn set_launcher_sections(path: &Path, bar: usize, entries: &[String]) -> Result<(), String> {
    set_bar_key(path, bar, "launcher", "sections", &list_literal(entries))
}

/// Save the open launcher panel's section switches and custom layout for one
/// bar in a single file write, so a reload never sees half a change.
pub fn set_launcher_panel(
    path: &Path,
    bar: usize,
    flags: &[(&str, bool)],
    entries: &[String],
) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut new = old.clone();
    for (key, on) in flags {
        new = set_bar_key_in(&new, bar, "launcher", key, &on.to_string())?;
    }
    new = set_bar_key_in(&new, bar, "launcher", "sections", &list_literal(entries))?;
    write_config(path, &old, new)
}

/// The folder that holds saved launcher panel layouts: `panels`, next to the
/// config file.
pub fn launcher_panels_dir() -> PathBuf {
    config_dir().join("panels")
}

/// A saved launcher panel layout: which sections show and where they sit,
/// with the same keys the config file holds under `[bar.launcher]`.
#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SavedLauncherPanel {
    pub show_search: bool,
    pub show_user: bool,
    pub show_pinned: bool,
    pub recent: bool,
    pub show_shortcuts: bool,
    pub show_apps: bool,
    pub show_power: bool,
    pub sections: Vec<String>,
}

impl SavedLauncherPanel {
    /// The section switches, in section order, for `set_launcher_panel`.
    pub fn flags(&self) -> Vec<(&'static str, bool)> {
        vec![
            ("show_search", self.show_search),
            ("show_user", self.show_user),
            ("show_pinned", self.show_pinned),
            ("recent", self.recent),
            ("show_shortcuts", self.show_shortcuts),
            ("show_apps", self.show_apps),
            ("show_power", self.show_power),
        ]
    }
}

/// The saved launcher panel layouts, by name, sorted without case.
pub fn launcher_panel_names() -> Vec<String> {
    saved_names_in(&launcher_panels_dir())
}

/// The text a saved launcher panel file holds: the section switches and the
/// section rectangles of the panel as it is now.
fn launcher_panel_text(cfg: &LauncherCfg) -> String {
    let layout = cfg.section_layout();
    let mut out = String::new();
    for (i, kind) in LAUNCHER_SECTIONS.iter().enumerate() {
        if let Some(key) = launcher_section_key(kind) {
            out.push_str(&format!("{key} = {}\n", layout.visible[i]));
        }
    }
    let entries = launcher_layout_entries(&layout.rects);
    out.push_str(&format!("sections = {}\n", list_literal(&entries)));
    out
}

/// Save the launcher panel of a bar under `name` in the panels folder. That
/// saved panel becomes the one in use.
pub fn save_launcher_panel(name: &str, cfg: &LauncherCfg) -> Result<String, String> {
    let clean = save_launcher_panel_in(&launcher_panels_dir(), name, cfg)?;
    set_current_launcher_panel(Some(&clean));
    Ok(clean)
}

fn save_launcher_panel_in(dir: &Path, name: &str, cfg: &LauncherCfg) -> Result<String, String> {
    let clean = clean_file_name(name);
    if clean.is_empty() {
        return Err("a panel layout needs a name".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{clean}.toml")), launcher_panel_text(cfg))
        .map_err(|e| e.to_string())?;
    Ok(clean)
}

/// Read a saved launcher panel layout.
pub fn launcher_panel(name: &str) -> Result<SavedLauncherPanel, String> {
    let clean = clean_file_name(name);
    let file = launcher_panels_dir().join(format!("{clean}.toml"));
    let text =
        std::fs::read_to_string(&file).map_err(|e| format!("could not read {clean}: {e}"))?;
    toml::from_str(&text).map_err(|e| format!("{clean} does not read: {e}"))
}

/// Remove a saved launcher panel layout. When it was the one in use, the
/// panel no longer belongs to a saved layout.
pub fn remove_launcher_panel(name: &str) -> Result<String, String> {
    let clean = clean_file_name(name);
    let file = launcher_panels_dir().join(format!("{clean}.toml"));
    std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    if current_launcher_panel().as_deref() == Some(clean.as_str()) {
        set_current_launcher_panel(None);
    }
    Ok(clean)
}

/// Remember which saved launcher panel the panel layout came from, or clear
/// it.
pub fn set_current_launcher_panel(name: Option<&str>) {
    let dir = launcher_panels_dir();
    let path = dir.join("current");
    match name {
        Some(name) => {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&path, name);
        }
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// The saved launcher panel the panel layout came from, if it came from one.
/// The settings window shows a Save button on that saved panel, so a change
/// can go back into it.
pub fn current_launcher_panel() -> Option<String> {
    let name = std::fs::read_to_string(launcher_panels_dir().join("current")).ok()?;
    let name = name.trim().to_string();
    if name.is_empty() || !launcher_panels_dir().join(format!("{name}.toml")).is_file() {
        return None;
    }
    Some(name)
}

/// Set one key in the shared top-level `[weather]` table, keeping the rest of
/// the file. Every weather module reads it, so one change reaches them all.
pub fn set_weather_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "weather", key, value)?;
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[media]` table, keeping the rest of
/// the file. Every media module reads it, so one change reaches them all.
pub fn set_media_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "media", key, value)?;
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[pet]` table, keeping the rest of the
/// file. Every pet module reads it, so one change reaches them all.
pub fn set_pet_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "pet", key, value)?;
    write_config(path, &old, new)
}

/// Change the pet's kind in the shared `[pet]` table. When `name` is given,
/// the name changes in the same write, so a reload never shows the new kind
/// with the old name.
pub fn set_pet_kind(path: &Path, kind: PetKind, name: Option<&str>) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut new = set_table_key(&old, "pet", "kind", &toml_string(kind.word()))?;
    if let Some(name) = name {
        new = set_table_key(&new, "pet", "name", &toml_string(name))?;
    }
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[clipboard]` table, keeping the rest of
/// the file. Every clipboard module reads it, so one change reaches them all.
pub fn set_clipboard_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "clipboard", key, value)?;
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[alerts]` table, keeping the rest of
/// the file. The timer and the alarms read it.
pub fn set_alerts_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "alerts", key, value)?;
    write_config(path, &old, new)
}

/// Replace a list in one bar's `[bar.<section>]` table, keeping the rest of
/// the file. The desktops names are saved this way.
pub fn set_bar_list(
    path: &Path,
    bar: usize,
    section: &str,
    key: &str,
    entries: &[String],
) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_bar_key_in(&old, bar, section, key, &list_literal(entries))?;
    write_config(path, &old, new)
}

/// Replace the saved places in the shared `[weather]` table.
pub fn set_weather_places(path: &Path, places: &[String]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "weather", "locations", &list_literal(places))?;
    write_config(path, &old, new)
}

/// One screen's wallpaper as the shared `monitors` list writes it.
fn wallpaper_monitor_literal(monitor: &WallpaperMonitorCfg) -> String {
    format!(
        "{{ monitor = {}, mode = {}, picture = {}, preset = {}, color = {}, style = {} }}",
        monitor.monitor,
        toml_string(monitor.mode.word()),
        toml_string(&monitor.picture),
        toml_string(&monitor.preset),
        toml_string(&monitor.color),
        toml_string(monitor.style.word())
    )
}

/// Replace the whole shared `[wallpaper]` table in one write. Every change
/// goes through here, so a quick series of changes cannot lose one when the
/// config watcher reloads the file.
pub fn set_wallpaper(path: &Path, cfg: &WallpaperCfg) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = wallpaper_keys(old.clone(), cfg)?;
    write_config(path, &old, new)
}

/// Write every key of the shared `[wallpaper]` table into a config text.
fn wallpaper_keys(mut new: String, cfg: &WallpaperCfg) -> Result<String, String> {
    let monitors = format!(
        "[{}]",
        cfg.monitors
            .iter()
            .map(wallpaper_monitor_literal)
            .collect::<Vec<_>>()
            .join(", ")
    );
    let pairs: [(&str, String); 11] = [
        ("mode", toml_string(cfg.mode.word())),
        ("picture", toml_string(&cfg.picture)),
        ("picture_folder", toml_string(&cfg.picture_folder)),
        ("preset", toml_string(&cfg.preset)),
        ("color", toml_string(&cfg.color)),
        ("style", toml_string(cfg.style.word())),
        ("folder", toml_string(&cfg.folder)),
        ("include_presets", cfg.include_presets.to_string()),
        ("interval", cfg.interval.to_string()),
        ("random", cfg.random.to_string()),
        ("monitors", monitors),
    ];
    for (key, value) in pairs {
        new = set_table_key(&new, "wallpaper", key, &value)?;
    }
    Ok(new)
}

/// Write the mouse pointer set name into the top-level `[cursors]` table.
/// The cursor page calls it when a scheme is applied, so a saved layout keeps
/// the pointer set that was in use.
pub fn set_cursors_value(path: &Path, scheme: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "cursors", "scheme", &toml_string(scheme.trim()))?;
    write_config(path, &old, new)
}

/// Set several keys in one top-level `[table]` of a config text.
fn set_table_keys(text: &str, table: &str, pairs: &[(&str, String)]) -> Result<String, String> {
    let mut new = text.to_string();
    for (key, value) in pairs {
        new = set_table_key(&new, table, key, value)?;
    }
    Ok(new)
}

/// Keep the shared weather in a layout text. The place, the units, how often
/// the weather reads again, the provider, the alert option and the saved
/// places belong to the whole program, so a layout switch does not change
/// them.
fn keep_weather(text: &str, old: &WeatherSharedCfg) -> Result<String, String> {
    let pairs = [
        ("city", toml_string(&old.city)),
        ("units", toml_string(old.units.word())),
        ("refresh", old.refresh.to_string()),
        ("provider", toml_string(old.provider.word())),
        ("alerts", old.alerts.to_string()),
        ("auto_location", old.auto_location.to_string()),
        ("locations", list_literal(&old.locations)),
    ];
    set_table_keys(text, "weather", &pairs)
}

/// Keep the shared media source in a layout text. The source belongs to the
/// whole program, not to one look.
fn keep_media(text: &str, old: &MediaSharedCfg) -> Result<String, String> {
    set_table_key(text, "media", "source", &toml_string(old.source.word()))
}

/// Keep the shared pet in a layout text. The kind and the name belong to the
/// whole program, not to one look.
fn keep_pet(text: &str, old: &PetSharedCfg) -> Result<String, String> {
    let pairs = [
        ("kind", toml_string(old.kind.word())),
        ("name", toml_string(&old.name)),
        ("size", toml_string(old.size.word())),
        ("needs", old.needs.to_string()),
    ];
    set_table_keys(text, "pet", &pairs)
}

/// Keep the shared clipboard limits in a layout text. The clipboard belongs to
/// the whole program, not to one look.
fn keep_clipboard(text: &str, old: &ClipboardCfg) -> Result<String, String> {
    let pairs = [
        ("items", old.items.to_string()),
        ("pins", old.pins.to_string()),
        ("save_recent", old.save_recent.to_string()),
    ];
    set_table_keys(text, "clipboard", &pairs)
}

/// Set one key in the shared top-level `[keys]` table, keeping the rest of the
/// file. The settings window writes the Windows key option here.
pub fn set_keys_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "keys", key, value)?;
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[update]` table, keeping the rest of
/// the file. The settings window writes the automatic update option here.
pub fn set_update_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "update", key, value)?;
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[icons]` table, keeping the rest of
/// the file. The settings window writes the icon style and where it applies
/// here.
pub fn set_icons_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "icons", key, value)?;
    write_config(path, &old, new)
}

/// Set several keys in the shared top-level `[icons]` table in one write. A
/// preset sets the two colors and turns off `follow_text` together.
pub fn set_icons_values(path: &Path, values: &[(&str, &str)]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut new = old.clone();
    for (key, value) in values {
        new = set_table_key(&new, "icons", key, value)?;
    }
    write_config(path, &old, new)
}

/// Keep the keys option in a layout text. It belongs to the whole program,
/// like the weather, so a layout switch does not turn the Windows key back on.
fn keep_keys(text: &str, old: &KeysCfg) -> Result<String, String> {
    set_table_key(text, "keys", "windows_key", &old.windows_key.to_string())
}

/// Replace the world clocks in the top-level `[world_clocks]` table, keeping
/// the rest of the file. The calendar panel writes the list here.
pub fn set_world_clocks(path: &Path, cfg: &WorldClocksCfg) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let clocks = list_literal(&crate::world_clock::clean_clocks(&cfg.clocks));
    let mut new = set_table_key(&old, "world_clocks", "enabled", &cfg.enabled.to_string())?;
    new = set_table_key(&new, "world_clocks", "clocks", &clocks)?;
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[world_clocks]` table. The settings
/// window writes the on and off switch here.
pub fn set_world_clocks_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "world_clocks", key, value)?;
    write_config(path, &old, new)
}

/// Keep the world clocks in a layout text. They belong to the whole program,
/// like the weather.
fn keep_world_clocks(text: &str, old: &WorldClocksCfg) -> Result<String, String> {
    let clocks = list_literal(&crate::world_clock::clean_clocks(&old.clocks));
    let pairs = [("enabled", old.enabled.to_string()), ("clocks", clocks)];
    set_table_keys(text, "world_clocks", &pairs)
}

/// Set one key in the shared top-level `[volume]` table, keeping the rest of
/// the file. The settings window writes the mouse wheel options here.
pub fn set_volume_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "volume", key, value)?;
    write_config(path, &old, new)
}

/// Keep the volume options in a layout text. They belong to the whole
/// program, like the weather.
fn keep_volume(text: &str, old: &VolumeOptionsCfg) -> Result<String, String> {
    let pairs = [
        ("enabled", old.enabled.to_string()),
        ("steps", old.steps.to_string()),
        ("osd", old.osd.to_string()),
        ("osd_position", toml_string(&old.osd_position)),
    ];
    set_table_keys(text, "volume", &pairs)
}

/// Cut the `[drop_zones]` and `[[drop_zones.zone]]` tables out of the file
/// text, so the areas can be written again in one block.
fn without_drop_zones(text: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<&str> = Vec::new();
    let mut skip = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            skip = t == "[drop_zones]" || t.starts_with("[[drop_zones.");
        }
        if !skip {
            out.push(line);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join(newline)
}

/// The file text with the drop areas written from `cfg`: the old tables are
/// cut out and one block is added at the end.
fn with_drop_zones(text: &str, cfg: &DropZonesCfg) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut zones = cfg.zones.clone();
    clean_drop_zones(&mut zones);
    let mut out = without_drop_zones(text);
    if !out.is_empty() {
        out.push_str(newline);
    }
    out.push_str(newline);
    out.push_str("[drop_zones]");
    out.push_str(newline);
    out.push_str(&format!("enabled = {}", cfg.enabled));
    for z in &zones {
        out.push_str(newline);
        out.push_str(newline);
        out.push_str("[[drop_zones.zone]]");
        out.push_str(newline);
        out.push_str(&format!("name = {}", toml_string(&z.name)));
        out.push_str(newline);
        out.push_str(&format!("screen = {}", z.screen));
        out.push_str(newline);
        out.push_str(&format!("x = {}", frac_literal(z.x)));
        out.push_str(newline);
        out.push_str(&format!("y = {}", frac_literal(z.y)));
        out.push_str(newline);
        out.push_str(&format!("w = {}", frac_literal(z.w)));
        out.push_str(newline);
        out.push_str(&format!("h = {}", frac_literal(z.h)));
    }
    out.push_str(newline);
    out
}

/// Replace the window drop areas in the file, keeping the rest of the file.
pub fn set_drop_zones(path: &Path, cfg: &DropZonesCfg) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = with_drop_zones(&old, cfg);
    write_config(path, &old, new)
}

/// Set one key in the shared top-level `[drop_zones]` table.
pub fn set_drop_zones_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "drop_zones", key, value)?;
    write_config(path, &old, new)
}

/// Keep the drop areas in a layout text. They belong to the whole program,
/// like the weather.
fn keep_drop_zones(text: &str, old: &DropZonesCfg) -> String {
    with_drop_zones(text, old)
}

/// Set the time-of-day schedule in the file, keeping the rest of the file as
/// it is. Each row is a top-level `[[schedule]]` table.
pub fn set_schedule(path: &Path, rows: &[ScheduleEntry]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = with_schedule(&old, rows);
    write_config(path, &old, new)
}

/// Keep the time-of-day schedule in a layout text. The schedule belongs to the
/// whole program, not to one look.
fn keep_schedule(text: &str, old: &[ScheduleEntry]) -> String {
    with_schedule(text, old)
}

/// Cut every `[[schedule]]` table out of the file text, so a schedule change
/// does not show as a change to the layout in use.
fn without_schedule(text: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<&str> = Vec::new();
    let mut skip = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            skip = t == "[[schedule]]" || t == "[schedule]";
        }
        if !skip {
            out.push(line);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join(newline)
}

/// Cut the `[volume]` table out of the file text, so a change to the mouse
/// wheel options does not show as a change to the layout in use.
fn without_volume(text: &str) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<&str> = Vec::new();
    let mut skip = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            skip = t == "[volume]";
        }
        if !skip {
            out.push(line);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join(newline)
}

/// The file text with the tables that belong to the whole program cut out.
fn without_program(text: &str) -> String {
    without_volume(&without_drop_zones(&without_schedule(text)))
}

/// The file text with the schedule written from `rows`: the old schedule
/// tables are cut out and the rows are added at the end.
fn with_schedule(text: &str, rows: &[ScheduleEntry]) -> String {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = without_schedule(text);
    for row in normalize_schedule(rows) {
        out.push_str(newline);
        out.push_str(newline);
        out.push_str("[[schedule]]");
        out.push_str(newline);
        out.push_str(&format!("time = {}", toml_string(&row.time)));
        out.push_str(newline);
        out.push_str(&format!("layout = {}", toml_string(&row.layout)));
        out.push_str(newline);
        out.push_str(&format!("builtin = {}", row.builtin));
        out.push_str(newline);
        out.push_str(&format!("mode = {}", toml_string(&row.mode)));
    }
    out.push_str(newline);
    out
}

/// Keep the timer and alarm notice settings in a layout text. They belong to
/// the whole program, like the weather.
fn keep_alerts(text: &str, old: &AlertsCfg) -> Result<String, String> {
    let pairs = [
        ("sound", old.sound.to_string()),
        ("toast", old.toast.to_string()),
        ("snooze", old.snooze.to_string()),
    ];
    set_table_keys(text, "alerts", &pairs)
}

/// Keep the automatic update option in a layout text. It belongs to the whole
/// program, like the keys option.
fn keep_update(text: &str, old: &UpdateCfg) -> Result<String, String> {
    set_table_key(text, "update", "automatic", &old.automatic.to_string())
}

/// Keep the icon style and where it applies in a layout text, when the layout
/// has no `[icons]` table of its own.
fn keep_icons(text: &str, old: &IconsCfg) -> Result<String, String> {
    let pairs = [
        ("style", toml_string(old.style.word())),
        ("color", toml_string(&old.color)),
        ("dark", toml_string(&old.dark)),
        ("light", toml_string(&old.light)),
        ("contrast", old.contrast.to_string()),
        ("follow_text", old.follow_text.to_string()),
        ("tasks", old.tasks.to_string()),
        ("tray", old.tray.to_string()),
        ("launcher", old.launcher.to_string()),
        ("launcher_button", old.launcher_button.to_string()),
    ];
    set_table_keys(text, "icons", &pairs)
}

/// True when the text has a top-level `[header]` table.
fn has_table(text: &str, header: &str) -> bool {
    text.lines().any(|line| line.trim() == header)
}

/// Set the Windows mode options in the shared top-level `[theme]` table: the
/// follow switch, the paired layout in use, and the layout's Windows mode. One
/// write for all three.
pub fn set_theme(path: &Path, follow: bool, pair: &str, windows_mode: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = theme_keys(&old, follow, pair, windows_mode)?;
    write_config(path, &old, new)
}

/// The config text with the three keys of the shared `[theme]` table set.
fn theme_keys(text: &str, follow: bool, pair: &str, windows_mode: &str) -> Result<String, String> {
    let mut new = set_table_key(text, "theme", "follow_windows", &follow.to_string())?;
    let pair = if builtin_pair(pair).is_some() {
        pair
    } else {
        ""
    };
    let mode = match windows_mode.trim() {
        "dark" | "light" | "follow" => windows_mode.trim(),
        _ => "",
    };
    let mode = if pair.is_empty() && mode == "follow" {
        ""
    } else {
        mode
    };
    new = set_table_key(&new, "theme", "pair", &toml_string(pair))?;
    set_table_key(&new, "theme", "windows_mode", &toml_string(mode))
}

/// Set the Windows mode of the layout in use: "dark" or "light" for a layout
/// with one look, or "follow" for a layout based on a paired layout.
pub fn set_layout_windows_mode(path: &Path, mode: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "theme", "windows_mode", &toml_string(mode))?;
    write_config(path, &old, new)
}

/// Write the half of the active paired layout that matches the Windows mode
/// into the config file. The bar colors follow the Windows mode and the title
/// bar skin follows the app mode. Only changed values are written, so a call
/// that finds the right half does no work and cannot start a reload loop.
/// Returns true when the file changed.
pub fn set_pair_side(path: &Path, system_light: bool, apps_light: bool) -> Result<bool, String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let before = Config::parse(&old)?;
    if !before.theme.follows_pair() {
        return Ok(false);
    }
    let mut after = before.clone();
    if !after.apply_pair_side(system_light, apps_light) {
        return Ok(false);
    }
    let mut new = old.clone();
    for (i, (a, b)) in before.bars.iter().zip(after.bars.iter()).enumerate() {
        if a.panel.background != b.panel.background {
            new = set_bar_key_in(
                &new,
                i,
                "panel",
                "background",
                &toml_string(&b.panel.background),
            )?;
        }
        if a.panel.text_color != b.panel.text_color {
            new = set_bar_key_in(
                &new,
                i,
                "panel",
                "text_color",
                &toml_string(&b.panel.text_color),
            )?;
        }
    }
    if before.titlebar.skin != after.titlebar.skin {
        new = set_table_key(
            &new,
            "titlebar",
            "skin",
            &toml_string(after.titlebar.skin.word()),
        )?;
    }
    if before.titlebar.custom != after.titlebar.custom {
        let old = titlebar_custom_pairs(&before.titlebar.custom);
        for (key, value) in titlebar_custom_pairs(&after.titlebar.custom) {
            if !old.iter().any(|(k, v)| *k == key && *v == value) {
                new = set_table_key(&new, "titlebar.custom", key, &value)?;
            }
        }
    }
    if before.theme.accent != after.theme.accent {
        new = set_table_key(&new, "theme", "accent", &toml_string(&after.theme.accent))?;
    }
    if before.wallpaper != after.wallpaper {
        new = wallpaper_keys(new, &after.wallpaper)?;
    }
    if before.icons != after.icons {
        let pairs = [
            ("style", toml_string(after.icons.style.word())),
            ("color", toml_string(&after.icons.color)),
            ("dark", toml_string(&after.icons.dark)),
            ("light", toml_string(&after.icons.light)),
            ("contrast", after.icons.contrast.to_string()),
            ("follow_text", after.icons.follow_text.to_string()),
            ("tasks", after.icons.tasks.to_string()),
            ("tray", after.icons.tray.to_string()),
            ("launcher", after.icons.launcher.to_string()),
            ("launcher_button", after.icons.launcher_button.to_string()),
        ];
        for (key, value) in pairs {
            new = set_table_key(&new, "icons", key, &value)?;
        }
    }
    write_config(path, &old, new)?;
    Ok(true)
}

/// Set one key of the shared top-level `[theme]` table, keeping the rest of
/// the file.
pub fn set_theme_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "theme", key, value)?;
    write_config(path, &old, new)
}

/// Set the accent color of the layout in use and pick "layout" as the accent
/// source, so the picked color is used at once. One write for both.
pub fn set_accent_color(path: &Path, color: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "theme", "accent", &toml_string(color))?;
    let new = set_table_key(&new, "theme", "accent_source", &toml_string("layout"))?;
    write_config(path, &old, new)
}

/// Keep the program-wide theme options when another layout becomes the config:
/// the follow switch and the accent source. The pair, the Windows mode and the
/// layout's accent belong to the loaded layout, so they stay as that file says;
/// a saved layout based on a pair keeps switching with it.
fn keep_theme_follow(text: &str, old: &ThemeCfg) -> Result<String, String> {
    let pairs = [
        ("follow_windows", old.follow_windows.to_string()),
        ("accent_source", toml_string(old.accent_source())),
    ];
    set_table_keys(text, "theme", &pairs)
}

/// Set one key in the shared top-level `[titlebar]` table. The settings window
/// writes the switch, the skin and the blacklist here.
pub fn set_titlebar_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "titlebar", key, value)?;
    write_config(path, &old, new)
}

/// Replace the programs in the shared title bar blacklist.
pub fn set_titlebar_blacklist(path: &Path, names: &[String]) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "titlebar", "blacklist", &list_literal(names))?;
    write_config(path, &old, new)
}

/// Set one key of the custom title bar skin in `[titlebar.custom]`.
pub fn set_titlebar_custom_value(path: &Path, key: &str, value: &str) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let new = set_table_key(&old, "titlebar.custom", key, value)?;
    write_config(path, &old, new)
}

/// Every field of a custom title bar as a config key and a TOML value.
fn titlebar_custom_pairs(c: &TitleBarCustomCfg) -> Vec<(&'static str, String)> {
    let layout = c.layout();
    let mut pairs: Vec<(&'static str, String)> = vec![
        ("caption", toml_string(&c.caption)),
        ("caption_inactive", toml_string(&c.caption_inactive)),
        ("text", toml_string(&c.text)),
        ("text_inactive", toml_string(&c.text_inactive)),
        ("border", toml_string(&c.border)),
        ("button", toml_string(&c.button)),
        ("glyph", toml_string(&c.glyph)),
        ("close", toml_string(&c.close)),
        ("close_glyph", toml_string(&c.close_glyph)),
        ("caption_end", toml_string(&c.caption_end)),
        ("caption_end_inactive", toml_string(&c.caption_end_inactive)),
        ("light_min", toml_string(&c.light_min)),
        ("light_max", toml_string(&c.light_max)),
        ("light_close", toml_string(&c.light_close)),
        ("height", c.height.to_string()),
        ("thickness", c.thickness.to_string()),
        ("font", toml_string(&c.font)),
        ("bold", c.bold.to_string()),
        ("glyphs", toml_string(c.glyphs.word())),
        ("glyph_mode", toml_string(c.glyph_mode.word())),
        ("button_style", toml_string(c.button_style.word())),
        ("button_bg", c.button_bg.to_string()),
        ("gradient", toml_string(c.gradient.word())),
        ("surface", toml_string(c.surface.word())),
        ("tab", toml_string(c.tab.word())),
        ("corner_radius", c.corner_radius.to_string()),
        ("title_shadow", c.title_shadow.to_string()),
        ("icon_menu", c.icon_menu.to_string()),
        ("button_width", c.button_width.to_string()),
        ("button_gap", c.button_gap.to_string()),
        ("hover", toml_string(&c.hover)),
        ("pressed", toml_string(&c.pressed)),
        ("accent_border", c.accent_border.to_string()),
        ("accent_line", c.accent_line.to_string()),
        ("accent_title", c.accent_title.to_string()),
        ("accent_hover", c.accent_hover.to_string()),
    ];
    // Write a per-corner value only when it has one of its own; the others
    // keep following `corner_radius`.
    for (key, value) in [
        ("corner_radius_top_left", c.corner_radius_top_left),
        ("corner_radius_top_right", c.corner_radius_top_right),
        ("corner_radius_bottom_left", c.corner_radius_bottom_left),
        ("corner_radius_bottom_right", c.corner_radius_bottom_right),
    ] {
        if let Some(v) = value {
            pairs.push((key, v.to_string()));
        }
    }
    if c.has_layout_keys() {
        pairs.push(("layout_left", list_literal(&layout[0])));
        pairs.push(("layout_center", list_literal(&layout[1])));
        pairs.push(("layout_right", list_literal(&layout[2])));
    } else {
        // An older look keeps the three keys it knows.
        pairs.push(("title_align", toml_string(c.title_align.word())));
        pairs.push(("button_side", toml_string(c.button_side.word())));
        pairs.push(("button_order", toml_string(&c.button_order)));
    }
    pairs
}

/// Write the three title bar layout zones into `[titlebar.custom]`.
pub fn set_titlebar_layout(
    path: &Path,
    left: &[String],
    center: &[String],
    right: &[String],
) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let clean = clean_titlebar_layout(left, center, right);
    let mut new = old.clone();
    for (key, i) in [
        ("layout_left", 0usize),
        ("layout_center", 1),
        ("layout_right", 2),
    ] {
        new = set_table_key(&new, "titlebar.custom", key, &list_literal(&clean[i]))?;
    }
    write_config(path, &old, new)
}

/// Write a whole custom title bar look into the config file, replacing every
/// field of `[titlebar.custom]`.
pub fn set_titlebar_custom(path: &Path, cfg: &TitleBarCustomCfg) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let mut new = old.clone();
    // A corner with no value of its own follows `corner_radius`; remove any
    // old per-corner key so it does not stay in charge.
    for (key, value) in [
        ("corner_radius_top_left", cfg.corner_radius_top_left),
        ("corner_radius_top_right", cfg.corner_radius_top_right),
        ("corner_radius_bottom_left", cfg.corner_radius_bottom_left),
        ("corner_radius_bottom_right", cfg.corner_radius_bottom_right),
    ] {
        if value.is_none() {
            new = remove_table_key(&new, "titlebar.custom", key)?;
        }
    }
    for (key, value) in titlebar_custom_pairs(cfg) {
        new = set_table_key(&new, "titlebar.custom", key, &value)?;
    }
    // An older saved look has no layout keys, so write the layout it derives
    // here. Without this, the layout the config held before the load stays.
    let layout = cfg.layout();
    for (key, i) in [
        ("layout_left", 0usize),
        ("layout_center", 1),
        ("layout_right", 2),
    ] {
        new = set_table_key(&new, "titlebar.custom", key, &list_literal(&layout[i]))?;
    }
    write_config(path, &old, new)
}

/// The folder that holds saved custom title bars: `titlebars`, next to the
/// config file.
pub fn titlebars_dir() -> PathBuf {
    config_dir().join("titlebars")
}

/// The text of a saved custom title bar file.
fn titlebar_custom_text(c: &TitleBarCustomCfg) -> String {
    let mut out = String::new();
    for (key, value) in titlebar_custom_pairs(c) {
        out.push_str(&format!("{key} = {value}\n"));
    }
    out
}

/// The saved custom title bars, by name, sorted without case.
pub fn titlebar_setup_names() -> Vec<String> {
    titlebar_names_in(&titlebars_dir())
}

fn titlebar_names_in(dir: &Path) -> Vec<String> {
    saved_names_in(dir)
}

/// The `.toml` files in `dir`, by name, sorted without case. A marker file
/// with no `.toml` ending (the `current` file) is left out.
fn saved_names_in(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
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

/// Save a custom title bar look under `name` in the title bars folder. That
/// saved title bar becomes the one in use, so it shows a Save button.
pub fn save_titlebar_setup(name: &str, cfg: &TitleBarCustomCfg) -> Result<String, String> {
    let clean = save_titlebar_in(&titlebars_dir(), name, cfg)?;
    set_current_titlebar(Some(&clean));
    Ok(clean)
}

fn save_titlebar_in(dir: &Path, name: &str, cfg: &TitleBarCustomCfg) -> Result<String, String> {
    let clean = clean_titlebar_name(name);
    if clean.is_empty() {
        return Err("a title bar needs a name".into());
    }
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{clean}.toml")), titlebar_custom_text(cfg))
        .map_err(|e| e.to_string())?;
    Ok(clean)
}

/// Read a saved custom title bar.
pub fn titlebar_setup(name: &str) -> Result<TitleBarCustomCfg, String> {
    load_titlebar_in(&titlebars_dir(), name)
}

fn load_titlebar_in(dir: &Path, name: &str) -> Result<TitleBarCustomCfg, String> {
    let clean = clean_titlebar_name(name);
    let file = dir.join(format!("{clean}.toml"));
    let text =
        std::fs::read_to_string(&file).map_err(|e| format!("could not read {clean}: {e}"))?;
    toml::from_str(&text).map_err(|e| format!("{clean} does not read: {e}"))
}

/// Remove a saved custom title bar. When it was the one in use, the Custom
/// look no longer belongs to a saved title bar.
pub fn remove_titlebar_setup(name: &str) -> Result<String, String> {
    let clean = remove_titlebar_in(&titlebars_dir(), name)?;
    if current_titlebar().as_deref() == Some(clean.as_str()) {
        set_current_titlebar(None);
    }
    Ok(clean)
}

/// Remember which saved title bar the Custom look came from, or clear it.
pub fn set_current_titlebar(name: Option<&str>) {
    let dir = titlebars_dir();
    let path = dir.join("current");
    match name {
        Some(name) => {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&path, name);
        }
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// The saved title bar the Custom look came from, if it came from one. The
/// settings window shows a Save button on that saved title bar, so a change
/// can go back into it.
pub fn current_titlebar() -> Option<String> {
    let name = std::fs::read_to_string(titlebars_dir().join("current")).ok()?;
    let name = name.trim().to_string();
    if name.is_empty() || !titlebars_dir().join(format!("{name}.toml")).is_file() {
        return None;
    }
    Some(name)
}

fn remove_titlebar_in(dir: &Path, name: &str) -> Result<String, String> {
    let clean = clean_titlebar_name(name);
    let file = dir.join(format!("{clean}.toml"));
    std::fs::remove_file(&file).map_err(|e| e.to_string())?;
    Ok(clean)
}

/// Keep the shared title bar blacklist when another layout becomes the config.
/// The on/off switch and the skin belong to the layout, but the list of
/// programs to leave alone applies on every layout while a skin is on.
fn keep_titlebar_blacklist(text: &str, old: &[String]) -> Result<String, String> {
    set_table_key(text, "titlebar", "blacklist", &list_literal(old))
}

/// Set one key inside the top-level `[table]` of the file, and add the table at
/// the end when it is not there yet.
/// Remove one key from a top-level `[table]` of the file, when it is there.
fn remove_table_key(text: &str, table: &str, key: &str) -> Result<String, String> {
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    let header = format!("[{table}]");
    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        return Ok(text.to_string());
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
    if let Some(i) = found {
        lines.remove(i);
        return Ok(join_lines(&lines, newline));
    }
    Ok(text.to_string())
}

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

/// Write a bar's look onto bar `to`: every panel option except its name,
/// screen and edge, every module option, and its layout. `keep_tray` false
/// leaves the tray out of the layout; the returned flag says it did.
fn write_bar_look(
    text: &str,
    to: usize,
    src: &BarCfg,
    keep_tray: bool,
) -> Result<(String, bool), String> {
    let (start, center, end) = layout_tables(src);
    let mut tray = false;
    let mut without_tray = |list: Vec<(String, String)>| -> Vec<(String, String)> {
        list.into_iter()
            .filter(|(name, _)| {
                if !keep_tray && name == "tray" {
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

    let mut text = text.to_string();
    let p = &src.panel;
    let mode = match p.mode {
        Mode::Full => "full",
        Mode::Dock => "dock",
        Mode::Island => "island",
    };
    let taskbar = p.hide_native_taskbar.word();
    let radii = p.radii();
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
        ("radius_top_left", radii[0].to_string()),
        ("radius_top_right", radii[1].to_string()),
        ("radius_bottom_left", radii[2].to_string()),
        ("radius_bottom_right", radii[3].to_string()),
        ("opacity", p.opacity.to_string()),
        ("transparency", toml_string(p.transparency.word())),
        ("classic", p.classic.to_string()),
        ("hide_native_taskbar", toml_string(taskbar)),
        ("module_style", toml_string(p.module_style.word())),
        ("dividers", p.dividers.to_string()),
    ];
    for (key, value) in values {
        text = set_bar_key_in(&text, to, "panel", key, &value)?;
    }
    // The modules' own options too, so the bar is the same in every way that
    // shows: the launcher's picture, word and button, the task list's style,
    // the frames, and the clock's sunken box. The launcher's and the task
    // list's pin lists are shared by the whole program, so only the per-bar
    // options are here.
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
        ("clock", "style", toml_string(src.clock.style.word())),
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
        ("tasks", "zoom", src.tasks.zoom.to_string()),
        ("tasks", "group", src.tasks.group.to_string()),
        ("tasks", "icon_size", src.tasks.icon_size.to_string()),
        (
            "tasks",
            "only_this_screen",
            src.tasks.only_this_screen.to_string(),
        ),
        ("tasks", "background", toml_string(&src.tasks.background)),
        ("launcher", "label", toml_string(&src.launcher.label)),
        ("launcher", "icon", toml_string(src.launcher.icon.word())),
        ("launcher", "raised", src.launcher.raised.to_string()),
        ("launcher", "max_rows", src.launcher.max_rows.to_string()),
        ("launcher", "orb", src.launcher.orb.to_string()),
        ("launcher", "recent", src.launcher.recent.to_string()),
        (
            "launcher",
            "background",
            toml_string(&src.launcher.background),
        ),
        ("launcher", "show_user", src.launcher.show_user.to_string()),
        (
            "launcher",
            "show_search",
            src.launcher.show_search.to_string(),
        ),
        (
            "launcher",
            "show_pinned",
            src.launcher.show_pinned.to_string(),
        ),
        (
            "launcher",
            "show_shortcuts",
            src.launcher.show_shortcuts.to_string(),
        ),
        ("launcher", "show_apps", src.launcher.show_apps.to_string()),
        (
            "launcher",
            "show_power",
            src.launcher.show_power.to_string(),
        ),
        (
            "launcher",
            "shortcuts",
            list_literal(&src.launcher.shortcuts),
        ),
        ("launcher", "outline", src.launcher.outline.to_string()),
        ("launcher", "sections", list_literal(&src.launcher.sections)),
        ("tray", "style", toml_string(src.tray.style.word())),
        ("tray", "background", toml_string(&src.tray.background)),
        ("system", "style", toml_string(src.system.style.word())),
        ("system", "background", toml_string(&src.system.background)),
        ("title", "style", toml_string(src.title.style.word())),
        ("title", "background", toml_string(&src.title.background)),
        ("title", "show_icon", src.title.show_icon.to_string()),
        ("media", "style", toml_string(src.media.style.word())),
        ("media", "background", toml_string(&src.media.background)),
        ("volume", "steps", src.volume.steps.to_string()),
        ("volume", "style", toml_string(src.volume.style.word())),
        ("volume", "background", toml_string(&src.volume.background)),
        ("weather", "style", toml_string(src.weather.style.word())),
        (
            "weather",
            "background",
            toml_string(&src.weather.background),
        ),
        ("pet", "style", toml_string(src.pet.style.word())),
        ("pet", "background", toml_string(&src.pet.background)),
        ("monitor", "cpu", src.monitor.cpu.to_string()),
        ("monitor", "memory", src.monitor.memory.to_string()),
        ("monitor", "disk", src.monitor.disk.to_string()),
        ("monitor", "network", src.monitor.network.to_string()),
        ("monitor", "gpu", src.monitor.gpu.to_string()),
        ("monitor", "battery", src.monitor.battery.to_string()),
        (
            "showdesktop",
            "icon",
            toml_string(src.showdesktop.icon.word()),
        ),
        (
            "showdesktop",
            "style",
            toml_string(src.showdesktop.style.word()),
        ),
        (
            "showdesktop",
            "background",
            toml_string(&src.showdesktop.background),
        ),
        (
            "keepawake",
            "style",
            toml_string(src.keepawake.style.word()),
        ),
        (
            "keepawake",
            "background",
            toml_string(&src.keepawake.background),
        ),
        ("monitor", "style", toml_string(src.monitor.style.word())),
        (
            "monitor",
            "background",
            toml_string(&src.monitor.background),
        ),
        ("desktops", "style", toml_string(src.desktops.style.word())),
        (
            "desktops",
            "background",
            toml_string(&src.desktops.background),
        ),
        ("keyboard", "style", toml_string(src.keyboard.style.word())),
        (
            "keyboard",
            "background",
            toml_string(&src.keyboard.background),
        ),
        ("calendar", "style", toml_string(src.calendar.style.word())),
        (
            "calendar",
            "background",
            toml_string(&src.calendar.background),
        ),
        ("recycle", "style", toml_string(src.recycle.style.word())),
        (
            "recycle",
            "background",
            toml_string(&src.recycle.background),
        ),
        (
            "wallpaper",
            "style",
            toml_string(src.wallpaper.style.word()),
        ),
        (
            "wallpaper",
            "background",
            toml_string(&src.wallpaper.background),
        ),
        (
            "stopwatch",
            "style",
            toml_string(src.stopwatch.style.word()),
        ),
        (
            "stopwatch",
            "background",
            toml_string(&src.stopwatch.background),
        ),
        ("notes", "style", toml_string(src.notes.style.word())),
        ("notes", "background", toml_string(&src.notes.background)),
        (
            "clipboard",
            "style",
            toml_string(src.clipboard.style.word()),
        ),
        (
            "clipboard",
            "background",
            toml_string(&src.clipboard.background),
        ),
    ];
    for (table, key, value) in modules {
        text = set_bar_key_in(&text, to, table, key, &value)?;
    }
    text = set_bar_key_in(
        &text,
        to,
        "desktops",
        "names",
        &list_literal(&src.desktops.names),
    )?;
    text = set_bar_layout_in(&text, to, &start, &center, &end)?;
    Ok((text, tray))
}

/// Copy bar `from` onto bar `to`: its modules and where they sit, and every
/// setting that makes it look the way it does (mode, thickness, dock margin and
/// limit, padding, spacing, colors, font, the taskbar mode). The edge stays:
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
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let (text, tray) = write_bar_look(&old, to, src, false)?;
    write_config(path, &old, text)?;
    Ok(tray)
}

/// Reset the bar at `index` to the built-in default bar: its look, its modules
/// and their options. The bar keeps its name and screen. Its edge goes back to
/// the default edge when no other bar on its screen holds it, and a tray stays
/// on one bar, so the default tray is left out when another bar already has
/// one.
pub fn reset_bar(path: &Path, index: usize) -> Result<(), String> {
    let cfg = Config::load(path)?;
    let current = cfg
        .bars
        .get(index)
        .ok_or_else(|| format!("the config file has no bar {index}"))?;
    let builtin = Config::builtin();
    let mut src = builtin.bars.first().cloned().unwrap_or_default();
    src.panel.name = current.panel.name.clone();
    src.panel.monitor = current.panel.monitor;
    let edge_taken = cfg.bars.iter().enumerate().any(|(i, b)| {
        i != index && b.panel.monitor == src.panel.monitor && b.panel.edge == src.panel.edge
    });
    if edge_taken {
        src.panel.edge = current.panel.edge;
    }
    let keep_tray = !cfg
        .bars
        .iter()
        .enumerate()
        .any(|(i, b)| i != index && b.shows("tray"));
    let old = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let (mut text, _) = write_bar_look(&old, index, &src, keep_tray)?;
    for (key, value) in [
        ("name", toml_string(&src.panel.name)),
        ("monitor", src.panel.monitor.to_string()),
        ("edge", toml_string(src.panel.edge.word())),
    ] {
        text = set_bar_key_in(&text, index, "panel", key, &value)?;
    }
    write_config(path, &old, text)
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
    // Keep the file's own line ending, so a repair does not mix line endings
    // and make the file differ from its saved baseline.
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let line =
        format!("# Clock face: \"12h\" (with am/pm) or \"24h\".{newline}format = \"{face}\"");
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
        out.push_str(newline);
        out.push_str(&line);
        out.push_str(&text[end..]);
        return Some(out);
    }
    // A file with bars: the first bar gets a clock table of its own.
    if let Some(at) = text.find("[[bar]]") {
        let end = at + "[[bar]]".len();
        let mut out = String::with_capacity(text.len() + line.len() + 16);
        out.push_str(&text[..end]);
        out.push_str(&format!("{newline}{newline}[bar.clock]{newline}"));
        out.push_str(&line);
        out.push_str(&text[end..]);
        return Some(out);
    }
    // An old single-bar file: the upgrade to bars renames this header.
    Some(format!("{text}{newline}[clock]{newline}{line}{newline}"))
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
/// this background color: dark amber on a light background, bright gold on a
/// dark one.
pub fn holiday_color(r: u8, g: u8, b: u8) -> (u8, u8, u8) {
    let luma = (r as u32 * 299 + g as u32 * 587 + b as u32 * 114) / 1000;
    if luma > 140 {
        (0x8A, 0x4F, 0x00)
    } else {
        (0xFF, 0xD1, 0x66)
    }
}

/// The relative brightness of a color, from 0 (black) to 1 (white), as WCAG
/// defines it for contrast checks.
fn relative_luminance(r: u8, g: u8, b: u8) -> f32 {
    fn linear(v: u8) -> f32 {
        let c = v as f32 / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    }
    0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
}

/// How far apart two colors are in brightness, from 1 (the same) to 21
/// (black and white). A ratio of 4.5 or more is easy to read.
pub fn contrast_ratio(a: (u8, u8, u8), b: (u8, u8, u8)) -> f32 {
    let la = relative_luminance(a.0, a.1, a.2);
    let lb = relative_luminance(b.0, b.1, b.2);
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Text that stays readable on this background. The chosen color is kept when
/// it has enough contrast (4.5 or more); otherwise black or white is used,
/// whichever reads better on the background.
pub fn readable_text(background: (u8, u8, u8), chosen: (u8, u8, u8)) -> (u8, u8, u8) {
    if contrast_ratio(background, chosen) >= 4.5 {
        return chosen;
    }
    let black = contrast_ratio(background, (0, 0, 0));
    let white = contrast_ratio(background, (255, 255, 255));
    if black >= white {
        (0, 0, 0)
    } else {
        (255, 255, 255)
    }
}

/// The folders of older builds, newest first, under the old names of the
/// program. Their files are taken over once, so the bars and their settings are
/// not lost.
const OLD_DIRS: [&str; 4] = ["barscape", "officiumsera", "edgewright", "plasma-panel"];

/// Copy a folder tree into `to`, without overwriting files that are there.
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    let _ = std::fs::create_dir_all(to);
    for entry in entries.flatten() {
        let path = entry.path();
        let dst = to.join(entry.file_name());
        if path.is_dir() {
            if !dst.exists() {
                copy_tree(&path, &dst);
            }
        } else if !dst.exists() {
            let _ = std::fs::copy(&path, &dst);
        }
    }
}

pub fn config_dir() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(appdata) => {
            let dir = PathBuf::from(&appdata).join("desktailor");
            if !dir.exists() {
                let old = OLD_DIRS
                    .into_iter()
                    .map(|name| PathBuf::from(&appdata).join(name))
                    .find(|p| p.is_dir());
                if let Some(old) = old {
                    copy_tree(&old, &dir);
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
        Ok(()) => {
            invalidate_config_cache();
            true
        }
        Err(e) => {
            crate::warn!("could not write default config to {}: {e}", path.display());
            false
        }
    }
}

// ---------------------------------------------------------------- layouts ---

/// The folder that holds saved layouts: `layouts`, next to the config file.
pub fn layouts_dir() -> PathBuf {
    config_dir().join("layouts")
}

/// Marks in the layouts folder for the built-in layout in use and the clean
/// copy of the config. Neither has a `.toml` ending, so `layout_names` skips
/// them.
const BUILTIN_MARKER: &str = "current-builtin";
const BASELINE_FILE: &str = "baseline";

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
    // The weather is the same on every layout, so it stays as it is now. The
    // title bar switch, skin and custom look come from the layout; only its
    // blacklist is shared with the other layouts. The wallpaper and the mouse
    // pointer set belong to the layout too, so they come from the saved file.
    let old = Config::load(&config_path()).ok();
    // A layout with its own `[icons]` table brings its icon style. An older
    // layout without one keeps the style in use.
    let keep_old_icons = !has_table(&text, "[icons]");
    // Program-wide options stay as they are now. They go into the saved
    // layout text first, so the config file is written once.
    let new = match &old {
        Some(old) => match keep_program_options(&text, old, keep_old_icons) {
            Ok(kept) => kept,
            Err(e) => {
                crate::warn!("could not keep the program options: {e}");
                text.clone()
            }
        },
        None => text.clone(),
    };
    let new = match Config::parse(&new) {
        Ok(_) => new,
        Err(e) => {
            crate::warn!("could not keep the program options: {e}");
            text
        }
    };
    invalidate_config_cache();
    std::fs::write(config_path(), new).map_err(|e| e.to_string())?;
    // A saved layout that is based on a pair starts on the half of the Windows
    // mode that is set now, keeping its own bars and modules.
    let (system_light, apps_light) = crate::theme::modes();
    if let Err(e) = set_pair_side(&config_path(), system_light, apps_light) {
        crate::warn!("could not set the paired layout look: {e}");
    }
    set_current_layout(Some(&clean));
    set_current_titlebar(None);
    Ok(clean)
}

/// The layout text with every option that belongs to the whole program kept
/// from `old`: pins, tray lists, weather, media, pet, clipboard, keys, mouse
/// wheel, drop areas, updates, clocks, icons (when the layout has none),
/// alerts, schedule, the Windows mode option and the title bar blacklist.
fn keep_program_options(text: &str, old: &Config, keep_old_icons: bool) -> Result<String, String> {
    let mut new = keep_shared_lists(text, old)?;
    new = keep_weather(&new, &old.weather)?;
    new = keep_media(&new, &old.media)?;
    new = keep_pet(&new, &old.pet)?;
    new = keep_clipboard(&new, &old.clipboard)?;
    new = keep_keys(&new, &old.keys)?;
    new = keep_volume(&new, &old.volume)?;
    new = keep_drop_zones(&new, &old.drop_zones);
    new = keep_update(&new, &old.update)?;
    new = keep_world_clocks(&new, &old.world_clocks)?;
    if keep_old_icons {
        new = keep_icons(&new, &old.icons)?;
    }
    new = keep_alerts(&new, &old.alerts)?;
    new = keep_schedule(&new, &old.schedule);
    new = keep_theme_follow(&new, &old.theme)?;
    keep_titlebar_blacklist(&new, &old.titlebar.blacklist)
}

/// Keep the user's pins, task order and tray lists in a layout text. These
/// lists belong to the program, not to one look: loading a saved layout must
/// not put older pins or an older task order back.
fn keep_shared_lists(text: &str, old: &Config) -> Result<String, String> {
    let mut new = set_table_keys(
        text,
        "task_pins",
        &[
            ("pinned", list_literal(&old.task_pins.pinned)),
            ("order", list_literal(&old.task_pins.order)),
        ],
    )?;
    new = set_table_key(&new, "launcher", "pinned", &list_literal(&old.launcher.pinned))?;
    let tray = [
        ("order", list_literal(&old.tray.order)),
        ("hidden", list_literal(&old.tray.hidden)),
    ];
    set_table_keys(&new, "tray", &tray)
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
    let dir = layouts_dir();
    let path = dir.join("current");
    match name {
        Some(name) => {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(&path, name);
            let _ = std::fs::remove_file(dir.join(BUILTIN_MARKER));
            write_baseline();
        }
        None => {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(dir.join(BUILTIN_MARKER));
            let _ = std::fs::remove_file(dir.join(BASELINE_FILE));
        }
    }
}

/// True when the layout in use is a saved layout, a hand-written config, or a
/// built-in layout with changes. The Layouts page shows the layout's Windows
/// mode only then: a built-in layout sets its own mode when it is loaded.
pub fn layout_customizing() -> bool {
    !(current_builtin().is_some() && !layout_changed())
}

/// The name of the built-in layout in use, if there is one.
fn current_builtin() -> Option<String> {
    let name = std::fs::read_to_string(layouts_dir().join(BUILTIN_MARKER)).ok()?;
    let name = name.trim();
    if name.is_empty() || !BUILTIN_LAYOUTS.iter().any(|(n, _)| *n == name) {
        return None;
    }
    Some(name.to_string())
}

/// Remember the built-in layout in use. It is not a saved layout, so the saved
/// marker is cleared.
fn set_current_builtin(name: &str) {
    let dir = layouts_dir();
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::remove_file(dir.join("current"));
    let _ = std::fs::write(dir.join(BUILTIN_MARKER), name);
    write_baseline();
}

/// Keep a copy of the config as it was when the layout in use was loaded or
/// saved. Any change to `config.toml` then shows as unsaved.
fn write_baseline() {
    let path = config_path();
    // Let the upgrades settle in the file first. The watcher reloads the
    // config and writes its repairs; a repair that lands after this copy would
    // show the fresh layout as unsaved.
    let _ = Config::load(&path);
    invalidate_config_cache();
    let dir = layouts_dir();
    match std::fs::read(&path) {
        Ok(text) => {
            let _ = std::fs::create_dir_all(&dir);
            let _ = std::fs::write(dir.join(BASELINE_FILE), text);
        }
        Err(_) => {
            let _ = std::fs::remove_file(dir.join(BASELINE_FILE));
        }
    }
}

/// True when the config has changed since the layout in use was loaded or
/// saved. A missing copy is written once from the current config.
fn layout_changed() -> bool {
    let Ok(current) = std::fs::read(config_path()) else {
        return false;
    };
    let path = layouts_dir().join(BASELINE_FILE);
    match std::fs::read(&path) {
        Ok(base) => {
            if base == current {
                return false;
            }
            // The schedule and the mouse wheel options belong to the whole
            // program: a change to them is not a change to the layout in use.
            without_program(&String::from_utf8_lossy(&base))
                != without_program(&String::from_utf8_lossy(&current))
        }
        Err(_) => {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(&path, &current);
            false
        }
    }
}

/// The layout in use as the Layouts page shows it: the saved layout's name,
/// the built-in layout's name, or "Custom". " [Unsaved]" follows it when the
/// setup has changes.
pub fn current_layout_label() -> String {
    let saved = current_layout();
    let builtin = current_builtin();
    layout_label(saved.as_deref(), builtin.as_deref(), layout_changed())
}

/// The name the layout in use takes in a layout pack: the saved layout's
/// name, the built-in layout's name, or "Custom".
pub fn layout_in_use_name() -> String {
    current_layout()
        .or_else(current_builtin)
        .unwrap_or_else(|| "Custom".to_string())
}

fn layout_label(saved: Option<&str>, builtin: Option<&str>, changed: bool) -> String {
    let base = saved.or(builtin).unwrap_or("Custom");
    if changed {
        format!("{base} [Unsaved]")
    } else {
        base.to_string()
    }
}

/// Take a new copy of the config as the clean base of the layout in use.
/// Automatic changes (a paired layout following the Windows mode) are not
/// changes the user made, so they do not show as unsaved.
pub fn refresh_baseline() {
    if current_layout().is_some() || current_builtin().is_some() {
        write_baseline();
    }
}

/// Make a built-in layout the config. The pins and the tray lists are the
/// user's own, so they stay as they are: only the bars come from the built-in.
/// A paired layout (Default, Windows 10, Windows 11, Island, Gruvbox, Ubuntu)
/// starts on the half of the Windows light or dark mode that is set now.
pub fn load_builtin(index: usize) -> Result<String, String> {
    let Some((name, text)) = BUILTIN_LAYOUTS.get(index) else {
        return Err("no such layout".into());
    };
    let pair = builtin_pair(name);
    let (system_light, apps_light) = crate::theme::modes();
    let base = match pair {
        Some(p) if system_light => p.light,
        Some(p) => p.dark,
        None => text,
    };
    Config::parse(base).map_err(|e| format!("{name} does not read: {e}"))?;
    let old = Config::load(&config_path()).ok();
    let follow = old.as_ref().is_some_and(|o| o.theme.follow_windows);
    // A built-in with its own `[icons]` table brings its icon style; the
    // others keep the style in use.
    let keep_old_icons = !has_table(base, "[icons]");
    // The follow switch belongs to the program; the pair and the Windows mode
    // belong to the built-in layout. A pair follows Windows mode; a layout with
    // one look keeps its own mode.
    let windows_mode = match pair {
        Some(_) => "follow",
        None => match builtin_layout_mode(name) {
            Some(true) => "light",
            Some(false) => "dark",
            None => "",
        },
    };
    // Keep the program-wide options, then set the built-in theme keys, its
    // wallpaper and its cursor set in the same text, so the config is written
    // once. The layout brings its own title bar switch and skin; only the
    // blacklist is shared.
    let mut new = base.to_string();
    let mut kept_error = None;
    if let Some(old) = &old {
        match keep_program_options(&new, old, keep_old_icons) {
            Ok(kept) => new = kept,
            Err(e) => kept_error = Some(e),
        }
    }
    let prepared = (|| -> Result<String, String> {
        let mut new = theme_keys(
            &new,
            follow,
            pair.map(|p| p.name).unwrap_or(""),
            windows_mode,
        )?;
        let wallpaper = builtin_wallpaper_for(name, system_light);
        new = wallpaper_keys(new, &wallpaper)?;
        let (_, cursor) = builtin_style(name);
        set_table_key(&new, "cursors", "scheme", &toml_string(cursor))
    })();
    let new = match prepared {
        Ok(new) => new,
        Err(e) => {
            crate::warn!("could not prepare the built-in layout: {e}");
            base.to_string()
        }
    };
    let new = match Config::parse(&new) {
        Ok(_) => new,
        Err(e) => {
            crate::warn!("could not prepare the built-in layout: {e}");
            base.to_string()
        }
    };
    if let Some(e) = kept_error {
        crate::warn!("could not keep the program options: {e}");
    }
    invalidate_config_cache();
    std::fs::write(config_path(), new).map_err(|e| e.to_string())?;
    // When a pair's two halves get different Windows modes, the bar took the
    // Windows mode's half and the title bar takes the app mode's half. A
    // custom title bar look (Island) comes from the title half too.
    if pair.is_some() {
        if let Err(e) = set_pair_side(&config_path(), system_light, apps_light) {
            crate::warn!("could not set the paired title bar look: {e}");
        }
    }
    // A built-in is not a saved layout: the Layouts page shows its name, and
    // any later change shows as unsaved.
    set_current_builtin(name);
    set_current_titlebar(None);
    Ok((*name).to_string())
}

/// Copy the main screen's bars onto every screen that has no bar yet. The
/// copies keep the layout's modules and looks, except the tray, which can be on
/// one bar only. Returns how many bars were added. The layout baseline is
/// written again, so the copies do not show as unsaved changes.
pub fn spread_bars_to_screens(screens: i32) -> Result<usize, String> {
    let screens = screens.max(1);
    let path = config_path();
    // Bring the file to the current shape first: an old layout can hold one bar
    // under `[panel]`.
    let _ = Config::load(&path);
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let cfg = Config::parse(&text)?;
    if screens <= 1 {
        write_baseline();
        return Ok(0);
    }
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
    // The bars of the main screen are the pattern. A layout with no bar on the
    // main screen uses its first bar.
    let mut template: Vec<usize> = cfg
        .bars
        .iter()
        .enumerate()
        .filter(|(_, b)| b.panel.monitor.max(1) == 1)
        .map(|(i, _)| i)
        .collect();
    if template.is_empty() {
        template.push(0);
    }
    let mut blocks: Vec<(String, Vec<String>)> = Vec::new();
    for &i in &template {
        let Some((start, end)) = bar_block(&lines, i) else {
            continue;
        };
        blocks.push((cfg.bars[i].panel.name.clone(), lines[start..end].to_vec()));
    }
    let mut out_lines: Vec<String> = lines.clone();
    while out_lines.last().is_some_and(|l| l.trim().is_empty()) {
        out_lines.pop();
    }
    let mut added = 0usize;
    for monitor in 1..=screens {
        if cfg.bars.iter().any(|b| b.panel.monitor.max(1) == monitor) {
            continue;
        }
        for (template_name, block) in &blocks {
            let copy_name = if template_name.trim().is_empty() {
                format!("Bar (screen {monitor})")
            } else {
                format!("{} (screen {monitor})", template_name.trim())
            };
            let copy = copy_bar_block(block, &copy_name, monitor)?;
            out_lines.push(String::new());
            out_lines.extend(copy);
            added += 1;
        }
    }
    if added == 0 {
        write_baseline();
        return Ok(0);
    }
    let out = join_lines(&out_lines, newline);
    Config::parse(&out).map_err(|e| format!("the layout copy does not read: {e}"))?;
    invalidate_config_cache();
    std::fs::write(&path, &out).map_err(|e| e.to_string())?;
    write_baseline();
    Ok(added)
}

/// One bar's text block as a copy on `monitor`: its name changes, and the tray
/// module is left out, because the tray works on one bar only.
fn copy_bar_block(block: &[String], name: &str, monitor: i32) -> Result<Vec<String>, String> {
    // Drop every `[[bar.layout.*]]` table that holds the tray module.
    let mut lines: Vec<String> = Vec::new();
    let mut i = 0;
    while i < block.len() {
        if block[i].trim().starts_with("[[bar.layout.") {
            let mut end = i + 1;
            while end < block.len() && !block[end].trim_start().starts_with('[') {
                end += 1;
            }
            let is_tray = block[i..end].iter().any(|l| {
                let t = l.trim();
                t.starts_with("module")
                    && t.split_once('=')
                        .is_some_and(|(_, v)| v.trim().trim_matches('"') == "tray")
            });
            if is_tray {
                while lines.last().is_some_and(|l| l.trim().is_empty()) {
                    lines.pop();
                }
            } else {
                lines.extend_from_slice(&block[i..end]);
            }
            i = end;
        } else {
            lines.push(block[i].clone());
            i += 1;
        }
    }
    // Set the name and the screen in `[bar.panel]`.
    let header = lines
        .iter()
        .position(|l| l.trim() == "[bar.panel]")
        .ok_or_else(|| "the bar has no panel table".to_string())?;
    let mut end = header + 1;
    while end < lines.len() && !lines[end].trim_start().starts_with('[') {
        end += 1;
    }
    let mut has_name = false;
    let mut has_monitor = false;
    for line in &mut lines[header + 1..end] {
        let t = line.trim_start();
        if t.starts_with("name") && t["name".len()..].trim_start().starts_with('=') {
            *line = format!("name = {}", toml_string(name));
            has_name = true;
        } else if t.starts_with("monitor") && t["monitor".len()..].trim_start().starts_with('=') {
            *line = format!("monitor = {monitor}");
            has_monitor = true;
        }
    }
    let mut insert = Vec::new();
    if !has_name {
        insert.push(format!("name = {}", toml_string(name)));
    }
    if !has_monitor {
        insert.push(format!("monitor = {monitor}"));
    }
    for (offset, line) in insert.into_iter().enumerate() {
        lines.insert(header + 1 + offset, line);
    }
    Ok(lines)
}

/// The built-in wallpaper preset and mouse pointer set for a built-in layout.
/// An empty pointer name means the Windows default cursors.
fn builtin_style(name: &str) -> (&'static str, &'static str) {
    BUILTIN_STYLES
        .iter()
        .find(|(layout, _, _)| *layout == name)
        .map(|(_, preset, cursor)| (*preset, *cursor))
        .unwrap_or(("slate", ""))
}

/// The wallpaper a built-in layout brings. Most layouts use their preset as
/// a full picture. A few use a solid color, and System 7 tiles its pattern.
#[cfg(test)]
fn builtin_wallpaper(name: &str) -> WallpaperCfg {
    builtin_wallpaper_for(name, false)
}

/// The wallpaper a built-in layout brings for one side of a pair. A layout
/// that is not a pair has one look, so `light` does not change it.
fn builtin_wallpaper_for(name: &str, light: bool) -> WallpaperCfg {
    let preset = match builtin_pair(name) {
        Some(p) if light => p.light_style,
        Some(p) => p.dark_style,
        None => builtin_style(name).0,
    };
    let mut cfg = WallpaperCfg {
        preset: preset.to_string(),
        ..WallpaperCfg::default()
    };
    if let Some((_, mode, color, style)) = BUILTIN_WALLPAPER_OVERRIDES
        .iter()
        .find(|(layout, ..)| *layout == name)
    {
        cfg.mode = *mode;
        cfg.color = (*color).to_string();
        cfg.style = *style;
        if *mode == WallpaperMode::Solid {
            cfg.preset.clear();
        }
    }
    cfg
}

/// Built-in layouts whose wallpaper is a solid color or a tiled pattern,
/// instead of a full picture preset.
const BUILTIN_WALLPAPER_OVERRIDES: &[(&str, WallpaperMode, &str, WallpaperStyle)] = &[
    (
        "Apple System 7",
        WallpaperMode::Picture,
        "#2B4C7E",
        WallpaperStyle::Tile,
    ),
    (
        "Windows 9X",
        WallpaperMode::Solid,
        "#008080",
        WallpaperStyle::Fill,
    ),
    (
        "Windows 3.1",
        WallpaperMode::Solid,
        "#008080",
        WallpaperStyle::Fill,
    ),
    (
        "Minimal",
        WallpaperMode::Solid,
        "#1E232A",
        WallpaperStyle::Fill,
    ),
];

/// The name as a file name: the characters Windows does not allow are left
/// out, and so are the spaces at the ends.
fn clean_file_name(name: &str) -> String {
    name.trim()
        .chars()
        .filter(|c| !matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn clean_layout_name(name: &str) -> String {
    clean_file_name(name)
}

fn clean_titlebar_name(name: &str) -> String {
    clean_file_name(name)
}

/// One built-in layout that comes in two halves: a dark look and a light
/// look. Both halves share everything but their colors and title bar skin, so
/// the bar can switch between them when Windows changes its mode.
pub struct BuiltinPair {
    /// The name the settings window shows for the pair.
    pub name: &'static str,
    pub dark: &'static str,
    pub light: &'static str,
    /// The wallpaper preset of each half.
    pub dark_style: &'static str,
    pub light_style: &'static str,
}

/// The built-in layouts that have a dark and a light half.
pub const BUILTIN_PAIRS: &[BuiltinPair] = &[
    BuiltinPair {
        name: "Default",
        dark: DEFAULT_CONFIG,
        light: DEFAULT_LIGHT_LAYOUT,
        dark_style: "slate",
        light_style: "slate",
    },
    BuiltinPair {
        name: "Windows 10",
        dark: WIN10_LAYOUT,
        light: WIN10_LIGHT_LAYOUT,
        dark_style: "win10dark",
        light_style: "win10light",
    },
    BuiltinPair {
        name: "Windows 11",
        dark: WIN11_LAYOUT,
        light: WIN11_LIGHT_LAYOUT,
        dark_style: "win11dark",
        light_style: "win11light",
    },
    BuiltinPair {
        name: "Island",
        dark: ISLAND_DARK_LAYOUT,
        light: ISLAND_LIGHT_LAYOUT,
        dark_style: "islanddark",
        light_style: "islandlight",
    },
    BuiltinPair {
        name: "Gruvbox",
        dark: GRUVBOX_DARK_LAYOUT,
        light: GRUVBOX_LIGHT_LAYOUT,
        dark_style: "gruvboxdark",
        light_style: "gruvboxlight",
    },
    BuiltinPair {
        name: "Ubuntu",
        dark: AMBIANCE_LAYOUT,
        light: RADIANCE_LAYOUT,
        dark_style: "gnome",
        light_style: "gnome",
    },
];

/// The built-in pair with that name, if there is one.
pub fn builtin_pair(name: &str) -> Option<&'static BuiltinPair> {
    BUILTIN_PAIRS.iter().find(|p| p.name == name)
}

/// The Windows mode of each built-in layout that is not a pair: true sets the
/// light mode and false the dark mode. A layout with dark text on a light bar
/// sets the light mode; one with light text on a dark bar sets the dark mode.
const BUILTIN_MODES: &[(&str, bool)] = &[
    ("Apple System 7", true),
    ("macOS", true),
    ("Windows 9X", true),
    ("Windows 3.1", true),
    ("Windows 7", false),
    ("Windows Vista", false),
    ("Plate", false),
    ("Dock", false),
    ("Dracula", false),
    ("Ink", false),
    ("Windows Whistler", false),
    ("Windows Longhorn", false),
    ("Windows 8", false),
    ("KDE Breeze", true),
    ("OS/2 Warp", true),
    ("GNOME", false),
    ("MATE", true),
    ("elementary", false),
    ("BeOS Deskbar", true),
    ("NeXTSTEP", true),
    ("CDE Panel", true),
    ("Amiga Workbench", false),
    ("KDE 1 / 2", true),
    ("Mac OS 8 / 9", true),
    ("Side Dock", false),
    ("Minimal", false),
    ("Console", false),
    ("Work Mode", false),
    ("Windows XP", false),
];

/// The Windows mode a built-in layout asks for when it is loaded: Some(true)
/// for the light mode and Some(false) for the dark mode. A paired layout has
/// no mode of its own and follows Windows, so it gives None.
pub fn builtin_layout_mode(name: &str) -> Option<bool> {
    if builtin_pair(name).is_some() {
        return None;
    }
    BUILTIN_MODES
        .iter()
        .find(|(layout, _)| *layout == name)
        .map(|(_, light)| *light)
}

/// The layouts that come with the program. Loading one keeps the user's pins
/// and tray lists, so a look can be tried without losing them.
pub const BUILTIN_LAYOUTS: &[(&str, &str)] = &[
    ("Default", DEFAULT_CONFIG),
    ("Apple System 7", SYS7_LAYOUT),
    ("macOS", MACOS_LAYOUT),
    ("Windows 9X", WIN9X_LAYOUT),
    ("Windows 3.1", WIN31_LAYOUT),
    ("Windows XP", WINXP_LAYOUT),
    ("Windows 7", WIN7_LAYOUT),
    ("Windows 10", WIN10_LAYOUT),
    ("Windows 11", WIN11_LAYOUT),
    ("Windows Vista", VISTA_LAYOUT),
    ("Plate", PLATE_LAYOUT),
    ("Dock", DOCK_LAYOUT),
    ("Island", ISLAND_DARK_LAYOUT),
    ("Gruvbox", GRUVBOX_DARK_LAYOUT),
    ("Dracula", DRACULA_LAYOUT),
    ("Ink", INK_LAYOUT),
    ("Windows Whistler", WHISTLER_LAYOUT),
    ("Windows Longhorn", LONGHORN_LAYOUT),
    ("Windows 8", WIN8_LAYOUT),
    ("KDE Breeze", BREEZE_LAYOUT),
    ("Ubuntu", AMBIANCE_LAYOUT),
    ("OS/2 Warp", OS2_LAYOUT),
    ("GNOME", GNOME_LAYOUT),
    ("MATE", MATE_LAYOUT),
    ("elementary", ELEMENTARY_LAYOUT),
    ("BeOS Deskbar", BEOS_LAYOUT),
    ("NeXTSTEP", NEXTSTEP_LAYOUT),
    ("CDE Panel", CDE_LAYOUT),
    ("Amiga Workbench", AMIGA_LAYOUT),
    ("KDE 1 / 2", KDE1_LAYOUT),
    ("Mac OS 8 / 9", PLATINUM_LAYOUT),
    ("Side Dock", SIDE_DOCK_LAYOUT),
    ("Minimal", MINIMAL_LAYOUT),
    ("Console", CONSOLE_LAYOUT),
    ("Work Mode", WORK_LAYOUT),
];

/// Each built-in layout's built-in wallpaper preset, then its mouse pointer
/// set. An empty pointer name means the Windows default cursors.
const BUILTIN_STYLES: &[(&str, &str, &str)] = &[
    ("Default", "slate", ""),
    ("Apple System 7", "sys7", "System 7 style"),
    ("macOS", "macos", "Aqua style"),
    ("Windows 9X", "win95", ""),
    ("Windows 3.1", "win31", "Windows 3.1 style"),
    ("Windows XP", "winxp", "Windows XP style"),
    ("Windows 7", "win7", ""),
    ("Windows 10", "win10dark", ""),
    ("Windows 11", "win11dark", ""),
    ("Windows Vista", "vista", ""),
    ("Plate", "slate", ""),
    ("Dock", "slate", ""),
    ("Island", "islanddark", ""),
    ("Gruvbox", "gruvboxdark", ""),
    ("Dracula", "dracula", ""),
    ("Ink", "slate", ""),
    ("Windows Whistler", "winxp", ""),
    ("Windows Longhorn", "win7", ""),
    ("Windows 8", "win10dark", ""),
    ("KDE Breeze", "gnome", ""),
    ("Ubuntu", "gnome", ""),
    ("OS/2 Warp", "win95", ""),
    ("GNOME", "gnome", "GNOME style"),
    ("MATE", "mate", "GNOME style"),
    ("elementary", "elementary", "GNOME style"),
    ("BeOS Deskbar", "beos", "BeOS style"),
    ("NeXTSTEP", "nextstep", ""),
    ("CDE Panel", "cde", ""),
    ("Amiga Workbench", "amiga", ""),
    ("KDE 1 / 2", "kde1", ""),
    ("Mac OS 8 / 9", "macos9", "System 7 style"),
    ("Side Dock", "side", ""),
    ("Minimal", "minimal", ""),
    ("Console", "console", ""),
    ("Work Mode", "work", ""),
];

const WIN9X_LAYOUT: &str = include_str!("../assets/layouts/win9x_layout.toml");

const PLATE_LAYOUT: &str = include_str!("../assets/layouts/plate_layout.toml");
const DOCK_LAYOUT: &str = include_str!("../assets/layouts/dock_layout.toml");

/// Default Light: the Default layout in light colors, with the Slate Light
/// title bar.
const DEFAULT_LIGHT_LAYOUT: &str = include_str!("../assets/layouts/default_light_layout.toml");

/// Island Dark: a dark glass island at the top, a dark dock at the bottom, and
/// a dark glass title bar.
const ISLAND_DARK_LAYOUT: &str = include_str!("../assets/layouts/island_dark_layout.toml");

/// Island Light: a light frosted island at the top, a light frosted dock at
/// the bottom, and a light frosted title bar.
const ISLAND_LIGHT_LAYOUT: &str = include_str!("../assets/layouts/island_light_layout.toml");

/// Gruvbox Dark: a top bar in the dark Gruvbox palette, with a dark Gruvbox
/// custom title bar and vertical bar buttons.
const GRUVBOX_DARK_LAYOUT: &str = include_str!("../assets/layouts/gruvbox_dark_layout.toml");

/// Gruvbox Light: the same bar in the light Gruvbox palette, with a light
/// Gruvbox custom title bar.
const GRUVBOX_LIGHT_LAYOUT: &str = include_str!("../assets/layouts/gruvbox_light_layout.toml");

/// Dracula: a left side bar 44 px thick in the Dracula palette, with the same
/// modules as Gruvbox and a Dracula custom title bar.
const DRACULA_LAYOUT: &str = include_str!("../assets/layouts/dracula_layout.toml");
const INK_LAYOUT: &str = include_str!("../assets/layouts/ink_layout.toml");
const WHISTLER_LAYOUT: &str = include_str!("../assets/layouts/whistler_layout.toml");
const LONGHORN_LAYOUT: &str = include_str!("../assets/layouts/longhorn_layout.toml");
const WIN8_LAYOUT: &str = include_str!("../assets/layouts/win8_layout.toml");
const BREEZE_LAYOUT: &str = include_str!("../assets/layouts/breeze_layout.toml");
const AMBIANCE_LAYOUT: &str = include_str!("../assets/layouts/ambiance_layout.toml");
const RADIANCE_LAYOUT: &str = include_str!("../assets/layouts/radiance_layout.toml");
const OS2_LAYOUT: &str = include_str!("../assets/layouts/os2_layout.toml");

/// Apple System 7: a light menu bar at the top with the rainbow apple, and a
/// dock at the bottom that shows the open windows as icons.
const SYS7_LAYOUT: &str = include_str!("../assets/layouts/sys7_layout.toml");

/// macOS: a light menu bar at the top with the window title, and a rounded,
/// frosted dock at the bottom with large app icons.
const MACOS_LAYOUT: &str = include_str!("../assets/layouts/macos_layout.toml");

/// Windows XP: the blue Luna taskbar, a green Start button, and a light blue
/// tray and clock, all flat.
const WINXP_LAYOUT: &str = include_str!("../assets/layouts/winxp_layout.toml");

/// Windows 7: near-black glass, a tall bar, the flag in a round orb, and the
/// date under the time.
const WIN7_LAYOUT: &str = include_str!("../assets/layouts/win7_layout.toml");

/// Windows 10, dark: the flat dark taskbar with four blue squares.
const WIN10_LAYOUT: &str = include_str!("../assets/layouts/win10_layout.toml");

/// Windows 10, light: the same bar in white.
const WIN10_LIGHT_LAYOUT: &str = include_str!("../assets/layouts/win10_light_layout.toml");

/// Windows 11, dark: a taller bar, round corners, a little glass, and the
/// clock in the middle of the right side.
const WIN11_LAYOUT: &str = include_str!("../assets/layouts/win11_layout.toml");

/// Windows 11, light: the same bar in white.
const WIN11_LIGHT_LAYOUT: &str = include_str!("../assets/layouts/win11_light_layout.toml");

/// GNOME: a dark, slightly glassy top bar with the clock in the middle, and a
/// dark dock on the left with the open windows.
const GNOME_LAYOUT: &str = include_str!("../assets/layouts/gnome_layout.toml");

/// elementary: a dark glass top bar with the Applications button and the date
/// beside the time, and a white frosted dock below.
const ELEMENTARY_LAYOUT: &str = include_str!("../assets/layouts/elementary_layout.toml");

const BEOS_LAYOUT: &str = include_str!("../assets/layouts/beos_layout.toml");

const CDE_LAYOUT: &str = include_str!("../assets/layouts/cde_layout.toml");

const SIDE_DOCK_LAYOUT: &str = include_str!("../assets/layouts/side_dock_layout.toml");

const MINIMAL_LAYOUT: &str = include_str!("../assets/layouts/minimal_layout.toml");

const CONSOLE_LAYOUT: &str = include_str!("../assets/layouts/console_layout.toml");

const MATE_LAYOUT: &str = include_str!("../assets/layouts/mate_layout.toml");

const WORK_LAYOUT: &str = include_str!("../assets/layouts/work_layout.toml");

const WIN31_LAYOUT: &str = include_str!("../assets/layouts/win31_layout.toml");

const NEXTSTEP_LAYOUT: &str = include_str!("../assets/layouts/nextstep_layout.toml");

const AMIGA_LAYOUT: &str = include_str!("../assets/layouts/amiga_layout.toml");

const KDE1_LAYOUT: &str = include_str!("../assets/layouts/kde1_layout.toml");

const PLATINUM_LAYOUT: &str = include_str!("../assets/layouts/platinum_layout.toml");

const VISTA_LAYOUT: &str = include_str!("../assets/layouts/vista_layout.toml");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_bar_uses_no_color_and_a_frosted_one_less_than_glass() {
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
    fn a_bar_can_be_clear_and_a_module_can_have_its_own_color() {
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
        for name in [
            "Apple System 7",
            "macOS",
            "GNOME",
            "elementary",
            "NeXTSTEP",
            "Mac OS 8 / 9",
        ] {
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
        assert_eq!(mac.bars[0].launcher.icon, LauncherIcon::Apple);
        // The apple is black through the icon color style.
        assert_eq!(mac.icons.style, IconStyle::Single);
        assert!(!mac.icons.follow_text && mac.icons.launcher_button);
        assert_eq!(mac.icons.color, "#000000");
        // System 7 keeps the rainbow one.
        let sys7 = Config::parse(layout("Apple System 7")).unwrap();
        assert_eq!(sys7.bars[0].launcher.icon, LauncherIcon::Apple);
        assert_eq!(sys7.icons.style, IconStyle::Color);
    }

    #[test]
    fn launcher_icon_choices_cover_the_new_icons_and_keep_old_names() {
        let old = Config::parse("[[bar]]\n[bar.launcher]\nicon = \"apple_black\"\n").unwrap();
        assert_eq!(old.bars[0].launcher.icon, LauncherIcon::AppleBlack);
        assert_eq!(old.bars[0].launcher.icon.choice(), -1);
        let old = Config::parse("[[bar]]\n[bar.launcher]\nicon = \"blue\"\n").unwrap();
        assert_eq!(old.bars[0].launcher.icon, LauncherIcon::Blue);
        assert_eq!(old.bars[0].launcher.icon.choice(), -1);
        for i in 0..LAUNCHER_ICON_CHOICES.len() as i32 {
            let icon = LauncherIcon::from_choice(i);
            assert_eq!(icon.choice(), i);
            let text = format!("[[bar]]\n[bar.launcher]\nicon = \"{}\"\n", icon.word());
            let cfg = Config::parse(&text).unwrap();
            assert_eq!(cfg.bars[0].launcher.icon, icon);
        }
        assert_eq!(LauncherIcon::from_choice(4), LauncherIcon::Squares);
        assert_eq!(LauncherIcon::from_choice(5), LauncherIcon::Circles);
        assert_eq!(LauncherIcon::from_choice(6), LauncherIcon::Ball);
        assert_eq!(LauncherIcon::from_choice(17), LauncherIcon::Power);
    }

    #[test]
    fn the_launcher_button_uses_its_own_switch() {
        let mut cfg = IconsCfg {
            style: IconStyle::Single,
            follow_text: false,
            color: "#000000".into(),
            launcher: true,
            launcher_button: false,
            ..IconsCfg::default()
        };
        assert_eq!(
            cfg.look_for_launcher("#FFFFFF", "#202020"),
            IconLook::Tint(0, 0, 0)
        );
        assert_eq!(
            cfg.look_for_launcher_button("#FFFFFF", "#202020"),
            IconLook::Color
        );
        cfg.launcher = false;
        cfg.launcher_button = true;
        assert_eq!(cfg.look_for_launcher("#FFFFFF", "#202020"), IconLook::Color);
        assert_eq!(
            cfg.look_for_launcher_button("#FFFFFF", "#202020"),
            IconLook::Tint(0, 0, 0)
        );
    }

    #[test]
    fn the_color_scheme_layouts_share_one_bar() {
        let layout = |name: &str| {
            BUILTIN_LAYOUTS
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("no {name} layout"))
                .1
        };
        let pair = builtin_pair("Gruvbox").expect("no Gruvbox pair");
        let dark = Config::parse(pair.dark).unwrap();
        let light = Config::parse(pair.light).unwrap();
        let dracula = Config::parse(layout("Dracula")).unwrap();
        assert_eq!(dark.bars[0].panel.name, light.bars[0].panel.name);
        assert_eq!(dark.bars.len(), 1);
        assert_eq!(dark.bars[0].panel.edge, Edge::Top);
        assert_eq!(dark.bars[0].panel.thickness, 32);
        assert_eq!(light.bars[0].panel.edge, Edge::Top);
        assert_eq!(light.bars[0].panel.thickness, 32);
        assert_eq!(dracula.bars[0].panel.edge, Edge::Left);
        assert_eq!(dracula.bars[0].panel.thickness, 44);
        let modules = |c: &Config| -> Vec<String> {
            let l = &c.bars[0].layout;
            l.start
                .iter()
                .chain(&l.center)
                .chain(&l.end)
                .map(|i| i.module.clone())
                .collect()
        };
        let want = vec![
            "weather", "media", "launcher", "tasks", "tray", "volume", "recycle", "clock", "system",
        ];
        for c in [&dark, &light, &dracula] {
            assert_eq!(modules(c), want);
            assert_eq!(c.bars[0].launcher.sections, dark.bars[0].launcher.sections);
        }
        assert_eq!(dark.titlebar.skin, TitleBarSkin::GruvboxDark);
        assert_eq!(light.titlebar.skin, TitleBarSkin::GruvboxLight);
        assert_eq!(dracula.titlebar.skin, TitleBarSkin::Dracula);
        assert_ne!(
            light.bars[0].panel.background,
            dark.bars[0].panel.background
        );
        assert_ne!(
            dracula.bars[0].panel.background,
            dark.bars[0].panel.background
        );
    }

    #[test]
    fn a_paired_layout_switches_between_its_dark_and_light_halves() {
        let pair = builtin_pair("Gruvbox").expect("no Gruvbox pair");
        let text = format!(
            "{}\n[wallpaper]\nmode = \"picture\"\npreset = \"gruvboxdark\"\n",
            pair.dark
        )
        .replace(
            "[theme]\n",
            "[theme]\nfollow_windows = true\npair = \"Gruvbox\"\n",
        );
        let path = temp_config("officiumsera_test_pair.toml", &text);
        // The file already holds the dark half: nothing to write.
        assert!(!set_pair_side(&path, false, false).unwrap());
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].panel.background, "#282828");
        assert_eq!(c.titlebar.skin, TitleBarSkin::GruvboxDark);
        assert_eq!(c.theme.pair, "Gruvbox");
        assert_eq!(c.wallpaper.preset, "gruvboxdark");
        // Light Windows mode writes the light half once, wallpaper included.
        assert!(set_pair_side(&path, true, true).unwrap());
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].panel.background, "#FBF1C7");
        assert_eq!(c.titlebar.skin, TitleBarSkin::GruvboxLight);
        assert_eq!(c.wallpaper.preset, "gruvboxlight");
        // A second call finds the right half and writes nothing.
        assert!(!set_pair_side(&path, true, true).unwrap());
        // The bar can take the light Windows mode while the title bar keeps
        // the dark app mode.
        assert!(set_pair_side(&path, true, false).unwrap());
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].panel.background, "#FBF1C7");
        assert_eq!(c.titlebar.skin, TitleBarSkin::GruvboxDark);
        assert_eq!(c.wallpaper.preset, "gruvboxlight");
        // A picture the user chose does not switch with the pair.
        let own = WallpaperCfg {
            preset: "slate".to_string(),
            ..WallpaperCfg::default()
        };
        set_wallpaper(&path, &own).unwrap();
        assert!(set_pair_side(&path, false, false).unwrap());
        let c = Config::load(&path).unwrap();
        assert_eq!(c.bars[0].panel.background, "#282828");
        assert_eq!(c.wallpaper.preset, "slate");
        // A layout that is not a pair does not switch.
        std::fs::write(&path, "[[bar]]\n").unwrap();
        assert!(!set_pair_side(&path, true, true).unwrap());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn gruvbox_pair_switches_icon_colors_with_windows_mode() {
        let pair = builtin_pair("Gruvbox").expect("no Gruvbox pair");
        let text = pair.dark.replace(
            "[theme]\n",
            "[theme]\nfollow_windows = true\npair = \"Gruvbox\"\n",
        );
        let path = temp_config("officiumsera_test_pair_icons.toml", &text);
        let c = Config::load(&path).unwrap();
        assert_eq!(c.icons.style, IconStyle::Two);
        assert_eq!(c.icons.dark, "#7C6F64");
        assert_eq!(c.icons.light, "#FBF1C7");
        // Light Windows mode writes the light half's icon colors.
        assert!(set_pair_side(&path, true, true).unwrap());
        let c = Config::load(&path).unwrap();
        assert_eq!(c.icons.style, IconStyle::Two);
        assert_eq!(c.icons.dark, "#3C3836");
        assert_eq!(c.icons.light, "#D5C4A1");
        assert!(c.icons.tasks && c.icons.tray && c.icons.launcher && c.icons.launcher_button);
        // Already on the light half: nothing to write.
        assert!(!set_pair_side(&path, true, true).unwrap());
        // Back to dark Windows mode brings the dark half's icon colors back.
        assert!(set_pair_side(&path, false, false).unwrap());
        let c = Config::load(&path).unwrap();
        assert_eq!(c.icons.dark, "#7C6F64");
        assert_eq!(c.icons.light, "#FBF1C7");
        // A custom icon color stays when the Windows mode changes.
        set_icons_value(&path, "dark", "\"#112233\"").unwrap();
        let _ = set_pair_side(&path, true, true);
        let c = Config::load(&path).unwrap();
        assert_eq!(c.icons.dark, "#112233");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_theme_options_are_saved_and_kept() {
        let path = temp_config(
            "officiumsera_test_theme.toml",
            "[[bar]]\n\n[theme]\nfollow_windows = false\npair = \"Gruvbox\"\n",
        );
        let c = Config::load(&path).unwrap();
        assert!(!c.theme.follow_windows);
        assert_eq!(c.theme.pair, "Gruvbox");
        set_theme(&path, true, "Dracula", "").unwrap();
        let c = Config::load(&path).unwrap();
        assert!(c.theme.follow_windows);
        assert_eq!(c.theme.pair, "", "Dracula is not a pair");
        set_theme(&path, true, "Windows 11", "follow").unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.theme.pair, "Windows 11");
        assert_eq!(c.theme.windows_mode, "follow");
        // A layout switch keeps the follow switch and leaves the loaded
        // layout's pair and Windows mode as the file has them.
        // The accent source is a program option too.
        set_theme_value(&path, "accent_source", "\"wallpaper\"").unwrap();
        set_theme_value(&path, "accent", "\"#123456\"").unwrap();
        let old = ThemeCfg {
            follow_windows: true,
            pair: "Gruvbox".to_string(),
            windows_mode: "light".to_string(),
            accent_source: "wallpaper".to_string(),
            accent: "#ABCDEF".to_string(),
        };
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, keep_theme_follow(&text, &old).unwrap()).unwrap();
        let c = Config::load(&path).unwrap();
        assert!(c.theme.follow_windows);
        assert_eq!(c.theme.pair, "Windows 11", "the layout keeps its pair");
        assert_eq!(c.theme.windows_mode, "follow");
        assert_eq!(c.theme.accent_source, "wallpaper");
        assert_eq!(c.theme.accent, "#123456", "the layout keeps its accent");
        // Picking an accent color turns the source to Layout.
        set_accent_color(&path, "#224466").unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.theme.accent, "#224466");
        assert_eq!(c.theme.accent_source(), "layout");
        assert_eq!(accent_source_index("wallpaper"), 2);
        assert_eq!(accent_source_word(2), "wallpaper");
        // A fixed mode keeps the pair link but stops the switching.
        set_layout_windows_mode(&path, "dark").unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.theme.windows_mode, "dark");
        assert!(!c.theme.follows_pair());
        assert_eq!(c.layout_windows_mode(), Some(false));
        assert!(!set_pair_side(&path, true, true).unwrap());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_builtin_layouts_bring_their_own_accent_color() {
        for (name, text) in BUILTIN_LAYOUTS {
            let c = Config::parse(text).unwrap();
            assert!(
                parse_color(&c.theme.accent).is_some(),
                "{name} has no accent color"
            );
        }
        let dracula = Config::parse(
            BUILTIN_LAYOUTS
                .iter()
                .find(|(n, _)| *n == "Dracula")
                .unwrap()
                .1,
        )
        .unwrap();
        assert_eq!(dracula.theme.accent.to_ascii_uppercase(), "#BD93F9");
        let gruvbox = builtin_pair("Gruvbox").unwrap();
        let dark = Config::parse(gruvbox.dark).unwrap();
        let light = Config::parse(gruvbox.light).unwrap();
        assert_eq!(dark.theme.accent.to_ascii_uppercase(), "#FE8019");
        assert_eq!(light.theme.accent.to_ascii_uppercase(), "#AF3A03");
        let windows = builtin_pair("Windows 11").unwrap();
        for text in [windows.dark, windows.light] {
            let c = Config::parse(text).unwrap();
            assert!(parse_color(&c.theme.accent).is_some());
        }
        let def = Config::builtin();
        assert_eq!(def.theme.accent_source(), "layout");
        assert_eq!(def.theme.accent.to_ascii_uppercase(), "#3DAEE9");
    }

    #[test]
    fn the_default_layout_has_a_light_half_and_is_a_pair() {
        let pair = builtin_pair("Default").expect("no Default pair");
        let dark = Config::parse(pair.dark).unwrap();
        let light = Config::parse(pair.light).unwrap();
        assert_eq!(dark.titlebar.skin, TitleBarSkin::Slate);
        assert_eq!(light.titlebar.skin, TitleBarSkin::SlateLight);
        assert_ne!(
            dark.bars[0].panel.background,
            light.bars[0].panel.background
        );
        assert_eq!(dark.bars.len(), light.bars.len());
        // A new config follows Windows and starts on the Default pair.
        let def = Config::builtin();
        assert!(def.theme.follow_windows);
        assert_eq!(def.theme.pair, "Default");
        assert_eq!(def.theme.windows_mode, "follow");
        assert!(def.theme.follows_pair());
        assert_eq!(def.layout_windows_mode(), None);
        // The light title bar is a built-in skin with its own code.
        assert_eq!(TitleBarSkin::SlateLight.label(), "Slate Light");
        assert_eq!(TitleBarSkin::SlateLight.word(), "slate_light");
        assert_eq!(TitleBarSkin::SlateLight.code(), 32);
        assert_eq!(TitleBarSkin::from_choice(32), TitleBarSkin::SlateLight);
        assert_eq!(
            TitleBarSkin::ALL[TitleBarSkin::SlateLight.code() as usize],
            TitleBarSkin::SlateLight
        );
    }

    #[test]
    fn the_island_pair_switches_both_its_custom_title_bar_and_wallpaper() {
        let pair = builtin_pair("Island").expect("no Island pair");
        let dark = Config::parse(pair.dark).unwrap();
        let light = Config::parse(pair.light).unwrap();
        assert_eq!(dark.titlebar.skin, TitleBarSkin::Custom);
        assert_eq!(light.titlebar.skin, TitleBarSkin::Custom);
        assert_ne!(dark.titlebar.custom, light.titlebar.custom);
        let text = format!("{}\n", pair.dark).replace(
            "[theme]\n",
            "[theme]\nfollow_windows = true\npair = \"Island\"\n",
        );
        let path = temp_config("officiumsera_test_island_pair.toml", &text);
        set_wallpaper(
            &path,
            &WallpaperCfg {
                preset: "islanddark".to_string(),
                ..WallpaperCfg::default()
            },
        )
        .unwrap();
        assert_eq!(
            Config::load(&path).unwrap().titlebar.custom,
            dark.titlebar.custom
        );
        // The light Windows mode gives the light bar, custom title bar and
        // wallpaper.
        assert!(set_pair_side(&path, true, true).unwrap());
        let c = Config::load(&path).unwrap();
        assert_eq!(c.titlebar.custom, light.titlebar.custom);
        assert_eq!(c.bars[0].panel.background, "#EEF1F5");
        assert_eq!(c.wallpaper.preset, "islandlight");
        // A second call finds the right half and writes nothing.
        assert!(!set_pair_side(&path, true, true).unwrap());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn every_layout_that_is_not_a_pair_sets_its_windows_mode() {
        for (name, _) in BUILTIN_LAYOUTS {
            let pair = builtin_pair(name).is_some();
            assert_eq!(
                builtin_layout_mode(name).is_none(),
                pair,
                "{name} has the wrong Windows mode"
            );
        }
        for (name, _) in BUILTIN_MODES {
            assert!(
                BUILTIN_LAYOUTS.iter().any(|(n, _)| n == name),
                "{name} is not a built-in layout"
            );
        }
    }

    #[test]
    fn a_custom_layout_uses_its_windows_mode() {
        // A layout without a choice takes the mode of its look.
        let dark = Config::parse(
            "[[bar]]\n[bar.panel]\nbackground = \"#252A30\"\ntext_color = \"#FFFFFF\"\n",
        )
        .unwrap();
        assert_eq!(dark.layout_windows_mode(), Some(false));
        let light = Config::parse(
            "[[bar]]\n[bar.panel]\nbackground = \"#EEF1F5\"\ntext_color = \"#1B2430\"\n",
        )
        .unwrap();
        assert_eq!(light.layout_windows_mode(), Some(true));
        // A pair with the follow mode switches with Windows.
        let island = format!("{}\n", builtin_pair("Island").unwrap().dark).replace(
            "[theme]\n",
            "[theme]\nfollow_windows = true\npair = \"Island\"\n",
        );
        let follow = Config::parse(&island).unwrap();
        assert_eq!(follow.theme.windows_mode, "follow");
        assert!(follow.theme.follows_pair());
        assert_eq!(follow.layout_windows_mode(), None);
        // The same layout with a fixed mode keeps its pair link but does not
        // switch with Windows.
        let fixed = island.replace(
            "pair = \"Island\"",
            "pair = \"Island\"\nwindows_mode = \"light\"",
        );
        let mut fixed = Config::parse(&fixed).unwrap();
        assert_eq!(fixed.layout_windows_mode(), Some(true));
        assert!(!fixed.theme.follows_pair());
        assert!(!fixed.apply_pair_side(false, false));
        // A mode the program does not know is dropped, and "follow" without a
        // pair becomes no choice.
        let bad = Config::parse("[[bar]]\n[theme]\nwindows_mode = \"plaid\"\n").unwrap();
        assert_eq!(bad.theme.windows_mode, "");
        let orphan = Config::parse("[[bar]]\n[theme]\nwindows_mode = \"follow\"\n").unwrap();
        assert_eq!(orphan.theme.windows_mode, "");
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
    fn the_builtin_layouts_choose_their_title_bar_skin() {
        let layout = |name: &str| {
            Config::parse(
                BUILTIN_LAYOUTS
                    .iter()
                    .find(|(n, _)| *n == name)
                    .unwrap_or_else(|| panic!("no {name} layout"))
                    .1,
            )
            .unwrap()
        };
        let def = layout("Default");
        assert!(def.titlebar.enabled);
        assert_eq!(def.titlebar.skin, TitleBarSkin::Slate);
        let w9x = layout("Windows 9X");
        assert!(w9x.titlebar.enabled);
        assert_eq!(w9x.titlebar.skin, TitleBarSkin::Win9x);
        let sys7 = layout("Apple System 7");
        assert!(sys7.titlebar.enabled);
        assert_eq!(sys7.titlebar.skin, TitleBarSkin::System7);
        let mac = layout("macOS");
        assert!(mac.titlebar.enabled);
        assert_eq!(mac.titlebar.skin, TitleBarSkin::Aqua);
        assert_eq!(layout("Windows XP").titlebar.skin, TitleBarSkin::WinXp);
        assert_eq!(layout("Windows 7").titlebar.skin, TitleBarSkin::Win7);
        let pair = |name: &str, dark: bool| {
            let p = builtin_pair(name).unwrap_or_else(|| panic!("no {name} pair"));
            Config::parse(if dark { p.dark } else { p.light }).unwrap()
        };
        assert_eq!(
            pair("Windows 10", true).titlebar.skin,
            TitleBarSkin::Win10Dark
        );
        assert_eq!(pair("Windows 10", false).titlebar.skin, TitleBarSkin::Win10);
        assert_eq!(
            pair("Windows 11", true).titlebar.skin,
            TitleBarSkin::Win10Dark
        );
        assert_eq!(pair("Windows 11", false).titlebar.skin, TitleBarSkin::Win10);
        let gnome = layout("GNOME");
        assert!(gnome.titlebar.enabled);
        assert_eq!(gnome.titlebar.skin, TitleBarSkin::Gnome);
        let elementary = layout("elementary");
        assert!(elementary.titlebar.enabled);
        assert_eq!(elementary.titlebar.skin, TitleBarSkin::Elementary);
        assert_eq!(layout("MATE").titlebar.skin, TitleBarSkin::Gnome);
        assert_eq!(layout("BeOS Deskbar").titlebar.skin, TitleBarSkin::BeOS);
        assert_eq!(layout("NeXTSTEP").titlebar.skin, TitleBarSkin::NextStep);
        assert_eq!(layout("Windows 3.1").titlebar.skin, TitleBarSkin::Win31);
        assert_eq!(layout("CDE Panel").titlebar.skin, TitleBarSkin::Cde);
        assert_eq!(layout("Amiga Workbench").titlebar.skin, TitleBarSkin::Amiga);
        assert_eq!(layout("KDE 1 / 2").titlebar.skin, TitleBarSkin::Kde1);
        assert_eq!(layout("Mac OS 8 / 9").titlebar.skin, TitleBarSkin::Platinum);
        assert_eq!(layout("Windows Vista").titlebar.skin, TitleBarSkin::Vista);
        assert_eq!(layout("Plate").titlebar.skin, TitleBarSkin::Plate);
        assert_eq!(layout("Dock").titlebar.skin, TitleBarSkin::Dock);
        assert_eq!(layout("Ink").titlebar.skin, TitleBarSkin::Ink);
        assert_eq!(
            layout("Windows Whistler").titlebar.skin,
            TitleBarSkin::Whistler
        );
        assert_eq!(
            layout("Windows Longhorn").titlebar.skin,
            TitleBarSkin::Longhorn
        );
        assert_eq!(layout("Windows 8").titlebar.skin, TitleBarSkin::Win8);
        assert_eq!(layout("KDE Breeze").titlebar.skin, TitleBarSkin::Breeze);
        assert_eq!(pair("Ubuntu", true).titlebar.skin, TitleBarSkin::Ambiance);
        assert_eq!(pair("Ubuntu", false).titlebar.skin, TitleBarSkin::Radiance);
        assert_eq!(layout("OS/2 Warp").titlebar.skin, TitleBarSkin::Os2);
    }

    #[test]
    fn custom_title_bar_settings_are_saved_and_kept() {
        let path = temp_config(
            "officiumsera_test_titlebar_custom.toml",
            "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"custom\"\nblacklist = []\n",
        );
        let c = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(c.titlebar.skin, TitleBarSkin::Custom);
        assert_eq!(c.titlebar.custom, TitleBarCustomCfg::default());
        set_titlebar_custom_value(&path, "caption", "\"#112233\"").unwrap();
        set_titlebar_custom_value(&path, "height", "34").unwrap();
        set_titlebar_custom_value(&path, "glyphs", "\"triangles\"").unwrap();
        set_titlebar_custom_value(&path, "button_style", "\"squares\"").unwrap();
        set_titlebar_custom_value(&path, "glyph_mode", "\"hover\"").unwrap();
        let c = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(c.titlebar.skin, TitleBarSkin::Custom);
        assert_eq!(c.titlebar.custom.caption, "#112233");
        assert_eq!(c.titlebar.custom.height, 34);
        assert_eq!(c.titlebar.custom.glyphs, TitleBarGlyphs::Triangles);
        assert_eq!(c.titlebar.custom.button_style, ButtonStyle::Squares);
        assert_eq!(c.titlebar.custom.glyph_mode, TitleBarGlyphMode::Hover);
        // The rest of the custom look takes its defaults.
        assert_eq!(c.titlebar.custom.caption_inactive, "#20252A");
        assert!(c.titlebar.custom.bold);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_vertical_bars_button_style_reads_and_saves() {
        assert_eq!(ButtonStyle::Bars.label(), "Vertical bars");
        assert_eq!(ButtonStyle::Bars.word(), "bars");
        assert_eq!(ButtonStyle::Bars.code(), 3);
        assert_eq!(ButtonStyle::from_choice(3), ButtonStyle::Bars);
        let c = Config::parse(
            "[[bar]]\n\n[titlebar]\nskin = \"custom\"\n\n[titlebar.custom]\nbutton_style = \"bars\"\n",
        )
        .unwrap();
        assert_eq!(c.titlebar.custom.button_style, ButtonStyle::Bars);
    }

    #[test]
    fn an_old_custom_title_bar_reads_as_a_layout() {
        let text = "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"custom\"\n\n[titlebar.custom]\ntitle_align = \"center\"\nbutton_side = \"left\"\nbutton_order = \"close,min,max\"\n";
        let c = Config::parse(text).unwrap();
        let layout = c.titlebar.custom.layout();
        assert_eq!(layout[0], vec!["close", "min", "max"]);
        assert_eq!(layout[1], vec!["title"]);
        assert!(layout[2].is_empty());
        // The default look is the title on the left and the buttons on the right.
        let d = TitleBarCustomCfg::default().layout();
        assert_eq!(d[0], vec!["title"]);
        assert!(d[1].is_empty());
        assert_eq!(d[2], vec!["min", "max", "close"]);
    }

    #[test]
    fn an_old_saved_look_replaces_the_layout_in_the_config() {
        let path = temp_config(
            "officiumsera_test_titlebar_old_apply.toml",
            "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"custom\"\n\n[titlebar.custom]\nlayout_left = [\"title\"]\nlayout_center = []\nlayout_right = [\"min\", \"max\", \"close\"]\n",
        );
        let old_text =
            "title_align = \"center\"\nbutton_side = \"left\"\nbutton_order = \"close,min,max\"\n";
        let old: TitleBarCustomCfg = toml::from_str(old_text).unwrap();
        set_titlebar_custom(&path, &old).unwrap();
        let c = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let layout = c.titlebar.custom.layout();
        assert_eq!(layout[0], vec!["close", "min", "max"]);
        assert_eq!(layout[1], vec!["title"]);
        assert!(layout[2].is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_title_bar_layout_is_saved_and_keeps_close() {
        let path = temp_config(
            "officiumsera_test_titlebar_zones.toml",
            "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"custom\"\n",
        );
        let left = vec!["min".to_string(), "pin".to_string()];
        let center = vec!["title".to_string()];
        let right = vec!["rollup".to_string(), "max".to_string()];
        set_titlebar_layout(&path, &left, &center, &right).unwrap();
        let c = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let layout = c.titlebar.custom.layout();
        assert_eq!(layout[0], vec!["min", "pin"]);
        assert_eq!(layout[1], vec!["title"]);
        assert_eq!(layout[2], vec!["rollup", "max", "close"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn pin_and_rollup_title_bar_parts_are_clean_words() {
        assert_eq!(clean_titlebar_part("Pin"), "pin");
        assert_eq!(clean_titlebar_part("roll-up"), "rollup");
        assert_eq!(clean_titlebar_part("rollup"), "rollup");
        let left = vec!["title".to_string()];
        let center = vec!["pin".to_string(), "pin".to_string()];
        let right = vec!["close".to_string(), "rollup".to_string()];
        let layout = clean_titlebar_layout(&left, &center, &right);
        assert_eq!(layout[0], vec!["title"]);
        assert_eq!(layout[1], vec!["pin"]);
        assert_eq!(layout[2], vec!["close", "rollup"]);
    }

    #[test]
    fn a_saved_title_bar_can_be_used_again() {
        let dir =
            std::env::temp_dir().join(format!("officiumsera-titlebars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = TitleBarCustomCfg::default();
        cfg.caption = "#ABCDEF".into();
        cfg.height = 40;
        cfg.thickness = 3;
        cfg.bold = false;
        cfg.glyphs = TitleBarGlyphs::Triangles;
        cfg.button_style = ButtonStyle::Squares;
        cfg.glyph_mode = TitleBarGlyphMode::None;
        let clean = save_titlebar_in(&dir, "My Bar", &cfg).unwrap();
        assert_eq!(clean, "My Bar");
        assert_eq!(titlebar_names_in(&dir), vec!["My Bar".to_string()]);
        assert_eq!(load_titlebar_in(&dir, &clean).unwrap(), cfg);
        // A second name sorts without case.
        save_titlebar_in(&dir, "another", &TitleBarCustomCfg::default()).unwrap();
        assert_eq!(
            titlebar_names_in(&dir),
            vec!["another".to_string(), "My Bar".to_string()]
        );
        // Writing the look into the config replaces every field.
        let path = temp_config(
            "officiumsera_test_titlebar_named.toml",
            "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"custom\"\n",
        );
        set_titlebar_custom_value(&path, "caption", "\"#000000\"").unwrap();
        set_titlebar_custom(&path, &cfg).unwrap();
        let c = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(c.titlebar.custom.caption, cfg.caption);
        assert_eq!(c.titlebar.custom.height, cfg.height);
        assert_eq!(c.titlebar.custom.layout(), cfg.layout());
        assert_eq!(c.titlebar.custom.button_style, ButtonStyle::Squares);
        assert_eq!(c.titlebar.custom.glyph_mode, TitleBarGlyphMode::None);
        let _ = std::fs::remove_file(&path);
        remove_titlebar_in(&dir, &clean).unwrap();
        assert_eq!(titlebar_names_in(&dir), vec!["another".to_string()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_saved_launcher_panel_can_be_used_again() {
        let dir = std::env::temp_dir().join(format!("officiumsera-panels-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut cfg = LauncherCfg::default();
        cfg.show_search = false;
        cfg.show_user = false;
        cfg.show_shortcuts = false;
        cfg.show_apps = false;
        cfg.show_power = false;
        cfg.sections = vec!["pinned 0 0 10 18".to_string()];
        let clean = save_launcher_panel_in(&dir, "My Panel", &cfg).unwrap();
        assert_eq!(clean, "My Panel");
        assert_eq!(saved_names_in(&dir), vec!["My Panel".to_string()]);
        let text = std::fs::read_to_string(dir.join("My Panel.toml")).unwrap();
        let saved: SavedLauncherPanel = toml::from_str(&text).unwrap();
        assert!(!saved.show_search);
        assert!(!saved.show_user);
        assert!(!saved.show_apps);
        assert!(saved.show_pinned);
        assert!(saved.sections.iter().any(|s| s == "pinned 0 0 10 18"));
        let flags = saved.flags();
        assert_eq!(flags.len(), LAUNCHER_SECTION_COUNT);
        assert!(flags.iter().any(|(key, on)| *key == "show_apps" && !*on));
        let back = format!("[[bar]]\n\n[bar.launcher]\n{text}");
        let c = Config::parse(&back).unwrap();
        let layout = c.bars[0].launcher.section_layout();
        assert!(layout.custom);
        assert!(!layout.visible[0]);
        assert!(layout.visible[2]);
        assert!(!layout.visible[5]);
        assert_eq!(
            layout.rects[2],
            LauncherRect {
                x: 0,
                y: 0,
                w: 10,
                h: 18
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_title_bar_skin_has_a_builtin_layout() {
        for skin in TitleBarSkin::ALL {
            // The custom skin is the user's own look, not a built-in layout.
            if skin == TitleBarSkin::Custom {
                continue;
            }
            let found = BUILTIN_LAYOUTS
                .iter()
                .any(|(_, text)| Config::parse(text).is_ok_and(|c| c.titlebar.skin == skin))
                || BUILTIN_PAIRS.iter().any(|p| {
                    [p.dark, p.light]
                        .iter()
                        .any(|text| Config::parse(text).is_ok_and(|c| c.titlebar.skin == skin))
                });
            assert!(found, "no layout uses the title bar skin {}", skin.word());
        }
    }

    #[test]
    fn every_builtin_layout_uses_a_12_hour_clock() {
        for (name, text) in BUILTIN_LAYOUTS {
            let c = Config::parse(text).unwrap();
            for bar in &c.bars {
                let has_clock = bar
                    .layout
                    .start
                    .iter()
                    .chain(&bar.layout.center)
                    .chain(&bar.layout.end)
                    .any(|i| i.module == "clock");
                if has_clock {
                    assert_eq!(
                        bar.clock.format,
                        ClockFormat::H12,
                        "{name} uses a 24-hour clock"
                    );
                }
            }
        }
    }

    #[test]
    fn a_layout_brings_its_title_bar_switch_and_skin_but_keeps_the_blacklist() {
        // Loading a layout replaces the config with the layout text, then
        // keeps only the shared blacklist from the current file.
        let path = temp_config(
            "officiumsera_test_titlebar_layout.toml",
            "[[bar]]\n\n[titlebar]\nenabled = false\nskin = \"win10\"\nblacklist = [\"game.exe\", \"tool.exe\"]\n",
        );
        let old = Config::load(&path).unwrap();
        std::fs::write(
            &path,
            "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"system7\"\nblacklist = []\n",
        )
        .unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let text = keep_titlebar_blacklist(&text, &old.titlebar.blacklist).unwrap();
        std::fs::write(&path, text).unwrap();
        let c = Config::load(&path).unwrap();
        assert!(c.titlebar.enabled);
        assert_eq!(c.titlebar.skin, TitleBarSkin::System7);
        assert_eq!(c.titlebar.blacklist, vec!["game.exe", "tool.exe"]);
        // A built-in layout without a [titlebar] table takes the safe default
        // for the switch and skin, and still gains the shared blacklist.
        let text = keep_titlebar_blacklist("[[bar]]\n", &old.titlebar.blacklist).unwrap();
        std::fs::write(&path, text).unwrap();
        let c = Config::load(&path).unwrap();
        assert!(!c.titlebar.enabled);
        assert_eq!(c.titlebar.skin, TitleBarSkin::Win9x);
        assert_eq!(c.titlebar.blacklist, vec!["game.exe", "tool.exe"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_show_desktop_icon_options_read_back() {
        let c = Config::parse(
            "[[bar]]\n\n[bar.showdesktop]\nicon = \"window\"\nbackground = \"#112233\"\n",
        )
        .unwrap();
        assert_eq!(c.bars[0].showdesktop.icon, ShowDesktopIcon::Window);
        assert_eq!(c.bars[0].tint("showdesktop"), Some((0x11, 0x22, 0x33)));
        for (i, icon) in [
            ShowDesktopIcon::None,
            ShowDesktopIcon::Window,
            ShowDesktopIcon::Monitor,
            ShowDesktopIcon::Overlap,
            ShowDesktopIcon::Desktop,
            ShowDesktopIcon::Classic,
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(icon.code(), i as i32);
            assert_eq!(ShowDesktopIcon::from_choice(i as i32), icon);
        }
        // The old Windows names still read from an existing config file.
        for (old, icon) in [
            ("win7", ShowDesktopIcon::Window),
            ("win10", ShowDesktopIcon::Monitor),
            ("win11", ShowDesktopIcon::Overlap),
            ("winxp", ShowDesktopIcon::Desktop),
        ] {
            let text = format!("[[bar]]\n\n[bar.showdesktop]\nicon = \"{old}\"\n");
            let c = Config::parse(&text).unwrap();
            assert_eq!(c.bars[0].showdesktop.icon, icon, "{old}");
        }
        let defaults = Config::parse("[[bar]]\n").unwrap();
        assert_eq!(defaults.bars[0].showdesktop.icon, ShowDesktopIcon::Window);
        let none = Config::parse("[[bar]]\n\n[bar.showdesktop]\nicon = \"none\"\n").unwrap();
        assert_eq!(none.bars[0].showdesktop.icon, ShowDesktopIcon::None);
    }

    #[test]
    fn the_windows_layouts_place_show_desktop_where_their_taskbar_had_it() {
        let layout = |name: &str| {
            Config::parse(
                BUILTIN_LAYOUTS
                    .iter()
                    .find(|(n, _)| *n == name)
                    .unwrap_or_else(|| panic!("no {name} layout"))
                    .1,
            )
            .unwrap()
        };
        let win7 = layout("Windows 7");
        let last = win7.bars[0].layout.end.last().expect("no end items");
        assert_eq!(last.module, "showdesktop");
        assert_eq!(win7.bars[0].showdesktop.icon, ShowDesktopIcon::None);
        for name in ["Windows 10", "Windows 11"] {
            let p = builtin_pair(name).unwrap_or_else(|| panic!("no {name} pair"));
            for c in [
                Config::parse(p.dark).unwrap(),
                Config::parse(p.light).unwrap(),
            ] {
                let bar = &c.bars[0];
                let last = bar.layout.end.last().expect("no end items");
                assert_eq!(last.module, "showdesktop", "{name}");
                assert_eq!(bar.showdesktop.icon, ShowDesktopIcon::None, "{name}");
            }
        }
        for name in ["Windows 9X", "Windows XP", "Windows Vista"] {
            let c = layout(name);
            let bar = &c.bars[0];
            assert_eq!(bar.layout.start[0].module, "launcher", "{name}");
            assert_eq!(bar.layout.start[1].module, "showdesktop", "{name}");
            assert_ne!(bar.showdesktop.icon, ShowDesktopIcon::None, "{name}");
        }
        assert_eq!(
            layout("Windows 9X").bars[0].showdesktop.icon,
            ShowDesktopIcon::Classic
        );
        assert_eq!(
            layout("Windows XP").bars[0].showdesktop.icon,
            ShowDesktopIcon::Classic
        );
    }

    #[test]
    fn a_bar_copy_drops_the_tray_and_takes_its_screen() {
        let text = "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"bottom\"\n\n[[bar.layout.end]]\nmodule = \"tray\"\nsize = 120\n\n[[bar.layout.end]]\nmodule = \"clock\"\nsize = 90\n";
        let lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();
        let copy = copy_bar_block(&lines, "One (screen 2)", 2).unwrap();
        let copy_text = copy.join("\n");
        assert!(
            copy_text.contains("name = \"One (screen 2)\""),
            "{copy_text}"
        );
        assert!(copy_text.contains("monitor = 2"), "{copy_text}");
        assert!(!copy_text.contains("module = \"tray\""), "{copy_text}");
        assert!(copy_text.contains("module = \"clock\""), "{copy_text}");
        let cfg = Config::parse(&copy_text).unwrap();
        assert_eq!(cfg.bars.len(), 1);
        assert_eq!(cfg.bars[0].panel.monitor, 2);
        assert_eq!(cfg.bars[0].layout.end.len(), 1);
        assert_eq!(cfg.bars[0].layout.end[0].module, "clock");
    }

    #[test]
    fn the_layout_label_names_the_layout_and_marks_changes() {
        assert_eq!(layout_label(Some("My bar"), None, false), "My bar");
        assert_eq!(layout_label(Some("My bar"), None, true), "My bar [Unsaved]");
        assert_eq!(layout_label(None, Some("Windows 7"), false), "Windows 7");
        assert_eq!(
            layout_label(None, Some("Windows 7"), true),
            "Windows 7 [Unsaved]"
        );
        assert_eq!(layout_label(None, None, false), "Custom");
        assert_eq!(layout_label(None, None, true), "Custom [Unsaved]");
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
    fn the_titlebar_settings_read_and_save() {
        let c = Config::parse(
            // An old `layout` key (the removed frame size option) is ignored.
            "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"system7\"\nlayout = \"custom\"\nblacklist = [\" Game \", \"game.exe\", \"\", \"app.EXE\"]\n",
        )
        .unwrap();
        assert!(c.titlebar.enabled);
        assert_eq!(c.titlebar.skin, TitleBarSkin::System7);
        assert_eq!(c.titlebar.blacklist, vec!["game.exe", "app.exe"]);
        // A file without the table takes the safe defaults: off, Windows 9X.
        let c = Config::parse("[[bar]]\n").unwrap();
        assert!(!c.titlebar.enabled);
        assert_eq!(c.titlebar.skin, TitleBarSkin::Win9x);
        // The old skin word still reads, and the new skins read by name.
        let old = Config::parse("[[bar]]\n\n[titlebar]\nskin = \"win95\"\n").unwrap();
        assert_eq!(old.titlebar.skin, TitleBarSkin::Win9x);
        for (word, skin) in [
            ("win9x", TitleBarSkin::Win9x),
            ("system7", TitleBarSkin::System7),
            ("winxp", TitleBarSkin::WinXp),
            ("win7", TitleBarSkin::Win7),
            ("win10", TitleBarSkin::Win10),
            ("aqua", TitleBarSkin::Aqua),
            ("beos", TitleBarSkin::BeOS),
            ("nextstep", TitleBarSkin::NextStep),
            ("win31", TitleBarSkin::Win31),
            ("cde", TitleBarSkin::Cde),
            ("amiga", TitleBarSkin::Amiga),
            ("kde1", TitleBarSkin::Kde1),
            ("platinum", TitleBarSkin::Platinum),
            ("vista", TitleBarSkin::Vista),
        ] {
            let c = Config::parse(&format!("[[bar]]\n\n[titlebar]\nskin = \"{word}\"\n")).unwrap();
            assert_eq!(c.titlebar.skin, skin, "{word}");
            assert_eq!(skin.word(), word);
            assert_eq!(TitleBarSkin::from_choice(skin.code()), skin);
        }
        let path = temp_config("officiumsera-titlebar.toml", "[[bar]]\n");
        set_titlebar_value(&path, "enabled", "true").unwrap();
        set_titlebar_blacklist(&path, &["game".to_string(), "player.exe".to_string()]).unwrap();
        let c = Config::load(&path).unwrap();
        assert!(c.titlebar.enabled);
        assert_eq!(c.titlebar.blacklist, vec!["game.exe", "player.exe"]);
        let _ = std::fs::remove_file(&path);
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
    fn clipboard_defaults_and_limits_are_safe() {
        let c = Config::builtin();
        assert_eq!(c.clipboard.items, 8);
        assert_eq!(c.clipboard.pins, 5);
        let c = Config::parse("[[bar]]\n[clipboard]\nitems = 99\npins = 0\n").unwrap();
        assert_eq!(c.clipboard.items, CLIPBOARD_ITEMS_MAX);
        assert_eq!(c.clipboard.pins, CLIPBOARD_PINS_MIN);
        let c = Config::parse("[[bar]]\n[clipboard]\nitems = 1\npins = 9\n").unwrap();
        assert_eq!(c.clipboard.items, CLIPBOARD_ITEMS_MIN);
        assert_eq!(c.clipboard.pins, CLIPBOARD_PINS_MAX);
    }

    #[test]
    fn set_clipboard_value_adds_the_table_when_missing() {
        let path = temp_config(
            "officiumsera_test_clipboard.toml",
            "[[bar]]\n\n[bar.panel]\nedge = \"bottom\"\n",
        );
        set_clipboard_value(&path, "items", "6").unwrap();
        set_clipboard_value(&path, "pins", "4").unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.clipboard.items, 6);
        assert_eq!(c.clipboard.pins, 4);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn builtin_icon_styles_fit_their_layouts() {
        let layout = |name: &str| {
            BUILTIN_LAYOUTS
                .iter()
                .find(|(n, _)| *n == name)
                .unwrap_or_else(|| panic!("no {name} layout"))
                .1
        };
        let next = Config::parse(layout("NeXTSTEP")).unwrap();
        assert_eq!(next.icons.style, IconStyle::Greyscale);
        assert!(next.icons.tasks && next.icons.tray);
        let console = Config::parse(layout("Console")).unwrap();
        assert_eq!(console.icons.style, IconStyle::Two);
        assert!(!console.icons.follow_text && console.icons.tasks && console.icons.tray);
        assert_eq!(console.icons.dark, "#202020");
        assert_eq!(console.icons.light, "#F5F5F5");
        for name in ["Minimal", "Ink"] {
            let cfg = Config::parse(layout(name)).unwrap();
            assert_eq!(cfg.icons.style, IconStyle::Two, "{name}");
            assert!(cfg.icons.follow_text, "{name}");
            assert!(cfg.icons.tasks && cfg.icons.tray, "{name}");
        }
        let gruvbox_light = builtin_pair("Gruvbox").unwrap().light;
        for (name, text) in [
            ("Gruvbox", layout("Gruvbox")),
            ("Gruvbox Light", gruvbox_light),
            ("Dracula", layout("Dracula")),
        ] {
            let cfg = Config::parse(text).unwrap();
            assert_eq!(cfg.icons.style, IconStyle::Two, "{name}");
            assert!(!cfg.icons.follow_text, "{name}");
            assert!(
                cfg.icons.tasks
                    && cfg.icons.tray
                    && cfg.icons.launcher
                    && cfg.icons.launcher_button,
                "{name}"
            );
        }
        // The Windows layouts draw the 2x2 squares in one blue.
        for name in ["Windows 11", "Windows 10", "Windows 8", "Windows Longhorn"] {
            let cfg = Config::parse(layout(name)).unwrap();
            assert_eq!(cfg.bars[0].launcher.icon, LauncherIcon::Squares, "{name}");
            assert_eq!(cfg.icons.style, IconStyle::Single, "{name}");
            assert!(
                !cfg.icons.follow_text && cfg.icons.launcher_button,
                "{name}"
            );
            assert_eq!(cfg.icons.color, "#2B7CD3", "{name}");
            assert!(!cfg.icons.tasks && !cfg.icons.tray, "{name}");
        }
        for name in ["Windows 10", "Windows 11"] {
            let pair = builtin_pair(name).unwrap();
            let dark = Config::parse(pair.dark).unwrap();
            let light = Config::parse(pair.light).unwrap();
            assert_eq!(dark.icons, light.icons, "{name}");
            assert_eq!(light.bars[0].launcher.icon, LauncherIcon::Squares);
        }
        // The launcher button icons that match the older layouts.
        for (name, icon) in [
            ("Amiga Workbench", LauncherIcon::Ball),
            ("BeOS Deskbar", LauncherIcon::Feather),
            ("NeXTSTEP", LauncherIcon::Cube),
            ("KDE Breeze", LauncherIcon::Gear),
            ("KDE 1 / 2", LauncherIcon::Gear),
            ("CDE Panel", LauncherIcon::Window),
            ("OS/2 Warp", LauncherIcon::Ring),
            ("GNOME", LauncherIcon::Footprint),
            ("MATE", LauncherIcon::Leaf),
            ("Dock", LauncherIcon::Rocket),
        ] {
            let cfg = Config::parse(layout(name)).unwrap();
            assert!(
                cfg.bars.iter().any(|b| b.launcher.icon == icon),
                "{name} does not use the {icon:?} launcher icon"
            );
        }
        // Every built-in layout brings its own icon style, so the button color
        // of one layout does not stay on the next one.
        for (name, text) in BUILTIN_LAYOUTS {
            assert!(has_table(text, "[icons]"), "{name} has no [icons] table");
        }
    }

    #[test]
    fn a_layout_without_an_icons_table_keeps_the_current_style() {
        let next = BUILTIN_LAYOUTS
            .iter()
            .find(|(n, _)| *n == "NeXTSTEP")
            .unwrap()
            .1;
        assert!(has_table(next, "[icons]"));
        let path = temp_config("officiumsera_test_icons_keep.toml", "[[bar]]\n");
        let old = IconsCfg {
            style: IconStyle::Two,
            launcher: true,
            launcher_button: true,
            ..IconsCfg::default()
        };
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, keep_icons(&text, &old).unwrap()).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.icons.style, IconStyle::Two);
        assert!(c.icons.launcher && c.icons.launcher_button);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn task_icon_size_follows_the_bar_and_never_passes_it() {
        let mut tasks = TasksCfg::default();
        assert_eq!(tasks.icon_logical(48), 24.0);
        assert_eq!(tasks.icon_logical(32), 16.0);
        tasks.icon_size = 32;
        assert_eq!(tasks.icon_logical(48), 32.0);
        // A 32 px bar keeps 8 px for the button around the icon.
        assert_eq!(tasks.icon_logical(32), 24.0);
        tasks.icon_size = 20;
        assert_eq!(tasks.icon_logical(32), 20.0);
        assert_eq!(tasks.icon_logical(120), 20.0);
    }

    #[test]
    fn every_builtin_layout_stays_clean_after_load() {
        for (i, (name, text)) in BUILTIN_LAYOUTS.iter().enumerate() {
            let path = temp_config(&format!("officiumsera_test_builtin_clean_{i}.toml"), text);
            // What load_builtin keeps from the config in use.
            set_task_pins(&path, &["notepad.exe".to_string()]).unwrap();
            set_task_order(&path, &["notepad.exe".to_string(), "calc.exe".to_string()]).unwrap();
            set_launcher_list(&path, "pinned", &["notepad".to_string()]).unwrap();
            set_shared_lists(
                &path,
                "tray",
                &[
                    ("order", vec!["a".to_string()]),
                    ("hidden", vec!["b".to_string()]),
                ],
            )
            .unwrap();
            let old = Config::load(&path).unwrap();
            // Load the built-in text again, then keep the lists like load_builtin.
            let kept = keep_shared_lists(text, &old).unwrap();
            std::fs::write(&path, kept).unwrap();
            let (_, cursor) = builtin_style(name);
            set_wallpaper(&path, &builtin_wallpaper(name)).unwrap();
            set_cursors_value(&path, cursor).unwrap();
            // write_baseline lets the upgrades settle, then copies the file.
            Config::load(&path).unwrap();
            let base = std::fs::read(&path).unwrap();
            // The watcher reloads the config: the file must stay as the baseline.
            Config::load(&path).unwrap();
            let after = std::fs::read(&path).unwrap();
            assert!(
                base == after,
                "{name} changes after load: {} -> {}",
                String::from_utf8_lossy(&base),
                String::from_utf8_lossy(&after)
            );
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn loading_a_layout_keeps_the_pins_and_tray_lists() {
        let path = temp_config("officiumsera_test_keep_shared.toml", DEFAULT_CONFIG);
        set_launcher_list(&path, "pinned", &["notepad".to_string()]).unwrap();
        set_task_pins(&path, &["calc.exe".to_string()]).unwrap();
        set_task_order(&path, &["calc.exe".to_string(), "notepad.exe".to_string()]).unwrap();
        set_shared_lists(
            &path,
            "tray",
            &[
                ("order", vec!["a".to_string()]),
                ("hidden", vec!["b".to_string()]),
            ],
        )
        .unwrap();
        let old = Config::load(&path).unwrap();
        // Another layout becomes the config with an empty set of lists.
        let kept = keep_shared_lists(DEFAULT_CONFIG, &old).unwrap();
        std::fs::write(&path, kept).unwrap();
        let cfg = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(cfg.launcher.pinned, vec!["notepad".to_string()]);
        assert_eq!(cfg.task_pins.pinned, vec!["calc.exe".to_string()]);
        assert_eq!(
            cfg.task_pins.order,
            vec!["calc.exe".to_string(), "notepad.exe".to_string()]
        );
        assert_eq!(cfg.tray.order, vec!["a".to_string()]);
        assert_eq!(cfg.tray.hidden, vec!["b".to_string()]);
        let _ = std::fs::remove_file(&path);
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
    fn a_bar_reset_brings_back_the_default_bar() {
        let path = temp_config(
            "officiumsera_test_reset_bar.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"Mine\"\nedge = \"top\"\nmonitor = 1\nmode = \"dock\"\nthickness = 80\nbackground = \"#112233\"\ntext_color = \"#FFCC00\"\nfont = \"Arial\"\nradius = 20\nopacity = 50\ntransparency = \"glass\"\nhide_native_taskbar = \"autohide\"\n\n[bar.clock]\nformat = \"24h\"\nsunken = true\n\n[bar.tasks]\ntext = \"never\"\nstyle = \"raised\"\n\n[bar.launcher]\nlabel = \"Start\"\nicon = \"flag\"\nrecent = true\n\n[bar.volume]\nsteps = 5\n\n[bar.showdesktop]\nicon = \"classic\"\n\n[bar.desktops]\nnames = [\"A\", \"B\"]\n\n[[bar.layout.start]]\nmodule = \"clock\"\nsize = 90\n",
        );
        reset_bar(&path, 0).unwrap();
        let c = Config::load(&path).unwrap();
        let bar = &c.bars[0];
        // The name, screen and default edge stay; the rest is the built-in bar.
        assert_eq!(bar.panel.name, "Mine");
        assert_eq!(bar.panel.monitor, 1);
        assert_eq!(bar.panel.edge, Edge::Bottom);
        let p = &bar.panel;
        assert_eq!(p.mode, Mode::Full);
        assert_eq!(p.thickness, 48);
        assert_eq!(p.background, "#252A30");
        assert_eq!(p.text_color, "#FFFFFF");
        assert_eq!(p.font, "Segoe UI");
        assert_eq!(p.radius, 0);
        assert_eq!(p.opacity, 100);
        assert_eq!(p.transparency, Transparency::Off);
        assert_eq!(p.hide_native_taskbar, TaskbarMode::Full);
        assert!(!bar.clock.format.is_24h());
        assert!(!bar.clock.sunken);
        assert_eq!(bar.tasks.text, TasksText::Running);
        assert_eq!(bar.tasks.style, TaskStyle::Flat);
        assert_eq!(bar.launcher.icon, LauncherIcon::Grid);
        assert_eq!(bar.launcher.label, "");
        assert!(!bar.launcher.recent);
        assert_eq!(bar.volume.steps, 1);
        assert_eq!(bar.showdesktop.icon, ShowDesktopIcon::Window);
        assert!(bar.desktops.names.is_empty());
        // The default modules are back in their default places.
        let start: Vec<&str> = bar.layout.start.iter().map(|i| i.module.as_str()).collect();
        let center: Vec<&str> = bar
            .layout
            .center
            .iter()
            .map(|i| i.module.as_str())
            .collect();
        let end: Vec<&str> = bar.layout.end.iter().map(|i| i.module.as_str()).collect();
        assert_eq!(start, vec!["launcher"]);
        assert_eq!(center, vec!["tasks"]);
        assert_eq!(end, vec!["tray", "volume", "clock", "system"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_bar_reset_keeps_a_taken_edge_and_leaves_the_tray_alone() {
        let path = temp_config(
            "officiumsera_test_reset_bar_place.toml",
            "[[bar]]\n\n[bar.panel]\nname = \"One\"\nedge = \"top\"\nmonitor = 1\n\n[[bar.layout.end]]\nmodule = \"clock\"\nsize = 90\n\n[[bar]]\n\n[bar.panel]\nname = \"Two\"\nedge = \"bottom\"\nmonitor = 1\n\n[[bar.layout.end]]\nmodule = \"tray\"\nsize = 120\n",
        );
        reset_bar(&path, 0).unwrap();
        let c = Config::load(&path).unwrap();
        // Bar 2 holds the default edge, so bar 1 keeps its own.
        assert_eq!(c.bars[0].panel.edge, Edge::Top);
        // The tray stays on bar 2 only, so the reset leaves it out.
        assert!(!c.bars[0].shows("tray"));
        assert!(c.bars[1].shows("tray"));
        assert_eq!(c.bars[0].layout.start[0].module, "launcher");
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
    fn a_volume_table_is_read() {
        let c =
            Config::parse("[[bar]]\n\n[bar.panel]\nname = \"One\"\n\n[bar.volume]\nsteps = 40\n")
                .unwrap();
        // Ten percent is the most one notch may change.
        assert_eq!(c.bars[0].volume.steps, 10);
    }

    #[test]
    fn top_level_volume_wheel_options_clamp_steps() {
        let c = Config::parse(
            "[volume]\nenabled = false\nsteps = 40\nosd = false\nosd_position = \"lower_middle\"\n[[bar]]\n[bar.panel]\nname = \"One\"\n",
        )
        .unwrap();
        assert!(!c.volume.enabled);
        assert_eq!(c.volume.steps, 10);
        assert!(!c.volume.osd);
        assert_eq!(c.volume.osd_position, "lower_middle");
        let d = Config::parse("[[bar]]\n[bar.panel]\nname = \"One\"\n").unwrap();
        // The wheel works out of the box, one percent at a time, and the
        // volume display shows beside the pointer.
        assert!(d.volume.enabled);
        assert_eq!(d.volume.steps, 1);
        assert!(d.volume.osd);
        assert_eq!(d.volume.osd_position, "mouse");
        // An unknown place means near the mouse.
        assert_eq!(volume_osd_index("corner"), 6);
        assert_eq!(volume_osd_word(0), "upper_left");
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
            provider: WeatherProvider::Nws,
            alerts: false,
            auto_location: true,
            locations: vec!["Paris".into(), "Rome".into()],
        };
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, keep_weather(&text, &old).unwrap()).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.weather.city, "Paris");
        assert_eq!(c.weather.units, WeatherUnits::Metric);
        assert_eq!(c.weather.refresh, 60);
        assert_eq!(c.weather.provider, WeatherProvider::Nws);
        assert!(!c.weather.alerts);
        assert!(c.weather.auto_location);
        assert_eq!(c.weather.locations, vec!["Paris", "Rome"]);
        // A layout without the table gains one.
        std::fs::write(&path, keep_weather("[[bar]]\n", &old).unwrap()).unwrap();
        assert_eq!(Config::load(&path).unwrap().weather.city, "Paris");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_weather_provider_defaults_to_auto_and_maps_choices() {
        let c = Config::parse("[[bar]]\n").unwrap();
        assert_eq!(c.weather.provider, WeatherProvider::Auto);
        assert!(c.weather.alerts);
        assert_eq!(WeatherProvider::default(), WeatherProvider::Auto);
        let c =
            Config::parse("[[bar]]\n\n[weather]\nprovider = \"nws\"\nalerts = false\n").unwrap();
        assert_eq!(c.weather.provider, WeatherProvider::Nws);
        assert!(!c.weather.alerts);
        assert_eq!(c.bars[0].weather.provider, WeatherProvider::Nws);
        assert!(!c.bars[0].weather.alerts);
        let c = Config::parse("[[bar]]\n\n[weather]\nprovider = \"open-meteo\"\n").unwrap();
        assert_eq!(c.weather.provider, WeatherProvider::OpenMeteo);
        assert_eq!(WeatherProvider::from_choice(0), WeatherProvider::Auto);
        assert_eq!(WeatherProvider::from_choice(1), WeatherProvider::OpenMeteo);
        assert_eq!(WeatherProvider::from_choice(2), WeatherProvider::Nws);
        assert_eq!(WeatherProvider::Nws.word(), "nws");
        assert_eq!(WeatherProvider::Nws.choice(), 2);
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

    #[test]
    fn wallpaper_settings_round_trip_through_the_shared_table() {
        let path = temp_config("officiumsera_test_wallpaper.toml", "[[bar]]\n");
        let cfg = WallpaperCfg {
            mode: WallpaperMode::Slideshow,
            picture: r"C:\Pics\one.jpg".to_string(),
            picture_folder: r"C:\Pics\Thumbs".to_string(),
            preset: "winxp".to_string(),
            color: "#112233".to_string(),
            style: WallpaperStyle::Fit,
            folder: r"C:\Pics".to_string(),
            include_presets: true,
            interval: 15,
            random: true,
            monitors: vec![WallpaperMonitorCfg {
                monitor: 2,
                mode: WallpaperMode::Picture,
                picture: r"C:\Pics\two.jpg".to_string(),
                preset: String::new(),
                color: "#445566".to_string(),
                style: WallpaperStyle::Center,
            }],
        };
        set_wallpaper(&path, &cfg).unwrap();
        assert_eq!(Config::load(&path).unwrap().wallpaper, cfg);
        // The pointer set name round-trips too.
        set_cursors_value(&path, "Aqua style").unwrap();
        assert_eq!(Config::load(&path).unwrap().cursors.scheme, "Aqua style");
        // Bad values and impossible screens are cleaned when the file is read.
        let c = Config::parse(
            "[[bar]]\n\n[wallpaper]\nmode = \"slideshow\"\ninterval = 0\ncolor = \"nope\"\nmonitors = [{ monitor = 0, mode = \"solid\", picture = \"\", color = \"#010203\" }, { monitor = 1, mode = \"solid\", picture = \"\", color = \"nope\" }]\n",
        )
        .unwrap();
        assert_eq!(c.wallpaper.mode, WallpaperMode::Slideshow);
        assert_eq!(c.wallpaper.interval, 1);
        assert_eq!(c.wallpaper.color, "#2B4C7E");
        assert_eq!(c.wallpaper.monitors.len(), 1);
        assert_eq!(c.wallpaper.monitors[0].color, "#2B4C7E");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn mate_uses_two_gray_panels_with_the_expected_module_order() {
        let (_, text) = BUILTIN_LAYOUTS
            .iter()
            .find(|(name, _)| *name == "MATE")
            .expect("the MATE layout is built in");
        let c = Config::parse(text).unwrap();
        assert_eq!(c.bars.len(), 2);
        let top = c
            .bars
            .iter()
            .find(|b| b.panel.edge == Edge::Top)
            .expect("MATE has a top panel");
        let bottom = c
            .bars
            .iter()
            .find(|b| b.panel.edge == Edge::Bottom)
            .expect("MATE has a bottom panel");
        assert_eq!(top.panel.background, "#D6D6D6");
        assert_eq!(bottom.panel.background, "#D6D6D6");
        assert!(top.layout.start.iter().any(|i| i.module == "launcher"));
        assert!(top.layout.center.iter().any(|i| i.module == "title"));
        let top_end: Vec<&str> = top.layout.end.iter().map(|i| i.module.as_str()).collect();
        let at = |name: &str| top_end.iter().position(|m| *m == name).unwrap();
        assert!(at("monitor") < at("tray"));
        assert!(at("tray") < at("volume"));
        assert!(at("volume") < at("clock"));
        assert!(at("clock") < at("system"));
        assert!(bottom.layout.center.iter().any(|i| i.module == "tasks"));
        let bottom_end: Vec<&str> = bottom
            .layout
            .end
            .iter()
            .map(|i| i.module.as_str())
            .collect();
        let at = |name: &str| bottom_end.iter().position(|m| *m == name).unwrap();
        assert!(at("desktops") < at("recycle"));
    }

    #[test]
    fn cached_config_follows_a_change_on_disk() {
        let path = std::env::temp_dir().join(format!(
            "officiumsera_test_cache_{}.toml",
            std::process::id()
        ));
        std::fs::write(&path, "[[bar]]\n\n[bar.panel]\nname = \"First\"\n").unwrap();
        assert_eq!(load_cached(&path).unwrap().bars[0].panel.name, "First");
        assert_eq!(load_cached(&path).unwrap().bars[0].panel.name, "First");
        std::fs::write(&path, "[[bar]]\n\n[bar.panel]\nname = \"Second\"\n").unwrap();
        assert_eq!(load_cached(&path).unwrap().bars[0].panel.name, "Second");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn readable_text_fixes_low_contrast_pairs() {
        // Enough contrast: the chosen color stays.
        assert_eq!(
            readable_text((0x25, 0x2A, 0x30), (0xFF, 0xFF, 0xFF)),
            (0xFF, 0xFF, 0xFF)
        );
        // White on a light background turns black.
        assert_eq!(
            readable_text((0xFA, 0xFA, 0xFA), (0xFF, 0xFF, 0xFF)),
            (0, 0, 0)
        );
        // Black on a dark background turns white.
        assert_eq!(
            readable_text((0x20, 0x20, 0x20), (0x00, 0x00, 0x00)),
            (0xFF, 0xFF, 0xFF)
        );
        // Every background gets a fallback with enough contrast.
        for bg in [
            (0, 0, 0),
            (255, 255, 255),
            (128, 128, 128),
            (0x24, 0x5E, 0xDB),
        ] {
            let fg = readable_text(bg, (128, 128, 128));
            assert!(contrast_ratio(bg, fg) >= 4.5 - 0.001);
        }
    }

    #[test]
    fn every_builtin_layout_has_a_wallpaper_and_a_pointer_choice() {
        for (name, _) in BUILTIN_LAYOUTS {
            let (_, cursor) = builtin_style(name);
            let wallpaper = builtin_wallpaper(name);
            assert!(
                !wallpaper.preset.is_empty() || wallpaper.mode == WallpaperMode::Solid,
                "{name} has no wallpaper"
            );
            if !cursor.is_empty() {
                assert!(
                    cursor.ends_with(" style"),
                    "{name} has an odd pointer set name: {cursor}"
                );
            }
        }
    }

    #[test]
    fn each_pet_kind_has_its_own_default_name_and_code() {
        let mut names: Vec<&str> = Vec::new();
        for (i, kind) in PetKind::ALL.iter().enumerate() {
            assert_eq!(kind.code(), i as i32);
            assert_eq!(PetKind::from_choice(i as i32), *kind);
            assert!(!kind.default_name().is_empty());
            assert!(kind.default_name().chars().count() <= PET_NAME_MAX);
            assert!(!names.contains(&kind.default_name()));
            names.push(kind.default_name());
            let text = format!("[[bar]]\n\n[pet]\nkind = \"{}\"\n", kind.word());
            let c = Config::parse(&text).unwrap();
            assert_eq!(c.pet.kind, *kind);
            assert_eq!(c.bars[0].pet.kind, *kind);
            assert_eq!(c.pet.name, kind.default_name());
        }
        assert_eq!(PetKind::from_choice(-1), PetKind::Cat);
        assert_eq!(PetKind::from_choice(99), PetKind::Cat);
    }

    #[test]
    fn the_pet_name_is_shared_and_kept_clean() {
        // A file from before the shared table keeps the name of the first bar
        // that shows the pet.
        let c = Config::parse("[[bar]]\n\n[bar.pet]\nname = \"Pip\"\n").unwrap();
        assert_eq!(c.pet.name, "Pip");
        assert_eq!(c.bars[0].pet.name, "Pip");
        // An empty name takes the kind's own name, and a long name is cut.
        let c = Config::parse("[[bar]]\n\n[pet]\nkind = \"robot\"\nname = \"   \"\n").unwrap();
        assert_eq!(c.pet.name, "Bolt");
        let long = "x".repeat(40);
        let c = Config::parse(&format!("[[bar]]\n\n[pet]\nname = \"{long}\"\n")).unwrap();
        assert_eq!(c.pet.name.chars().count(), PET_NAME_MAX);
    }

    #[test]
    fn changing_the_pet_kind_writes_the_kind_and_the_name_together() {
        let path = std::env::temp_dir().join(format!(
            "officiumsera-pet-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, "[[bar]]\n\n[pet]\nname = \"Mochi\"\n").unwrap();
        set_pet_kind(&path, PetKind::Dog, Some("Biscuit")).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.pet.kind, PetKind::Dog);
        assert_eq!(c.pet.name, "Biscuit");
        // The kind alone keeps the name the user gave.
        set_pet_value(&path, "name", "\"Rex\"").unwrap();
        set_pet_kind(&path, PetKind::Fox, None).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.pet.kind, PetKind::Fox);
        assert_eq!(c.pet.name, "Rex");
        // A layout switch keeps the pet, and a layout without the table gains
        // one.
        std::fs::write(&path, "[[bar]]\n").unwrap();
        let old = PetSharedCfg {
            kind: PetKind::Robot,
            name: "Bolt".into(),
            size: PetSize::Large,
            needs: true,
        };
        let text = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, keep_pet(&text, &old).unwrap()).unwrap();
        let c = Config::load(&path).unwrap();
        assert_eq!(c.pet.kind, PetKind::Robot);
        assert_eq!(c.pet.name, "Bolt");
        assert_eq!(c.pet.size, PetSize::Large);
        assert!(c.pet.needs);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn the_file_stamp_sees_a_change_of_the_same_length() {
        let path = std::env::temp_dir().join(format!(
            "officiumsera-stamp-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::write(&path, "style = \"raised\"\n").unwrap();
        let first = file_stamp_of(&path).unwrap();
        assert_eq!(first, file_stamp_of(&path).unwrap());
        std::fs::write(&path, "style = \"sunken\"\n").unwrap();
        assert_ne!(first, file_stamp_of(&path).unwrap());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn launcher_panel_presets_fit_the_grid() {
        let mut labels = std::collections::HashSet::new();
        for preset in &LAUNCHER_PANEL_PRESETS {
            assert!(
                labels.insert(preset.label),
                "the preset {} is named twice",
                preset.label
            );
            assert_eq!(launcher_preset_flags(preset).len(), LAUNCHER_SECTION_COUNT);
            assert!(
                preset.flags.iter().any(|on| *on),
                "{} shows nothing",
                preset.label
            );
            // Search shows its results in All apps.
            assert!(
                !preset.flags[0] || preset.flags[5],
                "{}: search needs all apps",
                preset.label
            );
            for i in 0..LAUNCHER_SECTION_COUNT {
                let r = preset.rects[i];
                if !preset.flags[i] {
                    assert!(
                        r.w == 0 && r.h == 0,
                        "{}: the off section {i} has a rect",
                        preset.label
                    );
                    continue;
                }
                assert!(
                    r.w >= 1 && r.h >= 1,
                    "{}: section {i} is empty",
                    preset.label
                );
                assert!(
                    r.x >= 0 && r.y >= 0,
                    "{}: section {i} is off the grid",
                    preset.label
                );
                assert!(
                    r.right() <= LAUNCHER_GRID_COLS,
                    "{}: section {i} is too wide",
                    preset.label
                );
                assert!(
                    r.bottom() <= LAUNCHER_GRID_ROWS,
                    "{}: section {i} is too tall",
                    preset.label
                );
                for j in i + 1..LAUNCHER_SECTION_COUNT {
                    if preset.flags[j] {
                        assert!(
                            !r.overlaps(preset.rects[j]),
                            "{}: section {i} meets section {j}",
                            preset.label
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_preset_choice_reads_back_as_the_same_preset() {
        for (i, preset) in LAUNCHER_PANEL_PRESETS.iter().enumerate() {
            let mut cfg = LauncherCfg {
                show_search: preset.flags[0],
                show_user: preset.flags[1],
                show_pinned: preset.flags[2],
                recent: preset.flags[3],
                show_shortcuts: preset.flags[4],
                show_apps: preset.flags[5],
                show_power: preset.flags[6],
                sections: launcher_layout_entries(&preset.rects),
                ..LauncherCfg::default()
            };
            let layout = cfg.section_layout();
            assert!(layout.custom, "{}: the sections did not save", preset.label);
            assert_eq!(layout.visible, preset.flags, "{}", preset.label);
            assert_eq!(layout.rects, preset.rects, "{}", preset.label);
            assert_eq!(
                launcher_preset_index(&cfg),
                i as i32 + 1,
                "{}",
                preset.label
            );
            cfg.sections.clear();
            assert_eq!(launcher_preset_index(&cfg), 0);
        }
    }

    #[test]
    fn builtin_panels_fit_the_grid_and_use_presets() {
        for (name, text) in BUILTIN_LAYOUTS {
            let c = Config::parse(text).unwrap();
            for bar in &c.bars {
                let has_launcher = bar
                    .layout
                    .start
                    .iter()
                    .chain(&bar.layout.center)
                    .chain(&bar.layout.end)
                    .any(|i| i.module == "launcher");
                let layout = bar.launcher.section_layout();
                assert!(
                    !layout.visible[0] || layout.visible[5],
                    "{name}: search without all apps"
                );
                for i in 0..LAUNCHER_SECTION_COUNT {
                    if !layout.visible[i] {
                        continue;
                    }
                    let r = layout.rects[i];
                    assert!(r.w >= 1 && r.h >= 1, "{name}: section {i} is empty");
                    assert!(
                        r.right() <= LAUNCHER_GRID_COLS && r.bottom() <= LAUNCHER_GRID_ROWS,
                        "{name}: section {i} leaves the grid"
                    );
                    for j in i + 1..LAUNCHER_SECTION_COUNT {
                        assert!(
                            !(layout.visible[j] && r.overlaps(layout.rects[j])),
                            "{name}: sections {i} and {j} meet"
                        );
                    }
                }
                if has_launcher && !bar.launcher.sections.is_empty() {
                    // The color-scheme layouts copy the user's own section
                    // arrangement, which is not one of the presets.
                    let color_scheme = matches!(*name, "Gruvbox" | "Dracula");
                    assert!(
                        color_scheme || launcher_preset_index(&bar.launcher) > 0,
                        "{name}: the panel layout is not a preset"
                    );
                }
            }
        }
    }

    #[test]
    fn world_clocks_are_saved_and_default_on() {
        let base = Config::parse("[[bar]]\n").unwrap();
        assert!(base.world_clocks.enabled);
        assert_eq!(base.world_clocks.clocks, vec!["New York", "London", "Tokyo"]);
        let path = std::env::temp_dir().join(format!(
            "desktailor-world-clocks-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        let text = "[[bar]]\n\n[update]\nautomatic = true\n";
        std::fs::write(&path, text).unwrap();
        let cfg = WorldClocksCfg {
            enabled: false,
            clocks: vec![
                "Tokyo".into(),
                "Nowhere".into(),
                "tokyo".into(),
                "London".into(),
            ],
        };
        set_world_clocks(&path, &cfg).unwrap();
        let after = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!after.world_clocks.enabled);
        assert_eq!(after.world_clocks.clocks, vec!["Tokyo", "London"]);
        assert!(after.update.automatic, "the rest of the file stays");
        set_world_clocks_value(&path, "enabled", "true").unwrap();
        let after = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(after.world_clocks.enabled);
        assert_eq!(after.world_clocks.clocks, vec!["Tokyo", "London"]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn drop_areas_are_off_by_default_and_saved() {
        let base = Config::parse("[[bar]]\n").unwrap();
        assert!(!base.drop_zones.enabled);
        assert!(base.drop_zones.zones.is_empty());
        let path = std::env::temp_dir().join(format!(
            "desktailor-drop-zones-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        let text = "[[bar]]\n\n[update]\nautomatic = true\n";
        std::fs::write(&path, text).unwrap();
        let cfg = DropZonesCfg {
            enabled: true,
            zones: vec![
                DropZoneCfg {
                    name: " Left wide ".into(),
                    screen: 1,
                    x: 0.0,
                    y: 0.0,
                    w: 0.5,
                    h: 1.0,
                },
                DropZoneCfg {
                    name: "".into(),
                    screen: 2,
                    x: 0.99,
                    y: 0.99,
                    w: 0.0001,
                    h: 0.4,
                },
            ],
        };
        set_drop_zones(&path, &cfg).unwrap();
        let after = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(after.drop_zones.enabled);
        assert_eq!(after.drop_zones.zones.len(), 2);
        assert_eq!(after.drop_zones.zones[0].name, "Left wide");
        assert_eq!(after.drop_zones.zones[0].h, 1.0);
        let second = &after.drop_zones.zones[1];
        assert_eq!(second.name, "Area");
        assert_eq!(second.w, 0.05, "a too small area gets the smallest size");
        assert_eq!(second.x, 0.95, "the area stays on the screen");
        assert_eq!(second.y, 0.6, "the area stays on the screen");
        assert!(after.update.automatic, "the rest of the file stays");
        set_drop_zones_value(&path, "enabled", "false").unwrap();
        let after = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(!after.drop_zones.enabled);
        assert_eq!(after.drop_zones.zones.len(), 2);
        // Another layout keeps the areas.
        let kept = keep_drop_zones(text, &cfg);
        assert!(kept.contains("[[drop_zones.zone]]"));
        std::fs::write(&path, kept).unwrap();
        let after = Config::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(after.drop_zones.zones.len(), 2);
        assert!(after.drop_zones.enabled);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn drop_area_screens_count_from_one() {
        let text = "[[bar]]\n[[drop_zones.zone]]\nname = \"A\"\nscreen = 0\nx = 0.0\ny = 0.0\nw = 0.5\nh = 0.5\n";
        let c = Config::parse(text).unwrap();
        assert_eq!(c.drop_zones.zones[0].screen, 1, "screen 0 becomes the main screen");
        let out = with_drop_zones("[[bar]]\n", &c.drop_zones);
        assert!(out.contains("screen = 1"), "the file counts screens from 1");
    }

    #[test]
    fn config_writes_keep_three_backups() {
        let path = std::env::temp_dir().join(format!(
            "officiumsera-backup-{}-{:?}.toml",
            std::process::id(),
            std::thread::current().id()
        ));
        let one = "[[bar]]\n\n[weather]\ncity = \"One\"\n".to_string();
        let two = "[[bar]]\n\n[weather]\ncity = \"Two\"\n".to_string();
        let three = "[[bar]]\n\n[weather]\ncity = \"Three\"\n".to_string();
        let four = "[[bar]]\n\n[weather]\ncity = \"Four\"\n".to_string();
        std::fs::write(&path, &one).unwrap();
        write_config(&path, &one, two.clone()).unwrap();
        write_config(&path, &two, three.clone()).unwrap();
        write_config(&path, &three, four.clone()).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap().to_string();
        let bak = |i: u8| path.with_file_name(format!("{name}.bak{i}"));
        assert_eq!(std::fs::read_to_string(bak(1)).unwrap(), three);
        assert_eq!(std::fs::read_to_string(bak(2)).unwrap(), two);
        assert_eq!(std::fs::read_to_string(bak(3)).unwrap(), one);
        let _ = std::fs::remove_file(&path);
        for i in 1..=3 {
            let _ = std::fs::remove_file(bak(i));
        }
    }

    #[test]
    fn per_corner_rounding_reads_and_clamps() {
        let c = Config::parse("[[bar]]\n\n[bar.panel]\nradius = 12\n").unwrap();
        assert_eq!(c.bars[0].panel.radii(), [12, 12, 12, 12]);
        let c = Config::parse(
            "[[bar]]\n\n[bar.panel]\nradius = 12\nradius_top_left = 24\nradius_bottom_right = 0\n\n[titlebar.custom]\ncorner_radius = 8\ncorner_radius_top_right = 20\ncorner_radius_bottom_left = 0\n",
        )
        .unwrap();
        assert_eq!(c.bars[0].panel.radii(), [24, 12, 12, 0]);
        assert_eq!(c.titlebar.custom.corner_radii(), [8, 20, 0, 8]);
        let c = Config::parse(
            "[[bar]]\n\n[bar.panel]\nradius_top_left = 99\nradius_top_right = -4\n\n[titlebar.custom]\ncorner_radius_top_right = 99\n",
        )
        .unwrap();
        assert_eq!(c.bars[0].panel.radii(), [40, 0, 0, 0]);
        assert_eq!(c.titlebar.custom.corner_radii(), [0, 24, 0, 0]);
    }

    #[test]
    fn per_corner_titlebar_values_round_trip_and_clear() {
        let path = temp_config(
            "officiumsera_test_titlebar_corners.toml",
            "[[bar]]\n\n[titlebar]\nenabled = true\nskin = \"custom\"\n\n[titlebar.custom]\ncorner_radius = 10\ncorner_radius_top_left = 20\n",
        );
        let cfg = Config::load(&path).unwrap();
        assert_eq!(cfg.titlebar.custom.corner_radii(), [20, 10, 10, 10]);
        let saved = titlebar_custom_text(&cfg.titlebar.custom);
        assert!(saved.contains("corner_radius_top_left = 20"));
        let mut plain = TitleBarCustomCfg::default();
        plain.corner_radius = 6;
        set_titlebar_custom(&path, &plain).unwrap();
        let after = Config::load(&path).unwrap();
        assert_eq!(after.titlebar.custom.corner_radii(), [6, 6, 6, 6]);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains("corner_radius_top_left"));
        let _ = std::fs::remove_file(&path);
    }
}
