use super::*;

#[test]
fn review_rank_rejection_is_not_a_wait_cycle() {
    use lock_order::{LockOrder, Variant};
    let run = check(&LockOrder { variant: Variant::ReversedAcquire });
    assert!(run.holds("NoWaitCycle"), "the rank guard prevents an inverted request from waiting");
    assert_eq!(run.actions("IncreasingRank"), ["TakeEvents", "LockOrderError"]);
}

#[test]
fn review_unguarded_requests_enter_a_real_wait_cycle() {
    use lock_order::{LockOrder, Variant};
    let run = check(&LockOrder { variant: Variant::ReversedWithoutRankGuard });
    assert_eq!(
        run.actions("NoWaitCycle"),
        ["TakeEvents", "TakeStore", "Wait", "Wait"],
        "a wait cycle must witness both callers blocked on each other's locks",
    );
}

#[test]
fn review_chart_rejects_model_actions_even_with_brackets() {
    let mut view = lock_order::view();
    let words = view.step.take().unwrap();
    view.step = Some(Box::new(move |action, before, after| {
        if action == "TakeStore" {
            Some("TakeStore [when free]".into())
        } else {
            words(action, before, after)
        }
    }));
    let problems = labels_of(&lock_order::LockOrder { variant: lock_order::Variant::ReversedAcquire }, &view, lock_order::IDENTIFIERS);
    assert!(problems.iter().any(|p| p.contains("model identifier TakeStore")), "chart labels must reject every raw model action, even with a condition: {problems:?}");
}

#[test]
fn review_sync_uses_the_parent_that_introduced_the_ledger() {
    let (repo, record) = fixture_with_model();
    repo.write("src/lease.rs", "pub fn claim() { /* change */ }\n");
    let advance = repo.commit("covered change");
    let old = record.sync_commit;
    repo.write("tests/formal/sync.toml", &format!(
        "[[model]]\nname = \"Lease\"\ncovered = [\"src/lease.rs\"]\nsync_commit = \"{advance}\"\nprevious_sync = \"{old}\"\noutcomes = [\"in_sync\"]\ncommits_read = [\"{advance}\"]\n[model.as_is]\nFenced = \"holds\"\n[model.rerun]\nFenced = \"holds\"\n[model.broken_rerun]\nFenced = \"breaks\"\n"
    ));
    repo.commit("publish advanced ledger");
    repo.git(&["switch", "-c", "official", &old]);
    repo.write("src/other.rs", "pub fn other() { /* official change */ }\n");
    repo.commit("official change without ledger");
    repo.git(&["merge", "--no-ff", "--no-edit", "main"]);
    assert!(repo.git(&["ls-tree", "HEAD^1", "--", "tests/formal/sync.toml"]).is_empty());
    let ledger = std::fs::read_to_string(repo.join("tests/formal/sync.toml")).expect("merged ledger");
    let mut record = sync::parse(&ledger).expect("valid merged ledger").pop().expect("merged record");
    assert_eq!(sync::validate(repo.path(), &record, &["Fenced"]), Ok(()), "a second-parent import must retain the original sync advance and its evidence");
    record.previous_sync = None;
    record.rerun.clear();
    assert_eq!(refusal_code(&repo, &record), "sync_move_without_rerun", "a second-parent import cannot hide a missing rerun");
}

#[test]
fn fix_final_order_uses_an_external_oracle() {
    assert_eq!(
        lock_order::D1_ORDER,
        ["store", "events", "runs", "routing", "claims"],
        "D1 final ranks claims last"
    );
}

