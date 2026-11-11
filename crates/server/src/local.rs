//! Model-udsigt for et vilkårligt punkt ("Her"-visningen). Radar-delen beregner browseren selv
//! ud fra radarpakken; herfra kommer DMI HARMONIE for de næste 3 timer samt vejret lige nu.
use crate::AppState;
use crate::error::{Error, Result};
use crate::model;
use crate::plan::{r2, slots};
use regn_core::api::Local;

/// Modellen slås op på et ~1 km gitter, så nabopositioner deler svar (og serveren aldrig ser den præcise position).
fn snap(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub async fn local(st: &AppState, lat: f64, lon: f64, fresh: bool) -> Result<Local> {
    let (lat, lon) = (snap(lat), snap(lon));
    let max_age = if fresh { model::TTL_FRESH } else { model::TTL };
    let forecast = st.model.get(&st.http, &[(lat, lon)], max_age).await?;
    let loc = forecast.locs.first().ok_or_else(|| Error::Upstream("open-meteo: intet punkt".into()))?;
    let now = crate::now();
    let (sunrise, sunset) = loc.daylight(now);
    let model: Vec<_> = slots(now).into_iter().map(|t| loc.time_point(t)).map(|p| regn_core::api::TimePoint { rate: r2(p.rate), ..p }).collect();
    Ok(Local { generated_at: now, lat, lon, now: loc.now_info(model.first().map_or(0.0, |p| p.rate)), sunrise, sunset, model })
}
