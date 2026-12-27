//! System tray: the icons that programs put next to the clock.
//!
//! Windows programs hand their icons to whatever window answers to the class
//! `Shell_TrayWnd` (via `Shell_NotifyIcon` and a `WM_COPYDATA` message). So this
//! module makes such a window of its own, keeps the icons it receives, and hands
//! every message on to Explorer's real tray. Both trays then work: ours draws
//! the icons, Explorer's keeps its own copy for the day the native taskbar comes
//! back.
//!
//! Notes:
//! * Our window must be found before Explorer's, so it stays on top.
//! * Programs register their icons when they start. To get the ones already
//!   running, `start` broadcasts `TaskbarCreated`, the message Explorer itself
//!   sends when it restarts, and every program answers it by registering again.
//! * Clicks are sent to the program that owns the icon, exactly as the real tray
//!   does, so its own menu appears.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Once;

use slint::{ComponentHandle, Image, ModelRc, VecModel};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::*;

use super::{icons, Module};
use crate::config::IconLook;
use crate::layout::Size;
use crate::ui::{PanelWindow, TrayItem, TrayState};

/// Same value as `NOTIFYICONDATAW`; the windows crate does not export these.
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIM_SETVERSION: u32 = 4;
/// Not exported by the modules we import; a stray `WM_COPYDATA` arm would match
/// everything if this were only a name.
const WM_COPYDATA_MSG: u32 = 0x004A;
/// "The icon was selected": programs on version 3 and later expect this after a
/// left click as well as the mouse message.
const NIN_SELECT: u32 = 0x0400;

/// Logical size of one icon button in the bar.
const CELL: i32 = 26;
/// Logical size of the icon picture inside it.
const ICON: i32 = 16;
/// Logical gap between two icon buttons (same number as in panel.slint).
const GAP: i32 = 2;
/// Logical room at the start of the tray for the chevron that opens the hidden
/// icons (same number as `lead` in panel.slint). One icon cell wide, so it sits
/// level with the icons.
const MORE: i32 = 26;

/// One tray icon as it arrived in a notification.
#[derive(Debug)]
struct Notice {
    code: u32,
    hwnd: isize,
    id: u32,
    callback: u32,
    icon: isize,
    tip: String,
    /// Protocol version the program asked for with `NIM_SETVERSION`.
    version: u32,
}

/// Where the fields sit in `NOTIFYICONDATAW`. A 32-bit program sends the same
/// message with 4-byte fields, so both layouts are known.
struct Layout {
    hwnd: usize,
    /// Size of a pointer field in this layout.
    width: usize,
    id: usize,
    call: usize,
    icon: usize,
    tip: usize,
    /// The field that carries the protocol version in `NIM_SETVERSION`.
    version: usize,
}

const LAYOUT_64: Layout = Layout {
    hwnd: 8,
    width: 8,
    id: 16,
    call: 24,
    icon: 32,
    tip: 40,
    version: 816,
};

const LAYOUT_32: Layout = Layout {
    hwnd: 4,
    width: 4,
    id: 8,
    call: 16,
    icon: 20,
    tip: 24,
    version: 800,
};

/// Read a notification out of the bytes we were handed.
///
/// A 32-bit program sends the same message with 32-bit fields, so the bytes
/// alone do not say which layout they use. The window field decides it: only
/// one of the two layouts holds a real window.
fn parse(code: u32, bytes: &[u8]) -> Option<Notice> {
    if bytes.len() < 24 {
        return None;
    }
    let pointer = |at: usize, width: usize| -> isize {
        if width == 4 {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]) as isize
        } else {
            let mut b = [0u8; 8];
            b.copy_from_slice(&bytes[at..at + 8]);
            i64::from_le_bytes(b) as isize
        }
    };
    let word = |at: usize| -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    };

    // Find the struct: its first field is its own size, which is 956 bytes for
    // a 32-bit program and 976 for a 64-bit one. The payload does not always
    // start with it (32-bit programs get an 8-byte prefix), so every start is
    // tried. A start counts only if its window field is a real window.
    let expected = |layout: &Layout| if layout.width == 4 { 956 } else { 976 };
    let mut found: Option<(usize, &Layout)> = None;
    for base in [0usize, 4, 8, 12, 16, 20] {
        for candidate in [&LAYOUT_64, &LAYOUT_32] {
            if bytes.len() < base + candidate.icon + candidate.width {
                continue;
            }
            if word(base) != expected(candidate) {
                continue;
            }
            let hwnd = pointer(base + candidate.hwnd, candidate.width);
            // A delete may arrive after its window is gone.
            let live = hwnd != 0 && unsafe { IsWindow(HWND(hwnd as *mut _)) }.as_bool();
            if live || code == NIM_DELETE {
                found = Some((base, candidate));
                break;
            }
        }
        if found.is_some() {
            break;
        }
    }
    // Anything else that reaches this class is not a tray icon; the bar must
    // not invent one for it.
    let (start, at) = found?;

    let word = |at: usize| -> u32 {
        u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    };
    // Shorter structs (older versions) simply have no tip.
    let tip_at = start + at.tip;
    let tip = if bytes.len() >= tip_at + 256 {
        let units: Vec<u16> = bytes[tip_at..tip_at + 256]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .take_while(|u| *u != 0)
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::new()
    };
    Some(Notice {
        code,
        hwnd: pointer(start + at.hwnd, at.width),
        id: word(start + at.id),
        callback: word(start + at.call),
        icon: if bytes.len() >= start + at.icon + at.width {
            pointer(start + at.icon, at.width)
        } else {
            0
        },
        version: if bytes.len() >= start + at.version + 4 {
            word(start + at.version)
        } else {
            0
        },
        tip,
    })
}

thread_local! {
    /// Notifications from the tray window, picked up by `poll`.
    static INBOX: RefCell<Vec<Notice>> = const { RefCell::new(Vec::new()) };
    /// The tray's icon lists, so the settings window can show them.
    static LIVE: RefCell<Option<Rc<RefCell<State>>>> = const { RefCell::new(None) };
}

