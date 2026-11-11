// Tynd bro til Leaflet og browserens positionstjeneste (det eneste JavaScript).
// Al logik og radar-rendering sker i Rust/WASM.
const L = window.L;
let map, routeGroup, trackGroup, radarLayer, radarCanvas, bike, spot, spotRing, pins = [];
let fittedKey = '', routeBounds = null, full = false;

// Smal skærm med touch: kortet i siden er en forhåndsvisning (siden kan rulles hen over det);
// i fuld skærm kan det trækkes rundt.
const compact = () => matchMedia('(pointer: coarse)').matches && innerWidth < 960;

// Leaflet-lag der viser et <canvas> (tegnet af WASM) som georefereret billede.
const CanvasOverlay = L.ImageOverlay.extend({
  _initImage() {
    const el = (this._image = this._url);
    L.DomUtil.addClass(el, 'leaflet-image-layer');
    if (this._zoomAnimated) L.DomUtil.addClass(el, 'leaflet-zoom-animated');
    if (this.options.className) L.DomUtil.addClass(el, this.options.className);
    el.onselectstart = L.Util.falseFn;
    el.onmousemove = L.Util.falseFn;
    if (this.options.zIndex != null) this._updateZIndex();
  },
});

const div = (cls, style) => {
  const el = document.createElement('div');
  el.className = cls;
  if (style) el.style.cssText = style;
  return el;
};
const icon = (el, size) => L.divIcon({ className: '', html: el, iconSize: [size, size], iconAnchor: [size / 2, size / 2] });
// Tekst sættes som tekst (aldrig som HTML), så stednavne ikke kan indeholde markup.
const label = (text) => {
  const el = document.createElement('span');
  el.textContent = text;
  return el;
};

// Fortæl WASM hvilket udsnit radaren skal tegnes for: det synlige kort plus en margin,
// i en opløsning der passer til skærmen (højst ~720 px på den lange led).
function emitView(onView) {
  const size = map.getSize();
  if (!size.x || !size.y) return;
  const b = map.getBounds().pad(0.25);
  const s = Math.max(b.getSouth(), -84), n = Math.min(b.getNorth(), 84);
  const q = Math.min(1, 720 / (1.5 * Math.max(size.x, size.y)));
  onView(s, b.getWest(), n, b.getEast(), Math.round(size.x * 1.5 * q), Math.round(size.y * 1.5 * q));
}

export function initMap(el, onView, onClick) {
  map = L.map(el, { zoomSnap: 0.5, minZoom: 6, maxZoom: 16, dragging: !compact(), zoomControl: false, attributionControl: false }).setView([56.2, 10.6], 8);
  L.control.attribution({ prefix: false }).addTo(map);
  L.control.zoom({ position: 'topright' }).addTo(map);
  L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
    maxZoom: 19,
    className: 'dark-tiles',
    attribution: '&copy; <a href="https://www.openstreetmap.org/copyright" target="_blank" rel="noopener noreferrer">OpenStreetMap</a> · Radar &copy; DMI',
  }).addTo(map);
  map.createPane('route').style.zIndex = 450;
  map.createPane('marks').style.zIndex = 650;
  routeGroup = L.layerGroup().addTo(map);
  trackGroup = L.layerGroup().addTo(map);
  const bikeEl = div('bike');
  bikeEl.innerHTML = '<svg viewBox="0 0 24 24" width="20" height="20"><g fill="none" stroke="#0b1220" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.5" cy="16.5" r="3.5"/><circle cx="18.5" cy="16.5" r="3.5"/><path d="M15 6h2l1.5 10.5M5.5 16.5 9 9h7M9 9l3.5 7.5h6"/></g></svg>';
  bike = L.marker([0, 0], { pane: 'marks', interactive: false, keyboard: false, icon: icon(bikeEl, 30) });
  spot = L.marker([0, 0], { pane: 'marks', interactive: false, keyboard: false, icon: icon(div('spot'), 22) });
  spotRing = L.circle([0, 0], { radius: 1, pane: 'route', interactive: false, color: '#5ab8ff', weight: 1, opacity: 0.5, fillColor: '#5ab8ff', fillOpacity: 0.12 });

  map.on('moveend', () => emitView(onView));
  map.on('click', (e) => onClick(e.latlng.lat, e.latlng.lng, compact() && !full));
  new ResizeObserver(() => {
    map.invalidateSize();
    emitView(onView);
  }).observe(el);
  emitView(onView);
}

// ---------- radar ----------
export function setRadarCanvas(canvas) {
  radarCanvas = canvas;
}

export function setRadarBounds(s, w, n, e) {
  const b = [[s, w], [n, e]];
  if (radarLayer) return void radarLayer.setBounds(b);
  radarLayer = new CanvasOverlay(radarCanvas, b, { opacity: 0.82, interactive: false, className: 'radar-layer' }).addTo(map);
}

