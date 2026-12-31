//! The bar's own music player: plays audio files from a playlist.
//!
//! The player lives on the UI thread with the modules. The audio stream
//! itself runs on its own thread inside `rodio`. All bars share one player,
//! so two bars that show the media module show the same song.
//!
//! The playlist can hold single files, folders (scanned for audio files) and
//! the `.m3u`, `.m3u8` and `.pls` playlist files.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use lofty::picture::PictureType;
use lofty::prelude::*;
use lofty::read_from_path;
use rodio::source::SeekError;
use rodio::{ChannelCount, Decoder, MixerDeviceSink, Player, SampleRate, Source};
use serde::{Deserialize, Serialize};

/// One song of the playlist. The title, artist and album come from the file's
/// tags when it has them. Without an album tag, the song's folder is its
/// album.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album: String,
}

/// The words in a file's tags, when the file has tags.
#[derive(Default)]
struct Tags {
    title: Option<String>,
    artist: Option<String>,
    album: Option<String>,
}

fn clean(value: Option<Cow<'_, str>>) -> Option<String> {
    value
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

/// Read the title, artist and album from a file's tags. Empty when the file
/// has no tags or cannot be read.
fn read_tags(path: &Path) -> Tags {
    let Ok(file) = read_from_path(path) else {
        return Tags::default();
    };
    let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) else {
        return Tags::default();
    };
    Tags {
        title: clean(tag.title()),
        artist: clean(tag.artist()),
        album: clean(tag.album()),
    }
}

/// The folder that holds a song, used as its album when the file has no album
/// tag.
fn folder_album(path: &Path) -> String {
    path.parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().trim().to_string())
        .unwrap_or_default()
}

impl Track {
    /// A song for a file. Tags win; a playlist title or the file name fill in
    /// a missing title, and the folder fills in a missing album.
    fn new(path: PathBuf, title: Option<String>) -> Track {
        let tags = read_tags(&path);
        let title = title.filter(|t| !t.trim().is_empty());
        // An `.m3u` title often says "Artist - Title".
        let (guess_artist, guess_title) = match title.as_deref().and_then(|t| t.split_once(" - ")) {
            Some((a, t)) if !a.trim().is_empty() && !t.trim().is_empty() => {
                (Some(a.trim().to_string()), Some(t.trim().to_string()))
            }
            _ => (None, title),
        };
        let title = tags
            .title
            .or(guess_title)
            .unwrap_or_else(|| title_from_path(&path));
        let artist = tags.artist.or(guess_artist).unwrap_or_default();
        let album = tags.album.unwrap_or_else(|| folder_album(&path));
        Track {
            path,
            title,
            artist,
            album,
        }
    }
}

/// What the bar shows about the player. `version` goes up on every change, so
/// a module can skip updates it has already drawn.
#[derive(Clone, Debug)]
pub struct View {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub playing: bool,
    pub has_track: bool,
    pub version: u64,
    /// True while a random song plays after each song ends.
    pub shuffle: bool,
    /// 0 off, 1 repeat the whole list, 2 repeat the current song.
    pub repeat: u8,
    /// The current song, so a module knows when to read its cover.
    pub track: Option<PathBuf>,
    /// The place of the current song in the playlist.
    pub current: Option<usize>,
    /// Changes only when songs are added, removed or cleared.
    pub list_version: u64,
    /// How far the current song has played, in seconds.
    pub position: f64,
    /// The length of the current song, in seconds, or 0 when unknown.
    pub duration: f64,
}

impl View {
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

/// A song that could not play, for the error dialog.
#[derive(Clone, Debug)]
pub struct Failure {
    pub index: usize,
    pub title: String,
    pub path: PathBuf,
    /// Why the song could not play, as a sentence.
    pub reason: String,
    /// Changes with each new failure.
    pub id: u64,
}

/// What the user chose in the error dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailAction {
    /// Try the next song that can play.
    Skip,
    /// Remove the song from the playlist, then try the next that can play.
    Remove,
    /// Stop playback.
    Stop,
}

/// The cover picture in a song's tags, as the file stores it.
fn tag_cover(path: &Path) -> Option<Vec<u8>> {
    let file = read_from_path(path).ok()?;
    let tag = file.primary_tag().or_else(|| file.first_tag())?;
    let pictures = tag.pictures();
    let picture = pictures
        .iter()
        .find(|p| p.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures.first())?;
    let data = picture.data();
    if data.is_empty() {
        None
    } else {
        Some(data.to_vec())
    }
}

/// A cover picture in the song's folder, such as `cover.jpg` or `folder.png`.
fn folder_cover(path: &Path) -> Option<PathBuf> {
    let dir = path.parent()?;
    let mut files: HashMap<String, PathBuf> = HashMap::new();
    for entry in std::fs::read_dir(dir).ok()?.flatten() {
        let p = entry.path();
        if p.is_file() {
            if let Some(name) = p.file_name().map(|n| n.to_string_lossy().to_lowercase()) {
                files.insert(name, p);
            }
        }
    }
    const STEMS: [&str; 8] = [
        "cover",
        "folder",
        "front",
        "album",
        "albumart",
        "album art",
        "artwork",
        "thumb",
    ];
    const EXTS: [&str; 6] = ["jpg", "jpeg", "png", "webp", "bmp", "gif"];
    for stem in STEMS {
        for ext in EXTS {
            if let Some(found) = files.get(&format!("{stem}.{ext}")) {
                return Some(found.clone());
            }
        }
    }
    None
}

/// The cover of a song: the picture in its tags, or a cover file in the same
/// folder.
pub fn cover_of(path: &Path) -> Option<Vec<u8>> {
    if let Some(data) = tag_cover(path) {
        return Some(data);
    }
    std::fs::read(folder_cover(path)?).ok()
}

