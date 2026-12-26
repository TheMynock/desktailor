//! The weather, from Open-Meteo or the National Weather Service (NWS).
//!
//! Both services are free and need no key. Open-Meteo covers the whole world.
//! NWS covers the United States. A city name goes to Open-Meteo's geocoding
//! service; a zip code in the United States goes to zippopotam.us, which also
//! answers without a key. NWS asks for a User-Agent header with each request.
//! Everything here runs on a thread of its own (`fetch` blocks), so a slow
//! network never stops the bar.

use serde_json::Value;
use windows::core::{w, PCWSTR};
use windows::Win32::Networking::WinHttp::*;

use crate::config::WeatherProvider;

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
    /// Air pressure at sea level, in hPa, when the service gives it.
    pub pressure: Option<i32>,
    /// Cloud cover, percent, when the service gives it.
    pub clouds: Option<i32>,
    pub metric: bool,
    pub days: Vec<Day>,
    /// The next hours: the sky, the temperature and the chance of rain.
    pub hours: Vec<Hour>,
    /// A short line about rain in the next hour or hours, when there is one.
    pub rain_note: Option<String>,
    /// The service that gave this report, for the credit line.
    pub source: &'static str,
    /// Active severe weather alerts, from NWS in the United States only.
    pub alerts: Vec<Alert>,
}

/// One hour ahead: its label, the sky, the temperature and the chance of rain.
#[derive(Clone, Debug)]
pub struct Hour {
    /// "Now", "3 PM", ...
    pub label: String,
    pub code: u32,
    pub temp: i32,
    /// Chance of precipitation, percent, when the service gives it.
    pub rain: Option<i32>,
}

/// One active severe weather alert from the National Weather Service.
#[derive(Clone, Debug, PartialEq)]
pub struct Alert {
    /// "High Wind Warning", "Flood Watch", ...
    pub event: String,
    /// Extreme, Severe, Moderate, Minor or Unknown.
    pub severity: String,
    pub headline: String,
    pub description: String,
    pub instruction: String,
    /// ISO time, such as "2026-12-23T18:00:00-05:00".
    pub expires: String,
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
    /// The next hours, as the panel's strip shows them.
    pub hours: Vec<HourView>,
    /// The rain line under the conditions, or empty.
    pub rain_note: String,
    /// "Weather info provided by ...".
    pub credit: String,
    /// The active alerts, with their text ready for the dialog.
    pub alerts: Vec<AlertView>,
}

/// One alert as the dialog shows it.
#[derive(Clone, Debug)]
pub struct AlertView {
    pub event: String,
    pub detail: String,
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

/// One hour column in the panel: the label, the sky, the temperature and the
/// chance of rain, or empty.
#[derive(Clone, Debug)]
pub struct HourView {
    pub label: String,
    pub code: i32,
    pub temp: String,
    pub rain: String,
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
        match self.pressure {
            Some(p) if self.metric => format!("{p} hPa"),
            Some(p) => format!("{:.2} inHg", p as f64 * 0.029_53),
            None => "--".to_string(),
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
                stat(
                    "Clouds",
                    match self.clouds {
                        Some(c) => format!("{c}%"),
                        None => "--".to_string(),
                    },
                ),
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
            hours: self
                .hours
                .iter()
                .map(|h| HourView {
                    label: h.label.clone(),
                    code: h.code as i32,
                    temp: format!("{}°", h.temp),
                    rain: h.rain.map(|p| format!("{p}%")).unwrap_or_default(),
                })
                .collect(),
            rain_note: self.rain_note.clone().unwrap_or_default(),
            credit: format!("Weather info provided by {}", self.source),
            alerts: self
                .alerts
                .iter()
                .map(|a| AlertView {
                    event: a.event.clone(),
                    detail: alert_detail(a),
                })
                .collect(),
        }
    }
}

/// The alert text for the dialog: severity, expiry, headline, description and
/// what to do.
fn alert_detail(alert: &Alert) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !alert.severity.is_empty() && !alert.severity.eq_ignore_ascii_case("Unknown") {
        parts.push(format!("Severity: {}", alert.severity));
    }
    if !alert.expires.is_empty() {
        parts.push(format!("Expires: {}", alert_time(&alert.expires)));
    }
    if !alert.headline.is_empty() && alert.headline != alert.event {
        parts.push(alert.headline.clone());
    }
    if !alert.description.is_empty() {
        parts.push(alert.description.clone());
    }
    if !alert.instruction.is_empty() {
        parts.push(format!("What to do: {}", alert.instruction));
    }
    parts.join("\n\n")
}

