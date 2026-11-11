//! App-komponenten: opretter tilstanden, binder den til kortet (effekter) og lægger siden ud.
use crate::map;
use crate::store::{Mode, Store};
use crate::text;
use crate::ui::commute::{CommuteHero, Departures, Places, Trip};
use crate::ui::here::{HereHero, MinuteChart, Showers};
use crate::ui::map_panel::MapPanel;
use crate::ui::topbar::{ModeSwitch, TopBar};
use crate::ui::{Sources, StaleBanner, rate_css};
use leptos::prelude::*;
use regn_core::geo::destination;
use std::time::Duration;
use wasm_bindgen::JsCast;

/// Mærker på bygernes vej mod stedet: "regnen der er her nu, rammer om X minutter".
const TRACK_MINUTES: [f64; 4] = [15.0, 30.0, 60.0, 90.0];

#[component]
pub fn App() -> impl IntoView {
    let s = Store::new();
    provide_context(s);
    let map_ref = NodeRef::<leptos::html::Div>::new();
    let map_ready = RwSignal::new(false);
    let here = Memo::new(move |_| s.mode.get() == Mode::Here);

    // Start kortet når <div> er monteret, og hent data.
    Effect::new(move |_| {
        if let Some(el) = map_ref.get()
            && !map_ready.get_untracked()
        {
            let on_view = map::OnView::new(move |south, west, north, east, w: f64, h: f64| s.on_view([[south, west], [north, east]], w as usize, h as usize));
            let on_click = map::OnClick::new(move |lat, lon, preview| s.on_map_click(lat, lon, preview));
            map::init_map(&el, &on_view, &on_click);
            // Kortet lever lige så længe som siden, så det gør dets callbacks også.
            on_view.forget();
            on_click.forget();
            map_ready.set(true);
            if s.mode.get_untracked() == Mode::Here && s.spot.get_untracked().is_none_or(|p| p.gps) {
                s.locate();
            }
            s.load(false);
        }
    });

    // "Nu" tikker hvert 15. sekund; data hentes hvert minut og når appen vises igen (telefon i lommen).
    // I "Her" med GPS følger stedet med, når enheden har flyttet sig.
    let visible = || document().visibility_state() == web_sys::VisibilityState::Visible;
    set_interval(move || s.now.set(text::now()), Duration::from_secs(15));
    set_interval(
        move || {
            if visible() {
                s.refresh_in_place();
            }
        },
        Duration::from_secs(60),
    );
    set_interval(move || s.play_tick(), Duration::from_millis(60));
    let wake = move |_| {
        if visible() {
            s.back_to_now();
            s.refresh_in_place();
        }
    };
    let _ = window_event_listener_untyped("visibilitychange", wake);
    let _ = window_event_listener_untyped("online", wake);

    // Tastaturgenveje.
    let _ = window_event_listener(leptos::ev::keydown, move |ev| {
        if ev.ctrl_key() || ev.meta_key() || ev.alt_key() {
            return;
        }
        let tag = ev.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).map(|e| e.tag_name()).unwrap_or_default();
        if matches!(tag.as_str(), "INPUT" | "TEXTAREA" | "SELECT") {
            return;
        }
        match ev.key().as_str() {
            "r" | "R" => s.load(true),
            "1" => s.set_mode(Mode::ToWork),
            "2" => s.set_mode(Mode::ToHome),
            "3" => s.set_mode(Mode::Here),
            "ArrowLeft" => s.step(-5.0),
            "ArrowRight" => s.step(5.0),
            "Escape" => s.map_full.set(false),
            // mellemrum på en knap betyder "tryk på knappen"
            " " if !matches!(tag.as_str(), "BUTTON" | "SUMMARY" | "A") => {
                ev.prevent_default();
                s.toggle_play();
            }
            _ => {}
        }
    });

    // Kortet følger "nu", indtil brugeren selv vælger et tidspunkt.
    Effect::new(move |_| {
        let now = s.now.get();
        if s.follow_now.get() {
            s.view_t.set((now / 60.0).round() * 60.0);
        }
    });

    // Tegn radaren for kortets tidspunkt (i WASM) — også når data eller kortudsnit skifter.
    Effect::new(move |_| {
        s.radar_rev.track();
        s.view_rev.track();
        s.draw_radar(s.view_t.get());
    });

    // Rute (farvet efter regnen på den valgte tur) og nåle. I "Her"-visningen ryddes ruten.
    Effect::new(move |_| {
        if !map_ready.get() {
            return;
        }
        if here.get() {
            return map::clear_route();
        }
        let (Some(p), Some(d), Some(path)) = (s.plan.get(), s.sel_dep.get(), s.path.get()) else { return };
        let k = d.profile.len().max(1) as f64;
        let (segs, colors) = (js_sys::Array::new(), js_sys::Array::new());
        for (j, rate) in d.profile.iter().enumerate() {
            segs.push(&map::flat(&path.slice(j as f64 / k, (j + 1) as f64 / k)));
            colors.push(&rate_css(*rate, "#34d399").into());
        }
        map::set_route(&map::flat(&p.route.coords), &segs, &colors, if p.to_work { "work" } else { "home" });
        map::set_pins(p.from.lat, p.from.lon, &p.from.name, p.to.lat, p.to.lon, &p.to.name);
    });

    // Cyklen på ruten ved kortets tidspunkt.
    Effect::new(move |_| {
        if !map_ready.get() || here.get() {
            return;
        }
        let (Some(p), Some(d), Some(path)) = (s.plan.get(), s.sel_dep.get(), s.path.get()) else { return };
        let done = (s.view_t.get() - d.t as f64) / (p.route.ride_min as f64 * 60.0);
        if (-0.05..=1.05).contains(&done) {
            let at = path.at(done.clamp(0.0, 1.0));
            map::set_bike(at.lat, at.lon, true);
        } else {
            map::set_bike(0.0, 0.0, false);
        }
    });

    // "Her": prikken på kortet og linjen bygerne kommer ad.
    Effect::new(move |_| {
        if !map_ready.get() {
            return;
        }
        let spot = s.spot.get().filter(|_| here.get());
        match spot {
            Some(p) => map::set_spot(p.lat, p.lon, p.accuracy, true),
            None => map::set_spot(0.0, 0.0, 0.0, false),
        }
        let mut track: Vec<f64> = Vec::new();
        if let (Some(p), Some(m)) = (spot, s.motion.get().filter(|m| m.ok && m.kmh > 3.0)) {
            track.extend([p.lat, p.lon, 0.0]);
            for min in TRACK_MINUTES {
                let [lat, lon] = destination([p.lat, p.lon], m.from_deg as f64, m.kmh as f64 / 60.0 * min * 1000.0);
                track.extend([lat, lon, min]);
            }
        }
        map::set_track(&js_sys::Float64Array::from(&track[..]));
    });

    // Første gang "Her" har et sted: flyt kortet derhen.
    Effect::new(move |was: Option<bool>| {
        let is_here = here.get() && map_ready.get();
        if is_here
            && was != Some(true)
            && let Some(p) = s.spot.get_untracked()
        {
            map::fly_to(p.lat, p.lon, 10.0);
        }
        is_here
    });

    // Fuld skærm (mobil): lås siden bagved og lad kortet tage imod træk.
    Effect::new(move |_| {
        let full = s.map_full.get();
        if map_ready.get() {
            map::set_full(full);
        }
        if let Some(body) = document().body() {
            let _ = body.class_list().toggle_with_force("map-open", full);
        }
    });

    view! {
        <TopBar/>
        <ModeSwitch/>
        <main class="layout">
            <section class="panel">
                <StaleBanner/>
                {move || {
                    if here.get() {
                        view! { <HereHero/><MinuteChart/><Showers/> }.into_any()
                    } else {
                        view! { <CommuteHero/><Departures/><Trip/><Places/> }.into_any()
                    }
                }}
                <Sources/>
            </section>
            <MapPanel map_ref/>
        </main>
        {move || s.notice.get().map(|n| view! { <div class="toast" role="status">{n}</div> })}
    }
}
