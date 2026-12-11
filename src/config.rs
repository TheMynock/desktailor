//! Config model. Pure data + parsing; no Windows types.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::layout::{Item, Regions, Size};

/// The thinnest and thickest the bar may be, logical pixels. `validate` and the
/// settings window use the same two numbers.
pub const THICKNESS_MIN: i32 = 24;
pub const THICKNESS_MAX: i32 = 120;

pub const DEFAULT_CONFIG: &str = r##"# Plasma Panel configuration. Saved changes apply live.

[panel]
edge = "bottom"            # "top" | "bottom" | "left" | "right"
mode = "full"              # "full" (whole edge) | "dock" (shorter, floating)
thickness = 48             # how thick the bar is, logical pixels (24 ... 120)
dock_length = 900          # smallest bar length in dock mode (the minimum)
dock_max_length = 0        # cap on the dock length: the bar stops growing once every
                           # title fits. 0 = the whole screen edge, the largest size.
dock_margin = 8            # gap between dock and screen edge (dock mode)
padding = 8                # empty space at both ends of the bar
spacing = 6                # gap between items
background = "#252A30"
text_color = "#FFFFFF"     # colour of the clock and the window titles
font = "Segoe UI"          # font of the text on the bar

# What to do with the native Windows taskbar:
#   "off"      - leave it alone
#   "autohide" - auto-hide it (it still appears when the mouse hits the edge)
#   "full"     - auto-hide AND hide its windows so it never appears
hide_native_taskbar = "full"

# Modules are placed in three regions. size is logical pixels or "fill".
# A "fill" item in the center region takes all space between start and end.
# "spacer" is an empty module: it only takes its size.

[[layout.start]]
module = "launcher"
size = 48

[[layout.center]]
module = "tasks"
size = "fill"

[[layout.end]]
module = "tray"
size = 120

[[layout.end]]
module = "clock"
size = 90

[[layout.end]]
module = "system"
size = 36

# The task list. Pinned apps show at the front even when they are not
# running; clicking one starts it. "Friendly name|command" works as in
# [launcher]. `order` is written when you drag buttons and is best left alone.
[tasks]
pinned = []
order = []

# The system tray. `order` and `hidden` are written when you drag icons and
# are best left alone. Icons that are not in `order` keep their place at the
# end; icons in `hidden` live in the popup behind the chevron.
[tray]
order = []
hidden = []

# The launcher shows a grid button (the app list) and then one icon per pinned
# app. It sizes itself, so the size in the layout is only a fallback.
[launcher]
# Paths to programs or shortcuts, or program names that are in PATH.
# "Friendly name|command" shows your own name under the icon.
# Example: pinned = ["File Explorer|C:\\Windows\\explorer.exe", "notepad"]
pinned = []
# How many app rows the open list shows before it scrolls.
max_rows = 14
# Category names of your own, after the built-in ones. The right-click menu
# ("Move to...") puts apps in them.
categories = []
# Where you put an app: ["Steam = Games"]. Written by "Move to...".
# "Hidden" is always the last choice there: an app in it shows in no list.
moves = []

[clock]
# Clock face: "12h" (with am/pm) or "24h".
format = "12h"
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

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct PanelCfg {
    pub edge: Edge,
    pub mode: Mode,
    /// How thick the bar is, logical pixels. `validate` keeps it between
    /// `THICKNESS_MIN` and `THICKNESS_MAX`.
    pub thickness: i32,
    /// Smallest dock length, logical pixels. A dock never gets shorter than
    /// this, and never shorter than the space its modules need.
    pub dock_length: i32,
    /// Largest dock length, logical pixels. The dock only grows as far as its
    /// buttons need, so this caps that length rather than setting it. 0 means
    /// the whole screen edge, which is the largest size there is.
    pub dock_max_length: i32,
    pub dock_margin: i32,
    pub padding: i32,
    pub spacing: i32,
    pub background: String,
    /// Colour of the text on the bar: the clock and the window titles.
    pub text_color: String,
    /// Font of the text on the bar, as Windows names it.
    pub font: String,
    pub hide_native_taskbar: TaskbarMode,
}

