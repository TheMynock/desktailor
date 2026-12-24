//! Media: previous, play/pause and next buttons for the bar's own music
//! player, or for the Windows media session (a radio page in a browser or
//! another player). In the local source, a click opens the window of its
//! playlist.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use slint::{ComponentHandle, Image, SharedPixelBuffer, Timer, TimerMode};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use super::Module;
use crate::config::{BarCfg, MediaSource};
use crate::player;
use crate::session;
use crate::ui::{MediaState, PanelWindow};

/// The cover is kept small: the bar shows it at the height of the bar.
const COVER_PX: u32 = 128;

thread_local! {
    /// Where the bar's media module starts, for the menu's playlist row.
    static SLOT_OFFSET: Cell<i32> = const { Cell::new(0) };
    /// The source of the media module whose menu is open now.
    static MENU_SOURCE: Cell<MediaSource> = const { Cell::new(MediaSource::Local) };
}

/// Open the playlist beside the bar's media module, from its menu.
pub fn show_playlist() {
    crate::popup::open_playlist(SLOT_OFFSET.with(|o| o.get()));
}

/// Save a new source for every media module, from the menu.
pub fn set_source(source: MediaSource) {
    let path = crate::config::config_path();
    let value = format!("\"{}\"", source.word());
    if let Err(e) = crate::config::set_media_value(&path, "source", &value) {
        crate::warn!("media: could not save the source: {e}");
        return;
    }
    crate::popup::refresh_media_source(source);
    crate::request_reload();
}

/// Remember which source the open module menu belongs to.
pub fn set_menu_source(source: MediaSource) {
    MENU_SOURCE.with(|s| s.set(source));
}

/// The source of the open media module menu.
pub fn menu_source() -> MediaSource {
    MENU_SOURCE.with(|s| s.get())
}

/// Run the menu's previous button on the source of that menu.
pub fn menu_prev() {
    match menu_source() {
        MediaSource::Local => player::prev(),
        MediaSource::Session => session::prev(),
    }
}

/// Run the menu's play/pause button on the source of that menu.
pub fn menu_toggle() {
    match menu_source() {
        MediaSource::Local => player::toggle(),
        MediaSource::Session => session::toggle(),
    }
}

/// Run the menu's next button on the source of that menu.
pub fn menu_next() {
    match menu_source() {
        MediaSource::Local => player::next(),
        MediaSource::Session => session::next(),
    }
}

/// Which player the keyboard media keys control: the one that plays, or the
/// one that holds a song while both are paused. The bar's own player wins a
/// tie when a bar shows it, since it has no Windows media card of its own.
/// None when neither has anything to control.
fn hotkey_target() -> Option<MediaSource> {
    let local = player::view();
    let local_on = player::in_use();
    let remote = session::view();
    if local_on && local.playing {
        Some(MediaSource::Local)
    } else if remote.playing {
        Some(MediaSource::Session)
    } else if local_on && local.has_track {
        Some(MediaSource::Local)
    } else if remote.has_track {
        Some(MediaSource::Session)
    } else {
        None
    }
}

/// The keyboard's play/pause key.
pub fn hotkey_play() {
    match hotkey_target() {
        Some(MediaSource::Local) => player::toggle(),
        Some(MediaSource::Session) => session::toggle(),
        None => {}
    }
}

/// The keyboard's next-track key.
pub fn hotkey_next() {
    match hotkey_target() {
        Some(MediaSource::Local) => player::next(),
        Some(MediaSource::Session) => session::next(),
        None => {}
    }
}

/// The keyboard's previous-track key.
pub fn hotkey_prev() {
    match hotkey_target() {
        Some(MediaSource::Local) => player::prev(),
        Some(MediaSource::Session) => session::prev(),
        None => {}
    }
}

/// The keyboard's stop key.
pub fn hotkey_stop() {
    match hotkey_target() {
        Some(MediaSource::Local) => player::stop(),
        Some(MediaSource::Session) => session::stop(),
        None => {}
    }
}