/// The playlist as `.m3u` text.
pub fn to_m3u(tracks: &[Track]) -> String {
    let mut out = String::from("#EXTM3U\n");
    for track in tracks {
        let label = if track.artist.is_empty() {
            track.title.clone()
        } else {
            format!("{} - {}", track.artist, track.title)
        };
        out.push_str(&format!("#EXTINF:-1,{label}\n{}\n", track.path.display()));
    }
    out
}

/// The file that keeps the playlist between starts.
fn saved_path() -> PathBuf {
    crate::config::config_dir().join("playlist.m3u")
}

/// The file that keeps the playlist with each song's title, artist and album,
/// so the list shows at once on the next start.
fn cache_path() -> PathBuf {
    crate::config::config_dir().join("playlist.cache")
}

/// Read the saved playlist from the cache file.
fn load_cache() -> Option<Vec<Track>> {
    let bytes = std::fs::read(cache_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Write the saved playlist to the cache file.
fn write_cache(tracks: &[Track]) -> Result<(), String> {
    let bytes = serde_json::to_vec(tracks).map_err(|e| e.to_string())?;
    std::fs::write(cache_path(), bytes).map_err(|e| e.to_string())
}

/// Write the playlist files now. Runs on the saver thread or at exit.
/// Both files are written even when one fails, so a failure in the `.m3u`
/// file does not keep the cache from the next start.
fn save_files(tracks: &[Track]) -> Result<(), String> {
    let path = saved_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let m3u = std::fs::write(&path, to_m3u(tracks)).map_err(|e| format!("{}: {e}", path.display()));
    let cache = write_cache(tracks);
    match (m3u, cache) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(e), Ok(())) | (Ok(()), Err(e)) => Err(e),
        (Err(a), Err(b)) => Err(format!("{a}; {b}")),
    }
}

/// A list sent to the saver thread. The sender of the optional channel waits
/// until the list is on disk.
type SaveJob = (Vec<Track>, Option<Sender<()>>);

/// Save the playlist in the background, so the bar does not stop while a
/// long list is written. Only the newest list waits to be saved.
fn write_default(state: &State) {
    let tracks = state.playlist.clone();
    SAVER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let (tx, rx) = mpsc::channel::<SaveJob>();
            std::thread::spawn(move || {
                while let Ok((mut tracks, mut ack)) = rx.recv() {
                    while let Ok((newer, newer_ack)) = rx.try_recv() {
                        tracks = newer;
                        if newer_ack.is_some() {
                            ack = newer_ack;
                        }
                    }
                    if let Err(e) = save_files(&tracks) {
                        crate::warn!("media: cannot save the playlist: {e}");
                    }
                    if let Some(ack) = ack {
                        let _ = ack.send(());
                    }
                }
            });
            *slot = Some(tx);
        }
        if let Some(tx) = slot.as_ref() {
            if tx.send((tracks, None)).is_err() {
                crate::warn!("media: the playlist saver stopped");
            }
        }
    });
}

/// Write the playlist to disk now, and wait for it. Called when the program
/// closes, so the last list survives a quick exit.
pub fn flush() {
    let tracks = STATE.try_with(|s| {
        let st = s.borrow();
        if !st.loaded {
            return None;
        }
        Some(st.playlist.clone())
    });
    let Ok(Some(tracks)) = tracks else {
        return;
    };
    let waited = SAVER
        .try_with(|slot| {
            let slot = slot.borrow();
            let Some(tx) = slot.as_ref() else {
                return false;
            };
            let (ack_tx, ack_rx) = mpsc::channel::<()>();
            if tx.send((tracks.clone(), Some(ack_tx))).is_err() {
                return false;
            }
            ack_rx.recv_timeout(Duration::from_secs(3)).is_ok()
        })
        .unwrap_or(false);
    if !waited {
        // No saver thread, or it did not finish: write here.
        if let Err(e) = save_files(&tracks) {
            crate::warn!("media: cannot save the playlist: {e}");
        }
    }
}

/// Save the playlist as an `.m3u` file. Returns how many songs it has.
pub fn save_m3u(path: &Path) -> Result<usize, String> {
    STATE.with(|s| {
        let st = s.borrow();
        std::fs::write(path, to_m3u(&st.playlist)).map_err(|e| e.to_string())?;
        Ok(st.playlist.len())
    })
}

/// The title of a song: its file name without the folder and extension.
pub fn title_from_path(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default()
}

/// True for a file the player can decode.
pub fn is_audio(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "mp3" | "flac" | "wav" | "ogg" | "oga" | "opus" | "m4a" | "aac"
    )
}

/// True for a playlist file the player reads.
fn is_playlist(path: &Path) -> bool {
    matches!(extension(path).as_str(), "m3u" | "m3u8" | "pls")
}

/// A playlist line that names a stream, not a file on disk.
fn is_web(line: &str) -> bool {
    line.contains("://")
}

/// A path from a playlist, resolved against the folder of the playlist file.
fn resolve(line: &str, base: &Path) -> PathBuf {
    let path = PathBuf::from(line.trim());
    if path.is_absolute() {
        path
    } else {
        base.join(path)
    }
}

/// Visit each local file line of an `.m3u` / `.m3u8` playlist, in order,
/// with its title when the playlist has one.
fn for_each_m3u(text: &str, base: &Path, mut visit: impl FnMut(PathBuf, Option<String>)) {
    let mut title: Option<String> = None;
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("#EXTINF:") {
            if let Some((_, name)) = rest.split_once(',') {
                let name = name.trim();
                if !name.is_empty() {
                    title = Some(name.to_string());
                }
            }
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if is_web(line) {
            title = None;
            continue;
        }
        visit(resolve(line, base), title.take());
    }
}

/// Read an extended or plain `.m3u` / `.m3u8` playlist.
#[cfg(test)]
pub fn parse_m3u(text: &str, base: &Path) -> Vec<Track> {
    let mut out = Vec::new();
    for_each_m3u(text, base, |path, title| out.push(Track::new(path, title)));
    out
}

