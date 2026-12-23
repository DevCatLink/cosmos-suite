//! Weather from Open-Meteo (free, no key). The place is a city typed in Settings (Open-Meteo's
//! geocoding API turns it into coordinates); Windows location is used only if switched on.
//! Refreshes every 30 minutes (every 2 hours on a metered connection such as the phone hotspot),
//! never while battery saver is on, and the last forecast is cached on disk so the widget shows
//! at once after a restart.

use egui::{Align2, Color32, Pos2, Rect, Stroke, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};

use crate::config::{WeatherCfg, WidgetCfg};
use crate::jobs::{Update, send};
use crate::theme::{self, pal};
use crate::widgets::Action;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Place { pub name: String, pub detail: String, pub lat: f64, pub lon: f64 }

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Day { pub weekday: u8, pub code: u8, pub hi: f32, pub lo: f32 }

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Data {
    pub place: String,
    pub temp: f32,
    pub feels: f32,
    pub code: u8,
    pub is_day: bool,
    pub humidity: f32,
    pub wind: f32,
    pub days: Vec<Day>,
    pub fahrenheit: bool,
    /// Unix seconds of the fetch.
    pub fetched: i64,
    #[serde(default)] pub metered: bool,
    /// Yesterday's highest temperature.
    #[serde(default)] pub yesterday_hi: Option<f32>,
}

#[derive(Default)]
pub struct State {
    pub data: Option<Data>,
    pub error: Option<String>,
    pub loading: bool,
    /// Settings: city search results.
    pub places: Vec<Place>,
    pub searching: bool,
}

fn cache_path() -> std::path::PathBuf { crate::util::data_dir().join("weather.json") }

pub fn load_cache() -> Option<Data> { serde_json::from_slice(&std::fs::read(cache_path()).ok()?).ok() }

/// Is the current internet connection metered (phone hotspot, roaming, over the data limit)?
pub fn metered() -> bool {
    use windows::Networking::Connectivity::*;
    (|| -> windows::core::Result<bool> {
        let p = NetworkInformation::GetInternetConnectionProfile()?;
        let c = p.GetConnectionCost()?;
        Ok(c.NetworkCostType()? != NetworkCostType::Unrestricted || c.Roaming()? || c.OverDataLimit()?)
    })().unwrap_or(false)
}

/// Seconds between automatic refreshes.
pub fn interval_s(metered: bool) -> u64 { if metered { 2 * 3600 } else { 30 * 60 } }

fn windows_location() -> Result<(f64, f64), String> {
    use windows::Devices::Geolocation::*;
    let err = |_| "Windows location is off (Settings → Privacy → Location)".to_string();
    let access = Geolocator::RequestAccessAsync().and_then(|o| o.join()).map_err(err)?;
    if access != GeolocationAccessStatus::Allowed { return Err("Windows location is off (Settings → Privacy → Location)".into()); }
    let g = Geolocator::new().map_err(err)?;
    let pos = g.GetGeopositionAsync().and_then(|o| o.join()).map_err(|_| "Location not available".to_string())?;
    let p = pos.Coordinate().and_then(|c| c.Point()).and_then(|p| p.Position()).map_err(|_| "Location not available".to_string())?;
    Ok((p.Latitude, p.Longitude))
}

