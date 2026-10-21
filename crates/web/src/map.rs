//! Bindinger til den tynde Leaflet-bro (map.js).
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/map.js")]
extern "C" {
    #[wasm_bindgen(js_name = initMap)]
    pub fn init_map(el: &web_sys::HtmlElement);
    #[wasm_bindgen(js_name = setRadarCanvas)]
    pub fn set_radar_canvas(c: &web_sys::HtmlCanvasElement, s: f64, w: f64, n: f64, e: f64);
    #[wasm_bindgen(js_name = setRoute)]
    pub fn set_route(full: &js_sys::Float64Array, segs: &js_sys::Array, colors: &js_sys::Array, key: &str);
    #[wasm_bindgen(js_name = setPins)]
    pub fn set_pins(a_lat: f64, a_lon: f64, a_name: &str, b_lat: f64, b_lon: f64, b_name: &str);
    #[wasm_bindgen(js_name = setBike)]
    pub fn set_bike(lat: f64, lon: f64, show: bool);
}

pub fn flat(coords: &[[f64; 2]]) -> js_sys::Float64Array {
    let v: Vec<f64> = coords.iter().flat_map(|c| [c[0], c[1]]).collect();
    js_sys::Float64Array::from(&v[..])
}
