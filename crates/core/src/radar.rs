//! Radar-matematik delt mellem server og browser:
//! reflektivitet -> regn, summerede tabeller (SAT), bevægelsesestimat (blok-matching),
//! nowcast-opslag og rendering af kortlag til RGBA.

use crate::api::Motion;
use crate::geo::{inv_merc_y, merc_y, to_grid};
use std::sync::LazyLock;

/// Crop-størrelse i pixels (500 m pr. pixel => 240 x 240 km).
pub const N: usize = 480;
pub const HALF: i32 = (N / 2) as i32;
pub const NODATA: u8 = 255;
/// mm/t: over denne vises på kortet.
pub const RAIN_SHOW: f32 = 0.15;
/// mm/t: over denne tæller som "regn".
pub const RAIN_WET: f32 = 0.5;
/// Maks prognosehorisont for radar (minutter).
pub const MAX_LEAD_MIN: f32 = 120.0;

/// Rå DBZH-byte -> mm/t (Marshall-Palmer Z = 200 R^1.6, som i DMI's metadata).
pub static RATE: LazyLock<[f32; 256]> = LazyLock::new(|| {
    let mut t = [0f32; 256];
    for (raw, v) in t.iter_mut().enumerate() {
        let dbz = raw as f32 * 0.5 - 32.0;
        *v = if raw == 0 || raw == NODATA as usize || dbz < 8.0 { 0.0 } else { (10f32.powf(dbz / 10.0) / 200.0).powf(1.0 / 1.6) };
    }
    t
});

/// Sæt værdier under regntærsklen til 0 (fjerner støj og gør data langt mere komprimerbare).
pub fn sanitize(raw: &mut [u8]) {
    for v in raw.iter_mut() {
        if *v != NODATA && *v < 80 {
            *v = 0; // 80 * 0.5 - 32 = 8 dBZ
        }
    }
}

/// Crop-offset i DMI's fulde grid for et centerpunkt.
pub fn crop_origin(center_lat: f64, center_lon: f64) -> (i32, i32) {
    let (c, r) = to_grid(center_lat, center_lon);
    (c.round() as i32 - HALF, r.round() as i32 - HALF)
}

/// Usikkerhedsradius (crop-px) som funktion af prognosetid (fundet via backtest).
#[inline]
pub fn spread(lead_min: f32) -> f32 {
    1.0 + 0.12 * lead_min.max(0.0)
}

// ---------- summerede tabeller ----------

/// Summed-area tables: O(1) gennemsnit af regn og andel våde pixels i en boks.
pub struct Summed {
    rate: Vec<f32>,
    wet: Vec<u32>,
    valid: Vec<u32>,
}

impl Summed {
    pub fn new(raw: &[u8]) -> Self {
        let w = N + 1;
        let rate_lut = &*RATE;
        let mut rate = vec![0f32; w * w];
        let mut wet = vec![0u32; w * w];
        let mut valid = vec![0u32; w * w];
        for y in 0..N {
            let (mut sr, mut sw, mut sv) = (0f32, 0u32, 0u32);
            let row = &raw[y * N..(y + 1) * N];
            for (x, &v) in row.iter().enumerate() {
                if v != NODATA {
                    let r = rate_lut[v as usize];
                    sr += r;
                    sw += (r >= RAIN_WET) as u32;
                    sv += 1;
                }
                let i = (y + 1) * w + x + 1;
                rate[i] = rate[i - w] + sr;
                wet[i] = wet[i - w] + sw;
                valid[i] = valid[i - w] + sv;
            }
        }
        Self { rate, wet, valid }
    }

    #[inline(always)]
    fn bounds(cx: f32, cy: f32, rad: f32) -> Option<(usize, usize, usize, usize)> {
        let x0 = (cx - rad).floor().max(0.0) as usize;
        let y0 = (cy - rad).floor().max(0.0) as usize;
        let x1 = ((cx + rad + 1.0).ceil()).min(N as f32);
        let y1 = ((cy + rad + 1.0).ceil()).min(N as f32);
        if x1 <= x0 as f32 || y1 <= y0 as f32 {
            return None;
        }
        Some((x0, y0, x1 as usize, y1 as usize))
    }

    /// (gennemsnitlig regn mm/t, andel >= RAIN_WET). None hvis for lidt radardækning.
    #[inline]
    pub fn stats(&self, cx: f32, cy: f32, rad: f32) -> Option<(f32, f32)> {
        let (x0, y0, x1, y1) = Self::bounds(cx, cy, rad)?;
        let w = N + 1;
        let (a, b) = (y1 * w, y0 * w);
        let n = self.valid[a + x1] + self.valid[b + x0] - self.valid[b + x1] - self.valid[a + x0];
        if (n as usize) * 2 < (x1 - x0) * (y1 - y0) {
            return None;
        }
        let r = self.rate[a + x1] - self.rate[b + x1] - self.rate[a + x0] + self.rate[b + x0];
        let wt = self.wet[a + x1] + self.wet[b + x0] - self.wet[b + x1] - self.wet[a + x0];
        Some((r.max(0.0) / n as f32, wt as f32 / n as f32))
    }