#[test]
fn timeout_respects_outer_and_per_lock_deadlines_and_unwinds() {
    use lock_order::{State::Locks, Wait::Until};
    let out = check(&lock_order::LockOrder {
        variant: lock_order::Variant::Correct,
    });
    let mut observed = std::collections::BTreeSet::new();
    let mut nested_timeout = false;
    for e in out.steps {
        let (Locks(a), Locks(b)) = (&out.states[e.from], &out.states[e.to]) else {
            continue;
        };
        for i in 0..2 {
            let (before, after) = (a.calls[i], b.calls[i]);
            if let (None, Some(Until(n))) = (before.wait, after.wait) {
                let peer_held = a.calls[1 - i].held;
                let lock = if i == 0 {
                    before.pc
                } else if a.peer_lock == 4 {
                    before.pc
                } else {
                    a.peer_lock as usize
                };
                assert_ne!(peer_held & (1 << lock), 0, "only another owner causes contention");
                assert_eq!(
                    n,
                    before.outer.min([30, 10, 5, 5, 1][lock]),
                    "propagate min(outer, per-lock cap)"
                );
                if lock == 1 {
                    observed.insert(n);
                }
            }
            if after.timeout && !before.timeout {
                assert_eq!(
                    (after.held, after.wait),
                    (0, None),
                    "no guard or waiter survives timeout"
                );
                nested_timeout |= before.held != 0 && matches!(before.wait, Some(Until(1)));
            }
        }
    }
    assert!(
        nested_timeout && observed.contains(&2) && observed.contains(&10),
        "exercise both outer and event deadlines, including timeout while holding store"
    );
}

#[test]
fn local_membership_requires_all_three_key_fields() {
    use lock_order::reservation::{locally_live, Claim, Entry, Key};
    let key = Key {
        store: 1,
        unit: 1,
        attempt: 1,
    };
    let row = Some(Claim { key, pid: 7 });
    assert!(
        !locally_live(None, row),
        "a matching process ID cannot supply a missing local entry"
    );
    for (candidate, expected) in [
        (key, true),
        (Key { store: 2, ..key }, false),
        (Key { unit: 2, ..key }, false),
        (Key { attempt: 2, ..key }, false),
    ] {
        assert_eq!(
            locally_live(
                Some(Entry {
                    key: candidate,
                    baseline: None
                }),
                row
            ),
            expected
        );
    }
}

#[test]
fn resume_and_stale_settlement_preserve_the_successor() {
    use lock_order::State::Transaction;
    let out = check(&lock_order::LockOrder {
        variant: lock_order::Variant::Correct,
    });
    let mut stale = std::collections::BTreeSet::new();
    let mut adopted = std::collections::BTreeSet::new();
    let mut mismatches = std::collections::HashSet::new();
    let mut missing = false;
    for e in &out.steps {
        let (Transaction(a), Transaction(b)) = (&out.states[e.from], &out.states[e.to]) else {
            continue;
        };
        if b.phase == lock_order::reservation::Phase::Sampled {
            assert_eq!(
                b.local[0].and_then(|l| l.baseline),
                None,
                "sampling alone cannot adopt a baseline"
            );
        }
        match e.action.as_str() {
            "CommitResume" => {
                assert_eq!(a.disk, a.saved, "all fence inputs re-read before launch");
                assert_eq!(b.local[0].unwrap().baseline, a.sample, "adopt the new sample");
                adopted.insert(a.sample.unwrap());
            }
            "Conflict" => {
                mismatches.insert(a.disk);
                assert_ne!(a.disk, a.saved);
                assert!(b.launched_against.is_none() && b.local[0].is_none());
                if a.local[1].is_some() {
                    assert_eq!((a.disk, a.local[1]), (b.disk, b.local[1]));
                }
            }
            "RefuseMissingBaseline" => {
                missing = true;
                assert!(a.sample.is_none() && b.launched_against.is_none());
            }
            "DropStale" | "CleanupDropsStale" | "SettleDropsStale" if a.local[1].is_some() => {
                stale.insert(e.action.as_str());
                assert_eq!(
                    (a.disk, a.local[1]),
                    (b.disk, b.local[1]),
                    "no stale result or release can change successor data"
                );
                assert!(b.local[0].is_none(), "stale local entry discarded");
            }
            _ => {}
        }
    }
    assert_eq!(
        stale.len(),
        3,
        "finish, cleanup and settle each exercised after replacement"
    );
    assert!(
        missing && adopted.len() == 2 && mismatches.len() >= 6,
        "clean, dirty, unavailable and changes to the reservation inputs are reachable"
    );
}

