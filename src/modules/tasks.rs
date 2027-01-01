//! Task manager: one button per open window.
//!
//! How it stays up to date without polling hard:
//!  * WinEvent hooks (window created/destroyed/shown/hidden/renamed/minimized,
//!    foreground change, cloaked) set a dirty flag and wake the host.
//!  * `poll()` runs on every wake-up and refreshes only if the flag is set.
//!  * A slow 2-second heartbeat catches anything the hooks miss.
//!  * The UI model is only rewritten when something visible changed, so an
//!    idle desktop costs nothing.
//!
//! Which windows count (roughly the Alt-Tab rules): visible, titled, not a
//! tool window, not owned by another window, and not cloaked. Cloaked windows
//! include those on other virtual desktops, so you see the current desktop.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, Timer, TimerMode, VecModel};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HMODULE, HWND, LPARAM, RECT, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{icons, Module};
use crate::apps::{self, App};
use crate::config::{self, BarCfg, IconLook, Mode, TaskPreview, TasksText};
use crate::layout::Size;
use crate::ui::{PanelWindow, TaskEntry, TaskItem, TasksState};
use layout::*;

mod layout;

/// Give up looking for a window's own icon after this many tries.
const MAX_ICON_ATTEMPTS: u8 = 5;

static TASKS_DIRTY: AtomicBool = AtomicBool::new(true);
/// Numbers each open window once, so its icon lookup has a key of its own.
static NEXT_ICON_TOKEN: AtomicU64 = AtomicU64::new(1);

// ------------------------------------------------------------- state -------

struct Entry {
    hwnd: isize,
    title: String,
    active: bool,
    minimized: bool,
    /// The program that owns the window, looked up once.
    path: Option<PathBuf>,
    /// Unique key of this window's icon lookup on the worker thread.
    icon_token: u64,
}

#[derive(Default)]
struct IconSlot {
    image: Option<Image>,
    attempts: u8,
}

/// One button in the list: a pinned app (with the window it owns, if any) or a
/// running window that has no pinned app.
#[derive(Clone, Copy)]
struct Row {
    hwnd: Option<isize>,
    pinned: Option<usize>,
}

#[derive(Default)]
struct State {
    /// Stable order: windows keep their position, new ones are appended.
    entries: Vec<Entry>,
    icons: HashMap<isize, IconSlot>,
    /// Pinned apps from the config, in config order.
    pinned: Vec<App>,
    pinned_icons: Vec<Image>,
    /// What the buttons show, in order: pinned apps first, then windows.
    rows: Vec<Row>,
    /// What the UI currently shows, to skip no-op updates.
    last_snapshot: Vec<(isize, String, bool, bool, bool)>,
    /// The bar's settings as last loaded, for the pin lists.
    cfg: BarCfg,
    /// Saved display order (program paths), written when buttons are dragged.
    order: Vec<String>,
    /// The drag in progress, if any.
    drag: Option<Drag>,
    /// True right after a drag moved a button, so the click is swallowed.
    suppress_click: bool,
    /// Where the host placed this module, in device pixels: offset and length
    /// along the bar's main axis.
    slot_offset: i32,
    slot_length: i32,
    /// Button sizes along the main axis, logical pixels, one per shown row.
    widths: Vec<f32>,
    /// Left offset of each shown button, logical pixels.
    offsets: Vec<f32>,
    /// Row indices of the buttons shown on the bar, in order.
    shown: Vec<usize>,
    /// Row indices of the open windows behind the running chevron, in order.
    hidden: Vec<usize>,
    /// Row indices of the pinned apps behind the Quick Launch chevron.
    hidden_pins: Vec<usize>,
    /// The Quick Launch section has its own chevron.
    quick_more: bool,
    /// Left edge (or top edge on a vertical bar) of that chevron, logical px.
    quick_more_x: f32,
    /// The open overflow list shows the Quick Launch pins, not the windows.
    overflow_quick: bool,
    /// A chevron is needed, because not all rows fit.
    more: bool,
    /// The bar that owns this task list.
    bar: usize,
    /// The Quick Launch divider, logical pixels from the module's start.
    section_x: f32,
    /// The Quick Launch divider shows and can be dragged.
    show_section: bool,
    /// True while the Quick Launch divider is dragged.
    section_drag: bool,
    /// Quick Launch: pins in their own section, open windows in another.
    quick: bool,
    /// Index of the first running row when Quick Launch shows both sections.
    split: Option<usize>,
    /// A slot or config change that needs a fresh layout.
    layout_dirty: bool,
    /// The length the buttons need, as last told to the host. A dock takes
    /// exactly this much room.
    dock_need: i32,
    /// Size the icons were loaded at, so a new bar thickness reloads them.
    icon_px: i32,
    /// The icon shown when a window or app has none.
    default_icon: Option<Image>,
    /// The icon worker version this bar last looked at.
    icon_version: u64,
    /// The look the task icons are drawn in now.
    look: IconLook,
    /// Dock zoom: the pointer position along this module, logical pixels from
    /// its start, while the pointer is on the list in a dock.
    zoom_x: Option<f32>,
    /// The zoom shown on the last pushed buttons, to push them again on change.
    last_zoom: Vec<(f32, f32)>,
    /// Length the centred task list asked for last, logical pixels.
    centered_need: i32,
    /// With `group` on: the other windows behind each grouped button.
    groups: HashMap<isize, Vec<isize>>,
}

#[derive(Clone, Copy)]
struct Drag {
    from: usize,
    target: usize,
}

/// An icon-only button is this much wider than its icon, so the hover shape
/// keeps a little room around it.
const ICON_PAD: f32 = 20.0;
const ICON_W_MIN: f32 = 28.0;
const ICON_W_MAX: f32 = 44.0;
/// Below this width a button has no room for its title, so it is icon only.
const MIN_W: f32 = 90.0;
const MAX_W: f32 = 180.0;
/// Height of a button, in logical pixels, at which its title still fits. A
/// module is 8 px shorter than the bar, so a bar under 32 px shows icons only.
/// Must match `show-title` in ui/panel.slint.
const TITLE_H: f32 = 24.0;
/// Size of one button in a vertical bar.
const VERTICAL_W: f32 = 40.0;
/// The chevron at the end of a full list. Must match the 26px in
/// ui/panel.slint.
const MORE_W: f32 = 26.0;
/// Extra space for the Quick Launch divider between the pins and the windows.
const SECTION_W: f32 = 8.0;
/// Extra length a dock asks for, so rounding never takes a title away.
const DOCK_SLACK: f32 = 8.0;

pub struct TasksModule {
    state: Rc<RefCell<State>>,
    hooks: Vec<HWINEVENTHOOK>,
    heartbeat: Timer,
}

impl TasksModule {
    pub fn new() -> Self {
        TasksModule {
            state: Rc::new(RefCell::new(State::default())),
            hooks: Vec::new(),
            heartbeat: Timer::default(),
        }
    }
}

impl Module for TasksModule {
    fn kind(&self) -> &'static str {
        "tasks"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        let mut st = self.state.borrow_mut();
        st.bar = crate::active_bar();
        // Resolve the pins again only when the list changed. A reload for
        // another reason keeps the buttons and their icons as they are.
        let pins_changed = st.cfg.tasks.pinned != cfg.tasks.pinned;
        st.cfg = cfg.clone();
        st.order = cfg.tasks.order.clone();
        st.quick = cfg.tasks.quick_launch;
        st.layout_dirty = true;
        if pins_changed {
            st.pinned.clear();
            for entry in &cfg.tasks.pinned {
                // "Name|command" gives the button a friendly name.
                let (title, command) = match entry.split_once('|') {
                    Some((t, c)) => (Some(t.trim()), c.trim()),
                    None => (None, entry.trim()),
                };
                match apps::resolve(command) {
                    Some(path) => {
                        let mut app = App::from_path(path);
                        if let Some(t) = title {
                            if !t.is_empty() {
                                app.title = t.to_string();
                            }
                        }
                        st.pinned.push(app);
                    }
                    None => crate::warn!("tasks: cannot find pinned app \"{command}\""),
                }
            }
        }

