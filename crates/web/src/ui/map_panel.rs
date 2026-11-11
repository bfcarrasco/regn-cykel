//! Kortet med radar: tidsmærkat, knapper, signaturforklaring og afspiller.
use super::icons::{self, icon};
use crate::map;
use crate::store::{Geo, Mode, Store};
use crate::text::{self, hm};
use leptos::prelude::*;
use regn_core::render;

#[component]
pub fn MapPanel(map_ref: NodeRef<leptos::html::Div>) -> impl IntoView {
    let s = expect_context::<Store>();
    let here = move || s.mode.get() == Mode::Here;
    // tidspunkt -> procent af tidslinjen
    let pct = move |t: f64| s.span.get().map_or(50.0, |(start, _, end)| ((t - start) / (end - start) * 100.0).clamp(0.0, 100.0));
    // Skydeknappens midte følger ikke helt procenten (den er 18 px bred), så mærker forskydes tilsvarende.
    let at = move |p: f64| format!("left:calc({p:.2}% + {:.1}px)", 9.0 - 18.0 * p / 100.0);
    let locate = move |_| {
        if !here() {
            s.set_mode(Mode::Here);
        }
        s.locate();
    };

    view! {
        <section class="mapwrap" class:full=move || s.map_full.get()>
            <div id="map" node_ref=map_ref role="application" aria-label="Kort med regnradar"></div>

            <div class="map-time">
                <span class="badge" class:fc=move || s.radar_fc.get()>{move || if s.radar_fc.get() { "Prognose" } else { "Radar" }}</span>
                <b>{move || hm(s.view_t.get() as i64)}</b>
                <span class="note">{move || text::relative(s.view_t.get(), s.now.get())}</span>
                {move || (!s.follow_now.get()).then(|| view! { <button class="link" on:click=move |_| s.back_to_now()>"Til nu"</button> })}
            </div>

            <div class="map-tools">
                <button class="fab close" aria-label="Luk kortet" title="Luk kortet (Esc)" on:click=move |_| s.map_full.set(false)>{icon(icons::CLOSE)}</button>
                <button class="fab" class:on=here class:busy=move || s.geo.get() == Geo::Locating aria-label="Gå til min position" title="Gå til min position" on:click=locate>{icon(icons::LOCATE)}</button>
                {move || (!here()).then(|| view! { <button class="fab" aria-label="Vis hele ruten" title="Vis hele ruten" on:click=move |_| map::fit_route()>{icon(icons::ROUTE)}</button> })}
                <button class="fab open" aria-label="Åbn kortet i fuld skærm" title="Fuld skærm" on:click=move |_| s.map_full.set(true)>{icon(icons::EXPAND)}</button>
            </div>

            <div class="map-legend" aria-hidden="true">
                <span>"let"</span><i style=format!("background:{}", render::css_gradient())></i><span>"skybrud"</span>
            </div>

            {move || here().then(|| view! { <p class="map-hint">{icon(icons::PIN)}"Tryk på kortet for at vælge et andet sted"</p> })}

            <div class="player">
                <button class="play" aria-label=move || if s.playing.get() { "Pause" } else { "Afspil radar" } title="Afspil / pause (mellemrum)" on:click=move |_| s.toggle_play()>
                    <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path fill="currentColor" d=move || if s.playing.get() { "M7 5h4v14H7zM13 5h4v14h-4z" } else { "M8 5v14l11-7z" }></path></svg>
                </button>
                <div class="track">
                    // prognose-delen af tidslinjen
                    <i class="future" style=move || s.span.get().map_or(String::new(), |(_, latest, _)| format!("left:{:.2}%", pct(latest)))></i>
                    <input type="range" aria-label="Tidspunkt for radar" step="60"
                        min=move || s.span.get().map_or(0.0, |x| x.0).to_string()
                        max=move || s.span.get().map_or(1.0, |x| x.2).to_string()
                        prop:value=move || { s.span.track(); s.view_t.get().to_string() }
                        on:input=move |ev| {
                            if let Ok(t) = event_target_value(&ev).parse::<f64>() {
                                s.show_time(t);
                            }
                        }/>
                    <div class="nowmark" style=move || at(pct(s.now.get()))><span>"nu"</span></div>
                    <div class="ends" aria-hidden="true">
                        <span>{move || s.span.get().map(|x| hm(x.0 as i64))}</span>
                        <span>{move || s.span.get().map(|x| hm(x.2 as i64))}</span>
                    </div>
                </div>
            </div>
        </section>
    }
}
