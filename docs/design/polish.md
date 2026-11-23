# Visual polish (3.0 desk-polish)

Polish, not a redesign: layouts, flows, copy and data stay as they were. Each fix below lives in a
shared component or a token, so it applies to every view that uses it. Motion is specified in
`motion.md`.

## Audit (real pixels, 1100x700, en dark unless noted)

Captured from the release app through the isolation harness
(`tests/desktop-smoke/tests/polish_audit.rs`, ignored; output folder from `DESK_POLISH_OUT`).

1. **Toggles hid their state.** A `Toggle` was a button whose fill changed between secondary and
   gold. In Settings, "Extreme mode" was a full-width bar with no visible on or off; in the new
   wish dialog "Off" looked like a label. A reader could not tell the setting at a glance.
2. **Selection looked different in every tab bar.** `Tabs` filled the chosen tab with the gold
   primary fill, the same fill as the main call to action ("Make a wish"), so a tab competed with
   the real primary button; in Usage the chosen scope read as disabled.
3. **State changes jumped.** Progress bars, counters, toggles, tab choice and checklist marks
   changed in one frame, so a live update was easy to miss.
4. **Notices had no mark.** An in-app notification was a line of coloured text with nothing to
   catch the eye when it arrived.
5. **Disabled buttons are heavy grey blocks** (new wish dialog: Choose folder, Templates,
   Optimize, Cancel, Start). Not changed here: the disabled fill comes from gpui-kit's disabled
   style for custom variants, outside the token layer; recorded as a follow-up.
6. **Corner radius is small (4 px)** against the reference's rounded tiles. Not changed: the
   4 px radius is a theme contract (`theme::RADIUS`, pinned by `theme/accept.rs`).

## Fixes

| # | Fix | Where |
|---|-----|-------|
| 1 | Every toggle carries a switch: a track that turns gold when on and a knob that rests at the matching end. The button fill no longer changes with state, so the switch alone says on or off. | `components/controls/toggle.rs`, tokens `SWITCH_*` |
| 2 | The chosen tab uses the raised secondary fill and a gold indicator under it; gold fill is left to real calls to action. Applies to `Tabs` and `Segmented`. | `components/controls/tabs.rs`, token `TAB_INDICATOR_HEIGHT` |
| 3 | Changes move: progress flows, counters roll, the switch knob crosses, the tab indicator slides, a done item's check draws. All settle inside their motion tokens. | see `motion.md` |
| 4 | Each notification has a bell in its kind's colour that swings once as it arrives. | `components/controls/notification.rs`, token `NOTICE_MARK_SIZE` |

Accessibility is unchanged: toggles and tabs are still the same focusable buttons with the same
labels, `toggled` state, keyboard paths and focus rings; the switch and indicator are drawn in
addition. Colours come from the theme tokens in both themes.
