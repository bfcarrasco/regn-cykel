//! Cykelrute via OSM (routing.openstreetmap.de, cykelprofil). Caches i et døgn.
use regn_core::api::Place;
use regn_core::geo::LatLon;
use serde::Deserialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TTL_OK: Duration = Duration::from_secs(24 * 3600);
/// En luftlinje-nødløsning prøves hurtigt igen.
const TTL_FALLBACK: Duration = Duration::from_secs(600);

#[derive(Deserialize)]
struct Osrm {
    routes: Vec<OsrmRoute>,
}
#[derive(Deserialize)]
struct OsrmRoute {
    geometry: Geo,
}
#[derive(Deserialize)]
struct Geo {
    coordinates: Vec<[f64; 2]>,
}

#[derive(Clone)]
pub struct Route {
    /// arbejde -> hjem
    pub coords: Vec<LatLon>,
    /// false = luftlinje, fordi ruteopslaget fejlede
    pub osm: bool,
}

pub struct Router {
    cache: Mutex<Option<(Instant, Route)>>,
    /// Mellempunkter (lat, lon), fx for at tvinge ruten ad en bestemt cykelsti
    via: Vec<(f64, f64)>,
}

impl Router {
    pub fn new(via: Vec<(f64, f64)>) -> Self {
        Self { cache: Mutex::new(None), via }
    }

    pub async fn get(&self, http: &reqwest::Client, from: &Place, to: &Place) -> Route {
        if let Some((at, r)) = self.cache.lock().unwrap().as_ref()
            && at.elapsed() < if r.osm { TTL_OK } else { TTL_FALLBACK }
        {
            return r.clone();
        }
        let route = match self.fetch(http, from, to).await {
            Some(coords) => Route { coords, osm: true },
            None => {
                eprintln!("[route] OSM-rute fejlede, bruger luftlinje");
                Route { coords: vec![[from.lat, from.lon], [to.lat, to.lon]], osm: false }
            }
        };
        *self.cache.lock().unwrap() = Some((Instant::now(), route.clone()));
        route
    }

    async fn fetch(&self, http: &reqwest::Client, from: &Place, to: &Place) -> Option<Vec<LatLon>> {
        let pts: Vec<String> = std::iter::once((from.lat, from.lon)).chain(self.via.iter().copied()).chain([(to.lat, to.lon)]).map(|(lat, lon)| format!("{lon},{lat}")).collect();
        let url = format!("https://routing.openstreetmap.de/routed-bike/route/v1/driving/{}?overview=full&geometries=geojson", pts.join(";"));
        let osrm: Osrm = http.get(url).timeout(Duration::from_secs(8)).send().await.ok()?.error_for_status().ok()?.json().await.ok()?;
        let coords: Vec<LatLon> = osrm.routes.first()?.geometry.coordinates.iter().map(|&[lon, lat]| [lat, lon]).collect();
        // Et brugbart svar har mindst to punkter og kun endelige koordinater.
        (coords.len() >= 2 && coords.iter().flatten().all(|v| v.is_finite())).then_some(coords)
    }
}
