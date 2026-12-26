//! Virtual pet: a small companion drawn on the bar. It blinks and hops now and
//! then. A click pets it; a right click opens its menu with its name, its mood
//! and its actions. With the optional needs on (`[pet] needs = true`), the pet
//! is a small game: fullness and joy fall over time, each action lifts them
//! and earns XP, and XP raises its level. Play and tricks spend energy; naps
//! and time asleep bring it back. A pet without enough energy for an action
//! falls asleep instead, and the action adds no XP. The needs are saved in
//! pet_state.json beside the config file.
//!
//! The timer is a one-shot: it is set for the next blink, or for the next step
//! of a hop while the pet reacts. A still pet wakes the bar only every few
//! seconds.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use slint::{ComponentHandle, Timer, TimerMode};

use super::Module;
use crate::config::PetKind;
use crate::ui::{PanelWindow, PetState};

/// How long one reaction plays: two small hops, then a happy face.
const REACTION_MS: u64 = 1400;
/// The two hops fill the first part of the reaction, milliseconds.
const HOP_MS: u64 = 700;
/// The highest hop, logical pixels.
const HOP_PX: f32 = 4.0;
/// The step of the hops while the pet reacts, milliseconds.
const HOP_STEP_MS: u64 = 60;
/// How long the eyes stay shut on a blink, milliseconds.
const BLINK_MS: u64 = 130;

/// What the pet was asked to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PetAction {
    Pet,
    Feed,
    Play,
    Trick,
    Nap,
}

impl PetAction {
    /// The drawing code of the reaction: 1 pet, 2 feed, 3 play, 4 trick. A nap
    /// has no hop or badge.
    fn code(self) -> i32 {
        match self {
            PetAction::Pet => 1,
            PetAction::Feed => 2,
            PetAction::Play => 3,
            PetAction::Trick => 4,
            PetAction::Nap => 0,
        }
    }

    /// The energy the action needs. Petting, feeding and napping cost none.
    fn energy_cost(self) -> f32 {
        match self {
            PetAction::Play => 10.0,
            PetAction::Trick => 4.0,
            PetAction::Pet | PetAction::Feed | PetAction::Nap => 0.0,
        }
    }
}

/// The virtual pet game: its meters (0 to 100), its XP and the time the
/// numbers were last true, in seconds since 1970.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Needs {
    fullness: f32,
    joy: f32,
    energy: f32,
    xp: u32,
    last: u64,
    /// True while the pet sleeps and its energy comes back. Older save files
    /// have no such field, so they start awake.
    #[serde(default)]
    asleep: bool,
}

impl Default for Needs {
    fn default() -> Self {
        Needs {
            fullness: 80.0,
            joy: 80.0,
            energy: 80.0,
            xp: 0,
            last: 0,
            asleep: false,
        }
    }
}

/// XP needed for each level.
const XP_PER_LEVEL: u32 = 50;
/// How fast fullness, joy and energy fall while the pet is awake, per hour.
const FULLNESS_PER_HOUR: f32 = 10.0;
const JOY_PER_HOUR: f32 = 6.0;
const ENERGY_PER_HOUR: f32 = 5.0;
/// How fast energy comes back while the pet sleeps, per hour: one point every
/// ten seconds, so a full nap takes a little over a quarter of an hour.
const SLEEP_PER_HOUR: f32 = 360.0;

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn needs_path() -> std::path::PathBuf {
    crate::config::config_dir().join("pet_state.json")
}

/// Let the meters change for the time since they were last saved. Fullness
/// and joy fall; energy falls while the pet is awake and comes back while it
/// sleeps. A pet that reaches full energy wakes up. Three days away is the
/// most that counts, so a long break leaves the pet at zero, not below it.
fn decay(needs: &mut Needs, now: u64) {
    let hours = (now.saturating_sub(needs.last) as f32 / 3600.0).min(72.0);
    needs.fullness = (needs.fullness - FULLNESS_PER_HOUR * hours).clamp(0.0, 100.0);
    needs.joy = (needs.joy - JOY_PER_HOUR * hours).clamp(0.0, 100.0);
    if needs.asleep {
        needs.energy = (needs.energy + SLEEP_PER_HOUR * hours).clamp(0.0, 100.0);
        if needs.energy >= 100.0 {
            needs.energy = 100.0;
            needs.asleep = false;
        }
    } else {
        needs.energy = (needs.energy - ENERGY_PER_HOUR * hours).clamp(0.0, 100.0);
    }
    needs.last = now;
}

