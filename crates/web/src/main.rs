//! Regn·cykel frontend i Rust (Leptos CSR). Kortet er Leaflet via en tynd bro; resten er Rust/WASM.
mod map;
mod radar_view;
mod util;

use leptos::prelude::*;
use leptos::task::spawn_local;
use regn_core::api::{Departure, Plan, RadarPack, Status, TimePoint};
use regn_core::geo::Path;
use std::sync::Arc;
use std::time::Duration;
use util::{compass, hm, mm_text, n1};

const RATE_BINS: [f32; 7] = [0.15, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0];
const RATE_COLORS: [&str; 7] = ["#a5d8ff", "#74c0fc", "#3898ec", "#1e64dc", "#facc15", "#f97316", "#dc2626"];

fn rate_color(r: f32, dry: &'static str) -> &'static str {
    if r < RATE_BINS[0] {
        return dry;
    }
    RATE_COLORS[RATE_BINS.iter().skip(1).take_while(|&&b| r >= b).count()]
}

fn wet_word(mm: f32) -> &'static str {
    match mm {
        m if m < 0.1 => "tørt",
        m if m < 0.3 => "et par dråber",
        m if m < 1.0 => "let våd",
        m if m < 3.0 => "våd",
        _ => "gennemblødt",
    }
}

/// Kort beskrivelse af en afgang: mm hvis det regner, ellers risiko.
fn dep_text(d: &Departure) -> String {
    if d.mm >= 0.1 {
        format!("{} ({})", wet_word(d.mm), mm_text(d.mm))
    } else if d.risk >= 30 {
        format!("{} % risiko for regn", d.risk)
    } else {
        "tørt".into()
    }
}

fn status_cls(s: Status) -> &'static str {
    match s {
        Status::Dry => "dry",
        Status::Light => "light",
        Status::Wet => "wet",
    }
}

struct Hero {
    cls: &'static str,
    title: String,
    sub: String,
    rec: i64,
}

fn hero(p: &Plan, now: f64) -> Hero {
    let deps = &p.departures;
    let (first, last) = (&deps[0], deps.last().unwrap());
    let mins = |t: i64| ((t as f64 - now) / 60.0).round().max(0.0) as i64;
    let best = deps.iter().find(|d| d.t == p.best).unwrap_or(first);
    let w0 = p.windows.iter().find(|w| w.from == first.t);
    if let (Status::Dry, Some(w)) = (first.status, w0) {
        let all = w.to >= last.t;
        let sub = if all { "Det ser tørt ud de næste 3 timer.".to_string() } else { format!("Tørt hvis du er afsted senest kl. {} (om {} min).", hm(w.to), mins(w.to)) };
        return Hero { cls: "dry", title: if all { "Kør bare".into() } else { "Kør nu".into() }, sub, rec: first.t };
    }
    if let Some(w) = p.windows.first() {
        return Hero {
            cls: "light",
            title: format!("Vent til {}", hm(w.from)),
            sub: format!("Om {} min. Tørt hul til kl. {}. Kører du nu: {}.", mins(w.from), hm(w.to), dep_text(first)),
            rec: w.from,
        };
    }
    Hero {
        cls: if best.status == Status::Wet { "wet" } else { "light" },
        title: "Tag regntøj på".into(),
        sub: format!("Ingen tørre huller de næste 3 timer. Bedste bud kl. {}: {}.", hm(best.t), dep_text(best)),
        rec: best.t,
    }
}

fn summarize(tl: &[TimePoint]) -> String {
    let wet = |x: &TimePoint| x.rate >= 0.5 || x.prob >= 55;
    if tl.is_empty() {
        return String::new();
    }
    if wet(&tl[0]) {
        return match tl.iter().find(|x| !wet(x)) {
            Some(e) => format!("Regner nu · tørt ca. kl. {}", hm(e.t)),
            None => "Regner de næste 3 timer".into(),
        };
    }
    let Some(i) = tl.iter().position(wet) else { return "Tørt de næste 3 timer".into() };
    let end = tl[i..].iter().find(|x| !wet(x)).map_or(tl.last().unwrap().t + 300, |e| e.t);
    format!("Regn fra kl. {} · ca. {} min", hm(tl[i].t), (end - tl[i].t) / 60)
}