/// An ISO alert time as a short local date and time: "Dec 23, 6:00 PM".
fn alert_time(text: &str) -> String {
    let Some((date, time)) = text.split_once('T') else {
        return text.to_string();
    };
    let mut parts = date.split('-');
    let (Some(_year), Some(month), Some(day)) = (parts.next(), parts.next(), parts.next()) else {
        return text.to_string();
    };
    let Ok(month) = month.parse::<usize>() else {
        return text.to_string();
    };
    let Ok(day) = day.parse::<u32>() else {
        return text.to_string();
    };
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let Some(month_name) = months.get(month.wrapping_sub(1)) else {
        return text.to_string();
    };
    let clock = time.get(..5).unwrap_or("");
    let Some((hour, minute)) = clock.split_once(':') else {
        return format!("{month_name} {day}");
    };
    let (Ok(hour), Ok(minute)) = (hour.parse::<u32>(), minute.parse::<u32>()) else {
        return format!("{month_name} {day}");
    };
    let suffix = if hour < 12 { "AM" } else { "PM" };
    let hour12 = match hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{month_name} {day}, {hour12}:{minute:02} {suffix}")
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

/// A place found by the geocoding service.
struct Location {
    lat: f64,
    lon: f64,
    place: String,
    country: String,
}

/// True for countries and territories that the National Weather Service
/// covers.
fn nws_country(country: &str) -> bool {
    matches!(
        country.to_ascii_uppercase().as_str(),
        "US" | "PR" | "VI" | "GU" | "AS" | "MP"
    )
}

/// Fetch the weather now and the week ahead. `city` is a name or a zip code in
/// the United States. Auto uses NWS in the United States and Open-Meteo
/// elsewhere. Alerts come from NWS and cover the United States only.
pub fn fetch(
    city: &str,
    auto_location: bool,
    metric: bool,
    provider: WeatherProvider,
    alerts: bool,
) -> Result<Report, String> {
    let location = if auto_location {
        locate_auto()?
    } else {
        locate(city)?
    };
    let use_nws = match provider {
        WeatherProvider::Nws => true,
        WeatherProvider::OpenMeteo => false,
        WeatherProvider::Auto => nws_country(&location.country),
    };
    let mut report = if use_nws {
        match fetch_nws(&location, metric) {
            Ok(report) => report,
            Err(e) if provider == WeatherProvider::Auto => {
                crate::warn!("weather: NWS failed, using Open-Meteo: {e}");
                fetch_open_meteo(&location, metric)?
            }
            Err(e) => return Err(e),
        }
    } else {
        fetch_open_meteo(&location, metric)?
    };
    if alerts && nws_country(&location.country) {
        match fetch_alerts(&location) {
            Ok(list) => report.alerts = list,
            Err(e) => crate::warn!("weather alerts: {e}"),
        }
    }
    Ok(report)
}

/// Ask NWS for the active alerts at this place.
fn fetch_alerts(location: &Location) -> Result<Vec<Alert>, String> {
    let lat = location.lat;
    let lon = location.lon;
    let url = format!("https://api.weather.gov/alerts/active?point={lat:.4},{lon:.4}");
    let text = get(&url)?;
    let json: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(parse_alerts(&json))
}

/// Active NWS alerts from the alerts answer, most severe first. Cancelled
/// alerts and repeats are left out.
fn parse_alerts(json: &Value) -> Vec<Alert> {
    let Some(features) = json["features"].as_array() else {
        return Vec::new();
    };
    let mut alerts: Vec<Alert> = Vec::new();
    for feature in features {
        let p = &feature["properties"];
        let event = p["event"].as_str().unwrap_or("").trim();
        if event.is_empty() {
            continue;
        }
        if p["messageType"]
            .as_str()
            .unwrap_or("")
            .eq_ignore_ascii_case("Cancel")
        {
            continue;
        }
        let headline = p["headline"].as_str().unwrap_or("").trim().to_string();
        let headline = if headline.is_empty() {
            let area = p["areaDesc"].as_str().unwrap_or("").trim();
            if area.is_empty() {
                event.to_string()
            } else {
                format!("{event} for {area}")
            }
        } else {
            headline
        };
        let alert = Alert {
            event: event.to_string(),
            severity: p["severity"]
                .as_str()
                .unwrap_or("Unknown")
                .trim()
                .to_string(),
            headline,
            description: p["description"].as_str().unwrap_or("").trim().to_string(),
            instruction: p["instruction"].as_str().unwrap_or("").trim().to_string(),
            expires: p["expires"].as_str().unwrap_or("").trim().to_string(),
        };
        if alerts.iter().any(|a| {
            a.event == alert.event && a.headline == alert.headline && a.expires == alert.expires
        }) {
            continue;
        }
        alerts.push(alert);
    }
    alerts.sort_by_key(|a| severity_rank(&a.severity));
    alerts
}

fn severity_rank(severity: &str) -> u8 {
    match severity.to_ascii_lowercase().as_str() {
        "extreme" => 0,
        "severe" => 1,
        "moderate" => 2,
        "minor" => 3,
        _ => 4,
    }
}

/// The weather from Open-Meteo, which needs no key.
fn fetch_open_meteo(location: &Location, metric: bool) -> Result<Report, String> {
    let lat = location.lat;
    let lon = location.lon;
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat:.4}&longitude={lon:.4}\
         &current=temperature_2m,relative_humidity_2m,weather_code,wind_speed_10m,wind_direction_10m\
         ,apparent_temperature,dew_point_2m,pressure_msl,cloud_cover\
         &hourly=temperature_2m,weather_code,precipitation_probability\
         &minutely_15=precipitation\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&forecast_days=7&timezone=auto"
    );
    let text = get(&url)?;
    parse_forecast(&text, metric, &location.place)
}