        let px = icon_px_for(cfg);
        // A new thickness means new icon sizes: load every icon again.
        let px_changed = st.icon_px != px;
        if px_changed {
            st.icons.clear();
            st.default_icon = None;
            st.icon_px = px;
        }
        // The icons themselves load on the worker thread in `refresh`.
        if pins_changed || px_changed {
            st.pinned_icons.clear();
        }
        // The icon style belongs to the program: a change draws every task
        // icon again. Single color takes the text color of the bar, and two
        // color takes its text and background colors.
        let icons_cfg = crate::current_config().icons;
        let look = icons_cfg.look_for_tasks(&cfg.panel.text_color, &cfg.panel.background);
        let look_changed = st.look != look;
        st.look = look;
        if look_changed {
            st.icons.clear();
            st.default_icon = None;
            st.pinned_icons.clear();
        }
        drop(st);
        TASKS_DIRTY.store(true, Ordering::SeqCst);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let tasks = ui.global::<TasksState>();

        // Callbacks use the shared state, so they stay valid on their own.
        // Never hold the RefCell borrow while calling into Windows.
        let state = self.state.clone();
        tasks.on_activate(move |index| {
            // A press that just moved the button is not a click.
            if std::mem::take(&mut state.borrow_mut().suppress_click) {
                return;
            }
            // Drop the borrow before the call: starting an app pumps Windows
            // messages, and a nested message can read or move the state.
            let row = row_at(&state.borrow(), index as usize);
            if let Some(row) = row {
                activate_row(&state, row);
            }
        });
        let state = self.state.clone();
        tasks.on_close(move |index| {
            let row = row_at(&state.borrow(), index as usize);
            if let Some(row) = row {
                close_row(&state, row);
            }
        });

        // Right click asks for a context menu on that button.
        let state = self.state.clone();
        tasks.on_context(move |index| {
            let row = row_at(&state.borrow(), index as usize);
            if let Some(row) = row {
                show_menu(&state, row);
            }
        });
        crate::menu::wire();

        // Dragging the Quick Launch divider resizes that section.
        let state = self.state.clone();
        tasks.on_section_begin(move || {
            let mut st = state.borrow_mut();
            if !st.show_section {
                return;
            }
            st.section_drag = true;
            st.drag = None;
            st.suppress_click = false;
        });

        // Dragging a button moves it, and the new order is saved.
        let state = self.state.clone();
        let weak = ui.as_weak();
        tasks.on_drag_begin(move |index| {
            if let Some(ui) = weak.upgrade() {
                drag_begin(&state, &ui, index as usize);
            }
        });
        let state = self.state.clone();
        let weak = ui.as_weak();
        tasks.on_drag_end(move || {
            if let Some(ui) = weak.upgrade() {
                drag_end(&state, &ui);
            }
        });

        // The chevron at the end of a full list opens the buttons that did not
        // fit.
        let state = self.state.clone();
        tasks.on_more_clicked(move || more_clicked(&state));

        // The chevron at the end of Quick Launch opens the pins that did not
        // fit there, in their own list.
        let state = self.state.clone();
        tasks.on_quick_more_clicked(move || quick_more_clicked(&state));

        // A click in that overflow list uses the window behind it.
        let state = self.state.clone();
        let weak = ui.as_weak();
        crate::popup::set_tasks_action(Rc::new(move |index: usize| {
            if let Some(ui) = weak.upgrade() {
                popup_activate(&state, &ui, index);
            }
        }));
        // The same list answers the right and the middle button too.
        let state = self.state.clone();
        crate::popup::set_tasks_context(Rc::new(move |index: usize| {
            popup_context(&state, index);
        }));
        let state = self.state.clone();
        let weak = ui.as_weak();
        crate::popup::set_tasks_close(Rc::new(move |index: usize| {
            if let Some(ui) = weak.upgrade() {
                popup_close(&state, &ui, index);
            }
        }));

        self.install_hooks();
        refresh(&self.state, ui);

