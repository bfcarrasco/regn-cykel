'use strict';
/* Regn·cykel – frontend. Ingen build-step, kun Leaflet. */
const $ = (id) => document.getElementById(id);
const TZ = 'Europe/Copenhagen';
const fHM = new Intl.DateTimeFormat('da-DK', { hour: '2-digit', minute: '2-digit', timeZone: TZ });
const hm = (t) => fHM.format(new Date(t * 1000));
const nowS = () => Date.now() / 1000;
const n1 = (v) => (Math.round(v * 10) / 10).toLocaleString('da-DK');
const COMPASS = ['N', 'NØ', 'Ø', 'SØ', 'S', 'SV', 'V', 'NV'];
const compass = (deg) => COMPASS[Math.round(((deg % 360) + 360) % 360 / 45) % 8];

const RATE_BINS = [0.15, 0.5, 1, 2, 4, 8, 16];
const RATE_COLORS = ['#a5d8ff', '#74c0fc', '#3898ec', '#1e64dc', '#facc15', '#f97316', '#dc2626'];
function rateColor(r, dry = '#22c55e') {
  if (r < RATE_BINS[0]) return dry;
  let i = 0;
  while (i < RATE_BINS.length - 1 && r >= RATE_BINS[i + 1]) i++;
  return RATE_COLORS[i];
}
const wetWord = (mm) => (mm < 0.1 ? 'tørt' : mm < 0.3 ? 'et par dråber' : mm < 1 ? 'let våd' : mm < 3 ? 'våd' : 'gennemblødt');
const mmText = (mm) => (mm < 0.05 ? '0 mm' : `${n1(mm)} mm`);
/** Kort beskrivelse af en afgang: mm hvis det regner, ellers risiko. */
const depText = (d) => (d.mm >= 0.1 ? `${wetWord(d.mm)} (${mmText(d.mm)})` : d.risk >= 30 ? `${d.risk} % risiko for regn` : 'tørt');

// ---------- tilstand ----------
const S = {
  dir: initialDir(),
  speed: Number(localStorage.getItem('speed')) || 0,
  plan: null,
  radar: null,
  sel: null,
  frame: 0,
  timer: null,
  userFrame: false,
};

function initialDir() {
  const h = Number(new Intl.DateTimeFormat('da-DK', { hour: 'numeric', hour12: false, timeZone: TZ }).format(new Date()));
  const morning = h < 11;
  try {
    const s = JSON.parse(localStorage.getItem('dirChoice') || 'null');
    if (s && s.day === new Date().toDateString() && s.morning === morning) return s.dir;
  } catch {}
  return morning ? 'to-work' : 'to-home';
}

// ---------- kort ----------
const map = L.map('map', { zoomSnap: 0.5, minZoom: 7, maxZoom: 17 }).setView([56.478, 10.06], 12.5);
L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
  maxZoom: 19,
  className: 'dark-tiles',
  attribution: '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> · Radar &copy; DMI',
}).addTo(map);
map.createPane('route').style.zIndex = 450;
map.createPane('marks').style.zIndex = 650;

const overlays = new Map(); // id -> L.ImageOverlay
let frames = []; // [{id,t,kind,url}]
let routeLayer = L.layerGroup().addTo(map);
let routeCasing = null;
let pins = [];
let fitted = '';
const bikeIcon = L.divIcon({
  className: '',
  html: '<div class="bike"><svg viewBox="0 0 24 24" width="20" height="20"><g fill="none" stroke="#0b1220" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.5" cy="16.5" r="3.5"/><circle cx="18.5" cy="16.5" r="3.5"/><path d="M15 6h2l1.5 10.5M5.5 16.5 9 9h7M9 9l3.5 7.5h6"/></g></svg></div>',
  iconSize: [30, 30],
  iconAnchor: [15, 15],
});
const bike = L.marker([0, 0], { icon: bikeIcon, pane: 'marks', interactive: false, keyboard: false });

function pinIcon(color) {
  return L.divIcon({ className: '', html: `<div class="pin" style="background:${color}"></div>`, iconSize: [14, 14], iconAnchor: [7, 7] });
}

