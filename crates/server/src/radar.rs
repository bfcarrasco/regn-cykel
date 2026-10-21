//! DMI-radar: hent composite (HDF5, 500 m, hvert 5. min), crop, bevægelse og nowcast-opslag.
use crate::config::USER_AGENT;
use arc_swap::ArcSwap;
use regn_core::api::{Motion, RadarFrame, RadarPack};
use regn_core::geo::{GRID_NX, GRID_NY, to_grid};
use regn_core::radar::{self, FrameRef, MAX_LEAD_MIN, N, NODATA, Summed, spread};
use serde::Deserialize;
use std::sync::Arc;

const API: &str = "https://opendataapi.dmi.dk/v1/radardata";
pub const FRAMES: usize = 13; // 1 time historik

pub struct Frame {
    pub id: String,
    pub t: i64,
    pub scan: u8,
    pub raw: Vec<u8>,
    pub down: Vec<f32>,
}

/// Uforanderligt øjebliksbillede; udskiftes atomisk (lock-free læsning via ArcSwap).
#[derive(Default)]
pub struct Snapshot {
    pub frames: Vec<Arc<Frame>>,
    pub motion: Motion,
    pub summed: Option<Summed>,
    /// RadarPack som bitcode, forkomprimeret med brotli
    pub pack_br: Vec<u8>,
    pub latest: Option<i64>,
}

pub struct Radar {
    pub c0: i32,
    pub r0: i32,
    pub center: (f64, f64),
    pub snap: ArcSwap<Snapshot>,
    pub error: std::sync::Mutex<Option<String>>,
}

#[derive(Deserialize)]
struct Items {
    features: Vec<Feature>,
}
#[derive(Deserialize)]
struct Feature {
    id: String,
    properties: Props,
    asset: Asset,
}
#[derive(Deserialize)]
struct Props {
    datetime: String,
    #[serde(rename = "scanType")]
    scan_type: String,
}
#[derive(Deserialize)]
struct Asset {
    data: AssetData,
}
#[derive(Deserialize)]
struct AssetData {
    href: String,
}

/// "2026-10-21T17:05:00Z" -> unix-sek (uden ekstra afhængigheder).
fn parse_utc(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19).unwrap_or(0));
    // dage siden 1970 (Howard Hinnant's algoritme)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
}

impl Radar {
    pub fn new(center: (f64, f64)) -> Self {
        let (c0, r0) = radar::crop_origin(center.0, center.1);
        Self { c0, r0, center, snap: ArcSwap::from_pointee(Snapshot::default()), error: Default::default() }
    }

    pub(crate) async fn list(&self, http: &reqwest::Client, limit: usize) -> Result<Vec<(String, i64, u8, String)>, String> {
        let url = format!("{API}/collections/composite/items?limit={limit}&sortorder=datetime,DESC");
        let items: Items = http.get(url).header("Accept", "application/json").send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
        let mut out: Vec<_> = items
            .features
            .into_iter()
            .filter_map(|f| Some((f.id, parse_utc(&f.properties.datetime)?, (f.properties.scan_type == "doppler") as u8, f.asset.data.href)))
            .collect();
        out.sort_by_key(|x| x.1);
        Ok(out)
    }


    /// Hent nye billeder. true hvis noget ændrede sig.
    pub async fn refresh(&self, http: &reqwest::Client) -> bool {
        let wanted = match self.list(http, FRAMES).await {
            Ok(w) => w,
            Err(e) => {
                eprintln!("[radar] liste: {e}");
                *self.error.lock().unwrap() = Some(e);
                return false;
            }
        };
        *self.error.lock().unwrap() = None;
        let cur = self.snap.load_full();
        let missing: Vec<_> = wanted.into_iter().filter(|w| !cur.frames.iter().any(|f| f.id == w.0)).collect();
        if missing.is_empty() {
            return false;
        }
        let (c0, r0) = (self.c0, self.r0);
        let results = futures_join(missing.into_iter().map(|(id, t, s, h)| fetch(http.clone(), c0, r0, id, t, s, h))).await;
        let mut frames: Vec<Arc<Frame>> = cur.frames.clone();
        for r in results {
            match r {
                Ok(f) => frames.push(Arc::new(f)),
                Err(e) => eprintln!("[radar] hent: {e}"),
            }
        }
        frames.sort_by_key(|f| f.t);
        frames.dedup_by_key(|f| f.t);
        let skip = frames.len().saturating_sub(FRAMES);
        frames.drain(..skip);
        if frames.is_empty() {
            return false;
        }
        let center = self.center;
        let (c0, r0) = (self.c0, self.r0);
        let snap = tokio::task::spawn_blocking(move || build_snapshot(frames, center, c0, r0)).await.expect("snapshot");
        self.snap.store(Arc::new(snap));
        true
    }

