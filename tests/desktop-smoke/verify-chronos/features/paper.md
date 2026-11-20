# Paper

The Paper page walks a paper writing job through its steps: form, shortlist, estimate, progress, changelog, preview and readiness. All eight targets prepare on plain demo state with a deterministic paper fixture, so they capture without a live model.

## Sub-features

- `paper-page` (`paper.page`, back, start, cancel).
- `paper-form` (`paper.form.panel`), `paper-shortlist` (`paper.shortlist.list`, choose), `paper-estimate` (`paper.estimate.summary`, request, acknowledge), `paper-progress` (`paper.progress.passes`), `paper-changelog` (`paper.changelog.log`), `paper-preview` (`paper.preview.document`, previous, next, open-pdf), `paper-readiness` (`paper.readiness.status`).

## How to get to it (user POV)

- Choose Paper in the navigation rail, then follow the steps.
- Restart into a step for a proof: `desk-drive navigate open paper.estimate`.

## Driving it with desk-drive

Preconditions: baseline from `README.md`.

- **Every step opens.** For each of `paper`, `paper.form`, `paper.shortlist`, `paper.estimate`, `paper.progress`, `paper.changelog`, `paper.preview`, `paper.readiness`: `desk-drive navigate open <id>`, `perf wait-ready --timeout 30`, `inspect screenshot`. `logs tail` shows no `unregistered target`.
- **Estimate.** On `paper.estimate` click request at the point read from the screenshot, screenshot again: the estimate summary shows its figures.
- **Preview paging.** On `paper.preview` click next then previous; screenshots differ between pages.

## Gotchas

- The step fixture is deterministic demo data; do not expect a real PDF to open from `paper.preview.open-pdf`.
- If a step fails to open, `unregistered target` appears on stderr and the app exits: the failure is the finding, not a precondition to work around.
