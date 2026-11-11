//! Cykeltur-visningen: rådet øverst, afgangstider, den valgte tur og regnen ved start og mål.
use super::icons::{self, icon};
use super::{rate_css, tone_class};
use crate::store::{Mode, Store};
use crate::text::{self, hm, mm_text, n1};
use leptos::prelude::*;
use regn_core::advice::{self, Daylight, Gear};
use regn_core::api::{Departure, Plan, Status, TimePoint};

/// Retningen, skrevet helt ud: mærkat + "fra → til".
fn direction(to_work: bool, from: String, to: String, meta: String) -> impl IntoView {
    view! {
        <div class="dir">
            <span class="dir-tag">{icon(if to_work { icons::WORK } else { icons::HOME })}{if to_work { "Til arbejde" } else { "Til hjem" }}</span>
            {(!to.is_empty()).then(|| view! { <span class="dir-route"><span>{from}</span>{icon(icons::ARROW)}<b>{to}</b></span> })}
            <span class="dir-meta">{meta}</span>
        </div>
    }
}

fn chip(d: &'static str, text: String) -> impl IntoView {
    view! { <span class="chip">{icon(d)}{text}</span> }
}

#[component]
pub fn CommuteHero() -> impl IntoView {
    let s = expect_context::<Store>();
    move || {
        let to_work = s.mode.get() == Mode::ToWork;
        match (s.plan.get(), s.advice.get()) {
            (Some(p), Some(a)) => {
                let h = text::commute_headline(&p, &a, s.now.get());
                let rec = p.departures.iter().find(|d| d.t == a.rec).unwrap_or(&p.departures[0]);
                let meta = format!("{} km · {} min", n1(p.route.distance_km), p.route.ride_min.round());
                view! {
                    <article class=format!("hero {}", tone_class(h.tone)) aria-live="polite">
                        {direction(p.to_work, p.from.name.clone(), p.to.name.clone(), meta)}
                        <h1>{h.title}</h1>
                        <p class="sub">{h.sub}</p>
                        <div class="chips">
                            {chip(icons::CLOCK, format!("Afgang {}", hm(rec.t)))}
                            {chip(icons::DROP, mm_text(rec.mm))}
                            {chip(icons::RISK, format!("{} % risiko", rec.risk))}
                            {chip(icons::WIND, text::wind_text(rec.headwind, rec.wind))}
                            {chip(icons::TEMP, format!("{}°", rec.temp.round()))}
                        </div>
                    </article>
                }
                .into_any()
            }
            _ => match s.error.get() {
                Some(e) => view! {
                    <article class="hero wet">
                        {direction(to_work, String::new(), String::new(), String::new())}
                        <h1>"Ingen data"</h1>
                        <p class="sub">{e}</p>
                        <div class="chips"><button class="btn" on:click=move |_| s.load(true)>{icon(icons::REFRESH)}"Prøv igen"</button></div>
                    </article>
                }
                .into_any(),
                None => view! {
                    <article class="hero loading" aria-busy="true">
                        {direction(to_work, String::new(), String::new(), "Henter radar…".into())}
                        <h1>"\u{a0}"</h1>
                        <p class="sub">"\u{a0}"</p>
                        <div class="chips"><span class="chip">"\u{a0}"</span><span class="chip">"\u{a0}"</span><span class="chip">"\u{a0}"</span></div>
                    </article>
                }
                .into_any(),
            },
        }
    }
}

fn status_class(d: &Departure) -> &'static str {
    match d.status {
        Status::Dry if d.risk >= 20 => "dry risky",
        Status::Dry => "dry",
        Status::Light => "light",
        Status::Wet => "wet",
    }
}

/// Afgangenes placering på tidsaksen: tidspunkt -> brøkdel af bredden (søjlerne står lige tæt).
fn slot_pos(p: &Plan, t: i64) -> f64 {
    let d = &p.departures;
    let i = d.partition_point(|x| x.t <= t).clamp(1, d.len().max(2) - 1);
    let (a, b) = (d[i - 1].t, d.get(i).map_or(d[i - 1].t + 300, |x| x.t));
    (i - 1) as f64 + ((t - a) as f64 / (b - a).max(1) as f64).clamp(0.0, 1.0)
}

