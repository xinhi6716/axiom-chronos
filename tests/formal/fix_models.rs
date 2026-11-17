use super::*;

#[test]
fn fix_final_order_uses_an_external_oracle() {
    assert_eq!(lock_order::D1_ORDER, ["store", "events", "runs", "routing", "claims"], "D1 final ranks claims last");
}

#[test]
fn fix_d1_contention_and_reservation_paths_are_reachable() {
    let out = check(&lock_order::LockOrder { variant: lock_order::Variant::Correct });
    for action in ["LockTimeout", "Reserve", "SampleDirty", "SampleUnavailable", "CommitResume", "Conflict", "ForeignRelease", "DropStale", "RefuseMissingBaseline"] {
        assert!(out.steps.iter().any(|s| s.action == action), "D1 must exercise {action}");
    }
}

#[test]
fn fix_all_t11_mutants_produce_witnesses() {
    for (variant, rule) in lock_order::t11_controls() {
        assert_breaks(&lock_order::LockOrder { variant }, rule);
    }
    assert_eq!(lock_order::t11_controls().len(), 5, "each of the five T11 mutations needs a witness");
}

#[test]
fn fix_begin_requires_owner_and_token() {
    use unit_lease::{Phase, UnitLease, Variant};
    let model = UnitLease { variant: Variant::Correct };
    let out = check(&model);
    let state = out.states.iter().find(|s| s.holder == Some((1,2)) && s.runners[0] == Phase::Claimed(1)).expect("expired A and successor B");
    assert!(!model.next(state).iter().any(|(a,s)| *a == "Begin" && s.runners[0] == Phase::InEffect(1)), "a replaced owner cannot begin the side effect");
}

#[test]
fn fix_finish_requires_owner_and_token() {
    let model = unit_lease::UnitLease { variant: unit_lease::Variant::Correct };
    for s in check(&model).states {
        for (a,t) in model.next(&s) {
            if a == "Finish" && t.journal != s.journal {
                assert!(s.holder.is_some_and(|(w,token)| s.runners[w] == unit_lease::Phase::InEffect(token) && token == s.issued), "finish cannot commit after ownership expires");
            }
        }
    }
}

#[test]
fn fix_final_attempt_crash_records_interruption() {
    use unit_lease::{Journal, Phase, UnitLease, Variant};
    let model = UnitLease { variant: Variant::Correct };
    let out = check(&model);
    let before = out.states.iter().find(|s| s.runners[1] == Phase::InEffect(2)).expect("last budgeted side effect");
    let (_, after) = model.next(before).into_iter().find(|(a,s)| *a == "Crash" && s.runners[1] == Phase::Gone).expect("last runner dies");
    let mut pending = vec![after];
    let mut seen = std::collections::HashSet::new();
    while let Some(s) = pending.pop() {
        if !seen.insert(s.clone()) { continue; }
        if s.issued == 2 && s.journal == Journal::Interrupted { return; }
        pending.extend(model.next(&s).into_iter().map(|(_,t)| t));
    }
    panic!("the crash is recorded even when both attempts have been issued");
}

#[test]
fn fix_attach_guard_does_not_mutate_messages() {
    let model = steer::SteerControl { variant: steer::Variant::NoAttachedElsewhereCheck };
    assert!(check(&model).holds("NoInterjectionLost"), "removing the attach guard alone preserves every message");
}

#[test]
fn fix_committed_lock_charts_check_conditions() {
    for variant in [lock_order::Variant::Correct, lock_order::Variant::ReversedAcquire] {
        let problems = labels_of(&lock_order::LockOrder { variant }, &lock_order::view(), lock_order::IDENTIFIERS);
        assert!(problems.is_empty(), "LockOrder conditional arrows require brackets: {problems:?}");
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
    let (repo,r) = moved_fixture();
    assert_ne!(refusal_code(&repo,&r), "accepted", "derive the previous sync point even when previous_sync is omitted");
}

#[test]
fn fix_sync_requires_all_covered_commits() {
    let (repo,mut r) = moved_fixture();
    r.rerun = r.as_is.clone();
    r.broken_rerun = vec![("Fenced".into(), "breaks".into())];
    assert_ne!(refusal_code(&repo,&r), "accepted", "commits_read must include every covered commit");
}

#[test]
fn fix_sync_requires_named_rules() {
    let (repo,mut r) = moved_fixture();
    r.commits_read = vec![r.sync_commit.clone()];
    r.rerun = vec![("Other".into(),"holds".into())];
    r.broken_rerun = vec![("Other".into(),"breaks".into())];
    assert_ne!(refusal_code(&repo,&r), "accepted", "unrelated rule results do not establish a rerun");
}
