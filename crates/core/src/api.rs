//! API-typer delt mellem server og browser. Sendes som bitcode (kompakt binært format);
//! serveren kan også levere JSON (feature "serde") til fejlsøgning.

use bitcode::{Decode, Encode};

/// Sti-præfiks for API'et. Versionen hæves når et binært format ændres, så en gammel
/// klient (fx en åben PWA) får 410 og genindlæser sig selv i stedet for at vise forældede data.
pub const API: &str = "/api/v4";

#[derive(Encode, Decode, Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Motion {
    /// crop-px pr. minut (øst +)
    pub vx: f32,
    /// crop-px pr. minut (syd +)
    pub vy: f32,
    pub kmh: f32,
    /// retning bygerne kommer FRA (grader)
    pub from_deg: f32,
    pub ok: bool,
    pub pairs: u8,
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Place {
    pub name: String,
    pub lat: f64,
    pub lon: f64,
}

#[derive(Encode, Decode, Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub enum Status {
    Dry,
    Light,
    Wet,
}

impl Status {
    /// Klassificér en tur ud fra regnmængde (mm) og risiko (0..1).
    pub fn of(mm: f32, risk: f32) -> Self {
        if mm < 0.1 && risk < 0.3 {
            Status::Dry
        } else if mm >= 0.5 {
            Status::Wet
        } else {
            Status::Light
        }
    }
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Departure {
    pub t: i64,
    pub mm: f32,
    pub wet_min: f32,
    pub risk: u8,
    pub status: Status,
    pub radar_share: u8,
    /// + = modvind (m/s)
    pub headwind: f32,
    pub wind: f32,
    pub gust: f32,
    pub temp: f32,
    pub feels: f32,
    /// regn (mm/t) langs ruten, fra start til slut
    pub profile: Vec<f32>,
}

/// Tørt afgangsvindue. Grænserne er fundet med minutpræcision.
#[derive(Encode, Decode, Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Window {
    pub from: i64,
    pub to: i64,
}

#[derive(Encode, Decode, Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct TimePoint {
    pub t: i64,
    /// mm/t
    pub rate: f32,
    /// 0..100
    pub prob: u8,
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct RouteInfo {
    pub coords: Vec<[f64; 2]>,
    pub distance_km: f32,
    pub ride_min: f32,
    pub osm: bool,
}

#[derive(Encode, Decode, Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct NowInfo {
    pub rain_rate: f32,
    pub temp: f32,
    pub feels: f32,
    pub wind: f32,
    pub gust: f32,
    pub wind_dir: f32,
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Plan {
    pub generated_at: i64,
    pub to_work: bool,
    pub speed_kmh: u8,
    pub from: Place,
    pub to: Place,
    pub route: RouteInfo,
    pub now: NowInfo,
    pub sunrise: i64,
    pub sunset: i64,
    /// Første afgang er "nu" (helt minut); resten ligger på 5-minutters klokkeslæt.
    pub departures: Vec<Departure>,
    pub windows: Vec<Window>,
    pub best: i64,
    pub start_tl: Vec<TimePoint>,
    pub end_tl: Vec<TimePoint>,
    pub radar_latest: Option<i64>,
    /// Hvornår DMI-modellen sidst blev hentet.
    pub model_at: i64,
    pub motion: Motion,
}

/// Model-udsigt for ét punkt ("Her"-visningen). Radar-nowcasten for punktet beregnes i
/// browseren ud fra radarpakken, så den præcise position aldrig behøver forlade enheden.
#[derive(Encode, Decode, Clone, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
pub struct Local {
    pub generated_at: i64,
    /// Det afrundede punkt modellen gælder for.
    pub lat: f64,
    pub lon: f64,
    pub now: NowInfo,
    pub sunrise: i64,
    pub sunset: i64,
    /// DMI HARMONIE hvert 5. minut de næste 3 timer.
    pub model: Vec<TimePoint>,
}

/// Radardata til browseren: crop af de seneste billeder (støj fjernet, afrundet til farvetrin).
#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct RadarFrame {
    pub t: i64,
    pub scan: u8,
    pub data: Vec<u8>,
}

#[derive(Encode, Decode, Clone, Debug, PartialEq)]
pub struct RadarPack {
    pub c0: i32,
    pub r0: i32,
    pub motion: Motion,
    pub frames: Vec<RadarFrame>,
}