    /// Kun gennemsnit (hurtig vej til rendering). NaN = ingen data.
    #[inline(always)]
    pub fn mean(&self, cx: f32, cy: f32, rad: f32) -> f32 {
        let Some((x0, y0, x1, y1)) = Self::bounds(cx, cy, rad) else { return f32::NAN };
        let w = N + 1;
        let (a, b) = (y1 * w, y0 * w);
        let n = self.valid[a + x1] + self.valid[b + x0] - self.valid[b + x1] - self.valid[a + x0];
        if (n as usize) * 2 < (x1 - x0) * (y1 - y0) {
            return f32::NAN;
        }
        (self.rate[a + x1] - self.rate[b + x1] - self.rate[a + x0] + self.rate[b + x0]).max(0.0) / n as f32
    }
}

// ---------- bevægelse (blok-matching på 2 km grid) ----------
const DS: usize = 4;
const M: usize = N / DS;

/// Nedsamplet intensitet (dBZ over 10, 0..45), -1 = ingen data.
pub fn downsample(raw: &[u8]) -> Vec<f32> {
    let mut out = vec![0f32; M * M];
    for y in 0..M {
        for x in 0..M {
            let mut mx = 0u8;
            let mut bad = false;
            for dy in 0..DS {
                let row = (y * DS + dy) * N + x * DS;
                for &v in &raw[row..row + DS] {
                    if v == NODATA {
                        bad = true;
                    } else if v > mx {
                        mx = v;
                    }
                }
            }
            out[y * M + x] = if bad { -1.0 } else { (mx as f32 * 0.5 - 32.0 - 10.0).clamp(0.0, 45.0) };
        }
    }
    out
}

fn match_pair(a: &[f32], b: &[f32], dt_min: f32) -> Option<(f32, f32)> {
    let s = ((2.2 * dt_min / 2.0).ceil() as i32 + 2).min(14);
    if b.iter().filter(|&&v| v > 0.0).count() < 40 {
        return None;
    }
    let side = (2 * s + 1) as usize;
    let mut score = vec![f32::INFINITY; side * side];
    let (mut best, mut bx, mut by) = (f32::INFINITY, 0i32, 0i32);
    let (lo, hi) = (s as usize, M - s as usize);
    for dy in -s..=s {
        for dx in -s..=s {
            let (mut sum, mut n) = (0f32, 0u32);
            for y in lo..hi {
                let rb = &b[y * M..(y + 1) * M];
                let ra = &a[(y as i32 - dy) as usize * M..];
                for x in lo..hi {
                    let vb = rb[x];
                    let va = ra[(x as i32 - dx) as usize];
                    if vb < 0.0 || va < 0.0 || (vb == 0.0 && va == 0.0) {
                        continue;
                    }
                    sum += (vb - va).abs();
                    n += 1;
                }
            }
            if n < 30 {
                continue;
            }
            let sc = sum / n as f32 + 0.02 * ((dx * dx + dy * dy) as f32).sqrt();
            score[((dy + s) as usize) * side + (dx + s) as usize] = sc;
            if sc < best {
                (best, bx, by) = (sc, dx, dy);
            }
        }
    }
    if !best.is_finite() {
        return None;
    }
    let at = |dx: i32, dy: i32| -> f32 {
        if dx.abs() > s || dy.abs() > s { f32::INFINITY } else { score[((dy + s) as usize) * side + (dx + s) as usize] }
    };
    let sub = |m: f32, c: f32, p: f32| if m.is_finite() && p.is_finite() && m + p - 2.0 * c > 0.0 { 0.5 * (m - p) / (m + p - 2.0 * c) } else { 0.0 };
    let fx = if bx.abs() < s { sub(at(bx - 1, by), best, at(bx + 1, by)) } else { 0.0 };
    let fy = if by.abs() < s { sub(at(bx, by - 1), best, at(bx, by + 1)) } else { 0.0 };
    Some((bx as f32 + fx, by as f32 + fy))
}

fn median(v: &mut [f32]) -> f32 {
    v.sort_by(|a, b| a.total_cmp(b));
    let n = v.len();
    if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 }
}

/// En radarramme set fra bevægelsesestimatet.
pub struct FrameRef<'a> {
    pub t: i64,
    pub scan: u8,
    pub down: &'a [f32],
}

