//! Calendar data: the month grid, the US holidays, and the saved reminders.
//! No Slint or window types in here, so the date rules are easy to test.

use std::sync::atomic::{AtomicU64, Ordering};

/// Bumped every time the reminders file changes. The clock watches it to know
/// when to read the file again.
static REVISION: AtomicU64 = AtomicU64::new(1);

pub fn revision() -> u64 {
    REVISION.load(Ordering::Relaxed)
}

pub fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// 0 = Sunday, 6 = Saturday.
pub fn weekday(year: i32, month: u32, day: u32) -> u32 {
    let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let m = (month as usize).clamp(1, 12) - 1;
    let v = (y + y / 4 - y / 100 + y / 400 + t[m] + day as i32).rem_euclid(7);
    v as u32
}

/// Move a date by a number of days. Small steps are all the calendar needs.
pub fn add_days(year: i32, month: u32, day: u32, delta: i32) -> (i32, u32, u32) {
    let (mut y, mut m, mut d) = (year, month, day);
    let step = if delta >= 0 { 1 } else { -1 };
    for _ in 0..delta.abs() {
        if step > 0 {
            d += 1;
            if d > days_in_month(y, m) {
                d = 1;
                m += 1;
                if m > 12 {
                    m = 1;
                    y += 1;
                }
            }
        } else {
            if d > 1 {
                d -= 1;
            } else {
                if m > 1 {
                    m -= 1;
                } else {
                    m = 12;
                    y -= 1;
                }
                d = days_in_month(y, m);
            }
        }
    }
    (y, m, d)
}

/// The date now, from the local clock.
pub fn today() -> (i32, u32, u32) {
    let t = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    (t.wYear as i32, t.wMonth as u32, t.wDay as u32)
}

/// "2026-12-16".
pub fn date_key(year: i32, month: u32, day: u32) -> String {
    format!("{year:04}-{month:02}-{day:02}")
}

/// The month as "December 2026".
pub fn month_title(year: i32, month: u32) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    format!("{} {year}", MONTHS[(month as usize).clamp(1, 12) - 1])
}

/// The date as "Wednesday, December 16, 2026".
pub fn long_date(year: i32, month: u32, day: u32) -> String {
    const WEEKDAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    format!(
        "{}, {} {day}, {year}",
        WEEKDAYS[weekday(year, month, day) as usize],
        MONTHS[(month as usize).clamp(1, 12) - 1]
    )
}

fn nth_weekday(year: i32, month: u32, want: u32, nth: u32) -> u32 {
    let first = weekday(year, month, 1);
    let offset = (want + 7 - first) % 7;
    1 + offset + (nth - 1) * 7
}

fn last_weekday(year: i32, month: u32, want: u32) -> u32 {
    let last = days_in_month(year, month);
    let wd = weekday(year, month, last);
    last - ((wd + 7 - want) % 7)
}

/// The name of the United States federal holiday on this date, if any.
pub fn holiday_name(year: i32, month: u32, day: u32) -> Option<&'static str> {
    let hit = match month {
        1 => day == 1 || day == nth_weekday(year, 1, 1, 3),
        2 => day == nth_weekday(year, 2, 1, 3),
        5 => day == last_weekday(year, 5, 1),
        6 => day == 19,
        7 => day == 4,
        9 => day == nth_weekday(year, 9, 1, 1),
        10 => day == nth_weekday(year, 10, 1, 2),
        11 => day == 11 || day == nth_weekday(year, 11, 4, 4),
        12 => day == 25,
        _ => false,
    };
    if !hit {
        return None;
    }
    let name = match month {
        1 if day == 1 => "New Year's Day",
        1 => "Martin Luther King Jr. Day",
        2 => "Presidents' Day",
        5 => "Memorial Day",
        6 => "Juneteenth",
        7 => "Independence Day",
        9 => "Labor Day",
        10 => "Columbus Day",
        11 if day == 11 => "Veterans Day",
        11 => "Thanksgiving",
        12 => "Christmas Day",
        _ => return None,
    };
    Some(name)
}

