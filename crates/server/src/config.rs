//! Indstillinger fra miljøvariabler (sættes i xCloud .env).
use regn_core::api::Place;

pub struct Config {
    pub port: u16,
    pub speed_kmh: u8,
    pub work: Place,
    pub home: Place,
    /// Mellempunkter (lat, lon) som ruten skal igennem, fra arbejde mod hjem. ROUTE_VIA="lat,lon;lat,lon"
    pub via: Vec<(f64, f64)>,
}

fn env_via() -> Vec<(f64, f64)> {
    std::env::var("ROUTE_VIA")
        .unwrap_or_default()
        .split(';')
        .filter_map(|p| {
            let (a, b) = p.trim().split_once(',')?;
            Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
        })
        .collect()
}

fn env_f(key: &str, d: f64) -> f64 {
    std::env::var(key).ok().and_then(|v| v.trim().parse().ok()).unwrap_or(d)
}
fn env_s(key: &str, d: &str) -> String {
    std::env::var(key).ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| d.to_string())
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            port: env_f("PORT", 3000.0) as u16,
            speed_kmh: env_f("SPEED_KMH", 18.0).clamp(8.0, 40.0) as u8,
            work: Place { name: env_s("WORK_NAME", "Innovation Living"), lat: env_f("WORK_LAT", 56.486993), lon: env_f("WORK_LON", 10.055539) },
            // Standard er Randers centrum. Den rigtige adresse sættes kun i .env på serveren.
            home: Place { name: env_s("HOME_NAME", "Hjem"), lat: env_f("HOME_LAT", 56.4607), lon: env_f("HOME_LON", 10.0364) },
            via: env_via(),
        }
    }
    pub fn center(&self) -> (f64, f64) {
        ((self.work.lat + self.home.lat) / 2.0, (self.work.lon + self.home.lon) / 2.0)
    }
}

pub const USER_AGENT: &str = concat!("regn-cykel/", env!("CARGO_PKG_VERSION"), " (github.com/SolidDigitalDK/regn-cykel)");
