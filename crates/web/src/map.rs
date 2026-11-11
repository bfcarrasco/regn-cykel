//! Bindinger til den tynde bro til Leaflet og positionstjenesten (bridge.js).
use wasm_bindgen::prelude::*;

/// Kortet har fået nyt udsnit: (syd, vest, nord, øst, bredde px, højde px).
pub type OnView = Closure<dyn Fn(f64, f64, f64, f64, f64, f64)>;
/// Klik på kortet: (lat, lon, kortet er en forhåndsvisning på mobil).
pub type OnClick = Closure<dyn Fn(f64, f64, bool)>;

#[wasm_bindgen(module = "/bridge.js")]
extern "C" {
    #[wasm_bindgen(js_name = initMap)]
    pub fn init_map(el: &web_sys::HtmlElement, on_view: &OnView, on_click: &OnClick);
    #[wasm_bindgen(js_name = setRadarCanvas)]
    pub fn set_radar_canvas(c: &web_sys::HtmlCanvasElement);
    #[wasm_bindgen(js_name = setRadarBounds)]
    pub fn set_radar_bounds(s: f64, w: f64, n: f64, e: f64);
    #[wasm_bindgen(js_name = setRoute)]
    pub fn set_route(full: &js_sys::Float64Array, segs: &js_sys::Array, colors: &js_sys::Array, key: &str);
    #[wasm_bindgen(js_name = clearRoute)]
    pub fn clear_route();
    #[wasm_bindgen(js_name = fitRoute)]
    pub fn fit_route();
    #[wasm_bindgen(js_name = setPins)]
    pub fn set_pins(a_lat: f64, a_lon: f64, a_name: &str, b_lat: f64, b_lon: f64, b_name: &str);
    #[wasm_bindgen(js_name = setBike)]
    pub fn set_bike(lat: f64, lon: f64, show: bool);
    #[wasm_bindgen(js_name = setSpot)]
    pub fn set_spot(lat: f64, lon: f64, accuracy: f64, show: bool);
    #[wasm_bindgen(js_name = setTrack)]
    pub fn set_track(flat: &js_sys::Float64Array);
    #[wasm_bindgen(js_name = flyTo)]
    pub fn fly_to(lat: f64, lon: f64, zoom: f64);
    #[wasm_bindgen(js_name = setFull)]
    pub fn set_full(on: bool);
    /// Løses med [lat, lon, nøjagtighed]; afvises med en fejlkode (se bridge.js).
    #[wasm_bindgen(js_name = locate, catch)]
    pub async fn locate() -> Result<JsValue, JsValue>;
}

pub fn flat(coords: &[[f64; 2]]) -> js_sys::Float64Array {
    let v: Vec<f64> = coords.iter().flatten().copied().collect();
    js_sys::Float64Array::from(&v[..])
}
