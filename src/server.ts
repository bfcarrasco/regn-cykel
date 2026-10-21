// HTTP-server: statiske filer (forkomprimeret i hukommelsen), API og radarlag.
import { createHash } from 'node:crypto';
import http from 'node:http';
import { readdir, readFile } from 'node:fs/promises';
import path from 'node:path';
import { brotliCompressSync, constants as zc, gzipSync } from 'node:zlib';
import { CFG } from './config.ts';
import { plan, type Dir } from './plan.ts';
import { initRadar, radarMeta, radarPng, refreshRadar } from './radar.ts';
import { getRoute } from './route.ts';

const PUBLIC = path.join(import.meta.dirname, '..', 'public');
const MIME: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json',
  '.webmanifest': 'application/manifest+json',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
};
const COMPRESSIBLE = new Set(['.html', '.js', '.css', '.json', '.webmanifest', '.svg']);

interface Asset {
  body: Buffer;
  br?: Buffer;
  gz?: Buffer;
  etag: string;
  type: string;
  immutable: boolean;
}
const assets = new Map<string, Asset>();

async function loadAssets(dir = PUBLIC, prefix = ''): Promise<void> {
  for (const e of await readdir(dir, { withFileTypes: true })) {
    const full = path.join(dir, e.name);
    const url = `${prefix}/${e.name}`;
    if (e.isDirectory()) {
      await loadAssets(full, url);
      continue;
    }
    const body = await readFile(full);
    const ext = path.extname(e.name);
    const a: Asset = {
      body,
      etag: `"${createHash('sha1').update(body).digest('base64url').slice(0, 16)}"`,
      type: MIME[ext] || 'application/octet-stream',
      immutable: url.startsWith('/vendor/') || url.startsWith('/icons/'),
    };
    if (COMPRESSIBLE.has(ext) && body.length > 512) {
      a.br = brotliCompressSync(body, { params: { [zc.BROTLI_PARAM_QUALITY]: 11 } });
      a.gz = gzipSync(body, { level: 9 });
    }
    assets.set(url, a);
  }
}

const SEC_HEADERS = {
  'X-Content-Type-Options': 'nosniff',
  'Referrer-Policy': 'strict-origin-when-cross-origin',
  'Content-Security-Policy':
    "default-src 'self'; img-src 'self' data: https://*.tile.openstreetmap.org https://tile.openstreetmap.org; style-src 'self' 'unsafe-inline'; script-src 'self'; connect-src 'self'; manifest-src 'self'",
};

function send(req: http.IncomingMessage, res: http.ServerResponse, status: number, body: Buffer | string, type: string, extra: Record<string, string> = {}): void {
  let buf = typeof body === 'string' ? Buffer.from(body) : body;
  const headers: Record<string, string | number> = { 'Content-Type': type, ...SEC_HEADERS, ...extra };
  const ae = String(req.headers['accept-encoding'] || '');
  if (buf.length > 1024 && /json|text/.test(type)) {
    if (ae.includes('br')) {
      buf = brotliCompressSync(buf, { params: { [zc.BROTLI_PARAM_QUALITY]: 5 } });
      headers['Content-Encoding'] = 'br';
    } else if (ae.includes('gzip')) {
      buf = gzipSync(buf, { level: 6 });
      headers['Content-Encoding'] = 'gzip';
    }
    headers.Vary = 'Accept-Encoding';
  }
  headers['Content-Length'] = buf.length;
  res.writeHead(status, headers);
  res.end(req.method === 'HEAD' ? undefined : buf);
}

// Planer caches pr. (retning, fart, radarbillede) i 60 sek.
const planCache = new Map<string, { t: number; json: string }>();
async function planJson(dir: Dir, speed: number): Promise<string> {
  const key = `${dir}|${speed}|${radarMeta().latest}`;
  const hit = planCache.get(key);
  if (hit && Date.now() - hit.t < 60e3) return hit.json;
  const json = JSON.stringify(await plan(dir, speed));
  if (planCache.size > 50) planCache.clear();
  planCache.set(key, { t: Date.now(), json });
  return json;
}

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url || '/', 'http://x');
  const p = url.pathname;
  try {
    if (p === '/health') {
      const m = radarMeta();
      const age = m.latest ? Math.round(Date.now() / 1000 - m.latest) : null;
      return send(req, res, 200, JSON.stringify({ ok: true, radarAgeSec: age, radarError: m.error }), 'application/json', { 'Cache-Control': 'no-store' });
    }
    if (p === '/api/plan') {
      const dir: Dir = url.searchParams.get('dir') === 'to-work' ? 'to-work' : 'to-home';
      const speed = Math.round(Math.min(40, Math.max(8, Number(url.searchParams.get('speed')) || CFG.speedKmh)));
      return send(req, res, 200, await planJson(dir, speed), 'application/json', { 'Cache-Control': 'no-store' });
    }
    if (p === '/api/radar') return send(req, res, 200, JSON.stringify(radarMeta()), 'application/json', { 'Cache-Control': 'no-store' });
    const rm = p.match(/^\/radar\/([\w-]+)\.png$/);
    if (rm) {
      const png = radarPng(rm[1]);
      if (!png) return send(req, res, 404, 'not found', 'text/plain');
      return send(req, res, 200, png, 'image/png', { 'Cache-Control': 'public, max-age=86400, immutable' });
    }
    // statiske filer
    const a = assets.get(p === '/' ? '/index.html' : p);
    if (!a) return send(req, res, 404, 'not found', 'text/plain');
    if (req.headers['if-none-match'] === a.etag) {
      res.writeHead(304, { ETag: a.etag });
      return res.end();
    }
    const ae = String(req.headers['accept-encoding'] || '');
    const [body, enc] = a.br && ae.includes('br') ? [a.br, 'br'] : a.gz && ae.includes('gzip') ? [a.gz, 'gzip'] : [a.body, ''];
    const headers: Record<string, string | number> = {
      'Content-Type': a.type,
      'Content-Length': body.length,
      ETag: a.etag,
      'Cache-Control': a.immutable ? 'public, max-age=604800, immutable' : 'no-cache',
      Vary: 'Accept-Encoding',
      ...SEC_HEADERS,
    };
    if (enc) headers['Content-Encoding'] = enc;
    res.writeHead(200, headers);
    res.end(req.method === 'HEAD' ? undefined : body);
  } catch (e) {
    console.error(e);
    send(req, res, 502, JSON.stringify({ error: String((e as Error).message || e) }), 'application/json');
  }
});

await loadAssets();
initRadar({ lat: (CFG.work.lat + CFG.home.lat) / 2, lon: (CFG.work.lon + CFG.home.lon) / 2 });
server.listen(CFG.port, '0.0.0.0', () => console.log(`regn-cykel kører på :${CFG.port}`));

// Baggrund: rute + radar. Tjek for nyt radarbillede hvert minut.
getRoute().catch(() => {});
let busy = false;
const tick = async () => {
  if (busy) return;
  busy = true;
  try {
    if (await refreshRadar()) planCache.clear();
  } finally {
    busy = false;
  }
};
tick();
setInterval(tick, 60e3).unref();

for (const sig of ['SIGTERM', 'SIGINT'] as const) process.on(sig, () => server.close(() => process.exit(0)));
