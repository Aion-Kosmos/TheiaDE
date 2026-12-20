//! Weather: icon and temperature from Open-Meteo (free, no API key).
//!
//! Needs coordinates in `bar.widgets.weather`; there is deliberately no
//! auto-location. The request runs on a sampler thread with a timeout and the
//! widget stays hidden until the first answer, so a slow or absent network
//! never delays or stalls the bar.

use std::time::{Duration, Instant};
use tiny_skia::Pixmap;
use theia_ipc::WeatherSettings;
use theia_text::TextSystem;
use theia_ui::{Metrics, Theme, Widget};

use crate::poll::{Poller, Seen};
use crate::util::label;

const REFRESH: Duration = Duration::from_secs(15 * 60);
const RETRY: Duration = Duration::from_secs(2 * 60);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reading {
    pub temp: f32,
    pub code: u32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HourlyEntry {
    /// Local hour label, e.g. `"14:00"`.
    pub time: String,
    pub temp: f32,
    pub code: u32,
    pub precip_prob: Option<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WeatherData {
    pub current: Reading,
    pub feels_like: Option<f32>,
    pub humidity: Option<u32>,
    pub wind_speed: Option<f32>,
    pub imperial: bool,
    pub hourly: Vec<HourlyEntry>,
}

pub struct WeatherWidget {
    imperial: bool,
    poll: Poller<Option<WeatherData>>,
    seen: Seen,
}

impl WeatherWidget {
    pub fn new(s: &WeatherSettings) -> Self {
        let imperial = s.units == "imperial";
        let url = request_url(s);
        let mut last_good: Option<WeatherData> = None;
        let poll = Poller::spawn("weather", move || match fetch(&url, imperial) {
            Some(r) => {
                last_good = Some(r);
                (last_good.clone(), REFRESH)
            }
            // Keep showing the last good reading, and try again sooner.
            None => (last_good.clone(), RETRY),
        });
        Self {
            imperial,
            poll,
            seen: Seen::default(),
        }
    }

    pub fn data(&self) -> Option<WeatherData> {
        self.poll.latest().flatten()
    }
}

pub fn request_url(s: &WeatherSettings) -> String {
    let (unit, wind) = if s.units == "imperial" {
        ("fahrenheit", "mph")
    } else {
        ("celsius", "kmh")
    };
    format!(
        "https://api.open-meteo.com/v1/forecast?latitude={}&longitude={}&current=temperature_2m,apparent_temperature,relative_humidity_2m,wind_speed_10m,weather_code&hourly=temperature_2m,weather_code,precipitation_probability&forecast_days=2&timezone=auto&wind_speed_unit={wind}&temperature_unit={unit}",
        s.lat, s.lon
    )
}

fn fetch(url: &str, imperial: bool) -> Option<WeatherData> {
    // ureq is built without a default TLS provider (see the workspace
    // Cargo.toml); hand it `ring` explicitly. rustls 0.23.48 deprecated this
    // constructor (ring has no post-quantum key exchange); that is fine for an
    // anonymous weather GET and avoids the aws-lc C/cmake build.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let tls = ureq::tls::TlsConfig::builder()
        .unversioned_rustls_crypto_provider(std::sync::Arc::new(provider))
        .build();
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(REQUEST_TIMEOUT))
        .tls_config(tls)
        .build()
        .into();
    let body = agent
        .get(url)
        .call()
        .ok()?
        .body_mut()
        .read_to_string()
        .ok()?;
    parse_forecast(&body, imperial)
}

/// `{"current":{"temperature_2m":21.3,"weather_code":2,...}}`
pub fn parse_current(body: &str) -> Option<Reading> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let cur = v.get("current")?;
    Some(Reading {
        temp: cur.get("temperature_2m")?.as_f64()? as f32,
        code: cur.get("weather_code")?.as_u64()? as u32,
    })
}

pub fn parse_forecast(body: &str, imperial: bool) -> Option<WeatherData> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let cur = v.get("current")?;
    let current = Reading {
        temp: cur.get("temperature_2m")?.as_f64()? as f32,
        code: cur.get("weather_code")?.as_u64()? as u32,
    };
    let feels_like = cur
        .get("apparent_temperature")
        .and_then(serde_json::Value::as_f64)
        .map(|x| x as f32);
    let humidity = cur
        .get("relative_humidity_2m")
        .and_then(serde_json::Value::as_u64)
        .map(|x| x as u32);
    let wind_speed = cur
        .get("wind_speed_10m")
        .and_then(serde_json::Value::as_f64)
        .map(|x| x as f32);
    let cur_hour = cur
        .get("time")
        .and_then(serde_json::Value::as_str)
        .map(|t| t.get(..13).unwrap_or(t));

    let mut hourly = Vec::new();
    if let Some(h) = v.get("hourly") {
        let times = h.get("time").and_then(serde_json::Value::as_array);
        let temps = h.get("temperature_2m").and_then(serde_json::Value::as_array);
        let codes = h.get("weather_code").and_then(serde_json::Value::as_array);
        let precips = h
            .get("precipitation_probability")
            .and_then(serde_json::Value::as_array);

        if let (Some(times), Some(temps), Some(codes)) = (times, temps, codes) {
            let n = times.len().min(temps.len()).min(codes.len());
            for i in 0..n {
                let Some(ts) = times[i].as_str() else {
                    continue;
                };
                if let Some(ch) = cur_hour {
                    let entry_hour = ts.get(..13).unwrap_or(ts);
                    if entry_hour < ch {
                        continue;
                    }
                }
                let Some(temp) = temps[i].as_f64() else {
                    continue;
                };
                let Some(code) = codes[i].as_u64() else {
                    continue;
                };
                let precip_prob = precips
                    .and_then(|p| p.get(i))
                    .and_then(serde_json::Value::as_u64)
                    .map(|x| x as u32);
                let label = ts.split_once('T').map_or(ts, |(_, hm)| hm).to_string();
                hourly.push(HourlyEntry {
                    time: label,
                    temp: temp as f32,
                    code: code as u32,
                    precip_prob,
                });
                if hourly.len() >= 12 {
                    break;
                }
            }
        }
    }

    Some(WeatherData {
        current,
        feels_like,
        humidity,
        wind_speed,
        imperial,
        hourly,
    })
}

