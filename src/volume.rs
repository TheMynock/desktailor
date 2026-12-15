//! The Windows volume: read it, set it, and mute it.
//!
//! Everything here runs on the UI thread, so the COM pointer lives in a
//! thread-local and is made once. COM is started in `main`, before any module.

use std::cell::RefCell;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};

use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};

thread_local! {
    /// The volume of the default output device, made on first use.
    static ENDPOINT: RefCell<Option<IAudioEndpointVolume>> =
        const { RefCell::new(None) };
}

/// How many bars show the volume module. The wheel changes the volume while at
/// least one does.
static USERS: AtomicUsize = AtomicUsize::new(0);
/// Percent one notch of the wheel changes.
static STEPS: AtomicI32 = AtomicI32::new(1);
/// Goes up each time the volume changes. Every bar that shows the module
/// reads the new value, so two bars never show different numbers.
static VERSION: AtomicU64 = AtomicU64::new(0);

/// One more bar shows the volume module.
pub fn add_user() {
    USERS.fetch_add(1, Ordering::SeqCst);
}

/// One fewer bar shows the volume module.
pub fn remove_user() {
    USERS.fetch_sub(1, Ordering::SeqCst);
}

/// True when a wheel notch over a bar changes the volume.
pub fn wheel_in_use() -> bool {
    USERS.load(Ordering::SeqCst) > 0
}

/// How much one notch of the wheel changes the volume, in percent.
pub fn set_steps(steps: i32) {
    STEPS.store(steps.clamp(1, 10), Ordering::SeqCst);
}

/// The volume's version. A module reads the volume again when it changes.
pub fn version() -> u64 {
    VERSION.load(Ordering::SeqCst)
}

/// One wheel notch: `notches` is 1 up, -1 down.
pub fn nudge(notches: i32) {
    let Some(now) = percent() else {
        return;
    };
    set_percent(now + STEPS.load(Ordering::SeqCst) * notches);
}

/// The volume, 0 to 100.
pub fn percent() -> Option<i32> {
    let volume = endpoint()?;
    unsafe { volume.GetMasterVolumeLevelScalar() }
        .ok()
        .map(|level| (level * 100.0).round() as i32)
}

/// True while the output is muted.
pub fn muted() -> Option<bool> {
    let volume = endpoint()?;
    unsafe { volume.GetMute() }.ok().map(|m| m.as_bool())
}

pub fn set_percent(percent: i32) {
    let Some(volume) = endpoint() else {
        return;
    };
    let level = percent.clamp(0, 100) as f32 / 100.0;
    unsafe {
        let _ = volume.SetMasterVolumeLevelScalar(level, std::ptr::null());
    }
    VERSION.fetch_add(1, Ordering::SeqCst);
}

pub fn set_muted(muted: bool) {
    let Some(volume) = endpoint() else {
        return;
    };
    unsafe {
        let _ = volume.SetMute(muted, std::ptr::null());
    }
    VERSION.fetch_add(1, Ordering::SeqCst);
}

fn endpoint() -> Option<IAudioEndpointVolume> {
    ENDPOINT.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            *slot = make_endpoint().ok();
        }
        slot.clone()
    })
}

fn make_endpoint() -> windows::core::Result<IAudioEndpointVolume> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)?;
        device.Activate(CLSCTX_ALL, None)
    }
}
