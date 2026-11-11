//! Ikoner som inline-SVG (24 x 24, streg). Én sti pr. ikon.
use leptos::prelude::*;

pub const HOME: &str = "M3 10.5 12 3l9 7.5V20a1 1 0 0 1-1 1h-5v-6H9v6H4a1 1 0 0 1-1-1z";
pub const WORK: &str = "M4 7h16a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H4a1 1 0 0 1-1-1V8a1 1 0 0 1 1-1zM9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2M3 13h18";
pub const LOCATE: &str = "M12 2v3M12 19v3M2 12h3M19 12h3M12 6.5a5.5 5.5 0 1 0 0 11 5.5 5.5 0 0 0 0-11zM12 11a1 1 0 1 0 0 2 1 1 0 0 0 0-2z";
pub const REFRESH: &str = "M20 11a8 8 0 0 0-14.5-4L4 8.5M4 4v4.5h4.5M4 13a8 8 0 0 0 14.5 4l1.5-1.5M20 20v-4.5h-4.5";
pub const SLIDERS: &str = "M4 6h9M17 6h3M4 12h3M11 12h9M4 18h11M19 18h1M15 4v4M9 10v4M17 16v4";
pub const EXPAND: &str = "M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5";
pub const CLOSE: &str = "M6 6l12 12M18 6 6 18";
pub const ARROW: &str = "M5 12h14M13 6l6 6-6 6";
pub const DROP: &str = "M12 3s6 6.2 6 10.5a6 6 0 0 1-12 0C6 9.2 12 3 12 3z";
pub const WIND: &str = "M3 8h10a2.5 2.5 0 1 0-2.5-2.5M3 12h15a3 3 0 1 1-3 3M3 16h7a2 2 0 1 1-2 2";
pub const TEMP: &str = "M10 5a2 2 0 0 1 4 0v8.5a4 4 0 1 1-4 0zM12 9v7";
pub const SUN: &str = "M12 8a4 4 0 1 0 0 8 4 4 0 0 0 0-8zM12 2v2M12 20v2M2 12h2M20 12h2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4";
pub const MOON: &str = "M20 14.5A8 8 0 0 1 9.5 4 8 8 0 1 0 20 14.5z";
pub const CLOCK: &str = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 7v5l3 2";
pub const UMBRELLA: &str = "M12 3a9 9 0 0 1 9 9H3a9 9 0 0 1 9-9zM12 12v7a2 2 0 0 1-4 0M12 2v1";
pub const BULB: &str = "M9 18h6M10 21h4M12 3a6 6 0 0 0-3.5 10.9c.6.5 1 1.3 1 2.1h5c0-.8.4-1.6 1-2.1A6 6 0 0 0 12 3z";
pub const ROUTE: &str = "M6 19a2 2 0 1 0 0-4 2 2 0 0 0 0 4zM18 9a2 2 0 1 0 0-4 2 2 0 0 0 0 4zM8 17h6a3 3 0 0 0 0-6h-4a3 3 0 0 1 0-6h6";
pub const PIN: &str = "M12 21s7-6.2 7-11a7 7 0 1 0-14 0c0 4.8 7 11 7 11zM12 7.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5z";
pub const RISK: &str = "M12 4 3 19h18zM12 10v4M12 16.5v.5";
pub const STAR: &str = "m12 4 2.4 5 5.4.7-4 3.8 1 5.4L12 16.3 7.2 18.9l1-5.4-4-3.8 5.4-.7z";
pub const WARN: &str = "M12 3a9 9 0 1 0 0 18 9 9 0 0 0 0-18zM12 8v5M12 15.5v.5";

/// Streg-ikon. Arver farve og størrelse fra teksten omkring.
pub fn icon(d: &'static str) -> impl IntoView {
    view! { <svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path d=d></path></svg> }
}