#[test]
fn fix_d1_contention_and_reservation_paths_are_reachable() {
    let out = check(&lock_order::LockOrder {
        variant: lock_order::Variant::Correct,
    });
    for action in [
        "LockTimeout",
        "Reserve",
        "SampleDirty",
        "SampleUnavailable",
        "CommitResume",
        "Conflict",
        "ForeignRelease",
        "DropStale",
        "RefuseMissingBaseline",
    ] {
        assert!(
            out.steps.iter().any(|s| s.action == action),
            "D1 must exercise {action}"
        );
    }
}

#[test]
fn fix_all_t11_mutants_produce_witnesses() {
    for (variant, rule) in lock_order::t11_controls() {
        assert_breaks(&lock_order::LockOrder { variant }, rule);
    }
    assert_eq!(
        lock_order::t11_controls().len(),
        5,
        "each of the five T11 mutations needs a witness"
    );
}

#[test]
fn fix_begin_requires_owner_and_token() {
    use unit_lease::{Phase, UnitLease, Variant};
    let unfenced = check(&UnitLease { variant: Variant::NoBeginFence });
    assert_eq!(
        unfenced.actions("StaleBeginRefused"),
        ["Claim", "Expire", "Begin"],
        "an expired lease must be rejected before starting the side effect"
    );
    let model = UnitLease {
        variant: Variant::Correct,
    };
    let out = check(&model);
    let state = out
        .states
        .iter()
        .find(|s| s.holder == Some((1, 2)) && s.runners[0] == Phase::Claimed(1))
        .expect("expired A and successor B");
    assert!(
        !model
            .next(state)
            .iter()
            .any(|(a, s)| *a == "Begin" && s.runners[0] == Phase::InEffect(1)),
        "a replaced owner cannot begin the side effect"
    );
}

#[test]
fn fix_finish_requires_owner_and_token() {
    let model = unit_lease::UnitLease {
        variant: unit_lease::Variant::Correct,
    };
    for s in check(&model).states {
        for (a, t) in model.next(&s) {
            if a == "Finish" && t.journal != s.journal {
                assert!(
                    s.holder.is_some_and(
                        |(w, token)| s.runners[w] == unit_lease::Phase::InEffect(token) && token == s.issued
                    ),
                    "finish cannot commit after ownership expires"
                );
            }
        }
    }
}

#[test]
fn fix_final_attempt_crash_records_interruption() {
    use unit_lease::{Journal, Phase, UnitLease, Variant};
    let budgeted = check(&UnitLease { variant: Variant::BudgetedRecovery });
    assert_eq!(
        budgeted.actions("InterruptionRecoverable").last().map(String::as_str),
        Some("Expire"),
        "interruption recovery must remain available after the final lease expires"
    );
    let model = UnitLease {
        variant: Variant::Correct,
    };
    let out = check(&model);
    let before = out
        .states
        .iter()
        .find(|s| s.runners[1] == Phase::InEffect(2))
        .expect("last budgeted side effect");
    let (_, after) = model
        .next(before)
        .into_iter()
        .find(|(a, s)| *a == "Crash" && s.runners[1] == Phase::Gone)
        .expect("last runner dies");
    let mut pending = vec![after];
    let mut seen = std::collections::HashSet::new();
    while let Some(s) = pending.pop() {
        if !seen.insert(s.clone()) {
            continue;
        }
        if s.issued == 2 && s.journal == Journal::Interrupted {
            return;
        }
        pending.extend(model.next(&s).into_iter().map(|(_, t)| t));
    }
    panic!("the crash is recorded even when both attempts have been issued");
}

