//! World clocks for the calendar panel: a short list of cities, each with a
//! Windows time zone name, and the time now in that zone. The zone rules come
//! from Windows, so daylight saving changes are right in every city.

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::System::Time::{
    EnumDynamicTimeZoneInformation, GetTimeZoneInformationForYear,
    SystemTimeToTzSpecificLocalTime, DYNAMIC_TIME_ZONE_INFORMATION, TIME_ZONE_INFORMATION,
};

/// A city the calendar can show the time for.
pub struct City {
    pub name: &'static str,
    /// The Windows time zone name, as `tzutil /l` lists it.
    pub zone: &'static str,
}

/// The cities the calendar offers. The names are short so they fit the narrow
/// world clock column.
pub const CITIES: &[City] = &[
    City { name: "New York", zone: "Eastern Standard Time" },
    City { name: "Chicago", zone: "Central Standard Time" },
    City { name: "Denver", zone: "Mountain Standard Time" },
    City { name: "Los Angeles", zone: "Pacific Standard Time" },
    City { name: "Anchorage", zone: "Alaskan Standard Time" },
    City { name: "Honolulu", zone: "Hawaiian Standard Time" },
    City { name: "Mexico City", zone: "Central Standard Time (Mexico)" },
    City { name: "Sao Paulo", zone: "E. South America Standard Time" },
    City { name: "Buenos Aires", zone: "Argentina Standard Time" },
    City { name: "London", zone: "GMT Standard Time" },
    City { name: "Paris", zone: "Romance Standard Time" },
    City { name: "Berlin", zone: "W. Europe Standard Time" },
    City { name: "Moscow", zone: "Russian Standard Time" },
    City { name: "Dubai", zone: "Arabian Standard Time" },
    City { name: "Mumbai", zone: "India Standard Time" },
    City { name: "Singapore", zone: "Singapore Standard Time" },
    City { name: "Hong Kong", zone: "China Standard Time" },
    City { name: "Tokyo", zone: "Tokyo Standard Time" },
    City { name: "Sydney", zone: "AUS Eastern Standard Time" },
    City { name: "Auckland", zone: "New Zealand Standard Time" },
];

/// The world clocks a new config shows until the user picks others.
pub const DEFAULT_CLOCKS: [&str; 3] = ["New York", "London", "Tokyo"];

/// The most clocks the calendar column holds.
pub const MAX_CLOCKS: usize = 8;

/// One city by name, without regard to upper and lower case.
pub fn city(name: &str) -> Option<&'static City> {
    let name = name.trim();
    CITIES.iter().find(|c| c.name.eq_ignore_ascii_case(name))
}

/// Keep only known city names, in the given order, without repeats, up to the
/// column limit.
pub fn clean_clocks(names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in names {
        let Some(c) = city(name) else {
            continue;
        };
        if out.len() >= MAX_CLOCKS {
            break;
        }
        if !out.iter().any(|n| n.eq_ignore_ascii_case(c.name)) {
            out.push(c.name.to_string());
        }
    }
    out
}

/// The time in a city, and the short weekday when its date is not today here.
pub struct WorldTime {
    pub time: String,
    pub day: String,
}

/// The time now in a city.
pub fn time_now(city: &City, is24: bool) -> Option<WorldTime> {
    let utc = unsafe { GetSystemTime() };
    let today = unsafe { GetLocalTime() };
    time_in(city, &utc, is24, Some((today.wYear, today.wMonth, today.wDay)))
}

