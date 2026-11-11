//! regn-core: fælles kode for Regn·cykel (server + WASM-frontend).
//!
//! - `api`     – typer der sendes mellem server og browser
//! - `geo`     – afstande, ruter og DMI's radarprojektion
//! - `radar`   – radar-matematik: regnintensitet, summerede tabeller, bevægelse, nowcast-opslag
//! - `nowcast` – regn over ét punkt minut for minut (radar + model) og byger
//! - `advice`  – anbefalingen for en cykeltur
//! - `render`  – radaren som kortlag (RGBA) og farveskalaen
pub mod advice;
pub mod api;
pub mod geo;
pub mod nowcast;
pub mod radar;
pub mod render;

pub use bitcode;
