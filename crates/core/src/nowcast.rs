//! Regn over ét punkt, minut for minut: radarens bevægelse de første ~2 timer,
//! glidende overgang til DMI's vejrmodel derefter. Ren logik uden I/O — bruges af
//! serveren (turplanen) og af browseren ("Her"-visningen).

use crate::api::TimePoint;
use crate::radar::{Nowcaster, Sample};

/// Vægt på radar vs. model som funktion af minutter efter seneste radarbillede.
pub fn radar_weight(lead_min: f32) -> f32 {
    ((120.0 - lead_min) / 80.0).clamp(0.0, 1.0)
}

/// Blandet bud på regnen et sted på et tidspunkt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rain {
    /// mm/t
    pub rate: f32,
    /// sandsynlighed 0..1
    pub prob: f32,
    /// radarens andel af buddet, 0..1
    pub radar: f32,
}

/// Bland radar-nowcast med modellens (mm/t, sandsynlighed 0..1). None hvis ingen af kilderne har data.
pub fn blend(radar: Option<Sample>, model: Option<(f32, f32)>) -> Option<Rain> {
    match (radar, model) {
        (Some(s), Some((m_rate, m_prob))) => {
            let w = radar_weight(s.lead);
            Some(Rain { rate: w * s.rate + (1.0 - w) * m_rate, prob: w * s.prob + (1.0 - w) * m_prob, radar: w })
        }
        (Some(s), None) => Some(Rain { rate: s.rate, prob: s.prob, radar: 1.0 }),
        (None, Some((rate, prob))) => Some(Rain { rate, prob, radar: 0.0 }),
        (None, None) => None,
    }
}

/// Modellens (mm/t, sandsynlighed 0..1) på tidspunkt t, lineært mellem tidspunkterne.
pub fn model_at(model: &[TimePoint], t: i64) -> Option<(f32, f32)> {
    let (first, last) = (model.first()?, model.last()?);
    if t < first.t - 600 || t > last.t {
        return None;
    }
    if model.len() == 1 {
        return Some((first.rate, first.prob as f32 / 100.0));
    }
    let i = model.partition_point(|p| p.t <= t).clamp(1, model.len() - 1);
    let (a, b) = (&model[i - 1], &model[i]);
    let k = ((t - a.t) as f32 / (b.t - a.t).max(1) as f32).clamp(0.0, 1.0);
    Some((a.rate + (b.rate - a.rate) * k, (a.prob as f32 + (b.prob as f32 - a.prob as f32) * k) / 100.0))
}

/// Ét minut i udsigten.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Minute {
    pub t: i64,
    pub rain: Rain,
}

/// Udsigt for (lat, lon) fra `from` og `minutes` minutter frem. Stopper hvor ingen kilde har data.
pub fn series(nc: Option<&Nowcaster>, model: &[TimePoint], lat: f64, lon: f64, from: i64, minutes: usize) -> Vec<Minute> {
    (0..=minutes as i64)
        .map(|m| from + m * 60)
        .map_while(|t| blend(nc.and_then(|n| n.sample(lat, lon, t)), model_at(model, t)).map(|rain| Minute { t, rain }))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wet {
    Dry,
    /// Risiko for dråber, men næppe rigtig regn.
    Maybe,
    Rain,
}

pub fn wetness(r: &Rain) -> Wet {
    if r.rate >= 0.3 || r.prob >= 0.55 {
        Wet::Rain
    } else if r.rate >= 0.1 || r.prob >= 0.25 {
        Wet::Maybe
    } else {
        Wet::Dry
    }
}

/// En sammenhængende regnperiode over punktet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shower {
    pub from: i64,
    /// Første tørre minut efter bygen (eller udsigtens slutning hvis `open_end`).
    pub to: i64,
    /// kraftigste intensitet, mm/t
    pub peak: f32,
    /// samlet nedbør, mm
    pub mm: f32,
    /// Bygen varer ud over udsigten.
    pub open_end: bool,
    /// Radarens gennemsnitlige andel (0..1) — høj = sikkert tidspunkt.
    pub radar: f32,
}

/// Pauser kortere end dette lukkes, så en byge ikke hakkes i småstykker.
const GAP_MIN: usize = 4;

/// Regnperioder i udsigten.
pub fn showers(s: &[Minute]) -> Vec<Shower> {
    let mut out: Vec<Shower> = Vec::new();
    let mut i = 0;
    while i < s.len() {
        if wetness(&s[i].rain) != Wet::Rain {
            i += 1;
            continue;
        }
        // udvid til første hul på mindst GAP_MIN tørre minutter
        let mut end = i + 1;
        let mut j = i + 1;
        while j < s.len() && j < end + GAP_MIN {
            if wetness(&s[j].rain) == Wet::Rain {
                end = j + 1;
            }
            j += 1;
        }
        let part = &s[i..end];
        out.push(Shower {
            from: s[i].t,
            to: s.get(end).map_or(s[end - 1].t + 60, |m| m.t),
            peak: part.iter().map(|m| m.rain.rate).fold(0.0, f32::max),
            mm: part.iter().map(|m| m.rain.rate / 60.0).sum(),
            open_end: end >= s.len(),
            radar: part.iter().map(|m| m.rain.radar).sum::<f32>() / part.len() as f32,
        });
        i = end;
    }
    out
}

