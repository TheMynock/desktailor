//! Media: previous, play/pause and next buttons for the bar's own music
//! player, and the window of its playlist.

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver};
use std::time::Duration;

use slint::{ComponentHandle, Image, SharedPixelBuffer, Timer, TimerMode};
use windows::Win32::UI::HiDpi::GetDpiForWindow;

use super::Module;
use crate::player;
use crate::ui::{MediaState, PanelWindow};

/// The cover is kept small: the bar shows it at the height of the bar.
const COVER_PX: u32 = 128;

thread_local! {
    /// Where the bar's media module starts, for the menu's playlist row.
    static SLOT_OFFSET: Cell<i32> = const { Cell::new(0) };
}

/// Open the playlist beside the bar's media module, from its menu.
pub fn show_playlist() {
    crate::popup::open_playlist(SLOT_OFFSET.with(|o| o.get()));
}

struct State {
    /// The player's version when this module last read it.
    seen: u64,
    /// The cover of the current song, read on a worker thread.
    cover: CoverLoader,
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

impl Module for MediaModule {
    fn kind(&self) -> &'static str {
        "media"
    }

    fn start(&mut self, ui: &PanelWindow) {
        player::add_user();
        let weak = ui.as_weak();
        let state = self.state.clone();
        let g = ui.global::<MediaState>();

        let weak_prev = weak.clone();
        let state_prev = state.clone();
        g.on_prev(move || {
            player::prev();
            if let Some(ui) = weak_prev.upgrade() {
                sync(&ui, &state_prev);
            }
            crate::host::request_pump();
        });

        let weak_toggle = weak.clone();
        let state_toggle = state.clone();
        g.on_toggle(move || {
            player::toggle();
            if let Some(ui) = weak_toggle.upgrade() {
                sync(&ui, &state_toggle);
            }
            crate::host::request_pump();
        });

        let weak_next = weak.clone();
        let state_next = state.clone();
        g.on_next(move || {
            player::next();
            if let Some(ui) = weak_next.upgrade() {
                sync(&ui, &state_next);
            }
            crate::host::request_pump();
        });

        g.on_playlist(show_playlist);
        g.on_context(|| crate::menu::show_module("media"));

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
        let cfg = crate::current_bar();
        let horizontal = cfg.panel.edge.is_horizontal();
        let dpi = unsafe { GetDpiForWindow(crate::host::panel_hwnd()) } as i32;
        let scale = dpi.max(96) as f32 / 96.0;
        let along = if horizontal { x } else { y };
        let local_main = (along - st.slot_offset) as f32 / scale;
        let slot_len = st.slot_length as f32 / scale;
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
        let view = player::view();
        let vertical = !horizontal;
        let key = 24.0_f32;
        let gap = 2.0_f32;
        let group = key * 3.0 + gap * 2.0;
        let stacked = !vertical && width >= 140.0 && height >= 36.0;
        let show_title = !vertical && (stacked || width >= 140.0);
        let show_cover = !vertical
            && view.has_track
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
            vertical && view.has_track && (width - 8.0) >= 20.0 && (height - group - 12.0) >= 20.0;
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
        let title_rect = if show_title && view.has_track {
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
            let (artist, title, album) = view.fields();
            let text = format!("Artist: {artist}\nSong: {title}\nAlbum: {album}");
            tip = Some((text, rect));
        } else if inside(start_x, start_y, key, key) {
            tip = Some(("Previous".to_string(), (start_x, start_y, key, key)));
        } else if inside(play_x, play_y, key, key) {
            let text = if view.playing { "Pause" } else { "Play" };
            tip = Some((text.to_string(), (play_x, play_y, key, key)));
        } else if inside(next_x, next_y, key, key) {
            tip = Some(("Next".to_string(), (next_x, next_y, key, key)));
        }
        let offset = st.slot_offset;
        drop(st);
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
        player::remove_user();
    }
}

/// Put the current song and play state on the bar, and keep the playlist
/// window in step.
fn sync(ui: &PanelWindow, state: &Rc<RefCell<State>>) {
    let view = player::view();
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
    let g = ui.global::<MediaState>();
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

/// Read a song's cover and cut it to a square `px` by `px`, as RGBA bytes.
/// Runs on a worker thread.
fn cover_rgba(path: &Path, px: u32) -> Option<Vec<u8>> {
    let bytes = player::cover_of(path)?;
    let image = image::load_from_memory(&bytes).ok()?.to_rgba8();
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
