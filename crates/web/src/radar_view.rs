//! Radar-rendering i WASM: observerede billeder og nowcast tegnes direkte i et <canvas>,
//! minut for minut, med samme Rust-kode som serveren bruger til beregningen.
use crate::map;
use regn_core::api::RadarPack;
use regn_core::radar::{Overlay, Summed};
use wasm_bindgen::{Clamped, JsCast};
use web_sys::{CanvasRenderingContext2d, HtmlCanvasElement, ImageData};

pub const SIZE: usize = 480;

pub struct RadarView {
    pack: RadarPack,
    overlay: Overlay,
    summed: Summed,
    rgba: Vec<u8>,
    ctx: CanvasRenderingContext2d,
    last_key: i64,
}

pub enum Kind {
    Obs,
    Fc,
}

impl RadarView {
    /// Genbruger kortlaget (projektionstabellen) hvis croppet er det samme.
    pub fn new(pack: RadarPack, prev: Option<RadarView>) -> Option<Self> {
        let latest = pack.frames.last()?;
        let summed = Summed::new(&latest.data);
        let (overlay, ctx) = match prev {
            Some(p) if p.pack.c0 == pack.c0 && p.pack.r0 == pack.r0 => (p.overlay, p.ctx),
            _ => {
                let overlay = Overlay::new(pack.center[0], pack.center[1], pack.c0, pack.r0, SIZE);
                let doc = web_sys::window()?.document()?;
                let canvas: HtmlCanvasElement = doc.create_element("canvas").ok()?.unchecked_into();
                canvas.set_width(SIZE as u32);
                canvas.set_height(SIZE as u32);
                let ctx: CanvasRenderingContext2d = canvas.get_context("2d").ok()??.unchecked_into();
                let b = overlay.bounds;
                map::set_radar_canvas(&canvas, b[0][0], b[0][1], b[1][0], b[1][1]);
                (overlay, ctx)
            }
        };
        Some(Self { pack, overlay, summed, rgba: vec![0; SIZE * SIZE * 4], ctx, last_key: i64::MIN })
    }

    pub fn start(&self) -> i64 {
        self.pack.frames.first().map_or(0, |f| f.t)
    }
    pub fn latest(&self) -> i64 {
        self.pack.frames.last().map_or(0, |f| f.t)
    }

    /// Tegn radaren som den ser ud på tidspunkt t (unix-sek).
    pub fn draw(&mut self, t: f64) -> Kind {
        let latest = self.latest() as f64;
        let kind = if t <= latest { Kind::Obs } else { Kind::Fc };
        let key = (t / 30.0).round() as i64;
        if key == self.last_key {
            return kind;
        }
        self.last_key = key;
        let m = self.pack.motion;
        if t <= latest {
            // Seneste observation før t, flyttet frem langs bevægelsen -> flydende animation mellem billederne.
            let f = self.pack.frames.iter().rev().find(|f| f.t as f64 <= t).unwrap_or(&self.pack.frames[0]);
            let dt = ((t - f.t as f64) / 60.0) as f32;
            self.overlay.render_observed(&f.data, m.vx * dt, m.vy * dt, &mut self.rgba);
        } else {
            self.overlay.render_forecast(&self.summed, &m, ((t - latest) / 60.0) as f32, &mut self.rgba);
        }
        if let Ok(img) = ImageData::new_with_u8_clamped_array_and_sh(Clamped(&self.rgba[..]), SIZE as u32, SIZE as u32) {
            let _ = self.ctx.put_image_data(&img, 0.0, 0.0);
        }
        kind
    }
}
