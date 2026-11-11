//! DMI HARMONIE via Open-Meteo ("dmi_seamless"): nedbør pr. 15 min, vind, temperatur, sol.
use crate::cache::{Budget, Cache};
use crate::error::{Error, Result};
use regn_core::api::{NowInfo, TimePoint};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;

/// Så længe genbruges et modelsvar uden at spørge igen.
pub const TTL: Duration = Duration::from_secs(300);
/// Ved manuel opdatering accepteres kun svar yngre end dette.
pub const TTL_FRESH: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
pub struct M15 {
    pub time: Vec<i64>,
    pub precipitation: Vec<Option<f32>>,
}
#[derive(Deserialize)]
pub struct Hourly {
    pub time: Vec<i64>,
    pub precipitation_probability: Vec<Option<f32>>,
    pub temperature_2m: Vec<Option<f32>>,
    pub apparent_temperature: Vec<Option<f32>>,
    pub wind_speed_10m: Vec<Option<f32>>,
    pub wind_direction_10m: Vec<Option<f32>>,
    pub wind_gusts_10m: Vec<Option<f32>>,
}
#[derive(Deserialize)]
pub struct Daily {
    pub sunrise: Vec<i64>,
    pub sunset: Vec<i64>,
}
#[derive(Deserialize)]
pub struct Current {
    pub temperature_2m: f32,
    pub apparent_temperature: f32,
    pub wind_speed_10m: f32,
    pub wind_direction_10m: f32,
    pub wind_gusts_10m: f32,
}
/// Modeldata for ét punkt.
#[derive(Deserialize)]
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
        let Some(&t0) = m.time.first() else { return 0.0 };
        let i = ((t - t0) as f64 / 900.0).ceil().clamp(0.0, (m.time.len() - 1) as f64) as usize;
        m.precipitation.get(i).copied().flatten().unwrap_or(0.0) * 4.0
    }

    pub fn hourly(&self, k: H, t: i64) -> f32 {
        let h = &self.hourly;
        let Some(&t0) = h.time.first() else { return 0.0 };
        let i = ((t - t0) as f64 / 3600.0).floor().clamp(0.0, (h.time.len() - 1) as f64) as usize;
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

    /// (mm/t, sandsynlighed 0..1)
    pub fn rain(&self, t: i64) -> (f32, f32) {
        (self.rate(t), self.hourly(H::Prob, t) / 100.0)
    }

    pub fn time_point(&self, t: i64) -> TimePoint {
        TimePoint { t, rate: self.rate(t), prob: self.hourly(H::Prob, t).round().clamp(0.0, 100.0) as u8 }
    }

    /// (solopgang, solnedgang) for dagslysperioden omkring `now`: i dag indtil solen er gået ned, derefter i morgen.
    pub fn daylight(&self, now: i64) -> (i64, i64) {
        let d = &self.daily;
        let i = d.sunset.iter().position(|&s| s > now).unwrap_or(d.sunset.len().saturating_sub(1));
        (d.sunrise.get(i).copied().unwrap_or(0), d.sunset.get(i).copied().unwrap_or(0))
    }

    pub fn now_info(&self, rain_rate: f32) -> NowInfo {
        let c = &self.current;
        NowInfo { rain_rate, temp: c.temperature_2m, feels: c.apparent_temperature, wind: c.wind_speed_10m, gust: c.wind_gusts_10m, wind_dir: c.wind_direction_10m }
    }
}

/// Et modelsvar for et eller flere punkter.
pub struct Forecast {
    /// Hvornår svaret blev hentet (unix-sek).
    pub fetched: i64,
    pub locs: Vec<Loc>,
}

pub struct Model {
    cache: Cache<String, Arc<Forecast>>,
    /// Ét kald ad gangen: samtidige forespørgsler på det samme venter og deler svaret.
    gate: tokio::sync::Mutex<()>,
    /// Loft over kald til Open-Meteo, så et væld af forskellige positioner ikke kan bruge kvoten op.
    budget: Budget,
}

impl Model {
    pub fn new() -> Self {
        Self { cache: Cache::new(48), gate: tokio::sync::Mutex::new(()), budget: Budget::new(40, Duration::from_secs(600)) }
    }

