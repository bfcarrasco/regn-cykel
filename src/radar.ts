// DMI radar: hent composite (HDF5, 500 m, hvert 5. min), beregn skyernes bevægelse og lav nowcast.
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import path from 'node:path';
import h5wasm from 'h5wasm/node';
import { CFG, RADAR, RAIN } from './config.ts';
import { GRID, invMercY, mercY, toGrid } from './geo.ts';
import { encodePalettePng } from './png.ts';

const API = 'https://opendataapi.dmi.dk/v1/radardata';
const N = RADAR.halfSizePx * 2; // crop-størrelse (px)
const NODATA = 255;

// ---------- reflektivitet -> regn (Marshall-Palmer, Z = 200 R^1.6 som i filens metadata) ----------
const RATE = new Float32Array(256);
for (let raw = 0; raw < 256; raw++) {
  const dbz = raw * 0.5 - 32;
  if (raw === 0 || raw === NODATA || dbz < 8) RATE[raw] = 0;
  else RATE[raw] = Math.pow(Math.pow(10, dbz / 10) / 200, 1 / 1.6);
}

interface Frame {
  id: string;
  t: number; // unix sek
  scan: string;
  raw: Uint8Array; // N x N crop af rå DBZH-bytes
}

export interface Motion {
  vx: number; // crop-px pr. minut (øst +)
  vy: number; // crop-px pr. minut (syd +)
  kmh: number;
  fromDeg: number; // retning den kommer FRA (meteorologisk)
  ok: boolean;
  pairs: number;
}

interface Summed {
  rate: Float64Array;
  wet: Float64Array;
  valid: Float64Array;
}

// ---------- tilstand ----------
let c0 = 0; // crop-offset i fuldt grid
let r0 = 0;
let frames: Frame[] = [];
let motion: Motion = { vx: 0, vy: 0, kmh: 0, fromDeg: 0, ok: false, pairs: 0 };
let summed: Summed | null = null;
let pngs = new Map<string, Buffer>();
let layerList: { id: string; t: number; kind: 'obs' | 'fc' }[] = [];
let lastError = '';
let lastCheck = 0;
let bounds: [[number, number], [number, number]] = [[0, 0], [0, 0]];
let mapC = new Float32Array(0);
let mapR = new Float32Array(0);

export function initRadar(center: { lat: number; lon: number }): void {
  const [c, r] = toGrid(center.lat, center.lon);
  c0 = Math.round(c) - RADAR.halfSizePx;
  r0 = Math.round(r) - RADAR.halfSizePx;
  // Kortlag i Web Mercator: center +/- 105 km
  const dLat = 105 / 111.2;
  const dLon = 105 / (111.32 * Math.cos((center.lat * Math.PI) / 180));
  const S = center.lat - dLat;
  const Nn = center.lat + dLat;
  const W = center.lon - dLon;
  const E = center.lon + dLon;
  bounds = [[S, W], [Nn, E]];
  const P = RADAR.outPx;
  mapC = new Float32Array(P * P);
  mapR = new Float32Array(P * P);
  const yN = mercY(Nn);
  const yS = mercY(S);
  for (let j = 0; j < P; j++) {
    const lat = invMercY(yN - ((j + 0.5) / P) * (yN - yS));
    for (let i = 0; i < P; i++) {
      const lon = W + ((i + 0.5) / P) * (E - W);
      const [gc, gr] = toGrid(lat, lon);
      mapC[j * P + i] = gc - c0;
      mapR[j * P + i] = gr - r0;
    }
  }
}

// ---------- download + afkodning ----------
interface Item {
  id: string;
  t: number;
  scan: string;
  href: string;
}

