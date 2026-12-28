//! The Windows media session: the song and the buttons of the active media
//! app, for example a radio web page in a browser or a desktop player.
//!
//! The apps publish their playback to the Windows media controls (the media
//! card and the keyboard media keys). One worker thread owns every Windows
//! Runtime call: it watches the current session and sends the bar's button
//! presses back to it. The bar reads only the snapshot below.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows::core::{Interface, PWSTR};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionMediaProperties,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::Storage::Streams::{DataReader, IInputStream};
use windows::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId};

/// How often the worker reads the session, in milliseconds.
const POLL_MS: u64 = 400;
/// The largest song picture the worker reads, in bytes.
const MAX_ART: u64 = 8 * 1024 * 1024;

/// What the bar shows about the Windows media session.
#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub has_track: bool,
    /// The buttons the session offers: previous, play or pause, next.
    pub can_prev: bool,
    pub can_toggle: bool,
    pub can_next: bool,
    /// The song's identity: it changes when the song's words change.
    pub key: String,
    /// The song picture, as the bytes the app gave Windows.
    pub artwork: Option<Arc<Vec<u8>>>,
    /// How far the song has played and its length, in seconds; 0 when unknown.
    pub position: f64,
    pub duration: f64,
    /// Goes up on every change, so a module can skip updates it has drawn.
    pub version: u64,
}

impl Snapshot {
    /// The artist, song and album, with "---" where a field is empty.
    pub fn fields(&self) -> (String, String, String) {
        let dash = |s: &str| {
            let s = s.trim();
            if s.is_empty() {
                "---".to_string()
            } else {
                s.to_string()
            }
        };
        (dash(&self.artist), dash(&self.title), dash(&self.album))
    }
}

/// A button the bar sent to the session.
#[derive(Clone, Copy)]
enum Cmd {
    Toggle,
    Next,
    Prev,
    Stop,
    /// Move to a position in the song, in 100 nanosecond units.
    Seek(i64),
}

static SNAPSHOT: Mutex<Option<Snapshot>> = Mutex::new(None);
static SENDER: Mutex<Option<Sender<Cmd>>> = Mutex::new(None);
static STARTED: AtomicBool = AtomicBool::new(false);

/// Start the worker thread once. Safe to call more than once.
pub fn start() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let (tx, rx) = mpsc::channel::<Cmd>();
    *SENDER.lock().unwrap_or_else(|e| e.into_inner()) = Some(tx);
    std::thread::spawn(move || run(rx));
}

/// What the Windows media session shows now. Empty when nothing plays.
pub fn view() -> Snapshot {
    SNAPSHOT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .unwrap_or_default()
}

pub fn toggle() {
    send(Cmd::Toggle);
}

pub fn next() {
    send(Cmd::Next);
}

pub fn prev() {
    send(Cmd::Prev);
}

pub fn stop() {
    send(Cmd::Stop);
}

/// Move to `seconds` in the song. The session ignores it when the app does
/// not offer a position.
pub fn seek(seconds: f64) {
    let ticks = (seconds.max(0.0) * 10_000_000.0).round() as i64;
    send(Cmd::Seek(ticks));
}

fn send(cmd: Cmd) {
    start();
    let guard = SENDER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(tx) = guard.as_ref() {
        let _ = tx.send(cmd);
    }
}

