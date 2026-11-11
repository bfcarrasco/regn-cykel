//! Brugerfladen: komponenterne læser fra `Store` og kalder dens handlinger.
pub mod commute;
pub mod here;
pub mod icons;
pub mod map_panel;
pub mod topbar;

use crate::store::{Mode, Store};
use crate::text::{self, hm};
use leptos::prelude::*;
use regn_core::api::Status;
use regn_core::radar::RAIN_SHOW;
use regn_core::render;

/// CSS-klasse for en farvetone (tørt / lidt regn / vådt).
pub fn tone_class(s: Status) -> &'static str {
    match s {
        Status::Dry => "dry",
        Status::Light => "light",
        Status::Wet => "wet",
    }
}

/// CSS-farve for en regnintensitet — samme farveskala som radaren på kortet. Under synlig regn bruges `dry`.
pub fn rate_css(rate: f32, dry: &str) -> String {
    if rate < RAIN_SHOW { dry.to_string() } else { render::css_color(rate) }
}

/// Banner når data ikke kunne opdateres, men der stadig vises noget (som så kan være forældet).
#[component]
pub fn StaleBanner() -> impl IntoView {
    let s = expect_context::<Store>();
    move || {
        let has_data = if s.mode.get() == Mode::Here { s.series.with(|m| m.is_some()) } else { s.plan.with(|p| p.is_some()) };
        let e = s.error.get().filter(|_| has_data)?;
        Some(view! {
            <div class="banner" role="alert">
                {icons::icon(icons::WARN)}
                <span>{e}" – det viste kan være forældet."</span>
                <button class="btn" on:click=move |_| s.load(true)>"Prøv igen"</button>
            </div>
        })
    }
}

/// Kilder og hvor friske data er.
#[component]
pub fn Sources() -> impl IntoView {
    let s = expect_context::<Store>();
    let lines = move || {
        let now = s.now.get();
        let mut out: Vec<String> = Vec::new();
        match s.span.get() {
            Some((_, latest, _)) => out.push(format!("Radar: DMI kl. {} ({} gammel) · nyt billede hvert 5. minut", hm(latest as i64), text::duration(((now - latest) / 60.0).round().max(0.0) as i64))),
            None => out.push("Radar: ikke tilgængelig lige nu – viser kun DMI's vejrmodel".into()),
        }
        if let Some(m) = s.motion.get().filter(|m| m.ok && m.kmh > 3.0) {
            out.push(format!("Bygerne kommer fra {} med ca. {} km/t (målt på de seneste radarbilleder)", text::compass(m.from_deg), m.kmh.round()));
        }
        out.push("Prognose: radarens bevægelse de første 2 timer, derefter DMI HARMONIE. Beregnet i Rust.".into());
        if s.mode.get() == Mode::Here {
            out.push("Regnen over dit sted beregnes på din egen enhed – serveren får kun et afrundet område.".into());
        } else if let Some(p) = s.plan.get() {
            out.push(format!("Rute: OpenStreetMap ({}) · vejrmodel hentet {}", if p.route.osm { "cykelrute" } else { "luftlinje – ruteopslag fejlede" }, hm(p.model_at)));
        }
        if let Some(t) = s.updated.get() {
            out.push(format!("Opdateret kl. {} · opdateres automatisk hvert minut", hm(t as i64)));
        }
        out.into_iter().map(|l| view! { <div>{l}</div> }).collect_view()
    };
    view! { <footer class="sources">{lines}</footer> }
}