async function listItems(limit: number): Promise<Item[]> {
  const r = await fetch(`${API}/collections/composite/items?limit=${limit}&sortorder=datetime,DESC`, {
    headers: { Accept: 'application/json', 'User-Agent': CFG.userAgent },
    signal: AbortSignal.timeout(10000),
  });
  if (!r.ok) throw new Error(`DMI items ${r.status}`);
  const j = (await r.json()) as { features: { id: string; properties: { datetime: string; scanType: string }; asset: { data: { href: string } } }[] };
  return j.features.map((f) => ({ id: f.id, t: Date.parse(f.properties.datetime) / 1000, scan: f.properties.scanType, href: f.asset.data.href }));
}

let h5ready: Promise<unknown> | null = null;
let workDir = '';

async function decode(item: Item): Promise<Frame> {
  const r = await fetch(item.href, { headers: { 'User-Agent': CFG.userAgent }, signal: AbortSignal.timeout(30000) });
  if (!r.ok) throw new Error(`DMI download ${r.status}`);
  const buf = new Uint8Array(await r.arrayBuffer());
  h5ready ??= h5wasm.ready;
  await h5ready;
  workDir ||= await mkdtemp(path.join(tmpdir(), 'radar-'));
  const file = path.join(workDir, `${item.id}`);
  await writeFile(file, buf);
  const f = new h5wasm.File(file, 'r');
  try {
    const ds = f.get('dataset1/data1/data') as { value: Uint8Array; shape: number[] };
    const full = ds.value;
    const [ny, nx] = ds.shape;
    if (nx !== GRID.nx || ny !== GRID.ny) throw new Error(`uventet radargrid ${nx}x${ny}`);
    const raw = new Uint8Array(N * N).fill(NODATA);
    for (let y = 0; y < N; y++) {
      const gy = r0 + y;
      if (gy < 0 || gy >= ny) continue;
      const cs = Math.max(0, -c0);
      const ce = Math.min(N, nx - c0);
      raw.set(full.subarray(gy * nx + c0 + cs, gy * nx + c0 + ce), y * N + cs);
    }
    return { id: item.id, t: item.t, scan: item.scan, raw };
  } finally {
    f.close();
    await rm(file, { force: true });
  }
}

// ---------- bevægelse (blok-matching på 2 km grid) ----------
const DS = 4; // nedsampling
const M = N / DS;

function downsample(raw: Uint8Array): Float32Array {
  // intensitet i dBZ over 10 (0..45), -1 = ingen data
  const out = new Float32Array(M * M);
  for (let y = 0; y < M; y++)
    for (let x = 0; x < M; x++) {
      let mx = 0;
      let bad = false;
      for (let dy = 0; dy < DS; dy++)
        for (let dx = 0; dx < DS; dx++) {
          const v = raw[(y * DS + dy) * N + x * DS + dx];
          if (v === NODATA) bad = true;
          else if (v > mx) mx = v;
        }
      out[y * M + x] = bad ? -1 : Math.min(45, Math.max(0, mx * 0.5 - 32 - 10));
    }
  return out;
}

function matchPair(a: Float32Array, b: Float32Array, dtMin: number): { dx: number; dy: number } | null {
  const S = Math.min(14, Math.ceil((2.2 * dtMin) / 2) + 2); // op til ~130 km/t
  let echoes = 0;
  for (let i = 0; i < b.length; i++) if (b[i] > 0) echoes++;
  if (echoes < 40) return null;
  const score = new Float64Array((2 * S + 1) ** 2).fill(Infinity);
  let best = Infinity;
  let bx = 0;
  let by = 0;
  for (let dy = -S; dy <= S; dy++)
    for (let dx = -S; dx <= S; dx++) {
      let sum = 0;
      let n = 0;
      for (let y = S; y < M - S; y++)
        for (let x = S; x < M - S; x++) {
          const vb = b[y * M + x];
          const va = a[(y - dy) * M + (x - dx)];
          if (vb < 0 || va < 0 || (vb === 0 && va === 0)) continue;
          sum += Math.abs(vb - va);
          n++;
        }
      if (n < 30) continue;
      const s = sum / n + 0.02 * Math.hypot(dx, dy); // lille præference for små flyt
      score[(dy + S) * (2 * S + 1) + dx + S] = s;
      if (s < best) {
        best = s;
        bx = dx;
        by = dy;
      }
    }
  if (!Number.isFinite(best)) return null;
  const at = (dx: number, dy: number) => score[(dy + S) * (2 * S + 1) + dx + S] ?? Infinity;
  const sub = (m: number, c: number, p: number) => (Number.isFinite(m) && Number.isFinite(p) && m + p - 2 * c > 0 ? (0.5 * (m - p)) / (m + p - 2 * c) : 0);
  const fx = Math.abs(bx) < S ? sub(at(bx - 1, by), best, at(bx + 1, by)) : 0;
  const fy = Math.abs(by) < S ? sub(at(bx, by - 1), best, at(bx, by + 1)) : 0;
  return { dx: bx + fx, dy: by + fy };
}

