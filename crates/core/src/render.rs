//! Tegning af radaren som kortlag: et vilkårligt kortudsnit (Web Mercator) males i RGBA
//! med bilineær interpolation og en glidende farveskala, så laget er skarpt ved alle zoomniveauer
//! og bygerne flytter sig flydende mellem radarbillederne.

use crate::geo::{inv_merc_y, merc_y, to_grid};
use crate::radar::{N, NODATA, RATE, Summed};
use std::sync::LazyLock;

/// Antal trin i farveskalaen.
pub const LEVELS: usize = 256;
/// Farve for områder uden radardækning.
pub const NO_COVERAGE: [u8; 4] = [120, 130, 150, 40];

/// Farveskalaens ender (mm/t). Under `RATE_MIN` er laget helt gennemsigtigt.
const RATE_MIN: f32 = 0.08;
const RATE_MAX: f32 = 64.0;

/// Farvestop: (mm/t, [r, g, b, alfa]). Lyseblå støvregn -> blå -> gul -> rød -> magenta skybrud.
pub const STOPS: [(f32, [u8; 4]); 10] = [
    (RATE_MIN, [165, 216, 255, 0]),
    (0.15, [165, 216, 255, 100]),
    (0.5, [116, 192, 252, 155]),
    (1.0, [56, 152, 236, 185]),
    (2.0, [30, 100, 220, 205]),
    (4.0, [250, 204, 21, 218]),
    (8.0, [249, 115, 22, 228]),
    (16.0, [220, 38, 38, 238]),
    (32.0, [192, 38, 211, 246]),
    (RATE_MAX, [240, 171, 252, 250]),
];

/// Regnintensitet -> trin på farveskalaen (0..=255, logaritmisk).
#[inline]
pub fn level(rate: f32) -> f32 {
    if rate <= RATE_MIN {
        return 0.0;
    }
    ((rate / RATE_MIN).log2() / (RATE_MAX / RATE_MIN).log2() * (LEVELS - 1) as f32).min((LEVELS - 1) as f32)
}

/// Farve (RGBA) for en regnintensitet, interpoleret mellem farvestoppene.
pub fn color(rate: f32) -> [u8; 4] {
    let r = rate.clamp(RATE_MIN, RATE_MAX);
    let i = STOPS.iter().rposition(|s| s.0 <= r).unwrap_or(0).min(STOPS.len() - 2);
    let ((r0, a), (r1, b)) = (STOPS[i], STOPS[i + 1]);
    let k = ((r / r0).log2() / (r1 / r0).log2()).clamp(0.0, 1.0);
    std::array::from_fn(|c| (a[c] as f32 + (b[c] as f32 - a[c] as f32) * k).round() as u8)
}

/// Farveskalaen som opslagstabel.
pub static RAMP: LazyLock<[[u8; 4]; LEVELS]> = LazyLock::new(|| {
    let span = (RATE_MAX / RATE_MIN).log2();
    std::array::from_fn(|i| color(RATE_MIN * 2f32.powf(i as f32 / (LEVELS - 1) as f32 * span)))
});

/// Rå radarbyte -> trin på farveskalaen (-1 = ingen data).
static RAW_LEVEL: LazyLock<[f32; 256]> = LazyLock::new(|| std::array::from_fn(|raw| if raw == NODATA as usize { -1.0 } else { level(RATE[raw]) }));

/// Et radarbillede omsat til farvetrin pr. radarpixel (-1 = ingen data).
pub struct Field {
    lvl: Vec<f32>,
}

impl Default for Field {
    fn default() -> Self {
        Self { lvl: vec![-1.0; N * N] }
    }
}

impl Field {
    /// Et observeret billede.
    pub fn set_observed(&mut self, raw: &[u8]) {
        let lut = &*RAW_LEVEL;
        for (out, &v) in self.lvl.iter_mut().zip(raw) {
            *out = lut[v as usize];
        }
    }

    /// Prognose: seneste billede udglattet over ± `half` pixels (usikkerheden vokser med tiden).
    pub fn set_forecast(&mut self, s: &Summed, half: usize) {
        for y in 0..N {
            for x in 0..N {
                self.lvl[y * N + x] = s.mean_int(x, y, half).map_or(-1.0, level);
            }
        }
    }

