//! Regn·cykel server: axum + tokio. Én binær med API, radar og indlejret WASM-frontend.
mod assets;
mod backtest;
mod config;
mod model;
mod plan;
mod radar;
mod route;

#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use axum::Router;
use axum::body::Body;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct AppState {
    pub cfg: config::Config,
    pub http: reqwest::Client,
    pub radar: radar::Radar,
    pub model: model::Model,
    pub router: route::Router,
    assets: assets::Assets,
    csp: HeaderValue,
    plan_cache: Mutex<HashMap<(bool, u8, i64), (Instant, Arc<regn_core::api::Plan>)>>,
}
type St = State<Arc<AppState>>;

fn http_client() -> reqwest::Client {
    let provider = Arc::new(rustls_graviola::default_provider());
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let mut tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("tls versions")
        .with_root_certificates(roots)
        .with_no_client_auth();
    tls.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
    reqwest::Client::builder()
        .user_agent(config::USER_AGENT)
        .tls_backend_preconfigured(tls)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .expect("http client")
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64
}

fn sec_headers(h: &mut HeaderMap, csp: &HeaderValue) {
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("strict-origin-when-cross-origin"));
    h.insert(header::CONTENT_SECURITY_POLICY, csp.clone());
}

// ---------- API ----------

#[derive(Deserialize)]
struct PlanQ {
    dir: Option<String>,
    speed: Option<f32>,
}

async fn get_plan(st: &AppState, q: &PlanQ) -> Result<Arc<regn_core::api::Plan>, String> {
    let to_work = q.dir.as_deref() == Some("to-work");
    let speed = q.speed.unwrap_or(st.cfg.speed_kmh as f32).clamp(8.0, 40.0).round() as u8;
    let key = (to_work, speed, st.radar.snap.load().latest.unwrap_or(0));
    if let Some((at, p)) = st.plan_cache.lock().unwrap().get(&key)
        && at.elapsed() < Duration::from_secs(60)
    {
        return Ok(p.clone());
    }
    let p = Arc::new(plan::plan(st, to_work, speed).await?);
    let mut c = st.plan_cache.lock().unwrap();
    if c.len() > 50 {
        c.clear();
    }
    c.insert(key, (Instant::now(), p.clone()));
    Ok(p)
}

fn err(e: String) -> Response {
    eprintln!("[api] {e}");
    (StatusCode::BAD_GATEWAY, e).into_response()
}

/// Turplan som bitcode (kompakt binært format, dekodes af WASM-frontenden).
async fn api_plan(State(st): St, Query(q): Query<PlanQ>) -> Response {
    match get_plan(&st, &q).await {
        Ok(p) => ([(header::CONTENT_TYPE, "application/octet-stream"), (header::CACHE_CONTROL, "no-store")], bitcode::encode(&*p)).into_response(),
        Err(e) => err(e),
    }
}

/// Samme plan som JSON (til fejlsøgning).
async fn api_plan_json(State(st): St, Query(q): Query<PlanQ>) -> Response {
    match get_plan(&st, &q).await {
        Ok(p) => ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], serde_json::to_vec(&*p).unwrap()).into_response(),
        Err(e) => err(e),
    }
}

/// Radar-pakke (bitcode + brotli, forkomprimeret). ETag = tidspunkt for seneste billede.
async fn api_radar(State(st): St, headers: HeaderMap) -> Response {
    let snap = st.radar.snap.load_full();
    let Some(latest) = snap.latest else { return (StatusCode::SERVICE_UNAVAILABLE, "radar ikke klar").into_response() };
    let etag = format!("\"r{latest}\"");
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.as_bytes() == etag.as_bytes()) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
    }
    Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_ENCODING, "br")
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::ETAG, etag)
        .body(Body::from(snap.pack_br.clone()))
        .unwrap()
}