/// The level from the XP: one at the start, one more each 50 XP.
fn level_of(xp: u32) -> u32 {
    1 + xp / XP_PER_LEVEL
}

/// What one action did to the game.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
    /// The action ran.
    Done,
    /// The action ran and raised the level to this number.
    LevelUp(u32),
    /// The pet was too tired: it fell asleep, and the action did nothing.
    TooTired,
    /// The pet is asleep, so the action did nothing.
    Asleep,
    /// The pet went to sleep for a nap.
    Napped,
    /// The pet woke up from its nap.
    Woke,
}

impl Outcome {
    /// True when the action ran and earned its XP.
    fn performed(self) -> bool {
        matches!(self, Outcome::Done | Outcome::LevelUp(_))
    }
}

/// Apply one action to the meters and the XP. An action that needs more
/// energy than the pet has is not performed: the pet falls asleep instead, so
/// no meter changes and no XP is earned. A nap is always possible.
fn apply_action(needs: &mut Needs, action: PetAction) -> Outcome {
    // Nap puts the pet to sleep; Nap again wakes it early.
    if action == PetAction::Nap {
        needs.asleep = !needs.asleep;
        return if needs.asleep {
            Outcome::Napped
        } else {
            Outcome::Woke
        };
    }
    if needs.asleep {
        return Outcome::Asleep;
    }
    if needs.energy < action.energy_cost() {
        needs.asleep = true;
        return Outcome::TooTired;
    }
    let (fullness, joy, energy, xp) = match action {
        PetAction::Pet => (0.0, 10.0, 0.0, 5),
        PetAction::Feed => (25.0, 2.0, 0.0, 5),
        PetAction::Play => (0.0, 20.0, -10.0, 8),
        PetAction::Trick => (0.0, 8.0, -4.0, 8),
        PetAction::Nap => (0.0, 0.0, 0.0, 0),
    };
    let before = level_of(needs.xp);
    needs.fullness = (needs.fullness + fullness).clamp(0.0, 100.0);
    needs.joy = (needs.joy + joy).clamp(0.0, 100.0);
    needs.energy = (needs.energy + energy).clamp(0.0, 100.0);
    needs.xp = needs.xp.saturating_add(xp);
    let after = level_of(needs.xp);
    if after > before {
        Outcome::LevelUp(after)
    } else {
        Outcome::Done
    }
}

