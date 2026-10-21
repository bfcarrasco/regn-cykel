// Tynd bro til Leaflet (det eneste JavaScript). Al logik og radar-rendering sker i Rust/WASM.
const L = window.L;
let map, routeGroup, radarLayer, bike, pins = [], fittedKey = '';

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

const pinIcon = (c) => L.divIcon({ className: '', html: `<div class="pin" style="background:${c}"></div>`, iconSize: [14, 14], iconAnchor: [7, 7] });

export function initMap(el) {
  map = L.map(el, { zoomSnap: 0.5, minZoom: 7, maxZoom: 17 }).setView([56.478, 10.06], 12.5);
  L.tileLayer('https://tile.openstreetmap.org/{z}/{x}/{y}.png', {
    maxZoom: 19,
    className: 'dark-tiles',
    attribution: '&copy; <a href="https://www.openstreetmap.org/copyright">OpenStreetMap</a> · Radar &copy; DMI',
  }).addTo(map);
  map.createPane('route').style.zIndex = 450;
  map.createPane('marks').style.zIndex = 650;
  routeGroup = L.layerGroup().addTo(map);
  bike = L.marker([0, 0], {
    pane: 'marks', interactive: false, keyboard: false,
    icon: L.divIcon({ className: '', iconSize: [30, 30], iconAnchor: [15, 15], html: '<div class="bike"><svg viewBox="0 0 24 24" width="20" height="20"><g fill="none" stroke="#0b1220" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="5.5" cy="16.5" r="3.5"/><circle cx="18.5" cy="16.5" r="3.5"/><path d="M15 6h2l1.5 10.5M5.5 16.5 9 9h7M9 9l3.5 7.5h6"/></g></svg></div>' }),
  });
  new ResizeObserver(() => map.invalidateSize()).observe(el);
}

export function setRadarCanvas(canvas, s, w, n, e) {
  if (radarLayer) radarLayer.remove();
  radarLayer = new CanvasOverlay(canvas, [[s, w], [n, e]], { opacity: 0.8, interactive: false, className: 'radar-layer' }).addTo(map);
}

const pairs = (f) => { const o = []; for (let i = 0; i < f.length; i += 2) o.push([f[i], f[i + 1]]); return o; };

export function setRoute(full, segs, colors, key) {
  routeGroup.clearLayers();
  const casing = L.polyline(pairs(full), { pane: 'route', color: '#0b1220', weight: 10, opacity: 0.85 }).addTo(routeGroup);
  for (let i = 0; i < segs.length; i++) L.polyline(pairs(segs[i]), { pane: 'route', color: colors[i], weight: 6, lineCap: 'round' }).addTo(routeGroup);
  if (fittedKey !== key) {
    map.fitBounds(casing.getBounds(), { padding: [70, 70], maxZoom: 14 });
    fittedKey = key;
  }
}

export function setPins(aLat, aLon, aName, bLat, bLon, bName) {
  pins.forEach((p) => p.remove());
  const mk = (lat, lon, name, c) => L.marker([lat, lon], { icon: pinIcon(c), pane: 'marks' }).bindTooltip(name, { permanent: true, direction: 'top', offset: [0, -8], className: 'lbl' }).addTo(map);
  pins = [mk(aLat, aLon, aName, '#22c55e'), mk(bLat, bLon, bName, '#f43f5e')];
}

export function setBike(lat, lon, show) {
  if (!show) return void bike.remove();
  bike.setLatLng([lat, lon]);
  if (!map.hasLayer(bike)) bike.addTo(map);
}
