//! Små hjælpere: tid, tal, fetch, localStorage.
use js_sys::{Array, Date, Function, Object, Reflect, Uint8Array};
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;

pub fn now() -> f64 {
    Date::now() / 1000.0
}

fn intl(opts: &[(&str, &str)]) -> Function {
    let o = Object::new();
    for (k, v) in opts {
        let _ = Reflect::set(&o, &JsValue::from_str(k), &JsValue::from_str(v));
    }
    js_sys::Intl::DateTimeFormat::new(&Array::of1(&JsValue::from_str("da-DK")), &o).format()
}

thread_local! {
    static HM: Function = intl(&[("hour", "2-digit"), ("minute", "2-digit"), ("timeZone", "Europe/Copenhagen")]);
    static HOUR: Function = intl(&[("hour", "numeric"), ("hourCycle", "h23"), ("timeZone", "Europe/Copenhagen")]);
}

fn call(f: &Function, t: f64) -> String {
    f.call1(&JsValue::NULL, &Date::new(&JsValue::from_f64(t * 1000.0))).ok().and_then(|v| v.as_string()).unwrap_or_default()
}

/// "17.35" (dansk tid)
pub fn hm(t: i64) -> String {
    HM.with(|f| call(f, t as f64))
}

pub fn hour_now() -> u32 {
    HOUR.with(|f| call(f, now())).trim().parse().unwrap_or(12)
}

/// Dansk tal med højst én decimal ("2,5", "3").
pub fn n1(v: f32) -> String {
    let r = (v * 10.0).round() / 10.0;
    let s = if r.fract() == 0.0 { format!("{r:.0}") } else { format!("{r:.1}") };
    s.replace('.', ",")
}

pub fn mm_text(mm: f32) -> String {
    if mm < 0.05 { "0 mm".into() } else { format!("{} mm", n1(mm)) }
}

pub fn compass(deg: f32) -> &'static str {
    const C: [&str; 8] = ["N", "NØ", "Ø", "SØ", "S", "SV", "V", "NV"];
    C[(((deg % 360.0) + 360.0) % 360.0 / 45.0).round() as usize % 8]
}

pub async fn fetch_bytes(url: &str) -> Result<Vec<u8>, String> {
    let win = web_sys::window().ok_or("no window")?;
    let resp: web_sys::Response = JsFuture::from(win.fetch_with_str(url)).await.map_err(|e| format!("{e:?}"))?.unchecked_into();
    if !resp.ok() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{e:?}"))?).await.map_err(|e| format!("{e:?}"))?;
    Ok(Uint8Array::new(&buf).to_vec())
}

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

/// Retning: om morgenen (før kl. 11) "på arbejde", ellers "hjem". Manuelt valg huskes resten af halvdagen.
pub fn initial_to_work() -> bool {
    let morning = hour_now() < 11;
    let day = Date::new_0().to_date_string().as_string().unwrap_or_default();
    if let Some(s) = store_get("dirChoice")
        && let [d, m, v] = s.split('|').collect::<Vec<_>>()[..]
        && d == day
        && m == morning.to_string()
    {
        return v == "work";
    }
    morning
}

pub fn remember_dir(to_work: bool) {
    let day = Date::new_0().to_date_string().as_string().unwrap_or_default();
    store_set("dirChoice", &format!("{day}|{}|{}", hour_now() < 11, if to_work { "work" } else { "home" }));
}