/// The saved needs with the time away applied, or the starting meters.
fn load_needs(now: u64) -> Needs {
    let mut needs: Needs = std::fs::read_to_string(needs_path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    if needs.last == 0 {
        needs.last = now;
    }
    decay(&mut needs, now);
    needs
}

fn save_needs(needs: &Needs) {
    let dir = crate::config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(text) = serde_json::to_string_pretty(needs) {
        if let Err(e) = std::fs::write(needs_path(), text) {
            crate::warn!("pet: could not save its needs: {e}");
        }
    }
}

/// The flow of the game across the bars: one save at a time.
static NEEDS_LOCK: Mutex<()> = Mutex::new(());

/// The pet's needs if the game is on: never-failing, empty when it is off.
fn game_needs() -> Option<Needs> {
    if !crate::config::file_config().pet.needs {
        return None;
    }
    let _guard = NEEDS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    Some(load_needs(now_secs()))
}

/// The game lines for the pet's menu and tooltip: the meters, then the level.
/// Empty while the needs option is off.
pub fn status() -> Vec<String> {
    let Some(needs) = game_needs() else {
        return Vec::new();
    };
    let level = level_of(needs.xp);
    let to_next = XP_PER_LEVEL - needs.xp % XP_PER_LEVEL;
    vec![
        format!(
            "Fullness {:.0}% · Joy {:.0}% · Energy {:.0}%",
            needs.fullness, needs.joy, needs.energy
        ),
        format!("Level {level} · {to_next} XP to the next"),
    ]
}

/// True while the pet sleeps in the needs game. Never true when the game is
/// off.
pub fn asleep() -> bool {
    game_needs().is_some_and(|n| n.asleep)
}

/// The reaction on show now: the badge code (0 none) and the hop height in
/// logical pixels. The pet panel uses it to animate the same reaction as the
/// bar.
pub fn reaction_now() -> (i32, i32) {
    let (action, started) = STORE.with(|s| {
        let s = s.borrow();
        (s.action, s.started)
    });
    reaction_at(action, started, Instant::now())
}

/// The numbers and lines the pet panel shows while the needs game is on.
pub struct GameStats {
    pub name: String,
    pub kind: PetKind,
    pub mood: &'static str,
    pub message: String,
    pub fullness: i32,
    pub joy: i32,
    pub energy: i32,
    pub level: u32,
    pub to_next: u32,
    /// True while the pet sleeps: its eyes stay shut and it does not blink.
    pub asleep: bool,
}

/// The pet panel's numbers, or None while the needs game is off.
pub fn stats() -> Option<GameStats> {
    let needs = game_needs()?;
    let cfg = crate::config::file_config();
    let (mood, message) = if needs.asleep {
        (
            "Asleep",
            format!(
                "{} is fast asleep. Its energy comes back while it naps.",
                cfg.pet.name
            ),
        )
    } else if let Some(level) = level_up_recent() {
        ("Proud", format!("{} reached level {level}!", cfg.pet.name))
    } else {
        (mood(), message())
    };
    Some(GameStats {
        name: cfg.pet.name.clone(),
        kind: cfg.pet.kind,
        mood,
        message,
        fullness: needs.fullness.round() as i32,
        joy: needs.joy.round() as i32,
        energy: needs.energy.round() as i32,
        level: level_of(needs.xp),
        to_next: XP_PER_LEVEL - needs.xp % XP_PER_LEVEL,
        asleep: needs.asleep,
    })
}

/// The mood the meters give: asleep, hungry, sleepy or bored when a meter is
/// low.
fn need_mood(needs: &Needs) -> Option<&'static str> {
    if needs.asleep {
        Some("Asleep")
    } else if needs.fullness < 20.0 {
        Some("Hungry")
    } else if needs.energy < 20.0 {
        Some("Sleepy")
    } else if needs.joy < 20.0 {
        Some("Bored")
    } else {
        None
    }
}

/// The last action and when it ran. Shared by every pet module on every bar.
struct Store {
    action: Option<PetAction>,
    started: Option<Instant>,
    /// The level the pet reached a moment ago, and when, so the panel can show
    /// the good news for a few seconds.
    level_up: Option<(u32, Instant)>,
}

/// How long the panel shows a level-up line, milliseconds.
const LEVEL_UP_MS: u64 = 10_000;

thread_local! {
    static STORE: RefCell<Store> = const {
        RefCell::new(Store {
            action: None,
            started: None,
            level_up: None,
        })
    };
}

/// The level the pet reached in the last few seconds, if any.
fn level_up_recent() -> Option<u32> {
    STORE.with(|s| {
        let s = s.borrow();
        let (level, at) = s.level_up?;
        if at.elapsed().as_millis() as u64 <= LEVEL_UP_MS {
            Some(level)
        } else {
            None
        }
    })
}

/// The mood after an action, or "Content" before the first one.
fn mood_of(action: Option<PetAction>) -> &'static str {
    match action {
        Some(PetAction::Pet) => "Happy",
        Some(PetAction::Feed) => "Full",
        Some(PetAction::Play) => "Playful",
        Some(PetAction::Trick) => "Show-off",
        Some(PetAction::Nap) => "Sleepy",
        None => "Content",
    }
}