        let weak = ui.as_weak();
        let state = self.state.clone();
        let bar = self.state.borrow().bar;
        self.heartbeat
            .start(TimerMode::Repeated, Duration::from_secs(2), move || {
                if let Some(ui) = weak.upgrade() {
                    // Slint runs every bar's timer in whichever bar pumps, so
                    // make this bar the active one for the work below.
                    crate::with_bar(bar, || refresh(&state, &ui));
                }
            });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        sync_drag(&self.state, ui);
        // The icon worker woke the bar with a finished batch.
        let icons_changed = self.state.borrow().icon_version != icons::shell_image_version();
        if TASKS_DIRTY.swap(false, Ordering::SeqCst) || icons_changed {
            refresh(&self.state, ui);
        }
    }

    fn preferred_size(&self, dpi: i32) -> Option<Size> {
        // In a dock the buttons say how long the bar has to be. When the
        // icons are centred, the buttons say how long this module is, so the
        // layout can centre it and its neighbours on the bar.
        let cfg = crate::current_bar();
        if cfg.panel.mode != Mode::Dock && !cfg.tasks.centered {
            return None;
        }
        let st = self.state.borrow();
        let vertical = !cfg.panel.edge.is_horizontal();
        let split = split_of(cfg.tasks.quick_launch, &st.rows);
        let need = dock_need(&st.rows, vertical, metrics(split));
        Some(Size::Fixed(need * dpi / 96))
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        let mut st = self.state.borrow_mut();
        if st.slot_offset != offset || st.slot_length != length {
            st.slot_offset = offset;
            st.slot_length = length;
            st.layout_dirty = true;
            drop(st);
            TASKS_DIRTY.store(true, Ordering::SeqCst);
        }
    }

    fn pointer(&mut self, x: i32, y: i32) {
        let mut st = self.state.borrow_mut();
        let scale = dpi() as f32 / 96.0;
        let main = if st.cfg.panel.edge.is_horizontal() {
            x
        } else {
            y
        };
        let local = (main - st.slot_offset) as f32 / scale;

        // The divider changes the mouse cursor to the resize arrows, as the
        // edge of a window does.
        let vertical = !st.cfg.panel.edge.is_horizontal();
        let on_divider = st.show_section && (local - st.section_x).abs() <= SECTION_W / 2.0;
        if st.section_drag || on_divider {
            crate::host::set_cursor_kind(if vertical { 2 } else { 1 });
        } else {
            crate::host::set_cursor_kind(0);
        }

        // Dock zoom follows the pointer along the dock and goes away while
        // the Quick Launch divider or a button is dragged.
        let zoom_here = zoomable(&st.cfg);
        let length = st.slot_length as f32 / scale;
        let want_zoom = if zoom_here
            && st.drag.is_none()
            && !st.section_drag
            && local >= 0.0
            && local <= length
        {
            Some(local)
        } else {
            None
        };
        if st.zoom_x != want_zoom {
            st.zoom_x = want_zoom;
            st.layout_dirty = true;
            TASKS_DIRTY.store(true, Ordering::SeqCst);
            crate::host::request_pump();
        }

        // A drag of the Quick Launch divider sets that section's width, and
        // the divider follows the pointer.
        if st.section_drag {
            let available = st.slot_length as f32 / scale;
            let m = metrics(st.split);
            let (min, max) = quick_width_bounds(available, vertical, m);
            let width = (local + SECTION_W / 2.0).clamp(min, max).round();
            if (st.cfg.tasks.quick_launch_width as f32 - width).abs() > 0.5 {
                st.cfg.tasks.quick_launch_width = width as i32;
                st.layout_dirty = true;
                TASKS_DIRTY.store(true, Ordering::SeqCst);
                crate::host::request_pump();
            }
            return;
        }

        let gap = st.cfg.tasks.spacing.clamp(0, 24) as f32;
        let split = st.split;
        let split_shown = split_shown(&st);
        // Dock zoom widens the buttons near the pointer, so the button under
        // the pointer is the one at its zoomed place. A drag uses the resting
        // places.
        let zoom = zoom_in(&st);
        let (z_offsets, z_widths) = zoomed(&st.offsets, &st.widths, &zoom);
        let (offsets, widths) = if st.drag.is_some() {
            (&st.offsets, &st.widths)
        } else {
            (&z_offsets, &z_widths)
        };
        // The divider itself takes no tooltip.
        let under = if on_divider {
            None
        } else {
            index_at(offsets, widths, local, gap, split_shown)
        };

        if let Some(drag) = st.drag {
            if let Some(pos) = under {
                let mut target = st.shown[pos];
                // A button stays inside its own section: pins move among the
                // pins, and open windows among the open windows.
                if let Some(s) = split {
                    if drag.from < s {
                        target = target.min(s - 1);
                    } else {
                        target = target.max(s);
                    }
                }
                if target != drag.target {
                    st.drag = Some(Drag { target, ..drag });
                }
            }
            return; // no tips while a button is being dragged
        }

        // Only a pointer inside this list speaks for the tip. Other modules
        // must not take a tip away from the one that is under the pointer.
        let length = st.slot_length as f32 / scale;
        if local < 0.0 || local > length {
            return;
        }

        // The row titles as last drawn, which match the buttons' widths.
        let mut title = String::new();
        let mut item = crate::tooltip::Item::default();
        let mut live: Option<(isize, String)> = None;
        let mut group: Option<Vec<(isize, String)>> = None;
        if let Some(pos) = under {
            let row = st.shown[pos];
            title = st
                .last_snapshot
                .get(row)
                .map(|r| r.1.clone())
                .unwrap_or_default();
            if st.cfg.tasks.preview == TaskPreview::Live {
                if let Some(hwnd) = st.rows.get(row).and_then(|r| r.hwnd) {
                    let list = group_list(&st, hwnd);
                    if list.len() > 1 {
                        // A grouped button previews every window in its group,
                        // like the Windows taskbar, and each thumbnail is a
                        // button for its window.
                        group = Some(
                            list.iter()
                                .map(|&h| {
                                    let t = st
                                        .entries
                                        .iter()
                                        .find(|e| e.hwnd == h)
                                        .map(|e| e.title.clone())
                                        .unwrap_or_default();
                                    (h, t)
                                })
                                .collect(),
                        );
                    } else {
                        live = Some((hwnd, title.clone()));
                    }
                }
            }
            let offset = offsets[pos];
            let along = st.slot_offset + (offset * scale) as i32;
            let (px, py) = if st.cfg.panel.edge.is_horizontal() {
                (along, 0)
            } else {
                (0, along)
            };
            let (sx, sy) = crate::host::to_screen(px, py);
            let length = (widths[pos] * scale) as i32;
            item = crate::tooltip::Item {
                x: sx,
                y: sy,
                width: length,
                height: length,
            };
        }
        drop(st);
        // A grouped button shows a thumbnail of each window; a single running
        // window shows its live preview; a pin that is not running has no
        // window, so it keeps the tooltip.
        match (group, live) {
            (Some(thumbs), _) => crate::tooltip::show_group(&thumbs, item),
            (None, Some((hwnd, shown))) => crate::tooltip::show_preview(hwnd, &shown, item),
            (None, None) => crate::tooltip::show(&title, item),
        }
    }

    fn released(&mut self) {
        let (was_drag, bar, width) = {
            let mut st = self.state.borrow_mut();
            let was_drag = std::mem::take(&mut st.section_drag);
            (was_drag, st.bar, st.cfg.tasks.quick_launch_width.max(0))
        };
        if !was_drag {
            return;
        }
        let path = config::config_path();
        if let Err(e) = config::set_value(
            &path,
            bar,
            "tasks",
            "quick_launch_width",
            &width.to_string(),
        ) {
            crate::warn!("could not save the Quick Launch width: {e}");
        }
        TASKS_DIRTY.store(true, Ordering::SeqCst);
        crate::request_reload();
    }

    fn pointer_left(&mut self) {
        let mut st = self.state.borrow_mut();
        if st.zoom_x.take().is_some() {
            st.layout_dirty = true;
            drop(st);
            TASKS_DIRTY.store(true, Ordering::SeqCst);
            crate::host::request_pump();
        }
    }
}

impl Drop for TasksModule {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
            }
        }
        // The module left a bar (or the bar closed): throw away the icons
        // loaded for its windows, so the cache holds nothing for a task list
        // that no longer exists.
        if let Ok(st) = self.state.try_borrow() {
            for e in &st.entries {
                icons::forget_window_icon(e.icon_token);
            }
        }
    }
}

// ------------------------------------------------------------- hooks -------

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Only events about a window itself (OBJID_WINDOW == 0), not its children.
    if id_object == 0 && id_child == 0 && !hwnd.0.is_null() {
        TASKS_DIRTY.store(true, Ordering::SeqCst);
        crate::host::request_pump();
    }
}

impl TasksModule {
    fn install_hooks(&mut self) {
        // Narrow ranges only; a wide range would drown us in location events.
        let ranges = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_CREATE, EVENT_OBJECT_HIDE), // create, destroy, show, hide
            (EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ];
        for (min, max) in ranges {
            let h = unsafe {
                SetWinEventHook(
                    min,
                    max,
                    HMODULE::default(),
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
                )
            };
            if !h.0.is_null() {
                self.hooks.push(h);
            }
        }
    }
}

// ------------------------------------------------------- enumeration -------

fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if n <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buf[..n as usize])
}

fn is_task_window(hwnd: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        let app_window = ex & WS_EX_APPWINDOW.0 != 0;
        let tool_window = ex & WS_EX_TOOLWINDOW.0 != 0;
        let no_activate = ex & WS_EX_NOACTIVATE.0 != 0;
        let has_owner = matches!(GetWindow(hwnd, GW_OWNER), Ok(o) if !o.0.is_null());

        if !app_window && (tool_window || has_owner || no_activate) {
            return false;
        }

        // Cloaked = hidden by the shell (other virtual desktop, suspended
        // UWP app, ...).
        let mut cloaked: u32 = 0;
        if DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut c_void,
            std::mem::size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0
        {
            return false;
        }

        if GetWindowTextLengthW(hwnd) == 0 {
            return false;
        }

        !matches!(
            class_name(hwnd).as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "XamlExplorerHostIslandWindow"
                | "OfficiumseraPanelWindow"
        )
    }
}

unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let list = &mut *(lparam.0 as *mut Vec<isize>);
    if is_task_window(hwnd) {
        list.push(hwnd.0 as isize);
    }
    TRUE
}

fn enumerate() -> Vec<isize> {
    let mut list: Vec<isize> = Vec::new();
    unsafe {
        let _ = EnumWindows(
            Some(enum_proc),
            LPARAM(&mut list as *mut Vec<isize> as isize),
        );
    }
    list
}

// ----------------------------------------------------------- refresh -------

/// The icon size a task button has at rest and the largest it can grow to.
fn zoom_limits(cfg: &BarCfg) -> (f32, f32) {
    let icon = cfg.tasks.icon_logical(cfg.panel.thickness);
    let max_icon = (cfg.panel.thickness as f32 - 8.0).max(icon);
    (icon, max_icon)
}

/// True when this bar can show dock zoom: the setting is on, and the bar is a
/// dock.
fn zoomable(cfg: &BarCfg) -> bool {
    cfg.tasks.zoom && cfg.panel.mode == Mode::Dock
}

