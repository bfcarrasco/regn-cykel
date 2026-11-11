//! Regn·cykel frontend i Rust (Leptos CSR). Kortet er Leaflet via en tynd bro; resten er Rust/WASM.
//!
//! - `app`        – App-komponenten: effekter der binder tilstand og kort sammen, og sidens layout
//! - `store`      – tilstand (signaler) og handlinger: hentning, valg af visning, kortets tid
//! - `ui`         – komponenterne (topbjælke, cykeltur, "Her", kortpanel)
//! - `radar_view` – radaren tegnet i et <canvas>
//! - `map`        – bindinger til Leaflet-broen (bridge.js)
//! - `net`        – hentning af data, localStorage
//! - `text`       – dansk tekst og formatering
mod app;
mod map;
mod net;
mod radar_view;
mod store;
mod text;
mod ui;

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(app::App);
}
