use super::{catalog, parse, Intake, Playbook};
use crate::base::Res;

fn normalized(text: &str) -> String {
    text.to_lowercase().replace('’', "'")
}

fn phrases(text: &str, choices: &[&str]) -> bool {
    choices.iter().any(|phrase| {
        text.match_indices(phrase).any(|(at, _)| {
            !text[..at]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
                && !text[at + phrase.len()..]
                    .chars()
                    .next()
                    .is_some_and(char::is_alphanumeric)
        })
    })
}

pub(super) fn intake(wish: &str) -> Intake {
    let mut result = Intake {
        done: None,
        proof: None,
        known: vec![],
        constraints: vec![],
        unattended: false,
    };
    for (key, value) in wish.lines().filter_map(|l| l.trim().split_once(':')) {
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim().to_ascii_lowercase().as_str() {
            "done" => append(&mut result.done, value),
            "proof" => append(&mut result.proof, value),
            "known" => result.known.push(value.into()),
            "constraints" | "constraint" => result.constraints.push(value.into()),
            "unattended" => {
                result.unattended |=
                    matches!(normalized(value).as_str(), "true" | "yes" | "requested")
            }
            _ => {}
        }
    }
    result.unattended |= phrases(
        &normalized(wish),
        &[
            "stepping away",
            "going to bed",
            "keep going",
            "run unattended",
            "while i'm away",
        ],
    );
    result
}

fn append(field: &mut Option<String>, value: &str) {
    if let Some(existing) = field {
        existing.push('\n');
        existing.push_str(value);
    } else {
        *field = Some(value.into());
    }
}

pub fn design_checkpoint(wish: &str) -> bool {
    let text = normalized(wish);
    phrases(
        &text,
        &[
            "/architect with checkpoint",
            "stop and show me before implementing",
            "show me the design before implementing",
        ],
    ) || text.lines().any(|l| {
        l.split_once(':').is_some_and(|(key, v)| {
            matches!(
                key.trim(),
                "design_checkpoint" | "design checkpoint" | "checkpoint"
            ) && matches!(v.trim(), "requested" | "yes" | "true" | "design")
        })
    })
}

fn no_changes(text: &str) -> bool {
    text.lines()
        .flat_map(|line| {
            let value = match line.split_once(':') {
                Some((key, value)) if matches!(key.trim(), "constraints" | "constraint") => value,
                _ => line,
            };
            value.split([';', ',', '.', '!', '?'])
        })
        .flat_map(|clause| clause.split(" but "))
        .flat_map(|clause| clause.split(" and "))
        .any(|clause| {
            let clause = clause.trim();
            let clause = clause.strip_prefix("please ").unwrap_or(clause);
            let no_code = [
                "no code changes",
                "no code change",
                "don't change code",
                "don't change any code",
                "do not change code",
                "do not change any code",
            ];
            no_code.iter().any(|directive| {
                clause
                    .strip_prefix(directive)
                    .is_some_and(|rest| !rest.starts_with(char::is_alphanumeric))
            }) || ["read-only", "diagnosis only"].iter().any(|directive| {
                clause.strip_prefix(directive).is_some_and(|rest| {
                    let rest = rest.trim_start();
                    rest.is_empty()
                        || rest.starts_with(':')
                        || matches!(
                            rest.split_whitespace().next(),
                            Some(
                                "investigation"
                                    | "review"
                                    | "analysis"
                                    | "access"
                                    | "mode"
                                    | "please"
                            )
                        )
                })
            })
        })
}

pub(super) fn parity(wish: &str) -> bool {
    phrases(
        &normalized(wish),
        &[
            "zero behavior change",
            "zero behaviour change",
            "no behavior change",
            "no behaviour change",
        ],
    )
}

pub(super) fn repro(wish: &str) -> bool {
    phrases(&normalized(wish), &["repro first", "reproduce first"])
}

pub(super) fn motivation(wish: &str) -> bool {
    let text = normalized(wish);
    text.trim_start().starts_with("why ")
        || phrases(&text, &["what for", "who decided", "why was", "why does"])
}

pub fn effective_mode(p: Playbook, mode: &str, wish: &str) -> Res<&'static str> {
    let default = catalog::entry(p)?.mode;
    Ok(
        if default == "answer"
            || mode.eq_ignore_ascii_case("answer")
            || no_changes(&normalized(wish))
        {
            "answer"
        } else if default == "review" || mode.eq_ignore_ascii_case("review") {
            "review"
        } else {
            "change"
        },
    )
}

