//! Window title bar skins. The bar loads the hook DLL (desktailor_hook.dll,
//! beside the exe) into the programs that own other windows, and tells it to
//! repaint their title bar and borders.
//!
//! A window is left alone when its program is in the user's blacklist, when it
//! is one of the programs or window kinds that the skin would break, and when
//! the program carries a game anti-cheat module. The host work runs on one
//! worker thread, so a slow or stuck window never stops the bar.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

use desktailor_hook::skin::Skin;
use desktailor_hook::{metrics, proto, shared, skins};
use windows::core::{s, w, PCWSTR, PWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::ProcessStatus::{EnumProcessModules, GetModuleBaseNameW};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetCurrentThreadId, IsWow64Process, OpenProcess,
    QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_READ,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::*;

// The hook DLL names and their build tag come from build.rs. The tag in the
// names keeps a new build from injecting its DLL under the name of an older
// one that another program still has loaded, which can crash that program.
include!(concat!(env!("OUT_DIR"), "/hook_build.rs"));
const HELPER32_EXE_NAME: &str = "desktailor_titlebar32.exe";
/// The fixed names of older versions: `desktailor_hook.dll` (v0.16 to v0.18)
/// and the old `officiumsera_hook.dll`.
const OLD_HOOK_DLL_NAMES: &[&str] = &[
    "desktailor_hook.dll",
    "desktailor_hook32.dll",
    "officiumsera_hook.dll",
];
/// The helper sits in this folder in the release zip, so the v0.15 updater
/// cannot take it for the bar program.
const SUPPORT_DIR: &str = "support";

/// Copies of the hook files packed into the bar program. They are written
/// beside the program only when missing, for example after an update from a
/// version whose updater copied only some files, or when antivirus software
/// removes the hook DLL.
const HOOK_DLL_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hook.dll"));
const HOOK32_DLL_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/hook32.dll"));
const HELPER32_EXE_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/helper32.exe"));
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Programs that the skin always leaves alone: the shell and its pieces, and
/// the full-screen game overlay. Their windows either draw their own frame,
/// are managed by Windows itself, or break when another program paints them.
const AUTO_EXES: &[&str] = &[
    "explorer.exe",
    "applicationframehost.exe",
    "searchhost.exe",
    "searchapp.exe",
    "startmenuexperiencehost.exe",
    "shellexperiencehost.exe",
    "lockapp.exe",
    "textinputhost.exe",
    "systemsettings.exe",
    "sihost.exe",
    "dwm.exe",
    "winlogon.exe",
    "logonui.exe",
    "csrss.exe",
    "conhost.exe",
    "openconsole.exe",
    "windowsterminal.exe",
    "wt.exe",
    "photos.exe",
    "mediaplayer.exe",
    "openwith.exe",
    "gamebar.exe",
    "xboxgamebar.exe",
];

/// Window classes that Windows or the app itself frames: the desktop, the
/// taskbar, UWP shell windows and the Chromium/Electron custom title bar.
const AUTO_CLASSES: &[&str] = &[
    "Progman",
    "WorkerW",
    "Shell_TrayWnd",
    "Shell_SecondaryTrayWnd",
    "ApplicationFrameWindow",
    "Windows.UI.Core.CoreWindow",
    "Chrome_WidgetWin_1",
    "CASCADIA_HOSTING_WINDOW_CLASS",
    "WinUIDesktopWin32WindowClass",
    "ConsoleWindowClass",
    "MultitaskingViewFrame",
    "ForegroundStaging",
    "Xaml_WindowedPopupClass",
];

/// Parts of game anti-cheat modules, in lower case. A window whose program
/// loads one of these is left alone: these games protect their process, and
/// putting another DLL inside can get the player banned or stop the game.
const ANTICHEAT_MODULES: &[&str] = &[
    "easyanticheat",
    "beclient",
    "battleye",
    "anticheat",
    "vgc",
    "vgk",
    "vanguard",
    "acebase",
    "ace-guard",
    "aceguard",
    "gameguard",
    "xigncode",
    "nprotect",
    "richochet",
    "pnkbstr",
];

/// The settings the host works with, copied from the config file.
#[derive(Clone, PartialEq)]
struct Settings {
    enabled: bool,
    skin: usize,
    blacklist: Vec<String>,
    custom: shared::CustomStyle,
    double_click: u32,
    accent: u32,
}

/// The custom skin's look in the form the hook reads.
fn custom_style(c: &crate::config::TitleBarCustomCfg) -> shared::CustomStyle {
    let d = shared::CustomStyle::default();
    let color = |text: &str, fallback: u32| {
        crate::config::parse_color(text)
            .map(|(r, g, b)| ((r as u32) << 16) | ((g as u32) << 8) | b as u32)
            .unwrap_or(fallback)
    };
    let layout = c.layout();
    let zone = |i: usize| shared::pack_zone(layout[i].iter().map(|s| s.as_str()));
    let radii = c.corner_radii();
    // An older hook knows only one corner radius. Give it a uniform radius, or
    // the largest of the four when they differ.
    let legacy_radius = if radii.iter().all(|r| *r == radii[0]) {
        radii[0]
    } else {
        radii.iter().copied().max().unwrap_or(0)
    };
    shared::CustomStyle {
        caption: color(&c.caption, d.caption),
        caption_inactive: color(&c.caption_inactive, d.caption_inactive),
        text: color(&c.text, d.text),
        text_inactive: color(&c.text_inactive, d.text_inactive),
        border: color(&c.border, d.border),
        button: color(&c.button, d.button),
        glyph: color(&c.glyph, d.glyph),
        close: color(&c.close, d.close),
        close_glyph: color(&c.close_glyph, d.close_glyph),
        caption_h: c.height.clamp(18, 48) as u32,
        border_w: c.thickness.clamp(1, 4) as u32,
        font: crate::config::titlebar_font_index(&c.font).clamp(0, 3) as u32,
        bold: c.bold,
        glyphs: c.glyphs.code().clamp(0, 3) as u32,
        glyph_mode: c.glyph_mode.code().clamp(0, 2) as u32,
        title_align: c.title_align.code().clamp(0, 1) as u32,
        button_side: c.button_side.code().clamp(0, 1) as u32,
        button_order: crate::config::titlebar_button_order_index(&c.button_order).clamp(0, 5)
            as u32,
        button_style: c.button_style.code().clamp(0, 3) as u32,
        button_bg: c.button_bg,
        gradient: c.gradient.code().clamp(0, 2) as u32,
        surface: c.surface.code().clamp(0, 2) as u32,
        caption_end: color(&c.caption_end, d.caption_end),
        caption_end_inactive: color(&c.caption_end_inactive, d.caption_end_inactive),
        light_min: color(&c.light_min, d.light_min),
        light_max: color(&c.light_max, d.light_max),
        light_close: color(&c.light_close, d.light_close),
        tab: c.tab.code().clamp(0, 2) as u32,
        corner_radius: legacy_radius.max(0) as u32,
        corner_tl: radii[0].max(0) as u32,
        corner_tr: radii[1].max(0) as u32,
        corner_bl: radii[2].max(0) as u32,
        corner_br: radii[3].max(0) as u32,
        layout_left: zone(0),
        layout_center: zone(1),
        layout_right: zone(2),
        icon_menu: c.icon_menu,
        title_shadow: c.title_shadow,
        button_width: c.button_width.clamp(24, 80) as u32,
        button_gap: c.button_gap.clamp(0, 16) as u32,
        hover: color(&c.hover, d.hover),
        pressed: color(&c.pressed, d.pressed),
        accent_border: c.accent_border,
        accent_line: c.accent_line,
        accent_title: c.accent_title,
        accent_hover: c.accent_hover,
    }
}

fn settings_slot() -> &'static Mutex<Option<Settings>> {
    static SLOT: OnceLock<Mutex<Option<Settings>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

fn desired() -> Settings {
    settings_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or(Settings {
            enabled: false,
            skin: 0,
            blacklist: Vec::new(),
            custom: shared::CustomStyle::default(),
            double_click: 0,
            accent: 0,
        })
}

static STOP: AtomicBool = AtomicBool::new(false);
static TID: AtomicU32 = AtomicU32::new(0);

fn worker_slot() -> &'static Mutex<Option<JoinHandle<()>>> {
    static SLOT: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();
    SLOT.get_or_init(|| Mutex::new(None))
}

