//! Window messages the host sends to target windows. They are seen by the
//! WH_CALLWNDPROC hook inside the target process.

use std::sync::OnceLock;
use windows::core::w;
use windows::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;

/// Sent to a skinned window. The hook's own window procedure answers with
/// this value, so the host knows the skin is still in the window's chain.
pub const PROBE_MAGIC: isize = 0x5B11_5B12;

pub struct Msgs {
    pub attach: u32,
    pub detach: u32,
    pub refresh: u32,
    pub probe: u32,
}

pub fn msgs() -> &'static Msgs {
    static M: OnceLock<Msgs> = OnceLock::new();
    M.get_or_init(|| unsafe {
        Msgs {
            attach: RegisterWindowMessageW(w!("Officiumsera.TitleBar.Attach")),
            detach: RegisterWindowMessageW(w!("Officiumsera.TitleBar.Detach")),
            refresh: RegisterWindowMessageW(w!("Officiumsera.TitleBar.Refresh")),
            probe: RegisterWindowMessageW(w!("Officiumsera.TitleBar.Probe")),
        }
    })
}
