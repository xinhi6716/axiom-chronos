# Local changes to gpui-pre-windows 0.3.11

This directory is gpui-pre-windows 0.3.11 from crates.io (Apache-2.0, see LICENSE-APACHE; upstream
https://github.com/zed-industries/zed). Axiom Chronos uses it through `[patch.crates-io]` in the root
Cargo.toml and in tests/desktop-smoke/Cargo.toml.

Every change is marked "Axiom Chronos patch (AM-2026-12-01-244)" in the source.

## Demand-driven frames

Upstream's VSyncProvider thread invalidates every window on every vblank. An idle window therefore wakes
that thread and handles a WM_PAINT at the display refresh rate. On a 170 Hz display that is about 1.3% of
one core with nothing on screen changing.

gpui-pre already drives frames on demand through `PlatformWindow::schedule_frame` and `frame_waker`.
macOS, Wayland and web implement those; Windows did not.

This copy implements both hooks for Windows windows. The vsync thread waits on a `FrameDemand` until a frame
is asked for, waking once a second for its stop, device-lost and device-invalidation checks.

Code that relied on the redraw every vsync now asks for frames itself:
- **Re-entrant draws:** a deferred re-entrant draw asks for a frame.
- **Device invalidation:** a renderer resize that invalidates the devices asks for a frame.
- **Touchpad gestures:** a touchpad gesture (DirectManipulation running or in inertia) asks for a frame
  after each update.

Files: src/vsync.rs, src/platform.rs, src/window.rs, src/events.rs, src/direct_manipulation.rs.