/// The icons the tray holds now, for the settings window: the name to show,
/// the key the config file saves, and whether the icon is in the hidden list.
pub fn icons_for_settings() -> Vec<(String, String, bool)> {
    let Some(state) = LIVE.with(|live| live.borrow().as_ref().cloned()) else {
        return Vec::new();
    };
    let st = state.borrow();
    let label = |icon: &Icon| -> String {
        let tip = icon.tip.trim();
        if !tip.is_empty() {
            return tip.to_string();
        }
        icon.key
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(&icon.key)
            .to_string()
    };
    st.icons
        .iter()
        .filter(|icon| !icon.update)
        .map(|icon| (label(icon), icon.key.clone(), false))
        .chain(
            st.hidden
                .iter()
                .map(|icon| (label(icon), icon.key.clone(), true)),
        )
        .collect()
}

/// Put our tray window back in front of Explorer's.
fn raise(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let _ = SetWindowPos(
            HWND(hwnd as *mut _),
            HWND_TOPMOST,
            -32000,
            -32000,
            1,
            1,
            SWP_NOACTIVATE | SWP_NOSENDCHANGING,
        );
    }
}

/// Is `hwnd` one of our own windows?
fn is_ours(hwnd: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid == unsafe { windows::Win32::System::Threading::GetCurrentProcessId() }
}

unsafe extern "system" fn find_real_tray(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let mut buf = [0u16; 64];
    let n = GetClassNameW(hwnd, &mut buf);
    if n > 0 && String::from_utf16_lossy(&buf[..n as usize]) == "Shell_TrayWnd" && !is_ours(hwnd) {
        *(lparam.0 as *mut isize) = hwnd.0 as isize;
        return FALSE; // found Explorer's
    }
    TRUE
}

/// One message on its way to Explorer.
struct Passed {
    code: u32,
    bytes: Vec<u8>,
}

static PASS_ON: std::sync::OnceLock<std::sync::mpsc::Sender<Passed>> = std::sync::OnceLock::new();

/// Hand a message to Explorer's tray on another thread.
///
/// This must not happen on our own thread: `SendMessage` waits for Explorer, and
/// Explorer is the desktop. While the bar waited, the whole desktop stuttered and
/// every program that was registering an icon waited behind it.
fn forward_later(code: u32, bytes: &[u8]) {
    let sender = PASS_ON.get_or_init(|| {
        let (sender, jobs) = std::sync::mpsc::channel::<Passed>();
        std::thread::spawn(move || {
            while let Ok(job) = jobs.recv() {
                let real = real_tray();
                if real.0.is_null() {
                    continue;
                }
                let mut cds = COPYDATASTRUCT {
                    dwData: job.code as usize,
                    cbData: job.bytes.len() as u32,
                    lpData: job.bytes.as_ptr() as *mut _,
                };
                unsafe {
                    SendMessageW(
                        real,
                        WM_COPYDATA_MSG,
                        WPARAM(0),
                        LPARAM(&mut cds as *mut COPYDATASTRUCT as isize),
                    );
                }
            }
        });
        sender
    });
    let _ = sender.send(Passed {
        code,
        bytes: bytes.to_vec(),
    });
}

/// Explorer's tray window, which keeps its own copy of every icon.
fn real_tray() -> HWND {
    let mut found: isize = 0;
    unsafe {
        let _ = EnumWindows(
            Some(find_real_tray),
            LPARAM(&mut found as *mut isize as isize),
        );
    }
    HWND(found as *mut _)
}

unsafe extern "system" fn tray_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_COPYDATA_MSG && lparam.0 != 0 {
        let cds = &*(lparam.0 as *const COPYDATASTRUCT);
        if !cds.lpData.is_null() && cds.cbData >= 40 {
            let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
            let code = cds.dwData as u32;
            // Other programs send their own messages to a window of this class
            // (Windhawk does). They are passed to Explorer and ignored here.
            if let Some(notice) = parse(code, bytes) {
                INBOX.with(|inbox| {
                    if let Ok(mut inbox) = inbox.try_borrow_mut() {
                        inbox.push(notice);
                    }
                });
                crate::host::request_pump();
            }
            forward_later(code, bytes);
        }
        return LRESULT(1);
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

static REGISTER: Once = Once::new();

thread_local! {
    /// The program's one tray window. Icons are registered with a window, so
    /// this one lives as long as the program: a new window would not get the
    /// icons that programs already registered.
    static WINDOW: RefCell<Option<TrayWindow>> = const { RefCell::new(None) };
}

/// Our own `Shell_TrayWnd` window. Dropping it removes it again.
struct TrayWindow(HWND);

impl TrayWindow {
    /// The window, made the first time it is needed.
    fn get() -> Option<HWND> {
        WINDOW.with(|w| {
            if let Some(t) = w.borrow().as_ref() {
                return Some(t.0);
            }
            let made = TrayWindow::create()?;
            let hwnd = made.0;
            *w.borrow_mut() = Some(made);
            Some(hwnd)
        })
    }

    fn create() -> Option<TrayWindow> {
        unsafe {
            REGISTER.call_once(|| {
                let hinstance = match GetModuleHandleW(None) {
                    Ok(h) => h,
                    Err(_) => return,
                };
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(tray_proc),
                    hInstance: hinstance.into(),
                    lpszClassName: w!("Shell_TrayWnd"),
                    ..Default::default()
                };
                // Already registered by a previous module instance: that is fine.
                let _ = RegisterClassExW(&wc);
            });

            let hinstance = GetModuleHandleW(None).ok()?;
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                w!("Shell_TrayWnd"),
                w!("Desktailor Panel tray"),
                WS_POPUP,
                -32000,
                -32000,
                1,
                1,
                None,
                None,
                hinstance,
                None,
            )
            .ok()?;
            // Stay above Explorer's tray: the shell looks for the first window
            // of this class, so ours must come first.
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                -32000,
                -32000,
                1,
                1,
                SWP_NOACTIVATE | SWP_NOSENDCHANGING,
            );
            Some(TrayWindow(hwnd))
        }
    }
}

impl Drop for TrayWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

/// Send `TaskbarCreated` to one top-level window. Our own windows are skipped.
unsafe extern "system" fn send_taskbar_created(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if is_ours(hwnd) {
        return TRUE;
    }
    let msg = *(lparam.0 as *const u32);
    let _ = SendMessageTimeoutW(hwnd, msg, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 500, None);
    TRUE
}

/// Ask every running program to register its tray icon again.
///
/// Sent, not posted: a program only re-registers while it handles the message,
/// and programs that answer late would otherwise find Explorer's tray instead of
/// ours. Each top-level window is asked in turn: a broadcast stops at the first
/// window that does not answer, so programs after it never hear the message.
/// Sending waits for every window in turn, so it runs on its own thread: the
/// bar must never wait there.
fn ask_programs_to_register() {
    std::thread::spawn(|| unsafe {
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        if msg == 0 {
            return;
        }
        let _ = EnumWindows(
            Some(send_taskbar_created),
            LPARAM(&msg as *const u32 as isize),
        );
        crate::host::request_pump();
    });
}

