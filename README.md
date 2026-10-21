# Regn·cykel

Fortæller hvornår du skal cykle for at undgå regn. Live DMI-radar, egen nowcast, rute og dashboard. Skrevet i Rust.

## Arkitektur
- `crates/core` – fælles Rust-kode for server og browser: DMI-projektion, radar-matematik (summed-area tables, bevægelse via blok-matching, nowcast), farver og API-typer (bitcode).
- `crates/server` – axum/tokio. Henter DMI-radar (HDF5 læst med `hdf5-pure`, ren Rust), DMI HARMONIE via Open-Meteo og OSM-cykelrute, beregner turplanen og serverer alt fra én binær. HTTPS via rustls + graviola (ingen C), mimalloc, frontend indlejret og forkomprimeret med brotli.
- `crates/web` – Leptos (CSR) kompileret til WASM med SIMD128. Radaren (1 time tilbage, 90 min frem) tegnes i browseren minut for minut med samme Rust-kode som serveren. Leaflet er det eneste JavaScript (tynd bro i `map.js`).

## API
- `GET /api/plan?dir=to-home|to-work&speed=18` – turplan (bitcode). `/api/plan.json` giver det samme som JSON.
- `GET /api/radar` – radarpakke (bitcode + brotli, ~90 KB).
- `GET /health`

## Lokal udvikling
```
cd crates/web && trunk build --release   # frontend -> crates/web/dist
cargo run --release -p regn-server        # http://localhost:3000
cargo test
```
Miljøvariabler: `PORT`, `SPEED_KMH`, `HOME_NAME`, `HOME_LAT`, `HOME_LON`, `WORK_NAME`, `WORK_LAT`, `WORK_LON`, `ROUTE_VIA` (mellempunkter `lat,lon;lat,lon` fra arbejde mod hjem).

## Backtest
Måler nowcastens træfsikkerhed på de seneste ~3,5 timers DMI-radar mod en prognose uden bevægelse:
```
docker exec xcloud-site-260887-regn-cykel-1 /regn-server backtest
```

## Deploy
xCloud: Deploy via Git (Docker Compose) med push-to-deploy. Hvert push til `main` bygger og genstarter automatisk. Slut-imaget er `FROM scratch` med én statisk binær.

