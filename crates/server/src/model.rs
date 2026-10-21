//! DMI HARMONIE via Open-Meteo ("dmi_seamless"): nedbør pr. 15 min, vind, temperatur, sol.
use crate::config::USER_AGENT;
use serde::Deserialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Deserialize, Clone)]
pub struct M15 {
    pub time: Vec<i64>,
    pub precipitation: Vec<Option<f32>>,
}
#[derive(Deserialize, Clone)]
pub struct Hourly {
    pub time: Vec<i64>,
    pub precipitation_probability: Vec<Option<f32>>,
    pub temperature_2m: Vec<Option<f32>>,
    pub apparent_temperature: Vec<Option<f32>>,
    pub wind_speed_10m: Vec<Option<f32>>,
    pub wind_direction_10m: Vec<Option<f32>>,
    pub wind_gusts_10m: Vec<Option<f32>>,
}
#[derive(Deserialize, Clone)]
pub struct Daily {
    pub sunrise: Vec<i64>,
    pub sunset: Vec<i64>,
}
#[derive(Deserialize, Clone)]
pub struct Current {
    pub temperature_2m: f32,
    pub apparent_temperature: f32,
    pub wind_speed_10m: f32,
    pub wind_direction_10m: f32,
    pub wind_gusts_10m: f32,
}
#[derive(Deserialize, Clone)]
pub struct Loc {
    pub minutely_15: M15,
    pub hourly: Hourly,
    pub daily: Daily,
    pub current: Current,
}

#[derive(Clone, Copy)]
pub enum H {
    Prob,
    Temp,
    Feels,
    Wind,
    WindDir,
    Gust,
}

impl Loc {
    /// mm/t ved tidspunkt t. Værdien ved time[i] er summen af de foregående 15 min.
    pub fn rate(&self, t: i64) -> f32 {
        let m = &self.minutely_15;
        if m.time.is_empty() {
            return 0.0;
        }
        let i = ((t - m.time[0]) as f64 / 900.0).ceil().clamp(0.0, (m.time.len() - 1) as f64) as usize;
        m.precipitation[i].unwrap_or(0.0) * 4.0
    }
    pub fn hourly(&self, k: H, t: i64) -> f32 {
        let h = &self.hourly;
        if h.time.is_empty() {
            return 0.0;
        }
        let i = ((t - h.time[0]) as f64 / 3600.0).floor().clamp(0.0, (h.time.len() - 1) as f64) as usize;
        let v = match k {
            H::Prob => &h.precipitation_probability,
            H::Temp => &h.temperature_2m,
            H::Feels => &h.apparent_temperature,
            H::Wind => &h.wind_speed_10m,
            H::WindDir => &h.wind_direction_10m,
            H::Gust => &h.wind_gusts_10m,
        };
        v.get(i).copied().flatten().unwrap_or(0.0)
    }
}

pub struct Model {
    cache: Mutex<Option<(String, Instant, Vec<Loc>)>>,
}

impl Model {
    pub fn new() -> Self {
        Self { cache: Mutex::new(None) }
    }

    pub async fn get(&self, http: &reqwest::Client, pts: &[(f64, f64)]) -> Result<Vec<Loc>, String> {
        let lat = pts.iter().map(|p| format!("{:.3}", p.0)).collect::<Vec<_>>().join(",");
        let lon = pts.iter().map(|p| format!("{:.3}", p.1)).collect::<Vec<_>>().join(",");
        let key = format!("{lat}|{lon}");
        if let Some((k, at, v)) = self.cache.lock().unwrap().as_ref()
            && *k == key
            && at.elapsed() < Duration::from_secs(300)
        {
            return Ok(v.clone());
        }
        let url = format!(
            "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&models=dmi_seamless\
             &minutely_15=precipitation\
             &hourly=precipitation_probability,temperature_2m,apparent_temperature,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
             &daily=sunrise,sunset&current=temperature_2m,apparent_temperature,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
             &wind_speed_unit=ms&timeformat=unixtime&timezone=Europe%2FCopenhagen&past_minutely_15=2&forecast_minutely_15=24&forecast_days=2"
        );
        let res = async {
            let r = http.get(url).header("User-Agent", USER_AGENT).timeout(Duration::from_secs(10)).send().await.map_err(|e| e.to_string())?;
            let body = r.error_for_status().map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?;
            // Én lokation giver et objekt, flere giver en liste.
            serde_json::from_slice::<Vec<Loc>>(&body).or_else(|_| serde_json::from_slice::<Loc>(&body).map(|l| vec![l])).map_err(|e| format!("open-meteo json: {e}"))
        }
        .await;
        match res {
            Ok(v) => {
                *self.cache.lock().unwrap() = Some((key, Instant::now(), v.clone()));
                Ok(v)
            }
            Err(e) => match self.cache.lock().unwrap().as_ref() {
                Some((k, _, v)) if *k == key => Ok(v.clone()), // hellere gammel data end ingen
                _ => Err(e),
            },
        }
    }
}
