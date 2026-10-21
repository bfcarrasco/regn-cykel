# Regn·cykel

Fortæller hvornår du skal cykle for at undgå regn. Live DMI-radar, egen nowcast, rute og dashboard.

## Sådan virker det
1. **DMI-radar** (opendataapi.dmi.dk, ingen API-nøgle): composite over Danmark hvert 5. min, 500 m opløsning (HDF5).
2. **Nowcast** (`src/radar.ts`): skyernes bevægelse måles ved at sammenligne radarbilleder 10 og 20 min fra hinanden (blok-matching). Seneste billede flyttes frem i tid, og usikkerheden vokser med prognosetiden. Resultatet er regn (mm/t) og sandsynlighed pr. sted og tidspunkt.
3. **DMI HARMONIE** (via Open-Meteo, `dmi_seamless`): bruges gradvist efter 40 min og overtager helt efter 2 timer. Giver også vind, temperatur og solnedgang.
4. **Plan** (`src/plan.ts`): for hver afgang (hvert 5. min, 3 timer frem) følges cyklen langs ruten. Der regnes mm regn, minutter i regn, risiko og mod-/medvind.
5. **Frontend** (`public/`): Leaflet-kort med radar (1 time tilbage og 90 min frem), farvet rute og tidslinje. Ingen build-step.

## Kør lokalt
```
npm install
npm start          # http://localhost:3000
npm run check      # TypeScript-typecheck
npm run backtest   # måler nowcast-kvalitet på de seneste 3,5 timers radar
```
Node 24+ (kører TypeScript direkte). Eneste runtime-afhængighed: `h5wasm` (læser DMI's HDF5-filer).

## Miljøvariabler
`PORT`, `SPEED_KMH`, `HOME_NAME`, `HOME_LAT`, `HOME_LON`, `WORK_NAME`, `WORK_LAT`, `WORK_LON`. Se `.env.example`.

## Deploy
xCloud: Deploy via Git (Docker Compose) med push-to-deploy. Hvert push til `main` bygger og genstarter containeren automatisk. Miljøvariabler sættes i xCloud.

## Opdatering
Ret koden, commit og push til `main`. xCloud bygger og genstarter automatisk (push-to-deploy via GitHub-webhook).