fn run(rx: mpsc::Receiver<Cmd>) {
    // The Windows Runtime must be set up on this thread.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let Ok(manager) =
        GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|op| op.get())
    else {
        return;
    };
    // The last app id and whether it is Firefox or a fork. The lookup walks
    // the windows, so it runs only when the app changes.
    let mut firefox_cache: Option<(String, bool)> = None;
    loop {
        poll(&manager, &mut firefox_cache);
        match rx.recv_timeout(Duration::from_millis(POLL_MS)) {
            // Read the new state at once after a button press.
            Ok(cmd) => send_cmd(&manager, cmd),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// True when the session says it is playing.
fn is_playing(session: &GlobalSystemMediaTransportControlsSession) -> bool {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .is_ok_and(|status| status == PlaybackStatus::Playing)
}

/// The session to follow: the current one while it plays, otherwise any
/// session that plays, otherwise the current one, otherwise the first one.
fn pick(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let current = manager.GetCurrentSession().ok();
    if let Some(session) = &current {
        if is_playing(session) {
            return Some(session.clone());
        }
    }
    let mut first = None;
    if let Ok(list) = manager.GetSessions() {
        for i in 0..list.Size().unwrap_or(0) {
            if let Ok(session) = list.GetAt(i) {
                if is_playing(&session) {
                    return Some(session);
                }
                if first.is_none() {
                    first = Some(session);
                }
            }
        }
    }
    current.or(first)
}

fn word(value: windows::core::Result<windows::core::HSTRING>) -> String {
    value
        .map(|s| s.to_string_lossy().trim().to_string())
        .unwrap_or_default()
}

/// The exe name of a window's process, in lowercase.
fn exe_of_window(hwnd: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(process);
        if ok.is_err() || len == 0 {
            return None;
        }
        let path = String::from_utf16_lossy(&buf[..(len as usize).min(buf.len())]);
        path.rsplit('\\').next().map(|s| s.to_ascii_lowercase())
    }
}

/// True for Firefox and its forks.
fn is_firefox_exe(exe: &str) -> bool {
    [
        "firefox",
        "floorp",
        "librewolf",
        "waterfox",
        "mullvad",
        "zen",
        "mercury",
    ]
    .iter()
    .any(|name| exe.contains(name))
}

/// True when the app behind `app_id` is Firefox or one of its forks. Firefox
/// sets a hashed AppUserModelID, so the exe comes from a window with the same
/// ID.
fn app_is_firefox(app_id: &str) -> bool {
    struct Search<'a> {
        id: &'a str,
        exe: Option<String>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lp: LPARAM) -> BOOL {
        let search = &mut *(lp.0 as *mut Search);
        if search.exe.is_some() {
            return BOOL(0);
        }
        let Some(aumid) = crate::jumplist::window_aumid(hwnd.0 as isize) else {
            return BOOL(1);
        };
        if !aumid.eq_ignore_ascii_case(search.id) {
            return BOOL(1);
        }
        if let Some(exe) = exe_of_window(hwnd) {
            search.exe = Some(exe);
            return BOOL(0);
        }
        BOOL(1)
    }
    if app_id.is_empty() {
        return false;
    }
    let mut search = Search {
        id: app_id,
        exe: None,
    };
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)) };
    search.exe.is_some_and(|exe| is_firefox_exe(&exe))
}

/// Read the session and put its state in the snapshot.
fn poll(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
    firefox_cache: &mut Option<(String, bool)>,
) {
    let Some(session) = pick(manager) else {
        clear();
        return;
    };
    let info = session.GetPlaybackInfo().ok();
    let playing = info.as_ref().is_some_and(|info| {
        info.PlaybackStatus()
            .is_ok_and(|status| status == PlaybackStatus::Playing)
    });
    let controls = info.as_ref().and_then(|info| info.Controls().ok());
    let can_prev = controls
        .as_ref()
        .and_then(|c| c.IsPreviousEnabled().ok())
        .unwrap_or(false);
    let can_next = controls
        .as_ref()
        .and_then(|c| c.IsNextEnabled().ok())
        .unwrap_or(false);
    let can_toggle = match (&controls, playing) {
        (Some(c), true) => c.IsPauseEnabled().unwrap_or(true),
        (Some(c), false) => c.IsPlayEnabled().unwrap_or(true),
        (None, _) => false,
    };
    let app_id = session
        .SourceAppUserModelId()
        .map(|id| id.to_string_lossy().to_string())
        .unwrap_or_default();
    let firefox = match firefox_cache {
        Some((cached, is)) if *cached == app_id => *is,
        _ => {
            let is = app_is_firefox(&app_id);
            *firefox_cache = Some((app_id, is));
            is
        }
    };
    let props = session
        .TryGetMediaPropertiesAsync()
        .and_then(|op| op.get())
        .ok();
    let (title, artist, album) = match &props {
        Some(props) => (
            word(props.Title()),
            word(props.Artist()),
            word(props.AlbumTitle()),
        ),
        None => (String::new(), String::new(), String::new()),
    };
    let has_track = !title.is_empty() || !artist.is_empty();
    let (position, duration) = match session.GetTimelineProperties() {
        Ok(tl) => timeline(&tl, playing),
        Err(_) => (0.0, 0.0),
    };
    let key = format!("{title}\u{1}{artist}\u{1}{album}");
    // Read the old snapshot, then the picture, outside the lock: the bar
    // reads the snapshot on the UI thread.
    let prev = view();
    let fresh = has_track && key != prev.key;
    let mut artwork = if !has_track {
        None
    } else if fresh {
        props.as_ref().and_then(artwork_bytes).map(Arc::new)
    } else if key == prev.key {
        prev.artwork.clone()
    } else {
        None
    };
    // Firefox and its forks keep the previous page's picture in the Windows
    // media controls when a new page sets no artwork. A page with only a
    // title and no artist or album (for example a Pandora station) has no
    // picture of its own. A new song with a different artist but exactly the
    // same picture is the old picture too. Show no cover in both cases.
    if fresh && firefox {
        let no_art = artist.is_empty() && album.is_empty();
        let same_picture = match (&artwork, &prev.artwork) {
            (Some(new), Some(old)) => new.as_slice() == old.as_slice() && artist != prev.artist,
            _ => false,
        };
        if no_art || same_picture {
            artwork = None;
        }
    }
    let changed = prev.title != title
        || prev.artist != artist
        || prev.album != album
        || prev.playing != playing
        || prev.has_track != has_track
        || prev.can_prev != can_prev
        || prev.can_toggle != can_toggle
        || prev.can_next != can_next
        || prev.key != key
        || fresh;
    let snapshot = Snapshot {
        title,
        artist,
        album,
        playing,
        has_track,
        can_prev,
        can_toggle,
        can_next,
        key,
        artwork,
        position,
        duration,
        version: if changed {
            prev.version.wrapping_add(1)
        } else {
            prev.version
        },
    };
    *SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner()) = Some(snapshot);
}

