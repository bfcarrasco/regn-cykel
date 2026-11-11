//! Radar-matematik delt mellem server og browser:
//! reflektivitet -> regn, summerede tabeller (SAT), bevægelsesestimat (blok-matching)
//! og nowcast-opslag. Tegning af kortlaget ligger i `render`.

use crate::api::Motion;
use crate::geo::to_grid;
use std::ops::{Add, Sub};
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

type Rect = (usize, usize, usize, usize);

/// Sum over rektanglet [x0, x1) x [y0, y1) i en summeret tabel med bredde N + 1.
#[inline(always)]
fn rect<T: Copy + Add<Output = T> + Sub<Output = T>>(t: &[T], (x0, y0, x1, y1): Rect) -> T {
    let w = N + 1;
    let (a, b) = (y1 * w, y0 * w);
    t[a + x1] + t[b + x0] - t[b + x1] - t[a + x0]
}

impl Summed {
    pub fn new(raw: &[u8]) -> Self {
        assert_eq!(raw.len(), N * N, "radar-crop skal være N x N");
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

    /// Boks omkring (cx, cy) med radius `rad`, klippet til croppet. None hvis helt udenfor (eller NaN).
    #[inline(always)]
    fn bounds(cx: f32, cy: f32, rad: f32) -> Option<Rect> {
        // NaN/uendelig ville ellers blive klippet til hele croppet af max/min nedenfor.
        if !(cx + cy + rad).is_finite() {
            return None;
        }
        let x0 = (cx - rad).floor().max(0.0);
        let y0 = (cy - rad).floor().max(0.0);
        let x1 = (cx + rad + 1.0).ceil().min(N as f32);
        let y1 = (cy + rad + 1.0).ceil().min(N as f32);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        Some((x0 as usize, y0 as usize, x1 as usize, y1 as usize))
    }

    /// Antal gyldige pixels i boksen; None hvis under halvdelen har radardækning.
    #[inline(always)]
    fn covered(&self, b: Rect) -> Option<f32> {
        let n = rect(&self.valid, b);
        (n > 0 && (n as usize) * 2 >= (b.2 - b.0) * (b.3 - b.1)).then_some(n as f32)
    }

    /// (gennemsnitlig regn mm/t, andel >= RAIN_WET). None hvis for lidt radardækning.
    #[inline]
    pub fn stats(&self, cx: f32, cy: f32, rad: f32) -> Option<(f32, f32)> {
        let b = Self::bounds(cx, cy, rad)?;
        let n = self.covered(b)?;
        Some((rect(&self.rate, b).max(0.0) / n, rect(&self.wet, b) as f32 / n))
    }

    /// Gennemsnit i boksen x ± half, y ± half (heltal; hurtig vej til rendering). None = ingen data.
    #[inline(always)]
    pub fn mean_int(&self, x: usize, y: usize, half: usize) -> Option<f32> {
        let b = (x.saturating_sub(half), y.saturating_sub(half), (x + half + 1).min(N), (y + half + 1).min(N));
        let n = self.covered(b)?;
        Some(rect(&self.rate, b).max(0.0) / n)
    }
}

// ---------- nowcast ----------

/// Ét nowcast-opslag.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sample {
    /// mm/t
    pub rate: f32,
    /// 0..1: andel af usikkerhedsområdet der er vådt
    pub prob: f32,
    /// minutter efter seneste radarbillede
    pub lead: f32,
}

/// Nowcast-kilde: seneste radarbillede (summeret) flyttet langs den målte bevægelse.
/// Bruges både af serveren (turplan) og browseren (regn over ét punkt).
#[derive(Clone, Copy)]
pub struct Nowcaster<'a> {
    pub summed: &'a Summed,
    pub motion: Motion,
    /// tidspunkt for seneste radarbillede (unix-sek)
    pub latest: i64,
    pub c0: i32,
    pub r0: i32,
}