/// The time in a city at a UTC moment. `today` is the local date for the day
/// label: a weekday shows when the city's date is not that date.
pub fn time_in(
    city: &City,
    utc: &SYSTEMTIME,
    is24: bool,
    today: Option<(u16, u16, u16)>,
) -> Option<WorldTime> {
    let dtzi = find_zone(city.zone)?;
    let mut tzi = TIME_ZONE_INFORMATION::default();
    unsafe {
        GetTimeZoneInformationForYear(utc.wYear, Some(&dtzi), &mut tzi).ok()?;
    }
    let mut local = SYSTEMTIME::default();
    unsafe {
        SystemTimeToTzSpecificLocalTime(Some(&tzi), utc, &mut local).ok()?;
    }
    let time = if is24 {
        format!("{:02}:{:02}", local.wHour, local.wMinute)
    } else {
        let hour12 = match local.wHour % 12 {
            0 => 12,
            h => h,
        };
        let suffix = if local.wHour < 12 { "am" } else { "pm" };
        format!("{hour12}:{:02} {suffix}", local.wMinute)
    };
    const DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let day = if today == Some((local.wYear, local.wMonth, local.wDay)) {
        String::new()
    } else {
        let wd = crate::calendar::weekday(local.wYear as i32, local.wMonth as u32, local.wDay as u32);
        DAYS[(wd as usize).min(6)].to_string()
    };
    Some(WorldTime { time, day })
}

/// The Windows time zone record for a zone name.
fn find_zone(zone: &str) -> Option<DYNAMIC_TIME_ZONE_INFORMATION> {
    let mut info = DYNAMIC_TIME_ZONE_INFORMATION::default();
    for index in 0.. {
        let code = unsafe { EnumDynamicTimeZoneInformation(index, &mut info) };
        if code != 0 {
            break;
        }
        let len = info
            .TimeZoneKeyName
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.TimeZoneKeyName.len());
        let name = String::from_utf16_lossy(&info.TimeZoneKeyName[..len]);
        if name.eq_ignore_ascii_case(zone) {
            return Some(info);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc(year: u16, month: u16, day: u16, hour: u16, minute: u16) -> SYSTEMTIME {
        SYSTEMTIME {
            wYear: year,
            wMonth: month,
            wDayOfWeek: 0,
            wDay: day,
            wHour: hour,
            wMinute: minute,
            wSecond: 0,
            wMilliseconds: 0,
        }
    }

    #[test]
    fn city_names_are_clean_and_known() {
        assert!(city("london").is_some());
        assert!(city("Nowhere").is_none());
        let names: Vec<String> = [
            "London",
            "london",
            "New York",
            "Nowhere",
            "New York",
            "Tokyo",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(
            clean_clocks(&names),
            vec!["London".to_string(), "New York".to_string(), "Tokyo".to_string()]
        );
        for name in DEFAULT_CLOCKS {
            assert!(city(name).is_some(), "default city {name} is in the list");
        }
    }

    #[test]
    fn every_city_has_a_windows_time_zone() {
        for city in CITIES {
            assert!(
                find_zone(city.zone).is_some(),
                "{}: the time zone {} is not on this Windows",
                city.name,
                city.zone
            );
        }
    }

    #[test]
    fn world_times_follow_daylight_saving() {
        let winter = utc(2026, 1, 15, 12, 0);
        let today = Some((2026, 1, 15));
        let at = |name: &str, is24: bool, today: Option<(u16, u16, u16)>| {
            time_in(city(name).unwrap(), &winter, is24, today).unwrap()
        };
        let ny = at("New York", false, today);
        assert_eq!(ny.time, "7:00 am");
        assert_eq!(ny.day, "");
        assert_eq!(at("London", true, today).time, "12:00");
        let tokyo = at("Tokyo", true, today);
        assert_eq!(tokyo.time, "21:00");
        assert_eq!(tokyo.day, "");
        // 21:00 is still the same date in Tokyo; Sydney is 23:00, also the same
        // date; Los Angeles is 04:00, still the same date.
        let summer = utc(2026, 7, 15, 12, 0);
        let at_summer = |name: &str| {
            time_in(city(name).unwrap(), &summer, true, Some((2026, 7, 15)))
                .unwrap()
                .time
        };
        assert_eq!(at_summer("New York"), "08:00");
        assert_eq!(at_summer("London"), "13:00");
        // Late UTC is the next day in Tokyo.
        let late = utc(2026, 1, 15, 20, 0);
        let next = time_in(city("Tokyo").unwrap(), &late, true, Some((2026, 1, 15))).unwrap();
        assert_eq!(next.time, "05:00");
        assert_eq!(next.day, "Fri");
    }
}