/// The played part and length of the song, from the session timeline. The
/// position only counts up while the song plays.
fn timeline(
    tl: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionTimelineProperties,
    playing: bool,
) -> (f64, f64) {
    let ticks = |v: windows::core::Result<windows::Foundation::TimeSpan>| {
        v.map(|t| t.Duration).unwrap_or(0) as f64 / 10_000_000.0
    };
    let start = ticks(tl.StartTime());
    let end = ticks(tl.EndTime());
    let mut pos = ticks(tl.Position());
    let dur = end - start;
    if dur <= 0.0 {
        return (0.0, 0.0);
    }
    if playing {
        if let Ok(updated) = tl.LastUpdatedTime() {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as i64 / 100 + 116_444_736_000_000_000)
                .unwrap_or(0);
            let elapsed = (now - updated.UniversalTime).max(0) as f64 / 10_000_000.0;
            pos += elapsed;
        }
    }
    (pos.clamp(0.0, dur), dur)
}

/// No session: keep the old version, so the bar clears the song once.
fn clear() {
    let mut guard = SNAPSHOT.lock().unwrap_or_else(|e| e.into_inner());
    let prev = guard.take().unwrap_or_default();
    if prev.has_track || prev.playing || !prev.title.is_empty() {
        *guard = Some(Snapshot {
            version: prev.version.wrapping_add(1),
            ..Snapshot::default()
        });
    } else {
        *guard = Some(prev);
    }
}

/// Read a song picture from the session. Runs on the worker thread.
fn artwork_bytes(
    props: &GlobalSystemMediaTransportControlsSessionMediaProperties,
) -> Option<Vec<u8>> {
    let thumb = props.Thumbnail().ok()?;
    let stream = thumb.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > MAX_ART {
        return None;
    }
    let input: IInputStream = stream.cast().ok()?;
    let reader = DataReader::CreateDataReader(&input).ok()?;
    let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()?;
    let mut bytes = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut bytes).ok()?;
    Some(bytes)
}

/// Run one button press on the session. Runs on the worker thread.
fn send_cmd(manager: &GlobalSystemMediaTransportControlsSessionManager, cmd: Cmd) {
    let Some(session) = pick(manager) else {
        return;
    };
    let op = match cmd {
        Cmd::Toggle => session.TryTogglePlayPauseAsync(),
        Cmd::Next => session.TrySkipNextAsync(),
        Cmd::Prev => session.TrySkipPreviousAsync(),
        Cmd::Stop => session.TryStopAsync(),
        Cmd::Seek(ticks) => session.TryChangePlaybackPositionAsync(ticks),
    };
    if let Ok(op) = op {
        let _ = op.get();
    }
}
