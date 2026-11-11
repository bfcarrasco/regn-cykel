//! "Her"-visningen: hvornår regner det over ét sted — din position eller et punkt valgt på kortet.
use super::icons::{self, icon};
use super::{rate_css, tone_class};
use crate::store::{Geo, Store};
use crate::text::{self, duration, hm, mm_text, n1};
use leptos::prelude::*;
use regn_core::nowcast::{self, Minute, Wet, intensity_word};
use regn_core::render::level;

/// Hvor stedet kommer fra + knapper til at finde positionen igen.
fn spot_line(s: Store) -> impl IntoView {
    let what = move || match s.spot.get() {
        Some(p) if p.gps && p.accuracy > 0.0 => format!("Din position (± {} m)", (p.accuracy.round() as i64).max(5)),
        Some(p) if p.gps => "Din seneste position".into(),
        Some(_) => "Valgt sted på kortet".into(),
        None => "Intet sted valgt".into(),
    };
    view! {
        <div class="dir">
            <span class="dir-tag">{icon(icons::LOCATE)}"Her"</span>
            <span class="dir-route"><b>{what}</b></span>
        </div>
    }
}

fn geo_problem(g: Geo) -> Option<&'static str> {
    match g {
        Geo::Denied => Some("Du har ikke givet siden adgang til din position. Tillad placering i browseren – eller tryk på kortet for at vælge et sted."),
        Geo::Blocked => Some("Positionstjenesten er slået fra for dette site. Tryk på kortet for at vælge et sted i stedet."),
        Geo::Unavailable => Some("Din position kunne ikke findes lige nu. Prøv igen – eller tryk på kortet for at vælge et sted."),
        Geo::Unsupported => Some("Din browser kan ikke oplyse din position. Tryk på kortet for at vælge et sted."),
        Geo::Idle | Geo::Locating => None,
    }
}

#[component]
pub fn HereHero() -> impl IntoView {
    let s = expect_context::<Store>();
    let locate_btn = move |label: &'static str| {
        view! {
            <button class="btn" class:busy=move || s.geo.get() == Geo::Locating on:click=move |_| s.locate()>
                {icon(icons::LOCATE)}{move || if s.geo.get() == Geo::Locating { "Finder dig…" } else { label }}
            </button>
        }
    };
    move || {
        let problem = geo_problem(s.geo.get()).map(|msg| view! { <p class="warn">{icon(icons::WARN)}<span>{msg}</span></p> });
        let Some(_) = s.spot.get() else {
            // Intet sted endnu: bed om position eller et tryk på kortet.
            let locating = s.geo.get() == Geo::Locating;
            return view! {
                <article class="hero" class:loading=locating>
                    {spot_line(s)}
                    <h1>{if locating { "Finder dig…" } else { "Regn over dig" }}</h1>
                    <p class="sub">"Se minut for minut hvornår bygerne rammer dig – beregnet ud fra radarens bevægelse. Brug din position, eller tryk på kortet for at vælge et sted."</p>
                    {problem}
                    <div class="chips">{locate_btn("Brug min position")}</div>
                </article>
            }
            .into_any();
        };
        let outlook = s.series.get().and_then(|m| nowcast::outlook(&m));
        let Some(o) = outlook else {
            // Enten henter vi stadig, eller også kunne data for stedet ikke hentes.
            let failed = s.error.get().filter(|_| !s.loading.get());
            let waiting = failed.is_none();
            let (title, sub) = failed.map_or(("\u{a0}", "\u{a0}".to_string()), |e| ("Ingen data her", e));
            return view! {
                <article class="hero" class:loading=waiting class:wet=!waiting>
                    {spot_line(s)}
                    <h1>{title}</h1>
                    <p class="sub">{sub}</p>
                    {problem}
                    <div class="chips">{locate_btn("Find mig")}</div>
                </article>
            }
            .into_any();
        };
        let h = text::here_headline(&o, s.now.get());
        let weather = s.local.get().map(|l| {
            view! {
                <span class="chip">{icon(icons::TEMP)}{format!("{}° (føles {}°)", l.now.temp.round(), l.now.feels.round())}</span>
                <span class="chip">{icon(icons::WIND)}{format!("{} m/s fra {}", n1(l.now.wind), text::compass(l.now.wind_dir))}</span>
            }
        });
        let clouds = s.motion.get().filter(|m| m.ok && m.kmh > 3.0).map(|m| view! { <span class="chip">{icon(icons::ARROW)}{format!("Bygerne kommer fra {} · {} km/t", text::compass(m.from_deg), m.kmh.round())}</span> });
        view! {
            <article class=format!("hero {}", tone_class(h.tone)) aria-live="polite">
                {spot_line(s)}
                <h1>{h.title}</h1>
                <p class="sub">{h.sub}</p>
                {problem}
                <div class="chips">{clouds}{weather}{locate_btn("Find mig")}</div>
            </article>
        }
        .into_any()
    }
}