const median = (v: number[]) => {
  const s = [...v].sort((a, b) => a - b);
  return s.length % 2 ? s[(s.length - 1) / 2] : (s[s.length / 2 - 1] + s[s.length / 2]) / 2;
};

const dsCache = new Map<string, Float32Array>();

function estimateMotion(fr: Frame[]): Motion {
  // Par med samme scan-type 10 og 20 min fra hinanden (doppler og fuld rækkevidde skiftes hvert 5. min)
  const byT = new Map(fr.map((f) => [f.t, f]));
  const get = (f: Frame) => dsCache.get(f.id) ?? (dsCache.set(f.id, downsample(f.raw)), dsCache.get(f.id)!);
  for (const k of dsCache.keys()) if (!fr.some((f) => f.id === k)) dsCache.delete(k);
  const vx: number[] = [];
  const vy: number[] = [];
  for (const b of fr.slice(-3)) {
    for (const dtMin of [10, 20]) {
      const a = byT.get(b.t - dtMin * 60);
      if (!a || a.scan !== b.scan) continue;
      const m = matchPair(get(a), get(b), dtMin);
      if (!m) continue;
      vx.push((m.dx * DS) / dtMin);
      vy.push((m.dy * DS) / dtMin);
    }
  }
  if (!vx.length) return { vx: 0, vy: 0, kmh: 0, fromDeg: 0, ok: false, pairs: 0 };
  const mx = median(vx);
  const my = median(vy);
  const kmh = Math.hypot(mx, my) * 0.5 * 60;
  const toDeg = (Math.atan2(mx, -my) * 180) / Math.PI; // øst = +x, nord = -y
  return { vx: mx, vy: my, kmh, fromDeg: (toDeg + 180 + 360) % 360, ok: true, pairs: vx.length };
}

// ---------- summerede tabeller til hurtige boks-gennemsnit ----------
function buildSummed(raw: Uint8Array): Summed {
  const W = N + 1;
  const rate = new Float64Array(W * W);
  const wet = new Float64Array(W * W);
  const valid = new Float64Array(W * W);
  for (let y = 0; y < N; y++) {
    let sr = 0;
    let sw = 0;
    let sv = 0;
    for (let x = 0; x < N; x++) {
      const v = raw[y * N + x];
      if (v !== NODATA) {
        const r = RATE[v];
        sr += r;
        sw += r >= RAIN.wet ? 1 : 0;
        sv += 1;
      }
      const i = (y + 1) * W + x + 1;
      rate[i] = rate[i - W] + sr;
      wet[i] = wet[i - W] + sw;
      valid[i] = valid[i - W] + sv;
    }
  }
  return { rate, wet, valid };
}