/// What the pet says about the last action. The line fits the kind: a dog wags
/// its tail, a robot charges its battery.
fn message_of(action: Option<PetAction>, kind: PetKind, name: &str) -> String {
    let line = match action {
        Some(PetAction::Pet) => match kind {
            PetKind::Cat => "purrs.",
            PetKind::Dog => "wags its tail.",
            PetKind::Robot => "beeps happily.",
            PetKind::Bunny => "wiggles its nose.",
            PetKind::Fox => "flicks its ears.",
            PetKind::Panda => "leans into the pat.",
            PetKind::Penguin => "flaps its flippers.",
        },
        Some(PetAction::Feed) => match kind {
            PetKind::Robot => "charges its battery.",
            PetKind::Panda => "munches bamboo.",
            PetKind::Penguin => "swallows a fish.",
            _ => "munches a treat.",
        },
        Some(PetAction::Play) => match kind {
            PetKind::Cat => "chases the yarn.",
            PetKind::Dog => "chases the ball.",
            PetKind::Robot => "spins its antenna.",
            PetKind::Bunny => "hops after the ball.",
            PetKind::Fox => "pounces on the yarn.",
            PetKind::Panda => "rolls after the ball.",
            PetKind::Penguin => "slides after the ball.",
        },
        Some(PetAction::Trick) => match kind {
            PetKind::Cat => "rolls over.",
            PetKind::Dog => "spins in a circle.",
            PetKind::Robot => "does a little dance.",
            PetKind::Bunny => "does a binky.",
            PetKind::Fox => "plays dead, then peeks.",
            PetKind::Panda => "somersaults.",
            PetKind::Penguin => "waddles in circles.",
        },
        Some(PetAction::Nap) => "curls up to sleep.",
        None => "is happy to see you.",
    };
    format!("{name} {line}")
}

/// The pet's mood right now, for its menu.
pub fn mood() -> &'static str {
    if let Some(needs) = game_needs() {
        if let Some(low) = need_mood(&needs) {
            return low;
        }
    }
    if level_up_recent().is_some() {
        return "Proud";
    }
    STORE.with(|s| mood_of(s.borrow().action))
}

/// The pet's line right now, for its menu.
pub fn message() -> String {
    let cfg = crate::config::file_config();
    if game_needs().is_some_and(|n| n.asleep) {
        return format!("{} is fast asleep.", cfg.pet.name);
    }
    if let Some(level) = level_up_recent() {
        return format!("{} reached level {level}!", cfg.pet.name);
    }
    STORE.with(|s| message_of(s.borrow().action, cfg.pet.kind, &cfg.pet.name))
}

/// Pet, feed or play with the pet. Every pet module on every bar reacts. The
/// pump wakes them at once, so the hops start on the click, not on a timer.
/// With the needs game on, an action the pet is too tired for is not performed:
/// the pet falls asleep instead, and no XP is gained.
pub fn interact(action: PetAction) {
    let needs_on = crate::config::file_config().pet.needs;
    let mut outcome = Outcome::Done;
    if needs_on {
        let _guard = NEEDS_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut needs = load_needs(now_secs());
        outcome = apply_action(&mut needs, action);
        save_needs(&needs);
    } else if action == PetAction::Nap {
        return;
    }
    // Only a performed action plays the reaction and changes the mood. A nap
    // or a tired pet that falls asleep stays still.
    let reaction = if outcome.performed() {
        Some(action)
    } else {
        None
    };
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        s.action = reaction;
        s.started = reaction.map(|_| Instant::now());
    });
    if let Outcome::LevelUp(level) = outcome {
        let name = crate::config::file_config().pet.name.clone();
        STORE.with(|s| s.borrow_mut().level_up = Some((level, Instant::now())));
        crate::popup::show_pet_toast("Level up!", &format!("{name} reached level {level}!"));
    }
    // The pet panel, when it is open, shows the new meters and level.
    crate::popup::refresh_pet_panel();
    crate::host::request_pump();
}

/// The reaction code (0 none) and hop height (logical pixels) at this moment.
fn reaction_at(action: Option<PetAction>, started: Option<Instant>, now: Instant) -> (i32, i32) {
    let (Some(action), Some(started)) = (action, started) else {
        return (0, 0);
    };
    let elapsed = now.saturating_duration_since(started).as_millis() as u64;
    if elapsed >= REACTION_MS {
        return (0, 0);
    }
    let hop = if elapsed < HOP_MS {
        let p = elapsed as f32 / HOP_MS as f32;
        ((p * std::f32::consts::PI * 2.0).sin().abs() * HOP_PX).round() as i32
    } else {
        0
    };
    (action.code(), hop)
}

/// The values last pushed into one bar's UI.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Shown {
    blink: bool,
    hop: i32,
    trick: i32,
    asleep: bool,
}

/// How often the bar reads the sleep state of the pet, while it sleeps.
const ASLEEP_CHECK_MS: u64 = 1000;

