//! Hentning af data fra serveren (bitcode) og små browser-hjælpere: localStorage og startvalg.
use crate::text::{hour_now, now};
use js_sys::{Date, Uint8Array};
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// Hent og afkod et API-svar. Fejlteksten er klar til at blive vist til brugeren.
pub async fn get<T: bitcode::DecodeOwned>(url: &str) -> Result<T, String> {
    const OFFLINE: &str = "Ingen forbindelse til serveren";
    let win = web_sys::window().ok_or(OFFLINE)?;
    let resp: web_sys::Response = JsFuture::from(win.fetch_with_str(url)).await.map_err(|_| OFFLINE)?.unchecked_into();
    if resp.status() == 410 {
        // Serveren er opdateret og taler ikke længere denne klients format.
        reload_once();
        return Err("Appen er blevet opdateret – genindlæser…".into());
    }
    if !resp.ok() {
        // Serveren svarer med en kort dansk forklaring ved 4xx/5xx.
        let body = match resp.text() {
            Ok(p) => JsFuture::from(p).await.ok().and_then(|v| v.as_string()).unwrap_or_default(),
            Err(_) => String::new(),
        };
        let plain = !body.is_empty() && body.len() < 120 && !body.contains('<');
        return Err(if plain { body } else { format!("Serverfejl ({})", resp.status()) });
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(|_| OFFLINE)?).await.map_err(|_| OFFLINE)?;
    bitcode::decode(&Uint8Array::new(&buf).to_vec()).map_err(|_| "Uventet svar fra serveren".to_string())
}

/// Genindlæs siden for at hente en ny version — højst én gang i minuttet, så det aldrig bliver en løkke.
fn reload_once() {
    let last = store_get("reloadedAt").and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    if now() - last > 60.0 {
        store_set("reloadedAt", &now().to_string());
        if let Some(w) = web_sys::window() {
            let _ = w.location().reload();
        }
    }
}

// ---------- localStorage ----------

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}
pub fn store_get(k: &str) -> Option<String> {
    storage()?.get_item(k).ok()?
}
pub fn store_set(k: &str, v: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item(k, v);
    }
}

// ---------- startvalg ----------

fn today() -> String {
    Date::new_0().to_date_string().as_string().unwrap_or_default()
}
fn is_morning() -> bool {
    hour_now() < 11
}

/// Retning ved start: om morgenen (før kl. 11) "til arbejde", ellers "hjem".
/// Et manuelt valg huskes resten af halvdagen.
pub fn initial_to_work() -> bool {
    let morning = is_morning();
    if let Some(s) = store_get("dirChoice")
        && let [day, half, dir] = s.split('|').collect::<Vec<_>>()[..]
        && day == today()
        && half == morning.to_string()
    {
        return dir == "work";
    }
    morning
}

pub fn remember_dir(to_work: bool) {
    store_set("dirChoice", &format!("{}|{}|{}", today(), is_morning(), if to_work { "work" } else { "home" }));
}

/// `?m=arbejde|hjem|her` (genveje fra hjemmeskærmen).
pub fn url_mode() -> Option<String> {
    let search = web_sys::window()?.location().search().ok()?;
    web_sys::UrlSearchParams::new_with_str(&search).ok()?.get("m")
}