/// Latitude, longitude and the name of the place from the network connection,
/// through ipinfo.io, which needs no key.
fn locate_auto() -> Result<Location, String> {
    let text = get("https://ipinfo.io/json")?;
    let json: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let loc = json["loc"].as_str().unwrap_or("");
    let (lat_text, lon_text) = loc
        .split_once(',')
        .ok_or("the location lookup gave no place")?;
    let lat: f64 = lat_text.trim().parse().map_err(|_| "bad latitude")?;
    let lon: f64 = lon_text.trim().parse().map_err(|_| "bad longitude")?;
    let city = json["city"].as_str().unwrap_or("").trim();
    let region = json["region"].as_str().unwrap_or("").trim();
    let country = json["country"].as_str().unwrap_or("").trim();
    let place = if city.is_empty() {
        country.to_string()
    } else if nws_country(country) && !region.is_empty() {
        format!("{city}, {region}")
    } else if !country.is_empty() {
        format!("{city}, {country}")
    } else {
        city.to_string()
    };
    Ok(Location {
        lat,
        lon,
        place,
        country: country.to_string(),
    })
}

/// Latitude, longitude and the name of the place. A zip code uses a lookup
/// that takes the code as it is; anything else is a name to search for.
fn locate(city: &str) -> Result<Location, String> {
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
        return Ok(Location {
            lat,
            lon,
            place: format!("{name}, {state}")
                .trim_end_matches(", ")
                .to_string(),
            country: "US".to_string(),
        });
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
    Ok(Location {
        lat,
        lon,
        place,
        country: country.to_string(),
    })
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
    let pressure = number(&now["pressure_msl"]).map(|v| v.round() as i32);
    let clouds = number(&now["cloud_cover"]).map(|v| v.round() as i32);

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

    let hours = open_meteo_hours(&json, metric);
    let rain_note = open_meteo_rain(&json);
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
        pressure,
        clouds,
        metric,
        days,
        hours,
        rain_note,
        source: "Open-Meteo",
        alerts: Vec::new(),
    })
}

/// An ISO local time's hour as a short clock label: "3 PM", "12 AM".
fn hour_label(time: &str) -> String {
    let hour = time.get(11..13).and_then(|h| h.parse::<u32>().ok());
    match hour {
        Some(h) => {
            let h12 = match h % 12 {
                0 => 12,
                x => x,
            };
            format!("{h12} {}", if h < 12 { "AM" } else { "PM" })
        }
        None => String::new(),
    }
}

