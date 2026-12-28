//! Publish the bar's own music player to the Windows media session, so it
//! shows in the Windows media controls, the taskbar media card and the bar's
//! command center media row, and the keyboard media keys reach it.
//!
//! Everything runs on the UI thread. The Windows Runtime events come on other
//! threads, so they only store the command they got; `sync` runs the command
//! and updates the session from the player's state on each player tick.

use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use windows::core::{Interface, HSTRING};
use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
    SystemMediaTransportControls, SystemMediaTransportControlsButton,
    SystemMediaTransportControlsButtonPressedEventArgs, SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::{
    DataWriter, IOutputStream, InMemoryRandomAccessStream, RandomAccessStreamReference,
};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::WinRT::{RoGetActivationFactory, ISystemMediaTransportControlsInterop};
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

const CMD_TOGGLE: u32 = 1;
const CMD_PLAY: u32 = 2;
const CMD_PAUSE: u32 = 4;
const CMD_NEXT: u32 = 8;
const CMD_PREV: u32 = 16;
const CMD_STOP: u32 = 32;
const CMD_SEEK: u32 = 64;

/// Commands the session sent, to run on the UI thread.
static PENDING: AtomicU32 = AtomicU32::new(0);
/// Where to move the song, in milliseconds, when `CMD_SEEK` is set.
static SEEK_MS: AtomicU64 = AtomicU64::new(0);
/// The bar window that wakes the UI thread, or 0.
static WAKE_HWND: AtomicU64 = AtomicU64::new(0);
/// True after a failed setup, so the log gets one line, not one per tick.
static FAILED: AtomicU32 = AtomicU32::new(0);

thread_local! {
    /// The session of the bar's own player, made on first use.
    static CONTROL: RefCell<Option<Control>> = const { RefCell::new(None) };
}

struct Control {
    smtc: SystemMediaTransportControls,
    /// The bar window the session was made for.
    hwnd: usize,
    /// The track the session shows now: title, artist, album and path.
    key: String,
    has_track: bool,
    playing: Option<bool>,
    duration: f64,
    position: f64,
}

impl Control {
    fn update(&mut self, view: &crate::player::View) {
        let smtc = &self.smtc;
        if !view.has_track {
            if self.has_track || self.playing.is_some() {
                self.has_track = false;
                self.playing = None;
                self.key.clear();
                if let Ok(updater) = smtc.DisplayUpdater() {
                    let _ = updater.ClearAll();
                }
                let _ = smtc.SetPlaybackStatus(MediaPlaybackStatus::Closed);
                let _ = smtc.SetIsEnabled(false);
            }
            return;
        }
        // A new song: the words and the cover picture.
        let key = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}",
            view.title,
            view.artist,
            view.album,
            view.track
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        );
        let fresh = key != self.key;
        if fresh {
            self.key = key;
            self.has_track = true;
            let _ = smtc.SetIsEnabled(true);
            if let Ok(updater) = smtc.DisplayUpdater() {
                let _ = updater.ClearAll();
                let _ = updater.SetType(MediaPlaybackType::Music);
                if let Ok(props) = updater.MusicProperties() {
                    let _ = props.SetTitle(&HSTRING::from(view.title.as_str()));
                    let _ = props.SetArtist(&HSTRING::from(view.artist.as_str()));
                    let _ = props.SetAlbumTitle(&HSTRING::from(view.album.as_str()));
                }
                if let Some(path) = &view.track {
                    if let Some(bytes) = crate::player::cover_of(path) {
                        if let Ok(thumb) = thumbnail(&bytes) {
                            let _ = updater.SetThumbnail(&thumb);
                        }
                    }
                }
                let _ = updater.Update();
            }
        }
        // Play or pause.
        let status = if view.playing {
            MediaPlaybackStatus::Playing
        } else {
            MediaPlaybackStatus::Paused
        };
        if self.playing != Some(view.playing) {
            self.playing = Some(view.playing);
            let _ = smtc.SetPlaybackStatus(status);
        }
        // The song position and length. A jump of more than a second, a new
        // song or a changed length sends it again.
        let duration = view.duration.max(0.0);
        let position = view.position.clamp(0.0, duration.max(0.0));
        let moved = (position - self.position).abs() > 1.0
            || position < self.position - 0.05
            || (duration - self.duration).abs() > 0.05;
        if duration > 0.0 && (fresh || moved) {
            self.duration = duration;
            self.position = position;
            if let Ok(tl) = SystemMediaTransportControlsTimelineProperties::new() {
                let ticks = |s: f64| TimeSpan {
                    Duration: (s.clamp(0.0, 86_400.0) * 10_000_000.0).round() as i64,
                };
                let _ = tl.SetStartTime(TimeSpan { Duration: 0 });
                let _ = tl.SetMinSeekTime(TimeSpan { Duration: 0 });
                let _ = tl.SetMaxSeekTime(ticks(duration));
                let _ = tl.SetEndTime(ticks(duration));
                let _ = tl.SetPosition(ticks(position));
                let _ = smtc.UpdateTimelineProperties(&tl);
            }
        }
    }
}

