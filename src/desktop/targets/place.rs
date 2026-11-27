use gpui_kit::*;
#[cfg(windows)]
use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::HMONITOR};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place { Secondary, Offscreen }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum WindowRole { Main = 1, Mini = 2 }
impl WindowRole {
 pub fn for_target(target: Option<&str>) -> Self {
  if target == Some("mini") { Self::Mini } else { Self::Main }
 }
 pub fn key(self) -> &'static str {
  match self { Self::Main => "main", Self::Mini => "mini" }
 }
 pub fn from_key(value: &str) -> Option<Self> {
  match value { "main" => Some(Self::Main), "mini" => Some(Self::Mini), _ => None }
 }
}

#[cfg(windows)]
const WINDOW_ROLE_PROPERTY: windows_sys::core::PCWSTR = windows_sys::w!("Chronos.IsolatedWindowRole");

#[cfg(windows)]
pub fn window_role(hwnd: isize) -> Option<WindowRole> {
 use windows_sys::Win32::UI::WindowsAndMessaging::GetPropW;
 match unsafe { GetPropW(hwnd as _, WINDOW_ROLE_PROPERTY) } as usize {
  1 => Some(WindowRole::Main),
  2 => Some(WindowRole::Mini),
  _ => None,
 }
}

impl Place {
 pub fn key(self) -> &'static str { match self { Self::Secondary => "secondary", Self::Offscreen => "offscreen" } }
 pub fn from_key(value: &str) -> Option<Self> { match value { "secondary" => Some(Self::Secondary), "offscreen" => Some(Self::Offscreen), _ => None } }
}

pub struct DisplayInfo { pub id: u32, pub bounds: Bounds<Pixels>, pub primary: bool, pub refresh_hz: Option<f32> }
#[derive(Clone, Debug, PartialEq)]
pub enum Chosen { Display { id: u32, origin: Point<Pixels> }, Offscreen }

/// The top-left corner, in logical pixels on both axes, of an offscreen window: outside every display.
pub(crate) const OFFSCREEN_ORIGIN: f32 = -3000.;
/// How far inside a secondary display's top-left corner, on both axes, a placed window opens.
const DISPLAY_INSET: f32 = 40.;
pub(crate) fn offscreen_origin() -> Point<Pixels> { point(px(OFFSCREEN_ORIGIN), px(OFFSCREEN_ORIGIN)) }

pub fn choose(place: Place, displays: &[DisplayInfo]) -> Chosen {
 if place == Place::Secondary {
  if let Some(display) = displays.iter().find(|display| !display.primary) {
   return Chosen::Display { id: display.id, origin: display.bounds.origin + point(px(DISPLAY_INSET), px(DISPLAY_INSET)) };
  }
 }
 Chosen::Offscreen
}
pub fn window_bounds(chosen: &Chosen, size: Size<Pixels>) -> Bounds<Pixels> {
 let origin = match chosen { Chosen::Display { origin, .. } => *origin, Chosen::Offscreen => offscreen_origin() };
 Bounds { origin, size }
}
pub(crate) struct WindowInputs { pub bounds: Bounds<Pixels>, pub display_id: Option<u32>, pub show: bool, pub focus: bool }
pub(crate) fn window_inputs(chosen: &Chosen, size: Size<Pixels>) -> WindowInputs {
 WindowInputs {
  bounds: window_bounds(chosen, size),
  display_id: match chosen { Chosen::Display { id, .. } => Some(*id), Chosen::Offscreen => None },
  show: false, focus: false,
 }
}
#[cfg(windows)]
struct NativeMonitor {
    id: HMONITOR,
    bounds: RECT,
    primary: bool,
}