/// The file lines of a `.pls` playlist, in `FileN` number order, with their
/// titles.
fn pls_entries(text: &str, base: &Path) -> Vec<(PathBuf, Option<String>)> {
    let mut files: Vec<(u32, PathBuf)> = Vec::new();
    let mut titles: HashMap<u32, String> = HashMap::new();
    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        let value = value.trim().trim_matches('"');
        if let Some(num) = key.strip_prefix("file") {
            if let Ok(n) = num.parse::<u32>() {
                if !is_web(value) && !value.is_empty() {
                    files.push((n, resolve(value, base)));
                }
            }
        } else if let Some(num) = key.strip_prefix("title") {
            if let Ok(n) = num.parse::<u32>() {
                if !value.is_empty() {
                    titles.insert(n, value.to_string());
                }
            }
        }
    }
    files.sort_by_key(|(n, _)| *n);
    files
        .into_iter()
        .map(|(n, path)| (path, titles.remove(&n)))
        .collect()
}

/// Read a `.pls` playlist. The `FileN` keys are kept in number order.
#[cfg(test)]
pub fn parse_pls(text: &str, base: &Path) -> Vec<Track> {
    pls_entries(text, base)
        .into_iter()
        .map(|(path, title)| Track::new(path, title))
        .collect()
}

/// Add the audio files of a folder, and of its subfolders, by name.
fn scan_folder(dir: &Path, emit: &mut dyn FnMut(Track), depth: u32) {
    if depth > 16 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|e| e.path())).collect();
    paths.sort_by(|a, b| {
        let name = |p: &Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        };
        name(a).cmp(&name(b))
    });
    for path in paths {
        if path.is_dir() {
            scan_folder(&path, emit, depth + 1);
        } else if is_audio(&path) {
            emit(Track::new(path, None));
        }
    }
}

fn path_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

/// The file that keeps the shuffle mode between starts.
fn shuffle_path() -> PathBuf {
    crate::config::config_dir().join("shuffle.txt")
}

fn load_shuffle() -> bool {
    std::fs::read_to_string(shuffle_path())
        .map(|s| s.trim() == "1")
        .unwrap_or(false)
}

fn save_shuffle(on: bool) {
    let path = shuffle_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, if on { "1" } else { "0" }) {
        crate::warn!("media: cannot save the shuffle mode: {e}");
    }
}

/// The file that keeps the last song and its position between starts.
fn progress_path() -> PathBuf {
    crate::config::config_dir().join("position.txt")
}

/// The song path and its position in seconds from the last run.
fn load_progress() -> Option<(String, f64)> {
    let text = std::fs::read_to_string(progress_path()).ok()?;
    let mut lines = text.lines();
    let seconds: f64 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    if path.is_empty() {
        None
    } else {
        Some((path_key(Path::new(path)), seconds.max(0.0)))
    }
}

/// Save the song and its position in the background, so the bar does not wait
/// on the disk. Only the newest text waits to be written.
fn save_progress(seconds: f64, path: Option<&Path>) {
    let text = match path {
        Some(p) => format!("{seconds:.3}\n{}\n", p.display()),
        None => String::new(),
    };
    SAVER_PROGRESS.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let (tx, rx) = mpsc::channel::<String>();
            std::thread::spawn(move || {
                let file = progress_path();
                if let Some(dir) = file.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                while let Ok(mut text) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        text = newer;
                    }
                    let _ = std::fs::write(&file, text);
                }
            });
            *slot = Some(tx);
        }
        if let Some(tx) = slot.as_ref() {
            if tx.send(text).is_err() {
                crate::warn!("media: the progress saver stopped");
            }
        }
    });
}

/// A song ready to play: the normal decoder, or the Ogg Opus decoder when the
/// normal one does not know the file's format.
enum TrackSource {
    Standard(Decoder<BufReader<File>>),
    Opus(Box<crate::opus::OpusSource<File>>),
}

impl Iterator for TrackSource {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        match self {
            TrackSource::Standard(source) => source.next(),
            TrackSource::Opus(source) => source.next(),
        }
    }
}

impl Source for TrackSource {
    fn current_span_len(&self) -> Option<usize> {
        match self {
            TrackSource::Standard(source) => source.current_span_len(),
            TrackSource::Opus(source) => source.current_span_len(),
        }
    }

    fn channels(&self) -> ChannelCount {
        match self {
            TrackSource::Standard(source) => source.channels(),
            TrackSource::Opus(source) => source.channels(),
        }
    }

    fn sample_rate(&self) -> SampleRate {
        match self {
            TrackSource::Standard(source) => source.sample_rate(),
            TrackSource::Opus(source) => source.sample_rate(),
        }
    }

    fn total_duration(&self) -> Option<Duration> {
        match self {
            TrackSource::Standard(source) => source.total_duration(),
            TrackSource::Opus(source) => source.total_duration(),
        }
    }

    fn try_seek(&mut self, pos: Duration) -> Result<(), SeekError> {
        match self {
            TrackSource::Standard(source) => source.try_seek(pos),
            TrackSource::Opus(source) => source.try_seek(pos),
        }
    }
}

/// The audio output and its queue. The player is declared first, so it is
/// dropped before the device it plays through.
struct Audio {
    player: Player,
    _sink: MixerDeviceSink,
}

impl Audio {
    fn open() -> Result<Audio, String> {
        let sink = rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| e.to_string())?;
        let player = Player::connect_new(sink.mixer());
        Ok(Audio {
            player,
            _sink: sink,
        })
    }
}

