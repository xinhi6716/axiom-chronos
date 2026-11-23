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
5. **Grey blocks.** Round 1 read these as disabled buttons. Round 2 found the cause: the kit
   paints a custom-variant button at a fifth of its colour (`mix_oklab(transparent, 0.2)`), so
   every button that did not use gold leaf came out as a muddy grey slab, enabled or not (Watch,
   Interjection, Back, Templates, Choose folder). Fixed in round 2 (below).
6. **Corner radius is small (4 px)** against the reference's rounded tiles. Fixed in round 2:
   PB-61 amends the 4 px pin.

## Fixes

| # | Fix | Where |
|---|-----|-------|
| 1 | Every toggle carries a switch: a track that turns gold when on and a knob that rests at the matching end. The button fill no longer changes with state, so the switch alone says on or off. | `components/controls/toggle.rs`, tokens `SWITCH_*` |
| 2 | The chosen tab uses the raised secondary fill and a gold indicator under it; gold fill is left to real calls to action. Applies to `Tabs` and `Segmented`. | `components/controls/tabs.rs`, token `TAB_INDICATOR_HEIGHT` |
| 3 | Changes move: progress flows, counters roll, the switch knob crosses, the tab indicator slides, a done item's check draws. All settle inside their motion tokens. | see `motion.md` |
| 4 | Each notification has a bell in its kind's colour that swings once as it arrives. | `components/controls/notification.rs`, token `NOTICE_MARK_SIZE` |

## Round 2: the settled look (core review of the round 1 PNGs)

Round 2 fixes what makes screens look broken at rest. Every fix is in a shared component, a token
or the one view that had the defect, and `tests/desktop-smoke/tests/layout_overlap.rs` keeps the
Run view from regressing (it fails on the round 1 head; see the scratch `red-gate.log`).

| # | Defect | Cause | Fix | Where |
|---|--------|-------|-----|-------|
| 7 | Run view centre: the graph card, the Astra/Argon badge, the zoom control and the caption overlapped | The columns were sized from the window width, not the Run view's own width (the nav rail is not part of it), so the graph column got less than its minimum; the overview cards above the graph took all the height; the label placer accepted overlap in a crowded panel | Columns are sized from the measured width of the columns area; the overview cards scroll above a graph that keeps `CONTENT_MIN_HEIGHT`; a graph label that has no free place steps aside instead of lying on a node or the controls (the caption always shows) | `run_view/columns.rs`, `run_view/details.rs`, `mesh/labels.rs` |
| 8 | Overview rows clipped on the left ("ompare reader models") | `ListItem` put its label and trailing text in a centred row with no shrink, so long rows overflowed both sides | The label takes the room and ends in an ellipsis; trailing text keeps at most `TRAILING_MAX_SHARE`; the row's tooltip carries the full title and detail | `components/controls/list_item.rs`, `wishes/detail/render.rs` |
| 9 | Stray "status not available" in the banner | The unavailable status took half the banner as a bare line | A compact muted note with an info icon at the banner's right edge | `run_view/status.rs`, `run_view/columns.rs` |
| 10 | Square corners | 4 px radius pin | Controls 6 px (`RADIUS`, `Radius::Md`); cards and tiles 10 px (`RADIUS_CARD`, `Radius::Lg`). The gold-studded frame rounds its hairlines and sets its studs on the corner arcs, smaller, without a halo | `theme.rs`, `components/tokens.rs`, `ornament.rs` |
| 11 | Grey blocks | See audit 5 | `Button` paints its token fill itself (the kit's state styles replay it); a selected button keeps its chosen fill; a disabled button is an outline with muted text; the default variant is `Secondary`, so gold is asked for (`Primary`, gold leaf) and never a default | `components/controls/button.rs`, `components/tokens.rs` |
| 12 | Settings: Extreme mode was a centred full-width bar | The toggle carried a second copy of the row's label | Label and help on the left, the switch alone on the right, as every preference row; `Toggle::switch_only` keeps the name as the accessible label | `doctor/extreme.rs`, `doctor.rs`, `components/controls/toggle.rs` |
| 13 | Usage: two "Search wishes" boxes read as duplicates; model names cut to "Son..." | Unlabelled pickers drawn as a centred caption; seven equal-share columns | Each picker has a label ("Wish", "Compare with") and reads as a field with a caret, the search box beside it; figure columns are fixed (`FIGURE_WIDTH`) and the name column takes the rest | `usage/wish_scope.rs`, `components/controls/select.rs`, `usage/tables.rs` |
| 14 | Memory list rows clipped on the left ("-lab · Read every…") | `ListRow` centred its cells the same way as `ListItem` | The label keeps `ROW_LABEL_SHARE` and ends in an ellipsis, the first cell takes the rest, later cells keep their width | `components/controls/list_row.rs` |
| 15 | Session page: a full-width grey "Back" bar | Default button stretched by its column | A ghost back link with a chevron | `detail/sessions.rs` |

Rows below the fold of a scrolling list (the checklist, the Overview's approval form) are scroll
content, not clipping: they scroll into view. The gate checks sideways clipping, which no column
allows, and overlap between the graph's layers and between the overview cards and the graph.

Accessibility is unchanged: toggles and tabs are still the same focusable buttons with the same
labels, `toggled` state, keyboard paths and focus rings; the switch and indicator are drawn in
addition. Colours come from the theme tokens in both themes.

## Round 3: Vienna Secession (identity in `DESIGN.md`)

| # | Fix | Where |
|---|-----|-------|
| 16 | Ink `#121110` ground and paper `#F2EDE2` type in dark mode, swapped in light mode; stamp gold `#C99A2E`; warm neutral surfaces. | `theme.rs` (`INK`, `PAPER`, `STAMP_GOLD`, `DARK`, `LIGHT`) |
| 17 | Right angles: controls 2 px, tags 0 px, panels 2 px; switches, tab indicators and progress bars square. Supersedes round 2's 6/10 px. | `theme::RADIUS*`, `components::radius`, controls |
| 18 | The primary button is the stamp: flat gold, ink type, in both themes. | `Tokens::gold_leaf` |
| 19 | Checkerboard divider (two rows of 4 px squares) replaces the hairline-and-diamond divider everywhere `ornament::divider` is used. | `ornament::checker_geometry` |
| 20 | Section headings: semibold, type colour (not gold), Latin tracked with hair spaces. | `components::heading`, `ornament::tracked_latin` |
| 21 | Eight-column grid for the wide views; Memory's list spans three of eight columns. | `layout::grid::Eight`, `memory::logic::list_width` |
| 22 | Regions end on a whole row, card or form: the Run checklist, the Run overview cards ("Working now") and the Overview form (Reason, Approve/Reject) are never cut by the bottom bar. Form fields share one row with their buttons. | `layout::snap`, `todo/render.rs`, `run_view/details.rs`, `wishes/detail/render.rs`, `detail/approvals.rs` |
| 23 | Critique pass (Impeccable / Hallmark over after3): gold kept to the stamp roles. Header "Make a wish" (Run, Wishes, Usage), Auto-evolve and Re-check are Secondary; the rail's "New wish" is the one primary. The nav's gold glow is gone (the underline marks the active item); the window title and quota labels use the type and muted colours. | `run_view/details.rs`, `wishes/render.rs`, `usage.rs`, `evolve.rs`, `doctor.rs`, `shell.rs`, `quota.rs` |
