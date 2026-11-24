# Axiom Chronos 3.0.0 release readiness

## Planned (3.1)

| Row | Owner | Release | Ruling |
| --- | --- | --- | --- |
| AU-01 | modes-live | 3.1 | PB-51 |
| AU-02 | modes-live | 3.1 | PB-51 |
| AU-04 | modes-live | 3.1 | PB-51 |
| AU-07 | modes-live | 3.1 | PB-51 |
| GD-26 | race-dispatch | 3.1 | PB-51 |
| GD-53 | formal-template | 3.1 | PB-51 |
| GD-55 | worktrees-fu | 3.1 | PB-51 |
| GD-56 | worktrees-fu | 3.1 | PB-51 |
| GD-74 | evolve-loop | 3.1 | PB-51 |
| GD-75 | evolve-loop | 3.1 | PB-51 |
| GD-76 | evolve-loop | 3.1 | PB-51 |
| GD-79 | evolve-loop | 3.1 | PB-51 |
| PL-032 | evolve-loop | 3.1 | PB-51 |
| PL-033 | evolve-loop | 3.1 | PB-51 |
| PL-034 | ab-run | 3.1 | PB-51 |
| PL-037 | worktrees-fu | 3.1 | PB-51 |
| PL-062 | worktrees-fu | 3.1 | PB-51 |
| PL-069 | worktrees-fu | 3.1 | PB-51 |
| PL-139 | evolve-loop | 3.1 | PB-51 |
| PL-154 | worktrees-fu | 3.1 | PB-51 |
| PL-159 | worktrees-fu | 3.1 | PB-51 |
| PL-164 | worktrees-fu | 3.1 | PB-51 |
| PM-19 | evolve-loop | 3.1 | PB-51 |
| PO-09 | evolve-loop | 3.1 | PB-51 |
| PO-102 | evolve-loop | 3.1 | PB-51 |
| PO-103 | evolve-loop | 3.1 | PB-51 |
| PO-111 | ab-run | 3.1 | PB-51 |
| PO-12 | ab-run | 3.1 | PB-51 |
| PO-139 | evolve-loop | 3.1 | PB-51 |
| PO-146 | evolve-loop | 3.1 | PB-51 |
| PO-46 | evolve-loop | 3.1 | PB-51 |
| PO-47 | evolve-loop | 3.1 | PB-51 |
| PO-55 | workspace-split | 3.1 | PB-51 |
| PO-59 | comment-purge | 3.1 | PB-51 |
| PO-80 | why-sources | 3.1 | PB-51 |
| PR-24 | worktrees-fu | 3.1 | PB-51 |
| SK-09 | race-dispatch | 3.1 | PB-51 |
| SK-25 | evolve-loop | 3.1 | PB-51 |
| SK-40 | evolve-loop | 3.1 | PB-51 |
| SK-46 | formal-template | 3.1 | PB-51 |
| SK-51 | evolve-loop | 3.1 | PB-51 |
| SK-56 | why-sources | 3.1 | PB-51 |

### Bridge follow-up

| Follow-up | Owner | Release | Ruling |
| --- | --- | --- | --- |
| Bridge judge factory (AM-176) | ro-sandbox | 3.1 | PB-51 |

## Known gaps

- The dual-core co-core countersign outside `council rule`, the adjudicator and finding verifier started from the Bridge orch/goal tools, and the arena judges run under Codex's own read-only sandbox rather than the Axiom AppContainer with declared-input staging. Confining them through one Bridge judge factory is planned for 3.1.

## Potato adoption

The [Potato map](../engine/pstack-map/potato.toml) records each disposition and its named checks. The release gate requires Windows evidence tied to the final commit.

## Fail-first evidence

The release record will cite the named RED assertions and final Windows runs.

## Pstack adoption

The engine map records adopted mechanisms, declared differences and their named checks.
