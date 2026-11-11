//! Backtest: hvor god er nowcasten? Henter ~3,5 timers DMI-radar, laver prognoser fra tidligere
//! tidspunkter og sammenligner med det radaren faktisk så bagefter.
//! Kør: `regn-server backtest` (i Docker: `docker exec <container> /regn-server backtest`).
use crate::config::Config;
use crate::radar::dmi;
use regn_core::api::Motion;
use regn_core::geo::to_grid;
use regn_core::radar::{FrameRef, RAIN_WET, Summed, crop_origin, downsample, estimate_motion, spread};
use std::collections::HashMap;
use std::time::Instant;

const LEADS: [i64; 6] = [10, 20, 30, 45, 60, 90];
const THR: [f32; 4] = [0.2, 0.3, 0.4, 0.5];
/// Billeder der bruges til én prognose (1 time).
const HISTORY: usize = 12;

#[derive(Default, Clone, Copy)]
struct Score {
    hit: u32,
    miss: u32,
    false_alarm: u32,
}

impl Score {
    /// Critical Success Index: 1 = perfekt
    fn csi(&self) -> f32 {
        let d = self.hit + self.miss + self.false_alarm;
        if d == 0 { 0.0 } else { self.hit as f32 / d as f32 }
    }
}

type Table = Vec<[Score; THR.len()]>;

/// Et billede beskåret til området omkring ruten.
struct Frame {
    t: i64,
    scan: u8,
    raw: Vec<u8>,
    down: Vec<f32>,
}

fn refs(frames: &[Frame]) -> Vec<FrameRef<'_>> {
    frames.iter().map(|f| FrameRef { t: f.t, scan: f.scan, down: &f.down }).collect()
}

async fn fetch_frames(http: &reqwest::Client, c0: i32, r0: i32) -> Result<Vec<Frame>, crate::error::Error> {
    let mut frames = Vec::new();
    for chunk in dmi::list(http, 44).await?.chunks(6) {
        let tasks: Vec<_> = chunk.iter().cloned().map(|l| tokio::spawn(dmi::fetch(http.clone(), l))).collect();
        for task in tasks {
            if let Ok(Ok(f)) = task.await {
                // behold kun udsnittet, så 44 landsdækkende billeder ikke fylder hukommelsen
                let raw = f.crop(c0, r0);
                frames.push(Frame { t: f.t, scan: f.scan, down: downsample(&raw), raw });
            }
        }
    }
    frames.sort_by_key(|f| f.t);
    Ok(frames)
}

pub async fn run(cfg: &Config) {
    let http = crate::http_client();
    let (clat, clon) = cfg.center();
    let (c0, r0) = crop_origin(clat, clon);
    let t = Instant::now();
    let frames = match fetch_frames(&http, c0, r0).await {
        Ok(f) => f,
        Err(e) => return println!("Kunne ikke hente radarlisten: {e}"),
    };
    println!("{} radarbilleder hentet og afkodet på {:.1} s", frames.len(), t.elapsed().as_secs_f64());
    if frames.len() < HISTORY + 4 {
        return println!("For få billeder til en backtest.");
    }

    // Testpunkter: 60 x 60 km omkring ruten, hver 1,5 km (i crop-koordinater)
    let pts: Vec<(f32, f32)> = (-20..=20)
        .flat_map(|y| (-20..=20).map(move |x| (y, x)))
        .map(|(y, x)| {
            let lat = clat + y as f64 * 1.5 / 111.2;
            let lon = clon + x as f64 * 1.5 / (111.32 * clat.to_radians().cos());
            let (gc, gr) = to_grid(lat, lon);
            ((gc - c0 as f64) as f32, (gr - r0 as f64) as f32)
        })
        .collect();

    let by_t: HashMap<i64, usize> = frames.iter().enumerate().map(|(i, f)| (f.t, i)).collect();
    let mut truth: HashMap<i64, Vec<Option<(f32, f32)>>> = HashMap::new();
    let mut nowcast: Table = vec![[Score::default(); THR.len()]; LEADS.len()];
    let mut persist: Table = vec![[Score::default(); THR.len()]; LEADS.len()];
    let still = Motion { ok: true, ..Motion::default() };
    let mut speeds = Vec::new();

    for a in (HISTORY..frames.len()).step_by(2) {
        let hist = &frames[a - HISTORY..=a];
        let t0 = frames[a].t;
        let motion = estimate_motion(&refs(hist));
        let s = Summed::new(&frames[a].raw);
        let mut used = false;
        for (li, &lead) in LEADS.iter().enumerate() {
            let target = t0 + lead * 60;
            let Some(&fi) = by_t.get(&target) else { continue };
            used = true;
            let obs = truth.entry(target).or_insert_with(|| {
                let so = Summed::new(&frames[fi].raw);
                pts.iter().map(|&(x, y)| so.stats(x, y, spread(0.0))).collect()
            });
            let lf = lead as f32;
            for (mo, table) in [(&motion, &mut nowcast), (&still, &mut persist)] {
                for (pi, &(x, y)) in pts.iter().enumerate() {
                    let (Some(o), Some(p)) = (obs[pi], s.stats(x - mo.vx * lf, y - mo.vy * lf, spread(lf))) else { continue };
                    let was_wet = o.0 >= RAIN_WET;
                    for (ti, &thr) in THR.iter().enumerate() {
                        let c = &mut table[li][ti];
                        match (p.1 >= thr, was_wet) {
                            (true, true) => c.hit += 1,
                            (false, true) => c.miss += 1,
                            (true, false) => c.false_alarm += 1,
                            _ => {}
                        }
                    }
                }
            }
        }
        if used {
            speeds.push(motion.kmh);
        }
    }

    println!("\n{} prognose-starttidspunkter x {} punkter. Målt bevægelse: {} km/t", speeds.len(), pts.len(), speeds.iter().map(|v| format!("{v:.0}")).collect::<Vec<_>>().join(", "));
    println!("CSI = træfsikkerhed (1 = perfekt). Regn = mindst {RAIN_WET} mm/t. Kolonner = minutter frem.\n");
    println!("{:<28}{}", "", LEADS.iter().map(|l| format!("{l:>5}")).collect::<String>());
    for (ti, thr) in THR.iter().enumerate() {
        let row = |t: &Table| t.iter().map(|lead| format!("{:>5.2}", lead[ti].csi())).collect::<String>();
        println!("{:<28}{}", format!("nowcast    (grænse {thr})"), row(&nowcast));
        println!("{:<28}{}", format!("persistens (grænse {thr})"), row(&persist));
    }

    // Hastighed
    let latest = refs(&frames[frames.len() - HISTORY - 1..]);
    let t1 = Instant::now();
    for _ in 0..10 {
        std::hint::black_box(estimate_motion(&latest));
    }
    let motion_ms = t1.elapsed().as_secs_f64() * 100.0;
    let s = Summed::new(&frames[frames.len() - 1].raw);
    let t2 = Instant::now();
    let mut acc = 0f32;
    for i in 0..100_000u32 {
        let x = 100.0 + (i % 280) as f32;
        let y = 100.0 + (i / 280 % 280) as f32;
        acc += s.stats(x, y, spread((i % 90) as f32)).map_or(0.0, |v| v.0);
    }
    std::hint::black_box(acc);
    println!("\nHastighed: bevægelsesestimat {motion_ms:.1} ms, 100.000 nowcast-opslag {:.1} ms", t2.elapsed().as_secs_f64() * 1000.0);
}
