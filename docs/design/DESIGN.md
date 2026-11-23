---
version: alpha
name: Chronos — Vienna Secession
description: >-
  The visual identity of the Axiom Chronos 3.0 desktop app. A strict, architectural print:
  ink and paper, right angles, an eight-column grid, checkerboard borders, and one stamp gold
  that marks what matters. Values are mirrored from src/desktop/theme.rs,
  src/desktop/components/tokens.rs and src/desktop/motion/tokens.rs, which are normative.
colors:
  ink: "#121110"
  paper: "#F2EDE2"
  stamp-gold: "#C99A2E"
  dark:
    canvas: "{colors.ink}"
    surface: "#1A1917"
    raised: "#23211E"
    border: "#3B3731"
    on-surface: "{colors.paper}"
    muted: "#B0A99C"
    primary: "{colors.stamp-gold}"
    ok: "#7CC4A4"
    run: "#8FB8DE"
    review: "#E0A458"
    error: "#E58A76"
    idle: "#7D776C"
    orbit: "#4A453D"
  light:
    canvas: "{colors.paper}"
    surface: "#F7F4EC"
    raised: "#FCFBF7"
    border: "#D3CBBB"
    on-surface: "{colors.ink}"
    muted: "#5C564B"
    primary: "#7A5A14"
    ok: "#2C7259"
    run: "#2F5F8F"
    review: "#96590F"
    error: "#AD3D2B"
    idle: "#8A8270"
    orbit: "#C8BFAE"
typography:
  page-title:
    fontFamily: Constantia
    fontSize: 22px
    fontWeight: 400
    lineHeight: 1.2
  page-title-cjk:
    fontFamily: Microsoft JhengHei
    fontSize: 22px
    fontWeight: 700
    lineHeight: 1.2
  section-label:
    fontFamily: Segoe UI
    fontSize: 12px
    fontWeight: 600
    lineHeight: 1.3
    letterSpacing: 0.15em
  headline-lg:
    fontFamily: Segoe UI
    fontSize: 28px
    fontWeight: 600
    lineHeight: 1.2
  headline-md:
    fontFamily: Segoe UI
    fontSize: 20px
    fontWeight: 600
    lineHeight: 1.25
  title:
    fontFamily: Segoe UI
    fontSize: 15px
    fontWeight: 600
    lineHeight: 1.3
  body-md:
    fontFamily: Segoe UI
    fontSize: 13px
    fontWeight: 400
    lineHeight: 1.45
  label-md:
    fontFamily: Segoe UI
    fontSize: 12px
    fontWeight: 400
    lineHeight: 1.3
rounded:
  none: 0px
  sm: 0px
  md: 2px
  lg: 2px
  full: 999px
spacing:
  xs: 4px
  sm: 8px
  md: 12px
  lg: 16px
  xl: 24px
  xxl: 32px
  row: 36px
  row-dense: 28px
  grid-columns: 8
  grid-gutter: 16px
  read-width: 720px
motion:
  state-change:
    duration: 120ms
    delay: 0ms
    timingFunction: ease-out
  standard:
    duration: 220ms
    delay: 0ms
    timingFunction: ease-out
  surface-enter:
    duration: 360ms
    delay: 0ms
    timingFunction: cubic-bezier(0.2, 0, 0, 1)
  slow:
    duration: 600ms
    delay: 0ms
    timingFunction: ease-in-out
  traversal-step:
    duration: 140ms
    delay: 0ms
    timingFunction: ease-out
  traversal-max:
    duration: 900ms
    delay: 0ms
    timingFunction: ease-out
  launch-min:
    duration: 3000ms
    delay: 0ms
    timingFunction: ease-out
  launch-max:
    duration: 5000ms
    delay: 0ms
    timingFunction: ease-out
components:
  button-primary:
    backgroundColor: "{colors.stamp-gold}"
    textColor: "{colors.ink}"
    rounded: "{rounded.md}"
    height: 28px
  button-secondary:
    backgroundColor: "{colors.dark.raised}"
    textColor: "{colors.dark.on-surface}"
    rounded: "{rounded.md}"
    height: 28px
  button-disabled:
    backgroundColor: transparent
    textColor: "{colors.dark.muted}"
    rounded: "{rounded.md}"
  tag:
    textColor: "{colors.dark.muted}"
    rounded: "{rounded.sm}"
    padding: 4px
  card:
    backgroundColor: "{colors.dark.surface}"
    rounded: "{rounded.lg}"
    padding: 16px
  divider-checker:
    size: 4px
    height: 12px
  progress-bar:
    backgroundColor: "{colors.dark.border}"
    textColor: "{colors.dark.on-surface}"
    height: 4px
    rounded: "{rounded.none}"
  nav-mark-active:
    backgroundColor: "{colors.stamp-gold}"
---

# Chronos — Vienna Secession

## Overview

Chronos is a calm instrument for watching long, expensive work. Its identity follows the Vienna
Secession print of the 1900s: a disciplined, architectural page set in ink on paper, framed by
square geometry and checkerboard borders, with gold used the way the Secession used it, as a
stamp on the one thing that matters. It continues Chronos's earlier gold-and-geometry ornament
(the hourglass emblem, studded frames) in a stricter form.

The personality is **exact, quiet and confident**. Nothing is soft or bubbly; nothing glows for
decoration. Structure carries the page, type carries the content, and gold marks the decision.

## Colors