/// The state one bar's pet keeps between timer ticks.
struct Inner {
    weak: RefCell<Option<slint::Weak<PanelWindow>>>,
    /// When the next blink starts.
    blink_at: Cell<Instant>,
    /// When the current blink ends, while the eyes are shut.
    blink_until: Cell<Option<Instant>>,
    /// How many blinks have run; spreads the gaps out so the pet looks alive.
    blinks: Cell<u32>,
    /// True when the pet is asleep: its eyes stay shut and it does not blink.
    asleep: Cell<bool>,
    /// When to read the sleep state again.
    asleep_at: Cell<Instant>,
    shown: RefCell<Shown>,
}

impl Inner {
    /// Push the look at this moment into the bar, when it changed. Returns the
    /// setting: the eyes blink again 2.2 to 4.8 seconds after each blink. A
    /// sleeping pet keeps its eyes shut and does not blink.
    fn push(&self) {
        let Some(ui) = self.weak.borrow().as_ref().and_then(|weak| weak.upgrade()) else {
            return;
        };
        let now = Instant::now();
        if now >= self.asleep_at.get() {
            self.asleep.set(asleep());
            self.asleep_at
                .set(now + Duration::from_millis(ASLEEP_CHECK_MS));
        }
        let asleep = self.asleep.get();
        if asleep {
            self.blink_until.set(None);
        } else if now >= self.blink_at.get() {
            self.blink_until
                .set(Some(now + Duration::from_millis(BLINK_MS)));
            let n = self.blinks.get().wrapping_add(1);
            self.blinks.set(n);
            self.blink_at
                .set(now + Duration::from_millis(2200 + (n as u64 * 1370) % 2600));
        }
        let blink = !asleep && self.blink_until.get().is_some_and(|until| now < until);
        let (action, started) = STORE.with(|s| {
            let s = s.borrow();
            (s.action, s.started)
        });
        let (trick, hop) = if asleep {
            (0, 0)
        } else {
            reaction_at(action, started, now)
        };
        let next = Shown {
            blink,
            hop,
            trick,
            asleep,
        };
        let mut last = self.shown.borrow_mut();
        if *last == next {
            return;
        }
        *last = next;
        let g = ui.global::<PetState>();
        g.set_blink(next.blink);
        g.set_hop(next.hop as f32);
        g.set_trick(next.trick);
        g.set_asleep(next.asleep);
    }

    /// How long the timer can sleep before the next change: a hop step, the
    /// start of a blink, the end of a blink, or the end of a reaction. A
    /// sleeping pet wakes the timer once a second to see when it wakes.
    fn next_wake(&self, now: Instant) -> Duration {
        let (action, started) = STORE.with(|s| {
            let s = s.borrow();
            (s.action, s.started)
        });
        if let (Some(_), Some(started)) = (action, started) {
            let elapsed = now.saturating_duration_since(started).as_millis() as u64;
            if elapsed < REACTION_MS {
                return Duration::from_millis(if elapsed < HOP_MS {
                    HOP_STEP_MS
                } else {
                    REACTION_MS - elapsed
                });
            }
        }
        if self.asleep.get() {
            return self.asleep_at.get().saturating_duration_since(now);
        }
        if let Some(left) = self
            .blink_until
            .get()
            .map(|until| until.saturating_duration_since(now))
        {
            if !left.is_zero() {
                return left;
            }
        }
        self.blink_at.get().saturating_duration_since(now)
    }
}

/// Set the timer for the next change.
fn arm(timer: &Rc<Timer>, inner: &Rc<Inner>) {
    let delay = inner
        .next_wake(Instant::now())
        .max(Duration::from_millis(1));
    let timer_for_cb = timer.clone();
    let inner_for_cb = inner.clone();
    timer.start(TimerMode::SingleShot, delay, move || {
        inner_for_cb.push();
        arm(&timer_for_cb, &inner_for_cb);
    });
}