#[component]
pub fn Departures() -> impl IntoView {
    let s = expect_context::<Store>();
    let picked = move || s.sel_dep.get().map(|d| format!("kl. {} · {}", hm(d.t), text::dep_text(&d)));
    let body = move || {
        let p = s.plan.get()?;
        let sel = s.sel_dep.get().map(|d| d.t);
        let n = p.departures.len() as f64;
        let now_t = p.departures.first()?.t;
        let calm = p.departures.iter().all(|d| d.mm < 0.1);
        let bars = p
            .departures
            .iter()
            .map(|d| {
                let t = d.t;
                let height = 12.0 + 88.0 * (d.mm / 2.0).sqrt().min(1.0);
                let label = format!("{}{}: {}, {} % risiko", if t == now_t { "Nu, kl. " } else { "Kl. " }, hm(t), text::dep_text(d), d.risk);
                view! {
                    <button class=format!("slot {}", status_class(d)) class:sel=Some(t) == sel class:best=t == p.best role="option"
                        aria-selected=(Some(t) == sel).to_string() aria-label=label.clone() title=label on:click=move |_| s.select(t)>
                        <i style=format!("height:{height:.0}%")></i>
                    </button>
                }
            })
            .collect_view();
        // Tørre vinduer som en linje under søjlerne — kanterne er fundet med minutpræcision.
        let windows = p
            .windows
            .iter()
            .map(|w| {
                let (x0, x1) = (slot_pos(&p, w.from) / n * 100.0, (slot_pos(&p, w.to) + 1.0) / n * 100.0);
                view! { <i style=format!("left:{x0:.2}%;width:{:.2}%", x1 - x0) title=format!("Tørt ved afgang {}–{}", hm(w.from), hm(w.to))></i> }
            })
            .collect_view();
        let axis = p
            .departures
            .iter()
            .enumerate()
            .filter(|(i, d)| *i == 0 || (*i >= 3 && d.t % 1800 == 0))
            .map(|(i, d)| view! { <span style=format!("left:{:.2}%", (i as f64 + 0.5) / n * 100.0)>{if i == 0 { "nu".to_string() } else { hm(d.t) }}</span> })
            .collect_view();
        let best = (p.best != now_t).then(|| {
            let t = p.best;
            view! { <button class="btn" class:on=Some(t) == sel on:click=move |_| s.select(t)>{icon(icons::STAR)}{format!("Mindst regn {}", hm(t))}</button> }
        });
        Some(view! {
            <div class="slots" class:calm=calm role="listbox" aria-label="Afgangstider">{bars}</div>
            <div class="windows" aria-hidden="true">{windows}</div>
            <div class="axis" aria-hidden="true">{axis}</div>
            <div class="row">
                <button class="btn" class:on=Some(now_t) == sel on:click=move |_| s.select(now_t)>{icon(icons::CLOCK)}"Nu"</button>
                {best}
                <span class="legend"><i class="sw dry"></i>"Tørt"<i class="sw light"></i>"Lidt regn"<i class="sw wet"></i>"Vådt"</span>
            </div>
        })
    };
    view! {
        <section class="card">
            <div class="card-h"><h2>"Hvornår vil du køre?"</h2><span class="note">{picked}</span></div>
            {body}
        </section>
    }
}

/// Ét nøgletal; `small` er en dæmpet tilføjelse efter værdien.
fn stat(d: &'static str, key: &'static str, value: String, small: Option<String>) -> impl IntoView {
    view! { <div class="stat">{icon(d)}<span class="k">{key}</span><span class="v">{value}{small.map(|s| view! { <small>{s}</small> })}</span></div> }
}

fn gear_icon(g: Gear) -> &'static str {
    match g {
        Gear::Rainwear => icons::UMBRELLA,
        Gear::Lights => icons::BULB,
        Gear::Gloves => icons::TEMP,
        Gear::Gusts => icons::WIND,
    }
}

