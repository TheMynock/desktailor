//! The log file: the few lines that matter when something fails.
//!
//! A bar started from the Run key or the Start menu has no console, so a
//! message printed to it is lost. Warnings and errors also go to
//! `officiumsera.log` beside `config.toml`. Nothing else is written: a bar that
//! works writes nothing, so the disk is rarely touched.
//!
//! The file is capped. A file larger than 256 KB becomes `officiumsera.log.1`
//! (one old file only) and a new file starts, so the log never grows without
//! limit.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use windows::Win32::System::SystemInformation::GetLocalTime;

/// The log rolls over at this size.
const MAX_BYTES: u64 = 256 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

/// The log file, beside the config file.
fn path() -> PathBuf {
    crate::config::config_path().with_file_name("officiumsera.log")
}

/// Write one line to the console and to the log file.
pub fn warn(line: &str) {
    eprintln!("{line}");
    // One writer at a time: the UI thread and a module can both fail at once.
    let _guard = LOCK.lock();
    let path = path();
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