struct State {
    playlist: Vec<Track>,
    /// The paths in the playlist, in lowercase, to find duplicate songs fast.
    paths: HashSet<String>,
    current: Option<usize>,
    playing: bool,
    version: u64,
    audio: Option<Audio>,
    /// How many bars show the media module.
    users: usize,
    /// True after the saved playlist was read, once.
    loaded: bool,
    /// How many playlist imports run on worker threads now.
    importing: usize,
    /// How many songs the current import has added so far.
    imported: usize,
    /// True while a random song plays after each song ends.
    shuffle: bool,
    /// 0 off, 1 repeat the whole list, 2 repeat the current song.
    repeat: u8,
    /// The songs played before the current one, newest last (for shuffle).
    history: Vec<usize>,
    /// Where to resume the current song on its next start.
    resume: Option<(usize, Duration)>,
    /// The saved song path and position from the last run, until it loads.
    restore: Option<(String, f64)>,
    /// When the progress file was last written.
    last_save: Instant,
    /// The state of the random number generator for shuffle.
    rng: u64,
    /// Counts the changes to the songs in the playlist.
    list_version: u64,
    /// The length of the current song, in seconds, or 0 when unknown.
    duration: f64,
    /// A song that did not start, waiting for the user's choice in the error
    /// dialog.
    failure: Option<Failure>,
    /// Goes up with each failure, so the dialog knows when it changed.
    failure_seq: u64,
}

/// Why a song could not start.
enum StartError {
    /// The audio output itself did not open.
    Audio(String),
    /// The song cannot be played.
    Track(String),
}

/// The result of trying a row of songs until one plays.
enum TryOutcome {
    Playing,
    Failed { index: usize, reason: String },
    Audio(String),
    Empty,
}

impl State {
    fn bump(&mut self) {
        self.version = self.version.wrapping_add(1);
    }

    fn ensure_audio(&mut self) -> Result<(), String> {
        if self.audio.is_none() {
            self.audio = Some(Audio::open()?);
        }
        Ok(())
    }

    /// Play one song the user asked for, from its start. When it cannot play,
    /// select it stopped and show the error dialog.
    fn play(&mut self, index: usize) -> bool {
        if index >= self.playlist.len() {
            return false;
        }
        match self.start(index, true) {
            Ok(()) => true,
            Err(StartError::Audio(e)) => {
                crate::warn!("media: cannot open the audio output: {e}");
                self.play_failed(index)
            }
            Err(StartError::Track(reason)) => {
                self.fail(index, reason);
                false
            }
        }
    }

    /// The song could not start: keep it selected, stopped, and update the bars.
    fn play_failed(&mut self, index: usize) -> bool {
        self.current = Some(index);
        self.playing = false;
        self.duration = 0.0;
        self.bump();
        false
    }

    /// The song cannot play: select it stopped and keep the reason for the
    /// error dialog.
    fn fail(&mut self, index: usize, reason: String) {
        if let Some(audio) = &self.audio {
            audio.player.clear();
        }
        let track = self.playlist.get(index);
        self.current = Some(index);
        self.playing = false;
        self.duration = 0.0;
        self.failure_seq = self.failure_seq.wrapping_add(1);
        self.failure = Some(Failure {
            index,
            id: self.failure_seq,
            title: track.map(|t| t.title.clone()).unwrap_or_default(),
            path: track.map(|t| t.path.clone()).unwrap_or_default(),
            reason,
        });
        self.store_progress(Some(0.0));
        self.bump();
    }

    /// Start one song. `remember` adds the old song to the history. On failure
    /// nothing changes, so the caller decides what to do next.
    fn start(&mut self, index: usize, remember: bool) -> Result<(), StartError> {
        let track = self
            .playlist
            .get(index)
            .ok_or_else(|| StartError::Track("The song is not in the playlist.".to_string()))?;
        let path = track.path.clone();
        if let Err(e) = self.ensure_audio() {
            return Err(StartError::Audio(e));
        }
        let file = File::open(&path).map_err(|e| {
            let reason = if e.kind() == std::io::ErrorKind::NotFound {
                "The file is missing. Check that its drive or folder is available.".to_string()
            } else {
                format!("The file cannot be opened: {e}")
            };
            StartError::Track(reason)
        })?;
        let decoder = match Decoder::try_from(file) {
            Ok(d) => TrackSource::Standard(d),
            Err(e) => match File::open(&path)
                .ok()
                .and_then(|f| crate::opus::OpusSource::new(f).ok())
            {
                Some(source) => TrackSource::Opus(Box::new(source)),
                None => return Err(StartError::Track(format!("The file cannot be played: {e}"))),
            },
        };
        let duration = decoder
            .total_duration()
            .or_else(|| {
                read_from_path(&path)
                    .ok()
                    .map(|file| file.properties().duration())
            })
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let old = self.current;
        // A restored position is used once, when that song starts.
        let seek = match self.resume.take() {
            Some((i, pos)) if i == index => Some(pos),
            Some(pair) => {
                self.resume = Some(pair);
                None
            }
            None => None,
        };
        if let Some(audio) = &self.audio {
            audio.player.clear();
            audio.player.append(decoder);
            audio.player.play();
            if let Some(pos) = seek {
                let _ = audio.player.try_seek(pos);
            }
        }
        if remember {
            if let Some(old) = old {
                if old != index {
                    self.history.push(old);
                    if self.history.len() > 256 {
                        self.history.remove(0);
                    }
                }
            }
        }
        self.current = Some(index);
        self.playing = true;
        self.failure = None;
        self.duration = duration;
        let mut seconds = self.position();
        if seconds.is_nan() || seconds < 0.0 {
            seconds = 0.0;
        }
        save_progress(seconds, Some(&path));
        self.last_save = Instant::now();
        self.bump();
        Ok(())
    }

    /// Try the songs in `order` until one plays. When none plays, the first
    /// failure is kept for the error dialog.
    fn try_order(&mut self, order: &[usize], remember: bool) -> TryOutcome {
        let mut first: Option<(usize, String)> = None;
        for &index in order {
            match self.start(index, remember) {
                Ok(()) => return TryOutcome::Playing,
                Err(StartError::Audio(e)) => return TryOutcome::Audio(e),
                Err(StartError::Track(reason)) => {
                    if first.is_none() {
                        first = Some((index, reason));
                    }
                }
            }
        }
        match first {
            Some((index, reason)) => TryOutcome::Failed { index, reason },
            None => TryOutcome::Empty,
        }
    }

