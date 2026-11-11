//! Indstillinger fra miljøvariabler (sættes i xCloud .env).
use regn_core::api::Place;

pub const USER_AGENT: &str = concat!("regn-cykel/", env!("CARGO_PKG_VERSION"), " (github.com/SolidDigitalDK/regn-cykel)");

/// Tilladte hastigheder (km/t).
pub const SPEED_RANGE: (f32, f32) = (8.0, 40.0);

pub struct Config {
    pub port: u16,
    pub speed_kmh: u8,
    pub work: Place,
    pub home: Place,
    /// Mellempunkter (lat, lon) som ruten skal igennem, fra arbejde mod hjem. ROUTE_VIA="lat,lon;lat,lon"
    pub via: Vec<(f64, f64)>,
}

fn env(key: &str) -> Option<String> {
    std::env::var(key).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// Tal fra miljøet inden for [min, max]; ellers standardværdien (med en advarsel i loggen).
fn env_num(key: &str, default: f64, min: f64, max: f64) -> f64 {
    let Some(raw) = env(key) else { return default };
    match raw.parse::<f64>() {
        Ok(v) if v.is_finite() && (min..=max).contains(&v) => v,
        _ => {
            eprintln!("[config] {key} er ugyldig – bruger {default}");
            default
        }
    }
}

fn env_via() -> Vec<(f64, f64)> {
    env("ROUTE_VIA")
        .unwrap_or_default()
        .split(';')
        .filter_map(|p| {
            let (a, b) = p.trim().split_once(',')?;
            let (lat, lon): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
            ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
        })
        .take(8)
        .collect()
}

fn place(prefix: &str, name: &str, lat: f64, lon: f64) -> Place {
    Place {
        name: env(&format!("{prefix}_NAME")).unwrap_or_else(|| name.to_string()).chars().take(40).collect(),
        lat: env_num(&format!("{prefix}_LAT"), lat, -90.0, 90.0),
        lon: env_num(&format!("{prefix}_LON"), lon, -180.0, 180.0),
    }
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            port: env_num("PORT", 3000.0, 1.0, 65535.0) as u16,
            speed_kmh: env_num("SPEED_KMH", 18.0, SPEED_RANGE.0 as f64, SPEED_RANGE.1 as f64) as u8,
            work: place("WORK", "Innovation Living", 56.486993, 10.055539),
            // Standard er Randers centrum. Den rigtige adresse sættes kun i .env på serveren.
            home: place("HOME", "Hjem", 56.4607, 10.0364),
            via: env_via(),
        }
    }

    /// Midtpunktet mellem hjem og arbejde: centrum for radarudsnittet.
    pub fn center(&self) -> (f64, f64) {
        ((self.work.lat + self.home.lat) / 2.0, (self.work.lon + self.home.lon) / 2.0)
    }
}
