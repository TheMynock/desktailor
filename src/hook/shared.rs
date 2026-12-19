//! Tiny shared-memory block: the host writes settings, hooked processes read
//! them. `host_pid` lets the DLL notice that the host died and detach itself.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicIsize, AtomicPtr, AtomicU32, Ordering};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_TIMEOUT};
use windows::Win32::System::Memory::*;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};

#[repr(C)]
pub struct Shared {
    pub host_pid: AtomicU32,
    pub skin: AtomicU32,
    /// 1 = keep Windows' own frame geometry (fat caption), only repaint it.
    pub native_layout: AtomicU32,
}

fn name() -> PCWSTR {
    w!("Local\\OfficiumseraTitleBarShared")
}

// ---------- host side ----------

pub unsafe fn create() -> Option<&'static Shared> {
    let h = CreateFileMappingW(
        INVALID_HANDLE_VALUE,
        None,
        PAGE_READWRITE,
        0,
        size_of::<Shared>() as u32,
        name(),
    )
    .ok()?; // handle intentionally leaked: keeps the section alive
    let v = MapViewOfFile(h, FILE_MAP_ALL_ACCESS, 0, 0, size_of::<Shared>());
    if v.Value.is_null() {
        return None;
    }
    let p = v.Value as *const Shared;
    (*p).host_pid.store(GetCurrentProcessId(), Ordering::SeqCst);
    Some(&*p)
}

// ---------- DLL side ----------

static VIEW: AtomicPtr<Shared> = AtomicPtr::new(null_mut());
static HPROC: AtomicIsize = AtomicIsize::new(0);
static HPID: AtomicU32 = AtomicU32::new(0);

unsafe fn view() -> Option<&'static Shared> {
    let mut p = VIEW.load(Ordering::Acquire);
    if p.is_null() {
        let h = OpenFileMappingW(FILE_MAP_READ.0, false, name()).ok()?;
        let v = MapViewOfFile(h, FILE_MAP_READ, 0, 0, size_of::<Shared>());
        if v.Value.is_null() {
            return None;
        }
        p = v.Value as *mut Shared;
        VIEW.store(p, Ordering::Release);
    }
    Some(&*p)
}

/// (skin index, native_layout)
pub fn read() -> (usize, bool) {
    unsafe {
        match view() {
            Some(s) => (
                s.skin.load(Ordering::Relaxed) as usize,
                s.native_layout.load(Ordering::Relaxed) != 0,
            ),
            None => (0, false),
        }
    }
}

/// True while the host process is still running.
pub unsafe fn host_alive() -> bool {
    let Some(v) = view() else { return false };
    let pid = v.host_pid.load(Ordering::SeqCst);
    if pid == 0 {
        return false;
    }
    if HPID.load(Ordering::SeqCst) != pid {
        // New host instance (or first call): (re)open its process handle.
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else {
            return false;
        };
        let old = HPROC.swap(h.0 as isize, Ordering::SeqCst);
        if old != 0 {
            let _ = CloseHandle(HANDLE(old as *mut c_void));
        }
        HPID.store(pid, Ordering::SeqCst);
    }
    let h = HANDLE(HPROC.load(Ordering::SeqCst) as *mut c_void);
    WaitForSingleObject(h, 0) == WAIT_TIMEOUT
}
