//! Cykelrute via OSM (routing.openstreetmap.de, cykelprofil). Caches i et døgn.
use crate::config::USER_AGENT;
use regn_core::api::Place;
use regn_core::geo::LatLon;
use serde::Deserialize;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
        if let Some((at, r)) = self.cache.lock().unwrap().as_ref() {
            let ttl = if r.osm { 24 * 3600 } else { 600 };
            if at.elapsed() < Duration::from_secs(ttl) {
                return r.clone();
            }
        }
        let mut pts = vec![format!("{},{}", from.lon, from.lat)];
        pts.extend(self.via.iter().map(|(lat, lon)| format!("{lon},{lat}")));
        pts.push(format!("{},{}", to.lon, to.lat));
        let url = format!("https://routing.openstreetmap.de/routed-bike/route/v1/driving/{}?overview=full&geometries=geojson", pts.join(";"));
        let fetched = async {
            let o: Osrm = http.get(url).header("User-Agent", USER_AGENT).timeout(Duration::from_secs(8)).send().await.ok()?.json().await.ok()?;
            let c = &o.routes.first()?.geometry.coordinates;
            (c.len() >= 2).then(|| c.iter().map(|&[lon, lat]| [lat, lon]).collect::<Vec<_>>())
        }
        .await;
        let route = match fetched {
            Some(coords) => Route { coords, osm: true },
            None => {
                eprintln!("[route] OSM-rute fejlede, bruger luftlinje");
                Route { coords: vec![[from.lat, from.lon], [to.lat, to.lon]], osm: false }
            }
        };
        *self.cache.lock().unwrap() = Some((Instant::now(), route.clone()));
        route
    }
}
