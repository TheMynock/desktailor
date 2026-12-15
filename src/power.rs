//! Power actions for the launcher: log out, sleep, restart, shut down.
//!
//! Shutting down and restarting need the shutdown privilege, so we enable it
//! for this process first. Logging out and sleeping need no privilege.

use windows::core::{w, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LookupPrivilegeValueW, LUID_AND_ATTRIBUTES, SE_PRIVILEGE_ENABLED,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    ExitWindowsEx, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS,
    SHTDN_REASON_FLAG_PLANNED, SHTDN_REASON_MAJOR_OTHER, SHUTDOWN_REASON,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

#[derive(Clone, Copy)]
pub enum Power {
    LogOut,
    Sleep,
    Restart,
    ShutDown,
    Lock,
}

/// Reason written to the event log: "other, planned".
fn reason() -> SHUTDOWN_REASON {
    SHUTDOWN_REASON(SHTDN_REASON_MAJOR_OTHER.0 | SHTDN_REASON_FLAG_PLANNED.0)
}

pub fn run(action: Power) -> Result<(), String> {
    match action {
        Power::LogOut => exit(EWX_LOGOFF),
        Power::Sleep => {
            unsafe { SetSuspendState(false, false, false) };
            Ok(())
        }
        Power::Restart => {
            enable_shutdown_privilege();
            exit(EWX_REBOOT)
        }
        Power::ShutDown => {
            enable_shutdown_privilege();
            exit(EWX_SHUTDOWN | EWX_POWEROFF)
        }
        Power::Lock => {
            // The shell's own lock, so the lock screen behaves as it does from
            // the Start menu.
            let file = HSTRING::from("rundll32.exe");
            let params = HSTRING::from("user32.dll,LockWorkStation");
            unsafe {
                ShellExecuteW(None, w!("open"), &file, &params, None, SW_SHOWNORMAL);
            }
            Ok(())
        }
    }
}

fn exit(flags: EXIT_WINDOWS_FLAGS) -> Result<(), String> {
    unsafe { ExitWindowsEx(flags, reason()) }.map_err(|e| e.to_string())
}

/// Best effort: `ExitWindowsEx` reports the failure if this did not work.
fn enable_shutdown_privilege() {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(
            GetCurrentProcess(),
            TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY,
            &mut token,
        )
        .is_err()
        {
            return;
        }
        let mut luid = LUID::default();
        if LookupPrivilegeValueW(PCWSTR::null(), w!("SeShutdownPrivilege"), &mut luid).is_ok() {
            let state = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                Privileges: [LUID_AND_ATTRIBUTES {
                    Luid: luid,
                    Attributes: SE_PRIVILEGE_ENABLED,
                }],
            };
            let _ = AdjustTokenPrivileges(token, false, Some(&state), 0, None, None);
        }
        let _ = CloseHandle(token);
    }
}
