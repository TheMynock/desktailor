//! Screen brightness: read it and set it.
//!
//! A worker thread owns the calls, because WMI and a monitor's DDC/CI
//! interface can block. Laptop panels answer WMI (`WmiMonitorBrightness`);
//! other screens that support DDC/CI answer through the monitor's physical
//! handle. When neither answers, the command center hides the slider.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Mutex, Once, OnceLock};

use windows::core::{w, BSTR, GUID, VARIANT};
use windows::Win32::Devices::Display::{
    DestroyPhysicalMonitors, GetMonitorBrightness, GetMonitorCapabilities,
    GetPhysicalMonitorsFromHMONITOR, SetMonitorBrightness, MC_CAPS_BRIGHTNESS, PHYSICAL_MONITOR,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTOPRIMARY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemContext, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_GENERIC_FLAG_TYPE, WBEM_INFINITE,
};

/// The brightness now. `available` is false when no screen answers.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub available: bool,
    pub percent: i32,
}

enum Command {
    Refresh,
    Set(i32),
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static VERSION: AtomicU64 = AtomicU64::new(0);
static SENDER: OnceLock<Mutex<Option<Sender<Command>>>> = OnceLock::new();
static STARTED: Once = Once::new();

fn store() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

/// The last brightness read from the worker.
pub fn state() -> State {
    *store().lock().unwrap_or_else(|e| e.into_inner())
}

/// Goes up each time the state changes, so an open panel reads it again.
pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

/// Start the brightness thread, once.
pub fn start() {
    STARTED.call_once(|| {
        let (tx, rx) = mpsc::channel::<Command>();
        let _ = SENDER.set(Mutex::new(Some(tx)));
        let spawned = std::thread::Builder::new()
            .name("brightness".into())
            .spawn(move || run(rx));
        if spawned.is_err() {
            crate::warn!("brightness: could not start the brightness thread");
        }
    });
}

/// Ask the worker to read the brightness again.
pub fn refresh() {
    start();
    send(Command::Refresh);
}

/// Set the brightness, 0 to 100.
pub fn set(percent: i32) {
    start();
    send(Command::Set(percent));
}

fn send(command: Command) {
    let Some(lock) = SENDER.get() else {
        return;
    };
    let Ok(slot) = lock.lock() else {
        return;
    };
    if let Some(tx) = slot.as_ref() {
        let _ = tx.send(command);
    }
}

fn publish(state: State) {
    let changed = {
        let mut slot = store().lock().unwrap_or_else(|e| e.into_inner());
        if *slot != state {
            *slot = state;
            true
        } else {
            false
        }
    };
    if changed {
        VERSION.fetch_add(1, Ordering::Relaxed);
    }
}

/// The brightness control that answers on this machine.
enum Backend {
    None,
    Wmi(Wmi),
    Ddc(Box<Ddc>),
}

impl Backend {
    fn detect() -> Backend {
        if let Some(w) = unsafe { wmi_open() } {
            if read_wmi(&w.services).is_some() {
                return Backend::Wmi(w);
            }
        }
        if let Some(d) = unsafe { ddc_open() } {
            if read_ddc(&d).is_some() {
                return Backend::Ddc(Box::new(d));
            }
        }
        Backend::None
    }

    fn read(&self) -> Option<i32> {
        match self {
            Backend::None => None,
            Backend::Wmi(w) => read_wmi(&w.services).map(|v| v as i32),
            Backend::Ddc(d) => read_ddc(d),
        }
    }

    fn set(&self, percent: i32) {
        let percent = percent.clamp(0, 100);
        match self {
            Backend::None => {}
            Backend::Wmi(w) => {
                let _ = set_wmi(w, percent as u8);
            }
            Backend::Ddc(d) => set_ddc(d, percent),
        }
    }
}

fn read_state(backend: &Backend) -> State {
    match backend.read() {
        Some(percent) => State {
            available: true,
            percent: percent.clamp(0, 100),
        },
        None => State::default(),
    }
}

fn run(rx: mpsc::Receiver<Command>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut backend = Backend::detect();
    publish(read_state(&backend));
    while let Ok(first) = rx.recv() {
        // A slider drag sends many values: keep only the last one before
        // calling the slow WMI or DDC/CI interface.
        let mut latest: Option<i32> = None;
        let mut command = first;
        loop {
            if let Command::Set(percent) = command {
                latest = Some(percent);
            }
            match rx.try_recv() {
                Ok(next) => command = next,
                Err(_) => break,
            }
        }
        if matches!(backend, Backend::None) {
            backend = Backend::detect();
        }
        if let Some(percent) = latest {
            backend.set(percent);
        }
        publish(read_state(&backend));
    }
}

/// A laptop panel that WMI can set.
struct Wmi {
    services: IWbemServices,
    /// The full object path of the panel's method object.
    path: BSTR,
    /// The class that holds the method, for its input arguments.
    class: IWbemClassObject,
}

unsafe fn wmi_open() -> Option<Wmi> {
    const CLSID_WBEM_LOCATOR: GUID = GUID::from_u128(0x4590f811_1d3a_11d0_891f_00aa004b2e24);
    let locator: IWbemLocator =
        CoCreateInstance(&CLSID_WBEM_LOCATOR, None, CLSCTX_INPROC_SERVER).ok()?;
    let services = locator
        .ConnectServer(
            &BSTR::from("ROOT\\WMI"),
            &BSTR::new(),
            &BSTR::new(),
            &BSTR::new(),
            0,
            &BSTR::new(),
            None::<&IWbemContext>,
        )
        .ok()?;
    let mut class: Option<IWbemClassObject> = None;
    services
        .GetObject(
            &BSTR::from("WmiMonitorBrightnessMethods"),
            WBEM_GENERIC_FLAG_TYPE(0),
            None::<&IWbemContext>,
            Some(&mut class as *mut Option<IWbemClassObject>),
            None,
        )
        .ok()?;
    let class = class?;
    let query = services
        .ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT * FROM WmiMonitorBrightnessMethods"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None::<&IWbemContext>,
        )
        .ok()?;
    let mut objects = [None];
    let mut returned = 0u32;
    if query
        .Next(WBEM_INFINITE, &mut objects, &mut returned)
        .is_err()
        || returned == 0
    {
        return None;
    }
    let object = objects[0].take()?;
    let mut value = VARIANT::default();
    object
        .Get(w!("__PATH"), 0, &mut value, None, None)
        .ok()?;
    let path = BSTR::try_from(&value).ok()?.to_string();
    let path = path.trim().to_string();
    if path.is_empty() {
        return None;
    }
    Some(Wmi {
        services,
        path: BSTR::from(path),
        class,
    })
}

