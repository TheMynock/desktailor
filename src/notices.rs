//! Reads the notifications Windows shows in its notification panel.
//!
//! The data comes from the WinRT `UserNotificationListener`. Windows asks the
//! user once if the bar may read the notifications. When the answer is no, or
//! the API is not there, the list stays empty and the bar shows no bell.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, Once, OnceLock};

use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};
use windows::UI::Notifications::Management::{
    UserNotificationListener, UserNotificationListenerAccessStatus,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds};

static STARTED: Once = Once::new();
static COUNT: AtomicUsize = AtomicUsize::new(0);
static REVISION: AtomicU64 = AtomicU64::new(1);
static LIST: OnceLock<Mutex<Vec<Notice>>> = OnceLock::new();
static SENDER: OnceLock<Mutex<Option<Sender<Command>>>> = OnceLock::new();

/// What the bar asks the watcher to do with the notifications.
enum Command {
    Remove(u32),
    Clear,
}

/// One notification on screen now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    /// The number Windows uses to remove this notification.
    pub id: u32,
    /// The program that sent it.
    pub app: String,
    /// The first line of text.
    pub title: String,
    /// The rest of the text, joined on one line.
    pub body: String,
}

/// How many toast notifications are on screen now.
pub fn count() -> usize {
    COUNT.load(Ordering::Relaxed)
}

/// Bumped every time the list changes, so an open panel can read it again.
pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

/// The notifications on screen now, in the order Windows gives them.
pub fn list() -> Vec<Notice> {
    LIST.get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

/// Send a command to the watcher thread. It does nothing until the watcher is
/// ready and access is allowed.
fn send(command: Command) {
    let tx = SENDER
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|g| g.clone());
    if let Some(tx) = tx {
        let _ = tx.send(command);
    }
}

/// Remove one notification, by its ID.
pub fn remove(id: u32) {
    send(Command::Remove(id));
}

/// Remove every notification.
pub fn clear_all() {
    send(Command::Clear);
}

/// Start the watcher thread, once.
pub fn start() {
    STARTED.call_once(|| {
        let (tx, rx) = mpsc::channel::<Command>();
        let spawned = std::thread::Builder::new()
            .name("notifications".into())
            .spawn(move || unsafe {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
                let Ok(listener) = UserNotificationListener::Current() else {
                    return;
                };
                match listener.RequestAccessAsync() {
                    Ok(op) => match op.get() {
                        Ok(UserNotificationListenerAccessStatus::Allowed) => {}
                        _ => return,
                    },
                    Err(_) => return,
                }
                let store = LIST.get_or_init(|| Mutex::new(Vec::new()));
                let _ = SENDER.set(Mutex::new(Some(tx)));
                loop {
                    if let Ok(op) = listener.GetNotificationsAsync(NotificationKinds::Toast) {
                        if let Ok(items) = op.get() {
                            let size = items.Size().unwrap_or(0);
                            let mut next = Vec::with_capacity(size as usize);
                            for i in 0..size {
                                let Ok(un) = items.GetAt(i) else {
                                    continue;
                                };
                                let info = un.AppInfo().ok();
                                let app = info
                                    .as_ref()
                                    .and_then(|a| a.DisplayInfo().ok())
                                    .and_then(|d| d.DisplayName().ok())
                                    .map(|h| h.to_string())
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| {
                                        info.as_ref()
                                            .and_then(|a| a.AppUserModelId().ok())
                                            .map(|h| h.to_string())
                                    })
                                    .unwrap_or_default();
                                let mut texts: Vec<String> = Vec::new();
                                if let Ok(notif) = un.Notification() {
                                    if let Ok(visual) = notif.Visual() {
                                        if let Ok(binding_name) =
                                            KnownNotificationBindings::ToastGeneric()
                                        {
                                            if let Ok(binding) = visual.GetBinding(&binding_name) {
                                                if let Ok(elements) = binding.GetTextElements() {
                                                    let n = elements.Size().unwrap_or(0);
                                                    for j in 0..n {
                                                        if let Ok(t) = elements.GetAt(j) {
                                                            if let Ok(s) = t.Text() {
                                                                let s = s.to_string();
                                                                if !s.trim().is_empty() {
                                                                    texts.push(s);
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                let title = texts.first().cloned().unwrap_or_default();
                                let body = if texts.len() > 1 {
                                    texts[1..].join(" ")
                                } else {
                                    String::new()
                                };
                                let app = if app.trim().is_empty() {
                                    "Notification".to_string()
                                } else {
                                    app
                                };
                                let id = un.Id().unwrap_or(0);
                                next.push(Notice {
                                    id,
                                    app,
                                    title,
                                    body,
                                });
                            }
                            let changed = match store.lock() {
                                Ok(mut current) => {
                                    let changed = *current != next;
                                    if changed {
                                        *current = next;
                                    }
                                    changed
                                }
                                Err(_) => false,
                            };
                            COUNT.store(size as usize, Ordering::Relaxed);
                            if changed {
                                REVISION.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                    }
                    // Wait for the next check, or for the bar to remove
                    // something. A command wakes the loop at once, so the
                    // list is read again right away.
                    match rx.recv_timeout(std::time::Duration::from_secs(3)) {
                        Ok(command) => {
                            apply(&listener, store, command);
                            while let Ok(command) = rx.try_recv() {
                                apply(&listener, store, command);
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => {
                            std::thread::sleep(std::time::Duration::from_secs(3));
                        }
                    }
                }
            });
        if spawned.is_err() {
            eprintln!("notifications: could not start the watcher");
        }
    });
}

/// Remove one or all notifications with the listener.
unsafe fn apply(listener: &UserNotificationListener, store: &Mutex<Vec<Notice>>, command: Command) {
    match command {
        Command::Remove(id) => {
            let _ = listener.RemoveNotification(id);
        }
        Command::Clear => {
            let ids: Vec<u32> = store
                .lock()
                .map(|list| list.iter().map(|notice| notice.id).collect())
                .unwrap_or_default();
            // Some programs do not let a packaged listener clear everything
            // at once, so each notification is removed as well.
            let _ = listener.ClearNotifications();
            for id in ids {
                let _ = listener.RemoveNotification(id);
            }
        }
    }
}