    /// Bilineært opslag i radarpixel-koordinater. Negativ = ingen data / uden for billedet.
    #[inline(always)]
    fn sample(&self, c: f32, r: f32) -> f32 {
        const MAX: f32 = (N - 1) as f32;
        // Skrevet så NaN også falder udenfor.
        if !(c >= 0.0 && r >= 0.0 && c < MAX && r < MAX) {
            return -1.0;
        }
        let (ci, ri) = (c as usize, r as usize);
        let (tx, ty) = (c - ci as f32, r - ri as f32);
        let i = ri * N + ci;
        let (a, b, d, e) = (self.lvl[i], self.lvl[i + 1], self.lvl[i + N], self.lvl[i + N + 1]);
        if a < 0.0 || b < 0.0 || d < 0.0 || e < 0.0 {
            return -1.0;
        }
        let top = a + (b - a) * tx;
        top + (d + (e - d) * tx - top) * ty
    }
}

/// Kortudsnit: for hver pixel i lærredet, hvor i radar-croppet den ligger.
pub struct View {
    pub width: usize,
    pub height: usize,
    map_c: Vec<f32>,
    map_r: Vec<f32>,
}

impl View {
    /// `bounds` = [[syd, vest], [nord, øst]]; (c0, r0) = radar-croppets hjørne i DMI's grid.
    /// Projektionen beregnes på et groft gitter og interpoleres (den er næsten lineær over få km).
    pub fn new(bounds: [[f64; 2]; 2], width: usize, height: usize, c0: i32, r0: i32) -> Self {
        const STEP: usize = 16;
        let (width, height) = (width.max(1), height.max(1));
        let [[south, west], [north, east]] = bounds;
        let (yn, ys) = (merc_y(north), merc_y(south));
        let (gw, gh) = (width.div_ceil(STEP) + 1, height.div_ceil(STEP) + 1);
        let mut gc = vec![0f32; gw * gh];
        let mut gr = vec![0f32; gw * gh];
        for j in 0..gh {
            let lat = inv_merc_y(yn - (j * STEP) as f64 / height as f64 * (yn - ys));
            for i in 0..gw {
                let lon = west + (i * STEP) as f64 / width as f64 * (east - west);
                let (c, r) = to_grid(lat, lon);
                gc[j * gw + i] = (c - c0 as f64) as f32;
                gr[j * gw + i] = (r - r0 as f64) as f32;
            }
        }
        let mut map_c = vec![0f32; width * height];
        let mut map_r = vec![0f32; width * height];
        for y in 0..height {
            let fy = (y as f32 + 0.5) / STEP as f32;
            let (j, ty) = (fy as usize, fy.fract());
            for x in 0..width {
                let fx = (x as f32 + 0.5) / STEP as f32;
                let (i, tx) = (fx as usize, fx.fract());
                let k = j * gw + i;
                let lerp = |g: &[f32]| {
                    let top = g[k] + (g[k + 1] - g[k]) * tx;
                    top + (g[k + gw] + (g[k + gw + 1] - g[k + gw]) * tx - top) * ty
                };
                map_c[y * width + x] = lerp(&gc);
                map_r[y * width + x] = lerp(&gr);
            }
        }
        Self { width, height, map_c, map_r }
    }

    /// Mal feltet, flyttet (dx, dy) radarpixels langs bevægelsen. `out` er RGBA, width * height * 4.
    pub fn render(&self, field: &Field, dx: f32, dy: f32, out: &mut [u8]) {
        let ramp = &*RAMP;
        for ((px, &c), &r) in out.as_chunks_mut::<4>().0.iter_mut().zip(&self.map_c).zip(&self.map_r) {
            let v = field.sample(c - dx, r - dy);
            *px = if v < 0.0 { NO_COVERAGE } else { ramp[(v as usize).min(LEVELS - 1)] };
        }
    }
}

/// CSS-farve for en regnintensitet (uigennemsigtig), fx til tidslinjer.
pub fn css_color(rate: f32) -> String {
    let [r, g, b, _] = color(rate.max(0.15));
    format!("rgb({r} {g} {b})")
}