pub fn is_holiday(year: i32, month: u32, day: u32) -> bool {
    holiday_name(year, month, day).is_some()
}

// ------------------------------------------------------------- reminders ---

fn reminders_path() -> std::path::PathBuf {
    crate::config::config_dir().join("reminders.txt")
}

/// Every saved reminder, as (date "YYYY-MM-DD", text).
pub fn load_reminders() -> Vec<(String, String)> {
    let text = std::fs::read_to_string(reminders_path()).unwrap_or_default();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            continue;
        }
        if let Some((date, text)) = line.split_once('|') {
            let date = date.trim();
            let text = text.trim();
            if is_date_key(date) && !text.is_empty() {
                out.push((date.to_string(), text.to_string()));
            }
        }
    }
    out
}

/// True for a well-formed "YYYY-MM-DD" date string.
pub fn is_date_key(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(|c| c.is_ascii_digit())
        && b[5..7].iter().all(|c| c.is_ascii_digit())
        && b[8..10].iter().all(|c| c.is_ascii_digit())
}

pub fn save_reminders(list: &[(String, String)]) -> std::io::Result<()> {
    let dir = crate::config::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut text = String::new();
    for (date, item) in list {
        let clean: String = item.chars().filter(|c| !c.is_control()).collect();
        if clean.trim().is_empty() {
            continue;
        }
        text.push_str(date);
        text.push('|');
        text.push_str(clean.trim());
        text.push('\n');
    }
    let path = reminders_path();
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)?;
    REVISION.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// True when `date` ("YYYY-MM-DD") has at least one reminder.
pub fn has_reminder(date: &str, list: &[(String, String)]) -> bool {
    list.iter().any(|(d, _)| d == date)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weekdays_and_leap_years() {
        // 2026-12-16 is a Wednesday.
        assert_eq!(weekday(2026, 12, 16), 3);
        assert!(is_leap(2024));
        assert!(!is_leap(2100));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(add_days(2026, 12, 31, 1), (2027, 1, 1));
        assert_eq!(add_days(2027, 3, 1, -1), (2027, 2, 28));
    }

    #[test]
    fn us_holidays_2026() {
        // New Year, MLK (Jan 19), Memorial (May 25), Thanksgiving (Nov 26).
        assert_eq!(holiday_name(2026, 1, 1), Some("New Year's Day"));
        assert_eq!(
            holiday_name(2026, 1, 19),
            Some("Martin Luther King Jr. Day")
        );
        assert_eq!(holiday_name(2026, 2, 16), Some("Presidents' Day"));
        assert_eq!(holiday_name(2026, 5, 25), Some("Memorial Day"));
        assert_eq!(holiday_name(2026, 6, 19), Some("Juneteenth"));
        assert_eq!(holiday_name(2026, 7, 4), Some("Independence Day"));
        assert_eq!(holiday_name(2026, 9, 7), Some("Labor Day"));
        assert_eq!(holiday_name(2026, 10, 12), Some("Columbus Day"));
        assert_eq!(holiday_name(2026, 11, 11), Some("Veterans Day"));
        assert_eq!(holiday_name(2026, 11, 26), Some("Thanksgiving"));
        assert_eq!(holiday_name(2026, 12, 25), Some("Christmas Day"));
        assert_eq!(holiday_name(2026, 12, 16), None);
    }

    #[test]
    fn date_keys() {
        assert_eq!(date_key(2026, 12, 16), "2026-12-16");
        assert!(is_date_key("2026-12-16"));
        assert!(!is_date_key("2026-12-6"));
        assert_eq!(month_title(2026, 12), "December 2026");
        assert_eq!(long_date(2026, 12, 16), "Wednesday, December 16, 2026");
    }
}
