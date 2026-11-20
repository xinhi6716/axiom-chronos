# Usage summary

The Usage screen shows what the councils have spent, with its pool strip and a way to turn usage into a wish. Unknown usage is shown as unknown, never as zero.

## Sub-features

- `usage-summary` shows the usage summary panel (`usage.summary`) with real content after the opening animation.
- `usage-states` has live, empty and error states.
- `usage-make-wish` offers the make-a-wish action (`action:usage.make-wish`).

## How to get to it (user POV)

- Open the app and choose Usage in the navigation rail.
- Restart into it for a proof: `desk-drive navigate open usage`.

## Driving it with desk-drive

Preconditions: baseline from `README.md`; the instance is healthy.

- **Reach the view.** `desk-drive navigate open usage`, then `desk-drive perf wait-ready --timeout 30`. `perf record` reports `content_ready: yes`.
- **Live state.** `desk-drive inspect screenshot`. The image shows the usage summary, not the opening splash (a splash-only image is refused).
- **Empty and error states.** `desk-drive navigate open usage --state empty` and `--state error`, each followed by `perf wait-ready` and a screenshot. The empty state is a complete empty view, the error state names the failure.
- **Make a wish.** Read the action's point from the screenshot, `desk-drive act click <x> <y>`, then screenshot again. The wish composer opens.
- **Evidence.** `desk-drive logs tail` shows no `unregistered target`; `desk-drive health doctor` passes; `health cleanup` keeps the screenshots.

## Gotchas

- `--state` applies to targets with several states only (run, wishes, memory, usage); other targets reject it at launch.
- The first frame is the opening animation (about 2.4 s). `content_ready` is emitted after the animation plus a settle margin, so wait for it rather than sleeping.
