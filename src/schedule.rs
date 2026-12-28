//! Time-of-day layout schedule: load a saved or built-in layout at set times
//! each day. The rows live in the config file as `[[schedule]]` tables. The
//! timer in main.rs calls `tick` about once a second on the window thread.

use std::cell::Cell;

use crate::config::{self, ScheduleEntry};

/// The layout a schedule row can switch to: a saved layout or a built-in one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleTarget {
    pub layout: String,
    pub builtin: bool,
}

/// Every layout a schedule row can pick: the saved layouts by name, then the
/// built-in layouts in their usual order.
pub fn targets() -> Vec<ScheduleTarget> {
    let mut out: Vec<ScheduleTarget> = config::layout_names()
        .into_iter()
        .map(|layout| ScheduleTarget {
            layout,
            builtin: false,
        })
        .collect();
    for (name, _) in config::BUILTIN_LAYOUTS {
        out.push(ScheduleTarget {
            layout: (*name).to_string(),
            builtin: true,
        });
    }
    out
}

/// The layout a new schedule row gets: the layout in use when it is saved or
/// built-in, otherwise the first layout on the list.
pub fn default_target() -> Option<ScheduleTarget> {
    if let Some(layout) = config::current_layout() {
        return Some(ScheduleTarget {
            layout,
            builtin: false,
        });
    }
    let name = config::layout_in_use_name();
    if config::BUILTIN_LAYOUTS.iter().any(|(n, _)| *n == name) {
        return Some(ScheduleTarget {
            layout: name,
            builtin: true,
        });
    }
    targets().into_iter().next()
}

/// The time of the next full hour, as (hour, minute), for a new schedule row.
pub fn next_hour() -> (u8, u8) {
    (next_hour_at(local_now().0), 0)
}

fn next_hour_at(hour: u8) -> u8 {
    (hour + 1) % 24
}

/// A schedule time as the settings window shows it: 12-hour time with AM or
/// PM, such as "8:00 AM". The config file keeps the 24-hour "HH:MM" form.
pub fn display_time(time: &str) -> String {
    let Some((h, m)) = config::parse_schedule_time(time) else {
        return time.to_string();
    };
    let suffix = if h < 12 { "AM" } else { "PM" };
    let hour12 = match h % 12 {
        0 => 12,
        h => h,
    };
    format!("{hour12}:{m:02} {suffix}")
}

/// The rows the settings window shows. A row whose layout is gone says so,
/// so the user can pick another one from the layout grid.
pub fn ui_rows() -> Vec<crate::ui::ScheduleRow> {
    let cfg = config::file_config();
    let targets = targets();
    cfg.schedule
        .iter()
        .map(|row| {
            let exists = targets
                .iter()
                .any(|t| t.layout == row.layout && t.builtin == row.builtin);
            let layout = if exists {
                row.layout.clone()
            } else {
                format!("{} (not found)", row.layout)
            };
            crate::ui::ScheduleRow {
                time: display_time(&row.time).into(),
                layout: layout.into(),
                mode: crate::config::schedule_mode_index(&row.mode),
            }
        })
        .collect()
}

// The last local minute the schedule looked at, on the window thread. The
// first look sets it and does not switch: a switch waits for the next time.
thread_local! {
    static LAST_CHECK: Cell<Option<i64>> = const { Cell::new(None) };
}

/// Look at the local clock. When one or more schedule times have passed since
/// the last look, load the layout of the latest of them. A long sleep or a
/// stopped computer still loads the layout of the last time that passed.
pub fn tick() {
    let (now, _) = local_minute();
    let last = LAST_CHECK.with(|c| c.get());
    if last == Some(now) {
        return;
    }
    LAST_CHECK.with(|c| c.set(Some(now)));
    let Some(last) = last else {
        return;
    };
    // The clock went back (a time change): start again from here.
    if now <= last {
        return;
    }
    let cfg = config::file_config();
    let Some(index) = due_index(&cfg.schedule, last, now) else {
        return;
    };
    let row = &cfg.schedule[index];
    if let Err(e) = apply(row) {
        crate::warn!(
            "schedule: could not load layout \"{}\": {e}",
            row.layout
        );
    }
}

/// The index of the row whose latest time on or before `now` is after `last`.
/// Minutes count from a fixed day, so a row's time wraps at midnight.
fn due_index(rows: &[ScheduleEntry], last: i64, now: i64) -> Option<usize> {
    let today = now - now.rem_euclid(1440);
    let mut best: Option<(i64, usize)> = None;
    for (i, row) in rows.iter().enumerate() {
        let Some((h, m)) = config::parse_schedule_time(&row.time) else {
            continue;
        };
        let mut when = today + h as i64 * 60 + m as i64;
        if when > now {
            when -= 1440;
        }
        if when > last && best.is_none_or(|(t, _)| when >= t) {
            best = Some((when, i));
        }
    }
    best.map(|(_, i)| i)
}

