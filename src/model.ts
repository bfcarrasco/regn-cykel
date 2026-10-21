// DMI HARMONIE (via Open-Meteo, model "dmi_seamless"): nedbør pr. 15 min, vind, temperatur, sol.
import { CFG } from './config.ts';

export interface ModelLoc {
  m15: { time: number[]; precipitation: number[] };
  hourly: {
    time: number[];
    precipitation_probability: (number | null)[];
    temperature_2m: number[];
    apparent_temperature: number[];
    wind_speed_10m: number[];
    wind_direction_10m: number[];
    wind_gusts_10m: number[];
  };
  daily: { sunrise: number[]; sunset: number[] };
  current: { time: number; temperature_2m: number; apparent_temperature: number; wind_speed_10m: number; wind_direction_10m: number; wind_gusts_10m: number; precipitation: number; weather_code: number };
}

let cache: { key: string; t: number; data: ModelLoc[] } | null = null;

export async function getModel(points: { lat: number; lon: number }[]): Promise<ModelLoc[]> {
  const lat = points.map((p) => p.lat.toFixed(3)).join(',');
  const lon = points.map((p) => p.lon.toFixed(3)).join(',');
  const key = `${lat}|${lon}`;
  if (cache && cache.key === key && Date.now() - cache.t < 5 * 60e3) return cache.data;
  const url =
    `https://api.open-meteo.com/v1/forecast?latitude=${lat}&longitude=${lon}&models=dmi_seamless` +
    `&minutely_15=precipitation` +
    `&hourly=precipitation_probability,temperature_2m,apparent_temperature,wind_speed_10m,wind_direction_10m,wind_gusts_10m` +
    `&daily=sunrise,sunset&current=temperature_2m,apparent_temperature,wind_speed_10m,wind_direction_10m,wind_gusts_10m,precipitation,weather_code` +
    `&wind_speed_unit=ms&timeformat=unixtime&timezone=Europe%2FCopenhagen&past_minutely_15=2&forecast_minutely_15=24&forecast_days=2`;
  try {
    const r = await fetch(url, { headers: { 'User-Agent': CFG.userAgent }, signal: AbortSignal.timeout(10000) });
    if (!r.ok) throw new Error(`open-meteo ${r.status}`);
    const j = (await r.json()) as any;
    const arr = (Array.isArray(j) ? j : [j]).map((x: any) => ({ ...x, m15: x.minutely_15 })) as ModelLoc[];
    cache = { key, t: Date.now(), data: arr };
    return arr;
  } catch (e) {
    if (cache && cache.key === key) return cache.data; // brug gammel data hellere end ingen
    throw e;
  }
}

/** Model-nedbør i mm/t ved tidspunkt t. Værdien ved time[i] er summen af de foregående 15 min. */
export function modelRate(loc: ModelLoc, t: number): number {
  const { time, precipitation } = loc.m15;
  const i = Math.min(Math.max(Math.ceil((t - time[0]) / 900), 0), time.length - 1);
  return (precipitation[i] ?? 0) * 4;
}

export function hourly<K extends keyof ModelLoc['hourly']>(loc: ModelLoc, key: K, t: number): number {
  const times = loc.hourly.time;
  const i = Math.min(Math.max(Math.floor((t - times[0]) / 3600), 0), times.length - 1);
  return Number(loc.hourly[key][i] ?? 0);
}
