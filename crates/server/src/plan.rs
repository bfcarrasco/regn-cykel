//! Bedste afgangstid: radar-nowcast (0-2 t) blandet med DMI HARMONIE.
use crate::AppState;
use crate::model::{H, Loc};
use crate::radar::{Radar, Snapshot};
use regn_core::api::*;
use regn_core::geo::Path;
use regn_core::radar::RAIN_WET;

const HORIZON_MIN: i64 = 180;
const STEP_MIN: i64 = 5;

/// Vægt på radar vs. model som funktion af minutter efter seneste radarbillede.
fn radar_weight(lead: f32) -> f32 {
    if lead <= 40.0 {
        1.0
    } else if lead >= 120.0 {
        0.0
    } else {
        1.0 - (lead - 40.0) / 80.0
    }
}

struct Ctx<'a> {
    locs: &'a [Loc],
    snap: &'a Snapshot,
    c0: i32,
    r0: i32,
}

impl Ctx<'_> {
    /// (mm/t, sandsynlighed 0..1, radarandel 0..1)
    fn rain_at(&self, frac: f64, lat: f64, lon: f64, t: i64) -> (f32, f32, f32) {
        let x = frac.clamp(0.0, 1.0) * 2.0;
        let i = (x.floor() as usize).min(1);
        let k = (x - i as f64) as f32;
        let (a, b) = (&self.locs[i], &self.locs[i + 1]);
        let m_rate = a.rate(t) * (1.0 - k) + b.rate(t) * k;
        let m_prob = (a.hourly(H::Prob, t) * (1.0 - k) + b.hourly(H::Prob, t) * k) / 100.0;
        match Radar::sample(self.snap, self.c0, self.r0, lat, lon, t) {
            Some((rate, prob, lead)) => {
                let w = radar_weight(lead);
                (w * rate + (1.0 - w) * m_rate, w * prob + (1.0 - w) * m_prob, w)
            }
            None => (m_rate, m_prob, 0.0),
        }
    }
}

fn r2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}
fn r1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

