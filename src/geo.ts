// Geo-hjælpere: afstande, ruter og DMI's stereografiske radarprojektion.
const D2R = Math.PI / 180;
export type LatLon = [number, number];

export function haversine(a: LatLon, b: LatLon): number {
  const dLat = (b[0] - a[0]) * D2R;
  const dLon = (b[1] - a[1]) * D2R;
  const s = Math.sin(dLat / 2) ** 2 + Math.cos(a[0] * D2R) * Math.cos(b[0] * D2R) * Math.sin(dLon / 2) ** 2;
  return 2 * 6371000 * Math.asin(Math.sqrt(s));
}

export function bearing(a: LatLon, b: LatLon): number {
  const y = Math.sin((b[1] - a[1]) * D2R) * Math.cos(b[0] * D2R);
  const x = Math.cos(a[0] * D2R) * Math.sin(b[0] * D2R) - Math.sin(a[0] * D2R) * Math.cos(b[0] * D2R) * Math.cos((b[1] - a[1]) * D2R);
  return (Math.atan2(y, x) / D2R + 360) % 360;
}

export interface PathPoint {
  lat: number;
  lon: number;
  bearing: number;
}

/** Interpolér position langs en polyline ud fra andel af distancen (0..1). */
export function makePath(coords: LatLon[]) {
  const cum = [0];
  for (let i = 1; i < coords.length; i++) cum.push(cum[i - 1] + haversine(coords[i - 1], coords[i]));
  const total = cum[cum.length - 1] || 1;
  const at = (frac: number): PathPoint => {
    const d = Math.min(Math.max(frac, 0), 1) * total;
    let lo = 1;
    let hi = cum.length - 1;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (cum[mid] < d) lo = mid + 1;
      else hi = mid;
    }
    const i = Math.max(1, lo);
    const seg = cum[i] - cum[i - 1] || 1;
    const k = (d - cum[i - 1]) / seg;
    const a = coords[i - 1];
    const b = coords[i];
    return { lat: a[0] + (b[0] - a[0]) * k, lon: a[1] + (b[1] - a[1]) * k, bearing: bearing(a, b) };
  };
  return { total, at };
}

// DMI composite: +proj=stere +ellps=WGS84 +lat_0=56 +lon_0=10.5666, 500 m, UL-pixelcenter = (60N, 3E).
// Skrå ellipsoidisk stereografisk (Snyder 1987, s. 160). Verificeret mod alle fire hjørner i filen.
const A = 6378137;
const F = 1 / 298.257223563;
const E = Math.sqrt(2 * F - F * F);
const LAT0 = 56 * D2R;
const LON0 = 10.5666 * D2R;
const chiOf = (p: number) => 2 * Math.atan(Math.tan(Math.PI / 4 + p / 2) * Math.pow((1 - E * Math.sin(p)) / (1 + E * Math.sin(p)), E / 2)) - Math.PI / 2;
const CHI1 = chiOf(LAT0);
const M1 = Math.cos(LAT0) / Math.sqrt(1 - E * E * Math.sin(LAT0) ** 2);

export function stereo(lat: number, lon: number): [number, number] {
  const chi = chiOf(lat * D2R);
  const l = lon * D2R - LON0;
  const k = (2 * A * M1) / (Math.cos(CHI1) * (1 + Math.sin(CHI1) * Math.sin(chi) + Math.cos(CHI1) * Math.cos(chi) * Math.cos(l)));
  return [k * Math.cos(chi) * Math.sin(l), k * (Math.cos(CHI1) * Math.sin(chi) - Math.sin(CHI1) * Math.cos(chi) * Math.cos(l))];
}

const [X0, Y0] = stereo(60, 3);
export const GRID = { nx: 1984, ny: 1728, res: 500 };

/** lat/lon -> (kolonne, række) i DMI's fulde composite-grid (flydende). */
export function toGrid(lat: number, lon: number): [number, number] {
  const [x, y] = stereo(lat, lon);
  return [(x - X0) / GRID.res, (Y0 - y) / GRID.res];
}

// Web Mercator (til kortlaget)
export const mercY = (lat: number) => Math.log(Math.tan(Math.PI / 4 + (lat * D2R) / 2));
export const invMercY = (y: number) => (2 * Math.atan(Math.exp(y)) - Math.PI / 2) / D2R;
