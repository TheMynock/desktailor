//! Weather: the conditions and the temperature, and a click for the details.
//!
//! The weather belongs to the program, not to one bar. Every weather module
//! shows the same report from the shared store below, and one timer reads the
//! service for all of them: two bars never ask twice, and never show different
//! numbers. The network call blocks, so it runs on a thread of its own.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer, TimerMode};

use super::Module;
use crate::config::{BarCfg, WeatherProvider};
use crate::ui::{PanelWindow, WeatherState};
use crate::weather::{self, Report, View};

/// What every weather module shows, and the one read that fills it.
struct Store {
    report: Option<Report>,
    view: Option<View>,
    /// Goes up when a new report arrives, so each bar shows it once.
    version: u64,
    /// One read runs at a time.
    busy: bool,
    /// When the last read left for the service.
    asked: Option<Instant>,
    /// Minutes between two reads, from the config. Every bar agrees.
    every: u64,
    city: String,
    auto_location: bool,
    metric: bool,
    provider: WeatherProvider,
    alerts: bool,
    /// The last error, logged by a bar when it shows the report.
    error: Option<String>,
}

static STORE: Mutex<Store> = Mutex::new(Store {
    report: None,
    view: None,
    version: 0,
    busy: false,
    asked: None,
    every: 30,
    city: String::new(),
    auto_location: false,
    metric: false,
    provider: WeatherProvider::Auto,
    alerts: true,
    error: None,
});

fn store() -> MutexGuard<'static, Store> {
    STORE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Tell the store where the weather comes from and how often to read it. A new
/// place, new units, a new provider or a new alert option asks for a read at
/// once.
pub fn set_source(
    city: &str,
    auto_location: bool,
    metric: bool,
    every: u64,
    provider: WeatherProvider,
    alerts: bool,
) {
    let mut s = store();
    let changed = s.city != city
        || s.auto_location != auto_location
        || s.metric != metric
        || s.provider != provider
        || s.alerts != alerts;
    s.city = city.to_string();
    s.auto_location = auto_location;
    s.metric = metric;
    s.every = every.max(1);
    s.provider = provider;
    s.alerts = alerts;
    if changed {
        s.asked = None;
    }
}

/// The newest report for an island peek: the report version, the
/// temperature, the conditions and the first active alert's name when
/// there is one.
pub fn report_peek() -> (u64, String, String, Option<String>) {
    let s = store();
    match &s.view {
        Some(view) => (
            s.version,
            view.temp.clone(),
            view.summary.clone(),
            view.alerts.first().map(|a| a.event.clone()),
        ),
        None => (s.version, String::new(), String::new(), None),
    }
}

/// Read the active weather alerts in their dialog.
pub fn show_alert() {
    let view = store().view.clone();
    if let Some(view) = view {
        crate::popup::show_weather_alert(&view.alerts);
    }
}

/// Read the weather now, on a thread of its own. A read that is already on its
/// way answers for this request too.
pub fn request_refresh() {
    let (city, auto_location, metric, provider, alerts) = {
        let mut s = store();
        if s.busy {
            return;
        }
        s.busy = true;
        s.asked = Some(Instant::now());
        (
            s.city.clone(),
            s.auto_location,
            s.metric,
            s.provider,
            s.alerts,
        )
    };
    std::thread::spawn(move || {
        let answer = weather::fetch(&city, auto_location, metric, provider, alerts);
        let mut s = store();
        s.busy = false;
        match answer {
            Ok(report) => {
                s.view = Some(report.view());
                s.report = Some(report);
                s.version += 1;
                s.error = None;
            }
            Err(e) => s.error = Some(e),
        }
    });
}

/// True when the time for the next read has come.
fn due() -> bool {
    let s = store();
    if s.busy {
        return false;
    }
    match s.asked {
        None => true,
        Some(at) => at.elapsed() >= Duration::from_secs(s.every.max(1) * 60),
    }
}

/// Put the newest report on this bar, and in the panel when it is open.
fn show(ui: &PanelWindow) {
    let (report, view, error) = {
        let mut s = store();
        (s.report.clone(), s.view.clone(), s.error.take())
    };
    if let Some(e) = error {
        crate::warn!("weather: {e}");
    }
    let g = ui.global::<WeatherState>();
    let (temp, code) = match &report {
        Some(r) => (r.temp_text(), r.code as i32),
        None => ("--".to_string(), 0),
    };
    if g.get_temp() != temp.as_str() {
        g.set_temp(temp.into());
    }
    if g.get_code() != code {
        g.set_code(code);
    }
    let summary = report.as_ref().map(|r| r.summary()).unwrap_or("");
    if g.get_summary() != summary {
        g.set_summary(summary.into());
    }
    let alerts = report.as_ref().map(|r| r.alerts.len()).unwrap_or(0) as i32;
    if g.get_alerts() != alerts {
        g.set_alerts(alerts);
    }
    let open = crate::popup::weather_open();
    if g.get_open() != open {
        g.set_open(open);
    }
    if open {
        if let Some(view) = view {
            crate::popup::set_weather(view);
        }
    }
}