/// Apply the title bar settings from the config file. Called at start and at
/// every config reload, so a change in the settings window takes effect at once.
pub fn apply(cfg: &crate::config::TitleBarCfg) {
    let setting = Settings {
        enabled: cfg.enabled,
        skin: cfg.skin.code().max(0) as usize % skins::count().max(1),
        blacklist: cfg.blacklist.clone(),
        custom: custom_style(&cfg.custom),
        double_click: cfg.double_click.code().clamp(0, 3) as u32,
        accent: crate::theme::accent_word(),
    };
    *settings_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(setting.clone());
    if setting.enabled {
        start();
    } else {
        stop(true);
    }
}

/// Put the current accent color in the settings for the title bar skins. The
/// worker picks it up on its next tick and repaints open windows.
pub fn refresh_accent() {
    let accent = crate::theme::accent_word();
    let mut slot = settings_slot().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(s) = slot.as_mut() {
        s.accent = accent;
    }
}

/// Stop the worker and put everything back. Called on exit, including a panic.
pub fn shutdown() {
    *settings_slot().lock().unwrap_or_else(|e| e.into_inner()) = Some(Settings {
        enabled: false,
        skin: 0,
        blacklist: Vec::new(),
        custom: shared::CustomStyle::default(),
        double_click: 0,
        accent: 0,
    });
    stop(true);
}

