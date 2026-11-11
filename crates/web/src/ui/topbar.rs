//! Topbjælke (mærke, opdatér, indstillinger) og vælgeren mellem de tre visninger.
use super::icons::{self, icon};
use crate::store::{Mode, Store};
use crate::text;
use leptos::prelude::*;
use std::time::Duration;

/// Vælger mellem de to cykelture og "Her". Ligger øverst på store skærme og som bundmenu på mobil.
#[component]
pub fn ModeSwitch() -> impl IntoView {
    let s = expect_context::<Store>();
    let tab = move |m: Mode, d: &'static str, label: &'static str, hint: &'static str| {
        view! {
            <button role="tab" class="mode" class:on=move || s.mode.get() == m aria-selected=move || (s.mode.get() == m).to_string() title=hint on:click=move |_| s.set_mode(m)>
                {icon(d)}
                <span>{label}</span>
            </button>
        }
    };
    view! {
        <nav class="modes" role="tablist" aria-label="Vælg visning">
            {tab(Mode::ToWork, icons::WORK, "Til arbejde", "Cykelturen fra hjem til arbejde (1)")}
            {tab(Mode::ToHome, icons::HOME, "Til hjem", "Cykelturen fra arbejde og hjem (2)")}
            {tab(Mode::Here, icons::LOCATE, "Her", "Regn over din position, minut for minut (3)")}
        </nav>
    }
}

#[component]
pub fn TopBar() -> impl IntoView {
    let s = expect_context::<Store>();
    // Ikonet drejer mindst en omgang, så et hurtigt svar også kan ses.
    let kick = RwSignal::new(false);
    let refresh = move |_| {
        kick.set(true);
        set_timeout(move || kick.set(false), Duration::from_millis(700));
        s.load(true);
    };
    let state = move || if s.error.with(|e| e.is_some()) { "bad" } else if s.updated.with(|u| u.is_some()) { "ok" } else { "wait" };
    let label = move || match (s.error.get(), s.updated.get()) {
        (Some(_), Some(t)) => format!("Ikke opdateret siden {}", text::hm(t as i64)),
        (Some(_), None) => "Ingen forbindelse".to_string(),
        (None, Some(t)) => format!("Opdateret {}", text::hm(t as i64)),
        (None, None) => "Henter…".to_string(),
    };

    // Fart: vis værdien mens der trækkes, gem når der slippes.
    let dragging = RwSignal::new(None::<u8>);
    let speed = move || {
        dragging.get().unwrap_or_else(|| match s.speed.get() {
            0 => s.plan.with(|p| p.as_ref().map_or(18, |p| p.speed_kmh)),
            v => v,
        })
    };

    view! {
        <header class="topbar">
            <div class="brand">
                <img src="/icons/icon.svg" alt="" width="28" height="28"/>
                <span>"Regn"<i>"·"</i>"cykel"</span>
            </div>
            <div class="tools">
                <span class=move || format!("fresh {}", state()) aria-live="polite"><i></i><span>{label}</span></span>
                <button class="tool" class:spin=move || s.loading.get() || kick.get() aria-label="Opdatér: hent nyeste data" title="Hent nyeste data (R)" on:click=refresh>
                    {icon(icons::REFRESH)}
                </button>
                <details class="settings">
                    <summary class="tool" aria-label="Indstillinger" title="Indstillinger">{icon(icons::SLIDERS)}</summary>
                    <div class="pop">
                        <label for="speed">"Din fart"<b>{move || speed().to_string()}" km/t"</b></label>
                        <input id="speed" type="range" min="10" max="32" step="1" prop:value=move || speed().to_string()
                            on:input=move |ev| dragging.set(event_target_value(&ev).parse().ok())
                            on:change=move |ev| {
                                dragging.set(None);
                                if let Ok(v) = event_target_value(&ev).parse::<u8>() {
                                    s.set_speed(v);
                                }
                            }/>
                        <p>"Turens varighed – og dermed hvor meget regn du når at få – beregnes ud fra din fart."</p>
                        <p>"Appen åbner på \"Til arbejde\" om morgenen og \"Til hjem\" resten af dagen. Dit eget valg huskes."</p>
                        <p class="keys"><kbd>"R"</kbd>" opdatér "<kbd>"1"</kbd><kbd>"2"</kbd><kbd>"3"</kbd>" visning "<kbd>"␣"</kbd>" afspil "<kbd>"←"</kbd><kbd>"→"</kbd>" spol"</p>
                    </div>
                </details>
            </div>
        </header>
    }
}