/// CSS-gradient der matcher kortets farveskala (til signaturforklaringen).
pub fn css_gradient() -> String {
    let stops: Vec<String> = STOPS[1..STOPS.len() - 1]
        .iter()
        .enumerate()
        .map(|(i, (_, [r, g, b, _]))| format!("rgb({r} {g} {b}) {:.0}%", i as f32 / (STOPS.len() - 3) as f32 * 100.0))
        .collect();
    format!("linear-gradient(90deg, {})", stops.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::radar::crop_origin;

    #[test]
    fn ramp_is_monotone_and_hits_stops() {
        assert_eq!(level(0.0), 0.0);
        assert_eq!(level(1000.0), 255.0);
        assert!(level(0.5) < level(1.0) && level(1.0) < level(4.0));
        assert_eq!(RAMP[0][3], 0, "tørt er gennemsigtigt");
        assert_eq!(color(4.0), [250, 204, 21, 218]);
        assert_eq!(color(1000.0), STOPS[9].1);
        assert!(RAMP.windows(2).all(|w| w[1][3] >= w[0][3]), "alfa vokser med intensiteten");
        assert!(css_gradient().starts_with("linear-gradient(90deg, rgb(165 216 255) 0%"));
        assert!(css_gradient().ends_with("rgb(192 38 211) 100%)"));
    }

    #[test]
    fn view_maps_center_to_center() {
        let (lat, lon) = (56.46, 10.04);
        let (c0, r0) = crop_origin(lat, lon);
        let v = View::new([[lat - 0.5, lon - 1.0], [lat + 0.5, lon + 1.0]], 200, 100, c0, r0);
        // midten af udsnittet ligger midt i croppet (inden for en pixel)
        let k = 50 * 200 + 100;
        assert!((v.map_c[k] - 240.0).abs() < 1.5 && (v.map_r[k] - 240.0).abs() < 1.5, "{} {}", v.map_c[k], v.map_r[k]);
        // interpolationen rammer den eksakte projektion
        let (x, y) = (37usize, 81usize);
        let lat_px = inv_merc_y(merc_y(lat + 0.5) - (y as f64 + 0.5) / 100.0 * (merc_y(lat + 0.5) - merc_y(lat - 0.5)));
        let lon_px = lon - 1.0 + (x as f64 + 0.5) / 200.0 * 2.0;
        let (c, r) = to_grid(lat_px, lon_px);
        assert!((v.map_c[y * 200 + x] as f64 - (c - c0 as f64)).abs() < 0.05);
        assert!((v.map_r[y * 200 + x] as f64 - (r - r0 as f64)).abs() < 0.05);
    }

    #[test]
    fn render_blends_and_marks_gaps() {
        let mut raw = vec![0u8; N * N];
        for y in 0..N {
            for x in 0..N {
                raw[y * N + x] = if x >= 300 { NODATA } else if x >= 240 { 120 } else { 0 };
            }
        }
        let mut f = Field::default();
        f.set_observed(&raw);
        assert_eq!(f.sample(100.0, 100.0), 0.0);
        let wet = level(RATE[120]);
        assert!((f.sample(250.0, 100.0) - wet).abs() < 1e-3);
        assert!((f.sample(239.5, 100.0) - wet / 2.0).abs() < 1e-3, "blød kant");
        assert!(f.sample(299.5, 100.0) < 0.0 && f.sample(-1.0, 5.0) < 0.0 && f.sample(f32::NAN, 5.0) < 0.0);

        let (c0, r0) = crop_origin(56.46, 10.04);
        let v = View::new([[56.3, 9.8], [56.6, 10.3]], 64, 48, c0, r0);
        let mut out = vec![0u8; 64 * 48 * 4];
        v.render(&f, 0.0, 0.0, &mut out);
        let px = out.as_chunks::<4>().0;
        assert!(px.iter().any(|p| p[3] == 0) && px.iter().any(|p| p[3] > 150));

        f.set_forecast(&Summed::new(&raw), 2);
        assert!(f.sample(100.0, 100.0) == 0.0 && f.sample(270.0, 100.0) > 0.0 && f.sample(400.0, 100.0) < 0.0);
    }
}