async fn health(State(st): St) -> Response {
    let snap = st.radar.snap.load();
    let age = snap.latest.map(|t| now() - t);
    let e = st.radar.error.lock().unwrap().clone();
    let body = format!(r#"{{"ok":true,"radarAgeSec":{},"radarError":{}}}"#, age.map_or("null".into(), |a| a.to_string()), e.map_or("null".into(), |e| serde_json::to_string(&e).unwrap()));
    ([(header::CONTENT_TYPE, "application/json"), (header::CACHE_CONTROL, "no-store")], body).into_response()
}

// ---------- statiske filer ----------
async fn static_file(State(st): St, uri: Uri, headers: HeaderMap) -> Response {
    let path = if uri.path() == "/" { "/index.html" } else { uri.path() };
    let Some(a) = st.assets.files.get(path) else { return (StatusCode::NOT_FOUND, "not found").into_response() };
    let mut h = HeaderMap::new();
    h.insert(header::ETAG, HeaderValue::from_str(&a.etag).unwrap());
    h.insert(header::VARY, HeaderValue::from_static("Accept-Encoding"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(if a.immutable { "public, max-age=31536000, immutable" } else { "no-cache" }));
    sec_headers(&mut h, &st.csp);
    if headers.get(header::IF_NONE_MATCH).is_some_and(|v| v.as_bytes() == a.etag.as_bytes()) {
        return (StatusCode::NOT_MODIFIED, h).into_response();
    }
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(a.mime));
    let ae = headers.get(header::ACCEPT_ENCODING).and_then(|v| v.to_str().ok()).unwrap_or("");
    let body = match (&a.br, &a.gz) {
        (Some(br), _) if ae.contains("br") => {
            h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("br"));
            br.clone()
        }
        (_, Some(gz)) if ae.contains("gzip") => {
            h.insert(header::CONTENT_ENCODING, HeaderValue::from_static("gzip"));
            gz.clone()
        }
        _ => a.body.clone(),
    };
    (h, body).into_response()
}

// ---------- healthcheck (til FROM scratch-image uden curl/wget) ----------
fn healthcheck(port: u16) -> ! {
    use std::io::{Read, Write};
    let ok = (|| {
        let mut s = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        s.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
        let mut buf = [0u8; 16];
        s.read_exact(&mut buf).ok()?;
        buf.starts_with(b"HTTP/1.0 200").then_some(()).or(buf.starts_with(b"HTTP/1.1 200").then_some(()))
    })()
    .is_some();
    std::process::exit(if ok { 0 } else { 1 })
}

async fn shutdown() {
    let ctrl_c = async { tokio::signal::ctrl_c().await.ok() };
    #[cfg(unix)]
    let term = async { tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("sigterm").recv().await };
    #[cfg(not(unix))]
    let term = std::future::pending::<Option<()>>();
    tokio::select! { _ = ctrl_c => {}, _ = term => {} }
}

#[tokio::main]
async fn main() {
    let cfg = config::Config::from_env();
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        healthcheck(cfg.port);
    }
    if std::env::args().nth(1).as_deref() == Some("backtest") {
        backtest::run(&cfg).await;
        return;
    }
    let assets = assets::load();
    let csp = format!(
        "default-src 'self'; script-src 'self' 'wasm-unsafe-eval' {}; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https://*.tile.openstreetmap.org https://tile.openstreetmap.org; connect-src 'self'; manifest-src 'self'; base-uri 'none'; frame-ancestors 'none'",
        assets.script_hashes.join(" ")
    );
    let center = cfg.center();
    let st = Arc::new(AppState {
        http: http_client(),
        radar: radar::Radar::new(center),
        model: model::Model::new(),
        router: route::Router::new(cfg.via.clone()),
        csp: HeaderValue::from_str(&csp).expect("csp"),
        plan_cache: Mutex::new(HashMap::new()),
        assets,
        cfg,
    });

    // Baggrund: rute med det samme, radar nu og derefter hvert minut.
    {
        let st = st.clone();
        tokio::spawn(async move {
            let _ = st.router.get(&st.http, &st.cfg.work, &st.cfg.home).await;
            let mut tick = tokio::time::interval(Duration::from_secs(60));
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                tick.tick().await;
                if st.radar.refresh(&st.http).await {
                    st.plan_cache.lock().unwrap().clear();
                }
            }
        });
    }

    let api = Router::new()
        .route("/api/plan", get(api_plan))
        .route("/api/plan.json", get(api_plan_json))
        .layer(tower_http::compression::CompressionLayer::new().br(true).zstd(true).gzip(true));
    let app = Router::new()
        .merge(api)
        .route("/api/radar", get(api_radar))
        .route("/health", get(health))
        .fallback(static_file)
        .with_state(st.clone());

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], st.cfg.port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    eprintln!("regn-cykel (Rust) kører på :{}", st.cfg.port);
    axum::serve(listener, app).with_graceful_shutdown(shutdown()).await.expect("server");
}