/// The zoom of the shown buttons at the stored pointer position.
fn zoom_in(st: &State) -> Vec<(f32, f32)> {
    let (icon, max_icon) = zoom_limits(&st.cfg);
    let gap = st.cfg.tasks.spacing.clamp(0, 24) as f32;
    match st.zoom_x {
        Some(local) if zoomable(&st.cfg) && st.drag.is_none() && !st.section_drag => {
            zoom_at(local, &st.offsets, &st.widths, icon, max_icon, gap)
        }
        _ => no_zoom(st.widths.len(), icon),
    }
}

fn icon_px_for(cfg: &BarCfg) -> i32 {
    (cfg.tasks.icon_logical(cfg.panel.thickness) * dpi() as f32 / 96.0).round() as i32
}

fn same_rect(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

/// True when the window sits on the screen `screen`.
fn window_on_screen(hwnd: HWND, screen: RECT) -> bool {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(mon, &mut info).as_bool() {
            return true;
        }
        same_rect(info.rcMonitor, screen)
    }
}

/// Path of the program that owns a window. Fails for elevated processes.
fn process_path(hwnd: HWND) -> Option<PathBuf> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if ok.is_err() || len == 0 {
            return None;
        }
        Some(PathBuf::from(String::from_utf16_lossy(
            &buf[..(len as usize).min(buf.len())],
        )))
    }
}

