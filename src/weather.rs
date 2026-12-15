//! The weather, from Open-Meteo.
//!
//! Open-Meteo is free and needs no key. A city name goes to its geocoding
//! service; a zip code in the United States goes to zippopotam.us, which also
//! answers without a key. The forecast arrives as JSON.
//!
//! Everything here runs on a thread of its own (`fetch` blocks), so a slow
//! network never stops the bar.

use serde_json::Value;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

/// The weather now, and the days ahead.
#[derive(Clone, Debug)]
pub struct Report {
    /// The place the service found, for the panel's heading.
    pub place: String,
    pub temp: i32,
    /// A WMO weather code: 0 clear, 1-3 cloud, 45 fog, 51-67 rain, 71-77 snow,
    /// 80-82 showers, 95-99 thunder.
    pub code: u32,
    /// How warm it feels, in the user's unit.
    pub feels: i32,
    /// The dew point, in the user's unit.
    pub dew: i32,
    pub humidity: i32,
    /// Wind speed, in mph or km/h.
    pub wind: i32,
    /// Where the wind comes from: "N", "SW", ...
    pub wind_dir: String,
    pub wind_unit: &'static str,
    /// Air pressure at sea level, in hPa.
    pub pressure: i32,
    /// Cloud cover, percent.
    pub clouds: i32,
    pub metric: bool,
    pub days: Vec<Day>,
}

#[derive(Clone, Debug)]
pub struct Day {
    /// "Today", "Tue", ...
    pub label: String,
    pub code: u32,
    pub hi: i32,
    pub lo: i32,
}

/// What the panel shows, as plain words. It is built on the weather thread's
/// result, so the panel never formats anything itself.
#[derive(Clone, Debug)]
pub struct View {
    pub city: String,
    pub temp: String,
    pub code: i32,
    pub summary: String,
    /// The details under the temperature: a name and its value.
    pub stats: Vec<Stat>,
    pub days: Vec<DayView>,
}

/// One detail of the weather now: "Dew point", "52°".
#[derive(Clone, Debug)]
pub struct Stat {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug)]
pub struct DayView {
    pub day: String,
    pub code: i32,
    pub hi: String,
    pub lo: String,
}

impl Report {
    /// The line under the city in the panel.
    pub fn summary(&self) -> &'static str {
        summary(self.code)
    }

    /// The temperature as the bar shows it: "72°".
    pub fn temp_text(&self) -> String {
        format!("{}°", self.temp)
    }

    /// The pressure as the user's unit: inches of mercury, or hPa.
    pub fn pressure_text(&self) -> String {
        if self.metric {
            format!("{} hPa", self.pressure)
        } else {
            format!("{:.2} inHg", self.pressure as f64 * 0.029_53)
        }
    }

    /// Everything the panel shows.
    pub fn view(&self) -> View {
        let stat = |label: &str, value: String| Stat {
            label: label.to_string(),
            value,
        };
        View {
            city: self.place.clone(),
            temp: self.temp_text(),
            code: self.code as i32,
            summary: self.summary().to_string(),
            stats: vec![
                stat("Feels like", format!("{}°", self.feels)),
                stat("Dew point", format!("{}°", self.dew)),
                stat("Humidity", format!("{}%", self.humidity)),
                stat(
                    "Wind",
                    format!("{} {} {}", self.wind, self.wind_unit, self.wind_dir),
                ),
                stat("Pressure", self.pressure_text()),
                stat("Clouds", format!("{}%", self.clouds)),
            ],
            days: self
                .days
                .iter()
                .map(|d| DayView {
                    day: d.label.clone(),
                    code: d.code as i32,
                    hi: format!("{}°", d.hi),
                    lo: format!("{}°", d.lo),
                })
                .collect(),
        }
    }
}

