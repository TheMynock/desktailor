//! The Windows volume: read it, set it, and mute it.
//!
//! Everything here runs on the UI thread, so the COM pointer lives in a
//! thread-local and is made once. COM is started in `main`, before any module.

use std::cell::RefCell;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering};

use std::ffi::c_void;

use windows::core::{Interface, HRESULT, PCWSTR};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eMultimedia, eRender, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL, STGM_READ};
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, PROPERTYKEY};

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

/// PKEY_Device_FriendlyName: {a45c254e-df1c-4efd-8020-67d146a850e0}, 14.
const PKEY_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
    fmtid: windows::core::GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
    pid: 14,
};

/// One sound output Windows can play to.
#[derive(Clone, PartialEq, Eq)]
pub struct Output {
    /// The endpoint id Windows uses to name the device.
    pub id: String,
    /// The name Windows shows in its sound settings.
    pub name: String,
    /// True for the output sounds play to now.
    pub default: bool,
}

/// The active sound outputs, with the default one marked.
pub fn outputs() -> Vec<Output> {
    let mut out = Vec::new();
    unsafe {
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(
            &MMDeviceEnumerator,
            None,
            CLSCTX_ALL,
        ) else {
            return out;
        };
        let default_id = enumerator
            .GetDefaultAudioEndpoint(eRender, eMultimedia)
            .and_then(|device| device.GetId())
            .map(crate::jumplist::take_string)
            .unwrap_or_default();
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else {
            return out;
        };
        let count = collection.GetCount().unwrap_or(0);
        for i in 0..count {
            let Ok(device) = collection.Item(i) else {
                continue;
            };
            let Ok(raw_id) = device.GetId() else {
                continue;
            };
            let id = crate::jumplist::take_string(raw_id);
            if id.is_empty() {
                continue;
            }
            let name = device
                .OpenPropertyStore(STGM_READ)
                .ok()
                .and_then(|store: IPropertyStore| store.GetValue(&PKEY_FRIENDLY_NAME).ok())
                .and_then(|value| PropVariantToStringAlloc(&value).ok())
                .map(crate::jumplist::take_string)
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| format!("Output {}", out.len() + 1));
            let default = !default_id.is_empty() && id == default_id;
            out.push(Output { id, name, default });
        }
    }
    out
}

/// Make the output `id` the default for games, multimedia and calls. Returns
/// true when Windows accepted it.
pub fn set_output(id: &str) -> bool {
    const CLSID_POLICY_CONFIG: windows::core::GUID =
        windows::core::GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
    const IID_POLICY_CONFIG: windows::core::GUID =
        windows::core::GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
    const CLSID_POLICY_CONFIG_VISTA: windows::core::GUID =
        windows::core::GUID::from_u128(0x294935ce_f637_4e7c_a41b_ab255460b862);
    const IID_POLICY_CONFIG_VISTA: windows::core::GUID =
        windows::core::GUID::from_u128(0x568b9108_44bf_40b4_9006_86afe5b5a620);
    if id.is_empty() {
        return false;
    }
    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    // The undocumented PolicyConfig interface Windows uses for the default
    // output. Windows builds differ: ask for the interface first, so a class
    // that does not offer it is skipped instead of calling another method.
    // IPolicyConfig has SetDefaultEndpoint at slot 13; the Vista interface
    // has no ResetDeviceFormat, so its slot is 12.
    let any = unsafe {
        set_default_endpoint(
            &CLSID_POLICY_CONFIG,
            &IID_POLICY_CONFIG,
            13,
            &wide,
        ) || set_default_endpoint(
            &CLSID_POLICY_CONFIG_VISTA,
            &IID_POLICY_CONFIG_VISTA,
            12,
            &wide,
        )
    };
    if any {
        // The cached endpoint belonged to the old default output.
        ENDPOINT.with(|slot| *slot.borrow_mut() = None);
        VERSION.fetch_add(1, Ordering::SeqCst);
    }
    any
}

type QueryInterfaceFn = unsafe extern "system" fn(*mut c_void, *const windows::core::GUID, *mut *mut c_void) -> HRESULT;
type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
type SetDefaultEndpointFn = unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT;

/// Make the output the default for each role through one PolicyConfig class
/// and interface pair. Returns false when Windows does not offer that pair.
unsafe fn set_default_endpoint(
    clsid: &windows::core::GUID,
    iid: &windows::core::GUID,
    slot: usize,
    wide: &[u16],
) -> bool {
    let Ok(base) = CoCreateInstance::<_, windows::core::IUnknown>(clsid, None, CLSCTX_ALL) else {
        return false;
    };
    let base_raw = base.as_raw();
    let base_table = *(base_raw as *const *const *const c_void);
    let query: QueryInterfaceFn = std::mem::transmute(*base_table);
    let mut raw: *mut c_void = std::ptr::null_mut();
    if query(base_raw, iid, &mut raw).is_err() || raw.is_null() {
        return false;
    }
    let table = *(raw as *const *const *const c_void);
    let set_default: SetDefaultEndpointFn = std::mem::transmute(*table.add(slot));
    // eConsole, eMultimedia and eCommunications, so every kind of sound moves.
    let mut any = false;
    for role in [0i32, 1, 2] {
        if set_default(raw, PCWSTR(wide.as_ptr()), role).is_ok() {
            any = true;
        }
    }
    let release: ReleaseFn = std::mem::transmute(*table.add(2));
    release(raw);
    any
}
