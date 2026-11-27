#![allow(dead_code)]
use axiom::desktop::targets::place::WindowRole;

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub rect: (i32, i32, i32, i32),
    pub primary: bool,
    pub hz: u32,
    pub dpi: u32,
    pub device: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Secondary,
    Offscreen,
}
pub fn place(monitors: &[Monitor]) -> Place {
    if monitors.iter().any(|m| !m.primary) {
        Place::Secondary
    } else {
        Place::Offscreen
    }
}
pub fn launch_place(monitors: &[Monitor]) -> Result<Place, String> {
    if monitors.iter().filter(|monitor| monitor.primary).count() != 1 {
        return Err("no_display: could not identify the primary display".into());
    }
    Ok(place(monitors))
}

pub fn launch_place_for(monitors: &[Monitor], size: (f32, f32)) -> Result<Place, String> {
    let preferred = launch_place(monitors)?;
    let fits = monitors.iter().filter(|m| !m.primary).all(|m| {
        let (left, top, right, bottom) = m.rect;
        let scale = f64::from(m.dpi) / 96.;
        let width = f64::from(right) - f64::from(left);
        let height = f64::from(bottom) - f64::from(top);
        let inset = 40. * scale;
        m.dpi != 0 && inset + f64::from(size.0) * scale <= width
            && inset + f64::from(size.1) * scale <= height
    });
    Ok(if fits { preferred } else { Place::Offscreen })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_window_uses_offscreen_before_showing() {
        let monitors = [
            Monitor { rect: (0, 0, 2560, 1440), primary: true, hz: 170, dpi: 96, device: "main".into() },
            Monitor { rect: (-1920, 0, 0, 1080), primary: false, hz: 60, dpi: 96, device: "left".into() },
        ];
        assert_eq!(launch_place_for(&monitors, (1100., 700.)), Ok(Place::Secondary));
        assert_eq!(
            launch_place_for(&monitors, (1920., 1200.)), Ok(Place::Offscreen),
            "a 1920x1200 window cannot fit on the 1920x1080 second display"
        );
    }

    #[test]
    fn storm_follows_the_visible_window_after_mini_closes() {
        use WindowRole::{Main, Mini};

        let main = WinInfo { hwnd: 1, pid: 7, rect: (0, 0, 1280, 800), visible: true };
        let mini = WinInfo { hwnd: 2, rect: (0, 0, 380, 520), ..main.clone() };
        let duplicate = WinInfo { hwnd: 3, ..mini.clone() };
        let role_of = |hwnd| match hwnd { 1 => Some(Main), 2 | 3 => Some(Mini), _ => None };
        assert_eq!(select_storm_window(&[main.clone(), mini.clone()], 7, Mini, role_of), Ok((2, Mini)));
        let hidden = WinInfo { visible: false, ..mini.clone() };
        let switched = [main.clone(), hidden];
        assert_eq!(select_storm_window(&switched, 7, Mini, role_of), Ok((1, Main)),
            "the storm must follow the same instance's main window after Mini closes");
        assert!(select_window(&switched, 7, Mini, role_of).is_err(), "capture must still require Mini");
        assert!(select_storm_window(&[main.clone(), mini, duplicate], 7, Mini, role_of).is_err());
        let foreign = WinInfo { pid: 8, ..main };
        assert!(select_storm_window(&[foreign], 7, Mini, role_of).is_err());
    }
}
pub fn place_args(p: Place) -> [&'static str; 2] {
    ["--place", p.name()]
}
impl Place {
    pub fn name(self) -> &'static str {
        match self {
            Self::Secondary => "secondary",
            Self::Offscreen => "offscreen",
        }
    }
}
pub fn monitor_of(monitors: &[Monitor], rect: (i32, i32, i32, i32)) -> Option<&Monitor> {
    monitors
        .iter()
        .filter_map(|m| {
            let w = (i64::from(rect.2.min(m.rect.2)) - i64::from(rect.0.max(m.rect.0))).max(0);
            let h = (i64::from(rect.3.min(m.rect.3)) - i64::from(rect.1.max(m.rect.1))).max(0);
            (w > 0 && h > 0).then_some((w * h, m))
        })
        .max_by_key(|(area, _)| *area)
        .map(|(_, m)| m)
}
#[derive(Clone, Debug)]
pub struct WinInfo {
    pub hwnd: usize,
    pub pid: u32,
    pub rect: (i32, i32, i32, i32),
    pub visible: bool,
}

pub fn select_window(
    windows: &[WinInfo], pid: u32, wanted: WindowRole,
    role_of: impl Fn(usize) -> Option<WindowRole>,
) -> Result<usize, String> {
    matching_window(windows, pid, wanted, &role_of)?
        .ok_or_else(|| format!("no visible {} window for pid {pid}", role_name(wanted)))
}

fn role_name(role: WindowRole) -> &'static str {
    match role { WindowRole::Main => "main", WindowRole::Mini => "Mini" }
}

fn matching_window(
    windows: &[WinInfo], pid: u32, wanted: WindowRole,
    role_of: &impl Fn(usize) -> Option<WindowRole>,
) -> Result<Option<usize>, String> {
    let mut matches = windows.iter().filter(|window| {
        let (left, top, right, bottom) = window.rect;
        window.pid == pid && window.visible && left < right && top < bottom
            && role_of(window.hwnd) == Some(wanted)
    });
    match (matches.next(), matches.next()) {
        (Some(window), None) => Ok(Some(window.hwnd)),
        (None, _) => Ok(None),
        _ => Err(format!("multiple visible {} windows for pid {pid}", role_name(wanted))),
    }
}

pub fn select_storm_window(
    windows: &[WinInfo], pid: u32, wanted: WindowRole,
    role_of: impl Fn(usize) -> Option<WindowRole>,
) -> Result<(usize, WindowRole), String> {
    if let Some(hwnd) = matching_window(windows, pid, wanted, &role_of)? {
        return Ok((hwnd, wanted));
    }
    let other = match wanted { WindowRole::Main => WindowRole::Mini, WindowRole::Mini => WindowRole::Main };
    select_window(windows, pid, other, role_of).map(|hwnd| (hwnd, other))
}

pub fn window_violations(
    windows: &[WinInfo],
    monitors: &[Monitor],
    place: Place,
    foreground_pid: u32,
    pid: u32,
) -> Vec<String> {
    let mut violations = Vec::new();
    for window in windows.iter().filter(|w| w.pid == pid && w.visible) {
        let overlaps = |m: &Monitor| {
            window.rect.0.max(m.rect.0) < window.rect.2.min(m.rect.2)
                && window.rect.1.max(m.rect.1) < window.rect.3.min(m.rect.3)
        };
        if let Some(m) = monitors.iter().find(|m| m.primary && overlaps(m)) {
            violations.push(format!(
                "pid {pid} window {:#x} is on primary display {}",
                window.hwnd, m.device
            ));
        }
        if place == Place::Offscreen {
            if let Some(m) = monitors.iter().find(|m| overlaps(m)) {
                violations.push(format!(
                    "pid {pid} offscreen window {:#x} overlaps display {}",
                    window.hwnd, m.device
                ));
            }
        }
    }
    if foreground_pid == pid {
        violations.push(format!("application pid {pid} is foreground"));
    }
    violations
}
