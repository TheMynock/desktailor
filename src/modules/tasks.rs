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
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use slint::{ComponentHandle, Image, ModelRc, Timer, TimerMode, VecModel};
use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, BOOL, HMODULE, HWND, LPARAM, TRUE, WPARAM};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{icons, Module};
use crate::apps::{self, App};
use crate::config::{self, BarCfg, Mode, TaskPreview, TasksText};
use crate::layout::Size;
use crate::ui::{PanelWindow, TaskEntry, TaskItem, TasksState};

/// Task icons follow the bar's thickness: half of it, within these limits,
/// in logical pixels. The same numbers are in host.rs and panel.slint.
const ICON_MIN: f32 = 12.0;
const ICON_MAX: f32 = 32.0;
/// Give up looking for a window's own icon after this many tries.
const MAX_ICON_ATTEMPTS: u8 = 5;

static TASKS_DIRTY: AtomicBool = AtomicBool::new(true);

// ------------------------------------------------------------- state -------

struct Entry {
    hwnd: isize,
    title: String,
    active: bool,
    minimized: bool,
    /// The program that owns the window, looked up once.
    path: Option<PathBuf>,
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
    /// Length the centred task list asked for last, logical pixels.
    centered_need: i32,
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
        st.cfg = cfg.clone();
        st.order = cfg.tasks.order.clone();
        st.quick = cfg.tasks.quick_launch;
        st.layout_dirty = true;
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
                None => eprintln!("tasks: cannot find pinned app \"{command}\""),
            }
        }

        let px = icon_px_for(cfg);
        // A new thickness means new icon sizes: load every icon again.
        if st.icon_px != px {
            st.icons.clear();
            st.icon_px = px;
        }
        st.pinned_icons = st
            .pinned
            .iter()
            .map(|app| icon_for(&app.path, px))
            .collect();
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
            if let Some(row) = row_at(&state.borrow(), index as usize) {
                activate_row(&state, row);
            }
        });
        let state = self.state.clone();
        tasks.on_close(move |index| {
            if let Some(row) = row_at(&state.borrow(), index as usize) {
                close_row(&state, row);
            }
        });

        // Right click asks for a context menu on that button.
        let state = self.state.clone();
        tasks.on_context(move |index| {
            if let Some(row) = row_at(&state.borrow(), index as usize) {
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
        if TASKS_DIRTY.swap(false, Ordering::SeqCst) {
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
        // The divider itself takes no tooltip.
        let under = if on_divider {
            None
        } else {
            index_at(&st.widths, &st.offsets, local, gap, split_shown)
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
        let mut live = None;
        if let Some(pos) = under {
            let row = st.shown[pos];
            title = st
                .last_snapshot
                .get(row)
                .map(|r| r.1.clone())
                .unwrap_or_default();
            if st.cfg.tasks.preview == TaskPreview::Live {
                live = st.rows.get(row).and_then(|r| r.hwnd);
            }
            let offset = st.offsets[pos];
            let along = st.slot_offset + (offset * scale) as i32;
            let (px, py) = if st.cfg.panel.edge.is_horizontal() {
                (along, 0)
            } else {
                (0, along)
            };
            let (sx, sy) = crate::host::to_screen(px, py);
            let length = (st.widths[pos] * scale) as i32;
            item = crate::tooltip::Item {
                x: sx,
                y: sy,
                width: length,
                height: length,
            };
        }
        drop(st);
        // A running window can show its live preview; a pin that is not
        // running has no window, so it keeps the tooltip.
        match live {
            Some(hwnd) => crate::tooltip::show_preview(hwnd, &title, item),
            None => crate::tooltip::show(&title, item),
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
            eprintln!("could not save the Quick Launch width: {e}");
        }
        TASKS_DIRTY.store(true, Ordering::SeqCst);
        crate::request_reload();
    }
}

impl Drop for TasksModule {
    fn drop(&mut self) {
        for h in self.hooks.drain(..) {
            unsafe {
                let _ = UnhookWinEvent(h);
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

fn icon_px_for(cfg: &BarCfg) -> i32 {
    let thickness = cfg.panel.thickness as f32;
    (thickness * 0.5).clamp(ICON_MIN, ICON_MAX) as i32 * dpi() / 96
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

fn icon_for(path: &Path, px: i32) -> Image {
    icons::shell_image(&path.to_string_lossy(), px)
        .or_else(|| icons::default_icon(px))
        .unwrap_or_default()
}

fn refresh(state: &Rc<RefCell<State>>, ui: &PanelWindow) {
    // The bar's own settings, not whichever bar happens to be active while
    // its timer runs.
    let cfg = state.borrow().cfg.clone();
    let current = enumerate();
    let (fg, fg_root) = unsafe {
        let fg = GetForegroundWindow();
        (fg, GetAncestor(fg, GA_ROOTOWNER))
    };

    // Take the data out so no borrow is held while we call into Windows.
    let (
        mut entries,
        mut icon_cache,
        pinned,
        pinned_icons,
        order,
        last,
        layout_dirty,
        available,
        vertical,
        dock,
        centered,
        quick,
        ql_width,
    ) = {
        let mut st = state.borrow_mut();
        let scale = dpi() as f32 / 96.0;
        (
            std::mem::take(&mut st.entries),
            std::mem::take(&mut st.icons),
            std::mem::take(&mut st.pinned),
            std::mem::take(&mut st.pinned_icons),
            std::mem::take(&mut st.order),
            std::mem::take(&mut st.last_snapshot),
            std::mem::take(&mut st.layout_dirty),
            st.slot_length as f32 / scale,
            !st.cfg.panel.edge.is_horizontal(),
            st.cfg.panel.mode == Mode::Dock,
            st.cfg.tasks.centered,
            st.cfg.tasks.quick_launch,
            st.cfg.tasks.quick_launch_width.max(0) as f32,
        )
    };

    entries.retain(|e| current.contains(&e.hwnd));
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
            });
        }
    }

    let px = icon_px_for(&cfg);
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
            slot.attempts += 1;
            let last_try = slot.attempts == MAX_ICON_ATTEMPTS;
            slot.image = icons::window_icon(hwnd, px, last_try);
            if slot.image.is_none() && slot.attempts == MAX_ICON_ATTEMPTS {
                slot.image = icons::default_icon(px);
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
                    Some(e) => (e.hwnd, e.title.clone(), e.active, e.minimized, true),
                    None => (0, String::new(), false, false, false),
                },
            }
        })
        .collect();
    let changed = snapshot != last || layout_dirty;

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
                        },
                        None => TaskItem {
                            title: "".into(),
                            icon: Image::default(),
                            active: false,
                            minimized: false,
                            running: false,
                            x: place.0,
                            width: place.1,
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
        st.last_snapshot = snapshot;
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

// ----------------------------------------------------------- geometry -------

/// What fits on the bar: button sizes, how many rows fit, and whether a
/// chevron is needed for the rest.
struct RowLayout {
    widths: Vec<f32>,
    visible: usize,
    more: bool,
}

/// What a button looks like on this bar: an icon-only button follows the icon
/// size, and a thin bar has no room for titles.
#[derive(Clone, Copy)]
struct Metrics {
    icon_w: f32,
    titles: bool,
    /// Space between two buttons, logical pixels.
    gap: f32,
    /// The Quick Launch divider, when both sections show.
    split: Option<usize>,
}

/// The button metrics of one bar. The timer of a bar can run while another
/// bar is active, so a refresh passes its own bar's config here.
fn metrics_in(cfg: &BarCfg, split: Option<usize>) -> Metrics {
    let thickness = cfg.panel.thickness as f32;
    let icon = (thickness * 0.5).clamp(ICON_MIN, ICON_MAX);
    Metrics {
        icon_w: (icon + ICON_PAD).clamp(ICON_W_MIN, ICON_W_MAX),
        // Same rule as `icon_px` and as the module height in host.rs, and the
        // "icons only" option takes the titles away.
        titles: cfg.tasks.text == TasksText::Running && thickness - 8.0 >= TITLE_H,
        gap: cfg.tasks.spacing.clamp(0, 24) as f32,
        split,
    }
}

fn metrics(split: Option<usize>) -> Metrics {
    metrics_in(&crate::current_bar(), split)
}

/// Quick Launch splits the rows into pins, then open windows, when both are
/// there. The answer is the index of the first window.
fn split_of(quick: bool, rows: &[Row]) -> Option<usize> {
    if !quick {
        return None;
    }
    let pins = rows.iter().take_while(|r| r.pinned.is_some()).count();
    (pins > 0 && pins < rows.len()).then_some(pins)
}

/// Length the buttons need along the bar. With `titles` every open window has
/// room for its title; without it every button is icon sized.
fn needed(rows: &[Row], titles: bool, icon_w: f32, gap: f32, split: Option<usize>) -> f32 {
    if rows.is_empty() {
        return 0.0;
    }
    let n = rows.len() as f32;
    let running = rows.iter().filter(|r| r.hwnd.is_some()).count() as f32;
    let mut width = if titles {
        MIN_W * running + icon_w * (n - running)
    } else {
        icon_w * n
    };
    width += gap * (n - 1.0);
    if has_divider(rows.len(), split) {
        width += SECTION_W;
    }
    width
}

/// True when the divider sits between two sections that both have a row.
fn has_divider(rows: usize, split: Option<usize>) -> bool {
    split.is_some_and(|s| s > 0 && s < rows)
}

/// The length the buttons need in a dock, logical pixels. A vertical bar
/// stacks them, so their height is what counts there.
fn dock_need(rows: &[Row], vertical: bool, m: Metrics) -> i32 {
    if rows.is_empty() {
        return 0;
    }
    let n = rows.len() as f32;
    let mut px = if vertical {
        VERTICAL_W * n + m.gap * (n - 1.0)
    } else {
        needed(rows, m.titles, m.icon_w, m.gap, m.split)
    };
    if vertical && has_divider(rows.len(), m.split) {
        px += SECTION_W;
    }
    (px + DOCK_SLACK).ceil() as i32
}

/// Button sizes along the main axis. Open windows share the free space (up to
/// a limit) when every one of them has room for its title. When the titles do
/// not fit, every button is icon sized: a button is never left half wide, so a
/// running app and a pinned app look alike. When even icon-only buttons do not
/// fit, the last rows move behind the chevron.
fn row_layout(rows: &[Row], available: f32, vertical: bool, m: Metrics) -> RowLayout {
    if rows.is_empty() {
        return RowLayout {
            widths: Vec::new(),
            visible: 0,
            more: false,
        };
    }
    if vertical {
        let n = rows.len();
        let total = VERTICAL_W * n as f32
            + m.gap * (n - 1) as f32
            + if has_divider(n, m.split) {
                SECTION_W
            } else {
                0.0
            };
        if total <= available {
            return RowLayout {
                widths: rows.iter().map(|_| VERTICAL_W).collect(),
                visible: n,
                more: false,
            };
        }
        // A side bar has a chevron too, at its end, so the rest of the
        // buttons stay within reach.
        let mut fit = 0;
        for k in 1..=n {
            let extra = if m.split.is_some_and(|s| s < k) {
                SECTION_W
            } else {
                0.0
            };
            let used = VERTICAL_W * k as f32 + m.gap * k as f32 + MORE_W + extra;
            if used > available {
                break;
            }
            fit = k;
        }
        return RowLayout {
            widths: rows.iter().take(fit).map(|_| VERTICAL_W).collect(),
            visible: fit,
            more: true,
        };
    }

    let n = rows.len();
    let least = needed(rows, false, m.icon_w, m.gap, m.split);
    let titles = needed(rows, true, m.icon_w, m.gap, m.split);
    // A thin bar shows icons only, so it asks for no title room.
    if m.titles && available >= titles && titles > least {
        let running = rows.iter().filter(|r| r.hwnd.is_some()).count() as f32;
        let icons = n as f32 - running;
        let gaps = m.gap * (n - 1) as f32
            + if has_divider(n, m.split) {
                SECTION_W
            } else {
                0.0
            };
        let each = ((available - icons * m.icon_w - gaps) / running).clamp(MIN_W, MAX_W);
        return RowLayout {
            widths: rows
                .iter()
                .map(|r| if r.hwnd.is_some() { each } else { m.icon_w })
                .collect(),
            visible: n,
            more: false,
        };
    }
    if available >= least {
        return RowLayout {
            widths: rows.iter().map(|_| m.icon_w).collect(),
            visible: n,
            more: false,
        };
    }

    // Not even icon-only buttons fit. Keep as many as fit beside the chevron.
    let mut fit = 0;
    for k in 1..=n {
        let extra = if m.split.is_some_and(|s| s < k) {
            SECTION_W
        } else {
            0.0
        };
        let used = m.icon_w * k as f32 + m.gap * k as f32 + MORE_W + extra;
        if used > available {
            break;
        }
        fit = k;
    }
    RowLayout {
        widths: rows.iter().take(fit).map(|_| m.icon_w).collect(),
        visible: fit,
        more: true,
    }
}

fn row_offsets(widths: &[f32], gap: f32, split: Option<usize>) -> Vec<f32> {
    let mut out = Vec::with_capacity(widths.len());
    let mut x = 0.0;
    for (i, w) in widths.iter().enumerate() {
        if split == Some(i) && i > 0 {
            x += SECTION_W;
        }
        out.push(x);
        x += w + gap;
    }
    out
}

/// Which shown button sits at `local` (logical pixels from the module's
/// start). The Quick Launch divider belongs to no button.
fn index_at(
    offsets: &[f32],
    widths: &[f32],
    local: f32,
    gap: f32,
    split: Option<usize>,
) -> Option<usize> {
    for (i, (off, w)) in offsets.iter().zip(widths).enumerate() {
        if split == Some(i) && local < *off {
            return None;
        }
        if local < off + w + gap / 2.0 {
            return Some(i);
        }
    }
    // Past the last button is empty bar: no button there.
    None
}

// ------------------------------------------------------------ layout -------

/// Where every button goes: the shown ones on the bar, the rest behind the
/// chevron, and the Quick Launch divider when there is one.
struct Layout {
    widths: Vec<f32>,
    offsets: Vec<f32>,
    shown: Vec<usize>,
    hidden: Vec<usize>,
    hidden_pins: Vec<usize>,
    more: bool,
    quick_more: bool,
    quick_more_x: f32,
    section_x: f32,
    show_section: bool,
}

/// Lay the rows out. With a saved Quick Launch width the pins fill that much
/// room and the open windows get the rest; pins that do not fit join the
/// overflow list with the windows that do not fit.
fn layout_rows(rows: &[Row], available: f32, vertical: bool, m: Metrics, ql_width: f32) -> Layout {
    let n = rows.len();
    let split = m.split;
    if let Some(pins) = split {
        if ql_width > 0.0 && pins > 0 && pins < n {
            return layout_fixed(rows, pins, available, vertical, m, ql_width);
        }
    }
    let RowLayout {
        widths,
        visible,
        more,
    } = row_layout(rows, available, vertical, m);
    let offsets = row_offsets(&widths, m.gap, split);
    let shown: Vec<usize> = (0..visible).collect();
    let hidden: Vec<usize> = (visible..n).collect();
    // The divider shows when both sections have a button on the bar.
    let (section_x, show_section) = match split {
        Some(s) if s > 0 && s < visible && s < n => {
            let end = offsets[s - 1] + widths[s - 1];
            ((end + offsets[s]) / 2.0, true)
        }
        _ => (0.0, false),
    };
    Layout {
        widths,
        offsets,
        shown,
        hidden,
        hidden_pins: Vec::new(),
        more,
        quick_more: false,
        quick_more_x: 0.0,
        section_x,
        show_section,
    }
}

/// The shortest and longest the Quick Launch section may be, logical pixels.
fn quick_width_bounds(available: f32, vertical: bool, m: Metrics) -> (f32, f32) {
    let icon = if vertical { VERTICAL_W } else { m.icon_w };
    // At least one pin, its Quick Launch chevron, and the divider.
    let min = icon + m.gap + MORE_W + SECTION_W;
    // Leave room at the end of the bar for the running chevron.
    let max = (available - SECTION_W - MORE_W).max(min);
    (min, max)
}

/// How many pins fit in `budget` logical pixels, each with the gap after it.
fn pin_fit_count(pins: usize, budget: f32, pin_w: f32, pin_gap: f32) -> usize {
    let mut fit = 0;
    while fit < pins {
        let end = pin_w * (fit + 1) as f32 + pin_gap * fit as f32;
        if end > budget + 0.01 {
            break;
        }
        fit += 1;
    }
    fit
}

fn layout_fixed(
    rows: &[Row],
    pins: usize,
    available: f32,
    vertical: bool,
    m: Metrics,
    ql_width: f32,
) -> Layout {
    let (min, max) = quick_width_bounds(available, vertical, m);
    let w = ql_width.clamp(min, max);
    let (pin_w, pin_gap) = if vertical {
        (VERTICAL_W, m.gap)
    } else {
        (m.icon_w, m.gap)
    };
    // The pins sit before the divider. When they do not all fit, the last
    // place before the divider is their own chevron, and the extra pins live
    // in a list of their own.
    let full_budget = (w - SECTION_W).max(0.0);
    let (fit_pins, quick_more) = if pin_fit_count(pins, full_budget, pin_w, pin_gap) == pins {
        (pins, false)
    } else {
        let budget = (full_budget - MORE_W - pin_gap).max(0.0);
        (pin_fit_count(pins, budget, pin_w, pin_gap), true)
    };
    // The open windows get what is left of the bar.
    let run_avail = (available - w).max(0.0);
    let run_rows = &rows[pins..];
    let run = row_layout(run_rows, run_avail, vertical, Metrics { split: None, ..m });
    let mut shown: Vec<usize> = (0..fit_pins).collect();
    shown.extend(pins..pins + run.visible);
    let hidden: Vec<usize> = (pins + run.visible..rows.len()).collect();
    let hidden_pins: Vec<usize> = (fit_pins..pins).collect();

    let mut widths = Vec::with_capacity(shown.len());
    let mut offsets = Vec::with_capacity(shown.len());
    for i in 0..fit_pins {
        offsets.push(i as f32 * (pin_w + pin_gap));
        widths.push(pin_w);
    }
    let run_offsets = row_offsets(&run.widths, m.gap, None);
    for (j, rw) in run.widths.iter().enumerate() {
        offsets.push(w + run_offsets[j]);
        widths.push(*rw);
    }
    let more = !hidden.is_empty();
    Layout {
        widths,
        offsets,
        shown,
        hidden,
        hidden_pins,
        more,
        quick_more,
        quick_more_x: w - SECTION_W - MORE_W,
        section_x: w - SECTION_W / 2.0,
        show_section: fit_pins > 0,
    }
}

/// Row index of the button that sits at `index` among the shown buttons.
fn row_at(st: &State, index: usize) -> Option<usize> {
    st.shown.get(index).copied()
}

/// Position of the first shown open window, when the sections are split.
fn split_shown(st: &State) -> Option<usize> {
    let s = st.split?;
    let pos = st.shown.iter().position(|r| *r >= s)?;
    (pos > 0).then_some(pos)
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
        eprintln!("could not save the task order: {e}");
        refresh(state, ui);
        return;
    }
    refresh(state, ui);
    // Do not wait for the config watcher: every task list must show the new
    // order now, not only the one that was dragged. The comment in menu.rs says
    // the same for the pins.
    crate::request_reload();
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
    match hwnd {
        Some(h) => activate_window(HWND(h as *mut c_void)),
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
        menu_path(&st, index).map(|(t, p, h)| (t, p, h, st.cfg.clone()))
    };
    let Some((title, path, hwnd, cfg)) = data else {
        return;
    };
    let target = match hwnd {
        Some(h) => crate::menu::Target::window(title, path, h),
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
}
