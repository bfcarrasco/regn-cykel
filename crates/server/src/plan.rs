//! Turplanen: regn på cykelturen for hver afgangstid de næste 3 timer.
//! Radar-nowcast (0-2 t) blandet med DMI HARMONIE.
use crate::AppState;
use crate::error::{Error, Result};
use crate::model::{self, H, Loc};
use regn_core::api::*;
use regn_core::geo::{Path, PathPoint};
use regn_core::nowcast::{Rain, blend};
use regn_core::radar::{Nowcaster, RAIN_WET};
use std::time::Duration;

const HORIZON_MIN: i64 = 180;
const STEP: i64 = 5 * 60;

pub(crate) fn r2(v: f32) -> f32 {
    (v * 100.0).round() / 100.0
}
fn r1(v: f32) -> f32 {
    (v * 10.0).round() / 10.0
}

/// Afgangstider: "nu" (helt minut) og derefter hvert 5. minut på klokkeslættet.
pub(crate) fn slots(now: i64) -> Vec<i64> {
    let now_min = now / 60 * 60;
    // første klokkeslæt mindst 2 minutter efter "nu", så de to første afgange ikke er næsten ens
    let first = (now_min + 120 + STEP - 1) / STEP * STEP;
    std::iter::once(now_min).chain((0..=HORIZON_MIN * 60 / STEP).map(|m| first + m * STEP)).collect()
}

/// Regnen langs ruten for én afgang.
struct Ride {
    mm: f32,
    wet_sec: f32,
    /// højeste sandsynlighed undervejs, 0..1
    risk: f32,
    /// radarens gennemsnitlige andel, 0..1
    radar: f32,
    profile: Vec<f32>,
}

impl Ride {
    fn status(&self) -> Status {
        Status::of(self.mm, self.risk)
    }
}

/// Alt der skal til for at slå regn op langs ruten.
struct Ctx<'a> {
    /// modeldata ved rutens start, midte og slutning
    locs: &'a [Loc],
    radar: Option<Nowcaster<'a>>,
    /// prøvepunkter langs ruten: (andel af turen, position)
    pts: Vec<(f64, PathPoint)>,
    ride_sec: f64,
}

impl Ctx<'_> {
    /// Regn et sted på ruten (`frac` = andel af turen) på tidspunkt t.
    fn rain_at(&self, frac: f64, p: &PathPoint, t: i64) -> Rain {
        // modellen interpoleres mellem start, midte og slutning
        let x = frac.clamp(0.0, 1.0) * 2.0;
        let i = (x as usize).min(1);
        let k = (x - i as f64) as f32;
        let (a, b) = (self.locs[i].rain(t), self.locs[i + 1].rain(t));
        let model = (a.0 + (b.0 - a.0) * k, a.1 + (b.1 - a.1) * k);
        blend(self.radar.and_then(|n| n.sample(p.lat, p.lon, t)), Some(model)).unwrap_or(Rain { rate: model.0, prob: model.1, radar: 0.0 })
    }

    fn ride(&self, depart: i64) -> Ride {
        let n = self.pts.len() as f32;
        let dt = self.ride_sec as f32 / n;
        let mut r = Ride { mm: 0.0, wet_sec: 0.0, risk: 0.0, radar: 0.0, profile: Vec::with_capacity(self.pts.len()) };
        for (f, p) in &self.pts {
            let rain = self.rain_at(*f, p, depart + (f * self.ride_sec) as i64);
            r.mm += rain.rate * dt / 3600.0;
            if rain.rate >= RAIN_WET {
                r.wet_sec += dt;
            }
            r.risk = r.risk.max(rain.prob);
            r.radar += rain.radar / n;
            r.profile.push(r2(rain.rate));
        }
        r
    }

    fn is_dry(&self, depart: i64) -> bool {
        self.ride(depart).status() == Status::Dry
    }

    fn timeline(&self, frac: f64, p: &PathPoint, times: &[i64]) -> Vec<TimePoint> {
        times
            .iter()
            .map(|&t| {
                let rain = self.rain_at(frac, p, t);
                TimePoint { t, rate: r2(rain.rate), prob: (rain.prob * 100.0).round() as u8 }
            })
            .collect()
    }
}

/// Tørre afgangsvinduer. Kanterne findes med minutpræcision mellem to 5-minutters afgange.
fn dry_windows(deps: &[Departure], is_dry: impl Fn(i64) -> bool) -> Vec<Window> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < deps.len() {
        if deps[i].status != Status::Dry {
            i += 1;
            continue;
        }
        let mut from = deps[i].t;
        if i > 0 {
            while from - 60 > deps[i - 1].t && is_dry(from - 60) {
                from -= 60;
            }
        }
        let mut j = i;
        while j + 1 < deps.len() && deps[j + 1].status == Status::Dry {
            j += 1;
        }
        let mut to = deps[j].t;
        if let Some(next) = deps.get(j + 1) {
            while to + 60 < next.t && is_dry(to + 60) {
                to += 60;
            }
        }
        out.push(Window { from, to });
        i = j + 1;
    }
    out
}