fn refresh(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    // The icon worker version at the start of this refresh. A batch that
    // finishes during the refresh bumps it again, so the next poll looks
    // once more and no icon is left waiting.
    let icon_version = icons::shell_image_version();
    // The bar's own settings, not whichever bar happens to be active while
    // its timer runs.
    let (cfg, worker_icons_changed) = {
        let st = state.borrow();
        (st.cfg.clone(), st.icon_version != icon_version)
    };
    let mut current = enumerate();
    // A bar can show only the windows on its own screen.
    if cfg.tasks.only_this_screen {
        let bar_index = state.borrow().bar;
        let screen = crate::monitor_of_bar(&crate::current_config(), bar_index);
        current.retain(|h| window_on_screen(HWND(*h as *mut c_void), screen));
    }
    let (fg, fg_root) = unsafe {
        let fg = GetForegroundWindow();
        (fg, GetAncestor(fg, GA_ROOTOWNER))
    };

    // Take the data out so no borrow is held while we call into Windows.
    let (
        mut entries,
        mut icon_cache,
        pinned,
        mut default_icon,
        order,
        last,
        last_zoom,
        layout_dirty,
        available,
        vertical,
        dock,
        centered,
        quick,
        ql_width,
        look,
        zoom_x,
    ) = {
        let mut st = state.borrow_mut();
        let scale = dpi() as f32 / 96.0;
        (
            std::mem::take(&mut st.entries),
            std::mem::take(&mut st.icons),
            std::mem::take(&mut st.pinned),
            std::mem::take(&mut st.default_icon),
            std::mem::take(&mut st.order),
            std::mem::take(&mut st.last_snapshot),
            std::mem::take(&mut st.last_zoom),
            std::mem::take(&mut st.layout_dirty),
            st.slot_length as f32 / scale,
            !st.cfg.panel.edge.is_horizontal(),
            st.cfg.panel.mode == Mode::Dock,
            st.cfg.tasks.centered,
            st.cfg.tasks.quick_launch,
            st.cfg.tasks.quick_launch_width.max(0) as f32,
            st.look,
            st.zoom_x,
        )
    };

    // Windows that closed stop their icon lookups, and late answers for them
    // are thrown away.
    let mut gone = Vec::new();
    entries.retain(|e| {
        let keep = current.contains(&e.hwnd);
        if !keep {
            gone.push(e.icon_token);
        }
        keep
    });
    for token in gone {
        icons::forget_window_icon(token);
    }
    icon_cache.retain(|k, _| current.contains(k));
    // EnumWindows is top-to-bottom in z-order; reverse so older windows come
    // first when several appear at once.
    for h in current.iter().rev() {
        if !entries.iter().any(|e| e.hwnd == *h) {
            entries.push(Entry {
                hwnd: *h,
                title: String::new(),
                active: false,
                minimized: false,
                path: None,
                icon_token: NEXT_ICON_TOKEN.fetch_add(1, Ordering::Relaxed),
            });
        }
    }

    let px = icon_px_for(&cfg);
    let fallback = default_icon
        .get_or_insert_with(|| icons::default_icon(px, look).unwrap_or_default())
        .clone();
    // Pinned icons come from the icon worker too. A loaded icon shows at once;
    // while one loads, or when the shell has none, the default shows.
    let pinned_icons: Vec<Image> = pinned
        .iter()
        .map(|app| {
            icons::shell_image_async(&app.path.to_string_lossy(), px, look)
                .unwrap_or_else(|| fallback.clone())
        })
        .collect();
    // True when this pass takes in a finished or a given-up window icon, so
    // the buttons are pushed again even if the window list did not change.
    let mut icons_added = false;
    for e in entries.iter_mut() {
        let hwnd = HWND(e.hwnd as *mut c_void);
        e.title = window_title(hwnd);
        e.minimized = unsafe { IsIconic(hwnd).as_bool() };
        e.active = hwnd == fg || hwnd == fg_root;
        if e.path.is_none() {
            e.path = process_path(hwnd);
        }

        let slot = icon_cache.entry(e.hwnd).or_default();
        if slot.image.is_none() && slot.attempts < MAX_ICON_ATTEMPTS {
            let last_try = slot.attempts + 1 >= MAX_ICON_ATTEMPTS;
            match icons::window_icon_async(e.icon_token, hwnd, px, last_try, look) {
                icons::WindowIcon::Ready(image) => {
                    slot.image = Some(image);
                    icons_added = true;
                }
                icons::WindowIcon::Failed => {
                    slot.attempts += 1;
                    if slot.attempts == MAX_ICON_ATTEMPTS {
                        slot.image = Some(fallback.clone());
                        icons_added = true;
                    }
                }
                icons::WindowIcon::Pending => {}
            }
        }
    }

    // Pinned apps come first, in config order. Each owns the first window that
    // comes from the same program, so one app never shows twice. In Quick
    // Launch mode a pin is only a launcher: its windows show in the running
    // section like every other window.
    let mut rows: Vec<Row> = Vec::new();
    if quick {
        for i in 0..pinned.len() {
            rows.push(Row {
                hwnd: None,
                pinned: Some(i),
            });
        }
        for e in entries.iter() {
            rows.push(Row {
                hwnd: Some(e.hwnd),
                pinned: None,
            });
        }
    } else {
        let mut claimed = vec![false; entries.len()];
        for (i, app) in pinned.iter().enumerate() {
            let owner = entries.iter().enumerate().position(|(j, e)| {
                !claimed[j] && e.path.as_deref().is_some_and(|p| apps::same(p, &app.path))
            });
            let hwnd = owner.map(|j| {
                claimed[j] = true;
                entries[j].hwnd
            });
            rows.push(Row {
                hwnd,
                pinned: Some(i),
            });
        }
        for (j, e) in entries.iter().enumerate() {
            if !claimed[j] {
                rows.push(Row {
                    hwnd: Some(e.hwnd),
                    pinned: None,
                });
            }
        }
    }

    // With grouping on, the windows of one program share a button: the first
    // window keeps the row and the others are listed in its menu.
    let mut groups: HashMap<isize, Vec<isize>> = HashMap::new();
    if cfg.tasks.group && !quick {
        let mut keep = vec![true; rows.len()];
        for a in 0..rows.len() {
            let Some(ha) = rows[a].hwnd else {
                continue;
            };
            let Some(pa) = entries
                .iter()
                .find(|e| e.hwnd == ha)
                .and_then(|e| e.path.clone())
            else {
                continue;
            };
            let mut others = Vec::new();
            for (b, row) in rows.iter().enumerate().skip(a + 1) {
                if row.pinned.is_some() || !keep[b] {
                    continue;
                }
                let Some(hb) = row.hwnd else {
                    continue;
                };
                let same = entries
                    .iter()
                    .find(|e| e.hwnd == hb)
                    .and_then(|e| e.path.as_ref())
                    .is_some_and(|p| apps::same(p, &pa));
                if same {
                    keep[b] = false;
                    others.push(hb);
                }
            }
            if !others.is_empty() {
                groups.insert(ha, others);
            }
        }
        let mut index = 0;
        rows.retain(|_| {
            let k = keep[index];
            index += 1;
            k
        });
    }

    // Apply the saved order. Rows that are not in it keep their place after the
    // listed ones. With Quick Launch the two sections sort apart, so a window
    // never moves above a Quick Launch pin.
    let order_key = |r: &Row| match row_path(&entries, &pinned, *r) {
        Some(path) => order
            .iter()
            .position(|cmd| apps::entry_matches(cmd, &path))
            .unwrap_or(usize::MAX),
        None => usize::MAX,
    };
    let split = split_of(quick, &rows);
    if let Some(s) = split {
        rows[..s].sort_by_key(|r| order_key(r));
        rows[s..].sort_by_key(|r| order_key(r));
    } else {
        rows.sort_by_key(|r| order_key(r));
    }

    // (window, title, active, minimized, running) per button.
    let snapshot: Vec<(isize, String, bool, bool, bool)> = rows
        .iter()
        .map(|r| {
            let entry = r.hwnd.and_then(|h| entries.iter().find(|e| e.hwnd == h));
            match r.pinned {
                Some(i) => (
                    r.hwnd.unwrap_or(0),
                    pinned[i].title.clone(),
                    entry.map(|e| e.active).unwrap_or(false),
                    entry.map(|e| e.minimized).unwrap_or(false),
                    r.hwnd.is_some(),
                ),
                None => match entry {
                    Some(e) => {
                        // A grouped button shows as active when any window of
                        // its group is active, and as minimized only when all
                        // of them are.
                        let others = groups.get(&e.hwnd);
                        let active = e.active
                            || others.is_some_and(|list| {
                                list.iter()
                                    .any(|&h| entries.iter().any(|x| x.hwnd == h && x.active))
                            });
                        let minimized = e.minimized
                            && others.is_none_or(|list| {
                                list.iter()
                                    .all(|&h| entries.iter().any(|x| x.hwnd == h && x.minimized))
                            });
                        (e.hwnd, e.title.clone(), active, minimized, true)
                    }
                    None => (0, String::new(), false, false, false),
                },
            }
        })
        .collect();
    // Geometry for this list: button sizes along the main axis, then their
    // offsets. Dragging uses the same numbers.
    let m = metrics_in(&cfg, split);
    let lay = layout_rows(&rows, available, vertical, m, ql_width);
    let Layout {
        widths,
        offsets,
        shown,
        hidden,
        hidden_pins,
        more,
        quick_more,
        quick_more_x,
        section_x,
        show_section,
    } = lay;

    // Dock zoom: the buttons near the pointer grow, about their own centers.
    // A stored pointer position means the pointer is resting on the list; a
    // drag clears it first.
    let (icon, max_icon) = zoom_limits(&cfg);
    let zoom = if zoomable(&cfg) {
        match zoom_x {
            Some(local) => zoom_at(local, &offsets, &widths, icon, max_icon, m.gap),
            None => no_zoom(widths.len(), icon),
        }
    } else {
        no_zoom(widths.len(), icon)
    };
    let changed = snapshot != last
        || layout_dirty
        || worker_icons_changed
        || icons_added
        || zoom != last_zoom;

    // A dock is only as long as its modules need, and `preferred_size` says
    // how long this list is. When that changes, the bar must be laid out
    // again: the host then adds up every module's length and resizes the dock.
    if dock || centered {
        let need = dock_need(&rows, vertical, m);
        let changed = {
            let mut st = state.borrow_mut();
            let changed = if centered {
                let c = st.centered_need != need;
                st.centered_need = need;
                c
            } else {
                false
            };
            let d = st.dock_need != need;
            st.dock_need = need;
            changed || (dock && d)
        };
        if changed {
            crate::host::request_relayout();
        }
    }

    let items: Option<Vec<TaskItem>> = changed.then(|| {
        shown
            .iter()
            .enumerate()
            .map(|(pos, &row_idx)| {
                let r = &rows[row_idx];
                let place = (offsets[pos], widths[pos]);
                let (grow, icon) = zoom[pos];
                let entry = r.hwnd.and_then(|h| entries.iter().find(|e| e.hwnd == h));
                match r.pinned {
                    Some(i) => TaskItem {
                        title: pinned[i].title.clone().into(),
                        icon: pinned_icons.get(i).cloned().unwrap_or_default(),
                        active: entry.map(|e| e.active).unwrap_or(false),
                        minimized: entry.map(|e| e.minimized).unwrap_or(false),
                        running: r.hwnd.is_some(),
                        x: place.0,
                        width: place.1,
                        icon_size: icon,
                        grow,
                    },
                    None => match entry {
                        Some(e) => TaskItem {
                            title: e.title.clone().into(),
                            icon: icon_cache
                                .get(&e.hwnd)
                                .and_then(|s| s.image.clone())
                                .unwrap_or_default(),
                            active: e.active,
                            minimized: e.minimized,
                            running: true,
                            x: place.0,
                            width: place.1,
                            icon_size: icon,
                            grow,
                        },
                        None => TaskItem {
                            title: "".into(),
                            icon: Image::default(),
                            active: false,
                            minimized: false,
                            running: false,
                            x: place.0,
                            width: place.1,
                            icon_size: icon,
                            grow,
                        },
                    },
                }
            })
            .collect()
    });

    {
        let mut st = state.borrow_mut();
        st.entries = entries;
        st.icons = icon_cache;
        st.pinned = pinned;
        st.pinned_icons = pinned_icons;
        st.default_icon = default_icon;
        st.icon_version = icon_version;
        st.order = order;
        st.widths = widths;
        st.offsets = offsets;
        st.shown = shown;
        st.hidden = hidden;
        st.hidden_pins = hidden_pins;
        st.more = more;
        st.quick_more = quick_more;
        st.quick_more_x = quick_more_x;
        st.section_x = section_x;
        st.show_section = show_section;
        st.quick = quick;
        st.split = split;
        st.rows = rows;
        st.groups = groups;
        st.last_snapshot = snapshot;
        st.last_zoom = zoom;
    }
    if let Some(items) = items {
        ui.global::<TasksState>()
            .set_items(ModelRc::new(VecModel::from(items)));
    }
    let global = ui.global::<TasksState>();
    if global.get_show_more() != more {
        global.set_show_more(more);
    }
    if global.get_quick_more() != quick_more {
        global.set_quick_more(quick_more);
    }
    if global.get_quick_more_x() != quick_more_x {
        global.set_quick_more_x(quick_more_x);
    }
    if global.get_show_section() != show_section {
        global.set_show_section(show_section);
    }
    if global.get_section_x() != section_x {
        global.set_section_x(section_x);
    }
    // The list that is open lost its last row: nothing to show.
    if crate::popup::tasks_open() {
        let st = state.borrow();
        let stale = if st.overflow_quick {
            st.hidden_pins.is_empty()
        } else {
            st.hidden.is_empty()
        };
        drop(st);
        if stale {
            crate::popup::hide_tasks();
        }
    }
}

// -------------------------------------------------------------- menu -------

fn dpi() -> i32 {
    (unsafe { GetDpiForSystem() } as i32).max(96)
}