    /// Remove one song from the list. Returns false when the index is out of
    /// range. Removing the current song stops the sound.
    fn remove_at(&mut self, index: usize) -> bool {
        if index >= self.playlist.len() {
            return false;
        }
        let removed = self.playlist.remove(index);
        self.paths.remove(&path_key(&removed.path));
        self.history.retain(|&i| i != index);
        for i in self.history.iter_mut() {
            if *i > index {
                *i -= 1;
            }
        }
        if let Some((ri, _)) = &mut self.resume {
            if *ri == index {
                self.resume = None;
            } else if *ri > index {
                *ri -= 1;
            }
        }
        if self.failure.as_ref().is_some_and(|f| f.index == index) {
            self.failure = None;
        } else if let Some(f) = &mut self.failure {
            if f.index > index {
                f.index -= 1;
            }
        }
        if let Some(current) = self.current {
            if index == current {
                if let Some(audio) = &self.audio {
                    audio.player.clear();
                }
                self.current = None;
                self.playing = false;
                self.duration = 0.0;
                save_progress(0.0, None);
                self.last_save = Instant::now();
            } else if index < current {
                self.current = Some(current - 1);
            }
        }
        true
    }

    /// How far the current song has played, in seconds.
    fn position(&self) -> f64 {
        if let Some(audio) = &self.audio {
            return audio.player.get_pos().as_secs_f64();
        }
        self.resume.map(|(_, d)| d.as_secs_f64()).unwrap_or(0.0)
    }

    /// How far the current song has played for the seek bar: the audio
    /// position when it is loaded, else the place it will resume from.
    fn shown_position(&self) -> f64 {
        if let Some(audio) = &self.audio {
            if !audio.player.empty() {
                let secs = audio.player.get_pos().as_secs_f64();
                if secs.is_finite() && secs >= 0.0 {
                    return secs;
                }
            }
        }
        match (self.current, self.resume) {
            (Some(i), Some((ri, d))) if i == ri => d.as_secs_f64(),
            _ => 0.0,
        }
    }

    /// Write the current song and its position for the next start.
    fn store_progress(&mut self, seconds: Option<f64>) {
        let path = self
            .current
            .and_then(|i| self.playlist.get(i))
            .map(|t| t.path.clone());
        let secs = match seconds {
            Some(s) => s,
            None => self.position(),
        };
        save_progress(
            if secs.is_finite() { secs.max(0.0) } else { 0.0 },
            path.as_deref(),
        );
        self.last_save = Instant::now();
    }

    /// A random song of the playlist. It is not the current song, when the
    /// playlist has more than one song.
    fn random_index(&mut self) -> Option<usize> {
        let len = self.playlist.len();
        if len == 0 {
            return None;
        }
        let mut x = self.rng;
        if x == 0 {
            x = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0)
                ^ 0x9e37_79b9_7f4a_7c15;
            if x == 0 {
                x = 0x9e37_79b9_7f4a_7c15;
            }
        }
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        let mut index = (x % len as u64) as usize;
        if len > 1 {
            if let Some(c) = self.current {
                if index == c {
                    index = (c + 1 + ((x >> 32) as usize % (len - 1))) % len;
                }
            }
        }
        Some(index)
    }

    /// Play a random song. Tries the other songs when one cannot be opened.
    fn play_random(&mut self) -> bool {
        let len = self.playlist.len();
        if len == 0 {
            return false;
        }
        let mut tried = vec![false; len];
        let mut left = len;
        let mut first: Option<(usize, String)> = None;
        while left > 0 {
            let Some(start) = self.random_index() else {
                break;
            };
            let mut index = start;
            while tried[index] {
                index = (index + 1) % len;
            }
            tried[index] = true;
            left -= 1;
            match self.start(index, true) {
                Ok(()) => return true,
                Err(StartError::Audio(e)) => {
                    crate::warn!("media: cannot open the audio output: {e}");
                    return false;
                }
                Err(StartError::Track(reason)) => {
                    if first.is_none() {
                        first = Some((index, reason));
                    }
                }
            }
        }
        if let Some((index, reason)) = first {
            self.fail(index, reason);
        }
        false
    }

    /// Move to the next song after the current one ends. In shuffle mode it
    /// picks a random song; otherwise it stops at the end of the playlist.
    fn tick(&mut self) {
        if !self.playing {
            return;
        }
        let ended = self.audio.as_ref().is_some_and(|a| a.player.empty());
        if !ended {
            if self.last_save.elapsed() >= Duration::from_secs(3) {
                self.store_progress(None);
            }
            return;
        }
        if self.repeat == 2 {
            if let Some(c) = self.current {
                match self.start(c, false) {
                    Ok(()) => return,
                    Err(StartError::Track(reason)) => {
                        self.fail(c, reason);
                        return;
                    }
                    Err(StartError::Audio(e)) => {
                        crate::warn!("media: cannot open the audio output: {e}");
                    }
                }
            }
            self.playing = false;
            self.store_progress(Some(0.0));
            self.bump();
            return;
        }
        if self.shuffle {
            if !self.play_random() && self.failure.is_none() {
                self.playing = false;
                self.store_progress(Some(0.0));
                self.bump();
            }
            return;
        }
        let len = self.playlist.len();
        let start = match self.current {
            Some(c) if len > 0 => (c + 1) % len,
            _ => 0,
        };
        let mut order: Vec<usize> = (start..len).collect();
        if self.repeat == 1 {
            order.extend(0..start);
        }
        match self.try_order(&order, true) {
            TryOutcome::Playing => return,
            TryOutcome::Failed { index, reason } => {
                self.fail(index, reason);
                return;
            }
            TryOutcome::Audio(e) => {
                crate::warn!("media: cannot open the audio output: {e}");
            }
            TryOutcome::Empty => {}
        }
        self.playing = false;
        self.store_progress(Some(0.0));
        self.bump();
    }
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State {
        playlist: Vec::new(),
        paths: HashSet::new(),
        current: None,
        playing: false,
        version: 0,
        audio: None,
        users: 0,
        loaded: false,
        importing: 0,
        imported: 0,
        shuffle: false,
        repeat: 0,
        history: Vec::new(),
        resume: None,
        restore: None,
        last_save: Instant::now(),
        rng: 0,
        list_version: 0,
        duration: 0.0,
        failure: None,
        failure_seq: 0,
    });
    /// Playlist additions that run on a worker thread, with the playlist
    /// generation they belong to.
    static PENDING: RefCell<Vec<(u64, Receiver<Vec<Track>>)>> = const { RefCell::new(Vec::new()) };
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    /// Sends the playlist to the thread that writes it to disk.
    static SAVER: RefCell<Option<Sender<SaveJob>>> = const { RefCell::new(None) };
    /// Sends the progress text to the thread that writes it to disk.
    static SAVER_PROGRESS: RefCell<Option<Sender<String>>> = const { RefCell::new(None) };
}

