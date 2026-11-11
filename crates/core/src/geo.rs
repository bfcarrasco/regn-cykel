//! Afstande, ruter og DMI's stereografiske radarprojektion.

const D2R: f64 = std::f64::consts::PI / 180.0;
const EARTH_R: f64 = 6_371_000.0;
pub type LatLon = [f64; 2];

/// Afstand i meter.
pub fn haversine(a: LatLon, b: LatLon) -> f64 {
    let d_lat = (b[0] - a[0]) * D2R;
    let d_lon = (b[1] - a[1]) * D2R;
    let s = (d_lat / 2.0).sin().powi(2) + (a[0] * D2R).cos() * (b[0] * D2R).cos() * (d_lon / 2.0).sin().powi(2);
    2.0 * EARTH_R * s.sqrt().asin()
}

/// Kurs fra a til b i grader (0 = nord).
pub fn bearing(a: LatLon, b: LatLon) -> f64 {
    let y = ((b[1] - a[1]) * D2R).sin() * (b[0] * D2R).cos();
    let x = (a[0] * D2R).cos() * (b[0] * D2R).sin() - (a[0] * D2R).sin() * (b[0] * D2R).cos() * ((b[1] - a[1]) * D2R).cos();
    (y.atan2(x) / D2R + 360.0) % 360.0
}

/// Punktet `dist` meter fra `from` i retning `bearing_deg` (0 = nord). Sfærisk — rigeligt præcist til kortvisning.
pub fn destination(from: LatLon, bearing_deg: f64, dist: f64) -> LatLon {
    let d = dist / EARTH_R;
    let b = bearing_deg * D2R;
    let (lat1, lon1) = (from[0] * D2R, from[1] * D2R);
    let lat2 = (lat1.sin() * d.cos() + lat1.cos() * d.sin() * b.cos()).asin();
    let lon2 = lon1 + (b.sin() * d.sin() * lat1.cos()).atan2(d.cos() - lat1.sin() * lat2.sin());
    [lat2 / D2R, lon2 / D2R]
}

#[derive(Clone, Copy, Debug)]
pub struct PathPoint {
    pub lat: f64,
    pub lon: f64,
    pub bearing: f64,
}

/// Polyline med kumulativ afstand, så man kan slå en position op ud fra andel af turen.
#[derive(Clone, Debug, PartialEq)]
pub struct Path {
    pub coords: Vec<LatLon>,
    cum: Vec<f64>,
    pub total: f64,
}

impl Path {
    pub fn new(coords: Vec<LatLon>) -> Self {
        let mut cum = Vec::with_capacity(coords.len());
        cum.push(0.0);
        for w in coords.windows(2) {
            let last = *cum.last().unwrap();
            cum.push(last + haversine(w[0], w[1]));
        }
        let total = cum.last().copied().unwrap_or(0.0).max(1.0);
        Self { coords, cum, total }
    }

    fn seg(&self, d: f64) -> usize {
        // første indeks i >= 1 med cum[i] >= d
        let i = self.cum.partition_point(|&c| c < d);
        i.clamp(1, self.coords.len().saturating_sub(1).max(1))
    }

    pub fn at(&self, frac: f64) -> PathPoint {
        if self.coords.len() < 2 {
            let p = self.coords.first().copied().unwrap_or([0.0, 0.0]);
            return PathPoint { lat: p[0], lon: p[1], bearing: 0.0 };
        }
        let d = frac.clamp(0.0, 1.0) * self.total;
        let i = self.seg(d);
        let seg = (self.cum[i] - self.cum[i - 1]).max(1e-9);
        let k = ((d - self.cum[i - 1]) / seg).clamp(0.0, 1.0);
        let (a, b) = (self.coords[i - 1], self.coords[i]);
        PathPoint { lat: a[0] + (b[0] - a[0]) * k, lon: a[1] + (b[1] - a[1]) * k, bearing: bearing(a, b) }
    }

    /// Delstykke af ruten mellem to andele (til farvede segmenter på kortet).
    pub fn slice(&self, f0: f64, f1: f64) -> Vec<LatLon> {
        let (d0, d1) = (f0 * self.total, f1 * self.total);
        let a = self.at(f0);
        let b = self.at(f1);
        let mut out = vec![[a.lat, a.lon]];
        for (i, &c) in self.cum.iter().enumerate() {
            if c > d0 && c < d1 {
                out.push(self.coords[i]);
            }
        }
        out.push([b.lat, b.lon]);
        out
    }
}