/// The brightness WMI reports for the first panel, 0 to 100.
fn read_wmi(services: &IWbemServices) -> Option<u8> {
    unsafe {
        let query = services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None::<&IWbemContext>,
            )
            .ok()?;
        let mut objects = [None];
        let mut returned = 0u32;
        if query
            .Next(WBEM_INFINITE, &mut objects, &mut returned)
            .is_err()
            || returned == 0
        {
            return None;
        }
        let object = objects[0].take()?;
        let mut value = VARIANT::default();
        object
            .Get(w!("CurrentBrightness"), 0, &mut value, None, None)
            .ok()?;
        i32::try_from(&value).ok().map(|v| v.clamp(0, 100) as u8)
    }
}

/// Call `WmiSetBrightness(Timeout, Brightness)` on the panel.
fn set_wmi(w: &Wmi, percent: u8) -> Option<()> {
    unsafe {
        let mut in_sig: Option<IWbemClassObject> = None;
        w.class
            .GetMethod(w!("WmiSetBrightness"), 0, &mut in_sig, std::ptr::null_mut())
            .ok()?;
        let in_sig = in_sig?;
        let instance = in_sig.SpawnInstance(0).ok()?;
        let timeout = VARIANT::from(0u32);
        let brightness = VARIANT::from(percent);
        instance.Put(w!("Timeout"), 0, &timeout, 0).ok()?;
        instance.Put(w!("Brightness"), 0, &brightness, 0).ok()?;
        w.services
            .ExecMethod(
                &w.path,
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None::<&IWbemContext>,
                &instance,
                None,
                None,
            )
            .ok()?;
        Some(())
    }
}

/// A monitor that answers brightness over DDC/CI.
struct Ddc {
    monitor: PHYSICAL_MONITOR,
}

impl Drop for Ddc {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyPhysicalMonitors(std::slice::from_ref(&self.monitor));
        }
    }
}

unsafe fn ddc_open() -> Option<Ddc> {
    let hmon = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
    let mut monitors: [PHYSICAL_MONITOR; 1] = std::mem::zeroed();
    GetPhysicalMonitorsFromHMONITOR(hmon, &mut monitors).ok()?;
    let monitor = monitors[0];
    let mut caps = 0u32;
    let mut temps = 0u32;
    if GetMonitorCapabilities(monitor.hPhysicalMonitor, &mut caps, &mut temps) == 0
        || caps & MC_CAPS_BRIGHTNESS == 0
    {
        let _ = DestroyPhysicalMonitors(&monitors);
        return None;
    }
    let ddc = Ddc { monitor };
    read_ddc(&ddc)?;
    Some(ddc)
}

/// Read the monitor's brightness as a percentage of its own range.
fn read_ddc(d: &Ddc) -> Option<i32> {
    let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
    unsafe { GetMonitorBrightness(d.monitor.hPhysicalMonitor, &mut min, &mut cur, &mut max) };
    if max <= min {
        return None;
    }
    let fraction = (cur.saturating_sub(min)) as f32 / (max - min) as f32;
    Some((fraction * 100.0).round() as i32)
}

/// Set the monitor's brightness as a percentage of its own range.
fn set_ddc(d: &Ddc, percent: i32) {
    let (mut min, mut cur, mut max) = (0u32, 0u32, 0u32);
    unsafe {
        if GetMonitorBrightness(d.monitor.hPhysicalMonitor, &mut min, &mut cur, &mut max) == 0
            || max <= min
        {
            return;
        }
        let target = min + ((percent.clamp(0, 100) as f32 / 100.0) * (max - min) as f32).round() as u32;
        let _ = SetMonitorBrightness(d.monitor.hPhysicalMonitor, target);
    }
}