// rute-geometri på klienten (til farvesegmenter og cyklens position)
let geo = null;
function buildGeo(coords) {
  const cum = [0];
  for (let i = 1; i < coords.length; i++) cum.push(cum[i - 1] + map.distance(coords[i - 1], coords[i]));
  return { coords, cum, total: cum.at(-1) || 1 };
}
function pointAt(f) {
  const d = Math.min(Math.max(f, 0), 1) * geo.total;
  let i = 1;
  while (i < geo.cum.length - 1 && geo.cum[i] < d) i++;
  const k = (d - geo.cum[i - 1]) / (geo.cum[i] - geo.cum[i - 1] || 1);
  const a = geo.coords[i - 1];
  const b = geo.coords[i];
  return [a[0] + (b[0] - a[0]) * k, a[1] + (b[1] - a[1]) * k];
}
function slice(f0, f1) {
  const d0 = f0 * geo.total;
  const d1 = f1 * geo.total;
  const out = [pointAt(f0)];
  for (let i = 1; i < geo.coords.length - 1; i++) if (geo.cum[i] > d0 && geo.cum[i] < d1) out.push(geo.coords[i]);
  out.push(pointAt(f1));
  return out;
}

function drawRoute(dep) {
  const p = S.plan;
  routeLayer.clearLayers();
  routeCasing = L.polyline(p.route.coords, { pane: 'route', color: '#0b1220', weight: 10, opacity: 0.85 }).addTo(routeLayer);
  const prof = dep.profile;
  const K = prof.length;
  for (let j = 0; j < K; j++) {
    L.polyline(slice(j / K, (j + 1) / K), { pane: 'route', color: rateColor(prof[j]), weight: 6, opacity: 1, lineCap: 'round' }).addTo(routeLayer);
  }
  const key = `${p.direction}`;
  pins.forEach((m) => m.remove());
  pins = [
    L.marker(p.route.coords[0], { icon: pinIcon('#22c55e'), pane: 'marks' }).bindTooltip(p.from.name, { permanent: true, direction: 'top', offset: [0, -8], className: 'lbl' }).addTo(map),
    L.marker(p.route.coords.at(-1), { icon: pinIcon('#f43f5e'), pane: 'marks' }).bindTooltip(p.to.name, { permanent: true, direction: 'top', offset: [0, -8], className: 'lbl' }).addTo(map),
  ];
  if (fitted !== key) {
    map.fitBounds(routeCasing.getBounds(), { padding: [70, 70], maxZoom: 14 });
    fitted = key;
  }
}

// ---------- radar ----------
function syncRadar(meta) {
  S.radar = meta;
  if (!meta.ok) return;
  const keep = new Set(meta.layers.map((l) => l.id));
  for (const [id, ov] of overlays) if (!keep.has(id)) (ov.remove(), overlays.delete(id));
  for (const l of meta.layers) {
    if (!overlays.has(l.id)) overlays.set(l.id, L.imageOverlay(l.url, meta.bounds, { opacity: 0, className: 'radar-layer', interactive: false }).addTo(map));
  }
  frames = meta.layers;
  const slider = $('slider');
  slider.max = String(frames.length - 1);
  const ni = nearestFrame(nowS());
  $('nowMark').style.left = `calc(${(ni / Math.max(1, frames.length - 1)) * 100}% + ${8 - (16 * ni) / Math.max(1, frames.length - 1)}px)`;
  if (!S.userFrame) setFrame(ni);
  else setFrame(Math.min(S.frame, frames.length - 1));
}
function nearestFrame(t) {
  let best = 0;
  frames.forEach((f, i) => {
    if (Math.abs(f.t - t) < Math.abs(frames[best].t - t)) best = i;
  });
  return best;
}
function setFrame(i) {
  if (!frames.length) return;
  S.frame = i;
  $('slider').value = String(i);
  const f = frames[i];
  frames.forEach((l, k) => overlays.get(l.id)?.setOpacity(k === i ? 0.78 : 0));
  const kind = $('frameKind');
  kind.textContent = f.kind === 'obs' ? 'Radar' : 'Prognose';
  kind.className = `badge ${f.kind}`;
  $('frameTime').textContent = hm(f.t);
  const d = Math.round((f.t - nowS()) / 60);
  $('frameRel').textContent = Math.abs(d) <= 2 ? 'nu' : d < 0 ? `${-d} min siden` : `om ${d} min`;
  placeBike(f.t);
}
function placeBike(t) {
  const dep = selDep();
  if (!dep || !geo) return bike.remove();
  const ride = S.plan.route.rideMin * 60;
  const f = (t - dep.t) / ride;
  if (f < -0.05 || f > 1.05) return bike.remove();
  bike.setLatLng(pointAt(Math.min(Math.max(f, 0), 1)));
  if (!map.hasLayer(bike)) bike.addTo(map);
}
$('slider').addEventListener('input', (e) => {
  S.userFrame = true;
  stop();
  setFrame(Number(e.target.value));
});
function stop() {
  clearInterval(S.timer);
  S.timer = null;
  $('playIcon').setAttribute('d', 'M8 5v14l11-7z');
}
$('play').addEventListener('click', () => {
  if (S.timer) return stop();
  if (!frames.length) return;
  S.userFrame = true;
  $('playIcon').setAttribute('d', 'M7 5h4v14H7zM13 5h4v14h-4z');
  let i = S.frame >= frames.length - 1 ? 0 : S.frame;
  setFrame(i);
  S.timer = setInterval(() => {
    i++;
    if (i >= frames.length) {
      stop();
      return setFrame(nearestFrame(nowS()));
    }
    setFrame(i);
  }, 420);
});