/// Title, program path and window behind one button.
fn menu_path(st: &State, index: usize) -> Option<(String, Option<PathBuf>, Option<isize>)> {
    let row = st.rows.get(index)?;
    match row.pinned {
        Some(i) => {
            let app = st.pinned.get(i)?;
            Some((app.title.clone(), Some(app.path.clone()), row.hwnd))
        }
        None => {
            let hwnd = row.hwnd?;
            let entry = st.entries.iter().find(|e| e.hwnd == hwnd)?;
            Some((entry.title.clone(), entry.path.clone(), Some(hwnd)))
        }
    }
}

/// Program path behind a row, when it has one.
fn row_path(entries: &[Entry], pinned: &[App], row: Row) -> Option<PathBuf> {
    match row.pinned {
        Some(i) => pinned.get(i).map(|a| a.path.clone()),
        None => row
            .hwnd
            .and_then(|h| entries.iter().find(|e| e.hwnd == h))
            .and_then(|e| e.path.clone()),
    }
}

// -------------------------------------------------------------- drag -------

fn drag_begin(state: &Rc<RefCell<State>>, ui: &PanelWindow, index: usize) {
    let mut st = state.borrow_mut();
    let Some(row) = st.shown.get(index).copied() else {
        return;
    };
    st.suppress_click = false;
    st.drag = Some(Drag {
        from: row,
        target: row,
    });
    // Dock zoom goes away while a button is dragged.
    if st.zoom_x.take().is_some() {
        st.layout_dirty = true;
        TASKS_DIRTY.store(true, Ordering::SeqCst);
        crate::host::request_pump();
    }
    drop(st);
    let global = ui.global::<TasksState>();
    global.set_drag_from(index as i32);
    global.set_drag_indicator(-1.0);
}

/// Push the drop line into the UI. Called on every pump, so it is cheap.
fn sync_drag(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    let indicator = {
        let st = state.borrow();
        match st.drag {
            // Dropping the button back where it is: no line.
            Some(d) if d.target != d.from => {
                let gap = st.cfg.tasks.spacing.clamp(0, 24) as f32;
                let shown_pos = |row: usize| st.shown.iter().position(|r| *r == row);
                match (shown_pos(d.target), shown_pos(d.from)) {
                    (Some(t), Some(f)) => {
                        let x = if t < f {
                            // Moves left: the line goes before the target button.
                            st.offsets[t] - gap / 2.0
                        } else {
                            // Moves right: the line goes after it.
                            st.offsets[t] + st.widths[t] + gap / 2.0
                        };
                        x.max(0.0)
                    }
                    _ => -1.0,
                }
            }
            _ => -1.0,
        }
    };
    let global = ui.global::<TasksState>();
    if global.get_drag_indicator() != indicator {
        global.set_drag_indicator(indicator);
    }
}

fn drag_end(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    let Some(drag) = state.borrow_mut().drag.take() else {
        return;
    };
    {
        let global = ui.global::<TasksState>();
        global.set_drag_from(-1);
        global.set_drag_indicator(-1.0);
    }

    let mut commands: Vec<Option<String>> = {
        let st = state.borrow();
        st.rows
            .iter()
            .map(|r| {
                row_path(&st.entries, &st.pinned, *r).map(|p| p.to_string_lossy().into_owned())
            })
            .collect()
    };
    // A press that did not reach another button is a click, not a move.
    let moved = drag.target != drag.from && drag.target < commands.len();
    state.borrow_mut().suppress_click = moved;
    if !moved {
        return;
    }

    let item = commands.remove(drag.from);
    commands.insert(drag.target, item);
    let order: Vec<String> = commands.into_iter().flatten().collect();

    state.borrow_mut().order = order.clone();
    // The order belongs to the program, not to this bar: every task list reads
    // the same list, so a drag here moves the button on the other bars too.
    let path = config::config_path();
    if let Err(e) = config::set_task_order(&path, &order) {
        crate::warn!("could not save the task order: {e}");
        refresh(state, ui);
        return;
    }
    refresh(state, ui);
    // Do not wait for the config watcher: every task list must show the new
    // order now, not only the one that was dragged. The comment in menu.rs says
    // the same for the pins.
    crate::request_reload();
}

/// The windows behind one button: its own window first, then the other
/// windows of its group.
fn group_list(st: &State, hwnd: isize) -> Vec<isize> {
    let mut list = vec![hwnd];
    if let Some(others) = st.groups.get(&hwnd) {
        list.extend(others.iter().copied());
    }
    list
}

/// The window a click on this button brings to the front now. A grouped
/// button goes round its windows; a plain button brings its own window.
fn next_window(st: &State, hwnd: isize) -> isize {
    let list = group_list(st, hwnd);
    if list.len() <= 1 {
        return hwnd;
    }
    let foreground = unsafe { GetForegroundWindow().0 as isize };
    match list.iter().position(|&h| h == foreground) {
        Some(i) => list[(i + 1) % list.len()],
        None => list[0],
    }
}

/// Use one button: focus its window, or start a pinned app that has none.
fn activate_row(state: &Rc<RefCell<State>>, index: usize) {
    let (hwnd, path) = {
        let st = state.borrow();
        let Some(row) = st.rows.get(index) else {
            return;
        };
        let path = row
            .pinned
            .and_then(|i| st.pinned.get(i))
            .map(|a| a.path.clone());
        (row.hwnd, path)
    };
    // Shift-click opens a new window of the same program.
    let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
    match hwnd {
        Some(h) if shift => match path {
            Some(p) => apps::launch(&p),
            None => activate_window(HWND(h as *mut c_void)),
        },
        Some(h) => {
            // A grouped button goes round its windows, one per click.
            let target = {
                let st = state.borrow();
                next_window(&st, h)
            };
            activate_window(HWND(target as *mut c_void));
        }
        None => {
            if let Some(p) = path {
                apps::launch(&p);
            }
        }
    }
}