    /// Nowcast for sted og tidspunkt: (mm/t, sandsynlighed, minutter efter seneste billede).
    pub fn sample(snap: &Snapshot, c0: i32, r0: i32, lat: f64, lon: f64, t: i64) -> Option<(f32, f32, f32)> {
        let latest = snap.latest?;
        let s = snap.summed.as_ref()?;
        let lead = (t - latest) as f32 / 60.0;
        if lead > MAX_LEAD_MIN {
            return None;
        }
        let (gc, gr) = to_grid(lat, lon);
        let l = lead.max(0.0);
        let (rate, prob) = s.stats((gc - c0 as f64) as f32 - snap.motion.vx * l, (gr - r0 as f64) as f32 - snap.motion.vy * l, spread(l))?;
        Some((rate, prob, lead))
    }
}

pub(crate) async fn fetch(http: reqwest::Client, c0: i32, r0: i32, id: String, t: i64, scan: u8, href: String) -> Result<Frame, String> {
    let bytes = http.get(&href).header("User-Agent", USER_AGENT).send().await.map_err(|e| e.to_string())?.error_for_status().map_err(|e| e.to_string())?.bytes().await.map_err(|e| e.to_string())?;
    // HDF5-afkodning er CPU-arbejde: flyt den væk fra async-tråden.
    tokio::task::spawn_blocking(move || decode(bytes.to_vec(), c0, r0).map(|raw| Frame { id, t, scan, down: radar::downsample(&raw), raw }))
        .await
        .map_err(|e| e.to_string())?
}

/// Simpel parallel await uden futures-crate.
async fn futures_join<F: Future<Output = T> + Send + 'static, T: Send + 'static>(it: impl Iterator<Item = F>) -> Vec<T> {
    let handles: Vec<_> = it.map(tokio::spawn).collect();
    let mut out = Vec::with_capacity(handles.len());
    for h in handles {
        if let Ok(v) = h.await {
            out.push(v);
        }
    }
    out
}

fn build_snapshot(frames: Vec<Arc<Frame>>, center: (f64, f64), c0: i32, r0: i32) -> Snapshot {
    let t0 = std::time::Instant::now();
    let refs: Vec<FrameRef> = frames.iter().map(|f| FrameRef { t: f.t, scan: f.scan, down: &f.down }).collect();
    let motion = radar::estimate_motion(&refs);
    let t1 = t0.elapsed();
    let latest = frames.last().unwrap();
    let summed = Summed::new(&latest.raw);
    // Til browseren (kun visning): alle billeder afrundet til kortets farvetrin. Giver lange gentagne mønstre på tværs af billeder -> brotli komprimerer langt bedre.
    // Kun hvert 10. minut (samme scan-type som det nyeste); browseren flytter regnen flydende imellem.
    let qlut = quant_lut();
    let pack = RadarPack {
        center: [center.0, center.1],
        c0,
        r0,
        motion,
        frames: frames
            .iter()
            .filter(|f| (latest.t - f.t) % 600 == 0)
            .map(|f| RadarFrame { t: f.t, scan: f.scan, data: smooth_quantize(&f.raw, &qlut) })
            .collect(),
    };
    let bin = bitcode::encode(&pack);
    let mut pack_br = Vec::with_capacity(bin.len() / 8);
    {
        let params = brotli::enc::BrotliEncoderParams { quality: 10, lgwin: 24, ..Default::default() };
        brotli::BrotliCompress(&mut &bin[..], &mut pack_br, &params).expect("brotli");
    }
    eprintln!(
        "[radar] {} motion {} ({} par) | bevægelse {:.0} ms, i alt {:.0} ms | pakke {} KB -> {} KB br",
        latest.t,
        if motion.ok { format!("{:.0} km/t fra {:.0}°", motion.kmh, motion.from_deg) } else { "ukendt".into() },
        motion.pairs,
        t1.as_secs_f64() * 1000.0,
        t0.elapsed().as_secs_f64() * 1000.0,
        bin.len() / 1024,
        pack_br.len() / 1024
    );
    Snapshot { latest: Some(latest.t), frames, motion, summed: Some(summed), pack_br }
}