impl Default for PanelCfg {
    fn default() -> Self {
        PanelCfg {
            edge: Edge::Bottom,
            mode: Mode::Full,
            thickness: 48,
            dock_length: 900,
            dock_max_length: 0,
            dock_margin: 8,
            padding: 8,
            spacing: 6,
            background: "#252A30".into(),
            text_color: "#FFFFFF".into(),
            font: "Segoe UI".into(),
            hide_native_taskbar: TaskbarMode::Autohide,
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

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct TasksCfg {
    /// Programs shown at the front of the task list, running or not.
    pub pinned: Vec<String>,
    /// Display order of task buttons, written when you drag them.
    pub order: Vec<String>,
}

impl Default for TasksCfg {
    fn default() -> Self {
        TasksCfg {
            pinned: Vec::new(),
            order: Vec::new(),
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
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default)]
pub struct LauncherCfg {
    /// Programs pinned to the bar: paths, or names found in PATH.
    pub pinned: Vec<String>,
    /// Rows in the open app list before it scrolls.
    pub max_rows: i32,
    /// Category names of your own, after the built-in ones.
    pub categories: Vec<String>,
    /// "App name = Category" entries: where you put an app.
    pub moves: Vec<String>,
}

impl Default for LauncherCfg {
    fn default() -> Self {
        LauncherCfg {
            pinned: Vec::new(),
            max_rows: 14,
            categories: Vec::new(),
            moves: Vec::new(),
        }
    }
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

#[derive(Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ClockCfg {
    pub format: ClockFormat,
}

#[derive(Deserialize, Clone, Debug, Default)]
pub struct Config {
    #[serde(default)]
    pub panel: PanelCfg,
    #[serde(default)]
    pub layout: LayoutCfg,
    #[serde(default)]
    pub launcher: LauncherCfg,
    #[serde(default)]
    pub tasks: TasksCfg,
    #[serde(default)]
    pub clock: ClockCfg,
    #[serde(default)]
    pub tray: TrayCfg,
}

impl Config {
    pub fn builtin() -> Config {
        Config::parse(DEFAULT_CONFIG).expect("built-in default config must parse")
    }

    pub fn parse(text: &str) -> Result<Config, String> {
        let mut cfg: Config = toml::from_str(text).map_err(|e| e.to_string())?;
        cfg.validate();
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Config, String> {
        let mut text =
            std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        // Older files set `use_24h`; write the new `format` key in place, so
        // the setting is always in the file.
        if let Some(upgraded) = upgrade_clock_format(&text) {
            if let Err(e) = std::fs::write(path, &upgraded) {
                eprintln!("could not save {}: {e}", path.display());
            }
            text = upgraded;
        }
        Config::parse(&text)
    }

    fn validate(&mut self) {
        {
            let p = &mut self.panel;
            p.thickness = p.thickness.clamp(THICKNESS_MIN, THICKNESS_MAX);
            p.dock_max_length = p.dock_max_length.clamp(0, 10_000);
            p.dock_margin = p.dock_margin.clamp(0, 200);
            p.padding = p.padding.clamp(0, 200);
            p.spacing = p.spacing.clamp(0, 200);
        }
        // A dock shorter than its own modules would cut them off.
        let least = self.least_dock_length();
        let p = &mut self.panel;
        p.dock_length = p.dock_length.clamp(least, 10_000);
        // The smallest length is a floor for the largest one.
        if p.dock_max_length != 0 && p.dock_max_length < p.dock_length {
            p.dock_max_length = p.dock_length;
        }
        self.launcher.max_rows = self.launcher.max_rows.clamp(3, 40);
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

    /// The least length a dock can have and still show the modules that are
    /// not "fill". Anything shorter would cut them off.
    pub fn least_dock_length(&self) -> i32 {
        let p = &self.panel;
        let mut used = p.padding * 2;
        let mut items = 0;
        for item in self.layout.start.iter().chain(self.layout.end.iter()) {
            if let Size::Fixed(n) = item.resolved_size() {
                used += n;
                items += 1;
            }
        }
        // A gap after each module, and room for a couple of task buttons.
        used + p.spacing * (items + 1) + 100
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

/// Replace one value inside `[section]`, and keep the rest of the file
/// (comments, other tables) exactly as it is. `value` is written as it is, so
/// a string keeps its quotes. The settings window uses this.
pub fn set_value(path: &Path, section: &str, key: &str, value: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let header = format!("[{section}]");
    let line = format!("{key} = {value}");
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();

    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        // No such section yet: add one at the end.
        let mut out = text;
        if !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str(newline);
        out.push_str(&header);
        out.push_str(newline);
        out.push_str(&line);
        out.push_str(newline);
        return std::fs::write(path, out).map_err(|e| e.to_string());
    };

    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, l)| l.trim_start().starts_with('['))
        .map(|(i, _)| i)
        .unwrap_or(lines.len());

    let found = lines[start + 1..end]
        .iter()
        .position(|l| {
            let t = l.trim_start();
            t.starts_with(key) && t[key.len()..].trim_start().starts_with('=')
        })
        .map(|i| start + 1 + i);

    match found {
        Some(i) => lines[i] = line,
        None => lines.insert(start + 1, line),
    }

    let mut out = String::new();
    for l in &lines {
        out.push_str(l);
        out.push_str(newline);
    }
    std::fs::write(path, out).map_err(|e| e.to_string())
}

/// Replace the `pinned` list inside `[section]`, and keep the rest of the file
/// (comments, other tables) exactly as it is.
pub fn set_pinned(path: &Path, section: &str, entries: &[String]) -> Result<(), String> {
    set_list(path, section, "pinned", entries)
}

/// Replace one string list inside `[section]`, keeping the rest of the file.
pub fn set_list(path: &Path, section: &str, key: &str, entries: &[String]) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let header = format!("[{section}]");
    let value = format!(
        "{key} = [{}]",
        entries
            .iter()
            .map(|e| toml_string(e))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let mut lines: Vec<String> = text.lines().map(|l| l.to_string()).collect();

    let Some(start) = lines.iter().position(|l| l.trim() == header) else {
        // No section yet: add one at the end.
        let mut out = text;
        if !out.ends_with('\n') {
            out.push_str(newline);
        }
        out.push_str(newline);
        out.push_str(&header);
        out.push_str(newline);
        out.push_str(&value);
        out.push_str(newline);
        return std::fs::write(path, out).map_err(|e| e.to_string());
    };

    let end = lines
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, l)| l.trim_start().starts_with('['))
        .map(|(i, _)| i)
        .unwrap_or(lines.len());

    let key_line = lines[start + 1..end]
        .iter()
        .position(|l| {
            let t = l.trim_start();
            t.starts_with(key) && t[key.len()..].trim_start().starts_with('=')
        })
        .map(|i| start + 1 + i);

    match key_line {
        Some(k) => {
            // The array may span several lines; find where it closes.
            let mut depth = 0i32;
            let mut last = k;
            for (i, l) in lines.iter().enumerate().skip(k) {
                for c in l.chars() {
                    match c {
                        '[' => depth += 1,
                        ']' => depth -= 1,
                        _ => {}
                    }
                }
                last = i;
                if depth <= 0 {
                    break;
                }
            }
            lines.splice(k..=last, [value]);
        }
        None => {
            lines.insert(start + 1, value);
        }
    }

    let mut out = lines.join(newline);
    out.push_str(newline);
    std::fs::write(path, out).map_err(|e| e.to_string())
}

/// Add `format` to a `[clock]` section that lacks it, and keep the old
/// `use_24h` choice. Returns `None` when nothing needs to change.
fn upgrade_clock_format(text: &str) -> Option<String> {
    let mut in_clock = false;
    let mut has_format = false;
    let mut old_24h = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            in_clock = t == "[clock]";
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
    match text.find("[clock]") {
        Some(at) => {
            let mut out = String::with_capacity(text.len() + line.len() + 2);
            out.push_str(&text[..at]);
            out.push_str("[clock]\n");
            out.push_str(&line);
            out.push_str(&text[at + "[clock]".len()..]);
            Some(out)
        }
        None => Some(format!("{text}\n[clock]\n{line}\n")),
    }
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

pub fn config_dir() -> PathBuf {
    match std::env::var_os("APPDATA") {
        Some(appdata) => PathBuf::from(appdata).join("plasma-panel"),
        None => PathBuf::from("."),
    }
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Create the config file with defaults if it doesn't exist yet.
pub fn ensure_default_config(path: &Path) {
    if path.exists() {
        return;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(path, DEFAULT_CONFIG) {
        eprintln!("could not write default config to {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_default_parses() {
        let c = Config::builtin();
        assert_eq!(c.panel.edge, Edge::Bottom);
        assert_eq!(c.panel.hide_native_taskbar, TaskbarMode::Full);
        assert_eq!(c.layout.start.len(), 1);
        assert_eq!(c.layout.end.len(), 3);
        assert_eq!(c.layout.center[0].resolved_size(), Size::Fill);
        assert_eq!(c.layout.end[0].resolved_size(), Size::Fixed(120));
        assert_eq!(c.panel.dock_max_length, 0);
        assert_eq!(c.panel.text_color, "#FFFFFF");
        assert_eq!(c.panel.font, "Segoe UI");
    }

    #[test]
    fn a_dock_is_never_shorter_than_its_modules() {
        // Default layout: 294 px of start and end modules, 16 px of padding,
        // 6 px between 5 items, and 100 px for task buttons.
        let c = Config::builtin();
        assert_eq!(c.least_dock_length(), 440);
        let mut c = Config::builtin();
        c.panel.dock_length = 100;
        c.validate();
        assert_eq!(c.panel.dock_length, 440);
    }

    #[test]
    fn the_largest_length_is_not_below_the_smallest() {
        let c = Config::parse("[panel]\ndock_length = 900\ndock_max_length = 500\n").unwrap();
        assert_eq!(c.panel.dock_max_length, 900);
        // 0 still means "no limit", so it stays 0.
        let c = Config::parse("[panel]\ndock_length = 900\ndock_max_length = 0\n").unwrap();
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
        // The key is there, at 0, with the note that 0 is the largest size.
        assert!(DEFAULT_CONFIG.contains("dock_max_length = 0"));
        assert!(DEFAULT_CONFIG.contains("0 = the whole screen edge"));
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
    fn launcher_categories_and_moves() {
        let c = Config::builtin();
        assert!(c.launcher.categories.is_empty());
        assert!(c.launcher.moves.is_empty());
        let c = Config::parse(
            "[launcher]
categories = [\"Work\"]
moves = [\"Steam = Games\"]
",
        )
        .unwrap();
        assert_eq!(c.launcher.categories, vec!["Work".to_string()]);
        assert_eq!(c.launcher.moves, vec!["Steam = Games".to_string()]);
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
            "plasma_test_value1.toml",
            "[panel]\n# a comment\nedge = \"top\"\nthickness = 48\n\n[clock]\nformat = \"24h\"\n",
        );
        set_value(&path, "panel", "edge", "\"left\"").unwrap();
        set_value(&path, "panel", "thickness", "60").unwrap();
        // A key that is not there yet goes at the start of its section.
        set_value(&path, "panel", "padding", "12").unwrap();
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
    fn set_pinned_replaces_the_key() {
        let path = temp_config(
            "plasma_test_pin1.toml",
            "[tasks]\n# my comment\npinned = [\"a.exe\"]\n\n[launcher]\npinned = []\n",
        );
        set_pinned(&path, "tasks", &["C:\\x\\b.exe".to_string()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("# my comment"), "comment kept");
        assert!(text.contains("pinned = [\"C:\\\\x\\\\b.exe\"]"), "{text}");
        assert!(
            text.contains("[launcher]\npinned = []"),
            "other section untouched"
        );
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.tasks.pinned, vec!["C:\\x\\b.exe".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn set_pinned_adds_a_missing_section() {
        let path = temp_config("plasma_test_pin2.toml", "[panel]\nedge = \"top\"\n");
        set_pinned(&path, "tasks", &["notepad".to_string()]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let c = Config::parse(&text).unwrap();
        assert_eq!(c.panel.edge, Edge::Top);
        assert_eq!(c.tasks.pinned, vec!["notepad".to_string()]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn set_pinned_replaces_a_multi_line_array() {
        let path = temp_config(
            "plasma_test_pin3.toml",
            "[tasks]\npinned = [\n  \"a\",\n  \"b\",\n]\nsize = 3\n",
        );
        set_pinned(&path, "tasks", &[]).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("pinned = []"), "{text}");
        assert!(text.contains("size = 3"));
        let _ = std::fs::remove_file(&path);
    }
}