function boxStats(s: Summed, cx: number, cy: number, rad: number) {
  const W = N + 1;
  const x0 = Math.max(0, Math.floor(cx - rad));
  const y0 = Math.max(0, Math.floor(cy - rad));
  const x1 = Math.min(N, Math.ceil(cx + rad + 1));
  const y1 = Math.min(N, Math.ceil(cy + rad + 1));
  if (x1 <= x0 || y1 <= y0) return null;
  const q = (a: Float64Array) => a[y1 * W + x1] - a[y0 * W + x1] - a[y1 * W + x0] + a[y0 * W + x0];
  const n = q(s.valid);
  const area = (x1 - x0) * (y1 - y0);
  if (n < area * 0.5) return null; // for meget uden radardækning
  return { rate: q(s.rate) / n, prob: q(s.wet) / n };
}

/** Justerbare parametre (fundet via backtest, se src/backtest.ts). */
export const TUNE = { base: 1, k: 0.12 };
/** Radius for usikkerhed (crop-px) som funktion af prognosetid. */
const spread = (leadMin: number) => TUNE.base + TUNE.k * Math.max(0, leadMin);

export interface RadarSample {
  rate: number; // mm/t
  prob: number; // 0..1 sandsynlighed for >= RAIN.wet
  lead: number; // minutter efter seneste radarbillede
}

/** Nowcast for et sted og tidspunkt (unix sek). null = ingen data/udenfor horisont. */
export function sampleRadar(lat: number, lon: number, t: number): RadarSample | null {
  const latest = frames.at(-1);
  if (!latest || !summed) return null;
  const lead = (t - latest.t) / 60;
  if (lead > RADAR.maxLeadMin) return null;
  const [gc, gr] = toGrid(lat, lon);
  const L = Math.max(0, lead);
  const st = boxStats(summed, gc - c0 - motion.vx * L, gr - r0 - motion.vy * L, spread(L));
  return st ? { rate: st.rate, prob: st.prob, lead } : null;
}

// ---------- kortlag ----------
const PALETTE: number[][] = [
  [0, 0, 0, 0],
  [165, 216, 255, 110], // 0.15-0.5 dryp
  [116, 192, 252, 160], // 0.5-1
  [56, 152, 236, 185], // 1-2
  [30, 100, 220, 205], // 2-4
  [250, 204, 21, 215], // 4-8
  [249, 115, 22, 225], // 8-16
  [220, 38, 38, 235], // 16-32
  [192, 38, 211, 245], // > 32
  [120, 130, 150, 45], // ingen radardækning
];
const BINS = [RAIN.show, 0.5, 1, 2, 4, 8, 16, 32];
const binOf = (r: number) => {
  let i = 0;
  while (i < BINS.length && r >= BINS[i]) i++;
  return i;
};

function renderObs(raw: Uint8Array): Buffer {
  const P = RADAR.outPx;
  const px = new Uint8Array(P * P);
  for (let k = 0; k < px.length; k++) {
    const c = Math.round(mapC[k]);
    const r = Math.round(mapR[k]);
    const v = c >= 0 && r >= 0 && c < N && r < N ? raw[r * N + c] : NODATA;
    px[k] = v === NODATA ? 9 : binOf(RATE[v]);
  }
  return encodePalettePng(P, P, px, PALETTE);
}

function renderForecast(s: Summed, lead: number): Buffer {
  // Samme beregning som boxStats, men uden objekter i den inderste løkke (ca. 5x hurtigere).
  const P = RADAR.outPx;
  const W = N + 1;
  const px = new Uint8Array(P * P);
  const ox = motion.vx * lead;
  const oy = motion.vy * lead;
  const rad = spread(lead);
  const { rate, valid } = s;
  for (let k = 0; k < px.length; k++) {
    const cx = mapC[k] - ox;
    const cy = mapR[k] - oy;
    const x0 = Math.max(0, Math.floor(cx - rad));
    const y0 = Math.max(0, Math.floor(cy - rad));
    const x1 = Math.min(N, Math.ceil(cx + rad + 1));
    const y1 = Math.min(N, Math.ceil(cy + rad + 1));
    if (x1 <= x0 || y1 <= y0) {
      px[k] = 9;
      continue;
    }
    const a = y1 * W;
    const b = y0 * W;
    const n = valid[a + x1] - valid[b + x1] - valid[a + x0] + valid[b + x0];
    if (n < (x1 - x0) * (y1 - y0) * 0.5) {
      px[k] = 9;
      continue;
    }
    const r = (rate[a + x1] - rate[b + x1] - rate[a + x0] + rate[b + x0]) / n;
    px[k] = r < BINS[0] ? 0 : binOf(r);
  }
  return encodePalettePng(P, P, px, PALETTE);
}