/// Fetch the forecast (worker thread).
pub fn fetch(cfg: WeatherCfg) {
    let t0 = std::time::Instant::now();
    let r = (|| -> Result<Data, String> {
        let (lat, lon, place) = if cfg.use_windows_location {
            let (a, b) = windows_location()?;
            (a, b, "Current location".to_string())
        } else {
            if cfg.place.is_empty() { return Err("Choose your city in Settings".into()); }
            (cfg.lat, cfg.lon, cfg.place.split(',').next().unwrap_or_default().to_string())
        };
        let unit = if cfg.fahrenheit { "&temperature_unit=fahrenheit&wind_speed_unit=mph" } else { "" };
        let path = format!(
            "/v1/forecast?latitude={lat:.4}&longitude={lon:.4}&current=temperature_2m,apparent_temperature,weather_code,is_day,relative_humidity_2m,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&past_days=1&forecast_days=6{unit}");
        let body = crate::net::get("api.open-meteo.com", &path)?;
        let v: serde_json::Value = serde_json::from_slice(&body).map_err(|_| "Unexpected answer".to_string())?;
        let c = &v["current"];
        let f = |x: &serde_json::Value| x.as_f64().unwrap_or(0.0) as f32;
        let mut days = Vec::new();
        let d = &v["daily"];
        if let Some(times) = d["time"].as_array() {
            for (i, t) in times.iter().enumerate() {
                let date = t.as_str().unwrap_or_default();
                days.push(Day {
                    weekday: weekday_of(date),
                    code: d["weather_code"][i].as_u64().unwrap_or(0) as u8,
                    hi: f(&d["temperature_2m_max"][i]),
                    lo: f(&d["temperature_2m_min"][i]),
                });
            }
        }
        // the list starts with yesterday, the widgets' own list with today
        let today = c["time"].as_str().and_then(|t| t.get(..10)).unwrap_or_default();
        let before = d["time"].as_array().and_then(|t| t.iter().position(|x| x == today)).unwrap_or(0).min(days.len());
        let yesterday_hi = days.drain(..before).next_back().map(|y| y.hi);
        Ok(Data {
            place, temp: f(&c["temperature_2m"]), feels: f(&c["apparent_temperature"]), code: c["weather_code"].as_u64().unwrap_or(0) as u8,
            is_day: c["is_day"].as_u64().unwrap_or(1) == 1, humidity: f(&c["relative_humidity_2m"]), wind: f(&c["wind_speed_10m"]),
            days, fahrenheit: cfg.fahrenheit, fetched: crate::util::now_unix(), metered: metered(), yesterday_hi,
        })
    })();
    if let Ok(d) = &r {
        if let Ok(b) = serde_json::to_vec(d) { let _ = crate::util::write_atomic(&cache_path(), &b); }
        send(Update::Perf("weather_fetch", t0.elapsed().as_secs_f32() * 1000.0));
    }
    send(Update::Weather(r));
}

/// City search for Settings (worker thread).
pub fn geocode(q: String) {
    let r = (|| -> Result<Vec<Place>, String> {
        let body = crate::net::get("geocoding-api.open-meteo.com", &format!("/v1/search?name={}&count=6&language=en&format=json", crate::net::enc(q.trim())))?;
        let v: serde_json::Value = serde_json::from_slice(&body).map_err(|_| "Unexpected answer".to_string())?;
        let mut out = Vec::new();
        for r in v["results"].as_array().into_iter().flatten() {
            let s = |k: &str| r[k].as_str().unwrap_or_default().to_string();
            let detail = [s("admin1"), s("country")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
            out.push(Place { name: s("name"), detail, lat: r["latitude"].as_f64().unwrap_or(0.0), lon: r["longitude"].as_f64().unwrap_or(0.0) });
        }
        if out.is_empty() { return Err("No place with that name".into()); }
        Ok(out)
    })();
    send(Update::Places(r));
}

/// Day of week (0 = Sunday) of "YYYY-MM-DD" (Sakamoto).
fn weekday_of(date: &str) -> u8 {
    let mut it = date.split('-').filter_map(|x| x.parse::<i32>().ok());
    let (Some(mut y), Some(m), Some(d)) = (it.next(), it.next(), it.next()) else { return 0 };
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    if m < 3 { y -= 1; }
    ((y + y / 4 - y / 100 + y / 400 + T[((m - 1) as usize).min(11)] + d).rem_euclid(7)) as u8
}

pub fn describe(code: u8) -> &'static str {
    match code {
        0 => "Clear", 1 => "Mostly clear", 2 => "Partly cloudy", 3 => "Cloudy", 45 | 48 => "Fog",
        51..=57 => "Drizzle", 61..=65 => "Rain", 66 | 67 => "Freezing rain", 71..=77 => "Snow",
        80..=82 => "Showers", 85 | 86 => "Snow showers", 95..=99 => "Thunderstorm", _ => "—",
    }
}