/// WMO weather code to a human-readable condition label.
pub fn wmo_label(code: u32) -> &'static str {
    match code {
        0 => "Clear sky",
        1 => "Mainly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51..=55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61..=65 => "Rain",
        66 | 67 => "Freezing rain",
        71..=77 => "Snow",
        80..=82 => "Showers",
        85 | 86 => "Snow showers",
        95..=99 => "Thunderstorm",
        _ => "Cloudy",
    }
}

/// WMO weather code to a Nerd Font icon.
pub fn wmo_icon(code: u32) -> &'static str {
    match code {
        0 => "\u{f0599}",                           // clear sky
        1..=3 => "\u{f0595}",                       // partly cloudy
        45 | 48 => "\u{f0591}",                     // fog
        51..=57 | 61..=67 | 80..=82 => "\u{f0597}", // drizzle, rain, showers
        71..=77 | 85 | 86 => "\u{f059b}",           // snow
        95..=99 => "\u{f0593}",                     // thunderstorm
        _ => "\u{f0590}",                           // cloudy / unknown
    }
}

impl Widget for WeatherWidget {
    fn name(&self) -> &str {
        "weather"
    }

    fn update(&mut self, _now: Instant) -> bool {
        self.seen.changed(&self.poll)
    }

    fn draw(
        &mut self,
        pixmap: &mut Pixmap,
        text: &mut TextSystem,
        theme: &Theme,
        m: &Metrics,
        x: f32,
        y: f32,
        h: f32,
    ) -> f32 {
        let Some(Some(data)) = self.poll.latest() else {
            return 0.0;
        };
        let unit = if self.imperial { "°F" } else { "°C" };
        let s = format!("{} {:.0}{unit}", wmo_icon(data.current.code), data.current.temp);
        label(pixmap, text, m, x, y, h, &s, theme.text)
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_an_open_meteo_reply() {
        let body = r#"{"latitude":48.1,"current":{"time":"2026-10-30T12:00","temperature_2m":12.4,"weather_code":61}}"#;
        assert_eq!(
            parse_current(body),
            Some(Reading {
                temp: 12.4,
                code: 61
            })
        );
    }

    #[test]
    fn rejects_garbage_and_partial_replies() {
        assert_eq!(parse_current("not json"), None);
        assert_eq!(parse_current(r#"{"current":{"temperature_2m":1.0}}"#), None);
        assert_eq!(parse_current(r#"{"error":true}"#), None);
    }

    #[test]
    fn url_carries_coordinates_and_units() {
        let s = WeatherSettings {
            lat: 48.14,
            lon: 11.58,
            units: "imperial".into(),
        };
        let u = request_url(&s);
        assert!(u.contains("latitude=48.14") && u.contains("longitude=11.58"));
        assert!(u.ends_with("temperature_unit=fahrenheit"));
        let metric = WeatherSettings {
            units: "metric".into(),
            ..s
        };
        assert!(request_url(&metric).ends_with("temperature_unit=celsius"));
    }

    #[test]
    fn icons_cover_the_wmo_groups() {
        assert_eq!(wmo_icon(0), "\u{f0599}");
        assert_eq!(wmo_icon(63), wmo_icon(81), "rain and showers share an icon");
        assert_eq!(wmo_icon(73), "\u{f059b}");
        assert_eq!(wmo_icon(96), "\u{f0593}");
        assert_eq!(
            wmo_icon(1234),
            "\u{f0590}",
            "unknown codes fall back to cloudy"
        );
    }

    #[test]
    fn parses_hourly_forecast_from_current_hour() {
        let body = r#"{
            "current": {
                "time": "2026-12-16T12:15",
                "temperature_2m": 8.5,
                "apparent_temperature": 6.0,
                "relative_humidity_2m": 72,
                "wind_speed_10m": 14.2,
                "weather_code": 2
            },
            "hourly": {
                "time": ["2026-12-16T11:00", "2026-12-16T12:00", "2026-12-16T13:00"],
                "temperature_2m": [7.0, 8.5, 9.2],
                "weather_code": [1, 2, 61],
                "precipitation_probability": [0, 10, 65]
            }
        }"#;
        let data = parse_forecast(body, false).expect("forecast");
        assert_eq!(data.current.temp, 8.5);
        assert_eq!(data.feels_like, Some(6.0));
        assert_eq!(data.humidity, Some(72));
        assert_eq!(data.wind_speed, Some(14.2));
        assert_eq!(data.hourly.len(), 2);
        assert_eq!(data.hourly[0].time, "12:00");
        assert_eq!(data.hourly[1].time, "13:00");
        assert_eq!(data.hourly[1].precip_prob, Some(65));
        assert_eq!(wmo_label(61), "Rain");
    }
}
