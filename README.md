# Regn·cykel

Fortæller hvornår du skal cykle for at undgå regn — og hvornår det regner over dig, minut for minut. Live DMI-radar, egen nowcast, rute og dashboard. Skrevet i Rust.

## Hvad appen kan
- **Til arbejde / Til hjem** – rådet øverst ("Kør nu", "Vent til 17.25", "Tag regntøj på"), regn pr. afgangstid de næste 3 timer, tørre vinduer med minutpræcision, vind, lys og hvad du skal huske.
- **Her** – regn over din position (eller et punkt du trykker på kortet) minut for minut, beregnet ud fra radarens bevægelse. Virker i hele Danmark.
- **Kort** – radaren 1 time tilbage og 90 min frem, tegnet i browseren for præcis det udsnit du ser. Linjen med 15/30/60/90 min viser hvor bygerne er nu, hvis de rammer dig om så længe.
- **Opdatér** – knappen (eller `R`) får serveren til at spørge DMI med det samme. Ellers opdateres der automatisk hvert minut.
- Genveje: `1` `2` `3` visning · mellemrum afspiller radaren · `←` `→` spoler. Kan installeres som app (PWA) med genveje til de tre visninger.

## Arkitektur
- `crates/core` – fælles Rust-kode for server og browser:
  - `api` typer (bitcode) · `geo` projektion og ruter · `radar` summerede tabeller, bevægelse (blok-matching), nowcast-opslag
  - `nowcast` regn over ét punkt + byger · `advice` anbefalingen for en tur · `render` radaren som kortlag
- `crates/server` – axum/tokio, én statisk binær:
  - `http` ruter, inputvalidering, sikkerhedsheaders, statiske filer · `plan` turplanen · `local` model-udsigt for et punkt
  - `radar` DMI-radar (HDF5 læst med `hdf5-pure`), regioner og radarpakker · `model` DMI HARMONIE via Open-Meteo · `route` cykelrute via OSM
  - HTTPS via rustls + graviola (ingen C), mimalloc, frontend indlejret og forkomprimeret med brotli.
- `crates/web` – Leptos (CSR) kompileret til WASM med SIMD128:
  - `store` tilstand og handlinger · `ui/` komponenter · `radar_view` radar i `<canvas>` · `text` dansk tekst
  - Leaflet og browserens positionstjeneste er det eneste JavaScript (tynd bro i `bridge.js`).

Serveren holder de seneste 13 radarbilleder for hele landet. Udsnittet omkring pendlerruten bygges for hvert nyt billede; andre udsnit ("Her" et andet sted i landet) bygges når nogen beder om dem og gemmes til næste billede.

## API
- `GET /api/v4/plan?dir=to-home|to-work&speed=18[&fresh=1]` – turplan (bitcode). `/api/plan.json` giver det samme som JSON.
- `GET /api/v4/radar[?lat=..&lon=..]` – radarpakke (bitcode + brotli) for pendlerruten eller området omkring et punkt.
- `GET /api/v4/local?lat=..&lon=..` – DMI-modellens udsigt for et punkt.
- `GET /health`

Versionen i stien hæves når et binært format ændres. Ukendte API-stier svarer 410, og en gammel klient genindlæser så sig selv.

## Sikkerhed og privatliv
- Alle parametre valideres (retning, fart, koordinater); fejl fra DMI/Open-Meteo vises aldrig råt til klienten.
- Stram Content-Security-Policy uden inline-scripts, `X-Frame-Options: DENY`, `Permissions-Policy` (kun positionstjenesten), COOP/CORP.
- Udgående kald er kun HTTPS, og radarfiler hentes kun fra DMI's eget domæne med et loft på filstørrelsen.
- Opslag for vilkårlige positioner er begrænset (cache + loft over kald til Open-Meteo), så kvoten ikke kan bruges op udefra.
- I "Her" beregnes regnen over den præcise position i browseren. Serveren får kun et afrundet område (radar ~10 km, model ~1 km).
- Kun filer med indholds-hash i navnet caches permanent i browseren; resten genvalideres, så en ny version aldrig møder forældede filer.

**Bag en proxy:** Positionstjenesten kræver at svaret når browseren med `Permissions-Policy: geolocation=(self)`. Sætter proxyen sin egen `Permissions-Policy: geolocation=()` (som xClouds standard), skal den ændres der — ellers virker "Her" kun ved at trykke på kortet.

## Lokal udvikling
```
cd crates/web && trunk build --release   # frontend -> crates/web/dist
cargo run --release -p regn-server        # http://localhost:3000
cargo test                                # core + server
cargo clippy --all-targets && cargo clippy -p regn-web --target wasm32-unknown-unknown
```
Miljøvariabler: `PORT`, `SPEED_KMH`, `HOME_NAME`, `HOME_LAT`, `HOME_LON`, `WORK_NAME`, `WORK_LAT`, `WORK_LON`, `ROUTE_VIA` (mellempunkter `lat,lon;lat,lon` fra arbejde mod hjem).

## Backtest
Måler nowcastens træfsikkerhed på de seneste ~3,5 timers DMI-radar mod en prognose uden bevægelse:
```
docker exec xcloud-site-260887-regn-cykel-1 /regn-server backtest
```

## Deploy
xCloud: Deploy via Git (Docker Compose) med push-to-deploy. Hvert push til `main` bygger og genstarter automatisk. Slut-imaget er `FROM scratch` med én statisk binær; containeren kører skrivebeskyttet uden rettigheder.

## Tjek hver nat
GitHub kører `.github/bstack-checks.txt`, leder efter kendte sikkerhedshuller i pakkerne og starter containeren hver nat, når `main` er ændret, og hver mandag. Fejler noget, åbner den en sag, og sagen lukkes, når en nat er grøn.