/// Procedural One UI weather icon (sun, moon, cloud, rain, snow, bolt, fog).
pub fn icon(p: &egui::Painter, c: Pos2, s: f32, code: u8, day: bool) {
    let sun = Color32::from_rgb(0xff, 0xc8, 0x3d);
    let moon = Color32::from_rgb(0xd8, 0xdc, 0xf0);
    let cloud = Color32::from_rgb(0xe6, 0xea, 0xf2);
    let dark_cloud = Color32::from_rgb(0x9c, 0xa3, 0xb4);
    let drop = Color32::from_rgb(0x5a, 0xa9, 0xff);
    let draw_sun = |c: Pos2, r: f32| {
        if day {
            p.circle_filled(c, r, sun);
            for i in 0..8 {
                let a = i as f32 / 8.0 * std::f32::consts::TAU;
                let d = vec2(a.cos(), a.sin());
                p.line_segment([c + d * r * 1.35, c + d * r * 1.75], Stroke::new(r * 0.22, sun));
            }
        } else {
            p.circle_filled(c, r, moon);
            p.circle_filled(c + vec2(r * 0.55, -r * 0.4), r * 0.85, Color32::from_rgb(0x10, 0x12, 0x1a));
        }
    };
    let draw_cloud = |c: Pos2, w: f32, col: Color32| {
        p.circle_filled(c + vec2(-w * 0.28, w * 0.06), w * 0.24, col);
        p.circle_filled(c + vec2(0.02 * w, -w * 0.1), w * 0.32, col);
        p.circle_filled(c + vec2(w * 0.3, w * 0.08), w * 0.22, col);
        p.rect_filled(Rect::from_min_max(c + vec2(-w * 0.28, w * 0.04), c + vec2(w * 0.3, w * 0.3)), 0.0, col);
    };
    match code {
        0 => draw_sun(c, s * 0.3),
        1 | 2 => { draw_sun(c + vec2(-s * 0.15, -s * 0.15), s * 0.24); draw_cloud(c + vec2(s * 0.08, s * 0.08), s * 0.7, cloud); }
        3 => draw_cloud(c, s * 0.85, cloud),
        45 | 48 => for i in 0..4 {
            let y = c.y - s * 0.24 + i as f32 * s * 0.16;
            p.line_segment([pos2(c.x - s * 0.36, y), pos2(c.x + s * 0.36, y)], Stroke::new(s * 0.07, dark_cloud));
        },
        71..=77 | 85 | 86 => {
            draw_cloud(c + vec2(0.0, -s * 0.12), s * 0.8, cloud);
            for i in 0..3 { p.circle_filled(c + vec2((i as f32 - 1.0) * s * 0.22, s * 0.3), s * 0.06, Color32::WHITE); }
        }
        95..=99 => {
            draw_cloud(c + vec2(0.0, -s * 0.12), s * 0.8, dark_cloud);
            let bolt = [c + vec2(0.02 * s, 0.08 * s), c + vec2(-0.1 * s, 0.3 * s), c + vec2(0.02 * s, 0.3 * s), c + vec2(-0.06 * s, 0.48 * s)];
            p.line_segment([bolt[0], bolt[1]], Stroke::new(s * 0.07, sun));
            p.line_segment([bolt[1], bolt[2]], Stroke::new(s * 0.07, sun));
            p.line_segment([bolt[2], bolt[3]], Stroke::new(s * 0.07, sun));
        }
        _ => {
            // drizzle, rain, showers
            draw_cloud(c + vec2(0.0, -s * 0.12), s * 0.8, if code >= 61 { dark_cloud } else { cloud });
            for i in 0..3 {
                let x = c.x + (i as f32 - 1.0) * s * 0.22;
                p.line_segment([pos2(x + s * 0.04, c.y + s * 0.2), pos2(x - s * 0.04, c.y + s * 0.38)], Stroke::new(s * 0.06, drop));
            }
        }
    }
}