/// The words for a WMO weather code.
pub fn summary(code: u32) -> &'static str {
    match code {
        0 => "Clear",
        1 => "Mostly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51..=55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61..=65 => "Rain",
        66 | 67 => "Freezing rain",
        71..=75 => "Snow",
        77 => "Snow grains",
        80..=82 => "Showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96 | 99 => "Thunderstorm with hail",
        _ => "Weather",
    }
}

/// Fetch the weather now and the week ahead. `city` is a name or a zip code in
/// the United States.
pub fn fetch(city: &str, metric: bool) -> Result<Report, String> {
    let (lat, lon, place) = locate(city)?;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m,wind_direction_10m\
         ,apparent_temperature,dew_point_2m,pressure_msl,cloud_cover\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&forecast_days=7&timezone=auto"
    );
    let text = get(&url)?;
    parse_forecast(&text, metric, &place)
}

/// Latitude, longitude and the name of the place. A zip code uses a lookup
/// that takes the code as it is; anything else is a name to search for.
fn locate(city: &str) -> Result<(f64, f64, String), String> {
    let city = city.trim();
    if city.is_empty() {
        return Err("no city".into());
    }
    let code: String = city.chars().filter(|c| c.is_ascii_digit()).collect();
    if code.len() == 5 && code.len() == city.len() {
        let url = format!("https://api.zippopotam.us/us/{code}");
        let text = get(&url)?;
        let json: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let place = &json["places"][0];
        let lat = number(&place["latitude"]).ok_or("the zip code has no place")?;
        let lon = number(&place["longitude"]).ok_or("the zip code has no place")?;
        let name = place["place name"].as_str().unwrap_or(city).to_string();
        let state = place["state abbreviation"].as_str().unwrap_or("");
        return Ok((
            lat,
            lon,
            format!("{name}, {state}")
                .trim_end_matches(", ")
                .to_string(),
        ));
    }

    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language=en&format=json",
        encode(city)
    );
    let text = get(&url)?;
    let json: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let first = &json["results"][0];
    let lat = number(&first["latitude"]).ok_or_else(|| format!("{city} was not found"))?;
    let lon = number(&first["longitude"]).ok_or_else(|| format!("{city} was not found"))?;
    let name = first["name"].as_str().unwrap_or(city).to_string();
    let country = first["country_code"].as_str().unwrap_or("");
    let place = if country.is_empty() {
        name
    } else {
        format!("{name}, {country}")
    };
    Ok((lat, lon, place))
}

fn number(value: &Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|s| s.parse().ok()))
}