#[cfg(windows)]
fn verify_native_geometry(
    window: Result<RECT, String>,
    monitors: Result<Vec<NativeMonitor>, String>,
    selected: Option<(HMONITOR, HMONITOR)>,
) -> Result<(), String> {
    let window = window?;
    let monitors = monitors?;
    if window.left >= window.right || window.top >= window.bottom {
        return Err("window has empty physical bounds".into());
    }
    if !monitors.iter().any(|monitor| monitor.primary) {
        return Err("cannot identify the primary monitor".into());
    }
    let intersects = |monitor: &NativeMonitor| {
        window.left.max(monitor.bounds.left) < window.right.min(monitor.bounds.right)
            && window.top.max(monitor.bounds.top) < window.bottom.min(monitor.bounds.bottom)
    };
    if let Some((expected, actual)) = selected {
        if expected != actual || !monitors.iter().any(|monitor| {
            monitor.id == expected && !monitor.primary && intersects(monitor)
        }) {
            return Err(format!("window landed on monitor {actual:p}, not the selected secondary monitor {expected:p}"));
        }
        if monitors.iter().any(|monitor| monitor.primary && intersects(monitor)) {
            return Err("window overlaps the primary monitor".into());
        }
    } else if monitors.iter().any(intersects) {
        return Err("offscreen window overlaps a monitor".into());
    }
    Ok(())
}

#[cfg(windows)]
fn monitor_snapshot() -> Result<Vec<NativeMonitor>, String> {
    use windows_sys::Win32::{
        Foundation::{BOOL, LPARAM},
        Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, MONITORINFO},
        UI::WindowsAndMessaging::MONITORINFOF_PRIMARY,
    };

    #[derive(Default)]
    struct Snapshot {
        monitors: Vec<NativeMonitor>,
        error: Option<String>,
    }

    unsafe extern "system" fn collect(
        monitor: HMONITOR, _: HDC, _: *mut RECT, parameter: LPARAM,
    ) -> BOOL {
        let snapshot = unsafe { &mut *(parameter as *mut Snapshot) };
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 {
            snapshot.error = Some(format!("cannot query monitor {monitor:p}: {}", std::io::Error::last_os_error()));
            return 0;
        }
        snapshot.monitors.push(NativeMonitor {
            id: monitor,
            bounds: info.rcMonitor,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
        1
    }

    let mut snapshot = Snapshot::default();
    let enumerated = unsafe {
        EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(collect), &mut snapshot as *mut _ as LPARAM)
    };
    if let Some(error) = snapshot.error {
        return Err(error);
    }
    if enumerated == 0 {
        return Err(format!("cannot enumerate monitors: {}", std::io::Error::last_os_error()));
    }
    Ok(snapshot.monitors)
}
#[cfg(test)]
fn offscreen_origin_outside_displays(origin: Point<Pixels>, displays: &[DisplayInfo]) -> bool {
 displays.iter().all(|display| {
  let bounds = display.bounds;
  origin.x < bounds.origin.x || origin.y < bounds.origin.y ||
   origin.x >= bounds.origin.x + bounds.size.width || origin.y >= bounds.origin.y + bounds.size.height
 })
}
pub fn refresh_hz_of(displays: &[DisplayInfo], window_display: u32) -> Option<f32> {
 displays.iter().find(|display| display.id == window_display).and_then(|display| display.refresh_hz)
}

pub struct Installed(pub Chosen);
impl Global for Installed {}

pub(crate) fn display_id(display: &dyn PlatformDisplay) -> u32 { u64::from(display.id()) as u32 }
pub(crate) fn display_infos(cx: &App) -> Vec<DisplayInfo> {
 let primary = cx.primary_display().map(|display| display.id());
 cx.displays().iter().map(|display| DisplayInfo {
  id: display_id(display.as_ref()), bounds: display.bounds(),
  primary: primary.map_or(true, |id| id == display.id()),
  refresh_hz: display.refresh_interval().and_then(|interval| {
   let seconds = interval.as_secs_f32();
   (seconds > 0.).then(|| 1. / seconds).filter(|rate| rate.is_finite())
  }),
 }).collect()
}
pub fn install(place: Place, cx: &mut App) { cx.set_global(Installed(choose(place, &display_infos(cx)))); }
pub fn installed(cx: &App) -> Option<Chosen> { cx.try_global::<Installed>().map(|installed| installed.0.clone()) }
pub fn bounds(size: Size<Pixels>, cx: &App) -> Option<Bounds<Pixels>> { installed(cx).map(|chosen| window_bounds(&chosen, size)) }
pub fn focus(cx: &App) -> bool { installed(cx).is_none() }
pub(crate) fn open_with_system(path: &std::path::Path, cx: &App) {
 if focus(cx) { cx.open_with_system(path); }
}

#[cfg(windows)]
pub(crate) struct ActivationGuard(windows_sys::Win32::UI::WindowsAndMessaging::HHOOK);