/// Det korte svar på "hvornår regner det over mig?".
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Outlook {
    /// Ingen regn i udsigten. `maybe` = tidspunkt med lidt risiko for dråber.
    Dry { until: i64, maybe: Option<i64> },
    /// Tørt nu, men en byge er på vej.
    Soon(Shower),
    /// Det regner nu. `next` = næste byge efter denne.
    Now { shower: Shower, next: Option<Shower> },
}

pub fn outlook(s: &[Minute]) -> Option<Outlook> {
    let (first, last) = (s.first()?, s.last()?);
    let sh = showers(s);
    Some(match sh.first() {
        // "nu" = bygen er her inden for 2 minutter
        Some(a) if a.from <= first.t + 120 => Outlook::Now { shower: *a, next: sh.get(1).copied() },
        Some(a) => Outlook::Soon(*a),
        None => Outlook::Dry { until: last.t, maybe: s.iter().find(|m| wetness(&m.rain) == Wet::Maybe).map(|m| m.t) },
    })
}

/// Usikkerhed (± minutter) på et tidspunkt `lead_min` minutter ude i fremtiden.
pub fn timing_slack(lead_min: f32) -> i64 {
    (lead_min * 0.15).round().max(1.0) as i64
}

/// Dansk betegnelse for en intensitet (mm/t).
pub fn intensity_word(rate: f32) -> &'static str {
    match rate {
        r if r < 0.5 => "støvregn",
        r if r < 2.0 => "let regn",
        r if r < 6.0 => "regn",
        r if r < 15.0 => "kraftig regn",
        _ => "skybrud",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dry_then_rain(start: usize, len: usize, total: usize) -> Vec<Minute> {
        (0..total)
            .map(|m| {
                let wet = m >= start && m < start + len;
                Minute { t: m as i64 * 60, rain: Rain { rate: if wet { 1.2 } else { 0.0 }, prob: if wet { 0.9 } else { 0.0 }, radar: 1.0 } }
            })
            .collect()
    }

    #[test]
    fn weights() {
        assert_eq!(radar_weight(0.0), 1.0);
        assert_eq!(radar_weight(40.0), 1.0);
        assert!((radar_weight(80.0) - 0.5).abs() < 1e-6);
        assert_eq!(radar_weight(130.0), 0.0);
        let b = blend(Some(Sample { rate: 2.0, prob: 1.0, lead: 80.0 }), Some((0.0, 0.0))).unwrap();
        assert!((b.rate - 1.0).abs() < 1e-6 && (b.radar - 0.5).abs() < 1e-6);
        assert!(blend(None, None).is_none());
    }

    #[test]
    fn model_interpolates() {
        let m = [TimePoint { t: 0, rate: 0.0, prob: 0 }, TimePoint { t: 300, rate: 2.0, prob: 100 }];
        assert_eq!(model_at(&m, 150), Some((1.0, 0.5)));
        assert_eq!(model_at(&m, 300), Some((2.0, 1.0)));
        assert_eq!(model_at(&m, 301), None);
        assert_eq!(model_at(&[], 0), None);
    }

    #[test]
    fn shower_soon() {
        let s = dry_then_rain(12, 20, 90);
        let Some(Outlook::Soon(sh)) = outlook(&s) else { panic!("forventede byge på vej") };
        assert_eq!((sh.from, sh.to, sh.open_end), (12 * 60, 32 * 60, false));
        assert!((sh.mm - 0.4).abs() < 1e-3 && (sh.peak - 1.2).abs() < 1e-6);
    }

    #[test]
    fn raining_now_and_gaps() {
        // regn 0-10, pause på 2 min (lukkes), regn 12-20, tørt, ny byge fra 60 til udsigtens slutning
        let mut s = dry_then_rain(0, 10, 90);
        for m in s.iter_mut().filter(|m| (12 * 60..20 * 60).contains(&m.t) || m.t >= 60 * 60) {
            m.rain = Rain { rate: 0.8, prob: 0.8, radar: 0.5 };
        }
        let Some(Outlook::Now { shower, next }) = outlook(&s) else { panic!("forventede regn nu") };
        assert_eq!((shower.from, shower.to), (0, 20 * 60));
        let next = next.unwrap();
        assert!(next.open_end && next.from == 60 * 60);
    }

    #[test]
    fn dry_outlook() {
        let mut s = dry_then_rain(0, 0, 60);
        assert_eq!(outlook(&s), Some(Outlook::Dry { until: 59 * 60, maybe: None }));
        s[30].rain.prob = 0.3;
        assert_eq!(outlook(&s), Some(Outlook::Dry { until: 59 * 60, maybe: Some(30 * 60) }));
        assert_eq!(outlook(&[]), None);
    }
}
