//! Appens tilstand (signaler) og handlinger. Komponenterne læser herfra og kalder handlingerne;
//! al hentning af data og styring af kortets tid sker her.
use crate::radar_view::{FORECAST_SEC, Kind, RadarView};
use crate::{map, net, text};
use leptos::prelude::*;
use leptos::task::spawn_local;
use regn_core::advice::{self, Advice};
use regn_core::api::{API, Departure, Local, Motion, Plan, RadarPack};
use regn_core::geo::{Path, haversine};
use regn_core::nowcast::{self, Minute};
use std::sync::Arc;
use std::time::Duration;

/// Hvad appen viser: en af de to cykelture, eller regnen over et selvvalgt sted.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    ToWork,
    ToHome,
    Here,
}

/// Stedet "Her"-visningen gælder for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Spot {
    pub lat: f64,
    pub lon: f64,
    /// GPS-nøjagtighed i meter (0 for et punkt valgt på kortet)
    pub accuracy: f64,
    /// fra enhedens positionstjeneste (ellers valgt på kortet)
    pub gps: bool,
}

/// Status for positionstjenesten.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Geo {
    Idle,
    Locating,
    /// Brugeren har afvist adgang.
    Denied,
    /// Sitets Permissions-Policy tillader ikke positionstjenesten.
    Blocked,
    Unavailable,
    Unsupported,
}

/// Så mange minutter frem rækker udsigten for et punkt.
pub const HERE_MINUTES: usize = 180;

#[derive(Clone, Copy)]
pub struct Store {
    pub mode: RwSignal<Mode>,
    /// brugerens fart i km/t; 0 = serverens standard
    pub speed: RwSignal<u8>,
    pub plan: RwSignal<Option<Arc<Plan>>>,
    /// valgt afgangstid
    pub sel: RwSignal<Option<i64>>,
    pub spot: RwSignal<Option<Spot>>,
    pub local: RwSignal<Option<Arc<Local>>>,
    pub geo: RwSignal<Geo>,
    pub now: RwSignal<f64>,
    /// tidspunktet kortet viser
    pub view_t: RwSignal<f64>,
    pub follow_now: RwSignal<bool>,
    pub playing: RwSignal<bool>,
    /// radarens tidsspænd: (første billede, seneste billede, prognosens slutning)
    pub span: RwSignal<Option<(f64, f64, f64)>>,
    /// kortet viser en prognose (ikke en observation)
    pub radar_fc: RwSignal<bool>,
    /// tæller op når radardata skiftes
    pub radar_rev: RwSignal<u32>,
    /// tæller op når kortudsnittet ændres
    pub view_rev: RwSignal<u32>,
    pub loading: RwSignal<bool>,
    pub error: RwSignal<Option<String>>,
    /// seneste vellykkede opdatering (unix-sek)
    pub updated: RwSignal<Option<f64>>,
    /// kort besked efter en manuel opdatering
    pub notice: RwSignal<Option<String>>,
    /// kortet i fuld skærm (mobil)
    pub map_full: RwSignal<bool>,
    // ---------- afledt ----------
    pub advice: Memo<Option<Advice>>,
    pub sel_dep: Memo<Option<Departure>>,
    pub path: Memo<Option<Arc<Path>>>,
    /// regn over stedet, minut for minut
    pub series: Memo<Option<Arc<Vec<Minute>>>>,
    pub motion: Memo<Option<Motion>>,
    // ---------- internt ----------
    rv: StoredValue<Option<RadarView>, LocalStorage>,
    /// løbenummer for hentninger: kun den nyeste må skrive sit resultat
    seq: StoredValue<u32>,
    /// afgangen er valgt af brugeren (ellers følger den anbefalingen)
    sel_by_user: StoredValue<bool>,
}

