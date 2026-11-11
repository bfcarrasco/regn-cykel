//! Fælles fejltype. Klienten får en kort, generisk besked; detaljerne (fx svar fra
//! eksterne tjenester) bliver i serverloggen.
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};

#[derive(Debug)]
pub enum Error {
    /// Ugyldige parametre fra klienten.
    BadRequest(&'static str),
    /// En ekstern tjeneste (DMI, Open-Meteo, OSM) fejlede.
    Upstream(String),
    /// Data er ikke klar endnu (fx lige efter opstart).
    NotReady(&'static str),
    /// For mange opslag lige nu.
    Busy,
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    pub fn upstream(context: &str, e: impl std::fmt::Display) -> Self {
        Error::Upstream(format!("{context}: {e}"))
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::BadRequest(m) | Error::NotReady(m) => f.write_str(m),
            Error::Upstream(m) => f.write_str(m),
            Error::Busy => f.write_str("for mange opslag"),
        }
    }
}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Self {
        // without_url: URL'en kan indeholde koordinater og hører ikke hjemme i loggen.
        Error::Upstream(e.without_url().to_string())
    }
}

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, msg) = match &self {
            Error::BadRequest(m) => (StatusCode::BAD_REQUEST, *m),
            Error::NotReady(m) => (StatusCode::SERVICE_UNAVAILABLE, *m),
            Error::Busy => (StatusCode::TOO_MANY_REQUESTS, "For mange opslag lige nu – prøv igen om lidt"),
            Error::Upstream(detail) => {
                eprintln!("[api] {detail}");
                (StatusCode::BAD_GATEWAY, "Vejrdata kunne ikke hentes lige nu")
            }
        };
        (status, [(axum::http::header::CACHE_CONTROL, "no-store")], msg).into_response()
    }
}