/// Put the system caption and border sizes back after a bad exit.
pub fn restore_metrics() -> bool {
    unsafe { metrics::restore_backup() }
}

fn start() {
    let mut slot = worker_slot().lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_some_and(|h| !h.is_finished()) {
        return;
    }
    if let Some(old) = slot.take() {
        let _ = old.join();
    }
    STOP.store(false, Ordering::SeqCst);
    TID.store(0, Ordering::SeqCst);
    match std::thread::Builder::new()
        .name("officiumsera-titlebar".into())
        .spawn(|| unsafe {
            if let Err(e) = run_worker() {
                crate::warn!("title bar skins: {e}");
            }
        }) {
        Ok(handle) => *slot = Some(handle),
        Err(e) => crate::warn!("title bar skins: could not start: {e}"),
    }
}

fn stop(join: bool) {
    STOP.store(true, Ordering::SeqCst);
    let tid = TID.load(Ordering::SeqCst);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
    if join {
        let handle = worker_slot()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }
}

/// Put a file beside the program if it is missing. A partial write goes to a
/// temporary name first, so another run never loads half a file.
fn put_if_missing(path: &Path, bytes: &[u8]) {
    if path.is_file() {
        return;
    }
    let tmp = path.with_extension("new");
    let result = std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        crate::warn!("title bar skins: could not write {}: {e}", path.display());
    }
}

/// Make sure the three hook files sit beside the bar program. Any missing
/// hook file is restored from the copy packed into the program. A fresh unpack
/// of the release zip has the helper in the support folder; move it beside the
/// program.
fn ensure_hook_files(exe: &Path) {
    put_if_missing(&exe.with_file_name(HOOK_DLL_NAME), HOOK_DLL_BYTES);
    let helper = exe.with_file_name(HELPER32_EXE_NAME);
    if !helper.is_file() {
        let support = exe.with_file_name(SUPPORT_DIR).join(HELPER32_EXE_NAME);
        if support.is_file() {
            if std::fs::rename(&support, &helper).is_err() {
                let _ = std::fs::copy(&support, &helper);
            }
            let _ = std::fs::remove_file(&support);
        }
    }
    put_if_missing(&helper, HELPER32_EXE_BYTES);
    put_if_missing(&exe.with_file_name(HOOK32_DLL_NAME), HOOK32_DLL_BYTES);
    remove_old_hook_files(exe);
    remove_update_backups(exe);
}

/// Remove hook files of older builds beside the program. A file that another
/// program still has loaded cannot be removed now; a later start tries again.
fn remove_old_hook_files(exe: &Path) {
    let Some(dir) = exe.parent() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let current = [
        HOOK_DLL_NAME.to_ascii_lowercase(),
        HOOK32_DLL_NAME.to_ascii_lowercase(),
    ];
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_ascii_lowercase) else {
            continue;
        };
        let old = OLD_HOOK_DLL_NAMES.contains(&name.as_str())
            || (name.starts_with("desktailor_hook") && name.ends_with(".dll"));
        if old && !current.contains(&name) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// True for a backup file of the bar program or a hook file, as the update
/// helper names them: `<name>.bak` or `<name>.<number>.bak`.
fn is_update_backup(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let bases = [
        "desktailor.exe",
        HOOK_DLL_NAME,
        HOOK32_DLL_NAME,
        HELPER32_EXE_NAME,
        "desktailor_hook.dll",
        "desktailor_hook32.dll",
        "officiumsera_hook.dll",
    ];
    bases.iter().any(|base| {
        lower
            .strip_prefix(base)
            .and_then(|rest| rest.strip_suffix(".bak"))
            .is_some_and(|middle| {
                middle.is_empty()
                    || (middle.starts_with('.') && middle[1..].chars().all(|c| c.is_ascii_digit()))
            })
    })
}

