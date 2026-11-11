//! HTTP-laget: ruter, validering af input, sikkerhedsheaders og statiske filer.
use crate::error::{Error, Result};
use crate::{AppState, config, local, plan};
use axum::Router;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{any, get};
use regn_core::api::{API, Plan};
use serde::Deserialize;
use std::ops::RangeInclusive;
use std::sync::Arc;
use std::time::Duration;

type St = State<Arc<AppState>>;

/// En manuel opdatering må højst få serveren til at spørge DMI så ofte.
const MANUAL_REFRESH_GAP: Duration = Duration::from_secs(20);
/// Positioner der kan slås op (Danmark med god margin; resten ligger uden for radarens dækning).
const COVER_LAT: RangeInclusive<f64> = 53.5..=59.0;
const COVER_LON: RangeInclusive<f64> = 6.0..=16.5;

pub fn router(st: Arc<AppState>) -> Router {
    let api = Router::new()
        .route(&format!("{API}/plan"), get(api_plan))
        .route(&format!("{API}/local"), get(api_local))
        .route(&format!("{API}/radar"), get(api_radar))
        .route("/api/plan.json", get(api_plan_json))
        .route("/api/{*rest}", any(gone))
        .layer(tower_http::compression::CompressionLayer::new().br(true).zstd(true).gzip(true));
    Router::new()
        .merge(api)
        .route("/health", get(health))
        .fallback(static_file)
        .layer(axum::middleware::map_response(security_headers))
        .with_state(st)
}

// ---------- parametre ----------

#[derive(Deserialize)]
struct PlanQ {
    dir: Option<String>,
    speed: Option<f32>,
    fresh: Option<u8>,
}

impl PlanQ {
    fn to_work(&self) -> Result<bool> {
        match self.dir.as_deref() {
            Some("to-work") => Ok(true),
            Some("to-home") | None => Ok(false),
            Some(_) => Err(Error::BadRequest("dir skal være to-work eller to-home")),
        }
    }

    fn speed(&self, default: u8) -> Result<u8> {
        match self.speed {
            None => Ok(default),
            // NaN og uendelig afvises: de ville ellers ende som fart 0 og en uendeligt lang tur.
            Some(v) if v.is_finite() => Ok(v.clamp(config::SPEED_RANGE.0, config::SPEED_RANGE.1).round() as u8),
            Some(_) => Err(Error::BadRequest("ugyldig fart")),
        }
    }
}

#[derive(Deserialize)]
struct PointQ {
    lat: Option<f64>,
    lon: Option<f64>,
    fresh: Option<u8>,
}

impl PointQ {
    /// Det ønskede punkt; None hvis intet er angivet.
    fn point(&self) -> Result<Option<(f64, f64)>> {
        match (self.lat, self.lon) {
            (None, None) => Ok(None),
            // contains() er false for NaN, så ugyldige tal ender også her
            (Some(lat), Some(lon)) if COVER_LAT.contains(&lat) && COVER_LON.contains(&lon) => Ok(Some((lat, lon))),
            (Some(_), Some(_)) => Err(Error::BadRequest("Positionen ligger uden for radarens dækning")),
            _ => Err(Error::BadRequest("lat og lon skal angives sammen")),
        }
    }
}

// ---------- API ----------

async fn get_plan(st: &AppState, q: &PlanQ) -> Result<Arc<Plan>> {
    let (to_work, speed, fresh) = (q.to_work()?, q.speed(st.cfg.speed_kmh)?, q.fresh == Some(1));
    if fresh {
        st.radar.refresh(&st.http, MANUAL_REFRESH_GAP).await;
    }
    let key = (to_work, speed, st.radar.snapshot().latest().unwrap_or(0));
    if !fresh && let Some(p) = st.plans.fresh(&key, plan::CACHE_TTL) {
        return Ok(p);
    }
    let p = Arc::new(plan::plan(st, to_work, speed, fresh).await?);
    st.plans.put(key, p.clone());
    Ok(p)
}

/// Svar i bitcode (kompakt binært format, dekodes af WASM-frontenden).
fn binary<T: bitcode::Encode>(v: &T) -> Response {
    ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], bitcode::encode(v)).into_response()
}

async fn api_plan(State(st): St, Query(q): Query<PlanQ>) -> Result<Response> {
    Ok(binary(&*get_plan(&st, &q).await?))
}

/// Samme plan som JSON (til fejlsøgning).
async fn api_plan_json(State(st): St, Query(q): Query<PlanQ>) -> Result<Response> {
    let json = serde_json::to_vec(&*get_plan(&st, &q).await?).map_err(|e| Error::upstream("json", e))?;
    Ok(([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], json).into_response())
}

/// Model-udsigt for et punkt ("Her").
async fn api_local(State(st): St, Query(q): Query<PointQ>) -> Result<Response> {
    let (lat, lon) = q.point()?.ok_or(Error::BadRequest("lat og lon mangler"))?;
    Ok(binary(&local::local(&st, lat, lon, q.fresh == Some(1)).await?))
}

/// Radarpakke (bitcode + brotli, forkomprimeret) for pendlerruten eller for området omkring et punkt.
/// ETag = region + tidspunkt for seneste billede.
async fn api_radar(State(st): St, Query(q): Query<PointQ>, headers: HeaderMap) -> Result<Response> {
    if q.fresh == Some(1) {
        st.radar.refresh(&st.http, MANUAL_REFRESH_GAP).await;
    }
    let region = match q.point()? {
        Some((lat, lon)) => st.radar.region_at(lat, lon).await?,
        None => st.radar.home()?,
    };
    let etag = HeaderValue::from_str(&region.etag).expect("etag er ascii");
    if headers.get(header::IF_NONE_MATCH) == Some(&etag) {
        return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response());
    }
    let h = [
        (header::CONTENT_TYPE, HeaderValue::from_static("application/octet-stream")),
        (header::CONTENT_ENCODING, HeaderValue::from_static("br")),
        (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        (header::ETAG, etag),
    ];
    Ok((h, region.pack_br.clone()).into_response())
}

