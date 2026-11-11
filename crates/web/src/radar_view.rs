//! Radar-rendering i WASM: observerede billeder og nowcast tegnes direkte i et <canvas>
//! for præcis det kortudsnit der vises, med samme Rust-kode som serveren regner med.
use crate::map;
use regn_core::api::RadarPack;
use regn_core::radar::{Nowcaster, Summed, spread};
use regn_core::render::{Field, View};
use wasm_bindgen::{Clamped, JsCast};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};

/// Hvor langt frem radaren kan spoles (sekunder efter seneste billede).
pub const FORECAST_SEC: f64 = 90.0 * 60.0;

type Bounds = [[f64; 2]; 2];

struct Data {
    pack: RadarPack,
    /// summeret tabel for seneste billede (til prognosen)
    summed: Summed,
}

/// Hvad feltet (farvetrin pr. radarpixel) aktuelt indeholder.
#[derive(Clone, Copy, PartialEq)]
enum FieldKey {
    None,
    /// observeret billede nr. i
    Observed(usize),
    /// prognose udglattet over ± n pixels
    Forecast(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Observed,
    Forecast,
}

pub struct RadarView {
    canvas: HtmlCanvasElement,
    ctx: CanvasRenderingContext2d,
    data: Option<Data>,
    /// seneste kortudsnit fra Leaflet: (grænser, bredde, højde)
    wanted: Option<(Bounds, usize, usize)>,
    view: Option<View>,
    /// grænser der skal meldes til Leaflet sammen med næste tegning
    pending_bounds: Option<Bounds>,
    field: Field,
    field_key: FieldKey,
    rgba: Vec<u8>,
    /// senest tegnede tidspunkt (i halve minutter)
    drawn: Option<i64>,
}

impl RadarView {
    pub fn new() -> Option<Self> {
        let canvas: HtmlCanvasElement = web_sys::window()?.document()?.create_element("canvas").ok()?.unchecked_into();
        let ctx: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.unchecked_into();
        map::set_radar_canvas(&canvas);
        Some(Self { canvas, ctx, data: None, wanted: None, view: None, pending_bounds: None, field: Field::default(), field_key: FieldKey::None, rgba: Vec::new(), drawn: None })
    }

    /// (hjørne, seneste billede): identificerer indholdet, så samme pakke ikke indlæses to gange.
    pub fn key(&self) -> Option<(i32, i32, i64)> {
        self.data.as_ref().map(|d| (d.pack.c0, d.pack.r0, d.pack.frames.last().map_or(0, |f| f.t)))
    }

    /// Radarens tidsspænd: (første billede, seneste billede).
    pub fn span(&self) -> Option<(i64, i64)> {
        let frames = &self.data.as_ref()?.pack.frames;
        Some((frames.first()?.t, frames.last()?.t))
    }

    pub fn nowcaster(&self) -> Option<Nowcaster<'_>> {
        let d = self.data.as_ref()?;
        Some(Nowcaster { summed: &d.summed, motion: d.pack.motion, latest: d.pack.frames.last()?.t, c0: d.pack.c0, r0: d.pack.r0 })
    }

    pub fn motion(&self) -> Option<regn_core::api::Motion> {
        self.data.as_ref().map(|d| d.pack.motion)
    }

    pub fn set_pack(&mut self, pack: RadarPack) {
        let Some(latest) = pack.frames.last() else { return };
        let moved = self.data.as_ref().is_none_or(|d| (d.pack.c0, d.pack.r0) != (pack.c0, pack.r0));
        self.data = Some(Data { summed: Summed::new(&latest.data), pack });
        self.field_key = FieldKey::None;
        self.drawn = None;
        if moved {
            self.rebuild_view();
        }
    }

    /// Leaflet har flyttet/zoomet kortet: tegn fremover for dette udsnit.
    pub fn set_view(&mut self, bounds: Bounds, width: usize, height: usize) {
        self.wanted = Some((bounds, width.clamp(16, 1024), height.clamp(16, 1024)));
        self.rebuild_view();
    }

    fn rebuild_view(&mut self) {
        let (Some(d), Some((bounds, w, h))) = (&self.data, self.wanted) else { return };
        self.view = Some(View::new(bounds, w, h, d.pack.c0, d.pack.r0));
        if self.canvas.width() != w as u32 || self.canvas.height() != h as u32 {
            self.canvas.set_width(w as u32);
            self.canvas.set_height(h as u32);
        }
        self.rgba.resize(w * h * 4, 0);
        self.pending_bounds = Some(bounds);
        self.drawn = None;
    }

    /// Tegn radaren som den ser ud på tidspunkt t (unix-sek). None hvis der ikke er noget at tegne endnu.
    pub fn draw(&mut self, t: f64) -> Option<Kind> {
        let (d, view) = (self.data.as_ref()?, self.view.as_ref()?);
        let frames = &d.pack.frames;
        let latest = frames.last()?.t as f64;
        let kind = if t <= latest { Kind::Observed } else { Kind::Forecast };
        let key = (t / 30.0).round() as i64;
        if self.drawn == Some(key) {
            return Some(kind);
        }
        // Feltet + hvor mange minutter det skal flyttes langs bevægelsen.
        let (field_key, shift_min) = match kind {
            // Seneste observation før t, flyttet frem -> flydende animation mellem billederne.
            Kind::Observed => {
                let i = frames.iter().rposition(|f| f.t as f64 <= t).unwrap_or(0);
                (FieldKey::Observed(i), ((t - frames[i].t as f64) / 60.0).max(0.0) as f32)
            }
            // Prognose: seneste billede flyttet og udglattet med voksende usikkerhed.
            Kind::Forecast => {
                let lead = ((t - latest) / 60.0) as f32;
                (FieldKey::Forecast(spread(lead).ceil() as usize), lead)
            }
        };
        if self.field_key != field_key {
            match field_key {
                FieldKey::Observed(i) => self.field.set_observed(&frames[i].data),
                FieldKey::Forecast(half) => self.field.set_forecast(&d.summed, half),
                FieldKey::None => {}
            }
            self.field_key = field_key;
        }
        let m = d.pack.motion;
        view.render(&self.field, m.vx * shift_min, m.vy * shift_min, &mut self.rgba);
        let img = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&self.rgba[..]), view.width as u32, view.height as u32).ok()?;
        self.ctx.put_image_data(&img, 0.0, 0.0).ok()?;
        if let Some([[s, w], [n, e]]) = self.pending_bounds.take() {
            map::set_radar_bounds(s, w, n, e);
        }
        self.drawn = Some(key);
        Some(kind)
    }
}