struct State {
    /// The player's or the session's version when this module last read it.
    seen: u64,
    /// The cover of the current song, read on a worker thread.
    cover: CoverLoader,
    /// The cover of the Windows media session's song.
    remote: RemoteCover,
    /// The bar's own player, or the Windows media session.
    source: MediaSource,
    /// True once the module is on the bar.
    started: bool,
    /// True while this module counts as a user of the bar's own player.
    added_user: bool,
    /// Where the module sits on the bar, in device pixels along its main
    /// axis. The playlist opens beside it.
    slot_offset: i32,
    slot_length: i32,
}

pub struct MediaModule {
    state: Rc<RefCell<State>>,
    timer: Timer,
}

impl MediaModule {
    pub fn new() -> Self {
        MediaModule {
            state: Rc::new(RefCell::new(State {
                seen: u64::MAX,
                cover: CoverLoader::new(COVER_PX),
                remote: RemoteCover::new(COVER_PX),
                source: MediaSource::Local,
                started: false,
                added_user: false,
                slot_offset: 0,
                slot_length: 0,
            })),
            timer: Timer::default(),
        }
    }
}

impl Default for MediaModule {
    fn default() -> Self {
        Self::new()
    }
}

/// One button of the module, for the source the module shows now.
#[derive(Clone, Copy)]
enum Act {
    Prev,
    Toggle,
    Next,
}

fn act(state: &Rc<RefCell<State>>, action: Act) {
    let source = state.borrow().source;
    match (source, action) {
        (MediaSource::Local, Act::Prev) => player::prev(),
        (MediaSource::Local, Act::Toggle) => player::toggle(),
        (MediaSource::Local, Act::Next) => player::next(),
        (MediaSource::Session, Act::Prev) => session::prev(),
        (MediaSource::Session, Act::Toggle) => session::toggle(),
        (MediaSource::Session, Act::Next) => session::next(),
    }
}