pub fn draw(ui: &mut Ui, r: Rect, w: &WidgetCfg, d: &super::Data, out: &mut Vec<Action>) {
    let p = pal();
    let painter = ui.painter().clone();
    let st = &d.weather;
    let Some(wd) = &st.data else {
        let msg = st.error.as_deref().unwrap_or(if st.loading { "Loading weather…" } else { "Choose your city in Settings" });
        painter.text(r.left_top(), Align2::LEFT_TOP, crate::theme::ic::WEATHER, theme::font(22.0), p.accent_text);
        painter.text(r.left_top() + vec2(0.0, 34.0), Align2::LEFT_TOP, msg, theme::font(14.0), p.muted);
        if ui.interact(r, ui.scope_id().with("wx"), egui::Sense::click()).clicked() { out.push(Action::Settings(Some(w.id))); }
        return;
    };
    let unit = if wd.fahrenheit { "°F" } else { "°" };
    let big = (r.height().min(170.0) * 0.42).min(r.width() * 0.3);
    let isz = big * 1.1;
    // the place name stops short of the weather icon
    theme::text_fit(&painter, r.left_top(), Align2::LEFT_TOP, &wd.place, theme::font_bold(14.0), p.text, r.width() - isz - 8.0);
    painter.text(r.left_top() + vec2(0.0, 16.0), Align2::LEFT_TOP, format!("{:.0}{unit}", wd.temp), theme::font_light(big), p.text);
    icon(&painter, pos2(r.right() - isz * 0.55, r.top() + isz * 0.55), isz, wd.code, wd.is_day);
    let today = wd.days.first();
    let line2 = match today { Some(t) => format!("{}  ↑{:.0}° ↓{:.0}°", describe(wd.code), t.hi, t.lo), None => describe(wd.code).to_string() };
    let y2 = r.top() + 18.0 + big * 1.12;
    let side_forecast = w.w >= 4 && w.h == 2 && wd.days.len() > 1;
    // beside the forecast the summary keeps to the left half
    let line_w = if side_forecast { r.width() / 2.0 - 8.0 } else { r.width() };
    if y2 + 16.0 <= r.bottom() + 2.0 { theme::text_fit(&painter, pos2(r.left(), y2), Align2::LEFT_TOP, &line2, theme::font(13.0), p.muted, line_w); }
    if w.w >= 4 && w.h >= 2 && wd.days.len() > 1 {
        // forecast on the right half (wide) or below (tall)
        let tall = w.h >= 3;
        let n = if tall { 5 } else { 3 }.min(wd.days.len() - 1);
        let area = if tall { Rect::from_min_max(pos2(r.left(), y2 + 24.0), r.max) } else { Rect::from_min_max(pos2(r.center().x + 8.0, r.top() + isz + 4.0), r.max) };
        let colw = area.width() / n as f32;
        for (i, day) in wd.days.iter().skip(1).take(n).enumerate() {
            let x = area.left() + colw * (i as f32 + 0.5);
            painter.text(pos2(x, area.top()), Align2::CENTER_TOP, super::WEEKDAYS[day.weekday as usize % 7], theme::font(12.0), p.muted);
            icon(&painter, pos2(x, area.top() + 30.0), 26.0, day.code, true);
            painter.text(pos2(x, area.top() + 48.0), Align2::CENTER_TOP, format!("{:.0}°", day.hi), theme::font_bold(13.0), p.text);
            if area.top() + 80.0 < area.bottom() + 6.0 {
                painter.text(pos2(x, area.top() + 64.0), Align2::CENTER_TOP, format!("{:.0}°", day.lo), theme::font(12.0), p.muted);
            }
        }
    }
    // "Using phone data" only where it can't collide with the forecast (always in the tooltip)
    if d.metered && w.w >= 3 && !side_forecast && w.h < 3 && y2 + 34.0 <= r.bottom() {
        painter.text(r.left_bottom(), Align2::LEFT_BOTTOM, "Using phone data", theme::font(11.0), p.muted);
    }
    let resp = ui.interact(r, ui.scope_id().with("wx"), egui::Sense::click());
    if resp.clicked() { out.push(Action::RefreshWeather); }
    resp.on_hover_text(details(wd, d.metered));
}

/// Tooltip: what the widget itself has no room for.
pub fn details(wd: &Data, metered: bool) -> String {
    let (unit, speed) = if wd.fahrenheit { ("°F", "mph") } else { ("°", "km/h") };
    format!("Feels like {:.0}{unit} · humidity {:.0}% · wind {:.0} {speed}\nUpdated {} · Open-Meteo.com{}",
        wd.feels, wd.humidity, wd.wind, ago(wd.fetched), if metered { " · using phone data" } else { "" })
}

fn ago(t: i64) -> String {
    let m = (crate::util::now_unix() - t).max(0) / 60;
    if m < 1 { "just now".into() } else if m < 60 { format!("{m} min ago") } else { format!("{} h ago", m / 60) }
}