fn wind_text(h: f32, wind: f32) -> String {
    if h > 0.7 {
        format!("{} m/s mod", n1(h))
    } else if h < -0.7 {
        format!("{} m/s med", n1(-h))
    } else {
        format!("{} m/s side", n1(wind))
    }
}

fn axis_view(times: Vec<i64>) -> impl IntoView {
    let n = times.len().max(1);
    times
        .into_iter()
        .enumerate()
        .filter(|(i, _)| i % 6 == 0)
        .map(|(i, t)| view! { <span style=format!("left:{:.2}%", (i as f64 + 0.5) / n as f64 * 100.0)>{if i == 0 { "nu".to_string() } else { hm(t) }}</span> })
        .collect_view()
}

#[component]
fn App() -> impl IntoView {
    let to_work = RwSignal::new(util::initial_to_work());
    let speed = RwSignal::new(util::store_get("speed").and_then(|s| s.parse::<u8>().ok()).unwrap_or(0));
    let plan = RwSignal::new(None::<Arc<Plan>>);
    let error = RwSignal::new(None::<String>);
    let sel = RwSignal::new(None::<i64>);
    let now = RwSignal::new(util::now());
    // tidspunkt kortet viser, og radarens tidsspænd (start, seneste, slut)
    let view_t = RwSignal::new((util::now() / 60.0).round() * 60.0);
    let follow_now = RwSignal::new(true);
    let playing = RwSignal::new(false);
    let span = RwSignal::new(None::<(f64, f64, f64)>);
    let radar_fc = RwSignal::new(false);
    let rv = StoredValue::new_local(None::<radar_view::RadarView>);
    let map_ref = NodeRef::<leptos::html::Div>::new();
    let inited = StoredValue::new(false);
    let loading = StoredValue::new(false);

    let sel_dep = Memo::new(move |_| {
        let p = plan.get()?;
        let t = sel.get();
        p.departures.iter().find(|d| Some(d.t) == t).or(p.departures.first()).cloned()
    });
    let path = Memo::new(move |_| plan.with(|p| p.as_ref().map(|p| Arc::new(Path::new(p.route.coords.clone())))));

    // ---------- data ----------
    let load = move || {
        if loading.get_value() {
            return;
        }
        loading.set_value(true);
        spawn_local(async move {
            let sp = speed.get_untracked();
            let url = format!("/api/plan?dir={}{}", if to_work.get_untracked() { "to-work" } else { "to-home" }, if sp > 0 { format!("&speed={sp}") } else { String::new() });
            match util::fetch_bytes(&url).await.and_then(|b| bitcode::decode::<Plan>(&b).map_err(|e| e.to_string())) {
                Ok(p) => {
                    let same_dir = plan.with_untracked(|o| o.as_ref().is_some_and(|o| o.to_work == p.to_work));
                    let keep = same_dir && sel.get_untracked().is_some_and(|t| p.departures.iter().any(|d| d.t == t));
                    if !keep {
                        sel.set(Some(hero(&p, util::now()).rec));
                    }
                    error.set(None);
                    plan.set(Some(Arc::new(p)));
                }
                Err(e) => error.set(Some(e)),
            }
            if let Ok(b) = util::fetch_bytes("/api/radar").await
                && let Ok(pack) = bitcode::decode::<RadarPack>(&b)
            {
                let new_latest = pack.frames.last().map(|f| f.t);
                if rv.with_value(|v| v.as_ref().map(|v| v.latest())) != new_latest {
                    rv.update_value(|slot| {
                        let prev = slot.take();
                        *slot = radar_view::RadarView::new(pack, prev);
                    });
                    if let Some((s, l)) = rv.with_value(|v| v.as_ref().map(|v| (v.start() as f64, v.latest() as f64))) {
                        span.set(Some((s, l, l + 90.0 * 60.0)));
                    }
                }
            }
            loading.set_value(false);
        });
    };

    // Init kort når <div> er monteret, og hent data.
    Effect::new(move |_| {
        if let Some(el) = map_ref.get()
            && !inited.get_value()
        {
            inited.set_value(true);
            map::init_map(&el);
            load();
        }
    });

    // Opdater "nu" hvert 30. sek, data hvert 2. min og når appen vises igen (telefon i lommen).
    set_interval(move || now.set(util::now()), Duration::from_secs(30));
    set_interval(load, Duration::from_secs(120));
    let _ = window_event_listener_untyped("visibilitychange", move |_| {
        if document().visibility_state() == web_sys::VisibilityState::Visible {
            follow_now.set(true);
            now.set(util::now());
            load();
        }
    });

    // Kortet følger "nu", indtil brugeren selv vælger et tidspunkt.
    Effect::new(move |_| {
        let n = now.get();
        if follow_now.get() {
            view_t.set((n / 60.0).round() * 60.0);
        }
    });

    // Tegn radar for det valgte tidspunkt (i WASM).
    Effect::new(move |_| {
        let t = view_t.get();
        span.track();
        if let Some(Some(fc)) = rv.try_update_value(|v| v.as_mut().map(|v| matches!(v.draw(t), radar_view::Kind::Fc))) {
            radar_fc.set(fc);
        }
    });

    // Rute (farvet efter regn på den valgte tur) og nåle.
    Effect::new(move |_| {
        let (Some(p), Some(d), Some(path)) = (plan.get(), sel_dep.get(), path.get()) else { return };
        let k = d.profile.len().max(1);
        let segs = js_sys::Array::new();
        let colors = js_sys::Array::new();
        for (j, r) in d.profile.iter().enumerate() {
            segs.push(&map::flat(&path.slice(j as f64 / k as f64, (j + 1) as f64 / k as f64)));
            colors.push(&rate_color(*r, "#22c55e").into());
        }
        map::set_route(&map::flat(&p.route.coords), &segs, &colors, if p.to_work { "work" } else { "home" });
    });
    Effect::new(move |_| {
        let Some(p) = plan.get() else { return };
        map::set_pins(p.from.lat, p.from.lon, &p.from.name, p.to.lat, p.to.lon, &p.to.name);
    });

    // Cyklen på ruten ved kortets tidspunkt.
    Effect::new(move |_| {
        let (Some(p), Some(d), Some(path)) = (plan.get(), sel_dep.get(), path.get()) else { return };
        let f = (view_t.get() - d.t as f64) / (p.route.ride_min as f64 * 60.0);
        if (-0.05..=1.05).contains(&f) {
            let pt = path.at(f.clamp(0.0, 1.0));
            map::set_bike(pt.lat, pt.lon, true);
        } else {
            map::set_bike(0.0, 0.0, false);
        }
    });

    // Afspil: 1 minut pr. billede, ca. 16 billeder i sekundet.
    set_interval(
        move || {
            if !playing.get_untracked() {
                return;
            }
            let Some((_, _, end)) = span.get_untracked() else { return };
            let t = view_t.get_untracked() + 60.0;
            if t > end {
                playing.set(false);
                follow_now.set(true);
                now.set(util::now());
            } else {
                view_t.set(t);
            }
        },
        Duration::from_millis(60),
    );

    let set_dir = move |w: bool| {
        to_work.set(w);
        util::remember_dir(w);
        sel.set(None);
        follow_now.set(true);
        load();
    };

    // ---------- visning ----------
    let hero_v = move || {
        let n = now.get();
        match (plan.get(), error.get()) {
            (None, Some(e)) => view! {
                <article class="hero wet"><div class="hero-top"><span class="dot"></span><span class="mut small">"Ingen forbindelse"</span></div>
                <h1>"Prøver igen…"</h1><p class="sub">{format!("Kunne ikke hente data ({e}).")}</p></article>
            }
            .into_any(),
            (Some(p), _) => {
                let h = hero(&p, n);
                let rec = p.departures.iter().find(|d| d.t == h.rec).unwrap_or(&p.departures[0]).clone();
                let wind = if rec.headwind > 0.7 {
                    format!("{} m/s modvind", n1(rec.headwind))
                } else if rec.headwind < -0.7 {
                    format!("{} m/s medvind", n1(-rec.headwind))
                } else {
                    "Næsten ingen modvind".into()
                };
                view! {
                    <article class=format!("hero {}", h.cls) aria-live="polite">
                        <div class="hero-top"><span class="dot"></span>
                            <span class="mut small">{format!("{} → {} · {} km · {} min", p.from.name, p.to.name, n1(p.route.distance_km), p.route.ride_min.round())}</span></div>
                        <h1>{h.title}</h1>
                        <p class="sub">{h.sub}</p>
                        <div class="chips">
                            <span class="chip">{format!("Risiko {} %", rec.risk)}</span>
                            <span class="chip">{mm_text(rec.mm)}</span>
                            <span class="chip">{wind}</span>
                            <span class="chip">{format!("{}°", rec.temp.round())}</span>
                        </div>
                    </article>
                }
                .into_any()
            }
            _ => view! {
                <article class="hero loading"><div class="hero-top"><span class="dot"></span><span class="mut small">"Henter radar…"</span></div><h1>" "</h1><p class="sub">" "</p></article>
            }
            .into_any(),
        }
    };

    let slots_v = move || {
        let Some(p) = plan.get() else { return ().into_any() };
        let s = sel.get();
        let ride = p.route.ride_min as f64 * 60.0;
        let bars = p
            .departures
            .iter()
            .map(|d| {
                let h = 10.0 + 90.0 * (d.mm / 2.0).sqrt().min(1.0);
                let cls = format!(
                    "slot {}{}{}{}",
                    status_cls(d.status),
                    if d.status == Status::Dry && d.risk >= 20 { " risky" } else { "" },
                    if Some(d.t) == s { " sel" } else { "" },
                    if d.t == p.best { " best" } else { "" }
                );
                let t = d.t;
                let title = format!("{}: {}, risiko {} %", hm(d.t), mm_text(d.mm), d.risk);
                view! {
                    <button class=cls role="option" aria-selected=(Some(t) == s).to_string() title=title
                        on:click=move |_| {
                            sel.set(Some(t));
                            follow_now.set(false);
                            playing.set(false);
                            view_t.set(((t as f64 + ride / 2.0) / 60.0).round() * 60.0);
                        }>
                        <i style=format!("height:{h:.0}%")></i>
                    </button>
                }
            })
            .collect_view();
        let times = p.departures.iter().map(|d| d.t).collect::<Vec<_>>();
        view! {
            <div class="slots" role="listbox" aria-label="Afgangstider">{bars}</div>
            <div class="axis">{axis_view(times)}</div>
        }
        .into_any()
    };

    let trip_v = move || {
        let (Some(p), Some(d)) = (plan.get(), sel_dep.get()) else { return ().into_any() };
        let arr = d.t + (p.route.ride_min * 60.0) as i64;
        let light = if arr > p.sunset || arr < p.sunrise {
            "Mørkt – lygter".to_string()
        } else if arr > p.sunset - 1800 {
            "Skumring".into()
        } else {
            format!("Lyst til {}", hm(p.sunset))
        };
        let src = if d.radar_share >= 80 {
            "Radar-prognose"
        } else if d.radar_share >= 20 {
            "Radar + DMI-model"
        } else {
            "DMI-model"
        };
        let cells = d.profile.iter().map(|r| view! { <i style=format!("background:{}", rate_color(*r, "#22c55e")) title=format!("{} mm/t", n1(*r))></i> }).collect_view();
        view! {
            <div class="card-h"><h2>{format!("Turen kl. {} → {}", hm(d.t), hm(arr))}</h2><span class="mut small">{src}</span></div>
            <div class="profile-wrap">
                <div class="profile" aria-label="Regn langs ruten">{cells}</div>
                <div class="profile-ends small mut"><span>{p.from.name.clone()}</span><span>{p.to.name.clone()}</span></div>
            </div>
            <div class="stats">
                <div><span class="k">"Regn på turen"</span><span class="v">{mm_text(d.mm)}</span></div>
                <div><span class="k">"Risiko"</span><span class="v">{format!("{} %", d.risk)}</span></div>
                <div><span class="k">"Vind"</span><span class="v">{wind_text(d.headwind, d.wind)}</span></div>
                <div><span class="k">"Temperatur"</span><span class="v">{format!("{}° ({}°)", d.temp.round(), d.feels.round())}</span></div>
                <div><span class="k">"Ankomst"</span><span class="v">{hm(arr)}</span></div>
                <div><span class="k">"Lys"</span><span class="v">{light}</span></div>
            </div>
        }
        .into_any()
    };

    let places_v = move || {
        let Some(p) = plan.get() else { return ().into_any() };
        let strip = |tl: &[TimePoint]| {
            tl.iter()
                .map(|x| {
                    let c = if x.rate < 0.15 && x.prob >= 30 { "#334155" } else { rate_color(x.rate, "#1a2742") };
                    view! { <i style=format!("background:{c}") title=format!("{}: {} mm/t, {} %", hm(x.t), n1(x.rate), x.prob)></i> }
                })
                .collect_view()
        };
        let times = p.start_tl.iter().map(|x| x.t).collect::<Vec<_>>();
        view! {
            <div class="place"><div class="place-h"><b>{p.from.name.clone()}</b><span class="mut small">{summarize(&p.start_tl)}</span></div><div class="strip">{strip(&p.start_tl)}</div></div>
            <div class="place"><div class="place-h"><b>{p.to.name.clone()}</b><span class="mut small">{summarize(&p.end_tl)}</span></div><div class="strip">{strip(&p.end_tl)}</div></div>
            <div class="axis">{axis_view(times)}</div>
        }
        .into_any()
    };

    let foot_v = move || {
        let Some(p) = plan.get() else { return ().into_any() };
        let n = now.get();
        let mut lines: Vec<String> = Vec::new();
        match p.radar_latest {
            Some(t) => {
                lines.push(format!("Radar: DMI kl. {} ({} min gammel)", hm(t), ((n - t as f64) / 60.0).round()));
                if p.motion.ok && p.motion.kmh > 3.0 {
                    lines.push(format!("Bygerne kommer fra {} med ca. {} km/t", compass(p.motion.from_deg), p.motion.kmh.round()));
                }
            }
            None => lines.push("Radar ikke tilgængelig – viser kun DMI-model".into()),
        }
        lines.push("Prognose: DMI-radar 0–2 t, derefter DMI HARMONIE. Beregnet i Rust.".into());
        lines.push(format!("Rute: OpenStreetMap ({})", if p.route.osm { "cykelrute" } else { "luftlinje" }));
        lines.push(format!("Opdateret {}", hm(p.generated_at)));
        lines.into_iter().map(|l| view! { <div>{l}</div> }).collect_view().into_any()
    };

    let frame_time = move || hm(view_t.get() as i64);
    let frame_rel = move || {
        let d = ((view_t.get() - now.get()) / 60.0).round() as i64;
        if d.abs() <= 2 {
            "nu".to_string()
        } else if d < 0 {
            format!("{} min siden", -d)
        } else {
            format!("om {d} min")
        }
    };
    let now_pct = move || span.get().map_or(50.0, |(s, _, e)| ((now.get() - s) / (e - s) * 100.0).clamp(0.0, 100.0));
    let cur_speed = move || plan.with(|p| p.as_ref().map_or(18, |p| p.speed_kmh)).to_string();

    view! {
        <header class="topbar">
            <div class="brand"><img src="/icons/icon.svg" alt="" width="26" height="26"/><span>"Regn·cykel"</span></div>
            <div class="seg" role="tablist" aria-label="Retning">
                <button role="tab" aria-selected=move || (!to_work.get()).to_string() on:click=move |_| set_dir(false)>"Hjem"</button>
                <button role="tab" aria-selected=move || to_work.get().to_string() on:click=move |_| set_dir(true)>"På arbejde"</button>
            </div>
            <details class="settings">
                <summary aria-label="Indstillinger">
                    <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true"><path fill="currentColor" d="M12 15.5A3.5 3.5 0 1 1 12 8.5a3.5 3.5 0 0 1 0 7Zm7.4-2.5a7.6 7.6 0 0 0 0-2l2.1-1.6-2-3.5-2.5 1a7.4 7.4 0 0 0-1.7-1L15 3h-4l-.4 2.6a7.4 7.4 0 0 0-1.7 1l-2.5-1-2 3.5L6.6 11a7.6 7.6 0 0 0 0 2l-2.1 1.6 2 3.5 2.5-1c.5.4 1.1.7 1.7 1L11 21h4l.4-2.6c.6-.3 1.2-.6 1.7-1l2.5 1 2-3.5-2.2-1.9Z"></path></svg>
                </summary>
                <div class="pop">
                    <label for="speed">"Din fart: "<b>{cur_speed}</b>" km/t"</label>
                    <input id="speed" type="range" min="10" max="32" step="1" prop:value=cur_speed
                        on:change=move |ev| {
                            if let Ok(v) = event_target_value(&ev).parse::<u8>() {
                                speed.set(v);
                                util::store_set("speed", &v.to_string());
                                load();
                            }
                        }/>
                    <p class="mut small">"Turen beregnes ud fra din fart. Om morgenen vælges \"På arbejde\" automatisk, resten af dagen \"Hjem\"."</p>
                </div>
            </details>
        </header>
        <main class="layout">
            <section class="panel">
                {hero_v}
                <section class="card">
                    <div class="card-h"><h2>"Hvornår skal du køre?"</h2><span class="mut small">{move || sel.get().map(|t| format!("Valgt: {}", hm(t)))}</span></div>
                    {slots_v}
                    <div class="legend-row small mut"><span><i class="sw dry"></i>"Tørt"</span><span><i class="sw light"></i>"Lidt regn"</span><span><i class="sw wet"></i>"Vådt"</span><span>"Højde = mm regn"</span></div>
                </section>
                <section class="card">{trip_v}</section>
                <section class="card"><div class="card-h"><h2>"Regn de næste 3 timer"</h2></div>{places_v}</section>
                <footer class="foot small mut">{foot_v}</footer>
            </section>
            <section class="mapwrap">
                <div id="map" node_ref=map_ref aria-label="Kort med regnradar og rute"></div>
                <div class="map-time">
                    <span class=move || if radar_fc.get() { "badge fc" } else { "badge obs" }>{move || if radar_fc.get() { "Prognose" } else { "Radar" }}</span>
                    <b>{frame_time}</b><span class="mut small">{frame_rel}</span>
                </div>
                <div class="map-legend small" aria-hidden="true">
                    <span style="--c:#a5d8ff"></span><span style="--c:#74c0fc"></span><span style="--c:#3898ec"></span><span style="--c:#1e64dc"></span><span style="--c:#facc15"></span><span style="--c:#f97316"></span><span style="--c:#dc2626"></span><em>"let → kraftig"</em>
                </div>
                <div class="player">
                    <button class="play" aria-label="Afspil radar" on:click=move |_| {
                        if playing.get_untracked() {
                            playing.set(false);
                            return;
                        }
                        if let Some((s, _, e)) = span.get_untracked() && view_t.get_untracked() >= e - 60.0 {
                            view_t.set(s);
                        }
                        follow_now.set(false);
                        playing.set(true);
                    }>
                        <svg viewBox="0 0 24 24" width="18" height="18"><path fill="currentColor" d=move || if playing.get() { "M7 5h4v14H7zM13 5h4v14h-4z" } else { "M8 5v14l11-7z" }></path></svg>
                    </button>
                    <div class="track">
                        <input type="range" aria-label="Tidspunkt for radar" step="60"
                            min=move || span.get().map_or(0.0, |s| s.0).to_string()
                            max=move || span.get().map_or(1.0, |s| s.2).to_string()
                            prop:value=move || { span.track(); view_t.get().to_string() }
                            on:input=move |ev| {
                                if let Ok(v) = event_target_value(&ev).parse::<f64>() {
                                    follow_now.set(false);
                                    playing.set(false);
                                    view_t.set(v);
                                }
                            }/>
                        <div class="nowmark" style=move || format!("left:calc({:.2}% + {:.1}px)", now_pct(), 8.0 - 16.0 * now_pct() / 100.0)><span>"nu"</span></div>
                    </div>
                </div>
            </section>
        </main>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    leptos::mount::mount_to_body(App);
}
