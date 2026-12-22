//! Command: runs a command line and shows the first line it prints.
//!
//! Another module that needs a program outside the bar (a media player, a
//! weather reader) can copy this shape: the command runs on a thread, so the
//! bar never waits, and `poll` takes the answer when it is ready.

use std::cell::{Cell, RefCell};
use std::os::windows::process::CommandExt;
use std::rc::{Rc, Weak};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use slint::{ComponentHandle, Timer, TimerMode};

use super::Module;
use crate::config::{BarCfg, CommandCfg};
use crate::ui::{CommandState, PanelWindow};

/// A long line is cut here.
const MAX_CHARS: usize = 64;
/// Keeps the console window of the command from showing.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// What the module shows while it has no command.
const NO_COMMAND: &str = "Set command";

struct State {
    cfg: CommandCfg,
    /// The run in flight: its answer comes through here.
    rx: Option<Receiver<String>>,
    /// The first line of the last answer.
    line: String,
}

thread_local! {
    /// The command of the bar's module, so its menu can run it again.
    static CURRENT: RefCell<Option<Weak<RefCell<State>>>> = const { RefCell::new(None) };
}

/// Run the command again now, from the module's menu.
pub fn run_now() {
    CURRENT.with(|c| {
        if let Some(state) = c.borrow().as_ref().and_then(Weak::upgrade) {
            run(&state);
        }
    });
}

pub struct CommandModule {
    state: Rc<RefCell<State>>,
    /// Runs the command again, on the interval the config gives.
    timer: Timer,
    /// The bar, for the timer's callbacks.
    weak: Option<slint::Weak<PanelWindow>>,
    /// The text on the bar now, so an unchanged text is not pushed again.
    shown: String,
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl CommandModule {
    pub fn new() -> Self {
        CommandModule {
            state: Rc::new(RefCell::new(State {
                cfg: CommandCfg::default(),
                rx: None,
                line: String::new(),
            })),
            timer: Timer::default(),
            weak: None,
            shown: String::new(),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(0)),
        }
    }

    /// Start the timer again, at the interval the config now gives. An interval
    /// of 0 runs the command only on a click.
    fn restart(&mut self) {
        self.timer.stop();
        let interval = self.state.borrow().cfg.interval.max(0) as u64;
        let Some(weak) = self.weak.clone() else {
            return;
        };
        if interval == 0 {
            return;
        }
        let state = self.state.clone();
        self.timer.start(
            TimerMode::Repeated,
            Duration::from_secs(interval),
            move || {
                if weak.upgrade().is_some() {
                    run(&state);
                }
            },
        );
    }
}

impl Default for CommandModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for CommandModule {
    fn kind(&self) -> &'static str {
        "command"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        self.state.borrow_mut().cfg = cfg.command.clone();
        self.restart();
    }

    fn start(&mut self, ui: &PanelWindow) {
        self.weak = Some(ui.as_weak());
        CURRENT.with(|c| *c.borrow_mut() = Some(Rc::downgrade(&self.state)));
        let state = self.state.clone();
        ui.global::<CommandState>().on_run(move || {
            run(&state);
        });
        ui.global::<CommandState>()
            .on_context(|| crate::menu::show_module("command"));
        // Show the label, or the hint, before the first answer arrives.
        let text = display(&self.state.borrow());
        self.shown = text.clone();
        ui.global::<CommandState>().set_text(text.into());
        run(&self.state);
        self.restart();
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let st = self.state.borrow();
            let label = st.cfg.label.trim();
            let command = st.cfg.command.trim();
            let name = if label.is_empty() { "Command" } else { label };
            if command.is_empty() {
                format!("{name}\nNo command set")
            } else if st.line.is_empty() {
                format!("{name}\n{command}")
            } else {
                format!("{name}\n{command}\n{}", st.line)
            }
        });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        let answer = {
            let mut st = self.state.borrow_mut();
            match st.rx.take() {
                Some(rx) => match rx.try_recv() {
                    Ok(line) => Some(line),
                    Err(TryRecvError::Empty) => {
                        // Still running: keep the channel for the next poll.
                        st.rx = Some(rx);
                        None
                    }
                    Err(TryRecvError::Disconnected) => None,
                },
                None => None,
            }
        };
        if let Some(line) = answer {
            self.state.borrow_mut().line = line;
        }
        // The label or the command may have changed with a config reload.
        let text = display(&self.state.borrow());
        if text != self.shown {
            self.shown = text.clone();
            ui.global::<CommandState>().set_text(text.into());
        }
    }
}

/// The text the bar shows: the label, then the first line of the answer.
fn display(st: &State) -> String {
    if st.cfg.command.trim().is_empty() {
        return NO_COMMAND.to_string();
    }
    let label = st.cfg.label.trim();
    if st.line.is_empty() {
        return label.to_string();
    }
    if label.is_empty() {
        st.line.clone()
    } else {
        format!("{label} {}", st.line)
    }
}

/// Run the command on a thread, unless the last run has not answered yet.
fn run(state: &Rc<RefCell<State>>) {
    let command = state.borrow().cfg.command.trim().to_string();
    if command.is_empty() || state.borrow().rx.is_some() {
        return;
    }
    let (tx, rx) = mpsc::channel();
    state.borrow_mut().rx = Some(rx);
    std::thread::spawn(move || {
        let line = output(&command);
        let _ = tx.send(line);
        // Wake the bar, so `poll` takes the answer.
        crate::host::request_pump();
    });
}

/// The first line a command printed, or why it did not run.
fn output(command: &str) -> String {
    let out = std::process::Command::new("cmd")
        .arg("/C")
        .arg(command)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    match out {
        Ok(o) => first_line(&String::from_utf8_lossy(&o.stdout)),
        Err(e) => format!("cannot run: {e}"),
    }
}

fn first_line(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let mut chars = line.chars();
    let cut: String = chars.by_ref().take(MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{cut}...")
    } else {
        cut
    }
}