/// Key of the tray icon the bar adds while Windows Update waits for a restart.
const UPDATE_KEY: &str = "__windows_update__";
/// How often to ask Windows Update whether a restart is waiting.
const UPDATE_CHECK: std::time::Duration = std::time::Duration::from_secs(30);

/// One icon in our list.
struct Icon {
    hwnd: isize,
    id: u32,
    callback: u32,
    /// 4 when the program asked for the newer click format.
    version: u32,
    /// The icon handle we last drew, to skip work on updates that keep it.
    handle: isize,
    tip: String,
    /// Name the icon is known by when the order is saved: its program file.
    key: String,
    /// One of the shell's own icons (network, volume, Bluetooth...). These stay
    /// together at the right end and do not move.
    system: bool,
    /// The bar's own icon for a pending Windows Update restart.
    update: bool,
    image: Option<Image>,
}

/// A button that went down and has not come up yet.
#[derive(Clone, Copy)]
struct Press {
    index: usize,
    x: i32,
    y: i32,
}

#[derive(Default)]
struct State {
    icons: Vec<Icon>,
    /// What the bar shows, to skip no-op updates. The tip is not in here: a
    /// tip that changes must not rebuild the buttons, or a click in progress
    /// would be lost.
    shown: Vec<(isize, u32)>,
    /// Saved icon order, from the config.
    order: Vec<String>,
    /// Icons taken off the bar; the popup shows these.
    hidden: Vec<Icon>,
    /// Keys of the hidden icons, from the config.
    hidden_keys: Vec<String>,
    /// What the popup shows, to skip no-op updates.
    hidden_shown: Vec<(isize, u32)>,
    /// The model is out of date, but a button is down: push it when it is up.
    items_dirty: bool,
    /// Where the pointer is now, in device pixels of the bar.
    pointer: (i32, i32),
    /// Where the host put this module, in device pixels.
    slot_offset: i32,
    slot_length: i32,
    /// An icon is being dragged over the chevron.
    over_more: bool,
    /// The chevron is showing: something is hidden, or an icon is dragged.
    show_more: bool,
    /// The button that went down and has not come up.
    press: Option<Press>,
    /// The icon whose button came up last, for the click that follows.
    last: Option<usize>,
    /// The icon the pointer is dragging, if any.
    drag: Option<usize>,
    /// True right after a drag, so its release is not a click.
    suppress_click: bool,
}

/// The name an icon keeps in the saved order (its program file, or its tip when
/// no program file can be read), and whether it is one of the shell's own icons.
///
/// Network, volume, Bluetooth and "safely remove" all come from Explorer, and
/// their order is the shell's, not ours. They stay together at the right end.
fn icon_key(hwnd: isize, tip: &str) -> (String, bool) {
    if let Some(path) = icons::program_path(HWND(hwnd as *mut _)) {
        let name = path.rsplit(['\\', '/']).next().unwrap_or(&path);
        let system = name.eq_ignore_ascii_case("explorer.exe");
        return (path, system);
    }
    if !tip.is_empty() {
        return (tip.to_string(), false);
    }
    (format!("{hwnd:x}"), false)
}

/// Put the icons in the saved order, with the shell's own icons last. Icons that
/// are not in the saved order keep their place before them.
fn apply_order(icons: &mut [Icon], order: &[String]) {
    let rank = |icon: &Icon| -> (bool, usize) {
        if icon.system {
            (true, 0)
        } else {
            (
                false,
                order
                    .iter()
                    .position(|o| *o == icon.key)
                    .unwrap_or(usize::MAX),
            )
        }
    };
    icons.sort_by_key(rank);
}

/// Where the row of icons starts, and how big one cell is, in device pixels.
/// The chevron keeps the first `MORE` logical pixels of the slot, so the icons
/// are centred in what is left.
fn layout(offset: i32, length: i32, dpi: i32, count: usize) -> (f32, f32, f32) {
    let scale = dpi as f32 / 96.0;
    let cell = CELL as f32 * scale;
    let gap = GAP as f32 * scale;
    let lead = MORE as f32 * scale;
    let total = count as f32 * cell + (count as f32 - 1.0).max(0.0) * gap;
    (
        offset as f32 + lead + ((length as f32 - lead) - total) / 2.0,
        cell,
        gap,
    )
}

/// The icon list and the hidden list together, in either.
fn find_mut(st: &mut State, hwnd: isize, id: u32) -> Option<&mut Icon> {
    if let Some(at) = st.icons.iter().position(|i| i.hwnd == hwnd && i.id == id) {
        return Some(&mut st.icons[at]);
    }
    let at = st
        .hidden
        .iter()
        .position(|i| i.hwnd == hwnd && i.id == id)?;
    Some(&mut st.hidden[at])
}

/// Take an icon off the bar and into the hidden list.
fn hide_icon(st: &mut State, index: usize) -> bool {
    if index >= st.icons.len() {
        return false;
    }
    let icon = st.icons.remove(index);
    if !st.hidden_keys.contains(&icon.key) {
        st.hidden_keys.push(icon.key.clone());
    }
    st.hidden.push(icon);
    true
}

/// Put a hidden icon back on the bar, before the shell's own icons. Answers
/// with its new place.
fn show_icon(st: &mut State, index: usize) -> Option<usize> {
    if index >= st.hidden.len() {
        return None;
    }
    let icon = st.hidden.remove(index);
    st.hidden_keys.retain(|key| *key != icon.key);
    let at = st
        .icons
        .iter()
        .position(|i| i.system)
        .unwrap_or(st.icons.len());
    st.icons.insert(at, icon);
    Some(at)
}

