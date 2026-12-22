//! Virtual pet: a small companion drawn on the bar. It blinks and hops now and
//! then. A click pets it; a right click opens its menu with its name, its mood
//! and the three actions. The pet has no needs and never asks for care.
//!
//! The timer is a one-shot: it is set for the next blink, or for the next step
//! of a hop while the pet reacts. A still pet wakes the bar only every few
//! seconds.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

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
}

impl PetAction {
    /// The drawing code of the reaction: 1 pet, 2 feed, 3 play.
    fn code(self) -> i32 {
        match self {
            PetAction::Pet => 1,
            PetAction::Feed => 2,
            PetAction::Play => 3,
        }
    }
}

/// The last action and when it ran. Shared by every pet module on every bar.
struct Store {
    action: Option<PetAction>,
    started: Option<Instant>,
}

thread_local! {
    static STORE: RefCell<Store> = const {
        RefCell::new(Store {
            action: None,
            started: None,
        })
    };
}

/// The mood after an action, or "Content" before the first one.
fn mood_of(action: Option<PetAction>) -> &'static str {
    match action {
        Some(PetAction::Pet) => "Happy",
        Some(PetAction::Feed) => "Full",
        Some(PetAction::Play) => "Playful",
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
        },
        Some(PetAction::Feed) => match kind {
            PetKind::Robot => "charges its battery.",
            _ => "munches a treat.",
        },
        Some(PetAction::Play) => match kind {
            PetKind::Cat => "chases the yarn.",
            PetKind::Dog => "chases the ball.",
            PetKind::Robot => "spins its antenna.",
            PetKind::Bunny => "hops after the ball.",
            PetKind::Fox => "pounces on the yarn.",
        },
        None => "is happy to see you.",
    };
    format!("{name} {line}")
}

/// The pet's mood right now, for its menu.
pub fn mood() -> &'static str {
    STORE.with(|s| mood_of(s.borrow().action))
}

/// The pet's line right now, for its menu.
pub fn message() -> String {
    let cfg = crate::config::file_config();
    STORE.with(|s| message_of(s.borrow().action, cfg.pet.kind, &cfg.pet.name))
}

/// Pet, feed or play with the pet. Every pet module on every bar reacts. The
/// pump wakes them at once, so the hops start on the click, not on a timer.
pub fn interact(action: PetAction) {
    STORE.with(|s| {
        let mut s = s.borrow_mut();
        s.action = Some(action);
        s.started = Some(Instant::now());
    });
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
}

/// The state one bar's pet keeps between timer ticks.
struct Inner {
    weak: RefCell<Option<slint::Weak<PanelWindow>>>,
    /// When the next blink starts.
    blink_at: Cell<Instant>,
    /// When the current blink ends, while the eyes are shut.
    blink_until: Cell<Option<Instant>>,
    /// How many blinks have run; spreads the gaps out so the pet looks alive.
    blinks: Cell<u32>,
    shown: RefCell<Shown>,
}

impl Inner {
    /// Push the look at this moment into the bar, when it changed. Returns the
    /// setting: the eyes blink again 2.2 to 4.8 seconds after each blink.
    fn push(&self) {
        let Some(ui) = self.weak.borrow().as_ref().and_then(|weak| weak.upgrade()) else {
            return;
        };
        let now = Instant::now();
        if now >= self.blink_at.get() {
            self.blink_until
                .set(Some(now + Duration::from_millis(BLINK_MS)));
            let n = self.blinks.get().wrapping_add(1);
            self.blinks.set(n);
            self.blink_at
                .set(now + Duration::from_millis(2200 + (n as u64 * 1370) % 2600));
        }
        let blink = self.blink_until.get().is_some_and(|until| now < until);
        let (action, started) = STORE.with(|s| {
            let s = s.borrow();
            (s.action, s.started)
        });
        let (trick, hop) = reaction_at(action, started, now);
        let next = Shown { blink, hop, trick };
        let mut last = self.shown.borrow_mut();
        if *last == next {
            return;
        }
        *last = next;
        let g = ui.global::<PetState>();
        g.set_blink(next.blink);
        g.set_hop(next.hop as f32);
        g.set_trick(next.trick);
    }

    /// How long the timer can sleep before the next change: a hop step, the
    /// start of a blink, the end of a blink, or the end of a reaction.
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
                shown: RefCell::new(Shown::default()),
            }),
            seen: Cell::new(None),
            kind: 0,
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
            format!("{}\n{} · {}", cfg.pet.name, cfg.pet.kind.label(), mood())
        });
    }

    fn start(&mut self, ui: &PanelWindow) {
        ui.global::<PetState>().on_pet(|| interact(PetAction::Pet));
        ui.global::<PetState>().on_context(crate::menu::show_pet);
        let kind = crate::config::file_config().pet.kind.code();
        self.kind = kind;
        ui.global::<PetState>().set_kind(kind);
        self.inner.weak.replace(Some(ui.as_weak()));
        self.inner.push();
        arm(&self.timer, &self.inner);
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // The kind can change in the settings window while the bar runs.
        let kind = crate::config::file_config().pet.kind.code();
        if kind != self.kind {
            self.kind = kind;
            ui.global::<PetState>().set_kind(kind);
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