impl Store {
    pub fn new() -> Self {
        let mode = match net::url_mode().as_deref() {
            Some("arbejde") => Mode::ToWork,
            Some("hjem") => Mode::ToHome,
            Some("her") => Mode::Here,
            _ if net::initial_to_work() => Mode::ToWork,
            _ => Mode::ToHome,
        };
        let now = text::now();
        let plan = RwSignal::new(None::<Arc<Plan>>);
        let sel = RwSignal::new(None::<i64>);
        let spot = RwSignal::new(stored_spot());
        let local = RwSignal::new(None::<Arc<Local>>);
        let now_sig = RwSignal::new(now);
        let radar_rev = RwSignal::new(0u32);
        let rv = StoredValue::new_local(RadarView::new());

        let advice = Memo::new(move |_| plan.with(|p| p.as_deref().and_then(advice::advise)));
        let sel_dep = Memo::new(move |_| {
            let p = plan.get()?;
            let t = sel.get();
            p.departures.iter().find(|d| Some(d.t) == t).or(p.departures.first()).cloned()
        });
        let path = Memo::new(move |_| plan.with(|p| p.as_ref().map(|p| Arc::new(Path::new(p.route.coords.clone())))));
        let series = Memo::new(move |_| {
            let spot = spot.get()?;
            radar_rev.track();
            let local = local.get();
            let from = (now_sig.get() / 60.0).floor() as i64 * 60;
            let model = local.as_ref().map_or(&[][..], |l| &l.model[..]);
            let s = rv.with_value(|v| nowcast::series(v.as_ref().and_then(|v| v.nowcaster()).as_ref(), model, spot.lat, spot.lon, from, HERE_MINUTES));
            (!s.is_empty()).then(|| Arc::new(s))
        });
        let motion = Memo::new(move |_| {
            radar_rev.track();
            rv.with_value(|v| v.as_ref().and_then(|v| v.motion()))
        });

        Self {
            mode: RwSignal::new(mode),
            speed: RwSignal::new(net::store_get("speed").and_then(|s| s.parse().ok()).filter(|v| (10..=32).contains(v)).unwrap_or(0)),
            plan,
            sel,
            spot,
            local,
            geo: RwSignal::new(Geo::Idle),
            now: now_sig,
            view_t: RwSignal::new((now / 60.0).round() * 60.0),
            follow_now: RwSignal::new(true),
            playing: RwSignal::new(false),
            span: RwSignal::new(None),
            radar_fc: RwSignal::new(false),
            radar_rev,
            view_rev: RwSignal::new(0),
            loading: RwSignal::new(false),
            error: RwSignal::new(None),
            updated: RwSignal::new(None),
            notice: RwSignal::new(None),
            map_full: RwSignal::new(false),
            advice,
            sel_dep,
            path,
            series,
            motion,
            rv,
            seq: StoredValue::new(0),
            sel_by_user: StoredValue::new(false),
        }
    }

    // ---------- hentning ----------

    fn is_current(self, seq: u32) -> bool {
        self.seq.get_value() == seq
    }

    /// Hent data for den aktuelle visning. `fresh` beder serveren tjekke DMI med det samme.
    pub fn load(self, fresh: bool) {
        let seq = self.seq.get_value().wrapping_add(1);
        self.seq.set_value(seq);
        self.loading.set(true);
        spawn_local(async move {
            let res = match self.mode.get_untracked() {
                Mode::Here => self.load_here(fresh, seq).await,
                m => self.load_commute(m == Mode::ToWork, fresh, seq).await,
            };
            if !self.is_current(seq) {
                return; // en nyere hentning har taget over
            }
            self.now.set(text::now());
            self.loading.set(false);
            match res {
                Ok(()) => {
                    self.error.set(None);
                    self.updated.set(Some(text::now()));
                    if fresh {
                        self.flash(match self.span.get_untracked() {
                            Some((_, latest, _)) => format!("Opdateret · radar fra kl. {}", text::hm(latest as i64)),
                            None => "Opdateret".into(),
                        });
                    }
                }
                Err(e) => self.error.set(Some(e)),
            }
        });
    }

    /// Vis en kort besked i et par sekunder.
    fn flash(self, msg: String) {
        self.notice.set(Some(msg.clone()));
        set_timeout(
            move || {
                if self.notice.with_untracked(|n| n.as_deref() == Some(&msg)) {
                    self.notice.set(None);
                }
            },
            Duration::from_millis(2600),
        );
    }

    async fn load_commute(self, to_work: bool, fresh: bool, seq: u32) -> Result<(), String> {
        let mut url = format!("{API}/plan?dir={}", if to_work { "to-work" } else { "to-home" });
        let speed = self.speed.get_untracked();
        if speed > 0 {
            url += &format!("&speed={speed}");
        }
        if fresh {
            url += "&fresh=1";
        }
        let plan: Plan = net::get(&url).await?;
        if !self.is_current(seq) {
            return Ok(());
        }
        self.apply_plan(plan);
        self.load_radar(format!("{API}/radar"), seq).await
    }