    /// Modeldata for punkterne (i samme rækkefølge). Svar yngre end `max_age` genbruges;
    /// fejler opslaget, bruges et ældre svar hvis der er et — hellere lidt gammel data end ingen.
    pub async fn get(&self, http: &reqwest::Client, pts: &[(f64, f64)], max_age: Duration) -> Result<Arc<Forecast>> {
        let join = |f: fn(&(f64, f64)) -> f64| pts.iter().map(|p| format!("{:.3}", f(p))).collect::<Vec<_>>().join(",");
        let (lat, lon) = (join(|p| p.0), join(|p| p.1));
        let key = format!("{lat}|{lon}");
        if let Some(f) = self.cache.fresh(&key, max_age) {
            return Ok(f);
        }
        let _turn = self.gate.lock().await;
        if let Some(f) = self.cache.fresh(&key, max_age) {
            return Ok(f);
        }
        let stale = self.cache.get(&key).map(|(_, f)| f);
        if !self.budget.try_take() {
            return stale.ok_or(Error::Busy);
        }
        match fetch(http, &lat, &lon, pts.len()).await {
            Ok(locs) => {
                let f = Arc::new(Forecast { fetched: crate::now(), locs });
                self.cache.put(key, f.clone());
                Ok(f)
            }
            Err(e) => match stale {
                Some(f) => {
                    eprintln!("[model] {e} – bruger tidligere svar");
                    Ok(f)
                }
                None => Err(e),
            },
        }
    }
}

async fn fetch(http: &reqwest::Client, lat: &str, lon: &str, expected: usize) -> Result<Vec<Loc>> {
    let url = format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}&models=dmi_seamless\
         &minutely_15=precipitation\
         &hourly=precipitation_probability,temperature_2m,apparent_temperature,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
         &daily=sunrise,sunset&current=temperature_2m,apparent_temperature,wind_speed_10m,wind_direction_10m,wind_gusts_10m\
         &wind_speed_unit=ms&timeformat=unixtime&timezone=Europe%2FCopenhagen&past_minutely_15=2&forecast_minutely_15=24&forecast_days=2"
    );
    let body = http.get(url).timeout(Duration::from_secs(10)).send().await?.error_for_status()?.bytes().await?;
    // Ét punkt giver et objekt, flere giver en liste.
    let locs = if expected == 1 { serde_json::from_slice::<Loc>(&body).map(|l| vec![l]) } else { serde_json::from_slice::<Vec<Loc>>(&body) }.map_err(|e| Error::upstream("open-meteo json", e))?;
    if locs.len() != expected {
        return Err(Error::Upstream(format!("open-meteo: {} punkter, forventede {expected}", locs.len())));
    }
    Ok(locs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loc() -> Loc {
        serde_json::from_str(
            r#"{"minutely_15":{"time":[0,900,1800],"precipitation":[0.0,0.5,null]},
                "hourly":{"time":[0,3600],"precipitation_probability":[10,80],"temperature_2m":[5,6],"apparent_temperature":[2,3],
                          "wind_speed_10m":[4,5],"wind_direction_10m":[270,280],"wind_gusts_10m":[8,9]},
                "daily":{"sunrise":[100,86500],"sunset":[30000,116400]},
                "current":{"temperature_2m":5,"apparent_temperature":2,"wind_speed_10m":4,"wind_direction_10m":270,"wind_gusts_10m":8}}"#,
        )
        .unwrap()
    }

    #[test]
    fn lookups() {
        let l = loc();
        assert_eq!(l.rate(0), 0.0);
        assert_eq!(l.rate(1), 2.0, "0,5 mm på 15 min = 2 mm/t");
        assert_eq!(l.rate(900), 2.0);
        assert_eq!(l.rate(901), 0.0, "null tæller som tørt");
        assert_eq!(l.rate(99_999), 0.0);
        assert_eq!(l.hourly(H::Prob, 3599), 10.0);
        assert_eq!(l.rain(3600), (0.0, 0.8));
        assert_eq!(l.time_point(600), TimePoint { t: 600, rate: 2.0, prob: 10 });
    }

    #[test]
    fn daylight_period() {
        let l = loc();
        assert_eq!(l.daylight(50), (100, 30000), "før solopgang: dagens periode");
        assert_eq!(l.daylight(20_000), (100, 30000), "om dagen: dagens periode");
        assert_eq!(l.daylight(40_000), (86500, 116400), "efter solnedgang: i morgen");
        assert_eq!(l.daylight(999_999), (86500, 116400));
    }
}