const CHART_H: f32 = 64.0;

/// Søjlediagram som SVG-tekst: én søjle pr. minut, højde og farve efter intensitet,
/// gennemsigtighed efter hvor sikker regnen er. Indeholder kun tal beregnet her — ingen tekst udefra.
fn chart_svg(m: &[Minute]) -> String {
    use std::fmt::Write;
    let n = m.len();
    let mut svg = format!(r#"<svg viewBox="0 0 {n} {CHART_H}" preserveAspectRatio="none" aria-hidden="true">"#);
    // Baggrund for den del hvor DMI's model vejer tungest (mindre præcis end radaren).
    if let Some(i) = m.iter().position(|x| x.rain.radar < 0.5) {
        let _ = write!(svg, r#"<rect class="model" x="{i}" y="0" width="{}" height="{CHART_H}"/>"#, n - i);
    }
    for rate in [0.5f32, 2.0, 8.0] {
        let y = CHART_H * (1.0 - level(rate) / 255.0);
        let _ = write!(svg, r#"<line class="guide" x1="0" x2="{n}" y1="{y:.1}" y2="{y:.1}"/>"#);
    }
    for (i, x) in m.iter().enumerate() {
        let (rate, prob) = (x.rain.rate, x.rain.prob.clamp(0.0, 1.0));
        let (h, fill, alpha) = match nowcast::wetness(&x.rain) {
            Wet::Dry => continue,
            // dæmpet søjle: risiko for dråber, men næppe egentlig regn
            Wet::Maybe => (CHART_H * (0.06 + 0.92 * level(rate) / 255.0), "var(--maybe)".to_string(), 1.0),
            Wet::Rain => (CHART_H * (0.08 + 0.92 * level(rate.max(0.15)) / 255.0), rate_css(rate.max(0.15), ""), 0.55 + 0.45 * prob),
        };
        let _ = write!(svg, r#"<rect x="{i}" y="{:.1}" width="1.04" height="{h:.1}" fill="{fill}" fill-opacity="{alpha:.2}"/>"#, CHART_H - h);
    }
    svg.push_str("</svg>");
    svg
}

#[component]
pub fn MinuteChart() -> impl IntoView {
    let s = expect_context::<Store>();
    // (første minut, antal sekunder diagrammet dækker)
    let range = move || s.series.with(|m| m.as_ref().and_then(|m| Some((m.first()?.t as f64, (m.len() as f64) * 60.0))));
    let body = move || {
        let m = s.series.get()?;
        let t0 = m.first()?.t;
        let n = m.len() as f64;
        let axis = m
            .iter()
            .enumerate()
            .filter(|(i, x)| *i == 0 || (*i >= 12 && x.t % 1800 == 0))
            .map(|(i, x)| view! { <span style=format!("left:{:.2}%", (i as f64 + 0.5) / n * 100.0)>{if i == 0 { "nu".to_string() } else { hm(x.t) }}</span> })
            .collect_view();
        let guides = [(0.5f32, "let"), (2.0, "regn"), (8.0, "kraftig")].into_iter().map(|(rate, word)| view! { <span style=format!("bottom:{:.1}%", level(rate) / 255.0 * 100.0)>{word}</span> }).collect_view();
        let model_from = m.iter().find(|x| x.rain.radar < 0.5).map(|x| x.t);
        let total: f32 = m.iter().map(|x| x.rain.rate / 60.0).sum();
        let all_dry = m.iter().all(|x| nowcast::wetness(&x.rain) == Wet::Dry);
        Some(view! {
            <div class="chart" title="Tryk for at se kortet på det tidspunkt"
                on:click=move |ev| {
                    // klik -> vis kortet på det tidspunkt
                    let Some(el) = ev.current_target().and_then(|t| wasm_bindgen::JsCast::dyn_into::<web_sys::Element>(t).ok()) else { return };
                    let r = el.get_bounding_client_rect();
                    if r.width() > 0.0 {
                        s.show_time(t0 as f64 + ((ev.client_x() as f64 - r.left()) / r.width()).clamp(0.0, 1.0) * n * 60.0);
                    }
                }>
                <div class="chart-svg" inner_html=chart_svg(&m)></div>
                <div class="chart-guides" aria-hidden="true">{guides}</div>
                {all_dry.then(|| view! { <div class="chart-empty">"Ingen regn i sigte"</div> })}
                <i class="cursor" style=move || match range() {
                    Some((start, len)) if (start..=start + len).contains(&s.view_t.get()) => format!("left:{:.2}%", (s.view_t.get() - start) / len * 100.0),
                    _ => "display:none".into(),
                }></i>
            </div>
            <div class="axis" aria-hidden="true">{axis}</div>
            <div class="row">
                <span class="legend"><i class="sw radar"></i>"Regn"<i class="sw maybe"></i>"Måske dråber"{model_from.map(|t| view! { <i class="sw model"></i>{format!("DMI-model fra {}", hm(t))} })}</span>
                <span class="note">{format!("I alt {}", mm_text(total))}</span>
            </div>
        })
    };
    view! {
        <section class="card">
            <div class="card-h"><h2>"Regn over dig"</h2><span class="note">"minut for minut"</span></div>
            {move || body().map(|v| v.into_any()).unwrap_or_else(|| view! { <p class="empty">"Vælg et sted for at se regnen minut for minut."</p> }.into_any())}
        </section>
    }
}

#[component]
pub fn Showers() -> impl IntoView {
    let s = expect_context::<Store>();
    let body = move || {
        let m = s.series.get()?;
        let now = s.now.get();
        let list = nowcast::showers(&m);
        if list.is_empty() {
            return Some(view! { <p class="empty">{format!("Ingen byger de næste {}.", duration((m.len() as i64 + 2) / 5 * 5))}</p> }.into_any());
        }
        let rows = list
            .into_iter()
            .map(|sh| {
                let when = if sh.from as f64 <= now + 120.0 { "Nu".to_string() } else { hm(sh.from) };
                let until = if sh.open_end { "fortsætter".to_string() } else { format!("til {}", hm(sh.to)) };
                let source = if sh.radar >= 0.5 { "radar" } else { "model" };
                view! {
                    <li>
                        <i class="dot" style=format!("background:{}", rate_css(sh.peak.max(0.15), ""))></i>
                        <b>{when}</b>
                        <span>{until}</span>
                        <span class="grow">{intensity_word(sh.peak)}</span>
                        <span class="note">{format!("{} · {source}", text::mm_at_least(sh.mm))}</span>
                    </li>
                }
            })
            .collect_view();
        Some(view! { <ul class="showers">{rows}</ul> }.into_any())
    };
    view! {
        <section class="card">
            <div class="card-h"><h2>"Byger på vej"</h2></div>
            {body}
        </section>
    }
}