Two inks and one gold. In dark mode the ground is ink `#121110` and the type is paper
`#F2EDE2`; in light mode they swap. Surfaces step up from the ground in small, warm increments
(no blue cast). The orbit and border tones are structure only.

**Stamp gold `#C99A2E`** is reserved for four roles: the primary action, the active navigation
mark, seals (the mesh core, the launch's stars, a lit traversal) and the selected step of a
segmented control or stage strip. A screen should show only a handful of gold marks; if gold
appears on a secondary button, a heading or a decorative line, it is wrong. In light mode gold
deepens to `#7A5A14` wherever it is used as type, so it stays readable on paper.

Status hues (ok, run, review, error, idle) are muted, slightly warm, and always paired with a
word or an icon, never colour alone. Every text/background pair meets WCAG AA in both themes
(tested in `theme::tests::text_meets_aa_on_every_background_in_both_themes`).

## Typography

The interface face is Segoe UI (chosen because it carries the glyphs Chronos needs on Windows);
page titles use Constantia for Latin and Microsoft JhengHei for CJK. No font file is bundled.

Section labels are the Secession signature: small capitals, semibold, in the type colour (not
gold), with **wide tracking**. gpui has no letter-spacing, so the tracking is a hair space
(U+200A) between neighbouring Latin letters and figures, and between neighbouring CJK glyphs
(`ornament::tracked_latin`). Assistive technology and tests read the untracked words.

Sizes are a short scale: 28 / 20 / 15 / 13 / 12 px (comfortable), 24 / 18 / 14 / 12 / 12 px
(dense). Use at most two weights on a screen: regular and semibold.

## Layout

Wide views (Wishes, Usage, Settings, Memory) sit on an **eight-column grid** across the page's
measure (window minus the nav rail and the page margins), with 16 px gutters
(`layout::grid::Eight`). Panels span whole columns: for example Memory's list takes three of
eight, its reading pane the rest, capped at the 720 px reading width.

Spacing uses a 4 px base: 4 / 8 / 12 / 16 / 24 / 32. Rows are 36 px (28 px dense). A region that
scrolls ends on a whole row, card or form (`layout::snap`): its bottom edge never cuts a line of
text or a button in half.

## Elevation & Depth

Depth comes from flat tonal steps (canvas, surface, raised) and hairline borders, not blur. The
studded double-hairline frame marks a primary card. Shadows exist only for floating layers
(menus, dialogs, tooltips).

## Shapes

**Right angles.** Controls, tags and buttons have 0-2 px corners; large panels at most 2 px.
Pills are kept only for count badges and status dots, which are glyphs rather than surfaces.
Progress bars, switch tracks and tab indicators are square. The checkerboard divider (two rows
of 4 px squares, offset by one cell, in a muted structural ink) replaces hairline and diamond
dividers.

## Motion & Micro-interaction

Motion explains state; it is never decoration. All durations and easings come from the motion
tokens (`src/desktop/motion/tokens.rs`); every interaction finishes inside its token, never
blocks input, and reaches a settled end state that captures and tests wait for. Under reduced
motion, or a frozen capture clock, everything lands at its end state at once. The full map from
the reference set to Chronos is in `docs/design/motion.md`.

Two signature sequences:

- **Graph traversal.** Opening (reading) a node, or a node being written (a unit starting work, a
  memory's graph revision changing), lights the path to it edge by edge in gold; each node lights
  when the light reaches it; a stage strip names the path and advances (Run mesh: Chronos ›
  module › unit; Memory: Read › Follow links › Ready); the list row stays highlighted in sync. At
  rest the path stays softly lit. One edge takes 140 ms, a whole path at most 900 ms.
- **Wish launch.** Once the module map is fixed, the wish's real modules register one by one
  with owner and kind tags, the counters tick (modules n/N, units n/N, workers), a segmented
  strip fills, and warm particles gather into a constellation per module before settling into
  the Run mesh's layout and handing over to the live Run view. 3-5 s; skippable with a click,
  the Skip button or Esc; never played under reduced motion.

## Voice & Content Strategy

Plain, short, calm. Say what is happening and what the person can do, in sentence case. Numbers
are shown with their unit and never invented: unknown usage reads as unknown, never 0. Every
string exists in English and Traditional Chinese (zh-TW).

## Components

- **Buttons**: Secondary by default (raised fill, type colour). Primary is the stamp: flat gold
  with ink type, used for the single main action of a view. Ghost for tertiary actions. Disabled
  is a muted outline, never a grey block. Danger uses the error hue.
- **Switches and toggles**: square track and knob; the knob stretches mid-travel.
- **Tabs and segmented controls**: square segments; the selected one carries a gold indicator
  that slides between items.
- **Tags**: square, hairline border, muted caption type.
- **Cards**: surface fill, 2 px corners, 16 px padding; a primary card wears the studded frame.
- **Dividers**: the checkerboard divider.
- **Progress**: square bars filled in the type colour; rings and flow strips for unit progress.

## Do's and Don'ts

- Do keep gold to the four stamp roles; count them on every screen.
- Do keep corners at 0-2 px; don't mix rounded and square surfaces in one view.
- Do track Latin section labels with hair spaces; don't use gold for headings.
- Do end every scrolling region on a whole item; use ellipsis plus a tooltip for long names,
  never hard clipping.
- Don't animate anything that does not explain a change of state; don't loop.
- Don't add a font file, a crate or a downloaded asset for the identity.