// ---------- dashboard ----------
const selDep = () => S.plan && (S.plan.departures.find((d) => d.t === S.sel) || S.plan.departures[0]);

function renderHero() {
  const p = S.plan;
  const deps = p.departures;
  const first = deps[0];
  const last = deps.at(-1);
  const now = nowS();
  const mins = (t) => Math.max(0, Math.round((t - now) / 60));
  const w0 = p.windows.find((w) => w.from === first.t);
  const best = deps.find((d) => d.t === p.best);
  let cls, title, sub, rec;
  if (first.status === 'dry' && w0) {
    cls = 'dry';
    rec = first;
    if (w0.to >= last.t) {
      title = 'Kør bare';
      sub = 'Det ser tørt ud de næste 3 timer.';
    } else {
      title = 'Kør nu';
      sub = `Tørt hvis du er afsted senest kl. ${hm(w0.to)} (om ${mins(w0.to)} min).`;
    }
  } else if (p.windows.length) {
    const w = p.windows[0];
    rec = deps.find((d) => d.t === w.from);
    cls = 'light';
    title = `Vent til ${hm(w.from)}`;
    sub = `Om ${mins(w.from)} min. Tørt hul til kl. ${hm(w.to)}. Kører du nu: ${depText(first)}.`;
  } else {
    rec = best;
    cls = best.status === 'wet' ? 'wet' : 'light';
    title = 'Tag regntøj på';
    sub = `Ingen tørre huller de næste 3 timer. Bedste bud kl. ${hm(best.t)}: ${depText(best)}.`;
  }
  const hero = $('hero');
  hero.className = `hero ${cls}`;
  $('heroRoute').textContent = `${p.from.name} → ${p.to.name} · ${n1(p.route.distanceKm)} km · ${Math.round(p.route.rideMin)} min`;
  $('heroTitle').textContent = title;
  $('heroSub').textContent = sub;
  const wind = rec.headwind > 0.7 ? `${n1(rec.headwind)} m/s modvind` : rec.headwind < -0.7 ? `${n1(-rec.headwind)} m/s medvind` : 'Næsten ingen modvind';
  $('heroChips').innerHTML = [`Risiko ${rec.risk} %`, mmText(rec.mm), wind, `${Math.round(rec.temp)}°`].map((c) => `<span class="chip">${c}</span>`).join('');
  if (S.sel == null) S.sel = rec.t;
}