/// Load the layout of one schedule row, apply its Windows mode, cursor set and
/// settings window values, and tell the bars to read the config again.
fn apply(row: &ScheduleEntry) -> Result<String, String> {
    let mode = config::schedule_mode_index(&row.mode);
    // Dark and Light set Windows to that mode first, so a paired layout takes
    // the half for it when it loads.
    if let Some(light) = forced_light(mode) {
        if crate::theme::system_light() != light || crate::theme::apps_light() != light {
            if let Err(e) = crate::theme::switch_mode(light) {
                crate::warn!("schedule: could not switch the Windows mode: {e}");
            }
        }
    }
    let name = if row.builtin {
        let index = config::BUILTIN_LAYOUTS
            .iter()
            .position(|(n, _)| *n == row.layout)
            .ok_or_else(|| format!("there is no built-in layout \"{}\"", row.layout))?;
        let name = config::load_builtin(index)?;
        apply_mode(&name, mode, config::builtin_layout_mode(&name));
        name
    } else {
        let name = config::load_layout(&row.layout)?;
        apply_mode(&name, mode, config::file_config().layout_windows_mode());
        name
    };
    let message = format!("Switched to the layout \"{name}\" by schedule.");
    crate::popup::schedule_layout_applied(&message);
    crate::request_reload();
    Ok(name)
}

/// The Windows mode a Dark or Light schedule row asks for: Some(false) for
/// dark and Some(true) for light. Windows and Layout give None.
fn forced_light(mode: i32) -> Option<bool> {
    match mode {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Put Windows in the mode a schedule row asks for after its layout loaded.
/// Windows leaves the mode Windows has now. Layout uses the mode the layout
/// asks for.
fn apply_mode(name: &str, mode: i32, layout_mode: Option<bool>) {
    let light = match mode {
        0 | 1 => forced_light(mode),
        2 => None,
        _ => layout_mode,
    };
    if let Some(light) = light {
        crate::popup::apply_layout_windows_mode(name, light);
    }
}

/// The local time now: minutes from a fixed day, and the hour.
fn local_now() -> (u8, i64) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let day = days_from_civil(t.wYear as i64, t.wMonth as i64, t.wDay as i64);
    let mod_min = t.wHour as i64 * 60 + t.wMinute as i64;
    (t.wHour as u8, day * 1440 + mod_min)
}

/// The local minute now, as minutes from the same fixed day.
fn local_minute() -> (i64, i64) {
    let (_, stamp) = local_now();
    (stamp, stamp.rem_euclid(1440))
}

/// Days since 1970-01-01 for a Gregorian date.
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(time: &str) -> ScheduleEntry {
        ScheduleEntry {
            time: time.to_string(),
            layout: "Default".into(),
            builtin: true,
            mode: "layout".into(),
        }
    }

    #[test]
    fn due_index_picks_the_row_at_the_new_minute() {
        let day = 20_000i64 * 1440;
        let rows = [row("08:00"), row("20:00")];
        let last = day + 7 * 60 + 59;
        let now = day + 8 * 60;
        assert_eq!(due_index(&rows, last, now), Some(0));
        // The same minute does not fire again.
        assert_eq!(due_index(&rows, day + 8 * 60, day + 8 * 60 + 1), None);
    }

    #[test]
    fn due_index_handles_midnight() {
        let day = 20_000i64 * 1440;
        let rows = [row("00:00"), row("23:30")];
        let last = day + 23 * 60 + 50;
        let now = day + 1440 + 5;
        assert_eq!(due_index(&rows, last, now), Some(0));
    }

    #[test]
    fn schedule_time_shows_on_a_12_hour_clock() {
        assert_eq!(display_time("00:00"), "12:00 AM");
        assert_eq!(display_time("08:05"), "8:05 AM");
        assert_eq!(display_time("12:30"), "12:30 PM");
        assert_eq!(display_time("20:00"), "8:00 PM");
    }

    #[test]
    fn config_reads_and_normalizes_schedule() {
        let text = "[[schedule]]\ntime = \"8:0\"\nlayout = \"Default\"\nbuiltin = true\n[[schedule]]\ntime = \"8:00\"\nlayout = \"Work\"\n";
        let cfg = config::Config::parse(text).unwrap();
        assert_eq!(cfg.schedule.len(), 1);
        assert_eq!(cfg.schedule[0].time, "08:00");
        assert_eq!(cfg.schedule[0].layout, "Work");
        assert!(!cfg.schedule[0].builtin);
        // A row with no mode lets the layout decide.
        assert_eq!(cfg.schedule[0].mode, "layout");
    }

    #[test]
    fn schedule_mode_words_and_choices_match() {
        let words = ["dark", "light", "windows", "layout"];
        for (i, word) in words.iter().enumerate() {
            assert_eq!(config::schedule_mode_index(word), i as i32);
            assert_eq!(config::schedule_mode_word(i as i32), *word);
        }
        // An unknown mode lets the layout decide.
        assert_eq!(config::schedule_mode_index("blue"), 3);
    }

    #[test]
    fn due_index_picks_the_latest_time_after_a_long_sleep() {
        let day = 20_000i64 * 1440;
        let rows = [row("06:00"), row("08:00"), row("23:00")];
        let last = day + 22 * 60;
        let now = day + 1440 + 8 * 60 + 5;
        assert_eq!(due_index(&rows, last, now), Some(1));
        assert_eq!(due_index(&[], last, now), None);
    }
}
