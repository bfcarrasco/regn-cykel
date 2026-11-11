//! Anbefalingen for en tur: hvad skal der stå øverst, hvilken afgang foreslås,
//! og hvad skal man huske. Ren logik — teksterne formuleres i frontenden.

use crate::api::{Departure, Plan, Status};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Verdict {
    /// Tørt nu og så langt udsigten rækker.
    GoAnytime,
    /// Tørt nu, men kun hvis du er afsted senest `latest`.
    GoNow { latest: i64 },
    /// Vådt nu; næste tørre vindue. `open_end` = vinduet varer udsigten ud.
    Wait { from: i64, to: i64, open_end: bool },
    /// Ingen tørre vinduer i udsigten; `best` er den mindst våde afgang.
    Rainwear { best: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Advice {
    pub verdict: Verdict,
    /// Farvetone for anbefalingen.
    pub tone: Status,
    /// Foreslået afgang (altid et tidspunkt fra `Plan::departures`).
    pub rec: i64,
}

pub fn advise(p: &Plan) -> Option<Advice> {
    let (first, last) = (p.departures.first()?, p.departures.last()?);
    if first.status == Status::Dry
        && let Some(w) = p.windows.first().filter(|w| w.from <= first.t)
    {
        let verdict = if w.to >= last.t { Verdict::GoAnytime } else { Verdict::GoNow { latest: w.to } };
        return Some(Advice { verdict, tone: Status::Dry, rec: first.t });
    }
    if let Some(w) = p.windows.first() {
        let rec = p.departures.iter().map(|d| d.t).find(|&t| t >= w.from).unwrap_or(last.t);
        return Some(Advice { verdict: Verdict::Wait { from: w.from, to: w.to, open_end: w.to >= last.t }, tone: Status::Light, rec });
    }
    let best = p.departures.iter().find(|d| d.t == p.best).unwrap_or(first);
    Some(Advice { verdict: Verdict::Rainwear { best: best.t }, tone: if best.status == Status::Wet { Status::Wet } else { Status::Light }, rec: best.t })
}

/// Lysforhold for en tur der slutter på tidspunkt `arrive`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Daylight {
    Light,
    /// Mindre end en halv time til solnedgang (eller efter solopgang).
    Twilight,
    Dark,
}

/// `sunrise`/`sunset` er dagslysperioden omkring "nu" (se `Plan`).
pub fn daylight(depart: i64, arrive: i64, sunrise: i64, sunset: i64) -> Daylight {
    const TWILIGHT: i64 = 30 * 60;
    if depart < sunrise || arrive > sunset {
        Daylight::Dark
    } else if depart < sunrise + TWILIGHT || arrive > sunset - TWILIGHT {
        Daylight::Twilight
    } else {
        Daylight::Light
    }
}

/// Ting der er værd at huske på turen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gear {
    Rainwear,
    Lights,
    Gloves,
    /// Kraftige vindstød.
    Gusts,
}

pub fn gear(d: &Departure, light: Daylight) -> Vec<Gear> {
    let mut out = Vec::new();
    if d.mm >= 0.3 || d.risk >= 50 {
        out.push(Gear::Rainwear);
    }
    if light != Daylight::Light {
        out.push(Gear::Lights);
    }
    if d.feels <= 5.0 {
        out.push(Gear::Gloves);
    }
    if d.gust >= 15.0 {
        out.push(Gear::Gusts);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::*;

    fn dep(t: i64, mm: f32) -> Departure {
        Departure { t, mm, wet_min: 0.0, risk: 0, status: Status::of(mm, 0.0), radar_share: 100, headwind: 0.0, wind: 3.0, gust: 6.0, temp: 10.0, feels: 8.0, profile: vec![] }
    }

    fn plan(mm: &[f32], windows: Vec<Window>) -> Plan {
        let departures: Vec<Departure> = mm.iter().enumerate().map(|(i, &m)| dep(i as i64 * 300, m)).collect();
        let best = departures.iter().min_by(|a, b| a.mm.total_cmp(&b.mm)).map_or(0, |d| d.t);
        let place = Place { name: "x".into(), lat: 0.0, lon: 0.0 };
        Plan {
            generated_at: 0,
            to_work: false,
            speed_kmh: 18,
            from: place.clone(),
            to: place,
            route: RouteInfo { coords: vec![], distance_km: 3.0, ride_min: 10.0, osm: true },
            now: NowInfo::default(),
            sunrise: 0,
            sunset: 0,
            departures,
            windows,
            best,
            start_tl: vec![],
            end_tl: vec![],
            radar_latest: None,
            model_at: 0,
            motion: Motion::default(),
        }
    }

    #[test]
    fn verdicts() {
        let all_dry = plan(&[0.0, 0.0, 0.0], vec![Window { from: 0, to: 600 }]);
        assert_eq!(advise(&all_dry).unwrap().verdict, Verdict::GoAnytime);

        let closing = plan(&[0.0, 0.0, 1.0], vec![Window { from: 0, to: 420 }]);
        assert_eq!(advise(&closing).unwrap(), Advice { verdict: Verdict::GoNow { latest: 420 }, tone: Status::Dry, rec: 0 });

        let wait = plan(&[1.0, 0.0, 0.0], vec![Window { from: 180, to: 600 }]);
        assert_eq!(advise(&wait).unwrap(), Advice { verdict: Verdict::Wait { from: 180, to: 600, open_end: true }, tone: Status::Light, rec: 300 });

        let soaked = plan(&[2.0, 0.8, 3.0], vec![]);
        assert_eq!(advise(&soaked).unwrap(), Advice { verdict: Verdict::Rainwear { best: 300 }, tone: Status::Wet, rec: 300 });

        assert!(advise(&plan(&[], vec![])).is_none());
    }

    #[test]
    fn light_and_gear() {
        let (rise, set) = (8 * 3600, 16 * 3600);
        assert_eq!(daylight(12 * 3600, 12 * 3600 + 600, rise, set), Daylight::Light);
        assert_eq!(daylight(15 * 3600 + 2400, 15 * 3600 + 3000, rise, set), Daylight::Twilight);
        assert_eq!(daylight(16 * 3600, 16 * 3600 + 600, rise, set), Daylight::Dark);
        assert_eq!(daylight(7 * 3600, 7 * 3600 + 600, rise, set), Daylight::Dark);

        let mut d = dep(0, 0.6);
        d.feels = 2.0;
        d.gust = 17.0;
        assert_eq!(gear(&d, Daylight::Dark), vec![Gear::Rainwear, Gear::Lights, Gear::Gloves, Gear::Gusts]);
        assert!(gear(&dep(0, 0.0), Daylight::Light).is_empty());
    }
}
