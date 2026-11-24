# Motion

Chronos moves only to explain a change of state. Each movement is short, lands on a fixed end
state, and stops asking for frames the moment it lands. All of it is built on one foundation,
`src/desktop/motion`, and every number lives in a token file.

## Tokens

Durations (`motion::Dur`, the budget each motion must finish inside):

| Token    | Time   |
|----------|--------|
| Instant  | 0 ms   |
| Quick    | 120 ms |
| Standard | 220 ms |
| Gentle   | 360 ms |
| Slow     | 600 ms |

Paces (`motion::Pace`, the time a named motion actually runs). The micro-interactions are the
last seven; each runs at or under its token, which `motion::moments::tests::
every_moment_finishes_inside_its_token` checks.

| Pace    | Runs    | Token    | Curve         | Used for                                   |
|---------|---------|----------|---------------|--------------------------------------------|
| Close   | 120 ms  | Quick    | ease-in       | dialogs, overlays and toasts leaving       |
| Glow    | 160 ms  | Quick    | ease-out      | hover and selection glows                  |
| Row     | 220 ms  | Standard | ease-out      | a row arriving in a list                   |
| Screen  | 240 ms  | Standard | smooth        | a screen switch                            |
| Change  | 260 ms  | Standard | ease-out      | a value or state colour changing           |
| Open    | 300 ms  | Gentle   | soft spring   | dialogs and the palette opening            |
| Launch  | 2400 ms | Slow     | ritual        | the launch, once                           |
| Toggle  | 220 ms  | Standard | soft spring   | a toggle's knob crossing                   |
| Slide   | 220 ms  | Standard | soft spring   | a tab or segment indicator sliding         |
| Tick    | 220 ms  | Standard | ease-out      | a checklist mark drawing                   |
| Count   | 300 ms  | Gentle   | ease-out      | a counter rolling                          |
| Flight  | 300 ms  | Gentle   | ease-in / out | a send arrow leaving and returning         |
| Swing   | 300 ms  | Gentle   | damped sine   | an arriving notice's mark                  |
| Flow    | 300 ms  | Gentle   | ease-out      | a progress bar or ring advancing           |

Springs (`motion::Spring`) for hover and press: SNAPPY (press), GENTLE (hover), SOFT.
The soft spring curve passes its rest by about two percent and never bounces.

Shape tokens in `motion/tokens.rs`: `KNOB_STRETCH` 0.45, `FLIGHT_RISE` 14 px, `FLIGHT_RUN` 4 px,
`FLIGHT_LEAVE` 0.55, `SWING_DEGREES` 14, `SWING_TURNS` 2, `TICK_SHORT_LEG` 0.38,
`DIGIT_DROP` 0.6. Component sizes (track, knob, indicator, tick) are in `components/tokens.rs`.

## Rules

1. **Reduce motion snaps.** Under reduce motion every moment shows its end state on the frame
   the state changes, and asks for no frames. `motion::lands_at_once` is the single switch.
2. **A frozen demo clock also snaps.** Demo scenes freeze the clock for captures; a motion that
   started on a frozen clock could never finish, so state changes land at once there too.
   Captures therefore always see settled end states.
3. **First sight is at rest.** A control shown for the first time is drawn in its current state
   with no motion: an item already done shows its tick, a counter shows its figure, a tab
   indicator takes its first place directly. Only a change animates.
4. **Interruptible.** A new target retargets from where the motion is (`Tween::set` keeps
   position and velocity; `Count` rolls on from the figure on show). Nothing waits for an
   animation to finish, and no input is blocked.
5. **Settled means idle.** Each moment implements `Settling`; components read it through a
   `Driver`, which asks for the next frame only while something moves.
6. **The exact figure.** Counters keep their target as an exact number and only tween a 0..1
   roll, so a settled counter always reads the true figure. Unknown usage is never rolled from
   or to 0; it is shown as unknown.

## The reference set, mapped to Chronos