let forced: Motion | null = null;

function rebuild(render = true): void {
  const latest = frames.at(-1)!;
  const t0 = performance.now();
  motion = forced ?? estimateMotion(frames);
  const t1 = performance.now();
  summed = buildSummed(latest.raw);
  if (!render) return;
  const nextPngs = new Map<string, Buffer>();
  const list: typeof layerList = [];
  for (const f of frames) {
    const id = `obs-${f.t}`;
    nextPngs.set(id, pngs.get(id) ?? renderObs(f.raw));
    list.push({ id, t: f.t, kind: 'obs' });
  }
  for (let lead = 5; lead <= 90; lead += 5) {
    const id = `fc-${latest.t}-${lead}`;
    nextPngs.set(id, renderForecast(summed, lead));
    list.push({ id, t: latest.t + lead * 60, kind: 'fc' });
  }
  pngs = nextPngs;
  layerList = list;
  lastBuildMs = { motion: Math.round(t1 - t0), total: Math.round(performance.now() - t0) };
  if (!quiet) console.log(`[radar] ${new Date(latest.t * 1000).toISOString()} motion ${motion.ok ? `${motion.kmh.toFixed(0)} km/t fra ${motion.fromDeg.toFixed(0)}°` : 'ukendt'} (${motion.pairs} par), bevægelse ${lastBuildMs.motion} ms, i alt ${lastBuildMs.total} ms`);
}
let quiet = false;
let lastBuildMs = { motion: 0, total: 0 };

/** Hent nye radarbilleder. Returnerer true hvis noget ændrede sig. */
export async function refreshRadar(): Promise<boolean> {
  lastCheck = Date.now();
  try {
    // Kun de nyeste RADAR.frames billeder er ønsket; hent dem vi ikke allerede har.
    const wanted = (await listItems(RADAR.frames)).reverse();
    const have = new Set(frames.map((f) => f.id));
    const missing = wanted.filter((i) => !have.has(i.id));
    if (!missing.length) return false;
    const got: Frame[] = [];
    for (let i = 0; i < missing.length; i += 4) {
      const res = await Promise.allSettled(missing.slice(i, i + 4).map(decode));
      for (const r of res) if (r.status === 'fulfilled') got.push(r.value);
        else console.error('[radar] decode', r.reason);
    }
    if (!got.length) return false;
    frames = [...frames, ...got].sort((a, b) => a.t - b.t).slice(-RADAR.frames);
    rebuild();
    lastError = '';
    return true;
  } catch (e) {
    lastError = String((e as Error).message || e);
    console.error('[radar]', lastError);
    return false;
  }
}

export function radarMeta() {
  const latest = frames.at(-1);
  return {
    ok: !!latest,
    latest: latest?.t ?? null,
    checked: Math.floor(lastCheck / 1000),
    error: lastError || null,
    motion,
    bounds,
    layers: layerList.map((l) => ({ ...l, url: `/radar/${l.id}.png` })),
  };
}

export const radarPng = (id: string) => pngs.get(id);

/** Til test (backtest): brug egne frames og evt. tvungen bevægelse. */
export function _setFrames(f: Frame[], force: Motion | null = null, render = false): Motion {
  forced = force;
  quiet = true;
  frames = f;
  rebuild(render);
  forced = null;
  return motion;
}
export const _buildMs = () => lastBuildMs;
export type { Frame };
export const _decode = decode;
export const _list = listItems;
