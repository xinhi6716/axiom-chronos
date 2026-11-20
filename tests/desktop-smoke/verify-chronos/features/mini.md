# Mini window

Mini is the small always-available window: its body, a pin control, a way back to the full window and a way to open a wish. It must never open on the primary display.

## Sub-features

- `mini-body` shows `mini.body`.
- `mini-actions` are `action:mini.pin`, `action:mini.back`, `action:mini.open-wish`.

## How to get to it (user POV)

- Choose the Mini control in the full window, or start in Mini mode.
- Restart into it for a proof: `desk-drive navigate open mini`.

## Driving it with desk-drive

Preconditions: baseline from `README.md`. This is the feature where isolation matters most.

- **Open.** `desk-drive navigate open mini`, `perf wait-ready --timeout 30`, `health doctor`. Doctor's window-isolation line must be `ok`: every window of the process, including late ones, is off the primary display and the process does not hold the foreground.
- **Body.** `desk-drive inspect screenshot` shows the Mini body with real content.
- **Pin and back.** Click pin at the point read from the screenshot, screenshot again: the pinned state differs. Click back: the full window returns.
- **Placement.** `desk-drive inspect info` prints the placement (`secondary` or `offscreen`).

## Gotchas

- With only the primary display present, the instance is placed offscreen; a screenshot still works because the window is captured by handle, not from the screen.
- A violation reported by doctor fails the proof outright; it is the capture harness's isolation check working, so report it, do not retry until it passes.