#[component]
pub fn Trip() -> impl IntoView {
    let s = expect_context::<Store>();
    let body = move || {
        let (p, d) = (s.plan.get()?, s.sel_dep.get()?);
        let arrive = d.t + (p.route.ride_min * 60.0) as i64;
        let light = advice::daylight(d.t, arrive, p.sunrise, p.sunset);
        let cells = d.profile.iter().map(|r| view! { <i style=format!("background:{}", rate_css(*r, "var(--dry)")) title=format!("{} mm/t", n1(*r))></i> }).collect_view();
        let gear = advice::gear(&d, light);
        let (wind_kind, wind_ms) = text::wind_parts(d.headwind, d.wind);
        let gear = (!gear.is_empty()).then(|| {
            view! { <div class="gear"><span class="k">"Husk"</span>{gear.into_iter().map(|g| view! { <span class="chip">{icon(gear_icon(g))}{text::gear_text(g)}</span> }).collect_view()}</div> }
        });
        Some(view! {
            <div class="card-h">
                <h2>{format!("Turen {} → {}", hm(d.t), hm(arrive))}</h2>
                <span class="note">{text::source_text(d.radar_share)}</span>
            </div>
            <div class="profile" role="img" aria-label="Regn langs ruten fra start til mål">{cells}</div>
            <div class="profile-ends"><span>{p.from.name.clone()}</span><span>{p.to.name.clone()}</span></div>
            <div class="stats">
                {stat(icons::DROP, "Regn på turen", mm_text(d.mm), None)}
                {stat(icons::RISK, "Risiko", format!("{} %", d.risk), None)}
                {stat(icons::CLOCK, "Fremme", hm(arrive), None)}
                {stat(icons::WIND, wind_kind, format!("{} m/s", n1(wind_ms)), None)}
                {stat(icons::TEMP, "Temperatur", format!("{}°", d.temp.round()), Some(format!("føles {}°", d.feels.round())))}
                {stat(if light == Daylight::Light { icons::SUN } else { icons::MOON }, "Lys", text::daylight_text(light, p.sunset), None)}
            </div>
            {gear}
        })
    };
    view! { <section class="card">{body}</section> }
}

/// Tidslinje for regnen ét sted (start eller mål).
fn place(name: String, tl: &[TimePoint]) -> impl IntoView + use<> {
    let cells = tl
        .iter()
        .map(|x| {
            let color = if x.rate < 0.15 && x.prob >= 30 { "var(--maybe)".to_string() } else { rate_css(x.rate, "var(--strip)") };
            view! { <i style=format!("background:{color}") title=format!("{}: {} mm/t, {} %", hm(x.t), n1(x.rate), x.prob)></i> }
        })
        .collect_view();
    view! {
        <div class="place">
            <div class="place-h"><b>{name}</b><span class="note">{text::summarize(tl)}</span></div>
            <div class="strip">{cells}</div>
        </div>
    }
}

#[component]
pub fn Places() -> impl IntoView {
    let s = expect_context::<Store>();
    let body = move || {
        let p = s.plan.get()?;
        let n = p.start_tl.len() as f64;
        let axis = p
            .start_tl
            .iter()
            .enumerate()
            .filter(|(i, x)| *i == 0 || (*i >= 3 && x.t % 1800 == 0))
            .map(|(i, x)| view! { <span style=format!("left:{:.2}%", (i as f64 + 0.5) / n * 100.0)>{if i == 0 { "nu".to_string() } else { hm(x.t) }}</span> })
            .collect_view();
        Some(view! {
            {place(p.from.name.clone(), &p.start_tl)}
            {place(p.to.name.clone(), &p.end_tl)}
            <div class="axis" aria-hidden="true">{axis}</div>
        })
    };
    view! {
        <section class="card">
            <div class="card-h"><h2>"Regn ved start og mål"</h2><span class="note">"næste 3 timer"</span></div>
            {body}
        </section>
    }
}