/// Remove the backup files of an update that have finished their job. A file
/// can stay while a program still has the old hook DLL loaded; a later start
/// tries again.
fn remove_update_backups(exe: &Path) {
    let Some(dir) = exe.parent() else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if let Some(name) = entry.file_name().to_str() {
            if is_update_backup(name) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

unsafe fn is_wow64(pid: u32) -> bool {
    let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
        return false;
    };
    let mut flag = BOOL(0);
    let wow = IsWow64Process(h, &mut flag).is_ok() && flag.as_bool();
    let _ = CloseHandle(h);
    wow
}

fn hwnd_from(k: isize) -> HWND {
    HWND(k as *mut std::ffi::c_void)
}

/// A 32-bit window that was already open when skinning started can keep a
/// stale frame with extra bars. Move it by one pixel and back so it lays out
/// again, the same as closing and opening the window.
unsafe fn nudge_frame(hwnd: HWND) {
    if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || IsZoomed(hwnd).as_bool() {
        return;
    }
    let mut rect = RECT::default();
    if GetWindowRect(hwnd, &mut rect).is_err() {
        return;
    }
    let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
    if w < 80 || h < 50 {
        return;
    }
    let flags = SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let _ = SetWindowPos(hwnd, None, 0, 0, w + 1, h, flags);
    let _ = SetWindowPos(hwnd, None, 0, 0, w, h, flags);
}

struct Attached {
    tries: u8,
    ticks: u8,
    exe: String,
    is32: bool,
    nudged: bool,
}

struct Host {
    hinst: HINSTANCE,
    hook: HOOKPROC,
    /// Hooked thread, with the program that owned it. A thread id can be
    /// reused by another program after the first thread ends.
    hooks: HashMap<u32, (HHOOK, u32)>,
    /// 32-bit threads: a small 32-bit helper process holds the hook for them.
    helpers: HashMap<u32, (u32, Child)>,
    dll32: PathBuf,
    helper32: PathBuf,
    failed: HashSet<(u32, u32)>,
    attached: HashMap<isize, Attached>,
    /// Windows that did not take a refresh message yet: the window and the
    /// tries left. They are tried again on the next tick.
    refresh_pending: Vec<(isize, u8)>,
    skipped: HashSet<isize>,
    /// True when the program of this process may not be skinned (a game
    /// anti-cheat module, or a process the host cannot look into).
    blocked_pids: HashMap<u32, bool>,
    shared: &'static shared::Shared,
    settings: Settings,
    metrics: Option<metrics::Metrics>,
}

thread_local! {
    static HOST: RefCell<Option<Host>> = const { RefCell::new(None) };
}

impl Host {
    unsafe fn spawn_helper(&mut self, tid: u32, pid: u32) -> Option<Child> {
        if !self.dll32.is_file() {
            crate::warn!(
                "title bar skins: the 32-bit hook DLL is missing: {}",
                self.dll32.display()
            );
            return None;
        }
        if !self.helper32.is_file() {
            crate::warn!(
                "title bar skins: the 32-bit helper is missing: {}",
                self.helper32.display()
            );
            return None;
        }
        let mut cmd = Command::new(&self.helper32);
        cmd.arg(&self.dll32)
            .arg(tid.to_string())
            .arg(GetCurrentProcessId().to_string())
            .arg(pid.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        match cmd.spawn() {
            Ok(child) => Some(child),
            Err(e) => {
                crate::warn!("title bar skins: could not start the 32-bit helper: {e}");
                None
            }
        }
    }

    fn skin(&self) -> &'static dyn Skin {
        let all = skins::list();
        &*all[self.settings.skin % all.len()]
    }

    unsafe fn send(&self, hwnd: HWND, msg: u32, timeout_ms: u32) {
        let _ = SendMessageTimeoutW(
            hwnd,
            msg,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            timeout_ms,
            None,
        );
    }

    unsafe fn broadcast(&self, msg: u32, timeout_ms: u32) {
        for &k in self.attached.keys() {
            self.send(hwnd_from(k), msg, timeout_ms);
        }
    }

    /// Ask one skinned window to paint its frame again with the new accent.
    /// False when it did not answer in time, so the worker can try it again
    /// on a later tick instead of waiting for it now.
    unsafe fn send_refresh(&self, hwnd: HWND) -> bool {
        SendMessageTimeoutW(
            hwnd,
            proto::msgs().refresh,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            30,
            None,
        )
        .0 != 0
    }

    /// True when our window procedure answers the probe. A program can put
    /// its own subclass above ours, and that still answers; if the chain was
    /// broken, the probe fails and the caller sends attach again.
    unsafe fn probe(&self, hwnd: HWND) -> bool {
        let mut result: usize = 0;
        let _ = SendMessageTimeoutW(
            hwnd,
            proto::msgs().probe,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            150,
            Some(&mut result as *mut usize),
        );
        result as isize == proto::PROBE_MAGIC
    }

    /// Copy a changed setting into the open windows.
    unsafe fn apply_settings(&mut self, want: Settings) {
        let old = self.settings.clone();
        let skin_changed = want.skin != old.skin;
        let custom_changed = want.custom != old.custom;
        let accent_changed = want.accent != old.accent;
        let custom_on = want.skin == crate::config::TitleBarSkin::Custom.code() as usize;
        if skin_changed || custom_changed {
            self.shared.write_custom(&want.custom);
            self.settings.custom = want.custom;
        }
        if accent_changed {
            self.shared.accent.store(want.accent, Ordering::SeqCst);
            self.settings.accent = want.accent;
        }
        if want.double_click != old.double_click {
            self.shared
                .double_click
                .store(want.double_click, Ordering::SeqCst);
            self.settings.double_click = want.double_click;
        }
        if skin_changed {
            self.shared.skin.store(want.skin as u32, Ordering::SeqCst);
            self.settings.skin = want.skin;
        }
        // Only a skin change needs new system metrics: setting the window
        // metrics is a system-wide call that makes every window lay out
        // again. An accent change just repaints the open windows.
        if skin_changed || (custom_changed && custom_on) {
            if let Some(m) = &self.metrics {
                m.apply(self.skin());
            }
        }
        if skin_changed || accent_changed || (custom_changed && custom_on) {
            // Try each window once with a short wait. A window that is busy
            // (for example while Windows changes its own colors) goes on the
            // list for the next ticks, so one slow program does not hold up
            // the repaint of the others.
            let mut again = Vec::new();
            for &k in self.attached.keys() {
                if !self.send_refresh(hwnd_from(k)) {
                    again.push((k, 12u8));
                }
            }
            self.refresh_pending = again;
        }
        if want.blacklist != old.blacklist {
            let blacklist = &want.blacklist;
            let detach: Vec<isize> = self
                .attached
                .iter()
                .filter(|(_, a)| blacklist.contains(&a.exe))
                .map(|(k, _)| *k)
                .collect();
            for k in detach {
                self.send(hwnd_from(k), proto::msgs().detach, 300);
                self.attached.remove(&k);
            }
            self.skipped.clear();
        }
        self.settings = want;
    }

    unsafe fn consider(&mut self, hwnd: HWND) {
        let key = hwnd.0 as isize;
        if self.attached.contains_key(&key) || self.skipped.contains(&key) {
            return;
        }
        if !IsWindowVisible(hwnd).as_bool() {
            return;
        }
        let style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
        if style & WS_CAPTION.0 != WS_CAPTION.0 {
            return;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW.0 != 0 || ex & WS_EX_NOACTIVATE.0 != 0 || ex & WS_EX_LAYERED.0 != 0
        {
            return;
        }
        // A cloaked window is a suspended UWP window or a hidden shell window:
        // it is not on screen, and its frame is not ours to draw.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
        if cloaked != 0 || IsHungAppWindow(hwnd).as_bool() {
            return;
        }
        let mut rect = RECT::default();
        if GetWindowRect(hwnd, &mut rect).is_err() {
            return;
        }
        if rect.right - rect.left < 80 || rect.bottom - rect.top < 50 {
            return;
        }
        let class = class_name(hwnd);
        if AUTO_CLASSES.iter().any(|c| c.eq_ignore_ascii_case(&class)) {
            self.skipped.insert(key);
            return;
        }
        let mut pid = 0u32;
        let tid = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || tid == 0 || pid == GetCurrentProcessId() {
            return;
        }
        if self.failed.contains(&(tid, pid)) {
            return;
        }
        let Some(exe) = exe_name(pid) else {
            return;
        };
        if AUTO_EXES.contains(&exe.as_str()) || self.settings.blacklist.contains(&exe) {
            self.skipped.insert(key);
            return;
        }
        let blocked = *self
            .blocked_pids
            .entry(pid)
            .or_insert_with(|| unsafe { has_anticheat_module(pid) });
        if blocked {
            self.skipped.insert(key);
            return;
        }
        if self.hooks.get(&tid).is_some_and(|(_, owner)| *owner != pid) {
            if let Some((h, _)) = self.hooks.remove(&tid) {
                let _ = UnhookWindowsHookEx(h);
            }
        }
        // A 64-bit program cannot install a window hook into a 32-bit one.
        // Start a small 32-bit helper to hold the hook for that thread.
        let is32 = is_wow64(pid);
        if is32 {
            if self
                .helpers
                .get(&tid)
                .is_some_and(|(owner, _)| *owner != pid)
            {
                if let Some((_, mut c)) = self.helpers.remove(&tid) {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
            if !self.helpers.contains_key(&tid) {
                match self.spawn_helper(tid, pid) {
                    Some(child) => {
                        self.helpers.insert(tid, (pid, child));
                    }
                    None => {
                        self.failed.insert((tid, pid));
                        return;
                    }
                }
            }
        } else if !self.hooks.contains_key(&tid) {
            match SetWindowsHookExW(WH_CALLWNDPROC, self.hook, self.hinst, tid) {
                Ok(h) => {
                    self.hooks.insert(tid, (h, pid));
                }
                Err(_) => {
                    // Elevated or 32-bit programs cannot receive this DLL.
                    self.failed.insert((tid, pid));
                    return;
                }
            }
        }
        self.send(hwnd, proto::msgs().attach, 200);
        self.attached.insert(
            key,
            Attached {
                tries: 1,
                ticks: 0,
                exe,
                is32,
                nudged: false,
            },
        );
    }

    unsafe fn scan(&mut self) {
        if !self.refresh_pending.is_empty() {
            let mut again = Vec::new();
            for (k, tries) in std::mem::take(&mut self.refresh_pending) {
                if self.attached.contains_key(&k) && tries > 1 && !self.send_refresh(hwnd_from(k)) {
                    again.push((k, tries - 1));
                }
            }
            self.refresh_pending = again;
        }
        let ended: Vec<(u32, u32)> = self
            .helpers
            .iter_mut()
            .filter_map(|(&tid, (pid, child))| match child.try_wait() {
                Ok(Some(_)) => Some((tid, *pid)),
                _ => None,
            })
            .collect();
        for (tid, pid) in ended {
            self.helpers.remove(&tid);
            self.failed.insert((tid, pid));
        }
        self.attached
            .retain(|&k, _| IsWindow(hwnd_from(k)).as_bool());
        self.skipped.retain(|&k| IsWindow(hwnd_from(k)).as_bool());
        // Re-send "attach" a few times (harmless if already attached) in case
        // the first one was lost while the DLL or the 32-bit helper was still
        // loading. After that, check every two seconds that our window
        // procedure still answers, and send attach only if it does not. This
        // recovers from a broken chain, and from a skin that was turned off
        // and on while the program had its own subclass above ours.
        let mut again: Vec<isize> = Vec::new();
        let mut check: Vec<isize> = Vec::new();
        for (&k, a) in self.attached.iter_mut() {
            a.ticks = a.ticks.wrapping_add(1);
            if a.tries < 4 {
                a.tries += 1;
                again.push(k);
            } else if a.ticks % 4 == 0 {
                check.push(k);
            }
        }
        for k in check {
            if !self.probe(hwnd_from(k)) {
                again.push(k);
            }
        }
        for k in again {
            let hwnd = hwnd_from(k);
            self.send(hwnd, proto::msgs().attach, 100);
            // A 32-bit window that was open before the frame sizes changed
            // keeps its old layout until it is resized once.
            let nudge = self.attached.get(&k).is_some_and(|a| a.is32 && !a.nudged)
                && !GetPropW(hwnd, w!("SkinBlinds.State")).is_invalid();
            if nudge {
                if let Some(a) = self.attached.get_mut(&k) {
                    a.nudged = true;
                }
                nudge_frame(hwnd);
            }
        }
        let mut list: Vec<isize> = Vec::new();
        let _ = EnumWindows(Some(collect), LPARAM(&mut list as *mut Vec<isize> as isize));
        for k in list {
            self.consider(hwnd_from(k));
        }
    }

    unsafe fn tick(&mut self, want: Settings) {
        if !want.enabled || STOP.load(Ordering::SeqCst) {
            PostQuitMessage(0);
            return;
        }
        if want != self.settings {
            self.apply_settings(want);
        }
        self.scan();
    }

    unsafe fn shutdown(&mut self) {
        // Every skinned window restores its own frame and window procedure.
        self.broadcast(proto::msgs().detach, 300);
        // A window that misses the message notices that the host is gone.
        self.shared.host_pid.store(0, Ordering::SeqCst);
        for (_, (h, _)) in self.hooks.drain() {
            let _ = UnhookWindowsHookEx(h);
        }
        for (_, (_, mut child)) in self.helpers.drain() {
            let _ = child.kill();
            let _ = child.wait();
        }
        self.attached.clear();
        if let Some(m) = &self.metrics {
            m.restore();
        }
        self.metrics = None;
    }
}

unsafe extern "system" fn collect(hwnd: HWND, lp: LPARAM) -> BOOL {
    let v = &mut *(lp.0 as *mut Vec<isize>);
    v.push(hwnd.0 as isize);
    true.into()
}

unsafe extern "system" fn on_timer(_: HWND, _: u32, _: usize, _: u32) {
    let want = desired();
    with_host(|h| h.tick(want));
}

/// A window that is shown gets our title bar at once instead of waiting for
/// the next timer tick, so the standard title bar is not seen first.
unsafe extern "system" fn on_window_event(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread: u32,
    _time: u32,
) {
    // Only windows themselves (OBJID_WINDOW == 0), not child controls.
    if id_object == 0 && id_child == 0 && !hwnd.0.is_null() {
        with_host(|h| {
            h.consider(hwnd);
        });
    }
}

fn with_host(f: impl FnOnce(&mut Host)) {
    HOST.with(|h| {
        if let Ok(mut h) = h.try_borrow_mut() {
            if let Some(h) = h.as_mut() {
                f(h);
            }
        }
    });
}

unsafe fn class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let n = GetClassNameW(hwnd, &mut buf);
    if n <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..(n as usize).min(buf.len())])
    }
}

