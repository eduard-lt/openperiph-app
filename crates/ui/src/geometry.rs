//! The main window's size and place, kept between launches in
//! `<local dir>/window.json`: logical size, physical position, maximised.
//! The first launch opens at a size that fits the screen.

use serde_json::{json, Value};
use std::path::PathBuf;

use crate::system;

/// First launch: roomy enough for Home's three columns and a device page
/// with tabs, but never more than most of the screen.
const DEFAULT: (f32, f32) = (1240.0, 820.0);
const MIN: (f32, f32) = (600.0, 460.0);

fn path() -> Option<PathBuf> {
    system::local_dir().map(|d| d.join("window.json"))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub width: f32,
    pub height: f32,
    pub pos: Option<(i32, i32)>,
    pub maximized: bool,
}

/// Read what was saved; anything missing or odd falls back to defaults.
pub fn parse(v: &Value) -> Option<Geometry> {
    let f = |k: &str| v.get(k).and_then(Value::as_f64);
    let (w, h) = (f("width")? as f32, f("height")? as f32);
    if !(w.is_finite() && h.is_finite()) || w < MIN.0 || h < MIN.1 {
        return None;
    }
    let pos = match (f("x"), f("y")) {
        (Some(x), Some(y)) => Some((x as i32, y as i32)),
        _ => None,
    };
    let maximized = v.get("maximized").and_then(Value::as_bool).unwrap_or(false);
    Some(Geometry {
        width: w,
        height: h,
        pos,
        maximized,
    })
}

/// The size for a work area of `work` logical px: the default, shrunk to
/// 90 % of the screen.
pub fn fit(work: Option<(f32, f32)>) -> (f32, f32) {
    match work {
        Some((ww, wh)) => (
            DEFAULT.0.min(ww * 0.9).max(MIN.0),
            DEFAULT.1.min(wh * 0.9).max(MIN.1),
        ),
        None => DEFAULT,
    }
}

/// Before the window shows: the saved size and place, or a fitting default.
/// Returns whether it should open maximised.
pub fn restore(w: &slint::Window) -> bool {
    let scale = system::dpi_scale();
    let work = system::work_area();
    let work_logical = work.map(|(l, t, r, b)| ((r - l) as f32 / scale, (b - t) as f32 / scale));
    let saved = path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| parse(&v));
    let Some(g) = saved else {
        let (width, height) = fit(work_logical);
        w.set_size(slint::LogicalSize::new(width, height));
        return false;
    };
    let (mw, mh) = work_logical.unwrap_or((f32::MAX, f32::MAX));
    w.set_size(slint::LogicalSize::new(g.width.min(mw), g.height.min(mh)));
    // Only where it is still on the screen (a monitor may have gone).
    if let (Some((x, y)), Some((l, t, r, b))) = (g.pos, work) {
        if x >= l - 50 && y >= t - 10 && x < r - 120 && y < b - 60 {
            w.set_position(slint::PhysicalPosition::new(x, y));
        }
    }
    g.maximized
}

/// On close: remember the size and place (the restored size, when
/// maximised, is the one last seen before maximising).
pub fn save(w: &slint::Window, last_normal: Option<Geometry>) {
    let maximized = w.is_maximized();
    let g = if maximized {
        match last_normal {
            Some(n) => Geometry {
                maximized: true,
                ..n
            },
            None => return,
        }
    } else {
        current(w)
    };
    let v = json!({
        "width": g.width,
        "height": g.height,
        "x": g.pos.map(|p| p.0),
        "y": g.pos.map(|p| p.1),
        "maximized": g.maximized,
    });
    if let Some(p) = path() {
        let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
        let _ = std::fs::write(p, v.to_string());
    }
}

/// The window as it is now (not maximised).
pub fn current(w: &slint::Window) -> Geometry {
    let scale = w.scale_factor();
    let s = w.size();
    let p = w.position();
    Geometry {
        width: s.width as f32 / scale,
        height: s.height as f32 / scale,
        pos: Some((p.x, p.y)),
        maximized: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_saved_and_rejects_nonsense() {
        let g =
            parse(&json!({"width": 1300.0, "height": 900.0, "x": 10, "y": 20, "maximized": true}))
                .unwrap();
        assert_eq!(g.pos, Some((10, 20)));
        assert!(g.maximized);
        assert!(parse(&json!({"width": 100.0, "height": 900.0})).is_none());
        assert!(parse(&json!({"height": 900.0})).is_none());
    }

    #[test]
    fn default_fits_small_screens() {
        assert_eq!(fit(None), DEFAULT);
        assert_eq!(fit(Some((1280.0, 680.0))), (1152.0, 612.0));
        assert_eq!(fit(Some((2560.0, 1400.0))), DEFAULT);
    }
}