/// 3x3-udglatning (fjerner prikket finregn) + afrunding til farvetrin. Samme udglatning som prognosen bruger.
fn smooth_quantize(raw: &[u8], qlut: &[u8; 256]) -> Vec<u8> {
    let s = Summed::new(raw);
    let rate = &*radar::RATE;
    // find rå byte pr. farvetrin (via LUT'en) så et gennemsnit kan omsættes til en byte
    let mut rep = [0u8; 10];
    for v in 0..255usize {
        rep[radar::bin_of(rate[v])] = qlut[v];
    }
    rep[9] = NODATA;
    let mut out = vec![0u8; N * N];
    for y in 0..N {
        for x in 0..N {
            let i = y * N + x;
            out[i] = if raw[i] == NODATA { NODATA } else { rep[radar::bin_of(s.mean(x as f32, y as f32, 1.0)).min(8)] };
        }
    }
    out
}

/// Rå byte -> repræsentativ rå byte for kortets farvetrin (samme farve i browseren, færre unikke værdier).
fn quant_lut() -> [u8; 256] {
    let rate = &*radar::RATE;
    let raw_for = |r: f32| -> u8 { (((10.0 * (200.0 * r.powf(1.6)).log10()) + 32.0) / 0.5).round().clamp(1.0, 254.0) as u8 };
    let mut lut = [0u8; 256];
    for (v, out) in lut.iter_mut().enumerate() {
        *out = if v == NODATA as usize {
            NODATA
        } else {
            match radar::bin_of(rate[v]) {
                0 => 0,
                b if b >= radar::BINS.len() => raw_for(radar::BINS[radar::BINS.len() - 1] * 1.4),
                b => raw_for((radar::BINS[b - 1] * radar::BINS[b]).sqrt()),
            }
        };
    }
    lut
}

/// Afkod DMI-HDF5 og crop N x N omkring Randers. Læser kun de rækker der skal bruges.
pub fn decode(bytes: Vec<u8>, c0: i32, r0: i32) -> Result<Vec<u8>, String> {
    let f = hdf5_pure::File::from_bytes(bytes).map_err(|e| format!("hdf5: {e:?}"))?;
    let ds = f.dataset("dataset1/data1/data").map_err(|e| format!("hdf5 dataset: {e:?}"))?;
    let shape = ds.shape().map_err(|e| format!("{e:?}"))?;
    if shape != [GRID_NY as u64, GRID_NX as u64] {
        return Err(format!("uventet radargrid {shape:?}"));
    }
    let y_start = r0.max(0) as usize;
    let y_end = ((r0 + N as i32) as usize).min(GRID_NY);
    let rows = ds.read_raw_rows(y_start as u64, (y_end - y_start) as u64).map_err(|e| format!("{e:?}"))?;
    let mut raw = vec![NODATA; N * N];
    for gy in y_start..y_end {
        let y = (gy as i32 - r0) as usize;
        let src = &rows[(gy - y_start) * GRID_NX..(gy - y_start + 1) * GRID_NX];
        for x in 0..N {
            let gx = c0 + x as i32;
            if gx >= 0 && (gx as usize) < GRID_NX {
                raw[y * N + x] = src[gx as usize];
            }
        }
    }
    radar::sanitize(&mut raw);
    Ok(raw)
}

#[cfg(test)]
mod tests {
    #[test]
    fn quantization_keeps_color_bins() {
        let lut = super::quant_lut();
        let rate = &*regn_core::radar::RATE;
        for v in 0..=255usize {
            assert_eq!(regn_core::radar::bin_of(rate[v]), regn_core::radar::bin_of(rate[lut[v] as usize]), "raw {v}");
        }
    }

    #[test]
    fn parse_time() {
        assert_eq!(super::parse_utc("2026-10-21T17:05:00Z"), Some(1_792_602_300));
    }
}