impl Module for MediaModule {
    fn kind(&self) -> &'static str {
        "media"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        let source = cfg.media.source;
        let mut st = self.state.borrow_mut();
        if st.source == source {
            return;
        }
        st.source = source;
        st.seen = u64::MAX;
        st.cover = CoverLoader::new(COVER_PX);
        st.remote = RemoteCover::new(COVER_PX);
        if st.started {
            match source {
                MediaSource::Local if !st.added_user => {
                    player::add_user();
                    st.added_user = true;
                }
                MediaSource::Session if st.added_user => {
                    player::remove_user();
                    st.added_user = false;
                }
                _ => {}
            }
        }
    }

    fn start(&mut self, ui: &PanelWindow) {
        {
            let mut st = self.state.borrow_mut();
            st.started = true;
            if st.source == MediaSource::Local && !st.added_user {
                player::add_user();
                st.added_user = true;
            }
        }
        let weak = ui.as_weak();
        let state = self.state.clone();
        let g = ui.global::<MediaState>();

        let weak_prev = weak.clone();
        let state_prev = state.clone();
        g.on_prev(move || {
            act(&state_prev, Act::Prev);
            if let Some(ui) = weak_prev.upgrade() {
                sync(&ui, &state_prev);
            }
            crate::host::request_pump();
        });

        let weak_toggle = weak.clone();
        let state_toggle = state.clone();
        g.on_toggle(move || {
            act(&state_toggle, Act::Toggle);
            if let Some(ui) = weak_toggle.upgrade() {
                sync(&ui, &state_toggle);
            }
            crate::host::request_pump();
        });

        let weak_next = weak.clone();
        let state_next = state.clone();
        g.on_next(move || {
            act(&state_next, Act::Next);
            if let Some(ui) = weak_next.upgrade() {
                sync(&ui, &state_next);
            }
            crate::host::request_pump();
        });

        let state_pl = state.clone();
        g.on_playlist(move || {
            if state_pl.borrow().source == MediaSource::Local {
                show_playlist();
            }
        });
        let state_menu = state.clone();
        g.on_context(move || {
            set_menu_source(state_menu.borrow().source);
            crate::menu::show_module("media");
        });

        sync(ui, &self.state);

        let weak = ui.as_weak();
        let state = self.state.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_millis(400), move || {
                player::tick();
                if let Some(ui) = weak.upgrade() {
                    sync(&ui, &state);
                }
            });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        player::tick();
        sync(ui, &self.state);
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        let mut st = self.state.borrow_mut();
        st.slot_offset = offset;
        st.slot_length = length;
        drop(st);
        SLOT_OFFSET.with(|o| o.set(offset));
    }

    fn pointer(&mut self, x: i32, y: i32) {
        let st = self.state.borrow();
        if st.slot_length <= 0 {
            return;
        }
        let offset = st.slot_offset;
        let slot_length = st.slot_length;
        let (has_track, playing, can_prev, can_toggle, can_next, (artist, title, album)) =
            match st.source {
                MediaSource::Local => {
                    let view = player::view();
                    (
                        view.has_track,
                        view.playing,
                        true,
                        true,
                        true,
                        view.fields(),
                    )
                }
                MediaSource::Session => {
                    let view = session::view();
                    (
                        view.has_track,
                        view.playing,
                        view.can_prev,
                        view.can_toggle,
                        view.can_next,
                        view.fields(),
                    )
                }
            };
        drop(st);
        let cfg = crate::current_bar();
        let horizontal = cfg.panel.edge.is_horizontal();
        let dpi = unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32;
        let scale = dpi.max(96) as f32 / 96.0;
        let along = if horizontal { x } else { y };
        let local_main = (along - offset) as f32 / scale;
        let slot_len = slot_length as f32 / scale;
        if local_main < 0.0 || local_main > slot_len {
            return; // not over this module
        }
        let inset = if cfg.panel.classic { 1.0 } else { 4.0 };
        let thick = (cfg.panel.thickness as f32 - 2.0 * inset).max(0.0);
        let perpendicular = if horizontal { y } else { x };
        let local_perp = perpendicular as f32 / scale - inset;
        let (lx, ly, width, height) = if horizontal {
            (local_main, local_perp, slot_len, thick)
        } else {
            (local_perp, local_main, thick, slot_len)
        };
        let vertical = !horizontal;
        let key = 24.0_f32;
        let gap = 2.0_f32;
        let group = key * 3.0 + gap * 2.0;
        let stacked = !vertical && width >= 140.0 && height >= 36.0;
        let show_title = !vertical && (stacked || width >= 140.0);
        let show_cover = !vertical
            && has_track
            && width
                >= if stacked {
                    140.0
                } else if show_title {
                    210.0
                } else {
                    124.0
                };
        let cover_size = height;
        let cover_gap = if show_cover { 4.0 } else { 0.0 };
        let left = 4.0
            + if show_cover {
                cover_size + cover_gap
            } else {
                0.0
            };
        // On a vertical bar the cover sits above the buttons, as the Slint
        // component draws it.
        let v_cover =
            vertical && has_track && (width - 8.0) >= 20.0 && (height - group - 12.0) >= 20.0;
        let v_cover_size = (width - 8.0).min(height - group - 12.0).max(20.0);
        let v_stack = if v_cover {
            v_cover_size + 4.0 + group
        } else {
            group
        };
        let v_top = ((height - v_stack) / 2.0).max(0.0);
        let start_x = if vertical {
            (width - key) / 2.0
        } else if show_title || stacked {
            left
        } else {
            ((width - group) / 2.0).max(0.0)
        };
        let start_y = if vertical {
            if v_cover {
                v_top + v_cover_size + 4.0
            } else {
                ((height - group) / 2.0).max(0.0)
            }
        } else if stacked {
            height - key
        } else {
            (height - key) / 2.0
        };
        let play_x = if vertical {
            start_x
        } else {
            start_x + key + gap
        };
        let play_y = if vertical {
            start_y + key + gap
        } else {
            start_y
        };
        let next_x = if vertical {
            start_x
        } else {
            start_x + (key + gap) * 2.0
        };
        let next_y = if vertical {
            start_y + (key + gap) * 2.0
        } else {
            start_y
        };
        let inside = |rx: f32, ry: f32, rw: f32, rh: f32| {
            lx >= rx && lx < rx + rw && ly >= ry && ly < ry + rh
        };
        let mut tip: Option<(String, (f32, f32, f32, f32))> = None;
        let cover_rect = if show_cover {
            Some((4.0, (height - cover_size) / 2.0, cover_size, cover_size))
        } else if v_cover {
            Some((
                (width - v_cover_size) / 2.0,
                v_top,
                v_cover_size,
                v_cover_size,
            ))
        } else {
            None
        };
        let cover_under_pointer = cover_rect.filter(|&(rx, ry, rw, rh)| inside(rx, ry, rw, rh));
        // The title carries the same song details as the cover, so a thin bar
        // without a cover still shows them on hover.
        let title_rect = if show_title && has_track {
            let tx = if stacked { left } else { left + group + 6.0 };
            let tw = (width - 6.0 - tx).max(0.0);
            let th = if stacked {
                (height - key).max(0.0)
            } else {
                height
            };
            if tw > 0.0 && th > 0.0 && inside(tx, 0.0, tw, th) {
                Some((tx, 0.0, tw, th))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(rect) = cover_under_pointer.or(title_rect) {
            let text = format!("Artist: {artist}\nSong: {title}\nAlbum: {album}");
            tip = Some((text, rect));
        } else if inside(start_x, start_y, key, key) {
            let text = if can_prev {
                "Previous"
            } else {
                "Previous (not available)"
            };
            tip = Some((text.to_string(), (start_x, start_y, key, key)));
        } else if inside(play_x, play_y, key, key) {
            let text = if !can_toggle {
                "Play/Pause (not available)"
            } else if playing {
                "Pause"
            } else {
                "Play"
            };
            tip = Some((text.to_string(), (play_x, play_y, key, key)));
        } else if inside(next_x, next_y, key, key) {
            let text = if can_next {
                "Next"
            } else {
                "Next (not available)"
            };
            tip = Some((text.to_string(), (next_x, next_y, key, key)));
        }
        let Some((text, (rx, ry, rw, rh))) = tip else {
            crate::tooltip::hide();
            return;
        };
        let (panel_x, panel_y) = if horizontal {
            (offset as f32 / scale + rx, inset + ry)
        } else {
            (inset + rx, offset as f32 / scale + ry)
        };
        let (sx, sy) = crate::host::to_screen(
            (panel_x * scale).round() as i32,
            (panel_y * scale).round() as i32,
        );
        let item = crate::tooltip::Item {
            x: sx,
            y: sy,
            width: (rw * scale).round() as i32,
            height: (rh * scale).round() as i32,
        };
        crate::tooltip::show(&text, item);
    }
}

impl Drop for MediaModule {
    fn drop(&mut self) {
        if self.state.borrow().added_user {
            player::remove_user();
        }
    }
}

/// Put the current song and play state on the bar, and keep the playlist
/// window in step.
fn sync(ui: &PanelWindow, state: &Rc<RefCell<State>>) {
    let source = state.borrow().source;
    match source {
        MediaSource::Local => sync_local(ui, state),
        MediaSource::Session => sync_session(ui, state),
    }
}

fn sync_local(ui: &PanelWindow, state: &Rc<RefCell<State>>) {
    let view = player::view();
    let g = ui.global::<MediaState>();
    push_progress(&g, view.has_track, view.position, view.duration);
    let (show_cover, changed): (Option<Image>, bool) = {
        let mut st = state.borrow_mut();
        let cover_changed = st.cover.update(&view.track);
        if st.seen == view.version && !cover_changed {
            (None, false)
        } else {
            st.seen = view.version;
            (st.cover.image(), true)
        }
    };
    if !changed {
        crate::popup::sync_playlist();
        return;
    }
    push_controls(&g, true, true, true);
    if g.get_title().as_str() != view.title {
        g.set_title(view.title.into());
    }
    if g.get_playing() != view.playing {
        g.set_playing(view.playing);
    }
    if g.get_has_track() != view.has_track {
        g.set_has_track(view.has_track);
    }
    let has_cover = show_cover.is_some();
    if g.get_has_cover() != has_cover {
        g.set_has_cover(has_cover);
    }
    if let Some(cover) = show_cover {
        g.set_cover(cover);
    }
    crate::popup::sync_playlist();
}

/// Put the Windows media session's song and play state on the bar.
fn sync_session(ui: &PanelWindow, state: &Rc<RefCell<State>>) {
    let view = session::view();
    let g = ui.global::<MediaState>();
    push_progress(&g, view.has_track, view.position, view.duration);
    let (show_cover, changed): (Option<Image>, bool) = {
        let mut st = state.borrow_mut();
        let bytes: Option<&[u8]> = view.artwork.as_ref().map(|b| b.as_slice());
        let cover_changed = st.remote.update(&view.key, bytes, view.has_track);
        if st.seen == view.version && !cover_changed {
            (None, false)
        } else {
            st.seen = view.version;
            (st.remote.image(), true)
        }
    };
    if !changed {
        return;
    }
    push_controls(&g, view.can_prev, view.can_toggle, view.can_next);
    let title = if !view.title.trim().is_empty() {
        view.title.trim()
    } else {
        view.artist.trim()
    };
    if g.get_title().as_str() != title {
        g.set_title(title.to_string().into());
    }
    if g.get_playing() != view.playing {
        g.set_playing(view.playing);
    }
    if g.get_has_track() != view.has_track {
        g.set_has_track(view.has_track);
    }
    let has_cover = show_cover.is_some();
    if g.get_has_cover() != has_cover {
        g.set_has_cover(has_cover);
    }
    if let Some(cover) = show_cover {
        g.set_cover(cover);
    }
}

/// Put the played part and length of the song on the bar, in seconds.
fn push_progress(g: &MediaState, has_track: bool, position: f64, duration: f64) {
    let (pos, dur) = if has_track && duration > 0.0 {
        (position.max(0.0) as f32, duration as f32)
    } else {
        (0.0, 0.0)
    };
    if (g.get_position() - pos).abs() > 0.001 {
        g.set_position(pos);
    }
    if (g.get_duration() - dur).abs() > 0.001 {
        g.set_duration(dur);
    }
}

/// Show which buttons the source offers now.
fn push_controls(g: &MediaState, can_prev: bool, can_toggle: bool, can_next: bool) {
    if g.get_can_prev() != can_prev {
        g.set_can_prev(can_prev);
    }
    if g.get_can_toggle() != can_toggle {
        g.set_can_toggle(can_toggle);
    }
    if g.get_can_next() != can_next {
        g.set_can_next(can_next);
    }
}

/// The cover of a song, read on a worker thread. The bar module and the
/// playlist window each keep one.
pub(crate) struct CoverLoader {
    px: u32,
    path: Option<PathBuf>,
    image: Option<Image>,
    /// A cover being read on a worker thread: the song and the result.
    job: Option<(PathBuf, Receiver<Option<Vec<u8>>>)>,
}

impl CoverLoader {
    pub(crate) fn new(px: u32) -> Self {
        CoverLoader {
            px,
            path: None,
            image: None,
            job: None,
        }
    }

    /// Follow the cover of `track`. Returns true when the picture changed.
    pub(crate) fn update(&mut self, track: &Option<PathBuf>) -> bool {
        let mut changed = false;
        if let Some((path, rx)) = self.job.take() {
            match rx.try_recv() {
                Ok(bytes) => {
                    if self.path.as_deref() == Some(path.as_path()) {
                        self.image = bytes.map(|b| rgba_to_image(b, self.px));
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => self.job = Some((path, rx)),
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.path.as_deref() == Some(path.as_path()) {
                        self.image = None;
                        changed = true;
                    }
                }
            }
        }
        if self.path != *track {
            self.path = track.clone();
            self.image = None;
            self.job = None;
            if let Some(path) = track.clone() {
                let (tx, rx) = mpsc::channel();
                let worker_path = path.clone();
                let px = self.px;
                std::thread::spawn(move || {
                    let _ = tx.send(cover_rgba(&worker_path, px));
                });
                self.job = Some((path, rx));
            }
            changed = true;
        }
        changed
    }

    pub(crate) fn image(&self) -> Option<Image> {
        self.image.clone()
    }
}

/// The cover of a Windows media session song, decoded on a worker thread.
struct RemoteCover {
    px: u32,
    /// The song the picture belongs to; empty when there is no song.
    key: String,
    image: Option<Image>,
    job: Option<(String, Receiver<Option<Vec<u8>>>)>,
}

impl RemoteCover {
    fn new(px: u32) -> Self {
        RemoteCover {
            px,
            key: String::new(),
            image: None,
            job: None,
        }
    }

    /// Follow the picture of the song `key`. Returns true when it changed.
    fn update(&mut self, key: &str, bytes: Option<&[u8]>, has_track: bool) -> bool {
        let mut changed = false;
        if let Some((job_key, rx)) = self.job.take() {
            match rx.try_recv() {
                Ok(decoded) => {
                    if self.key == job_key {
                        self.image = decoded.map(|b| rgba_to_image(b, self.px));
                        changed = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => self.job = Some((job_key, rx)),
                Err(mpsc::TryRecvError::Disconnected) => {
                    if self.key == job_key {
                        self.image = None;
                        changed = true;
                    }
                }
            }
        }
        let want = if has_track {
            key.to_string()
        } else {
            String::new()
        };
        if self.key != want {
            self.key = want;
            self.image = None;
            self.job = None;
            if let Some(bytes) = bytes {
                let (tx, rx) = mpsc::channel();
                let data = bytes.to_vec();
                let px = self.px;
                std::thread::spawn(move || {
                    let _ = tx.send(encoded_rgba(&data, px));
                });
                self.job = Some((self.key.clone(), rx));
            }
            changed = true;
        }
        changed
    }

    fn image(&self) -> Option<Image> {
        self.image.clone()
    }
}

/// Read a song's cover and cut it to a square `px` by `px`, as RGBA bytes.
/// Runs on a worker thread.
fn cover_rgba(path: &Path, px: u32) -> Option<Vec<u8>> {
    let bytes = player::cover_of(path)?;
    encoded_rgba(&bytes, px)
}

/// Decode a picture and cut it to a square `px` by `px`, as RGBA bytes.
fn encoded_rgba(bytes: &[u8], px: u32) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = image.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    let side = w.min(h);
    let x = (w - side) / 2;
    let y = (h - side) / 2;
    let square = image::imageops::crop_imm(&image, x, y, side, side).to_image();
    let thumb = image::imageops::resize(&square, px, px, image::imageops::FilterType::Triangle);
    Some(thumb.into_raw())
}

/// Put RGBA pixels back into a square Slint image.
fn rgba_to_image(rgba: Vec<u8>, px: u32) -> Image {
    let mut buffer = SharedPixelBuffer::<slint::Rgba8Pixel>::new(px, px);
    let bytes = buffer.make_mut_bytes();
    if rgba.len() == bytes.len() {
        bytes.copy_from_slice(&rgba);
    }
    Image::from_rgba8(buffer)
}
