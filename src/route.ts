// Cykelrute via OSM (routing.openstreetmap.de, cykelprofil). Hentes én gang og caches.
import { CFG, type Place } from './config.ts';
import type { LatLon } from './geo.ts';

export interface Route {
  coords: LatLon[]; // arbejde -> hjem
  source: 'osm-bike' | 'straight-line';
}

let cached: { t: number; route: Route } | null = null;

export async function getRoute(from: Place = CFG.work, to: Place = CFG.home): Promise<Route> {
  if (cached && (cached.route.source === 'osm-bike' ? Date.now() - cached.t < 24 * 3600e3 : Date.now() - cached.t < 10 * 60e3)) return cached.route;
  const url = `https://routing.openstreetmap.de/routed-bike/route/v1/driving/${from.lon},${from.lat};${to.lon},${to.lat}?overview=full&geometries=geojson`;
  let route: Route;
  try {
    const r = await fetch(url, { headers: { 'User-Agent': CFG.userAgent }, signal: AbortSignal.timeout(8000) });
    const j = (await r.json()) as { routes: { geometry: { coordinates: [number, number][] } }[] };
    route = { coords: j.routes[0].geometry.coordinates.map(([lon, lat]) => [lat, lon] as LatLon), source: 'osm-bike' };
  } catch (e) {
    console.error('[route] fallback', (e as Error).message);
    route = { coords: [[from.lat, from.lon], [to.lat, to.lon]], source: 'straight-line' };
  }
  cached = { t: Date.now(), route };
  return route;
}