function renderSlots() {
  const p = S.plan;
  const deps = p.departures;
  const html = deps
    .map((d) => {
      const h = 10 + 90 * Math.min(1, Math.sqrt(d.mm / 2));
      const cls = ['slot', d.status, d.status === 'dry' && d.risk >= 20 ? 'risky' : '', d.t === S.sel ? 'sel' : '', d.t === p.best ? 'best' : ''].join(' ');
      return `<button class="${cls}" role="option" aria-selected="${d.t === S.sel}" data-t="${d.t}" title="${hm(d.t)}: ${mmText(d.mm)}, risiko ${d.risk} %"><i style="height:${h}%"></i></button>`;
    })
    .join('');
  $('slots').innerHTML = html;
  const n = deps.length;
  $('slotAxis').innerHTML = deps.map((d, i) => (i % 6 === 0 ? `<span style="left:${((i + 0.5) / n) * 100}%">${i === 0 ? 'nu' : hm(d.t)}</span>` : '')).join('');
  const d = selDep();
  $('selLabel').textContent = `Valgt: ${hm(d.t)}`;
}
$('slots').addEventListener('click', (e) => {
  const b = e.target.closest('.slot');
  if (!b) return;
  S.sel = Number(b.dataset.t);
  renderSlots();
  renderTrip();
  const d = selDep();
  S.userFrame = true;
  stop();
  setFrame(nearestFrame(d.t + (S.plan.route.rideMin * 60) / 2));
});

function renderTrip() {
  const p = S.plan;
  const d = selDep();
  const arr = d.t + p.route.rideMin * 60;
  $('tripTitle').textContent = `Turen kl. ${hm(d.t)} → ${hm(arr)}`;
  $('tripSrc').textContent = d.radarShare >= 80 ? 'Radar-prognose' : d.radarShare >= 20 ? 'Radar + DMI-model' : 'DMI-model';
  $('profile').innerHTML = d.profile.map((r) => `<i style="background:${rateColor(r)}" title="${n1(r)} mm/t"></i>`).join('');
  $('pFrom').textContent = p.from.name;
  $('pTo').textContent = p.to.name;
  $('sMm').textContent = `${mmText(d.mm)}`;
  $('sRisk').textContent = `${d.risk} %`;
  $('sWind').textContent = d.headwind > 0.7 ? `${n1(d.headwind)} m/s mod` : d.headwind < -0.7 ? `${n1(-d.headwind)} m/s med` : `${n1(d.wind)} m/s side`;
  $('sTemp').textContent = `${Math.round(d.temp)}° (${Math.round(d.feels)}°)`;
  $('sArr').textContent = hm(arr);
  const ss = p.sun.sunset;
  const sr = p.sun.sunrise;
  $('sLight').textContent = arr > ss || arr < sr ? 'Mørkt – lygter' : arr > ss - 1800 ? 'Skumring' : `Lyst til ${hm(ss)}`;
  drawRoute(d);
  placeBike(frames[S.frame]?.t ?? nowS());
}

function summarize(tl) {
  const wet = (x) => x.rate >= 0.5 || x.prob >= 55;
  const step = 300;
  if (wet(tl[0])) {
    const end = tl.find((x) => !wet(x));
    return end ? `Regner nu · tørt ca. kl. ${hm(end.t)}` : 'Regner de næste 3 timer';
  }
  const s = tl.find(wet);
  if (!s) return 'Tørt de næste 3 timer';
  const i = tl.indexOf(s);
  const e = tl.slice(i).find((x) => !wet(x));
  const dur = e ? Math.round((e.t - s.t) / 60) : Math.round((tl.at(-1).t + step - s.t) / 60);
  return `Regn fra kl. ${hm(s.t)} · ca. ${dur} min`;
}
function renderPlaces() {
  const p = S.plan;
  const strip = (tl) => tl.map((x) => `<i style="background:${x.rate < 0.15 && x.prob >= 30 ? '#334155' : rateColor(x.rate, '#1a2742')}" title="${hm(x.t)}: ${n1(x.rate)} mm/t, ${x.prob} %"></i>`).join('');
  $('lStart').textContent = p.from.name;
  $('lEnd').textContent = p.to.name;
  $('stStart').innerHTML = strip(p.places.start);
  $('stEnd').innerHTML = strip(p.places.end);
  $('tStart').textContent = summarize(p.places.start);
  $('tEnd').textContent = summarize(p.places.end);
  const n = p.places.start.length;
  $('stripAxis').innerHTML = p.places.start.map((x, i) => (i % 6 === 0 ? `<span style="left:${((i + 0.5) / n) * 100}%">${i === 0 ? 'nu' : hm(x.t)}</span>` : '')).join('');
}