/// A bar started to show the media module.
pub fn add_user() {
    let saved = STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.users += 1;
        if st.loaded {
            return None;
        }
        st.loaded = true;
        st.shuffle = load_shuffle();
        st.restore = load_progress();
        // The cache holds the songs and their tags, so the list shows at once,
        // as it was at the last save, even when a drive is offline.
        if let Some(tracks) = load_cache() {
            for track in tracks {
                let key = path_key(&track.path);
                if st.paths.insert(key.clone()) {
                    let index = st.playlist.len();
                    st.playlist.push(track);
                    if st.current.is_none() {
                        if let Some((saved, secs)) = st.restore.clone() {
                            if saved == key {
                                st.restore = None;
                                st.current = Some(index);
                                st.resume = Some((index, Duration::from_secs_f64(secs)));
                            }
                        }
                    }
                }
            }
            if !st.playlist.is_empty() {
                st.list_version = st.list_version.wrapping_add(1);
                st.bump();
            }
            return None;
        }
        let path = saved_path();
        path.is_file().then_some(path)
    });
    // No cache yet: read an old saved playlist on a worker thread.
    if let Some(path) = saved {
        add_paths(&[path]);
    }
}

/// Read the saved playlist from disk again, after a settings backup puts new
/// playlist files in place. Playback stops and the list shows the restored
/// songs.
pub fn reload_saved() {
    // Use the cache when there is one. A backup or an older setup may have
    // only the playlist file, so read that too when the cache is missing.
    let tracks = load_cache().unwrap_or_else(|| {
        let path = saved_path();
        let mut tracks = Vec::new();
        if path.is_file() {
            collect_tracks(&[path], &mut |track| tracks.push(track));
        }
        tracks
    });
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.loaded {
            return;
        }
        if let Some(audio) = &st.audio {
            audio.player.clear();
        }
        st.audio = None;
        st.playing = false;
        st.failure = None;
        st.resume = None;
        st.restore = None;
        st.current = None;
        st.history.clear();
        st.playlist.clear();
        st.paths.clear();
        for track in tracks {
            if st.paths.insert(path_key(&track.path)) {
                st.playlist.push(track);
            }
        }
        st.list_version = st.list_version.wrapping_add(1);
        st.bump();
    });
}

/// A bar stopped showing the media module. When no bar shows it, the sound
/// stops; the playlist stays for the next time. A module can be dropped while
/// the program closes, after its thread-local state is gone: that is fine.
pub fn remove_user() {
    let _ = STATE.try_with(|s| {
        let mut st = s.borrow_mut();
        st.users = st.users.saturating_sub(1);
        if st.users == 0 && (st.audio.is_some() || st.playing) {
            st.store_progress(None);
            st.audio = None;
            st.playing = false;
            st.resume = None;
            st.bump();
        }
    });
}

/// True while a bar shows the media module with the bar's own player.
pub fn in_use() -> bool {
    STATE.with(|s| s.borrow().users > 0)
}

/// What the bar shows about the current song.
pub fn view() -> View {
    drain_imports();
    STATE.with(|s| {
        let st = s.borrow();
        let track = st.current.and_then(|i| st.playlist.get(i));
        View {
            title: track.map(|t| t.title.clone()).unwrap_or_default(),
            artist: track.map(|t| t.artist.clone()).unwrap_or_default(),
            album: track.map(|t| t.album.clone()).unwrap_or_default(),
            playing: st.playing,
            has_track: track.is_some(),
            version: st.version,
            shuffle: st.shuffle,
            repeat: st.repeat,
            track: track.map(|t| t.path.clone()),
            current: st.current,
            list_version: st.list_version,
            position: if track.is_some() {
                st.shown_position()
            } else {
                0.0
            },
            duration: if track.is_some() { st.duration } else { 0.0 },
        }
    })
}

/// The playlist, the current song, and whether it is playing.
pub fn tracks() -> (Vec<Track>, Option<usize>, bool) {
    drain_imports();
    STATE.with(|s| {
        let st = s.borrow();
        (st.playlist.clone(), st.current, st.playing)
    })
}

/// Find the songs for files, folders and playlist files. This reads tags and
/// walks folders, so it runs on a worker thread. Each song goes to `emit` as
/// soon as it is found.
fn collect_tracks(paths: &[PathBuf], emit: &mut dyn FnMut(Track)) {
    for path in paths {
        if path.is_dir() {
            scan_folder(path, emit, 0);
        } else if is_playlist(path) {
            let Ok(bytes) = std::fs::read(path) else {
                continue;
            };
            let text = String::from_utf8_lossy(&bytes);
            let base = path.parent().unwrap_or_else(|| Path::new("."));
            // Read the tags song by song, so the first songs show up while
            // the rest of a long playlist is still loading. A song whose file
            // is missing stays in the list; the player checks it at playback.
            if extension(path) == "pls" {
                for (file, title) in pls_entries(&text, base) {
                    emit(Track::new(file, title));
                }
            } else {
                for_each_m3u(&text, base, |file, title| {
                    emit(Track::new(file, title));
                });
            }
        } else if is_audio(path) && path.is_file() {
            emit(Track::new(path.clone(), None));
        }
    }
}