/// The next six hours from an Open-Meteo answer, starting at the current hour
/// when the answer names it. Missing hourly data gives an empty list.
fn open_meteo_hours(json: &Value, metric: bool) -> Vec<Hour> {
    let hourly = &json["hourly"];
    let times = hourly["time"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let codes = hourly["weather_code"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let temps = hourly["temperature_2m"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let probs = hourly["precipitation_probability"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[]);
    let now = json["current"]["time"]
        .as_str()
        .and_then(|t| t.get(..13))
        .unwrap_or("");
    let start = if now.is_empty() {
        0
    } else {
        times
            .iter()
            .position(|t| t.as_str().is_some_and(|s| s.starts_with(now)))
            .unwrap_or(0)
    };
    let mut hours = Vec::new();
    for i in start..times.len().min(start + 6) {
        let Some(time) = times[i].as_str() else {
            continue;
        };
        let temp = number(&temps[i]).unwrap_or(0.0);
        let code = number(&codes[i]).unwrap_or(0.0) as u32;
        let rain = number(&probs[i]).map(|p| p.round() as i32);
        hours.push(Hour {
            label: if hours.is_empty() {
                "Now".to_string()
            } else {
                hour_label(time)
            },
            code,
            temp: temperature(temp, metric),
            rain,
        });
    }
    hours
}

/// The rain line for an Open-Meteo answer: the first 15-minute step with rain
/// in the next hour, or the first of the next hours with a high chance.
fn open_meteo_rain(json: &Value) -> Option<String> {
    let Some(minutely) = json["minutely_15"]["precipitation"].as_array() else {
        return hourly_rain_note(json);
    };
    let now = number(&minutely[0]).unwrap_or(0.0);
    if now >= 0.1 {
        return None;
    }
    for (i, value) in minutely.iter().enumerate().skip(1).take(4) {
        if number(value).unwrap_or(0.0) >= 0.1 {
            return Some(format!("Rain in {} min", i * 15));
        }
    }
    hourly_rain_note(json)
}

/// The rain line from the hourly chance: the first hour in the next six with
/// at least a 40 percent chance, when it is not already raining likely.
fn hourly_rain_note(json: &Value) -> Option<String> {
    let probs = json["hourly"]["precipitation_probability"].as_array()?;
    let times = json["hourly"]["time"].as_array()?;
    let now = number(probs.first()?).unwrap_or(0.0);
    if now >= 40.0 {
        return None;
    }
    for (i, prob) in probs.iter().enumerate().skip(1).take(6) {
        if number(prob).unwrap_or(0.0) >= 40.0 {
            let label = times
                .get(i)
                .and_then(|t| t.as_str())
                .map(hour_label)
                .unwrap_or_default();
            return Some(if label.is_empty() {
                "Rain likely later".to_string()
            } else {
                format!("Rain likely around {label}")
            });
        }
    }
    None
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
            w!("Desktailor/0.4"),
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
            let headers: Vec<u16> = format!(
            "User-Agent: Desktailor/{} (https://github.com/TheMynock/desktailor)\r\nAccept: application/geo+json, application/json\r\n",
            env!("CARGO_PKG_VERSION")
        )
        .encode_utf16()
        .collect();
            WinHttpSendRequest(req, Some(&headers), None, 0, 0, 0).map_err(|e| e.to_string())?;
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

/// The name of the place from the NWS points answer, such as "New York, NY".
fn nws_place(props: &Value) -> Option<String> {
    let rel = &props["relativeLocation"]["properties"];
    let city = rel["city"].as_str()?.trim();
    let state = rel["state"].as_str()?.trim();
    if city.is_empty() || state.is_empty() {
        return None;
    }
    Some(format!("{city}, {state}"))
}

/// The weather from NWS: points, daily forecast, hourly forecast and the
/// latest observation from the nearest station.
fn fetch_nws(location: &Location, metric: bool) -> Result<Report, String> {
    let lat = location.lat;
    let lon = location.lon;
    let points_url = format!("https://api.weather.gov/points/{lat:.4},{lon:.4}");
    let points_text = get(&points_url).map_err(|e| {
        if e.contains("404") {
            "NWS covers the United States only".to_string()
        } else {
            e
        }
    })?;
    let points: Value = serde_json::from_str(&points_text).map_err(|e| e.to_string())?;
    let props = &points["properties"];
    let place = nws_place(props).unwrap_or_else(|| location.place.clone());
    let forecast_url = props["forecast"]
        .as_str()
        .ok_or("NWS gave no forecast address")?;
    let hourly_url = props["forecastHourly"]
        .as_str()
        .ok_or("NWS gave no hourly forecast address")?;
    let stations_url = props["observationStations"].as_str();

    let forecast_text = get(forecast_url)?;
    let forecast: Value = serde_json::from_str(&forecast_text).map_err(|e| e.to_string())?;
    let hourly_text = get(hourly_url)?;
    let hourly: Value = serde_json::from_str(&hourly_text).map_err(|e| e.to_string())?;
    let observation = stations_url.and_then(nws_observation);
    parse_nws(&forecast, &hourly, observation.as_ref(), metric, &place)
}

/// Ask the first observation station of the place for its latest report.
fn nws_observation(stations_url: &str) -> Option<Value> {
    let stations_text = get(stations_url).ok()?;
    let stations: Value = serde_json::from_str(&stations_text).ok()?;
    let features = stations["features"].as_array()?;
    let first = features.first()?;
    let station = first["properties"]["stationIdentifier"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| first["id"].as_str())?;
    let station = station.rsplit('/').next().unwrap_or(station);
    let url = format!("https://api.weather.gov/stations/{station}/observations/latest");
    let text = get(&url).ok()?;
    serde_json::from_str(&text).ok()
}

/// Turn the NWS daily, hourly and observation answers into a report. The
/// observation can be missing; the hourly forecast fills the current values.
fn parse_nws(
    forecast: &Value,
    hourly: &Value,
    observation: Option<&Value>,
    metric: bool,
    place: &str,
) -> Result<Report, String> {
    let hour = hourly["properties"]["periods"]
        .as_array()
        .and_then(|p| p.first())
        .ok_or("NWS gave no hourly forecast")?;
    let hour_unit = hour["temperatureUnit"].as_str().unwrap_or("F");
    let mut temp_c = number(&hour["temperature"])
        .map(|v| nws_celsius(v, hour_unit))
        .ok_or("NWS gave no temperature")?;
    let mut dew_c = number(&hour["dewpoint"]["value"]).unwrap_or(temp_c);
    let mut humidity = number(&hour["relativeHumidity"]["value"]).unwrap_or(0.0);
    let mut wind_kmh = nws_wind_kmh(hour["windSpeed"].as_str().unwrap_or(""));
    let mut wind_dir = nws_dir(hour["windDirection"].as_str().unwrap_or(""));
    let mut pressure = None;
    let mut clouds = None;
    if let Some(obs) = observation {
        let o = &obs["properties"];
        if let Some(t) = number(&o["temperature"]["value"]) {
            temp_c = t;
        }
        if let Some(d) = number(&o["dewpoint"]["value"]) {
            dew_c = d;
        }
        if let Some(h) = number(&o["relativeHumidity"]["value"]) {
            humidity = h;
        }
        if let Some(w) = number(&o["windSpeed"]["value"]) {
            wind_kmh = nws_wind_unit(w, o["windSpeed"]["unitCode"].as_str().unwrap_or(""));
        }
        if let Some(deg) = number(&o["windDirection"]["value"]) {
            wind_dir = compass(deg);
        }
        pressure = nws_pressure(o);
        clouds = nws_clouds(&o["cloudLayers"]);
    }
    let feels_c = observation
        .and_then(|obs| {
            let o = &obs["properties"];
            number(&o["heatIndex"]["value"]).or_else(|| number(&o["windChill"]["value"]))
        })
        .unwrap_or(temp_c);
    let code = nws_code(hour["shortForecast"].as_str().unwrap_or(""));
    let days = parse_nws_days(forecast, metric);
    if days.is_empty() {
        return Err("NWS gave no daily forecast".into());
    }
    let (hours, rain_note) = nws_hours(hourly, metric);
    Ok(Report {
        place: place.to_string(),
        temp: temperature(temp_c, metric),
        code,
        feels: temperature(feels_c, metric),
        dew: temperature(dew_c, metric),
        humidity: humidity.round() as i32,
        wind: speed(wind_kmh, metric),
        wind_dir,
        wind_unit: if metric { "km/h" } else { "mph" },
        pressure,
        clouds,
        metric,
        days,
        hours,
        rain_note,
        source: "the National Weather Service",
        alerts: Vec::new(),
    })
}

/// The next six hours and the rain line from an NWS hourly forecast. The
/// chance of precipitation is a percent or missing.
fn nws_hours(hourly: &Value, metric: bool) -> (Vec<Hour>, Option<String>) {
    let periods = hourly["properties"]["periods"]
        .as_array()
        .map(|p| p.as_slice())
        .unwrap_or(&[]);
    let mut hours = Vec::new();
    let mut rain_note = None;
    for (i, period) in periods.iter().take(12).enumerate() {
        let raw = number(&period["temperature"]).unwrap_or(0.0);
        let temp = temperature(
            nws_celsius(raw, period["temperatureUnit"].as_str().unwrap_or("F")),
            metric,
        );
        let code = nws_code(period["shortForecast"].as_str().unwrap_or(""));
        let rain = number(&period["probabilityOfPrecipitation"]["value"]).map(|p| p.round() as i32);
        let label = if i == 0 {
            "Now".to_string()
        } else {
            hour_label(period["startTime"].as_str().unwrap_or(""))
        };
        if (1..=6).contains(&i) && rain_note.is_none() && rain.unwrap_or(0) >= 40 {
            rain_note = Some(if label.is_empty() {
                "Rain likely later".to_string()
            } else {
                format!("Rain likely around {label}")
            });
        }
        if i < 6 {
            hours.push(Hour {
                label,
                code,
                temp,
                rain,
            });
        }
    }
    (hours, rain_note)
}

fn nws_celsius(value: f64, unit: &str) -> f64 {
    if unit.eq_ignore_ascii_case("F") {
        (value - 32.0) * 5.0 / 9.0
    } else {
        value
    }
}

/// The first speed in a string such as "3 to 7 mph" or "Calm", in km/h.
fn nws_wind_kmh(text: &str) -> f64 {
    let lower = text.to_ascii_lowercase();
    let Some(value) = lower
        .split_whitespace()
        .find_map(|word| word.parse::<f64>().ok())
    else {
        return 0.0;
    };
    if lower.contains("mph") {
        value * 1.609_344
    } else if lower.contains("knot") || lower.contains(" kt") {
        value * 1.852
    } else if lower.contains("m/s") {
        value * 3.6
    } else {
        value
    }
}

/// The unit of an observation speed, as km/h.
fn nws_wind_unit(value: f64, unit: &str) -> f64 {
    if unit.contains("mi_h") || unit.contains("mph") {
        value * 1.609_344
    } else if unit.contains("m_s") {
        value * 3.6
    } else if unit.contains("kt") {
        value * 1.852
    } else {
        value
    }
}

fn nws_dir(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("N/A") || text.eq_ignore_ascii_case("VRB") {
        "--".to_string()
    } else {
        text.to_ascii_uppercase()
    }
}

fn nws_pressure(props: &Value) -> Option<i32> {
    let pa = number(&props["seaLevelPressure"]["value"])
        .or_else(|| number(&props["barometricPressure"]["value"]))?;
    Some((pa / 100.0).round() as i32)
}

/// Cloud cover from the layers of the observation, in percent.
fn nws_clouds(layers: &Value) -> Option<i32> {
    let layers = layers.as_array()?;
    let mut most = 0;
    for layer in layers {
        let percent = match layer["amount"].as_str().unwrap_or("") {
            "OVC" => 100,
            "BKN" => 75,
            "SCT" => 40,
            "FEW" => 15,
            _ => 0,
        };
        if percent > most {
            most = percent;
        }
    }
    Some(most)
}

/// A WMO code for a short forecast such as "Mostly Sunny" or "Rain Showers".
fn nws_code(text: &str) -> u32 {
    let s = text.to_ascii_lowercase();
    if s.contains("thunder") || s.contains("t-storm") || s.contains("tstorm") {
        return if s.contains("hail") { 96 } else { 95 };
    }
    if s.contains("hail") {
        return 96;
    }
    if s.contains("freezing rain") {
        return 67;
    }
    if s.contains("freezing drizzle") {
        return 57;
    }
    if s.contains("sleet") || s.contains("ice") {
        return 66;
    }
    if s.contains("drizzle") {
        return 51;
    }
    if s.contains("snow") || s.contains("flurr") || s.contains("blizzard") {
        if s.contains("shower") {
            return 85;
        }
        return if s.contains("heavy") {
            75
        } else if s.contains("light") {
            71
        } else {
            73
        };
    }
    if s.contains("rain") || s.contains("shower") {
        if s.contains("shower") {
            return 80;
        }
        return if s.contains("heavy") {
            65
        } else if s.contains("light") {
            61
        } else {
            63
        };
    }
    if s.contains("fog") || s.contains("mist") || s.contains("haze") || s.contains("smoke") {
        return 45;
    }
    if s.contains("partly") || s.contains("scattered") {
        return 2;
    }
    if s.contains("mostly cloudy")
        || s.contains("considerable")
        || s.contains("overcast")
        || s.contains("cloudy")
    {
        return 3;
    }
    if s.contains("mostly") {
        return 1;
    }
    if s.contains("sunny") || s.contains("clear") || s.contains("fair") {
        return 0;
    }
    2
}

/// Group the day and night periods by date: high, low, and the daytime sky.
fn parse_nws_days(forecast: &Value, metric: bool) -> Vec<Day> {
    let periods = forecast["properties"]["periods"]
        .as_array()
        .map(|p| p.as_slice())
        .unwrap_or(&[]);
    let mut dates: Vec<String> = Vec::new();
    let mut highs: Vec<f64> = Vec::new();
    let mut lows: Vec<f64> = Vec::new();
    let mut codes: Vec<u32> = Vec::new();
    for period in periods {
        let Some(start) = period["startTime"].as_str() else {
            continue;
        };
        if start.len() < 10 {
            continue;
        }
        let date = &start[..10];
        let Some(raw) = number(&period["temperature"]) else {
            continue;
        };
        let temp = nws_celsius(raw, period["temperatureUnit"].as_str().unwrap_or("F"));
        let code = nws_code(period["shortForecast"].as_str().unwrap_or(""));
        let daytime = period["isDaytime"].as_bool().unwrap_or(false);
        let idx = if let Some(i) = dates.iter().position(|d| d == date) {
            i
        } else {
            dates.push(date.to_string());
            highs.push(temp);
            lows.push(temp);
            codes.push(code);
            dates.len() - 1
        };
        if temp > highs[idx] {
            highs[idx] = temp;
        }
        if temp < lows[idx] {
            lows[idx] = temp;
        }
        if daytime {
            codes[idx] = code;
        }
    }
    let mut days = Vec::new();
    for i in 0..dates.len().min(7) {
        days.push(Day {
            label: if i == 0 {
                "Today".to_string()
            } else {
                weekday(&dates[i]).to_string()
            },
            code: codes[i],
            hi: temperature(highs[i], metric),
            lo: temperature(lows[i], metric),
        });
    }
    days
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
        assert_eq!(r.source, "Open-Meteo");
        assert_eq!(r.view().credit, "Weather info provided by Open-Meteo");
        assert!(r.alerts.is_empty());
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

    const NWS_DAILY: &str = r#"{
        "properties": {"periods": [
            {"startTime": "2026-12-22T10:00:00-05:00", "isDaytime": true, "temperature": 48, "temperatureUnit": "F", "shortForecast": "Mostly Sunny"},
            {"startTime": "2026-12-22T18:00:00-05:00", "isDaytime": false, "temperature": 43, "temperatureUnit": "F", "shortForecast": "Partly Cloudy"},
            {"startTime": "2026-12-23T06:00:00-05:00", "isDaytime": true, "temperature": 59, "temperatureUnit": "F", "shortForecast": "Rain Showers"},
            {"startTime": "2026-12-23T18:00:00-05:00", "isDaytime": false, "temperature": 40, "temperatureUnit": "F", "shortForecast": "Chance Light Rain"}
        ]}
    }"#;
    const NWS_HOURLY: &str = r#"{
        "properties": {"periods": [
            {"temperature": 46, "temperatureUnit": "F", "dewpoint": {"value": -1.7},
             "relativeHumidity": {"value": 62}, "windSpeed": "3 to 7 mph",
             "windDirection": "W", "shortForecast": "Mostly Sunny"}
        ]}
    }"#;
    const NWS_OBSERVATION: &str = r#"{
        "properties": {
            "temperature": {"value": 7.8, "unitCode": "wmoUnit:degC"},
            "dewpoint": {"value": -1.0},
            "relativeHumidity": {"value": 60},
            "windSpeed": {"value": 11.0, "unitCode": "wmoUnit:km_h-1"},
            "windDirection": {"value": 270},
            "seaLevelPressure": {"value": 102510, "unitCode": "wmoUnit:Pa"},
            "heatIndex": {"value": null},
            "windChill": {"value": 6.1},
            "cloudLayers": [{"amount": "SCT"}, {"amount": "BKN"}]
        }
    }"#;

    #[test]
    fn nws_becomes_a_report() {
        let daily: Value = serde_json::from_str(NWS_DAILY).unwrap();
        let hourly: Value = serde_json::from_str(NWS_HOURLY).unwrap();
        let obs: Value = serde_json::from_str(NWS_OBSERVATION).unwrap();
        let r = parse_nws(&daily, &hourly, Some(&obs), true, "New York, NY").unwrap();
        assert_eq!(r.place, "New York, NY");
        assert_eq!(r.source, "the National Weather Service");
        assert_eq!(
            r.view().credit,
            "Weather info provided by the National Weather Service"
        );
        assert!(r.alerts.is_empty());
        assert_eq!(r.temp, 8);
        assert_eq!(r.feels, 6);
        assert_eq!(r.dew, -1);
        assert_eq!(r.humidity, 60);
        assert_eq!(r.wind, 11);
        assert_eq!(r.wind_dir, "W");
        assert_eq!(r.pressure, Some(1025));
        assert_eq!(r.pressure_text(), "1025 hPa");
        assert_eq!(r.clouds, Some(75));
        assert_eq!(r.summary(), "Mostly clear");
        assert_eq!(r.days.len(), 2);
        assert_eq!(r.days[0].label, "Today");
        assert_eq!(r.days[0].hi, 9);
        assert_eq!(r.days[0].lo, 6);
        assert_eq!(r.days[0].code, 1);
        assert_eq!(r.days[1].label, "Wed");
        assert_eq!(r.days[1].hi, 15);
        assert_eq!(r.days[1].lo, 4);
        assert_eq!(r.days[1].code, 80);
        assert_eq!(r.view().stats[5].value, "75%");
    }

    #[test]
    fn nws_hourly_works_without_an_observation() {
        let daily: Value = serde_json::from_str(NWS_DAILY).unwrap();
        let hourly: Value = serde_json::from_str(NWS_HOURLY).unwrap();
        let r = parse_nws(&daily, &hourly, None, false, "New York, NY").unwrap();
        assert_eq!(r.temp, 46);
        assert_eq!(r.feels, 46);
        assert_eq!(r.wind, 3);
        assert_eq!(r.wind_unit, "mph");
        assert_eq!(r.pressure, None);
        assert_eq!(r.pressure_text(), "--");
        assert_eq!(r.view().stats[5].value, "--");
    }

    #[test]
    fn nws_words_become_weather_codes() {
        assert_eq!(nws_code("Mostly Sunny"), 1);
        assert_eq!(nws_code("Partly Cloudy"), 2);
        assert_eq!(nws_code("Mostly Cloudy"), 3);
        assert_eq!(nws_code("Rain Showers"), 80);
        assert_eq!(nws_code("Chance Light Rain"), 61);
        assert_eq!(nws_code("Snow"), 73);
        assert_eq!(nws_code("Thunderstorms"), 95);
        assert_eq!(nws_code("Areas Of Fog"), 45);
    }

    #[test]
    fn only_us_places_use_nws_in_auto() {
        assert!(nws_country("US"));
        assert!(nws_country("pr"));
        assert!(!nws_country("FR"));
        assert!(!nws_country(""));
    }

    const NWS_ALERTS: &str = r#"{
        "features": [
            {"properties": {"event": "Severe Thunderstorm Watch", "severity": "Moderate", "headline": "", "description": "Thunderstorms possible.", "instruction": "", "expires": "2026-12-22T21:00:00-05:00", "messageType": "Watch", "areaDesc": "New York"}},
            {"properties": {"event": "High Wind Warning", "severity": "Severe", "headline": "High Wind Warning issued December 22 at 3:00 PM until December 23 at 6:00 PM", "description": "West winds 25 to 35 mph with gusts up to 55 mph.", "instruction": "Secure loose objects.", "expires": "2026-12-23T18:00:00-05:00", "messageType": "Alert", "areaDesc": "New York (Manhattan)"}},
            {"properties": {"event": "Cancelled", "severity": "Minor", "messageType": "Cancel"}}
        ]
    }"#;

    #[test]
    fn alerts_are_read_and_sorted_by_severity() {
        let json: Value = serde_json::from_str(NWS_ALERTS).unwrap();
        let alerts = parse_alerts(&json);
        assert_eq!(alerts.len(), 2);
        assert_eq!(alerts[0].event, "High Wind Warning");
        assert_eq!(alerts[0].severity, "Severe");
        assert_eq!(alerts[1].event, "Severe Thunderstorm Watch");
        assert_eq!(alerts[1].headline, "Severe Thunderstorm Watch for New York");
        let text = alert_detail(&alerts[0]);
        assert!(text.contains("Severity: Severe"));
        assert!(text.contains("Expires: Dec 23, 6:00 PM"));
        assert!(text.contains("West winds 25 to 35 mph"));
        assert!(text.contains("What to do: Secure loose objects."));
    }

    #[test]
    fn alert_times_are_readable() {
        assert_eq!(alert_time("2026-12-23T18:00:00-05:00"), "Dec 23, 6:00 PM");
        assert_eq!(alert_time("2026-12-23T00:05:00-05:00"), "Dec 23, 12:05 AM");
        assert_eq!(alert_time("2026-12-23T12:00:00-05:00"), "Dec 23, 12:00 PM");
        assert_eq!(alert_time("bad"), "bad");
    }
}