    fn apply_plan(self, p: Plan) {
        let same_dir = self.plan.with_untracked(|o| o.as_ref().is_some_and(|o| o.to_work == p.to_work));
        let keep = same_dir && self.sel_by_user.get_value() && self.sel.get_untracked().is_some_and(|t| p.departures.iter().any(|d| d.t == t));
        if !keep {
            // følg anbefalingen indtil brugeren selv vælger en afgang
            self.sel_by_user.set_value(false);
            self.sel.set(advice::advise(&p).map(|a| a.rec));
        }
        self.plan.set(Some(Arc::new(p)));
    }

    async fn load_here(self, fresh: bool, seq: u32) -> Result<(), String> {
        let Some(spot) = self.spot.get_untracked() else { return Ok(()) };
        let f = if fresh { "&fresh=1" } else { "" };
        // Serveren får kun et afrundet område (radar ~10 km, model ~1 km). Nowcasten for det præcise
        // punkt beregnes her i browseren.
        let radar = self.load_radar(format!("{API}/radar?lat={:.1}&lon={:.1}{f}", spot.lat, spot.lon), seq).await;
        let local = net::get::<Local>(&format!("{API}/local?lat={:.2}&lon={:.2}{f}", spot.lat, spot.lon)).await;
        if !self.is_current(seq) {
            return Ok(());
        }
        self.local.set(Some(Arc::new(local?)));
        radar
    }

    async fn load_radar(self, url: String, seq: u32) -> Result<(), String> {
        let pack: RadarPack = net::get(&url).await.map_err(|e| format!("Radar: {e}"))?;
        if !self.is_current(seq) {
            return Ok(());
        }
        let key = (pack.c0, pack.r0, pack.frames.last().map_or(0, |f| f.t));
        let changed = self
            .rv
            .try_update_value(|v| match v {
                Some(v) if v.key() != Some(key) => {
                    v.set_pack(pack);
                    true
                }
                _ => false,
            })
            .unwrap_or(false);
        if changed {
            if let Some((start, latest)) = self.rv.with_value(|v| v.as_ref().and_then(|v| v.span())) {
                self.span.set(Some((start as f64, latest as f64, latest as f64 + FORECAST_SEC)));
            }
            self.radar_rev.update(|n| *n += 1);
        }
        Ok(())
    }

    // ---------- visning ----------

    pub fn set_mode(self, m: Mode) {
        if m != Mode::Here {
            net::remember_dir(m == Mode::ToWork);
        }
        if self.mode.get_untracked() == m {
            if m == Mode::Here {
                self.locate(); // tryk igen = find mig igen
            }
            return;
        }
        self.mode.set(m);
        self.back_to_now();
        if m == Mode::Here {
            // brug et husket sted med det samme, og find den aktuelle position hvis stedet var GPS
            if self.spot.get_untracked().is_none_or(|s| s.gps) {
                self.locate();
            }
        } else {
            self.plan.set(None); // den anden retnings plan må ikke stå under den nye overskrift
            self.sel_by_user.set_value(false);
        }
        self.load(false);
    }

    /// Spørg enheden om positionen og skift til "Her".
    pub fn locate(self) {
        if self.geo.get_untracked() == Geo::Locating {
            return;
        }
        self.geo.set(Geo::Locating);
        spawn_local(async move {
            let result = map::locate().await;
            self.geo.set(match &result {
                Ok(_) => Geo::Idle,
                Err(code) => match code.as_f64().map(|c| c as i32) {
                    Some(1) => Geo::Denied,
                    Some(4) => Geo::Blocked,
                    Some(0) => Geo::Unsupported,
                    _ => Geo::Unavailable,
                },
            });
            if let Some(spot) = result.ok().as_ref().and_then(gps_spot) {
                self.set_spot(spot, true);
            }
        });
    }

    /// Hent friske data — og følg med hvis enheden har flyttet sig (kun når stedet kommer fra GPS).
    /// Sker stille: kortet flyttes ikke, og en fejl ændrer ikke på det viste sted.
    pub fn refresh_in_place(self) {
        let following = move || self.mode.get_untracked() == Mode::Here && self.spot.get_untracked().is_some_and(|p| p.gps);
        if !following() || self.geo.get_untracked() == Geo::Locating {
            return self.load(false);
        }
        spawn_local(async move {
            match map::locate().await.ok().as_ref().and_then(gps_spot) {
                Some(spot) if following() => self.set_spot(spot, false),
                _ => self.load(false),
            }
        });
    }