#[cfg(windows)]
unsafe extern "system" fn veto_activation(
 code: i32, wp: windows_sys::Win32::Foundation::WPARAM, lp: windows_sys::Win32::Foundation::LPARAM,
) -> windows_sys::Win32::Foundation::LRESULT {
 use windows_sys::Win32::UI::WindowsAndMessaging::{CallNextHookEx, HCBT_ACTIVATE};
 if code == HCBT_ACTIVATE as i32 { return 1; }
 unsafe { CallNextHookEx(std::ptr::null_mut(), code, wp, lp) }
}

#[cfg(windows)]
impl ActivationGuard {
 pub(crate) fn install() -> std::io::Result<Self> {
  use windows_sys::Win32::{
   System::Threading::GetCurrentThreadId,
   UI::WindowsAndMessaging::{SetWindowsHookExW, WH_CBT},
  };
  let hook = unsafe { SetWindowsHookExW(WH_CBT, Some(veto_activation), std::ptr::null_mut(), GetCurrentThreadId()) };
  if hook.is_null() { return Err(std::io::Error::last_os_error()); }
  Ok(Self(hook))
 }
}

#[cfg(windows)]
impl Drop for ActivationGuard {
 fn drop(&mut self) {
  unsafe { windows_sys::Win32::UI::WindowsAndMessaging::UnhookWindowsHookEx(self.0); }
 }
}

// gpui does not re-export raw-window-handle, so identify the newly created
// top-level HWND by comparing this process's windows around open_window.
#[cfg(windows)]
pub(crate) fn process_windows() -> Result<Vec<isize>, String> {
 use windows_sys::Win32::{Foundation::{BOOL, HWND, LPARAM}, UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId}};
 unsafe extern "system" fn collect(hwnd: HWND, param: LPARAM) -> BOOL {
  let mut pid = 0;
  unsafe { GetWindowThreadProcessId(hwnd, &mut pid); }
  if pid == std::process::id() { unsafe { (*(param as *mut Vec<isize>)).push(hwnd as isize); } }
  1
 }
 let mut windows = Vec::new();
 if unsafe { EnumWindows(Some(collect), &mut windows as *mut _ as LPARAM) } == 0 {
  return Err(format!("cannot enumerate windows: {}", std::io::Error::last_os_error()));
 }
 Ok(windows)
}

#[cfg(windows)]
fn protect_isolated_window(hwnd: windows_sys::Win32::Foundation::HWND) -> Result<(), String> {
 use windows_sys::Win32::{
  Foundation::{GetLastError, SetLastError, HWND, LPARAM, LRESULT, WPARAM},
  UI::{
   Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
   WindowsAndMessaging::{
    GetWindowLongPtrW, SetWindowLongPtrW, GWL_EXSTYLE, MA_NOACTIVATE, SWP_NOACTIVATE,
    WINDOWPOS, WM_MOUSEACTIVATE, WM_NCDESTROY, WM_WINDOWPOSCHANGING, WS_EX_NOACTIVATE,
   },
  },
 };
 unsafe extern "system" fn isolate(
  hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM, id: usize, _: usize,
 ) -> LRESULT {
  match message {
   WM_MOUSEACTIVATE => return MA_NOACTIVATE as LRESULT,
   WM_WINDOWPOSCHANGING => {
    if let Some(position) = unsafe { (lp as *mut WINDOWPOS).as_mut() } {
     position.flags |= SWP_NOACTIVATE;
    }
   }
   WM_NCDESTROY => unsafe { RemoveWindowSubclass(hwnd, Some(isolate), id); },
   _ => {}
  }
  unsafe { DefSubclassProc(hwnd, message, wp, lp) }
 }
 unsafe {
  SetLastError(0);
  let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
  if style == 0 && GetLastError() != 0 {
   return Err(format!("cannot read isolated window style: {}", std::io::Error::last_os_error()));
  }
  SetLastError(0);
  if SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_NOACTIVATE as isize) == 0 && GetLastError() != 0 {
   return Err(format!("cannot prevent isolated window activation: {}", std::io::Error::last_os_error()));
  }
  if SetWindowSubclass(hwnd, Some(isolate), 0, 0) == 0 {
   return Err("cannot intercept isolated native window activation".into());
  }
 }
 Ok(())
}

