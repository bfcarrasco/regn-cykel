//! Dansk tekst og talformatering: klokkeslæt, varigheder og formuleringen af rådene.
use js_sys::{Array, Date, Function, Object, Reflect};
use regn_core::advice::{Advice, Daylight, Gear, Verdict};
use regn_core::api::{Departure, Plan, Status, TimePoint};
use regn_core::nowcast::{Outlook, Shower, intensity_word, timing_slack};
use wasm_bindgen::JsValue;

pub fn now() -> f64 {
    Date::now() / 1000.0
}

fn intl(opts: &[(&str, &str)]) -> Function {
    let o = Object::new();
    for (k, v) in opts {
        let _ = Reflect::set(&o, &JsValue::from_str(k), &JsValue::from_str(v));
    }
    js_sys::Intl::DateTimeFormat::new(&Array::of1(&JsValue::from_str("da-DK")), &o).format()
}

thread_local! {
    static HM: Function = intl(&[("hour", "2-digit"), ("minute", "2-digit"), ("timeZone", "Europe/Copenhagen")]);
    static HOUR: Function = intl(&[("hour", "numeric"), ("hourCycle", "h23"), ("timeZone", "Europe/Copenhagen")]);
}

fn call(f: &Function, t: f64) -> String {
    f.call1(&JsValue::NULL, &Date::new(&JsValue::from_f64(t * 1000.0))).ok().and_then(|v| v.as_string()).unwrap_or_default()
}

/// "17.35" (dansk tid)
pub fn hm(t: i64) -> String {
    HM.with(|f| call(f, t as f64))
}

pub fn hour_now() -> u32 {
    HOUR.with(|f| call(f, now())).trim().parse().unwrap_or(12)
}

/// Dansk tal med højst én decimal ("2,5", "3").
pub fn n1(v: f32) -> String {
    let r = (v * 10.0).round() / 10.0;
    let s = if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}") };
    s.replace('.', ",")
}

pub fn mm_text(mm: f32) -> String {
    if mm < 0.05 { "0 mm".into() } else { format!("{} mm", n1(mm)) }
}

/// Som `mm_text`, men for noget der faktisk er regn: aldrig "0 mm".
pub fn mm_at_least(mm: f32) -> String {
    if mm < 0.05 { "under 0,1 mm".into() } else { mm_text(mm) }
}

pub fn compass(deg: f32) -> &'static str {
    const C: [&str; 8] = ["nord", "nordøst", "øst", "sydøst", "syd", "sydvest", "vest", "nordvest"];
    C[(deg.rem_euclid(360.0) / 45.0).round() as usize % 8]
}

/// Hele minutter fra nu til t (aldrig negativt).
pub fn mins_until(t: i64, now: f64) -> i64 {
    ((t as f64 - now) / 60.0).round().max(0.0) as i64
}

/// "45 min", "1 time", "1 t 20 min", "3 timer"
pub fn duration(min: i64) -> String {
    match (min / 60, min % 60) {
        (0, m) => format!("{m} min"),
        (1, 0) => "1 time".into(),
        (h, 0) => format!("{h} timer"),
        (h, m) => format!("{h} t {m} min"),
    }
}

/// "nu", "om 12 min", "8 min siden"
pub fn relative(t: f64, now: f64) -> String {
    let d = ((t - now) / 60.0).round() as i64;
    match d {
        -1..=1 => "nu".into(),
        d if d < 0 => format!("{} siden", duration(-d)),
        d => format!("om {}", duration(d)),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// Overskrift + forklaring øverst i panelet.
pub struct Headline {
    pub tone: Status,
    pub title: String,
    pub sub: String,
}

/// "til arbejde" / "hjem" — bruges i sætninger som "tørt hele vejen hjem".
pub fn toward(to_work: bool) -> &'static str {
    if to_work { "til arbejde" } else { "hjem" }
}

fn wet_word(mm: f32) -> &'static str {
    match mm {
        m if m < 0.1 => "tørt",
        m if m < 0.3 => "et par dråber",
        m if m < 1.0 => "let våd",
        m if m < 3.0 => "våd",
        _ => "gennemblødt",
    }
}

/// Kort beskrivelse af en afgang: mm hvis det regner, ellers risiko.
pub fn dep_text(d: &Departure) -> String {
    if d.mm >= 0.1 {
        format!("{} ({})", wet_word(d.mm), mm_text(d.mm))
    } else if d.risk >= 30 {
        format!("{} % risiko for regn", d.risk)
    } else {
        "tørt".into()
    }
}