pub(super) fn classify(wish: &str, mode: &str) -> Option<Playbook> {
    use Playbook::*;
    let p = normalized(wish);
    let text = p.trim();
    if text.is_empty() {
        return None;
    }
    let explicit = text
        .lines()
        .find_map(|l| l.strip_prefix("playbook:").and_then(|id| parse(id.trim())))
        .or_else(|| parse(text.trim_start_matches('/')));
    let hints: &[(Playbook, &[&str])] = &[
        (
            RuntimeForensics,
            &[
                "runtime-forensics",
                "runtime forensics",
                "capture a live profile",
                "live diagnosis",
            ],
        ),
        (
            TraceForensics,
            &[
                "trace-forensics",
                "trace forensics",
                "analyze this trace",
                "analyze the capture",
                "analyze a heap snapshot",
            ],
        ),
        (PauseSafely, &["pause safely", "pause the run"]),
        (
            SessionPickup,
            &[
                "session pickup",
                "resume the prior session",
                "pick up where",
            ],
        ),
        (
            WorktreeCleanup,
            &["worktree cleanup", "clean up worktrees", "prune worktrees"],
        ),
        (AutopilotFull, &["autopilot full", "autopilot-full"]),
        (AutopilotStack, &["autopilot stack", "autopilot-stack"]),
        (
            Orchestrate,
            &["orchestrate", "standing program", "standing project"],
        ),
        (
            MultiPhasePlan,
            &["multi-phase plan", "multi-pr plan", "plan a series of prs"],
        ),
        (AutonomousRun, &["autonomous run", "autonomous-run"]),
        (OpeningAPr, &["open a pr", "open a pull request"]),
        (
            Shipping,
            &[
                "ship the pr",
                "ship the verified",
                "merge this pr",
                "land the stack",
            ],
        ),
        (Babysit, &["babysit", "drive to merge-ready"]),
        (
            Eval,
            &["eval a variant", "evaluate a variant", "run an eval"],
        ),
        (Hillclimb, &["hillclimb", "hill climb"]),
        (
            VisualParity,
            &[
                "visual parity",
                "visual-parity",
                "pixel parity",
                "pixel-perfect migration",
            ],
        ),
        (Prototype, &["prototype", "proof of concept"]),
        (
            AuthoringASkill,
            &[
                "author a skill",
                "create a skill",
                "write a skill",
                "update skill.md",
            ],
        ),
        (
            PerfIssue,
            &[
                "perf issue",
                "performance regression",
                "speed up",
                "reduce latency",
                "slow startup",
            ],
        ),
        (
            Refactoring,
            &["refactor", "refactoring", "structural cleanup"],
        ),
        (
            BugFix,
            &[
                "bug fix",
                "fix bug",
                "bug-fix",
                "fix the bug",
                "fix",
                "off by one",
            ],
        ),
        (
            Feature,
            &[
                "new feature",
                "implement",
                "add support",
                "add a",
                "build a",
            ],
        ),
    ];
    let hinted = hints
        .iter()
        .find_map(|(p, words)| phrases(text, words).then_some(*p));
    if let Some(p @ (RuntimeForensics | TraceForensics)) = explicit.or(hinted) {
        return Some(p);
    }
    if mode.eq_ignore_ascii_case("answer")
        || no_changes(text)
        || motivation(text)
        || [
            "how ",
            "what ",
            "where ",
            "are we sure",
            "explain ",
            "investigate ",
        ]
        .iter()
        .any(|start| text.starts_with(start))
    {
        return Some(Investigation);
    }
    if let Some(p) = explicit {
        return Some(p);
    }
    if phrases(
        text,
        &[
            "cross-cutting refactor",
            "cross-module refactor",
            "refactor across",
            "bespoke workflow",
        ],
    ) || (hinted == Some(Refactoring)
        && phrases(
            text,
            &["multiple modules", "several modules", "two modules"],
        ))
    {
        return Some(FigureItOut);
    }
    if hinted == Some(Refactoring) && phrases(text, &["redesign", "new behavior", "new behaviour"])
    {
        return Some(Feature);
    }
    Some(hinted.unwrap_or(FigureItOut))
}