#[cfg(windows)]
pub(crate) fn verify_and_show(chosen: &Chosen, selected_id: Option<DisplayId>, size: Size<Pixels>, displays: &[DisplayInfo], scale: f32, previous: &[isize], role: WindowRole) -> Result<(), String> {
 use windows_sys::Win32::{Foundation::HWND, Graphics::Gdi::{GetMonitorInfoW, MONITORINFO, MonitorFromWindow, MONITOR_DEFAULTTONEAREST}, UI::WindowsAndMessaging::{GetWindowRect, SetPropW, SetWindowPos, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW}};
 let new: Vec<_> = process_windows()?.into_iter().filter(|hwnd| !previous.contains(hwnd)).collect();
 let hwnd = match new.as_slice() {
  [hwnd] => *hwnd as HWND,
  _ => return Err(format!("cannot identify {} window (found {} new process windows)", role.key(), new.len())),
 };
 protect_isolated_window(hwnd)?;
 // Hidden gpui windows retain their requested placement internally and are
 // initially created with CW_USEDEFAULT. Apply it before verification.
 let mut expected_monitor = None;
 let (x, y, width, height, flags) = match chosen {
  Chosen::Display { id, origin } => {
   // On gpui's Windows backend the full DisplayId is the HMONITOR. Keep
   // the full value obtained from cx.displays(), not the truncated u32 key.
   let monitor = u64::from(selected_id.ok_or_else(|| format!("display {id} has no corresponding monitor"))?) as usize as HMONITOR;
   let display = displays.iter().find(|display| display.id == *id).ok_or_else(|| format!("display {id} is no longer available"))?;
   let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
   info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
   if unsafe { GetMonitorInfoW(monitor, &mut info) } == 0 { return Err(format!("cannot query monitor {monitor:p}: {}", std::io::Error::last_os_error())); }
   let display_scale = (info.rcMonitor.right - info.rcMonitor.left) as f32 / f32::from(display.bounds.size.width);
   if !display_scale.is_finite() || display_scale <= 0. { return Err(format!("invalid scale for monitor {monitor:p}")); }
   expected_monitor = Some(monitor);
   ((f32::from(origin.x) * display_scale).round() as i32, (f32::from(origin.y) * display_scale).round() as i32,
    (f32::from(size.width) * display_scale).round() as i32, (f32::from(size.height) * display_scale).round() as i32, 0)
  },
  Chosen::Offscreen => (0, 0, (f32::from(size.width) * scale).round() as i32, (f32::from(size.height) * scale).round() as i32, SWP_NOMOVE),
 };
 if unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), x, y, width, height, flags | SWP_NOACTIVATE | SWP_NOZORDER) } == 0 {
  return Err(format!("cannot set hidden window bounds: {}", std::io::Error::last_os_error()));
 }
 if matches!(chosen, Chosen::Offscreen) && unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), -3000, -3000, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) } == 0 {
  return Err(format!("cannot move window offscreen: {}", std::io::Error::last_os_error()));
 }
 let mut rect: RECT = unsafe { std::mem::zeroed() };
 let rect = if unsafe { GetWindowRect(hwnd, &mut rect) } == 0 {
  Err(format!("cannot query window bounds: {}", std::io::Error::last_os_error()))
 } else {
  Ok(rect)
 };
 let selected = expected_monitor.map(|expected| {
  (expected, unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) })
 });
 verify_native_geometry(rect, monitor_snapshot(), selected)?;
 if unsafe { SetPropW(hwnd, WINDOW_ROLE_PROPERTY, role as usize as _) } == 0 {
  return Err(format!("cannot mark isolated window role: {}", std::io::Error::last_os_error()));
 }
 let flags = SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER;
 if unsafe { SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, flags) } == 0 {
  return Err(format!("cannot show isolated window: {}", std::io::Error::last_os_error()));
 }
 Ok(())
}

#[cfg(test)]
mod tests {
 use super::*;
 use std::prelude::v1::test;

 #[test]
 fn isolated_show_cannot_inherit_the_launchers_activation_state() {
  let show = include_str!("place.rs").split("pub(crate) fn verify_and_show(").nth(1)
   .unwrap().split("#[cfg(test)]").next().unwrap();
  assert!(show.contains("SWP_SHOWWINDOW") && !show.contains("ShowWindow("),
   "the first isolated show must retain SWP_NOACTIVATE even when the launcher supplies a show state");
 }