/// Rådet for en cykeltur.
pub fn commute_headline(p: &Plan, a: &Advice, now: f64) -> Headline {
    let dest = toward(p.to_work);
    let dep = |t: i64| p.departures.iter().find(|d| d.t == t);
    let (title, sub) = match a.verdict {
        Verdict::GoAnytime => ("Kør bare".to_string(), format!("Tørt hele vejen {dest} – og det holder de næste 3 timer.")),
        Verdict::GoNow { latest } => {
            let left = mins_until(latest, now);
            let deadline = if left <= 1 { "nu".to_string() } else { format!("senest kl. {} (om {})", hm(latest), duration(left)) };
            ("Kør nu".to_string(), format!("Tørt {dest}, hvis du er afsted {deadline}."))
        }
        Verdict::Wait { from, to, open_end } => {
            let until = if open_end { " – og det holder".to_string() } else { format!(" frem til kl. {}", hm(to)) };
            let now_text = p.departures.first().map(dep_text).unwrap_or_default();
            (format!("Vent til {}", hm(from)), format!("Om {} er der tørt {dest}{until}. Kører du nu: {now_text}.", duration(mins_until(from, now))))
        }
        Verdict::Rainwear { best } => {
            let best_text = dep(best).map(dep_text).unwrap_or_default();
            ("Tag regntøj på".to_string(), format!("Ingen tørre huller {dest} de næste 3 timer. Mindst regn ved afgang kl. {}: {best_text}.", hm(best)))
        }
    };
    Headline { tone: a.tone, title, sub }
}

fn shower_length(s: &Shower) -> String {
    if s.open_end { "og den bliver hængende".into() } else { format!("varer ca. {}", duration(((s.to - s.from) / 60).max(1))) }
}

/// Svaret på "hvornår regner det over mig?".
pub fn here_headline(o: &Outlook, now: f64) -> Headline {
    match o {
        Outlook::Dry { until, maybe } => Headline {
            tone: Status::Dry,
            title: format!("Tørt de næste {}", duration((mins_until(*until, now) + 2) / 5 * 5)),
            sub: match maybe {
                Some(t) => format!("Ingen byger på vej mod dig – kun lidt risiko for et par dråber omkring kl. {}.", hm(*t)),
                None => "Ingen byger på vej mod dig.".into(),
            },
        },
        Outlook::Soon(s) => {
            let lead = mins_until(s.from, now);
            Headline {
                tone: if lead <= 15 { Status::Wet } else { Status::Light },
                title: format!("Regn om {}", duration(lead)),
                sub: format!("{} fra ca. kl. {} (± {} min) – {}.", capitalize(intensity_word(s.peak)), hm(s.from), timing_slack(lead as f32), shower_length(s)),
            }
        }
        Outlook::Now { shower, next } => {
            let end = if shower.open_end {
                format!("Det fortsætter mindst {} endnu.", duration(mins_until(shower.to, now)))
            } else {
                format!("Tørt igen ca. kl. {} (om {}).", hm(shower.to), duration(mins_until(shower.to, now)))
            };
            let then = next.map(|n| format!(" Ny byge ca. kl. {}.", hm(n.from))).unwrap_or_default();
            Headline { tone: Status::Wet, title: if shower.peak < 0.5 { "Det støvregner".into() } else { "Det regner".into() }, sub: format!("{} over dig lige nu. {end}{then}", capitalize(intensity_word(shower.peak))) }
        }
    }
}

/// Én linje om regnen et sted de næste timer.
pub fn summarize(tl: &[TimePoint]) -> String {
    let wet = |x: &TimePoint| x.rate >= 0.5 || x.prob >= 55;
    let (Some(first), Some(last)) = (tl.first(), tl.last()) else { return String::new() };
    if wet(first) {
        return match tl.iter().find(|x| !wet(x)) {
            Some(e) => format!("Regner nu · tørt ca. kl. {}", hm(e.t)),
            None => "Regn hele perioden".into(),
        };
    }
    let Some(i) = tl.iter().position(wet) else { return "Tørt hele perioden".into() };
    let end = tl[i..].iter().find(|x| !wet(x)).map_or(last.t + 300, |e| e.t);
    format!("Regn fra kl. {} · ca. {}", hm(tl[i].t), duration((end - tl[i].t) / 60))
}

/// ("Modvind" | "Medvind" | "Sidevind", styrke i m/s)
pub fn wind_parts(headwind: f32, wind: f32) -> (&'static str, f32) {
    if headwind > 0.7 {
        ("Modvind", headwind)
    } else if headwind < -0.7 {
        ("Medvind", -headwind)
    } else {
        ("Sidevind", wind)
    }
}

pub fn wind_text(headwind: f32, wind: f32) -> String {
    let (kind, ms) = wind_parts(headwind, wind);
    format!("{} m/s {}", n1(ms), kind.to_lowercase())
}

pub fn daylight_text(l: Daylight, sunset: i64) -> String {
    match l {
        Daylight::Dark => "Mørkt".into(),
        Daylight::Twilight => "Skumring".into(),
        Daylight::Light => format!("Lyst til {}", hm(sunset)),
    }
}

pub fn gear_text(g: Gear) -> &'static str {
    match g {
        Gear::Rainwear => "Regntøj",
        Gear::Lights => "Lygter",
        Gear::Gloves => "Handsker",
        Gear::Gusts => "Kraftige vindstød",
    }
}

/// Hvor kommer en afgangs tal fra?
pub fn source_text(radar_share: u8) -> &'static str {
    match radar_share {
        80.. => "Radar-prognose",
        20..80 => "Radar + DMI-model",
        _ => "DMI-model",
    }
}