#[test]
fn fix_attach_guard_does_not_mutate_messages() {
    let model = steer::SteerControl {
        variant: steer::Variant::NoAttachedElsewhereCheck,
    };
    assert!(
        check(&model).holds("NoInterjectionLost"),
        "removing the attach guard alone preserves every message"
    );
}

#[test]
fn steer_model_accepts_injection_without_steering_ownership() {
    let model = steer::SteerControl { variant: steer::Variant::Correct };
    let initial = model.init().pop().unwrap();
    let attached = model.next(&initial).into_iter()
        .filter(|(action, _)| *action == "Attach")
        .map(|(_, state)| state);
    for state in std::iter::once(initial).chain(attached) {
        assert!(
            model.next(&state).iter().any(|(action, after)| {
                *action == "Inject" && after.attached == state.attached && after.queued == [1]
            }),
            "a live wish accepts an interjection without transferring steering ownership"
        );
    }
}

#[test]
fn steer_model_delivers_the_latest_pending_message() {
    let model = steer::SteerControl { variant: steer::Variant::Correct };
    let mut state = model.init().pop().unwrap();
    for action in ["Attach", "Inject", "Inject"] {
        state = model.next(&state).into_iter().find(|(step, _)| *step == action).unwrap().1;
    }
    let after = model.next(&state).into_iter().find(|(step, _)| *step == "Deliver").unwrap().1;
    assert_eq!(
        (after.delivered.as_slice(), after.queued.as_slice()),
        (&[2][..], &[1][..]),
        "the newest pending identity is delivered and the earlier one remains queued"
    );
}

#[test]
fn steer_model_reclaims_at_end_and_retains_pending_messages() {
    let model = steer::SteerControl { variant: steer::Variant::Correct };
    let mut state = model.init().pop().unwrap();
    for action in ["Attach", "Inject"] {
        state = model.next(&state).into_iter().find(|(step, _)| *step == action).unwrap().1;
    }
    let reclaimed = model.next(&state).into_iter().find(|(step, _)| *step == "Reclaim");
    assert!(
        reclaimed.is_some(),
        "ending a wish clears ownership even if its steering client stays alive"
    );
    let ended = reclaimed.unwrap().1;
    assert_eq!(ended.attached, None);
    assert_eq!(ended.queued, [1]);
    assert!(model.next(&ended).iter().all(|(step, _)| !matches!(*step, "Attach" | "Inject")));
    let restarted = model.next(&ended).into_iter().find(|(step, _)| *step == "Restart").unwrap().1;
    assert!(model.next(&restarted).iter().any(|(step, after)| *step == "Attach" && after.attached == Some(1)));
}

#[test]
fn fix_committed_lock_charts_check_conditions() {
    for variant in [lock_order::Variant::Correct, lock_order::Variant::ReversedAcquire] {
        let problems = labels_of(
            &lock_order::LockOrder { variant },
            &lock_order::view(),
            lock_order::IDENTIFIERS,
        );
        assert!(
            problems.is_empty(),
            "LockOrder conditional arrows require brackets: {problems:?}"
        );
    }
}

fn moved_fixture() -> (Repo, Record) {
    let (repo, mut r) = fixture_with_model();
    repo.write("tests/formal/sync.toml", &format!("[[model]]\nname = \"Lease\"\ncovered = [\"src/lease.rs\"]\nsync_commit = \"{}\"\n[model.as_is]\nFenced = \"holds\"\n", r.sync_commit));
    repo.commit("publish original sync point");
    repo.write("src/lease.rs", "pub fn claim() { /* change */ }\n");
    r.sync_commit = repo.commit("covered change");
    (repo, r)
}

#[test]
fn fix_sync_advance_cannot_omit_previous_sync() {
    let (repo, r) = moved_fixture();
    assert_ne!(
        refusal_code(&repo, &r),
        "accepted",
        "derive the previous sync point even when previous_sync is omitted"
    );
}