/// Add files, folders and playlist files to the end of the playlist. The
/// search runs on a worker thread, so the bar keeps working; the songs join
/// the playlist in small batches as they are found.
pub fn add_paths(paths: &[PathBuf]) {
    if paths.is_empty() {
        return;
    }
    let paths = paths.to_vec();
    let generation = GENERATION.with(|g| g.get());
    let (tx, rx) = mpsc::channel();
    PENDING.with(|p| p.borrow_mut().push((generation, rx)));
    std::thread::spawn(move || {
        let mut buf: Vec<Track> = Vec::new();
        let mut emit = |track: Track| {
            buf.push(track);
            if buf.len() >= 16 {
                let _ = tx.send(std::mem::take(&mut buf));
            }
        };
        collect_tracks(&paths, &mut emit);
        if !buf.is_empty() {
            let _ = tx.send(buf);
        }
    });
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.importing == 0 {
            st.imported = 0;
        }
        st.importing += 1;
        st.bump();
    });
}

/// Add the songs that the worker threads found since the last check. Returns
/// true when the playlist or the loading state changed.
fn drain_imports() {
    let (done, finished): (Vec<Vec<Track>>, usize) = PENDING.with(|p| {
        let mut pending = p.borrow_mut();
        let generation = GENERATION.with(|g| g.get());
        let mut done = Vec::new();
        let mut finished = 0;
        pending.retain(|(gen, rx)| {
            if *gen != generation {
                return false;
            }
            loop {
                match rx.try_recv() {
                    Ok(found) => done.push(found),
                    Err(mpsc::TryRecvError::Empty) => return true,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        finished += 1;
                        return false;
                    }
                }
            }
        });
        (done, finished)
    });
    if done.is_empty() && finished == 0 {
        return;
    }
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let mut added = 0;
        for found in done {
            for track in found {
                let key = path_key(&track.path);
                if st.paths.insert(key.clone()) {
                    st.playlist.push(track);
                    added += 1;
                    let index = st.playlist.len() - 1;
                    // The saved song was found: select it, ready to resume.
                    if st.current.is_none() {
                        if let Some((saved, secs)) = st.restore.clone() {
                            if saved == key {
                                st.restore = None;
                                st.current = Some(index);
                                st.resume = Some((index, Duration::from_secs_f64(secs)));
                                st.bump();
                            }
                        }
                    }
                }
            }
        }
        st.imported += added;
        st.importing = st.importing.saturating_sub(finished);
        if added > 0 {
            st.list_version = st.list_version.wrapping_add(1);
        }
        // Save as the songs join the list, so a quick exit keeps them.
        if added > 0 {
            write_default(&st);
        }
        st.bump();
    });
}

/// How many songs the current import has added, while an import is running.
/// None when nothing is loading.
pub fn loading() -> Option<usize> {
    drain_imports();
    STATE.with(|s| {
        let st = s.borrow();
        if st.importing > 0 {
            Some(st.imported)
        } else {
            None
        }
    })
}

/// Clear the playlist and stop the sound.
pub fn clear() {
    GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
    PENDING.with(|p| p.borrow_mut().clear());
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.playlist.clear();
        st.paths.clear();
        st.current = None;
        st.playing = false;
        st.audio = None;
        st.duration = 0.0;
        st.history.clear();
        st.resume = None;
        st.restore = None;
        st.failure = None;
        st.importing = 0;
        st.imported = 0;
        if st.shuffle {
            st.shuffle = false;
            save_shuffle(false);
        }
        save_progress(0.0, None);
        st.last_save = Instant::now();
        st.bump();
        st.list_version = st.list_version.wrapping_add(1);
        write_default(&st);
    });
}

/// Play one song of the playlist.
pub fn play_index(index: usize) {
    STATE.with(|s| s.borrow_mut().play(index));
}

/// Remove one song from the playlist. Removing the current song stops the
/// sound; the songs after it move up by one place.
pub fn remove_index(index: usize) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if !st.remove_at(index) {
            return;
        }
        st.bump();
        st.list_version = st.list_version.wrapping_add(1);
        write_default(&st);
    });
}

/// Turn repeat-all on or off. Repeat-one is off while repeat-all is on.
pub fn toggle_repeat_all() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.repeat = if st.repeat == 1 { 0 } else { 1 };
        st.bump();
    });
}

/// Turn repeat-one on or off. Repeat-all is off while repeat-one is on.
pub fn toggle_repeat_one() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.repeat = if st.repeat == 2 { 0 } else { 2 };
        st.bump();
    });
}

/// Move the current song to a place in it, from 0 to 1 of its length.
pub fn seek_fraction(fraction: f32) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let Some(index) = st.current else {
            return;
        };
        if st.duration <= 0.0 || !fraction.is_finite() {
            return;
        }
        let target = (fraction.clamp(0.0, 1.0) as f64) * st.duration;
        let pos = Duration::from_secs_f64(target.max(0.0));
        if let Some(audio) = &st.audio {
            if !audio.player.empty() {
                if audio.player.try_seek(pos).is_ok() {
                    st.store_progress(Some(target));
                    st.bump();
                }
                return;
            }
        }
        // Nothing is loaded yet (stopped): start there when play is pressed.
        st.resume = Some((index, pos));
        st.bump();
    });
}

/// Stop the sound. Play starts the current song again from the start.
pub fn stop() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.current.is_none() && !st.playing && st.audio.is_none() {
            return;
        }
        if let Some(audio) = &st.audio {
            audio.player.clear();
        }
        st.playing = false;
        st.resume = None;
        st.failure = None;
        st.store_progress(Some(0.0));
        st.bump();
    });
}

/// A song that could not play, for the error dialog.
pub fn failure() -> Option<Failure> {
    STATE.with(|s| s.borrow().failure.clone())
}