unsafe fn exe_name(pid: u32) -> Option<String> {
    let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let r = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
    let _ = CloseHandle(h);
    r.ok()?;
    let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
    path.rsplit('\\').next().map(|s| s.to_lowercase())
}

/// True when the program cannot be looked into, or when it loads a game
/// anti-cheat module. Both cases mean the window is left as it is.
unsafe fn has_anticheat_module(pid: u32) -> bool {
    let Ok(process) = OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_VM_READ, false, pid) else {
        return true;
    };
    let mut modules = [HMODULE::default(); 1024];
    let mut needed = 0u32;
    let listed = EnumProcessModules(
        process,
        modules.as_mut_ptr(),
        std::mem::size_of_val(&modules) as u32,
        &mut needed,
    )
    .is_ok();
    let mut found = !listed;
    if listed {
        let count = (needed as usize / std::mem::size_of::<HMODULE>()).min(modules.len());
        for module in &modules[..count] {
            let mut buf = [0u16; 260];
            let n = GetModuleBaseNameW(process, *module, &mut buf) as usize;
            if n == 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&buf[..n.min(buf.len())]).to_lowercase();
            if ANTICHEAT_MODULES.iter().any(|part| name.contains(part)) {
                found = true;
                break;
            }
        }
    }
    let _ = CloseHandle(process);
    found
}