#[test]
fn fix_sync_requires_all_covered_commits() {
    let (repo, mut r) = moved_fixture();
    r.rerun = r.as_is.clone();
    r.broken_rerun = vec![("Fenced".into(), "breaks".into())];
    assert_ne!(
        refusal_code(&repo, &r),
        "accepted",
        "commits_read must include every covered commit"
    );
}

#[test]
fn fix_sync_requires_named_rules() {
    let (repo, mut r) = moved_fixture();
    r.commits_read = vec![r.sync_commit.clone()];
    r.rerun = vec![("Other".into(), "holds".into())];
    r.broken_rerun = vec![("Other".into(), "breaks".into())];
    assert_ne!(
        refusal_code(&repo, &r),
        "accepted",
        "unrelated rule results do not establish a rerun"
    );
}

#[test]
fn committed_advance_cannot_hide_behind_a_later_ledger_edit() {
    let (repo, r) = moved_fixture();
    let text = format!(
        "[[model]]\nname = \"Lease\"\ncovered = [\"src/lease.rs\"]\nsync_commit = \"{}\"\n",
        r.sync_commit
    );
    repo.write("tests/formal/sync.toml", &text);
    repo.commit("advance with no evidence");
    repo.write("tests/formal/sync.toml", &format!("{text}# unrelated edit\n"));
    repo.commit("change ledger again");
    assert_eq!(refusal_code(&repo, &r), "sync_move_without_rerun");
}

#[test]
fn sync_cannot_point_off_the_current_history() {
    let (repo, mut r) = moved_fixture();
    r.sync_commit = repo.git(&["commit-tree", "HEAD^{tree}", "-m", "orphan with same files"]);
    assert_eq!(refusal_code(&repo, &r), "sync_commit_unknown");
}

#[test]
fn sync_in_sync_requires_a_passing_check() {
    let (repo, mut record) = fixture_with_model();
    record.as_is = vec![("Fenced".into(), "breaks".into())];
    assert_eq!(
        refusal_code(&repo, &record),
        "outcome_result_mismatch",
        "in_sync cannot bless a failed as-is run"
    );
}

#[test]
fn sync_updated_requires_success_or_a_bug_outcome() {
    let (repo, mut record) = fixture_with_model();
    record.outcomes = vec!["updated".into()];
    record.rerun = vec![("Fenced".into(), "breaks".into())];
    record.broken_rerun = record.rerun.clone();
    assert_eq!(
        refusal_code(&repo, &record),
        "outcome_result_mismatch",
        "updated alone cannot certify a failed rerun"
    );
}

#[test]
fn sync_bug_requires_a_failing_check() {
    let (repo, mut record) = fixture_with_model();
    record.outcomes = vec!["updated".into(), "bug".into()];
    record.rerun = record.as_is.clone();
    assert_eq!(
        refusal_code(&repo, &record),
        "outcome_result_mismatch",
        "a bug outcome requires a failed property on its latest run"
    );
}

#[test]
fn port_tables_coexist_with_adoption_entries() {
    let map = r#"
[[entry]]
id = "SK-52"
tests = [{ fn = "tests/statechart.rs::corpus_diehard_chart_and_report_match_upstream" }]

[[rust_port]]
upstream = "skills/statechart/scripts/test/corpus/DieHard/chart.mmd"
"#;
    let ports = sync::parse_tables(map, "rust_port");
    let upstream = ports.as_ref().map(|rows| {
        rows.iter()
            .filter_map(|row| row.str("upstream"))
            .collect::<Vec<_>>()
    });
    assert_eq!(
        upstream,
        Ok(vec!["skills/statechart/scripts/test/corpus/DieHard/chart.mmd"]),
        "the port reader finds goldens alongside standard adoption entries"
    );
}
