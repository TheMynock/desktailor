//! Minimal file logger usable from both the host and the DLL (inside target apps).
use std::io::Write;
use std::path::PathBuf;

pub fn path() -> PathBuf {
    std::env::temp_dir().join("officiumsera-titlebar.log")
}

pub fn reset() {
    let _ = std::fs::File::create(path());
}

pub fn log(msg: &str) {
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path())
    {
        let _ = writeln!(f, "[pid {}] {}", std::process::id(), msg);
    }
}
