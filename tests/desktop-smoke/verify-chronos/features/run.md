# Run overview

The Run screen shows the current run: its overview panel, and the entry points to make a wish or open the wishes list.

## Sub-features

- `run-overview` shows `run.overview`.
- `run-states` has live, empty and error states.
- `run-make-wish` and `run-open-wishes` are the two actions (`action:run.make-wish`, `action:run.open-wishes`).

## How to get to it (user POV)

- It is the app's home screen; the navigation rail's first entry returns to it.
- Restart into it for a proof: `desk-drive navigate open run`.

## Driving it with desk-drive

Preconditions: baseline from `README.md`.

- **Reach and wait.** `desk-drive navigate open run`, `desk-drive perf wait-ready --timeout 30`.
- **Overview.** `desk-drive inspect screenshot` shows the overview with demo data and no opening splash.
- **Empty and error.** `desk-drive navigate open run --state empty` and `--state error`, each with `perf wait-ready` and a screenshot.
- **Open the wishes list.** Click the action at the point read from the screenshot (`desk-drive act click <x> <y>`), screenshot again: the wishes list replaces the overview.
- **Keyboard.** `desk-drive act key tab` then `desk-drive act key enter` activates the focused control; screenshot to see the result.

## Gotchas

- Demo data carries neutral placeholder names; a real project name in a screenshot is a defect to report.
- A click that lands on the title bar region does nothing; use client-area coordinates.