pub async fn plan(st: &AppState, to_work: bool, speed: u8, fresh: bool) -> Result<Plan> {
    let cfg = &st.cfg;
    let route = st.router.get(&st.http, &cfg.work, &cfg.home).await;
    let mut coords = route.coords.clone();
    if to_work {
        coords.reverse();
    }
    let (from, to) = if to_work { (cfg.home.clone(), cfg.work.clone()) } else { (cfg.work.clone(), cfg.home.clone()) };
    let path = Path::new(coords);
    let ride_sec = path.total / 1000.0 / speed.max(1) as f64 * 3600.0;
    let (start, mid, end) = (path.at(0.0), path.at(0.5), path.at(1.0));
    let max_age = if fresh { model::TTL_FRESH } else { model::TTL };
    let forecast = st.model.get(&st.http, &[start, mid, end].map(|p| (p.lat, p.lon)), max_age).await?;
    let [_, mid_loc, _] = &forecast.locs[..] else { return Err(Error::Upstream("open-meteo: forkert antal punkter".into())) };
    let snap = st.radar.snapshot();

    // Prøvepunkter ca. hvert 30. sekund langs ruten (højst 240) + gennemsnitlig kurs (til mod-/medvind)
    let k = ((ride_sec / 30.0).ceil() as usize).clamp(8, 240);
    let pts: Vec<(f64, PathPoint)> = (0..k).map(|j| (j as f64 + 0.5) / k as f64).map(|f| (f, path.at(f))).collect();
    let (cb, sb) = pts.iter().map(|(_, p)| p.bearing.to_radians().sin_cos()).fold((0.0, 0.0), |(c, s), (sin, cos)| (c + cos / k as f64, s + sin / k as f64));
    let ctx = Ctx { locs: &forecast.locs, radar: snap.home.as_deref().map(|r| r.nowcaster()), pts, ride_sec };

    let now = crate::now();
    let times = slots(now);
    let departures: Vec<Departure> = times
        .iter()
        .map(|&t| {
            let ride = ctx.ride(t);
            let wind = mid_loc.hourly(H::Wind, t);
            let from_dir = mid_loc.hourly(H::WindDir, t).to_radians();
            Departure {
                t,
                mm: r2(ride.mm),
                wet_min: r1(ride.wet_sec / 60.0),
                risk: (ride.risk * 100.0).round() as u8,
                status: ride.status(),
                radar_share: (ride.radar * 100.0).round() as u8,
                // vindens komposant imod kørselsretningen
                headwind: r1(wind * (from_dir.cos() * cb as f32 + from_dir.sin() * sb as f32)),
                wind: r1(wind),
                gust: r1(mid_loc.hourly(H::Gust, t)),
                temp: r1(mid_loc.hourly(H::Temp, t)),
                feels: r1(mid_loc.hourly(H::Feels, t)),
                profile: ride.profile,
            }
        })
        .collect();

    let windows = dry_windows(&departures, |t| ctx.is_dry(t));
    // Mindst regn vinder; ved næsten lige meget regn vinder den tidligste afgang.
    let score = |d: &Departure| d.mm + d.risk as f32 / 400.0;
    let best = departures.iter().fold(&departures[0], |a, b| if score(b) < score(a) - 0.005 { b } else { a }).t;
    let (sunrise, sunset) = mid_loc.daylight(now);

    Ok(Plan {
        generated_at: now,
        to_work,
        speed_kmh: speed,
        from,
        to,
        route: RouteInfo {
            coords: path.coords.iter().map(|c| c.map(|v| (v * 1e5).round() / 1e5)).collect(),
            distance_km: r2((path.total / 1000.0) as f32),
            ride_min: r1((ride_sec / 60.0) as f32),
            osm: route.osm,
        },
        now: mid_loc.now_info(r2(ctx.rain_at(0.0, &start, now).rate)),
        sunrise,
        sunset,
        start_tl: ctx.timeline(0.0, &start, &times),
        end_tl: ctx.timeline(1.0, &end, &times),
        departures,
        windows,
        best,
        radar_latest: snap.latest(),
        model_at: forecast.fetched,
        motion: snap.home.as_ref().map(|r| r.motion).unwrap_or_default(),
    })
}

/// Hvor længe en beregnet plan genbruges.
pub const CACHE_TTL: Duration = Duration::from_secs(30);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_start_now_then_follow_the_clock() {
        // 12:03:20 -> "nu" 12:03, derefter 12:05, 12:10, …
        let s = slots(12 * 3600 + 3 * 60 + 20);
        assert_eq!(&s[..3], &[12 * 3600 + 180, 12 * 3600 + 300, 12 * 3600 + 600]);
        assert_eq!(s.len(), 38);
        assert_eq!(s[37] - s[1], HORIZON_MIN * 60);
        // 12:04 -> næste klokkeslæt (12:05) er under 2 min væk og springes over
        assert_eq!(slots(12 * 3600 + 240)[1], 12 * 3600 + 600);
        // præcis på klokkeslættet
        assert_eq!(&slots(12 * 3600)[..2], &[12 * 3600, 12 * 3600 + 300]);
    }

    fn dep(t: i64, dry: bool) -> Departure {
        Departure { t, mm: 0.0, wet_min: 0.0, risk: 0, status: if dry { Status::Dry } else { Status::Wet }, radar_share: 0, headwind: 0.0, wind: 0.0, gust: 0.0, temp: 0.0, feels: 0.0, profile: vec![] }
    }

    #[test]
    fn windows_are_minute_precise() {
        // afgange hvert 5. min: tørt 0-5 min, vådt 10-15, tørt 20-25. Reelt tørt til og med minut 7 og igen fra minut 18.
        let deps: Vec<Departure> = [true, true, false, false, true, true].iter().enumerate().map(|(i, &d)| dep(i as i64 * 300, d)).collect();
        let w = dry_windows(&deps, |t| t <= 7 * 60 || t >= 18 * 60);
        assert_eq!(w, vec![Window { from: 0, to: 7 * 60 }, Window { from: 18 * 60, to: 25 * 60 }]);
        assert!(dry_windows(&deps[2..4], |_| true).is_empty());
    }
}