/// Is the left mouse button down right now?
fn left_down() -> bool {
    (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0
}

/// Follow the config: an icon whose key is in `hidden` belongs in the hidden
/// list, and one that is not belongs on the bar.
fn reconcile(st: &mut State) {
    let hidden = st.hidden_keys.clone();
    let mut at = 0;
    while at < st.icons.len() {
        if hidden.contains(&st.icons[at].key) {
            let icon = st.icons.remove(at);
            st.hidden.push(icon);
        } else {
            at += 1;
        }
    }
    let mut at = 0;
    while at < st.hidden.len() {
        if !hidden.contains(&st.hidden[at].key) {
            let icon = st.hidden.remove(at);
            st.icons.push(icon);
        } else {
            at += 1;
        }
    }
}

/// Take the order the bar shows as the order to keep. Without this the next
/// poll would put the icons back where they were before the drag, and only the
/// reload of the config would move them again.
fn remember_order(st: &mut State) {
    st.order = st
        .icons
        .iter()
        .filter(|i| !i.system)
        .map(|i| i.key.clone())
        .collect();
}

/// Write the two lists that belong to the user: the visible order and the hidden
/// keys. The shell's own icons are not saved: their place is fixed.
fn save_state(st: &State) {
    let path = crate::config::config_path();
    let order: Vec<String> = st
        .icons
        .iter()
        .filter(|i| !i.system)
        .map(|i| i.key.clone())
        .collect();
    let hidden = st.hidden_keys.clone();
    // Both lists in one write. Two writes would let the config watcher reload
    // the file between them, and that reload would put a hidden icon back on
    // the bar before its key was saved. The tray is one, so the lists are
    // shared: they follow it to another bar.
    if let Err(e) =
        crate::config::set_shared_lists(&path, "tray", &[("order", order), ("hidden", hidden)])
    {
        crate::warn!("could not save the tray icons: {e}");
    }
}

fn items_of(icons: &[Icon]) -> Vec<TrayItem> {
    icons
        .iter()
        .map(|icon| TrayItem {
            icon: icon.image.clone().unwrap_or_default(),
            tip: icon.tip.clone().into(),
        })
        .collect()
}

fn hidden_items(st: &State) -> Vec<TrayItem> {
    st.hidden
        .iter()
        .map(|icon| TrayItem {
            icon: icon.image.clone().unwrap_or_default(),
            tip: icon.tip.clone().into(),
        })
        .collect()
}

/// The icon at `along` device pixels, if any.
fn icon_at(start: f32, cell: f32, gap: f32, count: usize, along: f32) -> Option<usize> {
    for i in 0..count {
        let left = start + i as f32 * (cell + gap);
        if along >= left && along < left + cell {
            return Some(i);
        }
    }
    None
}

pub struct TrayModule {
    state: Rc<RefCell<State>>,
    /// Icon size in device pixels.
    px: i32,
    /// Keeps our tray window ahead of Explorer's, so new icons reach us.
    raise: slint::Timer,
    /// One more request for icons, after Explorer has settled.
    again: slint::Timer,
    /// A last request, for the programs that answer late.
    late: slint::Timer,
    /// When Windows Update was last asked about a waiting restart, and whether
    /// one was waiting then.
    update_checked: Option<std::time::Instant>,
    update_on: bool,
    hwnd: Rc<std::cell::Cell<isize>>,
    /// Where the host put this module, in device pixels along the bar.
    slot_offset: i32,
    slot_length: i32,
    vertical: bool,
    dpi: i32,
    /// The look the tray icons are drawn in now.
    look: IconLook,
    /// Redraw jobs the icon worker still holds, by number: the icon each one
    /// belongs to.
    pending: HashMap<u64, (isize, u32)>,
    /// The number of the next redraw job.
    redraw_seq: u64,
    /// The bar's UI, for the chevron's drop highlight. Set in `start`.
    ui: Option<slint::Weak<PanelWindow>>,
}

impl TrayModule {
    pub fn new() -> Self {
        // Only one tray module is allowed, so a new one takes over the icons
        // the bar had before (another bar, or a bar that was made again). Its
        // window may be gone, but the icons are still ours to draw and click.
        let state = LIVE
            .with(|live| live.borrow().clone())
            .unwrap_or_else(|| Rc::new(RefCell::new(State::default())));
        {
            let mut st = state.borrow_mut();
            st.drag = None;
            st.press = None;
            st.suppress_click = false;
            st.over_more = false;
            // The new bar's window shows nothing yet. Forget what the old one
            // showed, or `poll` would see no change and never fill it: the
            // icons and the chevron stayed off the new bar.
            st.shown.clear();
            st.hidden_shown.clear();
            st.show_more = false;
            st.items_dirty = true;
        }
        LIVE.with(|live| *live.borrow_mut() = Some(state.clone()));
        TrayModule {
            state,
            px: ICON,
            raise: slint::Timer::default(),
            again: slint::Timer::default(),
            late: slint::Timer::default(),
            update_checked: None,
            update_on: false,
            hwnd: Rc::new(std::cell::Cell::new(0)),
            slot_offset: 0,
            slot_length: 0,
            vertical: false,
            dpi: 96,
            look: IconLook::Color,
            pending: HashMap::new(),
            redraw_seq: 0,
            ui: None,
        }
    }

    /// Mark the chevron as the place an icon would drop into.
    fn set_over(&self, over: bool) {
        if let Some(ui) = self.ui.as_ref().and_then(|weak| weak.upgrade()) {
            ui.global::<TrayState>().set_over_more(over);
        }
    }
}

/// Send a click to the program that owns an icon. The program shows its own
/// window or menu, exactly as it does from the real tray.
/// Send one event to the program that owns an icon. `extras` adds the
/// "selected" or "menu" event that version 3 and later also expect.
fn send_event(state: &Rc<RefCell<State>>, index: usize, event: u32, extras: bool) {
    let data = {
        let st = state.borrow();
        st.icons
            .get(index)
            .map(|icon| (icon.hwnd, icon.id, icon.callback, icon.version))
    };
    if let Some((hwnd, id, callback, version)) = data {
        send(hwnd, id, callback, version, event, extras);
    }
}

/// One event to a program, from the fields of its icon. The hidden icons use
/// this too, so their clicks work from the popup.
fn send(hwnd: isize, id: u32, callback: u32, version: u32, event: u32, extras: bool) {
    if hwnd == 0 || callback == 0 {
        return;
    }
    let target = HWND(hwnd as *mut _);
    unsafe {
        // Let the program bring itself to the front. Without this a program that
        // shows a menu can be refused the foreground, so nothing appears.
        let mut pid = 0u32;
        GetWindowThreadProcessId(target, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let _ = SetForegroundWindow(target);

        let mut point = POINT::default();
        let _ = GetCursorPos(&mut point);
        let where_is = (point.x as u16 as usize) | ((point.y as u16 as usize) << 16);
        // Sent, not posted: a few programs drop a posted click.
        let send = |event: u32| {
            if version >= 4 {
                // Newer protocol: the event is the low half of the second value
                // and the icon id the high half; the first value holds the
                // pointer position.
                let packed = (event & 0xFFFF) | ((id & 0xFFFF) << 16);
                let _ =
                    SendNotifyMessageW(target, callback, WPARAM(where_is), LPARAM(packed as isize));
            } else {
                let _ = SendNotifyMessageW(
                    target,
                    callback,
                    WPARAM(id as usize),
                    LPARAM(event as isize),
                );
            }
        };
        send(event);
        // Version 3 and later also expect a "selected" or "menu" event.
        if version >= 3 && extras {
            match event {
                WM_RBUTTONUP => send(WM_CONTEXTMENU),
                WM_LBUTTONUP => send(NIN_SELECT),
                _ => {}
            }
        }
    }
}

/// The event that matches a real mouse button and state.
fn mouse_event(right: bool, pressed: bool) -> u32 {
    match (right, pressed) {
        (true, true) => WM_RBUTTONDOWN,
        (true, false) => WM_RBUTTONUP,
        (false, true) => WM_LBUTTONDOWN,
        (false, false) => WM_LBUTTONUP,
    }
}

/// True when the icon at `index` is the bar's own Windows Update icon.
fn is_update(state: &Rc<RefCell<State>>, index: usize) -> bool {
    state.borrow().icons.get(index).is_some_and(|i| i.update)
}

/// Open the Windows Update page of Settings.
fn open_update_settings() {
    let page = HSTRING::from("ms-settings:windowsupdate");
    unsafe {
        ShellExecuteW(None, w!("open"), &page, None, None, SW_SHOWNORMAL);
    }
}

/// The icon a finished click belongs to, unless the press became a drag.
fn take_click(state: &Rc<RefCell<State>>) -> Option<usize> {
    let mut st = state.borrow_mut();
    if st.drag.is_some() || std::mem::take(&mut st.suppress_click) {
        return None;
    }
    // Read, not taken: a double click asks for it twice.
    st.last
}

impl Module for TrayModule {
    fn kind(&self) -> &'static str {
        "tray"
    }

    fn configure(&mut self, cfg: &crate::config::BarCfg) {
        self.vertical = !cfg.panel.edge.is_horizontal();
        let mut st = self.state.borrow_mut();
        st.order = cfg.tray.order.clone();
        st.hidden_keys = cfg.tray.hidden.clone();
        reconcile(&mut st);
        // The icon style belongs to the program: a change draws every tray
        // icon again from the handle the program gave us. Single color takes
        // the text color of the bar, and two color takes its text and
        // background colors. The worker draws them, so the bar and the mouse
        // do not stop while a new style is drawn.
        let look = crate::current_config()
            .icons
            .look_for_tray(&cfg.panel.text_color, &cfg.panel.background);
        if self.look != look {
            self.look = look;
            for icon in st.icons.iter().chain(st.hidden.iter()) {
                let key = self.redraw_seq;
                self.redraw_seq += 1;
                self.pending.insert(key, (icon.hwnd, icon.id));
                icons::tray_redraw_async(
                    key,
                    icon.handle,
                    HWND(icon.hwnd as *mut _),
                    self.px,
                    icon.update,
                );
            }
        }
        // A drag in progress owns the order until it is let go. Re-sorting now
        // would leave the drag holding a different icon.
        if st.drag.is_none() {
            let order = std::mem::take(&mut st.order);
            apply_order(&mut st.icons, &order);
            st.order = order;
        }
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        if self.slot_offset != offset || self.slot_length != length {
            self.slot_offset = offset;
            self.slot_length = length;
            self.state.borrow_mut().slot_offset = offset;
            self.state.borrow_mut().slot_length = length;
            crate::host::request_pump();
        }
    }

    /// Drag an icon to a new place, or name the icon under the pointer.
    fn pointer(&mut self, x: i32, y: i32) {
        let mut st = match self.state.try_borrow_mut() {
            Ok(st) => st,
            Err(_) => return,
        };
        let along = if self.vertical { y } else { x } as f32;
        let lead = MORE as f32 * (self.dpi as f32 / 96.0);
        let (start, cell, gap) =
            layout(self.slot_offset, self.slot_length, self.dpi, st.icons.len());
        st.pointer = (x, y);

        // A drag that came out of the popup has no press of its own. When the
        // button is already up, the drag ended away from the bar.
        if st.drag.is_some() && st.press.is_none() && !left_down() {
            drop(st);
            self.released();
            return;
        }

        // A press that moves away from its icon becomes a drag.
        if st.drag.is_none() {
            if let Some(press) = st.press {
                // The press was recorded in screen pixels, so the move is read
                // the same way. Comparing them with bar pixels made every small
                // move a drag, and a drag swallows the click.
                let mut now = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut now);
                }
                let dx = now.x - press.x;
                let dy = now.y - press.y;
                let limit = (6 * self.dpi / 96).max(4);
                if dx * dx + dy * dy > limit * limit && !st.icons.is_empty() {
                    let index = press.index.min(st.icons.len() - 1);
                    // The shell's own icons keep their places.
                    if !st.icons[index].system {
                        st.drag = Some(index);
                        // The chevron comes out now: a drag can end on it.
                        crate::host::request_pump();
                    }
                }
            }
        }

        if let Some(from) = st.drag {
            // Over the chevron the icon does not take a new place: it is the
            // drop place that hides it.
            let over = along < self.slot_offset as f32 + lead;
            let mark = over != st.over_more;
            st.over_more = over;
            if !over {
                // The icon follows the pointer: it takes the place it is over,
                // but not the places of the shell's own icons at the right end.
                let normal = st.icons.iter().filter(|i| !i.system).count();
                if let Some(to) = icon_at(start, cell, gap, st.icons.len(), along) {
                    let to = to.min(normal.saturating_sub(1));
                    if normal > 0 && to != from && from < normal {
                        let icon = st.icons.remove(from);
                        st.icons.insert(to, icon);
                        st.drag = Some(to);
                        crate::host::request_pump();
                    }
                }
            }
            drop(st);
            if mark {
                self.set_over(over);
            }
            crate::tooltip::hide();
            return;
        }

        // Only a pointer inside this module speaks for the tip. Other modules
        // must not take a tip away from the one that is under the pointer.
        if (along as i32) < self.slot_offset
            || (along as i32) >= self.slot_offset + self.slot_length
        {
            return;
        }
        let mut text = String::new();
        let mut item = crate::tooltip::Item::default();
        if let Some(i) = icon_at(start, cell, gap, st.icons.len(), along) {
            text = st.icons[i].tip.clone();
            // Along the bar this is x on a horizontal bar and y on a vertical
            // one. The other axis has no size: the tip is placed outside the bar.
            let at = (start + i as f32 * (cell + gap)) as i32;
            let (px, py) = if self.vertical { (0, at) } else { (at, 0) };
            let (sx, sy) = crate::host::to_screen(px, py);
            item = crate::tooltip::Item {
                x: sx,
                y: sy,
                width: cell as i32,
                height: cell as i32,
            };
        }
        drop(st);
        crate::tooltip::show(&text, item);
    }

    /// The button came up: end a drag, or keep the icon for its click.
    fn released(&mut self) {
        let mut st = self.state.borrow_mut();
        // The press is over, so a later pointer move cannot start a drag.
        if let Some(press) = st.press.take() {
            st.last = Some(press.index);
        }
        let was_over = std::mem::take(&mut st.over_more);
        let lead = MORE * self.dpi / 96;
        let along = if self.vertical {
            st.pointer.1
        } else {
            st.pointer.0
        };
        let dropped_on_more = along < self.slot_offset + lead;
        let Some(from) = st.drag.take() else {
            if was_over {
                drop(st);
                self.set_over(false);
            }
            return; // a plain click, not a move
        };
        st.suppress_click = true;

        // The chevron takes the icon off the bar.
        if dropped_on_more && hide_icon(&mut st, from) {
            remember_order(&mut st);
            save_state(&st);
            drop(st);
            self.set_over(false);
            crate::popup::hide_tray();
            crate::host::request_relayout();
            crate::host::request_pump();
            return;
        }

        remember_order(&mut st);
        save_state(&st);
        drop(st);
        if was_over {
            self.set_over(false);
        }
    }

    fn preferred_size(&self, dpi: i32) -> Option<Size> {
        // Room for the chevron, then one cell per icon and the gap between
        // them (see panel.slint).
        let n = self.state.borrow().icons.len() as i32;
        let width = MORE + if n == 0 { 0 } else { n * (CELL + GAP) + 2 };
        Some(Size::Fixed(width * dpi / 96))
    }

    fn start(&mut self, ui: &PanelWindow) {
        let dpi = unsafe { GetDpiForSystem() } as i32;
        self.dpi = dpi;
        self.ui = Some(ui.as_weak());
        self.px = (ICON * dpi / 96).clamp(ICON, 64);
        let Some(window) = TrayWindow::get() else {
            crate::warn!("tray: could not make the tray window");
            return;
        };
        self.hwnd.set(window.0 as isize);

        // Explorer raises its taskbar now and then. Staying topmost keeps the
        // shell's lookup ("first window of this class") on our window.
        let hwnd = self.hwnd.clone();
        self.raise.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(5),
            move || {
                raise(hwnd.get());
                crate::host::request_pump();
            },
        );

        // A press only says where the button went down: the program hears about
        // it when the button comes up, unless the press became a drag.
        let press = self.state.clone();
        ui.global::<TrayState>().on_pressed(move |index, _right| {
            let mut st = press.borrow_mut();
            let mut point = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut point);
            }
            st.press = Some(Press {
                index: index.max(0) as usize,
                x: point.x,
                y: point.y,
            });
            st.drag = None;
            st.suppress_click = false;
        });
        let clicked = self.state.clone();
        ui.global::<TrayState>().on_clicked(move |_index| {
            let Some(i) = take_click(&clicked) else {
                return;
            };
            if is_update(&clicked, i) {
                crate::tooltip::hide();
                open_update_settings();
                return;
            }
            send_event(&clicked, i, mouse_event(false, true), false);
            send_event(&clicked, i, WM_LBUTTONUP, true);
        });
        let context = self.state.clone();
        ui.global::<TrayState>().on_context(move |_index| {
            let Some(i) = take_click(&context) else {
                return;
            };
            if is_update(&context, i) {
                crate::tooltip::hide();
                crate::menu::show_power();
                return;
            }
            send_event(&context, i, mouse_event(true, true), false);
            send_event(&context, i, WM_RBUTTONUP, true);
        });
        let twice = self.state.clone();
        ui.global::<TrayState>().on_double_clicked(move |_index| {
            let Some(i) = take_click(&twice) else {
                return;
            };
            if is_update(&twice, i) {
                return;
            }
            send_event(&twice, i, WM_LBUTTONDBLCLK, false);
        });

        // The chevron opens the hidden icons; a second click closes them.
        let more = self.state.clone();
        ui.global::<TrayState>().on_more_clicked(move || {
            if crate::popup::tray_open() {
                crate::popup::hide_tray();
                return;
            }
            let (items, anchor, dpi) = {
                let st = more.borrow();
                (
                    hidden_items(&st),
                    st.slot_offset,
                    unsafe { GetDpiForSystem() } as i32,
                )
            };
            if !items.is_empty() {
                crate::popup::show_tray(items, anchor, dpi);
            }
        });

        // The hidden icons: a click uses one, a drag puts it back on the bar.
        let action = self.state.clone();
        crate::popup::set_tray_action(crate::popup::TrayAction(Rc::new(move |index, act| {
            use crate::popup::TrayAct;
            let mut st = action.borrow_mut();
            if matches!(act, TrayAct::Restore) {
                if let Some(at) = show_icon(&mut st, index) {
                    // The icon is on the bar again and follows the pointer until
                    // the button comes up, so it lands where it is let go.
                    st.drag = Some(at);
                    st.suppress_click = true;
                    // The order is saved when the icon is let go, not now: a save
                    // here reloads the config in the middle of the drag, and the
                    // reload would put the icon back and move another one.
                    drop(st);
                    crate::host::request_relayout();
                    crate::host::request_pump();
                }
                return;
            }
            let data = st
                .hidden
                .get(index)
                .map(|icon| (icon.hwnd, icon.id, icon.callback, icon.version));
            drop(st);
            let Some((hwnd, id, callback, version)) = data else {
                return;
            };
            match act {
                TrayAct::Click => {
                    send(hwnd, id, callback, version, WM_LBUTTONDOWN, false);
                    send(hwnd, id, callback, version, WM_LBUTTONUP, true);
                }
                TrayAct::Double => {
                    send(hwnd, id, callback, version, WM_LBUTTONDBLCLK, false);
                }
                TrayAct::Right => {
                    send(hwnd, id, callback, version, WM_RBUTTONDOWN, false);
                    send(hwnd, id, callback, version, WM_RBUTTONUP, true);
                }
                TrayAct::Restore => {}
            }
        })));

        // First try, then a second one a second later. Explorer also answers the
        // broadcast by putting its own tray back on top, so programs that answer
        // slowly would find Explorer before us. The second message arrives after
        // we have raised our window again.
        ask_programs_to_register();
        let hwnd = self.hwnd.clone();
        self.again.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_secs(1),
            move || {
                raise(hwnd.get());
                ask_programs_to_register();
            },
        );
        // Some programs take their time to start. One more request, well after
        // the others, finds the ones that answered too late.
        let hwnd = self.hwnd.clone();
        self.late.start(
            slint::TimerMode::SingleShot,
            std::time::Duration::from_secs(5),
            move || {
                raise(hwnd.get());
                ask_programs_to_register();
            },
        );
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // One icon can cost a few calls into another program. Take a few per
        // wake-up, so a burst of registrations at startup never freezes the
        // bar for long.
        const PER_WAKE: usize = 3;
        let (arrived, more) = INBOX.with(|inbox| {
            let mut inbox = inbox.borrow_mut();
            let take = inbox.len().min(PER_WAKE);
            let rest = inbox.split_off(take);
            (std::mem::take(&mut *inbox), !rest.is_empty())
        });
        if more {
            crate::host::request_pump();
        }
        // Ask Windows Update now and then whether a restart is waiting. The
        // answer adds or removes the bar's own update icon.
        let now = std::time::Instant::now();
        let check_update = self
            .update_checked
            .is_none_or(|at| now.duration_since(at) >= UPDATE_CHECK);
        let update_now = if check_update {
            crate::power::update_pending()
        } else {
            self.update_on
        };
        let update_changed = update_now != self.update_on;

        let mut st = match self.state.try_borrow_mut() {
            Ok(st) => st,
            Err(_) => return, // a click is being read; next wake-up will do
        };
        if check_update {
            self.update_checked = Some(now);
        }
        self.update_on = update_now;
        let mut changed = false;
        if update_changed {
            st.icons.retain(|icon| !icon.update);
            if update_now {
                st.icons.push(Icon {
                    hwnd: 0,
                    id: 0,
                    callback: 0,
                    version: 0,
                    handle: 0,
                    tip: "Windows Update: restart to finish installing updates".into(),
                    key: UPDATE_KEY.into(),
                    system: true,
                    update: true,
                    image: icons::update_icon(self.px, self.look),
                });
            }
            changed = true;
        }
        for notice in arrived {
            match notice.code {
                NIM_ADD | NIM_MODIFY => match find_mut(&mut st, notice.hwnd, notice.id) {
                    Some(icon) => {
                        let mut touched = false;
                        if (1..=4).contains(&notice.version) {
                            icon.version = notice.version;
                        }
                        if notice.callback != 0 && notice.callback != icon.callback {
                            icon.callback = notice.callback;
                        }
                        if !notice.tip.is_empty() && notice.tip != icon.tip {
                            icon.tip = notice.tip.clone();
                            touched = true;
                        }
                        // Programs send many updates that keep the same icon
                        // (tooltip text, for one). Drawing costs time, so only
                        // do it for a new handle.
                        if notice.icon != 0 && notice.icon != icon.handle {
                            icon.handle = notice.icon;
                            let (image, own) = icons::tray_icon(
                                notice.icon,
                                HWND(notice.hwnd as *mut _),
                                self.px,
                                self.look,
                            );
                            // A picture that cannot be read must not replace a
                            // good one with a stand-in.
                            if let Some(image) = image {
                                if own || icon.image.is_none() {
                                    icon.image = Some(image);
                                    touched = true;
                                }
                            }
                        }
                        changed |= touched;
                    }
                    None => {
                        let (key, system) = icon_key(notice.hwnd, &notice.tip);
                        // The shell's own icons (network, volume, battery, the
                        // action centre, a print queue) are Explorer's, not the
                        // bar's: the bar does not show them. Some of them also
                        // never go away, so dropping them here keeps the tray
                        // for the programs the user started.
                        if system {
                            continue;
                        }
                        let (image, own) = icons::tray_icon(
                            notice.icon,
                            HWND(notice.hwnd as *mut _),
                            self.px,
                            self.look,
                        );
                        // A stand-in picture that cannot do anything is worse
                        // than no icon.
                        if !own && notice.callback == 0 {
                            continue;
                        }
                        let icon = Icon {
                            hwnd: notice.hwnd,
                            id: notice.id,
                            callback: notice.callback,
                            version: if (1..=4).contains(&notice.version) {
                                notice.version
                            } else {
                                0
                            },
                            handle: notice.icon,
                            tip: notice.tip,
                            key,
                            system,
                            update: false,
                            image,
                        };
                        // A key the user hid stays hidden when it comes back.
                        if st.hidden_keys.contains(&icon.key) {
                            st.hidden.push(icon);
                        } else {
                            st.icons.push(icon);
                        }
                        changed = true;
                    }
                },
                NIM_DELETE => {
                    let gone = |list: &Vec<Icon>| {
                        list.iter()
                            .position(|i| i.hwnd == notice.hwnd && i.id == notice.id)
                    };
                    if let Some(at) = gone(&st.icons) {
                        st.icons.remove(at);
                        changed = true;
                    }
                    if let Some(at) = gone(&st.hidden) {
                        st.hidden.remove(at);
                        changed = true;
                    }
                }
                // NIM_SETVERSION: the program chose a click format.
                NIM_SETVERSION => {
                    if let Some(icon) = find_mut(&mut st, notice.hwnd, notice.id) {
                        icon.version = notice.version;
                    }
                }
                _ => {} // focus, balloons: nothing to show
            }
        }

        // Icons the worker drew again in a new style. A result that cannot be
        // read must not replace a good picture with a stand-in.
        let keys: Vec<u64> = self.pending.keys().copied().collect();
        for key in keys {
            let Some((image, own)) = icons::tray_redraw_result(key, self.look) else {
                continue;
            };
            let Some((hwnd, id)) = self.pending.remove(&key) else {
                continue;
            };
            if let Some(icon) = find_mut(&mut st, hwnd, id) {
                if let Some(image) = image {
                    if own || icon.image.is_none() {
                        icon.image = Some(image);
                        changed = true;
                    }
                }
            }
        }

        // A program that quits takes its icon with it. Entries whose window is
        // gone are junk or leftovers. The update icon has no window of its own.
        let alive = |icon: &Icon| {
            icon.update
                || (icon.hwnd != 0 && unsafe { IsWindow(HWND(icon.hwnd as *mut _)) }.as_bool())
        };
        let before = st.icons.len() + st.hidden.len();
        st.icons.retain(|icon| alive(icon));
        st.hidden.retain(|icon| alive(icon));
        changed |= st.icons.len() + st.hidden.len() != before;
        // While an icon is dragged, the list shows the drag, not the saved order.
        if st.drag.is_none() {
            let order = std::mem::take(&mut st.order);
            apply_order(&mut st.icons, &order);
            st.order = order;
        }

        let more = !st.hidden.is_empty() || st.drag.is_some();
        let shown: Vec<(isize, u32)> = st.icons.iter().map(|i| (i.hwnd, i.id)).collect();
        let hidden_now: Vec<(isize, u32)> = st.hidden.iter().map(|i| (i.hwnd, i.id)).collect();
        let visible_changed = changed || shown != st.shown;
        let hidden_changed = hidden_now != st.hidden_shown;
        if visible_changed {
            st.items_dirty = true;
        }
        let was_more = st.show_more;
        let was = st.shown.len();
        st.shown = shown;
        st.hidden_shown = hidden_now;
        st.show_more = more;
        // A new model replaces every button. That must not happen while a
        // button is down: the button that was pressed is gone, and Slint has
        // nowhere to send the release, so the click is lost. A drag is the one
        // case that wants the update: the icons move under the pointer.
        let holding = st.press.is_some() && st.drag.is_none();
        let items = if st.items_dirty && !holding {
            st.items_dirty = false;
            Some(items_of(&st.icons))
        } else {
            None
        };
        let hidden_list = hidden_items(&st);
        let now = st.icons.len();
        // A line in the log when the set changes, so an icon that is missing at
        // startup can be told apart from one that is hidden.
        let tray_log = (was != now).then(|| {
            let names: Vec<String> = st
                .icons
                .iter()
                .map(|i| {
                    if i.tip.is_empty() {
                        i.key.clone()
                    } else {
                        i.tip.clone()
                    }
                })
                .collect();
            format!(
                "tray: {} on the bar, {} hidden: {}",
                now,
                st.hidden.len(),
                names.join(", ")
            )
        });
        drop(st);

        let global = ui.global::<TrayState>();
        if let Some(items) = items {
            global.set_items(ModelRc::new(VecModel::from(items)));
        }
        if more != was_more {
            global.set_show_more(more);
        }
        // The module takes more (or less) room along the bar now. Only a change
        // in the icons on the bar counts: the hidden ones take no room. Asking
        // for a layout on every poll would loop forever and freeze the bar.
        if was != now {
            if let Some(line) = tray_log {
                crate::warn!("{line}");
            }
            crate::host::request_relayout();
        }
        if hidden_changed || crate::popup::tray_open() {
            if hidden_list.is_empty() {
                crate::popup::hide_tray();
            } else if crate::popup::tray_open() {
                crate::popup::set_tray_items(hidden_list);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window we can point at: the panel itself does not exist in a test, so
    /// the parser is asked about bytes that hold the desktop window.
    fn desktop() -> isize {
        unsafe { GetDesktopWindow().0 as isize }
    }

    /// A payload as a program sends it: the struct starts at `base`, and its
    /// first field says how big it is.
    fn notice_bytes(base: usize, layout: &Layout, tip: &str) -> Vec<u8> {
        let size = if layout.width == 4 { 956u32 } else { 976 };
        let mut b = vec![0u8; base + 296];
        let put = |b: &mut Vec<u8>, at: usize, width: usize, value: isize| {
            let bytes = value.to_le_bytes();
            b[at..at + width].copy_from_slice(&bytes[..width]);
        };
        put(&mut b, base, 4, size as isize);
        put(&mut b, base + layout.hwnd, layout.width, desktop());
        put(&mut b, base + layout.id, 4, 7);
        put(&mut b, base + layout.call, 4, 0x8001);
        put(&mut b, base + layout.icon, layout.width, 0x99);
        for (i, unit) in tip.encode_utf16().take(127).enumerate() {
            let at = base + layout.tip + i * 2;
            b[at..at + 2].copy_from_slice(&unit.to_le_bytes());
        }
        b
    }

    fn check(bytes: Vec<u8>, tip: &str) {
        let n = parse(NIM_ADD, &bytes).unwrap();
        assert_eq!(n.hwnd, desktop());
        assert_eq!(n.id, 7);
        assert_eq!(n.callback, 0x8001);
        assert_eq!(n.icon, 0x99);
        assert_eq!(n.tip, tip);
    }

    #[test]
    fn a_64_bit_notification_gives_its_fields() {
        check(notice_bytes(0, &LAYOUT_64, "OneDrive"), "OneDrive");
    }

    #[test]
    fn a_32_bit_notification_gives_its_fields_too() {
        check(notice_bytes(0, &LAYOUT_32, "Steam"), "Steam");
    }

    #[test]
    fn a_32_bit_notification_with_a_prefix_is_read() {
        // What 32-bit programs really send: 8 bytes of something, then the
        // struct. This was the fault that gave empty tips and dead clicks.
        check(notice_bytes(8, &LAYOUT_32, "PowerToys"), "PowerToys");
    }

    #[test]
    fn a_version_request_is_read() {
        let mut bytes = notice_bytes(0, &LAYOUT_64, "Steam");
        bytes.resize(976, 0);
        bytes[LAYOUT_64.version..LAYOUT_64.version + 4].copy_from_slice(&4u32.to_le_bytes());
        let n = parse(NIM_SETVERSION, &bytes).unwrap();
        assert_eq!(n.version, 4);
        assert_eq!(n.hwnd, desktop());
    }

    #[test]
    fn short_and_empty_messages_are_ignored() {
        assert!(parse(NIM_ADD, &[]).is_none());
        assert!(parse(NIM_ADD, &[0u8; 20]).is_none());
        // A short struct still gives the fields it has, without a tip.
        let bytes = notice_bytes(0, &LAYOUT_64, "tip");
        let n = parse(NIM_ADD, &bytes[..LAYOUT_64.icon + 8]).unwrap();
        assert_eq!(n.id, 7);
        assert_eq!(n.tip, "");
        assert_eq!(n.icon, 0x99);
    }
}
