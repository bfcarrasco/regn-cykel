// Regn-cykel: tidspunkt for afgang, så du undgår regnbyger på cykelturen.
// Ingen eksterne npm-pakker. Kræver Node 20+.
import http from 'node:http';
import { readFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const env = process.env;

const CFG = {
  port: Number(env.PORT || 3000),
  speedKmh: Number(env.SPEED_KMH || 18),
  work: {
    name: env.WORK_NAME || 'Innovation Living',
    address: env.WORK_ADDRESS || 'Blommevej 38, 8930 Randers',
    lat: Number(env.WORK_LAT || 56.486993),
    lon: Number(env.WORK_LON || 10.055539),
  },
  home: {
    name: env.HOME_NAME || 'Hjem',
    address: env.HOME_ADDRESS || 'Hjem',
    lat: Number(env.HOME_LAT || 56.4607),
    lon: Number(env.HOME_LON || 10.0364),
  },
};

const UA = 'regn-cykel/1.0 (github.com/SolidDigitalDK)';
const WET_RATE = 0.5; // mm/t. Over dette tæller som regn
const HORIZON_MIN = 180; // hvor langt frem vi planlægger
const STEP_MIN = 5;

// ---------- små hjælpere ----------
const cache = new Map();
async function cached(key, ttlMs, fn) {
  const hit = cache.get(key);
  if (hit && Date.now() - hit.t < ttlMs) return hit.v;
  const v = await fn();
  cache.set(key, { t: Date.now(), v });
  return v;
}
const rad = (d) => (d * Math.PI) / 180;
function haversine(a, b) {
  const R = 6371000;
  const dLat = rad(b[0] - a[0]);
  const dLon = rad(b[1] - a[1]);
  const s = Math.sin(dLat / 2) ** 2 + Math.cos(rad(a[0])) * Math.cos(rad(b[0])) * Math.sin(dLon / 2) ** 2;
  return 2 * R * Math.asin(Math.sqrt(s));
}
function bearing(a, b) {
  const y = Math.sin(rad(b[1] - a[1])) * Math.cos(rad(b[0]));
  const x = Math.cos(rad(a[0])) * Math.sin(rad(b[0])) - Math.sin(rad(a[0])) * Math.cos(rad(b[0])) * Math.cos(rad(b[1] - a[1]));
  return ((Math.atan2(y, x) * 180) / Math.PI + 360) % 360;
}

// ---------- rute (cykelprofil, OSM) ----------
async function getRoute() {
  return cached('route', 12 * 3600e3, async () => {
    const { work, home } = CFG;
    const url = `https://routing.openstreetmap.de/routed-bike/route/v1/driving/${work.lon},${work.lat};${home.lon},${home.lat}?overview=full&geometries=geojson&steps=false`;
    try {
      const r = await fetch(url, { headers: { 'User-Agent': UA }, signal: AbortSignal.timeout(8000) });
      const j = await r.json();
      const coords = j.routes[0].geometry.coordinates.map(([lon, lat]) => [lat, lon]);
      return { coords, source: 'osm-bike' };
    } catch (e) {
      console.error('route fallback', e.message);
      return { coords: [[work.lat, work.lon], [home.lat, home.lon]], source: 'straight-line' };
    }
  });
}

function buildPath(coords) {
  const cum = [0];
  for (let i = 1; i < coords.length; i++) cum.push(cum[i - 1] + haversine(coords[i - 1], coords[i]));
  const total = cum[cum.length - 1];
  const at = (frac) => {
    const d = Math.min(Math.max(frac, 0), 1) * total;
    let i = 1;
    while (i < cum.length - 1 && cum[i] < d) i++;
    const seg = cum[i] - cum[i - 1] || 1;
    const k = (d - cum[i - 1]) / seg;
    return {
      lat: coords[i - 1][0] + (coords[i][0] - coords[i - 1][0]) * k,
      lon: coords[i - 1][1] + (coords[i][1] - coords[i - 1][1]) * k,
      bearing: bearing(coords[i - 1], coords[i]),
    };
  };
  return { total, at };
}

// ---------- vejr (Open-Meteo, 15-min nedbør baseret på DMI-modeller) ----------
async function getWeather(points) {
  const lat = points.map((p) => p.lat.toFixed(4)).join(',');
  const lon = points.map((p) => p.lon.toFixed(4)).join(',');
  return cached(`wx:${lat}:${lon}`, 4 * 60e3, async () => {
    const url =
      `https://api.open-meteo.com/v1/forecast?latitude=${lat}&longitude=${lon}` +
      `&minutely_15=precipitation&hourly=temperature_2m,apparent_temperature,wind_speed_10m,wind_direction_10m,wind_gusts_10m,precipitation_probability` +
      `&daily=sunrise,sunset&current=temperature_2m,wind_speed_10m,wind_direction_10m,wind_gusts_10m,precipitation` +
      `&wind_speed_unit=ms&timezone=Europe%2FCopenhagen&timeformat=unixtime&past_minutely_15=4&forecast_minutely_15=28&forecast_days=2`;
    const r = await fetch(url, { headers: { 'User-Agent': UA }, signal: AbortSignal.timeout(10000) });
    if (!r.ok) throw new Error(`open-meteo ${r.status}`);
    const j = await r.json();
    return Array.isArray(j) ? j : [j];
  });
}

// mm/t på et givent sted (indeks i vejrdata) og tidspunkt (unix-sek)
function rateAt(loc, t) {
  const times = loc.minutely_15.time;
  const vals = loc.minutely_15.precipitation;
  // værdien ved time[i] er summen af de foregående 15 min
  let i = Math.ceil((t - times[0]) / 900);
  i = Math.min(Math.max(i, 0), vals.length - 1);
  return (vals[i] || 0) * 4;
}
function rateOnRoute(locs, frac, t) {
  // locs er [start, midt, slut]
  const x = frac * 2;
  const i = Math.min(Math.floor(x), 1);
  const k = x - i;
  return rateAt(locs[i], t) * (1 - k) + rateAt(locs[i + 1], t) * k;
}
function hourlyAt(loc, key, t) {
  const times = loc.hourly.time;
  let best = 0;
  for (let i = 0; i < times.length; i++) if (Math.abs(times[i] - t) < Math.abs(times[best] - t)) best = i;
  return loc.hourly[key][best];
}

function segments(series, minRate = WET_RATE) {
  const out = [];
  let cur = null;
  for (const p of series) {
    if (p.rate >= minRate) {
      if (!cur) cur = { from: p.t, to: p.t + STEP_MIN * 60, peak: p.rate, mm: 0 };
      cur.to = p.t + STEP_MIN * 60;
      cur.peak = Math.max(cur.peak, p.rate);
      cur.mm += (p.rate * STEP_MIN) / 60;
    } else if (cur) {
      out.push(cur);
      cur = null;
    }
  }
  if (cur) out.push(cur);
  return out;
}

async function plan(dir, speedKmh) {
  const route = await getRoute();
  const forward = dir === 'to-work' ? [...route.coords].reverse() : [...route.coords]; // standard: arbejde -> hjem
  const p = buildPath(forward);
  const rideSec = (p.total / 1000 / speedKmh) * 3600;
  const pts = [p.at(0), p.at(0.5), p.at(1)];
  const locs = await getWeather(pts);
  const nowSec = Math.floor(Date.now() / 1000);
  const t0 = Math.ceil(nowSec / (STEP_MIN * 60)) * STEP_MIN * 60;

  const departures = [];
  for (let m = 0; m <= HORIZON_MIN; m += STEP_MIN) {
    const dep = t0 + m * 60;
    let mm = 0;
    let wetSec = 0;
    let peak = 0;
    const N = Math.max(4, Math.round(rideSec / 30));
    for (let k = 0; k < N; k++) {
      const f = (k + 0.5) / N;
      const r = rateOnRoute(locs, f, dep + f * rideSec);
      mm += (r * rideSec) / N / 3600;
      if (r >= WET_RATE) wetSec += rideSec / N;
      peak = Math.max(peak, r);
    }
    const mid = p.at(0.5);
    const ws = hourlyAt(locs[1], 'wind_speed_10m', dep);
    const wd = hourlyAt(locs[1], 'wind_direction_10m', dep);
    // medvind/modvind: positiv = modvind
    const head = ws * Math.cos(rad(wd - mid.bearing));
    departures.push({
      t: dep,
      mm: +mm.toFixed(2),
      wetMin: +(wetSec / 60).toFixed(1),
      peak: +peak.toFixed(1),
      status: mm < 0.15 ? 'dry' : mm < 0.8 ? 'light' : 'wet',
      headwind: +head.toFixed(1),
      wind: +ws.toFixed(1),
    });
  }

  // "huller" = sammenhængende tørre afgangstider
  const windows = [];
  let cur = null;
  for (const d of departures) {
    if (d.status === 'dry') {
      if (!cur) cur = { from: d.t, to: d.t, mm: d.mm };
      cur.to = d.t;
      cur.mm = Math.max(cur.mm, d.mm);
    } else if (cur) {
      windows.push(cur);
      cur = null;
    }
  }
  if (cur) windows.push(cur);
  const best = departures.reduce((a, b) => (b.mm < a.mm - 0.005 ? b : a), departures[0]);

  const timeline = (loc) => {
    const arr = [];
    for (let m = 0; m <= HORIZON_MIN + 60; m += STEP_MIN) {
      const t = t0 + m * 60;
      arr.push({ t, rate: +rateAt(loc, t).toFixed(2) });
    }
    return arr;
  };
  const startTl = timeline(locs[0]);
  const endTl = timeline(locs[2]);
  const cur0 = locs[1].current;
  const hourNow = (k) => hourlyAt(locs[1], k, nowSec);

  return {
    generatedAt: nowSec,
    direction: dir,
    speedKmh,
    from: dir === 'to-work' ? CFG.home : CFG.work,
    to: dir === 'to-work' ? CFG.work : CFG.home,
    route: { coords: forward, distanceKm: +(p.total / 1000).toFixed(2), rideMin: +(rideSec / 60).toFixed(1), source: route.source },
    now: {
      temp: cur0.temperature_2m,
      feels: hourNow('apparent_temperature'),
      wind: cur0.wind_speed_10m,
      gust: cur0.wind_gusts_10m,
      windDir: cur0.wind_direction_10m,
      precip: cur0.precipitation,
      rainProb: hourNow('precipitation_probability'),
    },
    sunset: locs[1].daily.sunset.find((s) => s > nowSec - 3600) ?? locs[1].daily.sunset[0],
    sunrise: locs[1].daily.sunrise.find((s) => s > nowSec - 3600) ?? locs[1].daily.sunrise[0],
    departures,
    windows,
    best,
    timelines: { start: startTl, end: endTl },
    showers: { start: segments(startTl), end: segments(endTl) },
    source: 'Open-Meteo (DMI HARMONIE/ECMWF), 15-min nedbør. Radarlag: RainViewer. Rute: OSM cykel.',
  };
}

// ---------- HTTP ----------
const MIME = { '.html': 'text/html; charset=utf-8', '.js': 'text/javascript', '.css': 'text/css', '.json': 'application/json', '.svg': 'image/svg+xml', '.png': 'image/png', '.webmanifest': 'application/manifest+json' };

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://x');
  try {
    if (url.pathname === '/health') {
      res.writeHead(200, { 'content-type': 'text/plain' });
      return res.end('ok');
    }
    if (url.pathname === '/api/config') {
      res.writeHead(200, { 'content-type': 'application/json' });
      return res.end(JSON.stringify({ work: CFG.work, home: CFG.home, speedKmh: CFG.speedKmh }));
    }
    if (url.pathname === '/api/plan') {
      const dir = url.searchParams.get('dir') === 'to-work' ? 'to-work' : 'to-home';
      const speed = Math.min(40, Math.max(8, Number(url.searchParams.get('speed')) || CFG.speedKmh));
      const data = await cached(`plan:${dir}:${speed}`, 60e3, () => plan(dir, speed));
      res.writeHead(200, { 'content-type': 'application/json', 'cache-control': 'no-store' });
      return res.end(JSON.stringify(data));
    }
    // statiske filer
    let rel = url.pathname === '/' ? '/index.html' : url.pathname;
    const file = path.normalize(path.join(__dirname, 'public', rel));
    if (!file.startsWith(path.join(__dirname, 'public'))) {
      res.writeHead(403);
      return res.end();
    }
    const buf = await readFile(file);
    res.writeHead(200, { 'content-type': MIME[path.extname(file)] || 'application/octet-stream' });
    res.end(buf);
  } catch (e) {
    if (e.code === 'ENOENT') {
      res.writeHead(404);
      return res.end('not found');
    }
    console.error(e);
    res.writeHead(502, { 'content-type': 'application/json' });
    res.end(JSON.stringify({ error: String(e.message || e) }));
  }
});

server.listen(CFG.port, '0.0.0.0', () => console.log(`regn-cykel kører på :${CFG.port}`));


