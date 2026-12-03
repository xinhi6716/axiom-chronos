mod common;
#[allow(dead_code)]
#[path = "../src/orch/lifecycle/core/completion_fixture.rs"]
mod proof_fixture;

use axiom::orch;
use std::fs;

#[test]
fn f0_cached_accept_publishes_after_same_tree_reverify() {
    let root = common::temp();
    let work = root.path().join("repo");
    proof_fixture::init_repo(&work);
    fs::write(work.join("candidate.txt"), "candidate").unwrap();
    let tree = orch::snapshot(&work, &["candidate.txt".into()]);
    let store = orch::store_for(root.path(), "project").unwrap();
    fs::create_dir_all(store.join("evidence")).unwrap();
    let brief = store.join("u.brief");
    fs::write(
        &brief,
        "GOAL fixture\nSCOPE candidate.txt\nVERIFY echo verified\n",
    )
    .unwrap();
    fs::write(
        store.join("units.tsv"),
        format!(
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tbuilt\t\t\t\t{}\n",
            brief.display(),
        ),
    )
    .unwrap();
    orch::append_evidence(
        &store,
        "u",
        &orch::Evidence {
            kind: "run".into(),
            command: "gpt-worker".into(),
            exit_code: 0,
            commit: tree.clone(),
            ts: "1000".into(),
        },
    )
    .unwrap();
    fs::write(store.join("modules.md"),
        "## m\nPURPOSE p\nPATHS candidate.txt\nDEPENDS none\nCONTRACT c\nACCEPT t `echo accepted`\n").unwrap();
    let verify = || {
        assert_eq!(
            orch::record_verify(&store, "u", &work).unwrap().exit_code,
            0
        );
        proof_fixture::quality_receipt(&store, "u", "1", "fixture", &tree);
    };
    let accept = || {
        let args = ["accept", "m", "--repo", work.to_str().unwrap()].map(str::to_owned);
        let result = orch::run(&store, &args, false, false);
        assert_eq!(result.exit_code, 0, "{}", result.stderr);
    };
    verify();
    accept();
    verify();
    assert_eq!(orch::next_step_for(&store, "u").unwrap(), "accept");
    accept();
    let rows = orch::evidence(&store, "u").unwrap();
    let latest_verify = rows.iter().rposition(|row| row.kind == "verify").unwrap();
    assert!(
        rows[latest_verify + 1..]
            .iter()
            .any(|row| row.kind == "accept" && row.exit_code == 0 && row.commit == tree),
        "cached output must publish ACCEPT after the latest VERIFY: {rows:?}"
    );
    assert_eq!(orch::next_step_for(&store, "u").unwrap(), "review");
    accept();
    assert_eq!(orch::evidence(&store, "u").unwrap(), rows);
    assert_eq!(
        fs::read_to_string(store.join("evidence/accept.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
}
