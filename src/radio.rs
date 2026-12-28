//! Wi-Fi and Bluetooth radios: read their state and switch them on or off.
//!
//! The WinRT Radio API runs on a thread of its own, because its calls block
//! and can wait for the radio service. The command center reads the last
//! state here and asks the thread to switch a radio.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Mutex, Once, OnceLock};

use windows::Devices::Radios::{Radio, RadioKind, RadioState};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

/// A radio kind the command center shows.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Wifi,
    Bluetooth,
}

/// The state of both radios. `None` means the radio is not there: no
/// hardware, or the radio service is off.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct State {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
}

enum Command {
    Refresh,
    Toggle(Kind),
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static VERSION: AtomicU64 = AtomicU64::new(0);
static SENDER: OnceLock<Mutex<Option<SyncSender<Command>>>> = OnceLock::new();
static STARTED: Once = Once::new();

fn store() -> &'static Mutex<State> {
    STATE.get_or_init(|| Mutex::new(State::default()))
}

/// The last state read from the radios.
pub fn state() -> State {
    *store().lock().unwrap_or_else(|e| e.into_inner())
}

/// Goes up each time the state changes, so an open panel reads it again.
pub fn version() -> u64 {
    VERSION.load(Ordering::Relaxed)
}

/// Start the radio thread, once.
pub fn start() {
    STARTED.call_once(|| {
        let (tx, rx) = mpsc::sync_channel::<Command>(16);
        let _ = SENDER.set(Mutex::new(Some(tx)));
        let spawned = std::thread::Builder::new()
            .name("radios".into())
            .spawn(move || {
                unsafe {
                    let _ = RoInitialize(RO_INIT_MULTITHREADED);
                }
                publish(read());
                while let Ok(command) = rx.recv() {
                    match command {
                        Command::Refresh => {}
                        Command::Toggle(kind) => toggle_now(kind),
                    }
                    publish(read());
                }
            });
        if spawned.is_err() {
            crate::warn!("radio: could not start the radio thread");
        }
    });
}

/// Ask the radio thread to read both radios again.
pub fn refresh() {
    start();
    send(Command::Refresh);
}

/// Switch a radio on when it is off, or off when it is on.
pub fn toggle(kind: Kind) {
    start();
    send(Command::Toggle(kind));
}

fn send(command: Command) {
    let Some(lock) = SENDER.get() else {
        return;
    };
    let Ok(slot) = lock.lock() else {
        return;
    };
    if let Some(tx) = slot.as_ref() {
        // A full queue means the radio service is slow: a refresh can wait,
        // and a toggle reads the state again when the service answers.
        let _ = tx.try_send(command);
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

/// Read both radios. A radio that Windows does not list stays `None`.
fn read() -> State {
    let mut out = State::default();
    let Ok(op) = Radio::GetRadiosAsync() else {
        return out;
    };
    let Ok(radios) = op.get() else {
        return out;
    };
    let count = radios.Size().unwrap_or(0);
    for i in 0..count {
        let Ok(radio) = radios.GetAt(i) else {
            continue;
        };
        let on = matches!(radio.State(), Ok(RadioState::On));
        if matches!(radio.Kind(), Ok(RadioKind::WiFi)) && out.wifi.is_none() {
            out.wifi = Some(on);
        } else if matches!(radio.Kind(), Ok(RadioKind::Bluetooth)) && out.bluetooth.is_none() {
            out.bluetooth = Some(on);
        }
    }
    out
}

/// Switch the first radio of `kind` to the other state and wait for Windows
/// to answer.
fn toggle_now(kind: Kind) {
    let Ok(op) = Radio::GetRadiosAsync() else {
        return;
    };
    let Ok(radios) = op.get() else {
        return;
    };
    let count = radios.Size().unwrap_or(0);
    for i in 0..count {
        let Ok(radio) = radios.GetAt(i) else {
            continue;
        };
        let found = match kind {
            Kind::Wifi => matches!(radio.Kind(), Ok(RadioKind::WiFi)),
            Kind::Bluetooth => matches!(radio.Kind(), Ok(RadioKind::Bluetooth)),
        };
        if !found {
            continue;
        }
        let target = if matches!(radio.State(), Ok(RadioState::On)) {
            RadioState::Off
        } else {
            RadioState::On
        };
        if let Ok(op) = radio.SetStateAsync(target) {
            let _ = op.get();
        }
        return;
    }
}