// ---------- rute ----------
const pairs = (f) => {
  const o = [];
  for (let i = 0; i < f.length; i += 2) o.push([f[i], f[i + 1]]);
  return o;
};
// Luft omkring ruten: [venstre, top] og [højre, bund] — nederst skal der være plads til afspilleren.
const fitOptions = (extra) => ({ paddingTopLeft: compact() && !full ? [30, 62] : [70, 76], paddingBottomRight: compact() && !full ? [62, 96] : [84, 104], maxZoom: 14, ...extra });

export function setRoute(fullLine, segs, colors, key) {
  routeGroup.clearLayers();
  const casing = L.polyline(pairs(fullLine), { pane: 'route', color: '#060a13', weight: 10, opacity: 0.9, interactive: false }).addTo(routeGroup);
  for (let i = 0; i < segs.length; i++) L.polyline(pairs(segs[i]), { pane: 'route', color: colors[i], weight: 5.5, lineCap: 'round', interactive: false }).addTo(routeGroup);
  routeBounds = casing.getBounds();
  if (fittedKey !== key) {
    fittedKey = key;
    map.fitBounds(routeBounds, fitOptions());
  }
}

export function clearRoute() {
  routeGroup.clearLayers();
  pins.forEach((p) => p.remove());
  pins = [];
  bike.remove();
  routeBounds = null;
  fittedKey = '';
}

export function fitRoute() {
  if (routeBounds) map.flyToBounds(routeBounds, fitOptions({ duration: 0.6 }));
}

export function setPins(aLat, aLon, aName, bLat, bLon, bName) {
  pins.forEach((p) => p.remove());
  const mk = (lat, lon, name, cls) => L.marker([lat, lon], { icon: icon(div('pin ' + cls), 16), pane: 'marks', interactive: false, keyboard: false }).bindTooltip(label(name), { permanent: true, direction: 'top', offset: [0, -9], className: 'lbl' }).addTo(map);
  pins = [mk(aLat, aLon, aName, 'from'), mk(bLat, bLon, bName, 'to')];
}

export function setBike(lat, lon, show) {
  if (!show) return void bike.remove();
  bike.setLatLng([lat, lon]);
  if (!map.hasLayer(bike)) bike.addTo(map);
}

// ---------- "Her": position og bygernes vej ----------
export function setSpot(lat, lon, accuracy, show) {
  if (!show) {
    spot.remove();
    spotRing.remove();
    return;
  }
  spot.setLatLng([lat, lon]);
  if (!map.hasLayer(spot)) spot.addTo(map);
  if (accuracy > 30) {
    spotRing.setLatLng([lat, lon]).setRadius(accuracy);
    if (!map.hasLayer(spotRing)) spotRing.addTo(map);
  } else spotRing.remove();
}

// Linjen bygerne kommer ad, med mærker for hvor regnen er nu, hvis den rammer om X minutter.
// flat = [lat, lon, minutter, ...] fra positionen og udad.
export function setTrack(flat) {
  trackGroup.clearLayers();
  if (flat.length < 6) return;
  const pts = [];
  for (let i = 0; i < flat.length; i += 3) pts.push([flat[i], flat[i + 1], flat[i + 2]]);
  L.polyline(pts.map((p) => [p[0], p[1]]), { pane: 'route', color: '#eef2fb', weight: 1.5, opacity: 0.55, dashArray: '2 7', lineCap: 'round', interactive: false }).addTo(trackGroup);
  for (const [lat, lon, min] of pts.slice(1)) {
    L.marker([lat, lon], { pane: 'marks', interactive: false, keyboard: false, icon: icon(div('tick'), 8) })
      .bindTooltip(label(min + ' min'), { permanent: true, direction: 'right', offset: [6, 0], className: 'lbl tick-lbl' })
      .addTo(trackGroup);
  }
}

export function flyTo(lat, lon, zoom) {
  map.flyTo([lat, lon], Math.max(zoom, Math.min(map.getZoom(), 12)), { duration: 0.7 });
}

// Fuld skærm (mobil): kortet kan trækkes rundt.
export function setFull(on) {
  full = on;
  if (on || !compact()) map.dragging.enable();
  else map.dragging.disable();
}

// Position som løfte: [lat, lon, nøjagtighed i meter]. Afvises med en kode:
// 1 = adgang nægtet, 2 = ukendt position, 3 = tog for lang tid, 4 = blokeret af sitets politik, 0 = ikke understøttet.
export function locate() {
  return new Promise((resolve, reject) => {
    if (!navigator.geolocation) return reject(0);
    const policy = document.permissionsPolicy || document.featurePolicy;
    if (policy && policy.allowsFeature && !policy.allowsFeature('geolocation')) return reject(4);
    navigator.geolocation.getCurrentPosition(
      (p) => resolve([p.coords.latitude, p.coords.longitude, p.coords.accuracy]),
      (e) => reject(e.code || 2),
      { enableHighAccuracy: true, timeout: 12000, maximumAge: 20000 },
    );
  });
}