function renderFoot() {
  const p = S.plan;
  const r = S.radar;
  const parts = [];
  if (r && r.ok) {
    const age = Math.round((nowS() - r.latest) / 60);
    parts.push(`Radar: DMI kl. ${hm(r.latest)} (${age} min gammel)`);
    if (r.motion.ok && r.motion.kmh > 3) parts.push(`Bygerne kommer fra ${compass(r.motion.fromDeg)} med ca. ${Math.round(r.motion.kmh)} km/t`);
  } else parts.push('Radar ikke tilgængelig – viser kun DMI-model');
  parts.push('Prognose: DMI-radar 0–2 t, derefter DMI HARMONIE via Open-Meteo');
  parts.push(`Rute: OpenStreetMap (${p.route.source === 'osm-bike' ? 'cykelrute' : 'luftlinje'})`);
  parts.push(`Opdateret ${hm(p.generatedAt)}`);
  $('foot').innerHTML = parts.join('<br>');
}

function renderAll() {
  renderHero();
  renderSlots();
  renderTrip();
  renderPlaces();
  renderFoot();
}

// ---------- data ----------
let loading = false;
async function load() {
  if (loading) return;
  loading = true;
  try {
    const q = new URLSearchParams({ dir: S.dir });
    if (S.speed) q.set('speed', String(S.speed));
    const [pr, rr] = await Promise.all([fetch(`/api/plan?${q}`), fetch('/api/radar')]);
    const plan = await pr.json();
    if (plan.error) throw new Error(plan.error);
    const radar = await rr.json();
    const routeChanged = !S.plan || S.plan.direction !== plan.direction;
    S.plan = plan;
    geo = buildGeo(plan.route.coords);
    if (!plan.departures.some((d) => d.t === S.sel)) S.sel = null;
    if (routeChanged) S.sel = null;
    if (!S.speed) $('speed').value = String(plan.speedKmh);
    $('speedVal').textContent = $('speed').value;
    renderHero();
    syncRadar(radar);
    renderSlots();
    renderTrip();
    renderPlaces();
    renderFoot();
  } catch (e) {
    $('hero').className = 'hero wet';
    $('heroTitle').textContent = 'Ingen forbindelse';
    $('heroSub').textContent = `Kunne ikke hente data (${e.message}). Prøver igen om lidt.`;
  } finally {
    loading = false;
  }
}

function setDir(dir) {
  S.dir = dir;
  const h = Number(new Intl.DateTimeFormat('da-DK', { hour: 'numeric', hour12: false, timeZone: TZ }).format(new Date()));
  localStorage.setItem('dirChoice', JSON.stringify({ dir, day: new Date().toDateString(), morning: h < 11 }));
  $('dHome').setAttribute('aria-selected', String(dir === 'to-home'));
  $('dWork').setAttribute('aria-selected', String(dir === 'to-work'));
  S.sel = null;
  S.userFrame = false;
  load();
}
$('dHome').addEventListener('click', () => setDir('to-home'));
$('dWork').addEventListener('click', () => setDir('to-work'));
$('dHome').setAttribute('aria-selected', String(S.dir === 'to-home'));
$('dWork').setAttribute('aria-selected', String(S.dir === 'to-work'));

$('speed').addEventListener('input', (e) => ($('speedVal').textContent = e.target.value));
$('speed').addEventListener('change', (e) => {
  S.speed = Number(e.target.value);
  localStorage.setItem('speed', String(S.speed));
  load();
});
if (S.speed) {
  $('speed').value = String(S.speed);
  $('speedVal').textContent = String(S.speed);
}

load();
setInterval(load, 2 * 60e3);
setInterval(() => S.plan && (renderHero(), renderFoot()), 30e3);
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') {
    S.userFrame = false;
    load();
  }
});