/// Wake the UI thread so a command runs before the next player tick.
fn wake() {
    let raw = WAKE_HWND.load(Ordering::Relaxed);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(
                HWND(raw as usize as *mut core::ffi::c_void),
                crate::host::WM_PUMP,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

/// Run the commands the session sent since the last tick.
fn drain_commands() {
    let pending = PENDING.swap(0, Ordering::SeqCst);
    if pending == 0 {
        return;
    }
    if pending & CMD_SEEK != 0 {
        let seconds = SEEK_MS.load(Ordering::SeqCst) as f64 / 1000.0;
        let view = crate::player::view();
        if view.duration > 0.0 {
            crate::player::seek_fraction((seconds / view.duration).clamp(0.0, 1.0) as f32);
        }
    }
    // Play/pause commands act on the state now, not on when the key was hit.
    let view = crate::player::view();
    if pending & (CMD_TOGGLE | CMD_PLAY | CMD_PAUSE) != 0 {
        let want = if pending & CMD_TOGGLE != 0 {
            !view.playing
        } else {
            pending & CMD_PLAY != 0
        };
        if want != view.playing {
            crate::player::toggle();
        }
    }
    if pending & CMD_NEXT != 0 {
        crate::player::next();
    }
    if pending & CMD_PREV != 0 {
        crate::player::prev();
    }
    if pending & CMD_STOP != 0 {
        crate::player::stop();
    }
}

/// Make the session for the bar window and connect its events.
fn create(hwnd: HWND) -> windows::core::Result<Control> {
    let interop: ISystemMediaTransportControlsInterop = unsafe {
        RoGetActivationFactory(&HSTRING::from("Windows.Media.SystemMediaTransportControls"))?
    };
    let smtc: SystemMediaTransportControls = unsafe { interop.GetForWindow(hwnd)? };
    let on_button = TypedEventHandler::<
        SystemMediaTransportControls,
        SystemMediaTransportControlsButtonPressedEventArgs,
    >::new(|_, args| {
        if let Some(args) = args {
            use SystemMediaTransportControlsButton as B;
            let bit = match args.Button() {
                Ok(B::Play) => CMD_PLAY,
                Ok(B::Pause) => CMD_PAUSE,
                Ok(B::Stop) => CMD_STOP,
                Ok(B::Next) => CMD_NEXT,
                Ok(B::Previous) => CMD_PREV,
                _ => 0,
            };
            if bit != 0 {
                PENDING.fetch_or(bit, Ordering::SeqCst);
                wake();
            }
        }
        Ok(())
    });
    smtc.ButtonPressed(&on_button)?;
    let on_position = TypedEventHandler::<
        SystemMediaTransportControls,
        PlaybackPositionChangeRequestedEventArgs,
    >::new(|_, args| {
        if let Some(args) = args {
            if let Ok(pos) = args.RequestedPlaybackPosition() {
                let ms = (pos.Duration.max(0) / 10_000) as u64;
                SEEK_MS.store(ms, Ordering::SeqCst);
                PENDING.fetch_or(CMD_SEEK, Ordering::SeqCst);
                wake();
            }
        }
        Ok(())
    });
    smtc.PlaybackPositionChangeRequested(&on_position)?;
    smtc.SetIsEnabled(false)?;
    smtc.SetIsPlayEnabled(true)?;
    smtc.SetIsPauseEnabled(true)?;
    smtc.SetIsStopEnabled(true)?;
    smtc.SetIsNextEnabled(true)?;
    smtc.SetIsPreviousEnabled(true)?;
    Ok(Control {
        smtc,
        hwnd: hwnd.0 as usize,
        key: String::new(),
        has_track: false,
        playing: None,
        duration: 0.0,
        position: 0.0,
    })
}

/// A cover picture as a stream the session can show.
fn thumbnail(bytes: &[u8]) -> windows::core::Result<RandomAccessStreamReference> {
    let stream = InMemoryRandomAccessStream::new()?;
    let out: IOutputStream = stream.cast()?;
    let writer = DataWriter::CreateDataWriter(&out)?;
    writer.WriteBytes(bytes)?;
    writer.StoreAsync()?.get()?;
    writer.FlushAsync()?.get()?;
    let _ = writer.DetachStream();
    stream.Seek(0)?;
    RandomAccessStreamReference::CreateFromStream(&stream)
}

/// Put the player's state into the Windows media session. Called on each
/// player tick.
pub fn sync() {
    drain_commands();
    let view = crate::player::view();
    let hwnd = crate::host::panel_hwnd();
    if hwnd.0.is_null() {
        return;
    }
    CONTROL.with(|slot| {
        let mut slot = slot.borrow_mut();
        if let Some(control) = slot.as_mut() {
            if control.hwnd != hwnd.0 as usize {
                // The bar was made again: the session belongs to the old window.
                *slot = None;
            }
        }
        if slot.is_none() {
            if FAILED.load(Ordering::Relaxed) != 0 {
                return;
            }
            match create(hwnd) {
                Ok(control) => {
                    WAKE_HWND.store(hwnd.0 as usize as u64, Ordering::Relaxed);
                    *slot = Some(control);
                }
                Err(e) => {
                    FAILED.store(1, Ordering::Relaxed);
                    crate::warn!("media: cannot open the Windows media session: {e}");
                    return;
                }
            }
        }
        if let Some(control) = slot.as_mut() {
            control.update(&view);
        }
    });
}