pub struct WeatherModule {
    /// The report version this bar shows.
    seen: Rc<Cell<u64>>,
    timer: Timer,
    /// Where the bar put the module, for the panel's place.
    offset: Rc<Cell<i32>>,
    length: Rc<Cell<i32>>,
}

impl WeatherModule {
    pub fn new() -> Self {
        WeatherModule {
            seen: Rc::new(Cell::new(0)),
            timer: Timer::default(),
            offset: Rc::new(Cell::new(0)),
            length: Rc::new(Cell::new(72)),
        }
    }
}

impl Default for WeatherModule {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for WeatherModule {
    fn kind(&self) -> &'static str {
        "weather"
    }

    fn configure(&mut self, cfg: &BarCfg) {
        set_source(
            &cfg.weather.city,
            cfg.weather.auto_location,
            cfg.weather.units.is_metric(),
            cfg.weather.refresh.max(1) as u64,
            cfg.weather.provider,
            cfg.weather.alerts,
        );
    }

    fn set_slot(&mut self, offset: i32, length: i32) {
        self.offset.set(offset);
        self.length.set(length);
    }

    fn start(&mut self, ui: &PanelWindow) {
        let offset = self.offset.clone();
        let length = self.length.clone();
        ui.global::<WeatherState>().on_toggle(move || {
            if crate::popup::weather_open() {
                crate::popup::hide_weather();
                return;
            }
            // The first fetch may still be on its way.
            let view = store().view.clone();
            let Some(view) = view else {
                return;
            };
            crate::popup::show_weather(view, offset.get(), length.get());
        });
        // A click on the warning mark: read the active alert.
        ui.global::<WeatherState>().on_alert(|| {
            let view = store().view.clone();
            if let Some(view) = view {
                crate::popup::show_weather_alert(&view.alerts);
            }
        });
        // Right click: the module's menu, with "Refresh now", the saved places
        // and the settings page.
        ui.global::<WeatherState>().on_context(|| {
            crate::popup::hide_weather();
            crate::menu::show_weather();
        });
        // Middle click: switch to the next saved place without a menu.
        ui.global::<WeatherState>().on_cycle(|| {
            let places = crate::config::file_config().weather.locations;
            if places.is_empty() {
                return;
            }
            let current = store().city.to_lowercase();
            let index = places
                .iter()
                .position(|p| p.to_lowercase() == current)
                .map(|i| (i + 1) % places.len())
                .unwrap_or(0);
            if let Err(e) = crate::popup::use_weather_place(&places[index]) {
                crate::warn!("weather: could not change the place: {e}");
            }
        });

        // Show what is known, then ask for the weather. The first bar to ask
        // reads it for every other bar too.
        self.seen.set(store().version);
        show(ui);
        if due() {
            request_refresh();
        }

        let weak = ui.as_weak();
        let seen = self.seen.clone();
        self.timer
            .start(TimerMode::Repeated, Duration::from_secs(1), move || {
                let Some(ui) = weak.upgrade() else {
                    return;
                };
                let version = store().version;
                if seen.get() != version {
                    seen.set(version);
                    show(&ui);
                }
                if due() {
                    request_refresh();
                }
            });
    }

    fn poll(&mut self, ui: &PanelWindow) {
        // An answer can arrive between two seconds: show it at once.
        let version = store().version;
        if self.seen.get() != version {
            self.seen.set(version);
            show(ui);
        }
    }

    fn pointer(&mut self, x: i32, y: i32) {
        super::tip_in_slot(self.offset.get(), self.length.get(), x, y, || {
            let s = store();
            match &s.report {
                Some(r) => {
                    let city = if s.city.trim().is_empty() || s.auto_location {
                        r.place.clone()
                    } else {
                        s.city.clone()
                    };
                    let mut text = format!("Weather\n{city}: {}", r.temp_text());
                    let alerts = r.alerts.len();
                    if alerts > 0 {
                        text.push_str(&format!(
                            "\n{alerts} active severe weather alert{}",
                            if alerts == 1 { "" } else { "s" }
                        ));
                    }
                    text
                }
                None => {
                    if s.city.trim().is_empty() {
                        "Weather\nSet a city in settings".to_string()
                    } else {
                        format!("Weather\n{}", s.city)
                    }
                }
            }
        });
    }
}