 #[cfg(windows)]
 #[test]
 fn isolated_native_mouse_activation_is_refused() {
  use windows_sys::Win32::UI::WindowsAndMessaging::HCBT_ACTIVATE;
  let _guard = ActivationGuard::install().expect("install the isolated thread's activation guard");
  assert_eq!(unsafe { veto_activation(HCBT_ACTIVATE as i32, 0, 0) }, 1,
   "native activation must be vetoed before dispatch reaches the window");
  use windows_sys::Win32::{
   Foundation::{HWND, LPARAM, LRESULT, WPARAM},
   UI::{
    Shell::{DefSubclassProc, SetWindowSubclass},
    WindowsAndMessaging::{
     CreateWindowExW, DestroyWindow, SendMessageW, HWND_MESSAGE, MA_ACTIVATE, MA_NOACTIVATE,
     WM_MOUSEACTIVATE,
    },
   },
  };
  unsafe extern "system" fn activate(
   hwnd: HWND, message: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize,
  ) -> LRESULT {
   if message == WM_MOUSEACTIVATE {
    return MA_ACTIVATE as LRESULT;
   }
   unsafe { DefSubclassProc(hwnd, message, wp, lp) }
  }
  let hwnd = unsafe {
   CreateWindowExW(0, windows_sys::w!("STATIC"), std::ptr::null(), 0, 0, 0, 0, 0,
    HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null())
  };
  assert!(!hwnd.is_null(), "message-only test window");
  struct Owner(HWND);
  impl Drop for Owner {
   fn drop(&mut self) { unsafe { DestroyWindow(self.0); } }
  }
  let _owner = Owner(hwnd);
  assert_ne!(unsafe { SetWindowSubclass(hwnd, Some(activate), 1, 0) }, 0);
  let response = || unsafe { SendMessageW(hwnd, WM_MOUSEACTIVATE, 0, 0) };
  assert_eq!(response(), MA_ACTIVATE as LRESULT, "fixtures must expose the toolkit activation request");
  protect_isolated_window(hwnd).unwrap();
  assert_eq!(response(), MA_NOACTIVATE as LRESULT, "isolated window must decline native activation");
 }