    /// Vælg stedet "Her" gælder for (og skift til den visning).
    pub fn set_spot(self, spot: Spot, recenter: bool) {
        let jump = self.spot.get_untracked().is_none_or(|o| haversine([o.lat, o.lon], [spot.lat, spot.lon]) > 1500.0);
        if jump {
            self.local.set(None); // modeldata gælder et andet sted
        }
        self.spot.set(Some(spot));
        if !spot.gps {
            self.geo.set(Geo::Idle); // et valgt sted gør en evt. positionsfejl uaktuel
        }
        net::store_set("spot", &format!("{:.5},{:.5},{}", spot.lat, spot.lon, spot.gps as u8));
        if self.mode.get_untracked() != Mode::Here {
            self.mode.set(Mode::Here);
            self.back_to_now();
        }
        if recenter {
            map::fly_to(spot.lat, spot.lon, 10.0);
        }
        self.load(false);
    }

    pub fn on_map_click(self, lat: f64, lon: f64, preview: bool) {
        if preview {
            self.map_full.set(true); // mobil: første tryk åbner kortet i fuld skærm
        } else if self.mode.get_untracked() == Mode::Here {
            self.set_spot(Spot { lat, lon, accuracy: 0.0, gps: false }, false);
        }
    }

    pub fn on_view(self, bounds: [[f64; 2]; 2], width: usize, height: usize) {
        self.rv.update_value(|v| {
            if let Some(v) = v {
                v.set_view(bounds, width, height);
            }
        });
        self.view_rev.update(|n| *n += 1);
    }

    /// Tegn radaren for kortets tidspunkt (kaldes fra en effekt).
    pub fn draw_radar(self, t: f64) {
        if let Some(Some(kind)) = self.rv.try_update_value(|v| v.as_mut().and_then(|v| v.draw(t))) {
            self.radar_fc.set(kind == Kind::Forecast);
        }
    }

    // ---------- tid ----------

    /// Brugeren vælger en afgang: kortet viser vejret midt på turen.
    pub fn select(self, t: i64) {
        self.sel_by_user.set_value(true);
        self.sel.set(Some(t));
        if let Some(ride) = self.plan.with_untracked(|p| p.as_ref().map(|p| p.route.ride_min as f64 * 60.0)) {
            self.show_time(t as f64 + ride / 2.0);
        }
    }

    /// Vis kortet på et bestemt tidspunkt (inden for radarens spænd).
    pub fn show_time(self, t: f64) {
        self.playing.set(false);
        self.follow_now.set(false);
        let t = (t / 60.0).round() * 60.0;
        self.view_t.set(self.span.get_untracked().map_or(t, |(start, _, end)| t.clamp(start, end)));
    }

    pub fn back_to_now(self) {
        self.playing.set(false);
        self.follow_now.set(true);
        self.now.set(text::now());
    }

    pub fn toggle_play(self) {
        if self.playing.get_untracked() {
            return self.playing.set(false);
        }
        if let Some((start, _, end)) = self.span.get_untracked()
            && self.view_t.get_untracked() >= end - 60.0
        {
            self.view_t.set(start);
        }
        self.follow_now.set(false);
        self.playing.set(true);
    }

    /// Ét trin i afspilningen (1 minut pr. billede).
    pub fn play_tick(self) {
        if !self.playing.get_untracked() {
            return;
        }
        let Some((_, _, end)) = self.span.get_untracked() else { return };
        let t = self.view_t.get_untracked() + 60.0;
        if t > end { self.back_to_now() } else { self.view_t.set(t) }
    }

    /// Flyt kortets tid et antal minutter (piletaster).
    pub fn step(self, minutes: f64) {
        self.show_time(self.view_t.get_untracked() + minutes * 60.0);
    }

    pub fn set_speed(self, kmh: u8) {
        self.speed.set(kmh);
        net::store_set("speed", &kmh.to_string());
        if self.mode.get_untracked() != Mode::Here {
            self.load(false);
        }
    }
}

/// Svar fra positionstjenesten ([lat, lon, nøjagtighed]) som sted.
fn gps_spot(pos: &wasm_bindgen::JsValue) -> Option<Spot> {
    let a = js_sys::Array::from(pos);
    let (lat, lon) = (a.get(0).as_f64()?, a.get(1).as_f64()?);
    (lat.is_finite() && lon.is_finite()).then_some(Spot { lat, lon, accuracy: a.get(2).as_f64().unwrap_or(0.0), gps: true })
}

/// Senest brugte sted (gemmes kun i browseren).
fn stored_spot() -> Option<Spot> {
    let s = net::store_get("spot")?;
    let mut it = s.split(',');
    let (lat, lon): (f64, f64) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    (lat.is_finite() && lon.is_finite()).then_some(Spot { lat, lon, accuracy: 0.0, gps: it.next() == Some("1") })
}