/// The forecast JSON as a report. Celsius and km/h arrive; the user's units
/// are applied here.
fn parse_forecast(text: &str, metric: bool, place: &str) -> Result<Report, String> {
    let json: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let now = &json["current"];
    let temp = number(&now["temperature_2m"]).ok_or("no temperature")?;
    let humidity = number(&now["relative_humidity_2m"]).unwrap_or(0.0);
    let code = number(&now["weather_code"]).unwrap_or(0.0) as u32;
    let wind = number(&now["wind_speed_10m"]).unwrap_or(0.0);
    let degrees = number(&now["wind_direction_10m"]).unwrap_or(0.0);
    let feels = number(&now["apparent_temperature"]).unwrap_or(temp);
    let dew = number(&now["dew_point_2m"]).unwrap_or(temp);
    let pressure = number(&now["pressure_msl"]).unwrap_or(0.0);
    let clouds = number(&now["cloud_cover"]).unwrap_or(0.0);

    let daily = &json["daily"];
    let codes = daily["weather_code"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let highs = daily["temperature_2m_max"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let lows = daily["temperature_2m_min"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let dates = daily["time"].as_array().cloned().unwrap_or_default();

    let mut days = Vec::new();
    for i in 0..dates.len().min(7) {
        let date = dates[i].as_str().unwrap_or("");
        let hi = number(&highs[i]).unwrap_or(0.0);
        let lo = number(&lows[i]).unwrap_or(0.0);
        let day_code = number(&codes[i]).unwrap_or(0.0) as u32;
        days.push(Day {
            label: if i == 0 {
                "Today".to_string()
            } else {
                weekday(date).to_string()
            },
            code: day_code,
            hi: temperature(hi, metric),
            lo: temperature(lo, metric),
        });
    }

    Ok(Report {
        place: place.to_string(),
        temp: temperature(temp, metric),
        code,
        feels: temperature(feels, metric),
        dew: temperature(dew, metric),
        humidity: humidity.round() as i32,
        wind: speed(wind, metric),
        wind_dir: compass(degrees),
        wind_unit: if metric { "km/h" } else { "mph" },
        pressure: pressure.round() as i32,
        clouds: clouds.round() as i32,
        metric,
        days,
    })
}

/// A Celsius number as the user's unit, rounded.
fn temperature(celsius: f64, metric: bool) -> i32 {
    if metric {
        celsius.round() as i32
    } else {
        (celsius * 9.0 / 5.0 + 32.0).round() as i32
    }
}

/// A wind speed in km/h as mph, rounded, for Imperial units.
fn speed(kmh: f64, metric: bool) -> i32 {
    if metric {
        kmh.round() as i32
    } else {
        (kmh * 0.621_371).round() as i32
    }
}

/// Where the wind comes from, as a compass point.
fn compass(degrees: f64) -> String {
    const POINTS: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    let at = ((degrees / 45.0).round() as i32).rem_euclid(8) as usize;
    POINTS[at].to_string()
}

/// The weekday of a date the service sends, "2026-12-14". Sakamoto's method,
/// so no date library is needed.
fn weekday(date: &str) -> &'static str {
    const NAMES: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    let mut parts = date.split('-');
    let (Some(y), Some(m), Some(d)) = (parts.next(), parts.next(), parts.next()) else {
        return "";
    };
    let (Ok(mut y), Ok(m), Ok(d)) = (y.parse::<i32>(), m.parse::<i32>(), d.parse::<i32>()) else {
        return "";
    };
    if m < 3 {
        y -= 1;
    }
    let k = y % 100;
    let j = y / 100;
    let mut h = (d + (13 * (m + 1)) / 5 + k + k / 4 + j / 4 + 5 * j) % 7;
    h = (h + 6).rem_euclid(7); // Zeller counts from Saturday; 0 = Sunday here.
    NAMES[(h as usize).min(6)]
}

/// Percent-encode a name for a URL.
fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// One HTTPS GET, as text.
fn get(url: &str) -> Result<String, String> {
    let rest = url
        .strip_prefix("https://")
        .ok_or("the address must use https")?;
    let (host, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, "/"),
    };
    let host: Vec<u16> = host.encode_utf16().chain(Some(0)).collect();
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();

    unsafe {
        let session = WinHttpOpen(
            w!("officiumsera/0.4"),
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let result = request(session, PCWSTR(host.as_ptr()), PCWSTR(path.as_ptr()));
        let _ = WinHttpCloseHandle(session);
        result
    }
}

/// The request on an open session: connect, send, read the status and the body.
unsafe fn request(
    session: *mut std::ffi::c_void,
    host: PCWSTR,
    path: PCWSTR,
) -> Result<String, String> {
    let connect = WinHttpConnect(session, host, 443, 0);
    if connect.is_null() {
        return Err("WinHttpConnect failed".into());
    }
    let outcome = (|| {
        let req = WinHttpOpenRequest(
            connect,
            w!("GET"),
            path,
            PCWSTR::null(),
            PCWSTR::null(),
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        );
        if req.is_null() {
            return Err("WinHttpOpenRequest failed".into());
        }
        let inner = (|| {
            WinHttpSendRequest(req, None, None, 0, 0, 0).map_err(|e| e.to_string())?;
            WinHttpReceiveResponse(req, std::ptr::null_mut()).map_err(|e| e.to_string())?;

            let mut status = 0u32;
            let mut len = std::mem::size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                req,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status as *mut u32 as *mut _),
                &mut len,
                std::ptr::null_mut(),
            )
            .map_err(|e| e.to_string())?;
            if status != 200 {
                return Err(format!("the service answered {status}"));
            }

            let mut body: Vec<u8> = Vec::new();
            loop {
                let mut chunk = [0u8; 8192];
                let mut read = 0u32;
                WinHttpReadData(
                    req,
                    chunk.as_mut_ptr() as *mut _,
                    chunk.len() as u32,
                    &mut read,
                )
                .map_err(|e| e.to_string())?;
                if read == 0 {
                    break;
                }
                body.extend_from_slice(&chunk[..read as usize]);
                if body.len() > 512 * 1024 {
                    return Err("the answer is too long".into());
                }
            }
            String::from_utf8(body).map_err(|e| e.to_string())
        })();
        let _ = WinHttpCloseHandle(req);
        inner
    })();
    let _ = WinHttpCloseHandle(connect);
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
        "current": {"temperature_2m": 10.4, "relative_humidity_2m": 62,
                    "weather_code": 3, "wind_speed_10m": 16.2,
                    "wind_direction_10m": 225, "apparent_temperature": 8.5,
                    "dew_point_2m": 3.2, "pressure_msl": 1018.4,
                    "cloud_cover": 88},
        "daily": {
            "time": ["2026-12-14", "2026-12-15", "2026-12-16"],
            "weather_code": [3, 61, 0],
            "temperature_2m_max": [12.0, 9.0, 7.0],
            "temperature_2m_min": [4.0, 2.0, -1.0]
        }
    }"#;

    #[test]
    fn a_forecast_becomes_a_report() {
        let r = parse_forecast(SAMPLE, true, "New York, US").unwrap();
        assert_eq!(r.place, "New York, US");
        assert_eq!(r.temp, 10);
        assert_eq!(r.humidity, 62);
        assert_eq!(r.wind, 16);
        assert_eq!(r.wind_dir, "SW");
        assert_eq!(r.days.len(), 3);
        assert_eq!(r.days[0].label, "Today");
        assert_eq!(r.summary(), "Overcast");
        assert_eq!(r.feels, 9);
        assert_eq!(r.dew, 3);
        assert_eq!(r.pressure_text(), "1018 hPa");
        let stats = r.view().stats;
        assert_eq!(stats.len(), 6);
        assert_eq!(stats[0].label, "Feels like");
        assert_eq!(stats[1].value, "3°");
        assert_eq!(stats[3].value, "16 km/h SW");
        assert_eq!(stats[5].value, "88%");
    }

    #[test]
    fn imperial_pressure_is_inches_of_mercury() {
        let r = parse_forecast(SAMPLE, false, "New York").unwrap();
        assert_eq!(r.pressure_text(), "30.06 inHg");
        let stats = r.view().stats;
        assert_eq!(stats[3].value, "10 mph SW");
    }

    #[test]
    fn imperial_units_are_fahrenheit_and_mph() {
        let r = parse_forecast(SAMPLE, false, "New York").unwrap();
        assert_eq!(r.temp, 51);
        assert_eq!(r.wind, 10);
        assert_eq!(r.days[0].lo, 39);
        assert_eq!(r.temp_text(), "51°");
    }

    #[test]
    fn a_date_names_its_weekday() {
        assert_eq!(weekday("2026-12-14"), "Mon");
        assert_eq!(weekday("2026-12-15"), "Tue");
        assert_eq!(weekday("bad"), "");
    }

    #[test]
    fn a_name_is_encoded_for_a_url() {
        assert_eq!(encode("New York"), "New%20York");
        assert_eq!(encode("A-1_b.c~"), "A-1_b.c~");
    }

    #[test]
    fn every_code_has_words() {
        for code in [0u32, 3, 45, 61, 71, 80, 95, 99, 1234] {
            assert!(!summary(code).is_empty());
        }
    }
}
