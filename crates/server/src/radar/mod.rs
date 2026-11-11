//! DMI-radar: de seneste billeder for hele landet, og udsnit ("regioner") med bevægelse,
//! nowcast-tabel og en færdigpakket radarpakke til browseren.
//!
//! Hjemme-regionen (omkring pendlerruten) bygges hver gang der kommer et nyt billede.
//! Andre regioner bygges først når nogen beder om dem ("Her"-visningen) og gemmes til næste billede.
pub mod dmi;
mod pack;

use crate::cache::Cache;
use crate::error::{Error, Result};
use arc_swap::ArcSwap;
use dmi::Frame;
use regn_core::api::Motion;
use regn_core::geo::to_grid;
use regn_core::radar::{self, FrameRef, HALF, Nowcaster, Summed};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// 1 time historik.
pub const FRAMES: usize = 13;
/// Regioner lægges på et gitter (64 px = 32 km), så nabopositioner deler region.
const SNAP: i32 = 64;
/// Punkter inden for denne afstand (px) af hjemme-regionens centrum bruger hjemme-regionen.
const HOME_REACH: f64 = 70.0;
/// Brotli-kvalitet: hjemme-pakken bygges én gang pr. billede i baggrunden; andre bygges mens nogen venter.
const QUALITY_HOME: i32 = 10;
const QUALITY_ON_DEMAND: i32 = 5;

/// Alt der er udledt for ét N x N-udsnit af radaren ved ét tidspunkt.
pub struct Region {
    pub c0: i32,
    pub r0: i32,
    /// tidspunkt for seneste billede
    pub latest: i64,
    pub motion: Motion,
    summed: Summed,
    /// RadarPack som bitcode, komprimeret med brotli
    pub pack_br: axum::body::Bytes,
    pub etag: String,
}

impl Region {
    pub fn nowcaster(&self) -> Nowcaster<'_> {
        Nowcaster { summed: &self.summed, motion: self.motion, latest: self.latest, c0: self.c0, r0: self.r0 }
    }
}

/// Uforanderligt øjebliksbillede; udskiftes atomisk (lock-free læsning via ArcSwap).
#[derive(Default)]
pub struct Snapshot {
    frames: Vec<Arc<Frame>>,
    pub home: Option<Arc<Region>>,
}

impl Snapshot {
    pub fn latest(&self) -> Option<i64> {
        self.home.as_ref().map(|r| r.latest)
    }
}

pub struct Radar {
    /// hjemme-regionens hjørne i DMI's grid
    home: (i32, i32),
    snap: ArcSwap<Snapshot>,
    /// Regioner bygget på forespørgsel, pr. (hjørne, seneste billede).
    regions: Cache<(i32, i32, i64), Arc<Region>>,
    /// Én regionsbygning ad gangen (CPU-arbejde på en lille server).
    build: tokio::sync::Mutex<()>,
    /// Én opdatering ad gangen; husker hvornår DMI sidst blev spurgt.
    checked: tokio::sync::Mutex<Option<Instant>>,
    error: std::sync::Mutex<Option<String>>,
}

