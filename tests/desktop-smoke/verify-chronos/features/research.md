# Research

The Research page shows the research workspace: map, sources, evidence, dataset and exports, each a tab with its own panel.

## Sub-features

- `research-page` shows `research.page` with one empty-state text and one way to open a folder.
- `research-map` (`research.map.panel`), `research-sources` (`research.sources.panel`, previous, next, sample), `research-evidence` (`research.evidence.panel`, layer and entity selection), `research-dataset` (`research.dataset.panel`, correct) and `research-exports` (`research.exports.panel`: csv, bundle, snapshot).

## How to get to it (user POV)

- Choose Research in the navigation rail, then a tab.
- Restart into a tab for a proof: `desk-drive navigate open research.sources`.

## Driving it with desk-drive

Preconditions: baseline from `README.md`; demo research state.

- **Page.** `desk-drive navigate open research`, `perf wait-ready`, screenshot: the page shows the empty state once and the navigation highlights Research.
- **Each tab.** `desk-drive navigate open research.map` (then `.sources`, `.evidence`, `.dataset`, `.exports`), each followed by `perf wait-ready` and a screenshot. Every tab shows real content, not a splash.
- **Sources paging.** On `research.sources` click the next action at the point read from the screenshot, screenshot again: a different source is shown; click previous to return.
- **Exports.** On `research.exports` click csv; check the side effect in the throwaway home (`<session>/home`) with a read-only listing before cleanup.

## Gotchas

- Tabs are separate targets; moving between them restarts the instance, so state set by clicking does not carry over.
- Exports write into the throwaway AXIOM_HOME only; never point the instance at a real research folder.
