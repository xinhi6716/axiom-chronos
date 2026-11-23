use super::Settings;
use crate::desktop::layout::window;
use gpui_kit::*;
use serde_json::Value;

/// The window's restore rectangle, and whether it opens maximized over it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowPlacement {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl WindowPlacement {
    pub fn of(bounds: WindowBounds) -> Self {
        let rect = bounds.get_bounds();
        Self {
            x: rect.origin.x.as_f32(),
            y: rect.origin.y.as_f32(),
            width: rect.size.width.as_f32(),
            height: rect.size.height.as_f32(),
            maximized: matches!(bounds, WindowBounds::Maximized(_)),
        }
    }

    pub(super) fn parse(value: &Value) -> Option<Self> {
        let number = |key: &str| value.get(key)?.as_f64().map(|n| n as f32).filter(|n| n.is_finite());
        let (width, height) = (number("width")?, number("height")?);
        if width <= 0.0 || height <= 0.0 {
            return None;
        }
        Some(Self {
            x: number("x")?,
            y: number("y")?,
            width,
            height,
            maximized: value.get("maximized").and_then(|value| value.as_bool()).unwrap_or(false),
        })
    }

    /// Where to reopen, moved fully onto the display it overlaps most. `None` when the title
    /// strip would not be reachable on any connected display.
    pub fn restored(&self, displays: &[Bounds<Pixels>], min: Size<Pixels>) -> Option<WindowBounds> {
        let saved = Bounds {
            origin: point(px(self.x), px(self.y)),
            size: size(px(self.width).max(min.width), px(self.height).max(min.height)),
        };
        let strip = Bounds {
            origin: saved.origin,
            size: size(saved.size.width, px(TITLE_STRIP_HEIGHT)),
        };
        let overlap = |display: &Bounds<Pixels>| {
            let shared = display.intersect(&strip);
            shared.size.width.max(Pixels::ZERO).as_f32() * shared.size.height.max(Pixels::ZERO).as_f32()
        };
        let display = displays
            .iter()
            .filter(|d| overlap(d) >= MIN_REACHABLE_STRIP)
            .max_by(|a, b| overlap(a).total_cmp(&overlap(b)))?;
        let width = saved.size.width.min(display.size.width).max(min.width);
        let height = saved.size.height.min(display.size.height).max(min.height);
        let origin = point(
            saved.origin.x.min(display.right() - width).max(display.left()),
            saved.origin.y.min(display.bottom() - height).max(display.top()),
        );
        let rect = Bounds { origin, size: size(width, height) };
        Some(if self.maximized { WindowBounds::Maximized(rect) } else { WindowBounds::Windowed(rect) })
    }
}

const TITLE_STRIP_HEIGHT: f32 = 34.0;
/// A strip about 120 by 24 pixels: enough to grab and drag.
const MIN_REACHABLE_STRIP: f32 = 2880.0;

pub(super) fn recovered_bounds(settings: &Settings, displays: &[Bounds<Pixels>], default: Size<Pixels>, min: Size<Pixels>) -> WindowBounds {
    let saved = settings.window.map(|w| Bounds {
        origin: point(px(w.x), px(w.y)),
        size: size(px(w.width), px(w.height)),
    });
    let default = displays.first().filter(|d| {
        let w = d.size.width.as_f32();
        let h = d.size.height.as_f32();
        w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0
    }).map_or(default, |d| size(default.width.min(d.size.width), default.height.min(d.size.height)));
    let rect = window::recover(saved, displays, default, min);
    if settings.window.is_some_and(|w| w.maximized) {
        WindowBounds::Maximized(rect)
    } else {
        WindowBounds::Windowed(rect)
    }
}

pub fn opening_bounds(settings: &Settings, default: Size<Pixels>, min: Size<Pixels>, cx: &App) -> WindowBounds {
    let displays: Vec<_> = cx.displays().iter().map(|d| d.visible_bounds()).collect();
    recovered_bounds(settings, &displays, default, min)
}