| Reference moment            | Chronos place                                   | Built as                     |
|-----------------------------|-------------------------------------------------|------------------------------|
| Stretch Toggle, Rubber Switch | every `Toggle` (settings, composer, interjection) | `Knob` in `Toggle`         |
| Gooey Tab Bar               | every `Tabs` and `Segmented` (usage scope, unit tabs) | `Slide` indicator in `Tabs` |
| Flow Progress, Download Ring | every `Progress` bar and ring (run summary)    | `Tween` on `Pace::Flow`      |
| Odometer                    | usage and cost counters                         | `Count` + `wheels` in `Odometer` |
| Checklist                   | checklist done marks (focus checklist, run list) | `Tick` + `wipe` in `CheckMark`: a ring whose check wipes in, then the done icon |
| Paper Plane                 | send buttons (message to running work, Start)   | `Beat` + `FlightPose` in `Button::launches` |
| Bell Toggle                 | every in-app notification                       | `Beat` + `swing` in `Notification` |
| Depth Stack                 | rows arriving in lists                          | existing `Pace::Row` presence |

Not adopted, with the reason:

- **Swipe or hold to confirm** for destructive actions. It would change how a destructive action
  is confirmed (a flow and a keyboard path), which this polish keeps. Destructive actions keep
  their confirmation dialogs.
- **Jelly Pad, Merge Drops, Card Fan, Orbit Dial, Pebble Rating, Wave Dots.** No state in
  Chronos they would explain; decoration alone is against the first rule.

## Round 3: traversal and the wish launch

| Moment | Where | Tokens | Settled end state | Reduced motion |
|---|---|---|---|---|
| Graph traversal (read) | Run mesh: selecting a module or unit lights core › module › unit edge by edge; the node lights when reached; a strip (`mesh-trail`) names the path. Memory: opening a memory lights the edges to its neighbours in order; the strip (`memory-graph-stages`) reads Read › Follow links › Ready; the open list row carries a gold mark. | `TRAIL_STEP` 140 ms per edge, `TRAIL_MAX` 900 ms per path, `TRAIL_REST` 0.55 | path at rest, softly lit; every node on it lit | drawn at rest at once (also on a frozen capture clock) |
| Graph traversal (write) | Run mesh: a unit that starts work lights its path once, then fades with `Pace::Glow`. Memory: a new graph revision of the open memory restarts its traversal. | same | as above (Run: fades out) | at rest at once |
| Wish launch | Run view, once the module map is fixed (a watched wish goes from no modules to some), or on demand from the Play button beside "Open Wishes". Modules register one by one with owner (plan goals) and kind (unit count) tags; counters tick modules n/N, units n/N, workers; a segmented strip fills; warm particles gather into one star per module, then settle into the mesh's module column and fade into the live Run view. | `ASSEMBLY_MIN` 3 s, `ASSEMBLY_MAX` 5 s, `ASSEMBLY_STEP` 260 ms per module, `ASSEMBLY_REGISTER` 0.62, `ASSEMBLY_HANDOVER` 0.16 | the Run view itself | never plays; Skip, a click or Esc ends it at once |

Implementation: `motion::Trail` (src/desktop/motion/trail.rs), `mesh/traverse.rs`, `memory/graph.rs`,
`run_view/assembly.rs`. Each is tested for its settled end state, the reduced-motion snap and its token budget.

## Round 5: when the launch and a write are drawn

- The launch plays where it can be seen. A focus mode (graph or checklist) draws no launch, so it stays owed
  until the whole window is back. Esc ends it from anywhere in the window: the shell intercepts the key before
  any element sees it, so focus on the left nav or on an element the launch hides does not swallow it.
- While the veil covers the Run view (until `ASSEMBLY_HANDOVER`), the Run panes are not drawn under it; the
  mesh keeps the card positions of its last draw, so the stars still land on its cards. When the mesh has
  not drawn this wish yet (work began while another screen was shown), or the Run layout still moves, the
  launch lays the panes out without painting them until two passes in a row measure the same column width,
  overview height, overview clip and cards (the layout gate's settle rule; a few frames, at most six in the smoke test). Until then
  the stars show no landings, and they gather on their ring, which needs none; once settled, no landing
  moves before or at the hand-over. Settled covered frames do not build the panes at all. Landings are
  measured from the panes' corner, not the window's, so the screen's slide-in does not move them. The roster
  (counters, strip, module list) fades as the constellation settles, so the hand-over draws only the veil and
  the field over the returning Run view.
- A write that still shows (its traversal and its glow's fade) holds the mesh's stage strip over a selected
  node's read path; the strip goes back to the read path once the write has shown.
- Every frame that draws the launch or a write is named in the perf log (`motion::Drawn`, the frame record's
  `motions`), and the real-app motion scenario samples exactly those frames, first to last.