impl Radar {
    pub fn new(center: (f64, f64)) -> Self {
        Self {
            home: radar::crop_origin(center.0, center.1),
            snap: ArcSwap::from_pointee(Snapshot::default()),
            regions: Cache::new(12),
            build: Default::default(),
            checked: Default::default(),
            error: Default::default(),
        }
    }

    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snap.load_full()
    }

    /// Seneste fejl fra DMI (None = sidste opslag gik godt).
    pub fn failing(&self) -> bool {
        self.error.lock().unwrap().is_some()
    }

    /// Spørg DMI efter nye billeder — dog højst én gang pr. `min_gap`. true hvis noget ændrede sig.
    pub async fn refresh(&self, http: &reqwest::Client, min_gap: Duration) -> bool {
        let mut checked = self.checked.lock().await;
        if checked.is_some_and(|at| at.elapsed() < min_gap) {
            return false;
        }
        *checked = Some(Instant::now());
        match self.fetch_new(http).await {
            Ok(changed) => {
                *self.error.lock().unwrap() = None;
                changed
            }
            Err(e) => {
                eprintln!("[radar] {e}");
                *self.error.lock().unwrap() = Some(e.to_string());
                false
            }
        }
    }

    async fn fetch_new(&self, http: &reqwest::Client) -> Result<bool> {
        let cur = self.snapshot();
        let missing: Vec<_> = dmi::list(http, FRAMES).await?.into_iter().filter(|l| !cur.frames.iter().any(|f| f.id == l.id)).collect();
        if missing.is_empty() {
            return Ok(false);
        }
        let mut tasks: tokio::task::JoinSet<_> = missing.into_iter().map(|l| dmi::fetch(http.clone(), l)).collect();
        let mut frames = cur.frames.clone();
        while let Some(done) = tasks.join_next().await {
            match done {
                Ok(Ok(f)) => frames.push(Arc::new(f)),
                Ok(Err(e)) => eprintln!("[radar] hent: {e}"),
                Err(e) => eprintln!("[radar] hent: {e}"),
            }
        }
        frames.sort_by_key(|f| f.t);
        frames.dedup_by_key(|f| f.t);
        frames.drain(..frames.len().saturating_sub(FRAMES));
        if frames.iter().map(|f| &f.id).eq(cur.frames.iter().map(|f| &f.id)) {
            return Ok(false); // ingen af de manglende billeder kunne hentes
        }
        let (c0, r0) = self.home;
        let snap = tokio::task::spawn_blocking(move || {
            let t = Instant::now();
            let home = build_region(&frames, c0, r0, QUALITY_HOME);
            if let Some(h) = &home {
                let m = h.motion;
                let motion = if m.ok { format!("{:.0} km/t fra {:.0}° ({} par)", m.kmh, m.from_deg, m.pairs) } else { "ukendt".into() };
                eprintln!("[radar] {} · bevægelse {motion} · pakke {} KB · {:.0} ms", h.latest, h.pack_br.len() / 1024, t.elapsed().as_secs_f64() * 1000.0);
            }
            Snapshot { frames, home: home.map(Arc::new) }
        })
        .await
        .map_err(|e| Error::upstream("radar-snapshot", e))?;
        self.snap.store(Arc::new(snap));
        self.regions.clear();
        Ok(true)
    }

    /// Hjemme-regionen (omkring pendlerruten).
    pub fn home(&self) -> Result<Arc<Region>> {
        self.snapshot().home.clone().ok_or(Error::NotReady("Radaren er ikke klar endnu"))
    }

    /// Regionen der dækker (lat, lon) med god margin til alle sider.
    pub async fn region_at(&self, lat: f64, lon: f64) -> Result<Arc<Region>> {
        let home = self.home()?;
        let (c, r) = to_grid(lat, lon);
        let near = |v: f64, origin: i32| (v - (origin + HALF) as f64).abs() <= HOME_REACH;
        if near(c, home.c0) && near(r, home.r0) {
            return Ok(home);
        }
        let snap_to = |v: f64| ((v - HALF as f64) / SNAP as f64).round() as i32 * SNAP;
        let key = (snap_to(c), snap_to(r), home.latest);
        if let Some((_, region)) = self.regions.get(&key) {
            return Ok(region);
        }
        let _turn = self.build.lock().await;
        if let Some((_, region)) = self.regions.get(&key) {
            return Ok(region);
        }
        let snap = self.snapshot();
        let region = tokio::task::spawn_blocking(move || build_region(&snap.frames, key.0, key.1, QUALITY_ON_DEMAND))
            .await
            .map_err(|e| Error::upstream("radar-region", e))?
            .map(Arc::new)
            .ok_or(Error::NotReady("Radaren er ikke klar endnu"))?;
        self.regions.put((region.c0, region.r0, region.latest), region.clone());
        Ok(region)
    }
}

/// Udled alt for ét udsnit: bevægelse (blok-matching), nowcast-tabel og pakken til browseren.
/// Pakken indeholder kun hvert 10. minut (samme scan-type som det nyeste); browseren flytter regnen flydende imellem.
pub fn build_region(frames: &[Arc<Frame>], c0: i32, r0: i32, quality: i32) -> Option<Region> {
    let latest = frames.last()?;
    let crops: Vec<Vec<u8>> = frames.iter().map(|f| f.crop(c0, r0)).collect();
    let downs: Vec<Vec<f32>> = crops.iter().map(|c| radar::downsample(c)).collect();
    let refs: Vec<FrameRef> = frames.iter().zip(&downs).map(|(f, down)| FrameRef { t: f.t, scan: f.scan, down }).collect();
    let motion = radar::estimate_motion(&refs);
    let shown = frames.iter().zip(&crops).filter(|(f, _)| (latest.t - f.t) % 600 == 0).map(|(f, crop)| (f.t, f.scan, &crop[..]));
    Some(Region {
        c0,
        r0,
        latest: latest.t,
        motion,
        summed: Summed::new(crops.last()?),
        pack_br: pack::encode(c0, r0, motion, shown, quality).into(),
        etag: format!("\"r{}.{c0}.{r0}\"", latest.t),
    })
}
