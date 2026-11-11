//! DMI's åbne radardata: liste over composites (HDF5, 500 m, hvert 5. min), hentning og afkodning.
use crate::error::{Error, Result};
use regn_core::geo::{GRID_NX, GRID_NY};
use regn_core::radar::{self, N, NODATA};
use serde::Deserialize;

/// Alle kald går hertil — også filerne. Links der peger andre steder hen afvises.
const ORIGIN: &str = "https://opendataapi.dmi.dk/";
/// En composite fylder typisk under 1 MB. Større svar afvises frem for at blive læst ind i hukommelsen.
const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

/// Et radarbillede på DMI's liste.
#[derive(Clone)]
pub struct Listing {
    pub id: String,
    pub t: i64,
    /// 1 = doppler-scan, 0 = almindeligt. Bevægelse måles kun mellem billeder af samme type.
    pub scan: u8,
    href: String,
}

/// Et afkodet radarbillede: hele DMI's composite som rå DBZH-bytes (støj fjernet).
pub struct Frame {
    pub id: String,
    pub t: i64,
    pub scan: u8,
    grid: Vec<u8>,
}

impl Frame {
    /// N x N-udsnit med øverste venstre hjørne (c0, r0). Uden for composite'en = ingen data.
    pub fn crop(&self, c0: i32, r0: i32) -> Vec<u8> {
        let mut out = vec![NODATA; N * N];
        // kolonner der ligger inden for gridet
        let x_from = (-c0).clamp(0, N as i32) as usize;
        let x_to = (GRID_NX as i32 - c0).clamp(0, N as i32) as usize;
        if x_from >= x_to {
            return out;
        }
        for y in 0..N {
            let gy = r0 + y as i32;
            if gy < 0 || gy >= GRID_NY as i32 {
                continue;
            }
            let src = gy as usize * GRID_NX + (c0 + x_from as i32) as usize;
            out[y * N + x_from..y * N + x_to].copy_from_slice(&self.grid[src..src + (x_to - x_from)]);
        }
        out
    }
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

/// De `limit` nyeste billeder, ældste først.
pub async fn list(http: &reqwest::Client, limit: usize) -> Result<Vec<Listing>> {
    let url = format!("{ORIGIN}v1/radardata/collections/composite/items?limit={limit}&sortorder=datetime,DESC");
    let items: Items = http.get(url).header("Accept", "application/json").send().await?.error_for_status()?.json().await?;
    let mut out: Vec<Listing> = items
        .features
        .into_iter()
        .filter(|f| f.asset.data.href.starts_with(ORIGIN))
        .filter_map(|f| Some(Listing { t: parse_utc(&f.properties.datetime)?, scan: (f.properties.scan_type == "doppler") as u8, id: f.id, href: f.asset.data.href }))
        .collect();
    out.sort_by_key(|l| l.t);
    Ok(out)
}

/// Hent og afkod ét billede.
pub async fn fetch(http: reqwest::Client, l: Listing) -> Result<Frame> {
    let mut resp = http.get(&l.href).send().await?.error_for_status()?;
    let mut bytes = Vec::with_capacity(resp.content_length().unwrap_or(0).min(MAX_FILE_BYTES as u64) as usize);
    while let Some(chunk) = resp.chunk().await? {
        if bytes.len() + chunk.len() > MAX_FILE_BYTES {
            return Err(Error::Upstream(format!("radarfil {} er for stor", l.id)));
        }
        bytes.extend_from_slice(&chunk);
    }
    // HDF5-afkodning er CPU-arbejde: flyt den væk fra async-tråden.
    tokio::task::spawn_blocking(move || decode(bytes).map(|grid| Frame { id: l.id, t: l.t, scan: l.scan, grid }))
        .await
        .map_err(|e| Error::upstream("radar-afkodning", e))?
}

/// Afkod DMI-HDF5 til hele composite'en (GRID_NX x GRID_NY bytes).
fn decode(bytes: Vec<u8>) -> Result<Vec<u8>> {
    let hdf = |e: &dyn std::fmt::Debug| Error::Upstream(format!("hdf5: {e:?}"));
    let f = hdf5_pure::File::from_bytes(bytes).map_err(|e| hdf(&e))?;
    let ds = f.dataset("dataset1/data1/data").map_err(|e| hdf(&e))?;
    let shape = ds.shape().map_err(|e| hdf(&e))?;
    if shape != [GRID_NY as u64, GRID_NX as u64] {
        return Err(Error::Upstream(format!("uventet radargrid {shape:?}")));
    }
    let mut grid = ds.read_raw_rows(0, GRID_NY as u64).map_err(|e| hdf(&e))?;
    if grid.len() != GRID_NX * GRID_NY {
        return Err(Error::Upstream(format!("uventet radarstørrelse {} bytes", grid.len())));
    }
    radar::sanitize(&mut grid);
    Ok(grid)
}

/// "2026-10-21T17:05:00Z" -> unix-sek (uden ekstra afhængigheder).
fn parse_utc(s: &str) -> Option<i64> {
    let n = |a: usize, b: usize| s.get(a..b)?.parse::<i64>().ok();
    let (y, m, d, hh, mm, ss) = (n(0, 4)?, n(5, 7)?, n(8, 10)?, n(11, 13)?, n(14, 16)?, n(17, 19).unwrap_or(0));
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 60 {
        return None;
    }
    // dage siden 1970 (Howard Hinnants algoritme)
    let y2 = if m <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86_400 + hh * 3600 + mm * 60 + ss)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_time() {
        assert_eq!(parse_utc("2026-10-21T17:05:00Z"), Some(1_792_602_300));
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2026-13-21T17:05:00Z"), None);
        assert_eq!(parse_utc("vrøvl"), None);
    }

    #[test]
    fn crop_inside_and_over_the_edge() {
        let grid: Vec<u8> = (0..GRID_NX * GRID_NY).map(|i| ((i % GRID_NX) % 200) as u8).collect();
        let f = Frame { id: String::new(), t: 0, scan: 0, grid };
        let c = f.crop(100, 50);
        assert_eq!((c[0], c[1], c[N * N - 1]), (100, 101, ((100 + N - 1) % 200) as u8));
        // hjørnet ligger uden for composite'en: de manglende pixels er "ingen data"
        let edge = f.crop(-10, -10);
        assert_eq!((edge[0], edge[9 * N + 9], edge[10 * N + 9], edge[10 * N + 10], edge[10 * N + 11]), (NODATA, NODATA, NODATA, 0, 1));
        assert!(f.crop(GRID_NX as i32 - 5, 0)[..N].iter().skip(5).all(|&v| v == NODATA));
        assert!(f.crop(5000, 5000).iter().all(|&v| v == NODATA));
    }
}