 #[cfg(windows)]
 fn native_rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
  RECT { left, top, right, bottom }
 }

 #[cfg(windows)]
 fn native_monitors() -> Vec<NativeMonitor> {
  vec![
   NativeMonitor { id: 1usize as HMONITOR, bounds: native_rect(0, 0, 100, 100), primary: true },
   NativeMonitor { id: 2usize as HMONITOR, bounds: native_rect(-100, 0, 0, 100), primary: false },
  ]
 }

 #[cfg(windows)]
 #[test]
 fn native_offscreen_allows_no_positive_area_intersection() {
  let primary_only = || native_monitors().into_iter().take(1).collect();
  let verify = |rect| verify_native_geometry(Ok(rect), Ok(primary_only()), None);
  assert!(verify(native_rect(-95, -90, -1, -1)).is_ok(), "a fully offscreen window must pass on a single monitor");
  assert!(verify(native_rect(-50, 0, 0, 90)).is_ok(), "touching only the monitor edge is offscreen");
  assert!(verify(native_rect(-50, 0, 1, 90)).is_err(), "any positive overlap must refuse show");
 }

 #[cfg(windows)]
 #[test]
 fn native_offscreen_requires_no_physical_display_overlap() {
  let rect = native_rect(-99, 1, -1, 99);
  assert!(verify_native_geometry(Ok(rect), Ok(native_monitors()), None).is_err(),
   "overlap on a secondary also blocks offscreen show");
 }

 #[cfg(windows)]
 #[test]
 fn native_secondary_requires_the_selected_nonprimary_monitor() {
  let primary = 1usize as HMONITOR;
  let secondary = 2usize as HMONITOR;
  let verify = |rect, landed| verify_native_geometry(Ok(rect), Ok(native_monitors()), Some((secondary, landed)));
  assert!(verify(native_rect(-99, 1, -1, 99), secondary).is_ok(), "the selected secondary monitor must pass");
  assert!(verify(native_rect(-99, 1, -1, 99), primary).is_err(), "the wrong monitor must refuse show");
  assert!(verify(native_rect(-99, 1, -1, 99), std::ptr::null_mut()).is_err(), "a missing monitor must refuse show");
  assert!(verify(native_rect(-99, 1, 1, 99), secondary).is_err(), "a secondary window must not overlap the primary monitor");
 }

 #[cfg(windows)]
 #[test]
 fn native_geometry_preserves_query_failures() {
  let rect = native_rect(-95, -90, -1, -1);
  assert_eq!(verify_native_geometry(Err("window query failed".into()), Ok(native_monitors()), None).unwrap_err(), "window query failed");
  assert_eq!(verify_native_geometry(Ok(rect), Err("monitor query failed".into()), None).unwrap_err(), "monitor query failed");
  assert!(verify_native_geometry(Ok(rect), Ok(Vec::new()), None).is_err(), "an empty monitor inventory must refuse show");
 }

 fn displays() -> Vec<DisplayInfo> {
  vec![
   DisplayInfo { id: 1, bounds: Bounds { origin: point(px(0.), px(0.)), size: size(px(2560.), px(1440.)) }, primary: true, refresh_hz: Some(170.) },
   DisplayInfo { id: 2, bounds: Bounds { origin: point(px(-1920.), px(0.)), size: size(px(1920.), px(1080.)) }, primary: false, refresh_hz: Some(60.) },
  ]
 }
 #[test]
 fn secondary_window_inputs_select_display_and_start_hidden() {
  let chosen = choose(Place::Secondary, &displays());
  let inputs = window_inputs(&chosen, size(px(800.), px(600.)));
  assert_eq!(inputs.display_id, Some(2));
  assert!(!inputs.show);
  assert!(!inputs.focus);
 }
 #[test]
 fn placements_choose_secondary_or_offscreen() {
  let displays = displays();
  let secondary = choose(Place::Secondary, &displays);
  assert!(matches!(secondary, Chosen::Display { id: 2, .. }));
  assert_eq!(choose(Place::Secondary, &displays[..1]), Chosen::Offscreen);
  assert_eq!(choose(Place::Offscreen, &displays), Chosen::Offscreen);
 }
 #[test]
 fn offscreen_target_is_outside_single_display_and_selects_no_display() {
  let displays = displays();
  let chosen = choose(Place::Offscreen, &displays[..1]);
  assert_eq!(chosen, Chosen::Offscreen);
  let inputs = window_inputs(&chosen, size(px(800.), px(600.)));
  assert_eq!(inputs.bounds.origin, point(px(-3000.), px(-3000.)));
  assert_eq!(inputs.display_id, None);
  assert!(offscreen_origin_outside_displays(inputs.bounds.origin, &displays[..1]));
  assert!(!offscreen_origin_outside_displays(point(px(0.), px(0.)), &displays[..1]));
 }
 #[test]
 fn chooses_secondary_or_offscreen() {
  let displays = displays();
  let chosen = choose(Place::Secondary, &displays);
  match chosen {
   Chosen::Display { id, origin } => {
    assert_eq!(id, 2);
    assert!(!displays.iter().find(|d| d.id == id).unwrap().primary);
    let b = displays[1].bounds;
    assert_eq!(origin, point(px(-1880.), px(40.)));
    assert!(origin.x >= b.origin.x && origin.x < b.origin.x + b.size.width);
    assert!(origin.y >= b.origin.y && origin.y < b.origin.y + b.size.height);
   },
   _ => panic!("secondary was not chosen"),
  }
  assert!(matches!(choose(Place::Secondary, &displays[..1]), Chosen::Offscreen));
  assert!(matches!(choose(Place::Offscreen, &displays), Chosen::Offscreen));
  assert_eq!(window_bounds(&Chosen::Offscreen, size(px(10.), px(20.))).origin, point(px(-3000.), px(-3000.)));
 }
 #[test]
 fn refresh_uses_the_window_display() {
  let displays = displays();
  assert_eq!(refresh_hz_of(&displays, 2), Some(60.));
  assert_eq!(refresh_hz_of(&displays, 1), Some(170.));
  assert_eq!(refresh_hz_of(&displays, 99), None);
 }
}