pub async fn plan(st: &AppState, to_work: bool, speed: u8) -> Result<Plan, String> {
    let cfg = &st.cfg;
    let route = st.router.get(&st.http, &cfg.work, &cfg.home).await;
    let mut coords = route.coords.clone();
    if to_work {
        coords.reverse();
    }
    let (from, to) = if to_work { (cfg.home.clone(), cfg.work.clone()) } else { (cfg.work.clone(), cfg.home.clone()) };
    let path = Path::new(coords);
    let ride_sec = path.total / 1000.0 / speed as f64 * 3600.0;
    let ends = [path.at(0.0), path.at(0.5), path.at(1.0)];
    let locs = st.model.get(&st.http, &ends.map(|p| (p.lat, p.lon))).await?;
    if locs.len() < 3 {
        return Err("open-meteo: for få lokationer".into());
    }
    let snap = st.radar.snap.load_full();
    let ctx = Ctx { locs: &locs, snap: &snap, c0: st.radar.c0, r0: st.radar.r0 };

    // Prøvepunkter ca. hvert 30. sekund langs ruten + gennemsnitlig kurs (til mod-/medvind)
    let k = ((ride_sec / 30.0).ceil() as usize).max(8);
    let pts: Vec<_> = (0..k).map(|j| (j as f64 + 0.5) / k as f64).map(|f| (f, path.at(f))).collect();
    let (cb, sb) = pts.iter().fold((0.0, 0.0), |(c, s), (_, p)| (c + p.bearing.to_radians().cos(), s + p.bearing.to_radians().sin()));
    let (cb, sb) = ((cb / k as f64) as f32, (sb / k as f64) as f32);

    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
    let step = STEP_MIN * 60;
    let t0 = (now + step - 1) / step * step;
    let dt = ride_sec / k as f64;

    let mid = &locs[1];
    let departures: Vec<Departure> = (0..=HORIZON_MIN / STEP_MIN)
        .map(|m| {
            let dep = t0 + m * step;
            let (mut mm, mut wet_sec, mut risk, mut w_sum) = (0f64, 0f64, 0f32, 0f32);
            let mut profile = Vec::with_capacity(k);
            for (f, p) in &pts {
                let (rate, prob, w) = ctx.rain_at(*f, p.lat, p.lon, dep + (f * ride_sec) as i64);
                mm += rate as f64 * dt / 3600.0;
                if rate >= RAIN_WET {
                    wet_sec += dt;
                }
                risk = risk.max(prob);
                w_sum += w;
                profile.push(r2(rate));
            }
            let ws = mid.hourly(H::Wind, dep);
            let wd = mid.hourly(H::WindDir, dep).to_radians();
            let headwind = ws * (wd.cos() * cb + wd.sin() * sb);
            let mm = mm as f32;
            let status = if mm < 0.1 && risk < 0.3 {
                Status::Dry
            } else if mm >= 0.5 {
                Status::Wet
            } else {
                Status::Light
            };
            Departure {
                t: dep,
                mm: r2(mm),
                wet_min: r1(wet_sec as f32 / 60.0),
                risk: (risk * 100.0).round() as u8,
                status,
                radar_share: (w_sum / k as f32 * 100.0).round() as u8,
                headwind: r1(headwind),
                wind: r1(ws),
                gust: r1(mid.hourly(H::Gust, dep)),
                temp: r1(mid.hourly(H::Temp, dep)),
                feels: r1(mid.hourly(H::Feels, dep)),
                profile,
            }
        })
        .collect();

    // Tørre huller = sammenhængende tørre afgange
    let mut windows: Vec<Window> = Vec::new();
    for d in departures.iter().filter(|d| d.status == Status::Dry) {
        match windows.last_mut() {
            Some(w) if w.to == d.t - step => w.to = d.t,
            _ => windows.push(Window { from: d.t, to: d.t }),
        }
    }
    let score = |d: &Departure| d.mm + d.risk as f32 / 400.0;
    let best = departures.iter().fold(&departures[0], |a, b| if score(b) < score(a) - 0.005 { b } else { a }).t;

    let timeline = |frac: f64| -> Vec<TimePoint> {
        let p = path.at(frac);
        (0..=HORIZON_MIN / STEP_MIN)
            .map(|m| {
                let t = t0 + m * step;
                let (rate, prob, _) = ctx.rain_at(frac, p.lat, p.lon, t);
                TimePoint { t, rate: r2(rate), prob: (prob * 100.0).round() as u8 }
            })
            .collect()
    };
    let start = path.at(0.0);
    let now_rain = ctx.rain_at(0.0, start.lat, start.lon, now).0;
    let c = &mid.current;
    let after = |v: &[i64]| v.iter().copied().find(|&s| s > now - 3 * 3600).or(v.first().copied()).unwrap_or(0);

    Ok(Plan {
        generated_at: now,
        to_work,
        speed_kmh: speed,
        from,
        to,
        route: RouteInfo {
            coords: path.coords.iter().map(|c| [(c[0] * 1e5).round() / 1e5, (c[1] * 1e5).round() / 1e5]).collect(),
            distance_km: r2((path.total / 1000.0) as f32),
            ride_min: r1((ride_sec / 60.0) as f32),
            osm: route.osm,
        },
        now: NowInfo { rain_rate: r2(now_rain), temp: c.temperature_2m, feels: c.apparent_temperature, wind: c.wind_speed_10m, gust: c.wind_gusts_10m, wind_dir: c.wind_direction_10m },
        sunrise: after(&mid.daily.sunrise),
        sunset: after(&mid.daily.sunset),
        start_tl: timeline(0.0),
        end_tl: timeline(1.0),
        departures,
        windows,
        best,
        radar_latest: snap.latest,
        motion: snap.motion,
    })
}
