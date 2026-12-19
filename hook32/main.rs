//! 32-bit helper for the title bar skin. A 64-bit program cannot install a
//! window hook into a 32-bit program, so the host starts this small program
//! for each 32-bit thread. It loads the 32-bit hook DLL, installs the hook on
//! that thread, and stays alive until the host or the target program ends.
//!
//! Usage: officiumsera_titlebar32 <dll> <thread id> <host pid> <target pid>

#![windows_subsystem = "windows"]

use std::io::Write;
use std::time::Duration;

use windows::core::{s, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{
    OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetWindowsHookExW, UnhookWindowsHookEx, HOOKPROC, WH_CALLWNDPROC,
};

fn log(msg: &str) {
    let path = std::env::temp_dir().join("officiumsera-titlebar.log");
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        let _ = writeln!(f, "[helper {}] {}", std::process::id(), msg);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        return;
    }
    let dll = &args[1];
    let Ok(tid) = args[2].parse::<u32>() else {
        return;
    };
    let Ok(host_pid) = args[3].parse::<u32>() else {
        return;
    };
    let Ok(target_pid) = args[4].parse::<u32>() else {
        return;
    };
    let wide: Vec<u16> = dll.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let hmod = match LoadLibraryW(PCWSTR(wide.as_ptr())) {
            Ok(h) => h,
            Err(e) => {
                log(&format!("could not load {dll}: {e}"));
                return;
            }
        };
        let proc: HOOKPROC = std::mem::transmute(GetProcAddress(hmod, s!("hook_proc")));
        if proc.is_none() {
            log("the 32-bit hook DLL has no hook_proc");
            return;
        }
        let hinst = windows::Win32::Foundation::HINSTANCE(hmod.0);
        let hook = match SetWindowsHookExW(WH_CALLWNDPROC, proc, hinst, tid) {
            Ok(h) => h,
            Err(e) => {
                log(&format!("could not hook thread {tid} of pid {target_pid}: {e}"));
                return;
            }
        };
        log(&format!("hooked thread {tid} of pid {target_pid}"));
        let target = OpenProcess(PROCESS_SYNCHRONIZE, false, target_pid).ok();
        let host = OpenProcess(PROCESS_SYNCHRONIZE, false, host_pid).ok();
        loop {
            if let Some(h) = target {
                if WaitForSingleObject(h, 0) == WAIT_OBJECT_0 {
                    break;
                }
            }
            if let Some(h) = host {
                if WaitForSingleObject(h, 0) == WAIT_OBJECT_0 {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let _ = UnhookWindowsHookEx(hook);
        if let Some(h) = target {
            let _ = CloseHandle(h);
        }
        if let Some(h) = host {
            let _ = CloseHandle(h);
        }
    }
}