impl Nowcaster<'_> {
    /// Regn over (lat, lon) på tidspunkt t. None uden for dækning eller horisont.
    pub fn sample(&self, lat: f64, lon: f64, t: i64) -> Option<Sample> {
        let lead = (t - self.latest) as f32 / 60.0;
        if lead > MAX_LEAD_MIN {
            return None;
        }
        let (gc, gr) = to_grid(lat, lon);
        let l = lead.max(0.0);
        let (x, y) = ((gc - self.c0 as f64) as f32, (gr - self.r0 as f64) as f32);
        let (rate, prob) = self.summed.stats(x - self.motion.vx * l, y - self.motion.vy * l, spread(l))?;
        Some(Sample { rate, prob, lead })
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

/// Bedste forskydning (i nedsamplede px) fra billede a til b, med sub-pixel-forfining.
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

// ---------- farvetrin (bruges til at afrunde radardata til browseren) ----------
pub const BINS: [f32; 8] = [RAIN_SHOW, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0];

/// Farvetrin 0..=8 for en regnintensitet.
#[inline(always)]
pub fn bin_of(r: f32) -> usize {
    BINS.iter().take_while(|&&b| r >= b).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(f: impl Fn(usize, usize) -> u8) -> Vec<u8> {
        (0..N * N).map(|i| f(i % N, i / N)).collect()
    }

    #[test]
    fn stats_and_coverage() {
        // venstre halvdel regn (raw 104 = 20 dBZ), højre halvdel uden data
        let raw = frame(|x, _| if x < N / 2 { 104 } else { NODATA });
        let s = Summed::new(&raw);
        let (rate, prob) = s.stats(100.0, 100.0, 3.0).unwrap();
        assert!((rate - RATE[104]).abs() < 1e-3 && (prob - 1.0).abs() < 1e-6);
        assert!(s.stats(400.0, 100.0, 3.0).is_none(), "ingen dækning");
        assert!(s.stats(f32::NAN, 100.0, 3.0).is_none(), "NaN afvises");
        assert!(s.stats(-50.0, 100.0, 3.0).is_none(), "uden for croppet");
        assert!((s.mean_int(100, 100, 2).unwrap() - rate).abs() < 1e-3);
        assert_eq!(s.mean_int(400, 100, 2), None);
    }

    #[test]
    fn motion_is_recovered() {
        // En byge der flytter sig 8 px mod øst og 4 px mod syd pr. 10 minutter.
        let blob = |cx: f32, cy: f32| {
            frame(move |x, y| {
                let d = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                if d < 40.0 { (140.0 - d) as u8 } else { 0 }
            })
        };
        let frames: Vec<(i64, Vec<f32>)> = (0..3).map(|i| (i * 600, downsample(&blob(200.0 + 8.0 * i as f32, 220.0 + 4.0 * i as f32)))).collect();
        let refs: Vec<FrameRef> = frames.iter().map(|(t, d)| FrameRef { t: *t, scan: 0, down: d }).collect();
        let m = estimate_motion(&refs);
        assert!(m.ok && (m.vx - 0.8).abs() < 0.1 && (m.vy - 0.4).abs() < 0.1, "{m:?}");
        assert!((m.from_deg - 296.6).abs() < 6.0, "kommer fra VNV: {}", m.from_deg);
    }

    #[test]
    fn nowcast_follows_motion() {
        let raw = frame(|x, _| if (100..140).contains(&x) { 104 } else { 0 });
        let summed = Summed::new(&raw);
        let (c0, r0) = crop_origin(56.46, 10.04);
        let nc = Nowcaster { summed: &summed, motion: Motion { vx: 2.0, vy: 0.0, ok: true, ..Motion::default() }, latest: 0, c0, r0 };
        // midten af croppet ligger ved x = 240: regnbåndet (x 100-140) når frem efter 50-70 min
        assert!(nc.sample(56.46, 10.04, 10 * 60).unwrap().rate < 0.01);
        assert!(nc.sample(56.46, 10.04, 60 * 60).unwrap().rate > 0.5);
        assert!(nc.sample(56.46, 10.04, 100 * 60).unwrap().rate < 0.3);
        assert!(nc.sample(56.46, 10.04, 121 * 60).is_none(), "uden for horisonten");
    }
}
