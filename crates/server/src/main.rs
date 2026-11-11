//! Regn·cykel server: axum + tokio. Én binær med API, radar og indlejret WASM-frontend.
//!
//! - `http`   – ruter, inputvalidering, sikkerhedsheaders, statiske filer
//! - `plan`   – turplanen (regn pr. afgangstid);  `local` – model-udsigt for et punkt
//! - `radar`  – DMI-radar: hentning, regioner, nowcast-tabeller og radarpakker
//! - `model`  – DMI HARMONIE via Open-Meteo;  `route` – cykelrute via OSM
//! - `cache`, `config`, `error`, `assets`, `backtest`
mod assets;
mod backtest;
mod cache;
mod config;
mod error;
mod http;
mod local;
mod model;
mod plan;
mod radar;
mod route;

#[cfg(target_os = "linux")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

use std::sync::Arc;
use std::time::Duration;

pub struct AppState {
    pub cfg: config::Config,
    pub http: reqwest::Client,
    pub radar: radar::Radar,
    pub model: model::Model,
    pub router: route::Router,
    /// Beregnede planer pr. (retning, fart, seneste radarbillede).
    pub plans: cache::Cache<(bool, u8, i64), Arc<regn_core::api::Plan>>,
    pub assets: assets::Assets,
}

/// Unix-tid i sekunder.
pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// HTTPS-klient uden C-afhængigheder: rustls + graviola og indbyggede rodcertifikater (virker i FROM scratch).
pub fn http_client() -> reqwest::Client {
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
        .https_only(true)
        .redirect(reqwest::redirect::Policy::limited(3))
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(30))
        .pool_idle_timeout(Duration::from_secs(90))
        .build()
        .expect("http client")
}

/// Sundhedstjek til FROM scratch-imaget (ingen curl/wget): spørg vores egen /health.
fn healthcheck(port: u16) -> ! {
    use std::io::{Read, Write};
    let ok = (|| {
        let mut s = std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_secs(3)).ok()?;
        s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
        s.write_all(b"GET /health HTTP/1.0\r\nHost: localhost\r\n\r\n").ok()?;
        let mut buf = [0u8; 12];
        s.read_exact(&mut buf).ok()?;
        (&buf == b"HTTP/1.0 200" || &buf == b"HTTP/1.1 200").then_some(())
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

/// Baggrundsarbejde: hent ruten med det samme, radar nu og derefter hvert minut.
async fn keep_fresh(st: Arc<AppState>) {
    st.router.get(&st.http, &st.cfg.work, &st.cfg.home).await;
    let mut tick = tokio::time::interval(Duration::from_secs(60));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tick.tick().await;
        if st.radar.refresh(&st.http, Duration::ZERO).await {
            st.plans.clear();
        }
    }
}

#[tokio::main]
async fn main() {
    let cfg = config::Config::from_env();
    match std::env::args().nth(1).as_deref() {
        Some("healthcheck") => healthcheck(cfg.port),
        Some("backtest") => return backtest::run(&cfg).await,
        Some(other) => {
            eprintln!("ukendt kommando: {other} (brug: healthcheck | backtest)");
            std::process::exit(2);
        }
        None => {}
    }
    let st = Arc::new(AppState {
        http: http_client(),
        radar: radar::Radar::new(cfg.center()),
        model: model::Model::new(),
        router: route::Router::new(cfg.via.clone()),
        plans: cache::Cache::new(64),
        assets: assets::load(),
        cfg,
    });
    tokio::spawn(keep_fresh(st.clone()));

    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], st.cfg.port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind");
    eprintln!("regn-cykel {} kører på :{}", env!("CARGO_PKG_VERSION"), st.cfg.port);
    axum::serve(listener, http::router(st)).with_graceful_shutdown(shutdown()).await.expect("server");
}
