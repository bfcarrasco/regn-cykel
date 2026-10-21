// Backtest: hvor god er nowcasten? Sammenligner prognose med det radaren faktisk saa bagefter.
// Koer: npm run backtest
import { initRadar, sampleRadar, TUNE, _buildMs, _decode, _list, _setFrames, type Frame, type RadarSample } from './radar.ts';

const CENTER = { lat: 56.478, lon: 10.06 };
const LEADS = [10, 20, 30, 45, 60, 90];
initRadar(CENTER);

console.log('Henter ~3,5 timers DMI-radar...');
let t = performance.now();
const items = (await _list(44)).reverse();
const frames: Frame[] = [];
for (let i = 0; i < items.length; i += 6) frames.push(...(await Promise.all(items.slice(i, i + 6).map(_decode))));
console.log(`${frames.length} billeder afkodet paa ${((performance.now() - t) / 1000).toFixed(1)} s`);

const pts: [number, number][] = [];
for (let y = -20; y <= 20; y++)
  for (let x = -20; x <= 20; x++) pts.push([CENTER.lat + (y * 1.5) / 111.2, CENTER.lon + (x * 1.5) / (111.32 * Math.cos((CENTER.lat * Math.PI) / 180))]);

// Sandhed: hvad radaren faktisk saa
const byT = new Map(frames.map((f) => [f.t, f]));
const truthCache = new Map<number, (RadarSample | null)[]>();
const truth = (f: Frame) => {
  if (!truthCache.has(f.t)) {
    const k = TUNE.k;
    _setFrames([f]);
    truthCache.set(f.t, pts.map(([la, lo]) => sampleRadar(la, lo, f.t)));
    TUNE.k = k;
  }
  return truthCache.get(f.t)!;
};
const anchors: { hist: Frame[]; t0: number; obs: Map<number, (RadarSample | null)[]> }[] = [];
for (let a = 12; a < frames.length; a += 2) {
  const hist = frames.slice(a - 12, a + 1);
  const t0 = hist.at(-1)!.t;
  const obs = new Map<number, (RadarSample | null)[]>();
  for (const L of LEADS) {
    const f = byT.get(t0 + L * 60);
    if (f) obs.set(L, truth(f));
  }
  if (obs.size) anchors.push({ hist, t0, obs });
}

type Score = { hit: number; miss: number; fa: number };
const csi = (s: Score) => s.hit / (s.hit + s.miss + s.fa || 1);
const THR = [0.2, 0.3, 0.4, 0.5, 0.6];
const KS = [0.06, 0.12, 0.2, 0.3];

function run(k: number, persist: boolean) {
  TUNE.k = k;
  const sc: Record<string, Score> = {};
  for (const thr of THR) for (const L of LEADS) sc[`${thr}|${L}`] = { hit: 0, miss: 0, fa: 0 };
  for (const a of anchors) {
    _setFrames(a.hist, persist ? { vx: 0, vy: 0, kmh: 0, fromDeg: 0, ok: true, pairs: 0 } : null);
    for (const [L, obs] of a.obs) {
      const pred = pts.map(([la, lo]) => sampleRadar(la, lo, a.t0 + L * 60));
      for (const thr of THR) {
        const s = sc[`${thr}|${L}`];
        pred.forEach((p, i) => {
          const o = obs[i];
          if (!o || !p) return;
          const yes = p.prob >= thr;
          const was = o.rate >= 0.5;
          if (yes && was) s.hit++;
          else if (!yes && was) s.miss++;
          else if (yes && !was) s.fa++;
        });
      }
    }
  }
  return sc;
}

console.log(`\n${anchors.length} starttidspunkter x ${pts.length} punkter. CSI (1 = perfekt), regn = 0,5 mm/t+\n`);
console.log('spredning  graense |  10m   20m   30m   45m   60m   90m  | snit 10-45');
let best = { k: 0, thr: 0, avg: -1 };
for (const k of KS) {
  const sc = run(k, false);
  for (const thr of THR) {
    const row = LEADS.map((L) => csi(sc[`${thr}|${L}`]));
    const avg = (row[0] + row[1] + row[2] + row[3]) / 4;
    if (avg > best.avg) best = { k, thr, avg };
    console.log(`  ${k.toFixed(2)}      ${thr.toFixed(1)}   | ${row.map((v) => v.toFixed(2)).join('  ')}  | ${avg.toFixed(3)}`);
  }
}
const ps = run(best.k, true);
console.log(`\nBedst: spredning ${best.k}, risikograense ${best.thr} (snit CSI ${best.avg.toFixed(3)})`);
console.log(`Persistens (ingen bevaegelse) samme parametre: ${LEADS.map((L) => csi(ps[`${best.thr}|${L}`]).toFixed(2)).join('  ')}`);

TUNE.k = best.k;
_setFrames(frames.slice(-13), null, true);
_setFrames(frames.slice(-13), null, true);
console.log(`\nGenberegning med kortlag: ${_buildMs().total} ms (heraf bevaegelse ${_buildMs().motion} ms)`);
t = performance.now();
for (let i = 0; i < 10000; i++) sampleRadar(CENTER.lat + Math.random() * 0.05, CENTER.lon + Math.random() * 0.05, frames.at(-1)!.t + Math.random() * 5400);
console.log(`10.000 nowcast-opslag: ${(performance.now() - t).toFixed(1)} ms`);
console.log(`Hukommelse: ${(process.memoryUsage().rss / 1e6).toFixed(0)} MB RSS`);
process.exit(0);