/// Bevægelse fra par med samme scan-type 10 og 20 min fra hinanden (de 3 nyeste billeder).
pub fn estimate_motion(frames: &[FrameRef]) -> Motion {
    let mut vx = Vec::new();
    let mut vy = Vec::new();
    for b in frames.iter().rev().take(3) {
        for dt in [10i64, 20] {
            let Some(a) = frames.iter().find(|f| f.t == b.t - dt * 60) else { continue };
            if a.scan != b.scan {
                continue;
            }
            if let Some((dx, dy)) = match_pair(a.down, b.down, dt as f32) {
                vx.push(dx * DS as f32 / dt as f32);
                vy.push(dy * DS as f32 / dt as f32);
            }
        }
    }
    if vx.is_empty() {
        return Motion::default();
    }
    let pairs = vx.len() as u8;
    let (mx, my) = (median(&mut vx), median(&mut vy));
    let kmh = (mx * mx + my * my).sqrt() * 0.5 * 60.0;
    let to_deg = mx.atan2(-my).to_degrees();
    Motion { vx: mx, vy: my, kmh, from_deg: (to_deg + 540.0) % 360.0, ok: true, pairs }
}

// ---------- farver ----------
pub const BINS: [f32; 8] = [RAIN_SHOW, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];
pub const PALETTE: [[u8; 4]; 10] = [
    [0, 0, 0, 0],
    [165, 216, 255, 110],
    [116, 192, 252, 160],
    [56, 152, 236, 185],
    [30, 100, 220, 205],
    [250, 204, 21, 215],
    [249, 115, 22, 225],
    [220, 38, 38, 235],
    [192, 38, 211, 245],
    [120, 130, 150, 45], // ingen radardækning
];

#[inline(always)]
pub fn bin_of(r: f32) -> usize {
    if r.is_nan() {
        return 9;
    }
    BINS.iter().take_while(|&&b| r >= b).count()
}

// ---------- kortlag ----------

/// Web Mercator-gitter over et område på center +/- 105 km, med opslag ind i radar-croppet.
pub struct Overlay {
    /// [[syd, vest], [nord, øst]]
    pub bounds: [[f64; 2]; 2],
    pub size: usize,
    map_c: Vec<f32>,
    map_r: Vec<f32>,
}

impl Overlay {
    pub fn new(center_lat: f64, center_lon: f64, c0: i32, r0: i32, size: usize) -> Self {
        let d_lat = 105.0 / 111.2;
        let d_lon = 105.0 / (111.32 * center_lat.to_radians().cos());
        let (s, n, w, e) = (center_lat - d_lat, center_lat + d_lat, center_lon - d_lon, center_lon + d_lon);
        let (yn, ys) = (merc_y(n), merc_y(s));
        let mut map_c = vec![0f32; size * size];
        let mut map_r = vec![0f32; size * size];
        for j in 0..size {
            let lat = inv_merc_y(yn - (j as f64 + 0.5) / size as f64 * (yn - ys));
            for i in 0..size {
                let lon = w + (i as f64 + 0.5) / size as f64 * (e - w);
                let (gc, gr) = to_grid(lat, lon);
                map_c[j * size + i] = (gc - c0 as f64) as f32;
                map_r[j * size + i] = (gr - r0 as f64) as f32;
            }
        }
        Self { bounds: [[s, w], [n, e]], size, map_c, map_r }
    }

    /// Tegn et observeret billede, evt. flyttet (dx, dy) crop-px langs bevægelsen. RGBA ud.
    pub fn render_observed(&self, raw: &[u8], dx: f32, dy: f32, out: &mut [u8]) {
        let rate = &*RATE;
        for (k, px) in out.chunks_exact_mut(4).enumerate() {
            let c = (self.map_c[k] - dx).round() as i32;
            let r = (self.map_r[k] - dy).round() as i32;
            let col = if c >= 0 && r >= 0 && (c as usize) < N && (r as usize) < N {
                let v = raw[r as usize * N + c as usize];
                if v == NODATA { 9 } else { bin_of(rate[v as usize]) }
            } else {
                9
            };
            px.copy_from_slice(&PALETTE[col]);
        }
    }

    /// Tegn prognose: seneste billede flyttet langs bevægelsen og udglattet med voksende usikkerhed.
    pub fn render_forecast(&self, s: &Summed, motion: &Motion, lead_min: f32, out: &mut [u8]) {
        let (dx, dy, rad) = (motion.vx * lead_min, motion.vy * lead_min, spread(lead_min));
        for (k, px) in out.chunks_exact_mut(4).enumerate() {
            let m = s.mean(self.map_c[k] - dx, self.map_r[k] - dy, rad);
            px.copy_from_slice(&PALETTE[bin_of(m)]);
        }
    }
}
