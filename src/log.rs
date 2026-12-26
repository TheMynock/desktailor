//! The log file: the few lines that matter when something fails.
//!
//! A bar started from the Run key or the Start menu has no console, so a
//! message printed to it is lost. Warnings and errors also go to
//! `desktailor.log` beside `config.toml`. Nothing else is written: a bar that
//! works writes nothing, so the disk is rarely touched.
//!
//! The file is capped. A file larger than 256 KB becomes `desktailor.log.1`
//! (one old file only) and a new file starts, so the log never grows without
//! limit.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::core::{w, HSTRING};
use windows::Win32::System::SystemInformation::{
    GetLocalTime, GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// The log rolls over at this size.
const MAX_BYTES: u64 = 256 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

/// The log file, beside the config file.
pub fn log_path() -> PathBuf {
    crate::config::config_path().with_file_name("desktailor.log")
}

/// Open the log file in the program Windows keeps for `.log` files. An empty
/// file is made first, so the first open is never a "not found" box.
pub fn open_log() -> Result<(), String> {
    let path = log_path();
    if !path.exists() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::File::create(&path);
    }
    let file = HSTRING::from(path.as_os_str());
    let rc = unsafe { ShellExecuteW(None, w!("open"), &file, None, None, SW_SHOWNORMAL) };
    if rc.0 as isize <= 32 {
        Err(format!("could not open {}", path.display()))
    } else {
        Ok(())
    }
}

/// A short block of system facts for a bug report: the program version, the
/// processor, the memory and the paths of the config and the log.
pub fn system_info() -> String {
    let mut sys = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut sys) };
    // The architecture sits in a union that GetSystemInfo fills in.
    let arch_code = unsafe { sys.Anonymous.Anonymous.wProcessorArchitecture.0 };
    let arch = match arch_code {
        0 => "x86",
        5 => "ARM",
        9 => "x64",
        12 => "ARM64",
        _ => "unknown",
    };
    let mut mem = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let ram_gb = if unsafe { GlobalMemoryStatusEx(&mut mem) }.is_ok() {
        mem.ullTotalPhys as f64 / (1024.0 * 1024.0 * 1024.0)
    } else {
        0.0
    };
    format!(
        "Desktailor {}\nProcessor: {arch} · {} logical processors\nMemory: {:.1} GB\nConfig: {}\nLog: {}",
        crate::update::current_version(),
        sys.dwNumberOfProcessors,
        ram_gb,
        crate::config::config_path().display(),
        log_path().display()
    )
}

/// Write one line to the console and to the log file.
pub fn warn(line: &str) {
    eprintln!("{line}");
    // One writer at a time: the UI thread and a module can both fail at once.
    let _guard = LOCK.lock();
    let path = log_path();
    if std::fs::metadata(&path)
        .map(|m| m.len() > MAX_BYTES)
        .unwrap_or(false)
    {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path);
    let Ok(mut file) = file else {
        return;
    };
    let t = unsafe { GetLocalTime() };
    let _ = writeln!(
        file,
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} {line}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    );
}

/// Write one line to the log file: `crate::warn!("could not save: {e}")`.
#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => {
        $crate::log::warn(&format!($($arg)*))
    };
}