unsafe fn run_worker() -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    ensure_hook_files(&exe);
    let src = exe.with_file_name(HOOK_DLL_NAME);
    if !src.is_file() {
        return Err(format!(
            "{} is missing; the title bar skin cannot run",
            src.display()
        ));
    }
    let dll = src;
    let wide: Vec<u16> = dll
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let hmod = LoadLibraryW(PCWSTR(wide.as_ptr()))
        .map_err(|e| format!("could not load {}: {e}", dll.display()))?;
    let hook: HOOKPROC = std::mem::transmute(GetProcAddress(hmod, s!("hook_proc")));
    if hook.is_none() {
        return Err("the hook DLL has no hook_proc".into());
    }
    let Some(shared) = shared::create() else {
        return Err("could not create the shared settings block".into());
    };
    let setting = desired();
    if !setting.enabled || STOP.load(Ordering::SeqCst) {
        shared.host_pid.store(0, Ordering::SeqCst);
        return Ok(());
    }
    // A previous run that died left the thin system metrics behind.
    metrics::restore_backup();
    shared.skin.store(setting.skin as u32, Ordering::SeqCst);
    shared.write_custom(&setting.custom);
    shared.accent.store(setting.accent, Ordering::SeqCst);
    shared
        .double_click
        .store(setting.double_click, Ordering::SeqCst);
    // Windows always lays out the frames with the skin's sizes while the bar
    // runs. The hook only repaints the frame, so menus and borders line up.
    shared.native_layout.store(1, Ordering::SeqCst);
    let mut host = Host {
        hinst: HINSTANCE(hmod.0),
        hook,
        hooks: HashMap::new(),
        helpers: HashMap::new(),
        dll32: exe.with_file_name(HOOK32_DLL_NAME),
        helper32: exe.with_file_name(HELPER32_EXE_NAME),
        failed: HashSet::new(),
        attached: HashMap::new(),
        refresh_pending: Vec::new(),
        skipped: HashSet::new(),
        blocked_pids: HashMap::new(),
        shared,
        settings: setting.clone(),
        metrics: None,
    };
    host.metrics = metrics::Metrics::new();
    if let Some(m) = &host.metrics {
        m.apply(host.skin());
    }
    HOST.with(|h| *h.borrow_mut() = Some(host));
    // Make this thread's message queue before another thread can post to it.
    let mut msg = MSG::default();
    let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    TID.store(GetCurrentThreadId(), Ordering::SeqCst);
    // New windows arrive at once through this hook. The timer stays as a
    // fallback for windows that the hook misses.
    let window_hook = SetWinEventHook(
        EVENT_OBJECT_SHOW,
        EVENT_OBJECT_SHOW,
        HMODULE::default(),
        Some(on_window_event),
        0,
        0,
        WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
    );
    SetTimer(HWND::default(), 1, 500, Some(on_timer));
    on_timer(HWND::default(), 0, 0, 0);
    while GetMessageW(&mut msg, None, 0, 0).as_bool() {
        let _ = TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    TID.store(0, Ordering::SeqCst);
    let _ = KillTimer(HWND::default(), 1);
    if !window_hook.0.is_null() {
        let _ = UnhookWinEvent(window_hook);
    }
    with_host(|h| h.shutdown());
    HOST.with(|h| *h.borrow_mut() = None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_update_from_older_versions_gets_the_new_hook_files() {
        let dir = std::env::temp_dir().join(format!("desktailor-hook-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("desktailor.exe");
        for old in ["officiumsera_hook.dll", "desktailor_hook.dll", "desktailor_hook32.dll"] {
            std::fs::write(dir.join(old), b"old hook").unwrap();
        }
        // An older hook build with its own tag is removed too.
        std::fs::write(dir.join("desktailor_hook_0badf00d.dll"), b"old hook").unwrap();
        ensure_hook_files(&exe);
        assert_eq!(
            std::fs::read(dir.join(HOOK_DLL_NAME)).unwrap(),
            HOOK_DLL_BYTES
        );
        for old in [
            "officiumsera_hook.dll",
            "desktailor_hook.dll",
            "desktailor_hook32.dll",
            "desktailor_hook_0badf00d.dll",
        ] {
            assert!(!dir.join(old).exists(), "{old} should be removed");
        }
        assert_eq!(
            std::fs::read(dir.join(HOOK32_DLL_NAME)).unwrap(),
            HOOK32_DLL_BYTES
        );
        assert_eq!(
            std::fs::read(dir.join("desktailor_titlebar32.exe")).unwrap(),
            HELPER32_EXE_BYTES
        );
        // A second run must keep the files that are already there.
        std::fs::write(dir.join(HOOK32_DLL_NAME), b"kept").unwrap();
        ensure_hook_files(&exe);
        assert_eq!(
            std::fs::read(dir.join(HOOK32_DLL_NAME)).unwrap(),
            b"kept"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_hook_files_are_restored_from_the_program() {
        let dir = std::env::temp_dir().join(format!("desktailor-restore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("desktailor.exe");
        std::fs::write(&exe, b"bar").unwrap();
        ensure_hook_files(&exe);
        assert_eq!(
            std::fs::read(dir.join(HOOK_DLL_NAME)).unwrap(),
            HOOK_DLL_BYTES
        );
        assert_eq!(
            std::fs::read(dir.join(HOOK32_DLL_NAME)).unwrap(),
            HOOK32_DLL_BYTES
        );
        assert_eq!(
            std::fs::read(dir.join(HELPER32_EXE_NAME)).unwrap(),
            HELPER32_EXE_BYTES
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn update_backups_are_removed_but_other_files_stay() {
        assert!(is_update_backup("desktailor.exe.bak"));
        assert!(is_update_backup("desktailor_hook.dll.bak"));
        assert!(is_update_backup("desktailor_hook.dll.4242.bak"));
        assert!(is_update_backup("DESKTAILOR_HOOK32.DLL.7.BAK"));
        assert!(is_update_backup("desktailor_titlebar32.exe.bak"));
        assert!(!is_update_backup("desktailor_hook.dll.new"));
        assert!(!is_update_backup("desktailor_hook.dll.bak2"));
        assert!(!is_update_backup("desktailor_hook.dll.abc.bak"));
        assert!(!is_update_backup("desktailor_hook.dll2.bak"));
        assert!(!is_update_backup("notes.txt"));
    }

    #[test]
    fn the_support_helper_moves_beside_the_program() {
        let dir =
            std::env::temp_dir().join(format!("desktailor-support-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let support = dir.join(SUPPORT_DIR);
        std::fs::create_dir_all(&support).unwrap();
        std::fs::write(support.join(HELPER32_EXE_NAME), b"shipped helper").unwrap();
        ensure_hook_files(&dir.join("desktailor.exe"));
        assert_eq!(
            std::fs::read(dir.join(HELPER32_EXE_NAME)).unwrap(),
            b"shipped helper"
        );
        assert!(!support.join(HELPER32_EXE_NAME).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