/// Apply the user's choice in the error dialog.
pub fn resolve_failure(action: FailAction) {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let Some(failed) = st.failure.take() else {
            return;
        };
        match action {
            FailAction::Stop => {
                st.bump();
            }
            FailAction::Skip => {
                let len = st.playlist.len();
                if len > 1 && failed.index < len {
                    let start = (failed.index + 1) % len;
                    let order: Vec<usize> = (0..len)
                        .map(|step| (start + step) % len)
                        .filter(|&i| i != failed.index)
                        .collect();
                    match st.try_order(&order, true) {
                        TryOutcome::Playing => {}
                        TryOutcome::Failed { .. } | TryOutcome::Empty => {
                            st.playing = false;
                            st.bump();
                        }
                        TryOutcome::Audio(e) => {
                            crate::warn!("media: cannot open the audio output: {e}");
                            st.playing = false;
                            st.bump();
                        }
                    }
                } else {
                    st.bump();
                }
            }
            FailAction::Remove => {
                if !st.remove_at(failed.index) {
                    st.bump();
                    return;
                }
                st.list_version = st.list_version.wrapping_add(1);
                write_default(&st);
                if st.playlist.is_empty() {
                    st.bump();
                    return;
                }
                // Try the song that moved into its place, then the rest.
                let len = st.playlist.len();
                let start = failed.index.min(len - 1);
                let order: Vec<usize> = (0..len).map(|step| (start + step) % len).collect();
                match st.try_order(&order, true) {
                    TryOutcome::Playing => {}
                    TryOutcome::Failed { index, reason } => st.fail(index, reason),
                    TryOutcome::Audio(e) => {
                        crate::warn!("media: cannot open the audio output: {e}");
                        st.playing = false;
                        st.bump();
                    }
                    TryOutcome::Empty => st.bump(),
                }
            }
        }
    });
}

/// Switch shuffle on or off. Turning it on starts a random song at once.
pub fn toggle_shuffle() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        st.shuffle = !st.shuffle;
        save_shuffle(st.shuffle);
        if st.shuffle {
            st.play_random();
        }
        st.bump();
    });
}

/// Pause or resume the current song. With nothing selected, play the first
/// song.
pub fn toggle() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        if st.playlist.is_empty() {
            return;
        }
        if st.playing {
            if let Some(audio) = &st.audio {
                audio.player.pause();
            }
            st.playing = false;
            st.store_progress(None);
            st.bump();
            return;
        }
        if let Some(index) = st.current {
            let restart = st.audio.as_ref().is_none_or(|a| a.player.empty());
            if restart {
                st.play(index);
            } else {
                if let Some(audio) = &st.audio {
                    audio.player.play();
                }
                st.playing = true;
                st.last_save = Instant::now();
                st.bump();
            }
        } else if st.shuffle {
            st.play_random();
        } else {
            st.play(0);
        }
    });
}

/// Play the next song, wrapping around at the end of the playlist.
pub fn next() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let len = st.playlist.len();
        if len == 0 {
            return;
        }
        if st.shuffle {
            st.play_random();
            return;
        }
        let index = match st.current {
            Some(c) => (c + 1) % len,
            None => 0,
        };
        st.play(index);
    });
}

/// Play the song before the current one, wrapping around at the start.
pub fn prev() {
    STATE.with(|s| {
        let mut st = s.borrow_mut();
        let len = st.playlist.len();
        if len == 0 {
            return;
        }
        if st.shuffle {
            // Go back through the songs that played before this one.
            while let Some(index) = st.history.pop() {
                if index < len && Some(index) != st.current {
                    match st.start(index, false) {
                        Ok(()) => return,
                        Err(StartError::Track(_)) => continue,
                        Err(StartError::Audio(e)) => {
                            crate::warn!("media: cannot open the audio output: {e}");
                            return;
                        }
                    }
                }
            }
            return;
        }
        let index = match st.current {
            Some(c) => (c + len - 1) % len,
            None => 0,
        };
        st.play(index);
    });
}

/// Check whether the current song ended, and move on to the next one.
pub fn tick() {
    drain_imports();
    STATE.with(|s| s.borrow_mut().tick());
    crate::smtc::sync();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_files_are_recognized() {
        assert!(is_audio(Path::new("song.mp3")));
        assert!(is_audio(Path::new("SONG.FLAC")));
        assert!(is_audio(Path::new("a/b/take.wav")));
        assert!(!is_audio(Path::new("list.m3u")));
        assert!(!is_audio(Path::new("cover.jpg")));
    }

    #[test]
    fn an_m3u_keeps_order_titles_and_relative_paths() {
        let text = "#EXTM3U\n#EXTINF:123,Artist - First\nfirst.mp3\nsub/second.flac\n#EXTINF:45,Third\nC:\\Music\\third.wav\nhttp://example.com/stream.mp3\n";
        let list = parse_m3u(text, Path::new("music"));
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].title, "First");
        assert_eq!(list[0].artist, "Artist");
        assert_eq!(list[0].path, PathBuf::from("music").join("first.mp3"));
        assert_eq!(list[1].title, "second");
        assert_eq!(list[1].album, "sub");
        assert_eq!(
            list[1].path,
            PathBuf::from("music").join("sub").join("second.flac")
        );
        assert_eq!(list[2].title, "Third");
        assert_eq!(list[2].path, PathBuf::from("C:\\Music\\third.wav"));
    }

    #[test]
    fn a_pls_sorts_by_file_number_and_uses_titles() {
        let text = "[playlist]\nNumberOfEntries=2\nFile2=two.mp3\nTitle2=Second Song\nFile1=one.ogg\nTitle1=First Song\nVersion=2\n";
        let list = parse_pls(text, Path::new("lists"));
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].title, "First Song");
        assert_eq!(list[0].path, PathBuf::from("lists").join("one.ogg"));
        assert_eq!(list[1].title, "Second Song");
        assert_eq!(list[1].path, PathBuf::from("lists").join("two.mp3"));
    }

    #[test]
    fn a_file_name_gives_a_title() {
        assert_eq!(
            title_from_path(Path::new("C:\\Music\\My Song.mp3")),
            "My Song"
        );
    }
}
