// Tegner PNG-app-ikoner (regndråbe med flueben) uden afhængigheder. Kør: node scripts/icons.ts
import { writeFileSync } from 'node:fs';
import { encodePalettePng } from '../src/png.ts';

const cubic = (p0: number[], p1: number[], p2: number[], p3: number[], n: number) =>
  Array.from({ length: n }, (_, i) => {
    const t = i / (n - 1), u = 1 - t;
    return [0, 1].map((k) => u * u * u * p0[k] + 3 * u * u * t * p1[k] + 3 * u * t * t * p2[k] + t * t * t * p3[k]);
  });
// Dråbe (samme form som icon.svg)
const poly = [
  ...cubic([32, 9], [24, 21], [16, 29.5], [16, 39], 40),
  ...Array.from({ length: 60 }, (_, i) => { const a = Math.PI - (i / 59) * Math.PI; return [32 + 16 * Math.cos(a), 39 + 16 * Math.sin(a)]; }),
  ...cubic([48, 39], [48, 29.5], [40, 21], [32, 9], 40),
];
const inDrop = (x: number, y: number) => {
  let c = false;
  for (let i = 0, j = poly.length - 1; i < poly.length; j = i++) {
    const [xi, yi] = poly[i], [xj, yj] = poly[j];
    if (yi > y !== yj > y && x < ((xj - xi) * (y - yi)) / (yj - yi) + xi) c = !c;
  }
  return c;
};
const segD = (x: number, y: number, a: number[], b: number[]) => {
  const dx = b[0] - a[0], dy = b[1] - a[1];
  const t = Math.max(0, Math.min(1, ((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy)));
  return Math.hypot(x - a[0] - t * dx, y - a[1] - t * dy);
};
const inCheck = (x: number, y: number) => Math.min(segD(x, y, [24.5, 40.5], [30, 46]), segD(x, y, [30, 46], [40.5, 34.5])) <= 2.25;

const BG = [15, 42, 68], DROP = [56, 189, 248], CHECK = [11, 18, 32];
for (const size of [192, 512]) {
  const SS = 3, L = 12;
  const pal: number[][] = [], idx = new Map<string, number>(), px = new Uint8Array(size * size);
  for (let py = 0; py < size; py++)
    for (let qx = 0; qx < size; qx++) {
      let d = 0, c = 0;
      for (let sy = 0; sy < SS; sy++)
        for (let sx = 0; sx < SS; sx++) {
          const X = (((qx + (sx + 0.5) / SS) / size) * 64 - 6.4) / 0.8; // maskable: 80 % sikker zone
          const Y = (((py + (sy + 0.5) / SS) / size) * 64 - 6.4) / 0.8;
          if (inCheck(X, Y) && inDrop(X, Y)) c++;
          else if (inDrop(X, Y)) d++;
        }
      const a1 = Math.round(((d + c) / (SS * SS)) * L) / L, a2 = Math.round((c / (SS * SS)) * L) / L;
      const rgb = [0, 1, 2].map((k) => Math.round(BG[k] * (1 - a1) + DROP[k] * (a1 - a2) + CHECK[k] * a2));
      const key = rgb.join(',');
      if (!idx.has(key)) { idx.set(key, pal.length); pal.push([...rgb, 255]); }
      px[py * size + qx] = idx.get(key)!;
    }
  if (pal.length > 256) throw new Error('for mange farver');
  writeFileSync(`public/icons/icon-${size}.png`, encodePalettePng(size, size, px, pal));
  console.log(`icon-${size}.png: ${pal.length} farver`);
}