// ---------- DMI composite: +proj=stere +ellps=WGS84 +lat_0=56 +lon_0=10.5666, 500 m, UL-pixelcenter (60N, 3E) ----------
// Skrå ellipsoidisk stereografisk (Snyder 1987, s. 160). Verificeret mod alle fire hjørner i DMI's filer.
const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
pub const GRID_NX: usize = 1984;
pub const GRID_NY: usize = 1728;
pub const GRID_RES: f64 = 500.0;

struct Stereo {
    e: f64,
    lon0: f64,
    sin_chi1: f64,
    cos_chi1: f64,
    k: f64,
    x0: f64,
    y0: f64,
}

fn chi_of(p: f64, e: f64) -> f64 {
    2.0 * ((std::f64::consts::FRAC_PI_4 + p / 2.0).tan() * ((1.0 - e * p.sin()) / (1.0 + e * p.sin())).powf(e / 2.0)).atan() - std::f64::consts::FRAC_PI_2
}

static STEREO: std::sync::LazyLock<Stereo> = std::sync::LazyLock::new(|| {
    let e = (2.0 * F - F * F).sqrt();
    let lat0 = 56.0 * D2R;
    let chi1 = chi_of(lat0, e);
    let m1 = lat0.cos() / (1.0 - e * e * lat0.sin().powi(2)).sqrt();
    let mut s = Stereo { e, lon0: 10.5666 * D2R, sin_chi1: chi1.sin(), cos_chi1: chi1.cos(), k: 2.0 * A * m1, x0: 0.0, y0: 0.0 };
    let (x0, y0) = s.fwd(60.0, 3.0);
    s.x0 = x0;
    s.y0 = y0;
    s
});

impl Stereo {
    fn fwd(&self, lat: f64, lon: f64) -> (f64, f64) {
        let chi = chi_of(lat * D2R, self.e);
        let l = lon * D2R - self.lon0;
        let (sc, cc) = chi.sin_cos();
        let kk = self.k / (self.cos_chi1 * (1.0 + self.sin_chi1 * sc + self.cos_chi1 * cc * l.cos()));
        (kk * cc * l.sin(), kk * (self.cos_chi1 * sc - self.sin_chi1 * cc * l.cos()))
    }
}

/// lat/lon -> (kolonne, række) i DMI's fulde composite-grid.
pub fn to_grid(lat: f64, lon: f64) -> (f64, f64) {
    let s = &*STEREO;
    let (x, y) = s.fwd(lat, lon);
    ((x - s.x0) / GRID_RES, (s.y0 - y) / GRID_RES)
}

/// Ligger punktet inden for DMI's radar-composite?
pub fn in_grid(lat: f64, lon: f64) -> bool {
    let (c, r) = to_grid(lat, lon);
    c >= 0.0 && r >= 0.0 && c <= (GRID_NX - 1) as f64 && r <= (GRID_NY - 1) as f64
}

pub fn merc_y(lat: f64) -> f64 {
    (std::f64::consts::FRAC_PI_4 + lat * D2R / 2.0).tan().ln()
}
pub fn inv_merc_y(y: f64) -> f64 {
    (2.0 * y.exp().atan() - std::f64::consts::FRAC_PI_2) / D2R
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn corners_match_dmi_file() {
        let close = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3;
        assert!(close(to_grid(60.0, 3.0), (0.0, 0.0)));
        assert!(close(to_grid(59.827708427801085, 20.735140174892805), (1983.0, 0.0)));
        assert!(close(to_grid(52.29427206432812, 4.379082700525593), (0.0, 1727.0)));
        assert!(close(to_grid(52.15916120505919, 18.893280870398133), (1983.0, 1727.0)));
    }

    #[test]
    fn destination_roundtrip() {
        let a = [56.46, 10.04];
        let b = destination(a, 250.0, 30_000.0);
        assert!((haversine(a, b) - 30_000.0).abs() < 1.0);
        assert!((bearing(a, b) - 250.0).abs() < 0.01);
    }

    #[test]
    fn path_lookup() {
        let p = Path::new(vec![[56.0, 10.0], [56.0, 10.1], [56.1, 10.1]]);
        let mid = p.at(0.5);
        assert!(mid.lat >= 56.0 && mid.lat <= 56.1 && (mid.lon - 10.1).abs() < 1e-9);
        assert_eq!(p.slice(0.0, 1.0).len(), 3);
        assert!(in_grid(56.46, 10.04) && !in_grid(40.0, 10.0));
    }
}
