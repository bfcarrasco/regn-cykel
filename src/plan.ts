// Beregn den bedste afgangstid: radar-nowcast (0-2 t) blandet med DMI HARMONIE.
import { CFG, PLAN, RAIN } from './config.ts';
import { makePath, type LatLon } from './geo.ts';
import { getModel, hourly, modelRate, type ModelLoc } from './model.ts';
import { radarMeta, sampleRadar } from './radar.ts';
import { getRoute } from './route.ts';

export type Dir = 'to-home' | 'to-work';
const STEP = PLAN.stepMin * 60;

/** Vægt på radar vs. model som funktion af minutter efter seneste radarbillede. */
const radarWeight = (lead: number) => (lead <= 40 ? 1 : lead >= 120 ? 0 : 1 - (lead - 40) / 80);

interface Rain {
  rate: number;
  prob: number;
  w: number; // radar-andel
}

function rainAt(locs: ModelLoc[], frac: number, lat: number, lon: number, t: number): Rain {
  // model: interpolér mellem start/midt/slut
  const x = Math.min(Math.max(frac, 0), 1) * 2;
  const i = Math.min(Math.floor(x), 1);
  const k = x - i;
  const mRate = modelRate(locs[i], t) * (1 - k) + modelRate(locs[i + 1], t) * k;
  const mProb = (hourly(locs[i], 'precipitation_probability', t) * (1 - k) + hourly(locs[i + 1], 'precipitation_probability', t) * k) / 100;
  const r = sampleRadar(lat, lon, t);
  if (!r) return { rate: mRate, prob: mProb, w: 0 };
  const w = radarWeight(r.lead);
  return { rate: w * r.rate + (1 - w) * mRate, prob: w * r.prob + (1 - w) * mProb, w };
}

export async function plan(dir: Dir, speedKmh: number) {
  const route = await getRoute();
  const coords: LatLon[] = dir === 'to-work' ? [...route.coords].reverse() : route.coords;
  const from = dir === 'to-work' ? CFG.home : CFG.work;
  const to = dir === 'to-work' ? CFG.work : CFG.home;
  const path = makePath(coords);
  const rideSec = (path.total / 1000 / speedKmh) * 3600;
  const locs = await getModel([path.at(0), path.at(0.5), path.at(1)]);

  // Prøvepunkter langs ruten (ca. hvert 30. sekund)
  const K = Math.max(8, Math.ceil(rideSec / 30));
  const pts = Array.from({ length: K }, (_, j) => {
    const f = (j + 0.5) / K;
    return { f, ...path.at(f) };
  });
  // gennemsnitlig kurs (til mod-/medvind)
  let cb = 0;
  let sb = 0;
  for (const p of pts) {
    cb += Math.cos((p.bearing * Math.PI) / 180);
    sb += Math.sin((p.bearing * Math.PI) / 180);
  }
  cb /= K;
  sb /= K;

  const now = Math.floor(Date.now() / 1000);
  const t0 = Math.ceil(now / STEP) * STEP;
  const dt = rideSec / K;

  const departures = [];
  for (let m = 0; m <= PLAN.horizonMin; m += PLAN.stepMin) {
    const dep = t0 + m * 60;
    let mm = 0;
    let wetSec = 0;
    let risk = 0;
    let wSum = 0;
    const profile: number[] = [];
    for (const p of pts) {
      const r = rainAt(locs, p.f, p.lat, p.lon, dep + p.f * rideSec);
      mm += (r.rate * dt) / 3600;
      if (r.rate >= RAIN.wet) wetSec += dt;
      risk = Math.max(risk, r.prob);
      wSum += r.w;
      profile.push(Math.round(r.rate * 100) / 100);
    }
    const ws = hourly(locs[1], 'wind_speed_10m', dep);
    const wd = (hourly(locs[1], 'wind_direction_10m', dep) * Math.PI) / 180;
    const headwind = ws * (Math.cos(wd) * cb + Math.sin(wd) * sb); // + = modvind
    // tørt = næsten ingen regn OG lav risiko. vådt = mindst 0,5 mm på turen. Ellers "lidt".
    const status = mm < 0.1 && risk < 0.3 ? 'dry' : mm >= 0.5 ? 'wet' : 'light';
    departures.push({
      t: dep,
      mm: Math.round(mm * 100) / 100,
      wetMin: Math.round(wetSec / 6) / 10,
      risk: Math.round(risk * 100),
      status,
      radarShare: Math.round((wSum / K) * 100),
      headwind: Math.round(headwind * 10) / 10,
      wind: Math.round(ws * 10) / 10,
      gust: Math.round(hourly(locs[1], 'wind_gusts_10m', dep) * 10) / 10,
      temp: Math.round(hourly(locs[1], 'temperature_2m', dep) * 10) / 10,
      feels: Math.round(hourly(locs[1], 'apparent_temperature', dep) * 10) / 10,
      profile,
    });
  }

  // Tørre huller = sammenhængende tørre afgange
  const windows: { from: number; to: number }[] = [];
  for (const d of departures) {
    const last = windows.at(-1);
    if (d.status !== 'dry') continue;
    if (last && last.to === d.t - STEP) last.to = d.t;
    else windows.push({ from: d.t, to: d.t });
  }
  const best = departures.reduce((a, b) => (b.mm + b.risk / 400 < a.mm + a.risk / 400 - 0.005 ? b : a));

  // Regn ved start og slut de næste 3 timer
  const placeTimeline = (frac: number) => {
    const p = path.at(frac);
    const out = [];
    for (let m = 0; m <= PLAN.horizonMin; m += PLAN.stepMin) {
      const t = t0 + m * 60;
      const r = rainAt(locs, frac, p.lat, p.lon, t);
      out.push({ t, rate: Math.round(r.rate * 100) / 100, prob: Math.round(r.prob * 100) });
    }
    return out;
  };
  const nowAtStart = rainAt(locs, 0, path.at(0).lat, path.at(0).lon, now);
  const c = locs[1].current;
  const radar = radarMeta();

  return {
    generatedAt: now,
    direction: dir,
    speedKmh,
    from,
    to,
    route: { coords: coords.map(([a, b]) => [Math.round(a * 1e5) / 1e5, Math.round(b * 1e5) / 1e5]), distanceKm: Math.round(path.total / 10) / 100, rideMin: Math.round(rideSec / 6) / 10, source: route.source },
    now: {
      rainRate: Math.round(nowAtStart.rate * 100) / 100,
      temp: c.temperature_2m,
      feels: c.apparent_temperature,
      wind: c.wind_speed_10m,
      gust: c.wind_gusts_10m,
      windDir: c.wind_direction_10m,
    },
    sun: {
      sunset: locs[1].daily.sunset.find((s) => s > now - 3 * 3600) ?? locs[1].daily.sunset[0],
      sunrise: locs[1].daily.sunrise.find((s) => s > now - 3 * 3600) ?? locs[1].daily.sunrise[0],
    },
    departures,
    windows,
    best: best.t,
    places: { start: placeTimeline(0), end: placeTimeline(1) },
    radar: { latest: radar.latest, motion: radar.motion, ok: radar.ok },
    thresholds: RAIN,
  };
}