/// Ukendte API-stier, typisk en gammel klient efter en opdatering: den genindlæser sig selv på 410.
async fn gone() -> Response {
    (StatusCode::GONE, [(header::CACHE_CONTROL, "no-store")], "Appen er blevet opdateret – genindlæs siden").into_response()
}

async fn health(State(st): St) -> Response {
    let age = st.radar.snapshot().latest().map(|t| crate::now() - t);
    let body = serde_json::json!({ "ok": true, "radarAgeSec": age, "radarOk": !st.radar.failing() }).to_string();
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], body).into_response()
}

// ---------- sikkerhedsheaders (på alle svar) ----------

async fn security_headers(mut res: Response) -> Response {
    const FIXED: [(HeaderName, &str); 7] = [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::X_FRAME_OPTIONS, "DENY"),
        // OpenStreetMaps flisepolitik kræver en Referer, så den beholdes (kun origin) på tværs af sites.
        (header::REFERRER_POLICY, "strict-origin-when-cross-origin"),
        (header::STRICT_TRANSPORT_SECURITY, "max-age=31536000"),
        (HeaderName::from_static("permissions-policy"), "geolocation=(self), camera=(), microphone=(), payment=(), usb=(), interest-cohort=()"),
        (HeaderName::from_static("cross-origin-opener-policy"), "same-origin"),
        (HeaderName::from_static("cross-origin-resource-policy"), "same-origin"),
    ];
    let h = res.headers_mut();
    for (name, value) in FIXED {
        h.insert(name, HeaderValue::from_static(value));
    }
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    res
}

/// Content-Security-Policy: alt kommer fra os selv, undtagen kortfliserne. Ingen inline-scripts
/// (Trunks loader flyttes ud i en fil ved opstart, se `assets`), så politikken er den samme i hver version.
pub const CSP: &str = "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; \
    img-src 'self' data: blob: https://tile.openstreetmap.org; connect-src 'self'; manifest-src 'self'; \
    object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

// ---------- statiske filer (indlejret frontend) ----------

async fn static_file(State(st): St, method: Method, uri: Uri, headers: HeaderMap) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET, HEAD")]).into_response();
    }
    let path = if uri.path() == "/" { "/index.html" } else { uri.path() };
    let Some(a) = st.assets.files.get(path) else { return (StatusCode::NOT_FOUND, "Ikke fundet").into_response() };
    let mut h = HeaderMap::new();
    h.insert(header::ETAG, a.etag.clone());
    h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if a.immutable { "public, max-age=31536000, immutable" } else { "no-cache" }));
    if headers.get(header::IF_NONE_MATCH) == Some(&a.etag) {
        return (StatusCode::NOT_MODIFIED, h).into_response();
    }
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(a.mime));
    let accepts = |enc: &str| headers.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).is_some_and(|v| v.split(',').any(|e| e.trim().split(';').next() == Some(enc)));
    let body = match (&a.br, &a.gz) {
        (Some(br), _) if accepts("br") => {
            h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
            br.clone()
        }
        (_, Some(gz)) if accepts("gzip") => {
            h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            gz.clone()
        }
        _ => a.body.clone(),
    };
    (h, body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_validated() {
        let q = |speed| PlanQ { dir: None, speed, fresh: None };
        assert_eq!(q(None).speed(18).unwrap(), 18);
        assert_eq!(q(Some(22.4)).speed(18).unwrap(), 22);
        assert_eq!(q(Some(1000.0)).speed(18).unwrap(), 40);
        assert_eq!(q(Some(-5.0)).speed(18).unwrap(), 8);
        // NaN gav tidligere fart 0 -> uendelig tur -> serveren gik ned
        assert!(q(Some(f32::NAN)).speed(18).is_err());
        assert!(q(Some(f32::INFINITY)).speed(18).is_err());
    }

    #[test]
    fn direction_and_point_are_validated() {
        let dir = |d: Option<&str>| PlanQ { dir: d.map(String::from), speed: None, fresh: None }.to_work();
        assert!(dir(Some("to-work")).unwrap() && !dir(Some("to-home")).unwrap() && !dir(None).unwrap());
        assert!(dir(Some("sideways")).is_err());

        let pt = |lat, lon| PointQ { lat, lon, fresh: None }.point();
        assert_eq!(pt(None, None).unwrap(), None);
        assert_eq!(pt(Some(56.46), Some(10.04)).unwrap(), Some((56.46, 10.04)));
        assert!(pt(Some(56.46), None).is_err());
        assert!(pt(Some(48.85), Some(2.35)).is_err(), "Paris er uden for dækningen");
        assert!(pt(Some(f64::NAN), Some(10.0)).is_err());
    }

    #[test]
    fn csp_is_strict() {
        assert!(CSP.contains("script-src 'self' 'wasm-unsafe-eval';"), "ingen inline-scripts, ingen eval");
        assert!(!CSP.contains("'unsafe-eval'") && !CSP.contains("https: "));
        assert!(CSP.contains("frame-ancestors 'none'") && CSP.contains("object-src 'none'"));
        assert!(HeaderValue::from_str(CSP).is_ok());
    }
}