pub struct PetModule {
    timer: Rc<Timer>,
    inner: Rc<Inner>,
    /// The reaction start this bar has already shown, so a new click starts
    /// the hops at once.
    seen: Cell<Option<Instant>>,
    /// The kind code on the bar now.
    kind: i32,
    /// The size code on the bar now.
    size: i32,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl PetModule {
    pub fn new() -> Self {
        PetModule {
            timer: Rc::new(Timer::default()),
            inner: Rc::new(Inner {
                weak: RefCell::new(None),
                blink_at: Cell::new(Instant::now() + Duration::from_millis(2400)),
                blink_until: Cell::new(None),
                blinks: Cell::new(0),
                asleep: Cell::new(false),
                asleep_at: Cell::new(Instant::now()),
                shown: RefCell::new(Shown::default()),
            }),
            seen: Cell::new(None),
            kind: 0,
            size: 1,
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
        }
    }
}

impl Default for PetModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for PetModule {
    fn kind(&self) -> &'static str {
        "pet"
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let cfg = crate::config::file_config();
            let mut text = format!("{}\n{} · {}", cfg.pet.name, cfg.pet.kind.label(), mood());
            for line in status() {
                text.push('\n');
                text.push_str(&line);
            }
            if cfg.pet.needs {
                text.push_str("\nClick to open its panel");
            }
            text
        });
    }

    fn start(&mut self, ui: &PanelWindow) {
        // In game mode a click opens the pet panel; without needs it pets it.
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<PetState>().on_pet(move || {
            if crate::config::file_config().pet.needs {
                if crate::popup::pet_panel_open() {
                    crate::popup::hide_pet_panel();
                } else {
                    crate::popup::open_pet_panel(offset.get(), length.get());
                }
            } else {
                interact(PetAction::Pet);
            }
        });
        ui.global::<PetState>().on_context(crate::menu::show_pet);
        let cfg = crate::config::file_config();
        let kind = cfg.pet.kind.code();
        let size = cfg.pet.size.code();
        self.kind = kind;
        self.size = size;
        ui.global::<PetState>().set_kind(kind);
        ui.global::<PetState>().set_size(size);
        self.inner.weak.replace(Some(ui.as_weak()));
        self.inner.push();
        arm(&self.timer, &self.inner);
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // The kind and the size can change in the settings window while the
        // bar runs.
        let cfg = crate::config::file_config();
        let kind = cfg.pet.kind.code();
        if kind != self.kind {
            self.kind = kind;
            ui.global::<PetState>().set_kind(kind);
        }
        let size = cfg.pet.size.code();
        if size != self.size {
            self.size = size;
            ui.global::<PetState>().set_size(size);
        }
        // A click on the pet or a menu action starts a new reaction. Start its
        // hops now, and set the timer for the steps.
        let started = STORE.with(|s| s.borrow().started);
        if started != self.seen.get() {
            self.seen.set(started);
            self.inner.push();
            arm(&self.timer, &self.inner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_action_has_a_mood_and_a_line() {
        assert_eq!(mood_of(None), "Content");
        assert_eq!(
            message_of(None, PetKind::Cat, "Mochi"),
            "Mochi is happy to see you."
        );
        assert_eq!(mood_of(Some(PetAction::Pet)), "Happy");
        assert_eq!(
            message_of(Some(PetAction::Pet), PetKind::Cat, "Pip"),
            "Pip purrs."
        );
        assert_eq!(
            message_of(Some(PetAction::Pet), PetKind::Dog, "Pip"),
            "Pip wags its tail."
        );
        assert_eq!(
            message_of(Some(PetAction::Feed), PetKind::Cat, "Pip"),
            "Pip munches a treat."
        );
        assert_eq!(
            message_of(Some(PetAction::Feed), PetKind::Robot, "Pip"),
            "Pip charges its battery."
        );
        assert_eq!(mood_of(Some(PetAction::Play)), "Playful");
        assert_eq!(
            message_of(Some(PetAction::Play), PetKind::Cat, "Pip"),
            "Pip chases the yarn."
        );
        assert_eq!(
            message_of(Some(PetAction::Play), PetKind::Dog, "Pip"),
            "Pip chases the ball."
        );
        assert_eq!(mood_of(Some(PetAction::Trick)), "Show-off");
        assert_eq!(
            message_of(Some(PetAction::Trick), PetKind::Panda, "Pip"),
            "Pip somersaults."
        );
    }

    #[test]
    fn the_game_decays_meters_and_raises_the_level() {
        let mut needs = Needs {
            fullness: 80.0,
            joy: 80.0,
            energy: 80.0,
            xp: 0,
            last: 1_000,
            asleep: false,
        };
        // Two hours later each meter fell, and nothing fell below zero.
        decay(&mut needs, 1_000 + 2 * 3600);
        assert_eq!(needs.fullness, 60.0);
        assert_eq!(needs.joy, 68.0);
        assert_eq!(needs.energy, 70.0);
        decay(&mut needs, 1_000 + 80 * 3600);
        assert_eq!(needs.fullness, 0.0);
        assert_eq!(needs.last, 1_000 + 80 * 3600);
        // Feeding fills the belly and adds XP; play spends energy.
        assert_eq!(apply_action(&mut needs, PetAction::Feed), Outcome::Done);
        assert_eq!(needs.fullness, 25.0);
        assert_eq!(needs.xp, 5);
        assert_eq!(level_of(needs.xp), 1);
        needs.energy = 30.0;
        assert_eq!(apply_action(&mut needs, PetAction::Play), Outcome::Done);
        assert_eq!(needs.energy, 20.0);
        assert_eq!(needs.xp, 13);
        needs.xp = 100;
        assert_eq!(level_of(needs.xp), 3);
    }

    #[test]
    fn a_tired_pet_sleeps_without_the_action_and_wakes_with_full_energy() {
        let mut needs = Needs {
            fullness: 50.0,
            joy: 50.0,
            energy: 5.0,
            xp: 0,
            last: 0,
            asleep: false,
        };
        // Play needs 10 energy: with 5 the pet falls asleep instead, gains no
        // XP and keeps its meters.
        assert_eq!(apply_action(&mut needs, PetAction::Play), Outcome::TooTired);
        assert!(needs.asleep);
        assert_eq!(needs.xp, 0);
        assert_eq!(needs.joy, 50.0);
        assert_eq!(needs.energy, 5.0);
        // While asleep, petting does nothing either.
        assert_eq!(apply_action(&mut needs, PetAction::Pet), Outcome::Asleep);
        assert_eq!(needs.xp, 0);
        // Ten minutes of sleep add back 60 energy; 55 is not full yet.
        decay(&mut needs, 600);
        assert_eq!(needs.energy, 65.0);
        assert!(needs.asleep);
        // The rest of the nap wakes the pet with full energy.
        decay(&mut needs, 1_500);
        assert_eq!(needs.energy, 100.0);
        assert!(!needs.asleep);
        // A nap button puts an awake pet to sleep at once, with no XP.
        assert_eq!(apply_action(&mut needs, PetAction::Nap), Outcome::Napped);
        assert!(needs.asleep);
        // Nap again wakes it early, with the energy it has so far.
        assert_eq!(apply_action(&mut needs, PetAction::Nap), Outcome::Woke);
        assert!(!needs.asleep);
        assert_eq!(needs.energy, 100.0);
    }

    #[test]
    fn levelling_up_is_reported() {
        let mut needs = Needs {
            fullness: 50.0,
            joy: 50.0,
            energy: 50.0,
            xp: 46,
            last: 0,
            asleep: false,
        };
        // Petting adds 5 XP: 51 XP is level 2.
        assert_eq!(
            apply_action(&mut needs, PetAction::Pet),
            Outcome::LevelUp(2)
        );
        assert_eq!(level_of(needs.xp), 2);
    }

    #[test]
    fn a_reaction_hops_then_settles() {
        let start = Instant::now();
        // A quarter of the hop time is the top of the first hop.
        let (trick, hop) = reaction_at(
            Some(PetAction::Play),
            Some(start),
            start + Duration::from_millis(175),
        );
        assert_eq!(trick, 3);
        assert_eq!(hop, 4);
        // After the hops the pet is still happy, but on the bar.
        let (trick, hop) = reaction_at(
            Some(PetAction::Play),
            Some(start),
            start + Duration::from_millis(1000),
        );
        assert_eq!(trick, 3);
        assert_eq!(hop, 0);
        // The reaction ends after REACTION_MS.
        let (trick, hop) = reaction_at(
            Some(PetAction::Play),
            Some(start),
            start + Duration::from_millis(REACTION_MS),
        );
        assert_eq!((trick, hop), (0, 0));
        assert_eq!(reaction_at(None, None, start), (0, 0));
    }
}