/// Middle click on a button: ask its window to close.
fn close_row(state: &Rc<RefCell<State>>, index: usize) {
    let hwnd = state.borrow().rows.get(index).and_then(|r| r.hwnd);
    if let Some(h) = hwnd {
        unsafe {
            let _ = PostMessageW(HWND(h as *mut c_void), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
    }
}

/// Right click on a button: show its context menu.
fn show_menu(state: &Rc<RefCell<State>>, index: usize) {
    let data = {
        let st = state.borrow();
        menu_path(&st, index).map(|(t, p, h)| {
            let others = h
                .and_then(|h| st.groups.get(&h))
                .map(|list| {
                    list.iter()
                        .filter_map(|&other| {
                            st.entries
                                .iter()
                                .find(|e| e.hwnd == other)
                                .map(|e| (e.title.clone(), other))
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            (t, p, h, st.cfg.clone(), others)
        })
    };
    let Some((title, path, hwnd, cfg, others)) = data else {
        return;
    };
    let target = match hwnd {
        Some(h) => {
            let mut target = crate::menu::Target::window(title, path, h);
            target.windows = others;
            target
        }
        None => match path {
            Some(p) => crate::menu::Target::app(title, p),
            None => return,
        },
    };
    crate::menu::show(target, &cfg);
}

// ---------------------------------------------------------- overflow -------

/// Where a button in the open overflow list sits in the full row list.
fn abs_index(state: &Rc<RefCell<State>>, index: usize) -> Option<usize> {
    let st = state.borrow();
    let list = if st.overflow_quick {
        &st.hidden_pins
    } else {
        &st.hidden
    };
    list.get(index).copied()
}

/// Open the overflow list for the Quick Launch pins (`quick` true), or for the
/// open windows. Each chevron has its own list.
fn open_overflow(state: &Rc<RefCell<State>>, quick: bool) {
    if crate::popup::tasks_open() {
        crate::popup::hide_tasks();
        return;
    }
    let (items, anchor) = {
        let mut st = state.borrow_mut();
        st.overflow_quick = quick;
        let list = if quick { &st.hidden_pins } else { &st.hidden };
        let items: Vec<TaskEntry> = list
            .iter()
            .map(|&row| &st.rows[row])
            .map(|r| match r.pinned {
                Some(i) => TaskEntry {
                    title: st.pinned[i].title.clone().into(),
                    icon: st.pinned_icons.get(i).cloned().unwrap_or_default(),
                    running: r.hwnd.is_some(),
                },
                None => {
                    let entry = r.hwnd.and_then(|h| st.entries.iter().find(|e| e.hwnd == h));
                    TaskEntry {
                        title: entry.map(|e| e.title.clone()).unwrap_or_default().into(),
                        icon: r
                            .hwnd
                            .and_then(|h| st.icons.get(&h))
                            .and_then(|s| s.image.clone())
                            .unwrap_or_default(),
                        running: true,
                    }
                }
            })
            .collect();
        let scale = dpi() as f32 / 96.0;
        let anchor = if quick {
            st.slot_offset + (st.quick_more_x * scale) as i32
        } else {
            st.slot_offset + st.slot_length - (MORE_W * scale) as i32
        };
        (items, anchor)
    };
    if items.is_empty() {
        return;
    }
    crate::popup::show_tasks(items, anchor, dpi());
}

/// The chevron at the end of a full list: open or close the windows that did
/// not fit on the bar.
fn more_clicked(state: &Rc<RefCell<State>>) {
    open_overflow(state, false);
}

/// The chevron at the end of Quick Launch: open or close the pins that did
/// not fit in that section.
fn quick_more_clicked(state: &Rc<RefCell<State>>) {
    open_overflow(state, true);
}

/// A click in the overflow list: use that window, or start that pinned app.
fn popup_activate(state: &Rc<RefCell<State>>, ui: &PanelWindow, index: usize) {
    crate::popup::hide_tasks();
    if let Some(row) = abs_index(state, index) {
        activate_row(state, row);
    }
    refresh(state, ui);
}

/// A right click in the overflow list: the menu for that button.
fn popup_context(state: &Rc<RefCell<State>>, index: usize) {
    crate::popup::hide_tasks();
    if let Some(row) = abs_index(state, index) {
        show_menu(state, row);
    }
}

/// A middle click in the overflow list: close that window.
fn popup_close(state: &Rc<RefCell<State>>, ui: &PanelWindow, index: usize) {
    crate::popup::hide_tasks();
    if let Some(row) = abs_index(state, index) {
        close_row(state, row);
    }
    refresh(state, ui);
}

// ----------------------------------------------------------- actions -------

/// Taskbar-style click: restore if minimized, minimize if already active,
/// otherwise bring to front.
fn activate_window(hwnd: HWND) {
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        } else if GetForegroundWindow() == hwnd {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        } else {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_match_compares_every_edge() {
        let a = RECT {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1080,
        };
        assert!(same_rect(a, a));
        assert!(!same_rect(a, RECT { right: 2560, ..a }));
    }

    fn row(running: bool) -> Row {
        Row {
            hwnd: running.then_some(1),
            pinned: None,
        }
    }

    /// A bar with room for titles and 48 px thick: its icon-only buttons are
    /// 44 px wide.
    fn wide() -> Metrics {
        Metrics {
            icon_w: ICON_W_MAX,
            titles: true,
            gap: 4.0,
            split: None,
        }
    }

    #[test]
    fn wide_bar_caps_button_width() {
        // 2 open windows + 1 icon-only button in 500 logical px.
        let rows = [row(true), row(true), row(false)];
        let widths = row_layout(&rows, 500.0, false, wide()).widths;
        assert_eq!(widths, vec![MAX_W, MAX_W, ICON_W_MAX]);
        assert_eq!(row_offsets(&widths, 4.0, None), vec![0.0, 184.0, 368.0]);
    }

    #[test]
    fn narrow_bar_shrinks_buttons_all_the_way_to_icons() {
        // 3 windows need 278 px for their titles, so 250 px gives icon-only
        // buttons of the same width, never a half-wide button.
        let rows = [row(true), row(true), row(true)];
        let lay = row_layout(&rows, 250.0, false, wide());
        assert_eq!(lay.widths, vec![ICON_W_MAX; 3]);
        assert_eq!(lay.visible, 3);
        assert!(!lay.more);
    }

    #[test]
    fn a_dock_asks_for_the_length_its_titles_need() {
        let rows = [row(true), row(false)];
        assert_eq!(needed(&rows, false, ICON_W_MAX, 4.0, None), 92.0); // 44 + 4 + 44
        assert_eq!(needed(&rows, true, ICON_W_MAX, 4.0, None), 138.0); // 90 + 4 + 44
        assert_eq!(needed(&[], true, ICON_W_MAX, 4.0, None), 0.0);
        // No gap: the buttons touch.
        assert_eq!(needed(&rows, false, ICON_W_MAX, 0.0, None), 88.0);
    }

    #[test]
    fn full_list_moves_the_extra_rows_behind_the_chevron() {
        // 100 px cannot hold 3 icon-only buttons (140 px with the gaps).
        let rows = [row(true), row(true), row(true)];
        let lay = row_layout(&rows, 100.0, false, wide());
        assert_eq!(lay.visible, 1);
        assert!(lay.more);
        assert_eq!(lay.widths, vec![ICON_W_MAX]);

        // The empty list needs no chevron.
        let lay = row_layout(&[], 100.0, false, wide());
        assert_eq!((lay.visible, lay.more), (0, false));
    }

    #[test]
    fn a_side_bar_moves_the_extra_rows_behind_the_chevron() {
        let rows = [row(true), row(true), row(true)];
        // 3 rows need 128 px; 120 px leaves room for 2 rows and the chevron.
        let lay = row_layout(&rows, 120.0, true, wide());
        assert_eq!(lay.visible, 2);
        assert!(lay.more);
        assert_eq!(lay.widths, vec![VERTICAL_W; 2]);
        // Enough room for all three: no chevron.
        let lay = row_layout(&rows, 200.0, true, wide());
        assert_eq!((lay.visible, lay.more), (3, false));
    }

    #[test]
    fn pointer_lands_on_the_button_under_it() {
        let widths = vec![44.0, 180.0, 180.0];
        let offsets = row_offsets(&widths, 4.0, None);
        assert_eq!(index_at(&offsets, &widths, 0.0, 4.0, None), Some(0));
        assert_eq!(index_at(&offsets, &widths, 40.0, 4.0, None), Some(0));
        assert_eq!(index_at(&offsets, &widths, 60.0, 4.0, None), Some(1));
        assert_eq!(index_at(&offsets, &widths, 250.0, 4.0, None), Some(2));
        assert_eq!(index_at(&offsets, &widths, 900.0, 4.0, None), None);
        assert_eq!(index_at(&[], &[], 10.0, 4.0, None), None);
    }

    #[test]
    fn a_thin_bar_keeps_its_buttons_narrow() {
        // A 32 px bar is 24 px tall inside, so it has no room for a title: the
        // buttons shrink to their icon instead of keeping an empty title space.
        let thin = Metrics {
            icon_w: (16.0 + ICON_PAD).clamp(ICON_W_MIN, ICON_W_MAX),
            titles: false,
            gap: 4.0,
            split: None,
        };
        let rows = [row(true), row(true)];
        let lay = row_layout(&rows, 500.0, false, thin);
        assert_eq!(lay.widths, vec![36.0, 36.0]);
        assert_eq!(
            needed(&rows, thin.titles, thin.icon_w, thin.gap, None),
            76.0
        ); // 36 + 4 + 36
    }

    #[test]
    fn quick_launch_puts_a_divider_between_the_sections() {
        let pin = Row {
            hwnd: None,
            pinned: Some(0),
        };
        let win = Row {
            hwnd: Some(1),
            pinned: None,
        };
        let rows = [pin, win];
        let split = split_of(true, &rows);
        assert_eq!(split, Some(1));
        let widths = vec![ICON_W_MAX, ICON_W_MAX];
        let offsets = row_offsets(&widths, 4.0, split);
        // Space for the divider sits between the pin and the open window.
        assert_eq!(offsets, vec![0.0, ICON_W_MAX + 4.0 + SECTION_W]);
        assert!(
            needed(&rows, false, ICON_W_MAX, 4.0, split)
                > needed(&rows, false, ICON_W_MAX, 4.0, None)
        );
        assert_eq!(
            index_at(&offsets, &widths, offsets[1] - 1.0, 4.0, split),
            None
        );
        assert_eq!(index_at(&offsets, &widths, offsets[1], 4.0, split), Some(1));
        // Without Quick Launch a pin owns its window instead of splitting.
        assert_eq!(split_of(false, &rows), None);
    }

    fn pin() -> Row {
        Row {
            hwnd: None,
            pinned: Some(0),
        }
    }

    #[test]
    fn a_saved_quick_launch_width_hides_the_extra_pins_behind_their_own_chevron() {
        let win = Row {
            hwnd: Some(1),
            pinned: None,
        };
        // 4 pins, then 2 open windows, on a 600 px bar.
        let rows = [pin(), pin(), pin(), pin(), win, win];
        let mut m = wide();
        m.split = split_of(true, &rows);
        let lay = layout_rows(&rows, 600.0, false, m, 132.0);
        // 2 pins fit before their chevron: 44 + 4 + 44 = 92, and the chevron
        // with its gap needs 26 + 4 = 30 more. A third pin needs 140.
        assert_eq!(lay.shown, vec![0, 1, 4, 5]);
        assert_eq!(lay.hidden_pins, vec![2, 3]);
        assert!(lay.quick_more);
        assert_eq!(lay.quick_more_x, 132.0 - SECTION_W - MORE_W);
        // The windows keep their own overflow list, which is empty here.
        assert_eq!(lay.hidden, Vec::<usize>::new());
        assert!(!lay.more);
        assert_eq!(lay.widths[0], ICON_W_MAX);
        assert_eq!(lay.offsets[0], 0.0);
        assert_eq!(lay.offsets[1], ICON_W_MAX + 4.0);
        // The windows start after the divider and share the rest of the bar.
        assert_eq!(lay.widths[2], MAX_W);
        assert_eq!(lay.offsets[2], 132.0);
        assert_eq!(lay.offsets[3], 132.0 + MAX_W + 4.0);
        assert!(lay.show_section);
        assert_eq!(lay.section_x, 132.0 - SECTION_W / 2.0);

        // Without a saved width every pin shows, as before.
        let lay = layout_rows(&rows, 600.0, false, m, 0.0);
        assert_eq!(lay.hidden, Vec::<usize>::new());
        assert_eq!(lay.hidden_pins, Vec::<usize>::new());
        assert!(!lay.quick_more);
        assert_eq!(lay.shown.len(), 6);
    }

    #[test]
    fn quick_launch_and_running_windows_have_separate_overflows() {
        let win = Row {
            hwnd: Some(1),
            pinned: None,
        };
        // 8 pins and 3 windows, 400 px wide, 268 px for Quick Launch.
        let rows = [
            pin(),
            pin(),
            pin(),
            pin(),
            pin(),
            pin(),
            pin(),
            pin(),
            win,
            win,
            win,
        ];
        let mut m = wide();
        m.split = split_of(true, &rows);
        let lay = layout_rows(&rows, 400.0, false, m, 268.0);
        // 4 pins fit before their chevron: 4 * 44 + 3 * 4 = 188, and the
        // chevron with its gap needs 30 more. A fifth pin needs 236.
        assert_eq!(lay.shown, vec![0, 1, 2, 3, 8, 9]);
        assert_eq!(lay.hidden_pins, vec![4, 5, 6, 7]);
        assert!(lay.quick_more);
        assert_eq!(lay.quick_more_x, 268.0 - SECTION_W - MORE_W);
        // 132 px are left for the windows: two windows and the chevron
        // (44 + 4 + 44 + 26 = 118) fit, three need 166.
        assert_eq!(lay.hidden, vec![10]);
        assert!(lay.more);
        assert_eq!(lay.widths[4], ICON_W_MAX);
        assert_eq!(lay.widths[5], ICON_W_MAX);
    }

    #[test]
    fn a_short_bar_hides_the_windows_that_do_not_fit() {
        let rows = [
            pin(),
            Row {
                hwnd: Some(1),
                pinned: None,
            },
            Row {
                hwnd: Some(1),
                pinned: None,
            },
            Row {
                hwnd: Some(1),
                pinned: None,
            },
        ];
        let mut m = wide();
        m.split = split_of(true, &rows);
        // 300 px wide, 200 px for Quick Launch: 100 px left for 3 windows.
        // Icon-only buttons need 44 * 3 + 4 * 2 = 140, so not all fit. One
        // window and the chevron (44 + 26 = 70) fit, two need 118.
        let lay = layout_rows(&rows, 300.0, false, m, 200.0);
        assert_eq!(lay.shown, vec![0, 1]);
        assert_eq!(lay.hidden, vec![2, 3]);
        assert_eq!(lay.hidden_pins, Vec::<usize>::new());
        assert!(!lay.quick_more);
        assert!(lay.more);
        assert!(lay.show_section);
    }

    #[test]
    fn dock_zoom_grows_the_buttons_near_the_pointer() {
        let offsets = vec![0.0, 56.0, 112.0, 168.0, 224.0];
        let widths = vec![52.0; 5];
        // Pointer on the middle button: it gets the largest icon, its two
        // neighbours grow a little, and the far ends stay at rest.
        let zoom = zoom_at(138.0, &offsets, &widths, 32.0, 56.0, 4.0);
        assert!(zoom[2].0 > 12.0 && zoom[2].1 > 44.0);
        assert!(zoom[1].0 > 0.0 && zoom[1].0 < zoom[2].0);
        assert!(zoom[3].0 > 0.0 && zoom[3].0 < zoom[2].0);
        assert_eq!(zoom[0], (0.0, 32.0));
        assert_eq!(zoom[4], (0.0, 32.0));
        // Each zoomed button stays centred on its resting place.
        let (z_offsets, z_widths) = zoomed(&offsets, &widths, &zoom);
        for i in 0..5 {
            let center = z_offsets[i] + z_widths[i] / 2.0;
            let rest = offsets[i] + widths[i] / 2.0;
            assert!((center - rest).abs() < 0.001);
        }
        // An icon never grows past the bar.
        let capped = zoom_at(138.0, &offsets, &widths, 32.0, 36.0, 4.0);
        assert!(capped.iter().all(|z| z.1 <= 36.0 + 0.001));
        // Far from the list nothing changes.
        let none = zoom_at(900.0, &offsets, &widths, 32.0, 56.0, 4.0);
        assert!(none.iter().all(|z| *z == (0.0, 32.0)));
    }

    #[test]
    fn dock_zoom_works_on_every_screen_edge() {
        let mut cfg = BarCfg::default();
        cfg.tasks.zoom = true;
        cfg.panel.mode = Mode::Dock;
        for edge in [
            crate::config::Edge::Top,
            crate::config::Edge::Bottom,
            crate::config::Edge::Left,
            crate::config::Edge::Right,
        ] {
            cfg.panel.edge = edge;
            assert!(zoomable(&cfg));
        }
        cfg.panel.mode = Mode::Full;
        assert!(!zoomable(&cfg));
        cfg.panel.mode = Mode::Dock;
        cfg.tasks.zoom = false;
        assert!(!zoomable(&cfg));
    }
}
