use crate::{bypass, common, git_init_and_commit, ratchet};
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;

fn upward_fixture() -> (tempfile::TempDir, serde_json::Value) {
    let dir = common::temp();
    let src = dir.path().join("src");
    fs::create_dir_all(src.join("lower")).unwrap();
    fs::write(src.join("lib.rs"), "pub mod lower; pub mod upper;").unwrap();
    fs::write(src.join("lower/mod.rs"), "").unwrap();
    fs::write(src.join("upper.rs"), "pub struct Item;").unwrap();
    let baseline = json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [], "domain_edges": [], "big_files": [], "fan_out": {},
        "layers": [
            {"layer": 0, "name": "lower", "modules": ["lower"]},
            {"layer": 1, "name": "upper", "modules": ["upper"]}
        ],
        "upward": [],
        "fan_out_targets": {"lower": [], "upper": []}
    });
    fs::write(dir.path().join("baseline.json"), baseline.to_string()).unwrap();
    git_init_and_commit(dir.path(), "clean layered tree");
    (dir, baseline)
}

#[test]
fn candidate_baseline_edit_is_caught_without_integrator_variable() {
    let (dir, mut reference) = upward_fixture();
    let repo = dir.path();
    let path = repo.join("engine/arch/baseline.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    reference["upward"] = json!([{
        "from": "lower", "to": "upper", "owners": ["first"],
        "owner_files": {"first": ["src/lower/mod.rs"]},
        "break_side": "from", "method": "seam trait"
    }]);
    reference["presentation_bypass"] = json!([]);
    reference["research_bypass"] = json!([]);
    fs::write(&path, reference.to_string()).unwrap();
    git_init_and_commit(repo, "reference with a ruled owner");
    let output = axiom::base::proc::cmd("git")
        .current_dir(repo).args(["branch", ratchet::DEFAULT_BASE_REF]).output().unwrap();
    assert!(output.status.success(), "create base branch: {output:?}");
    let env = ratchet::GateEnv::default();
    let clean = ratchet::check_repo_with_env(repo, &path, &env);
    assert_eq!(clean.code, 0, "E2: unchanged candidate must pass: {clean:?}");
    reference["upward"][0]["method"] = json!("different method");
    fs::write(&path, reference.to_string()).unwrap();
    let bad = ratchet::check_repo_with_env(repo, &path, &env);
    assert!(
        bad.code == 1 && bad.stdout.contains("rule: baseline_growth"),
        "E2: structurally valid candidate tampering must fail at reference comparison: {bad:?}"
    );
}

#[test]
fn live_gate_requires_bypass_fields_with_legacy_reference() {
    let (dir, reference) = upward_fixture();
    let repo = dir.path();
    let path = repo.join("engine/arch/baseline.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, reference.to_string()).unwrap();
    git_init_and_commit(repo, "reference predates R4");
    let env = ratchet::GateEnv { base_ref: Some("HEAD".into()), ..Default::default() };
    let bad = ratchet::check_repo_with_env(repo, &path, &env);
    assert!(
        bad.code == 2 && bad.stderr.contains("presentation_bypass") && bad.stderr.contains("research_bypass"),
        "R4: a legacy reference cannot authorize a candidate with both classes missing: {bad:?}"
    );
    let mut candidate = reference;
    candidate["presentation_bypass"] = json!([]);
    candidate["research_bypass"] = json!([]);
    fs::write(&path, candidate.to_string()).unwrap();
    let clean = ratchet::check_repo_with_env(repo, &path, &env);
    assert_eq!(clean.code, 0, "R4: an explicit empty candidate passes a legacy reference: {clean:?}");
}

#[test]
fn gate_rejects_uncommitted_and_untracked_source() {
    let (dir, _) = upward_fixture();
    let repo = dir.path();
    fs::write(
        repo.join(".git/info/exclude"),
        "/src/lower/ignored.rs\n/tests/__pycache__/\n",
    )
    .unwrap();
    fs::create_dir_all(repo.join("tests/__pycache__")).unwrap();
    fs::write(repo.join("tests/__pycache__/generated.pyc"), []).unwrap();
    let baseline = repo.join("baseline.json");
    let opts = ratchet::CheckOptions::default();
    let check = || ratchet::check_repo_inner(repo, &baseline, &opts, Some(repo));
    let clean = check();
    assert_eq!(
        clean.code, 0,
        "clean Rust source must pass with ignored Python bytecode present: {clean:?}"
    );
    let assert_dirty = |path: &str, state: &str| {
        let outcome = check();
        assert_eq!(
            outcome.code, 2,
            "dirty_source_tree: must refuse {state} changes in {path}: {outcome:?}"
        );
        assert!(
            outcome.stderr.contains("dirty_source_tree") && outcome.stderr.contains(path),
            "dirty_source_tree: must diagnose {state} changes in {path}: {outcome:?}"
        );
    };

    fs::write(repo.join("src/lower/new.rs"), "use crate::upper::Item;").unwrap();
    assert_dirty("src/lower/new.rs", "untracked");
    fs::remove_file(repo.join("src/lower/new.rs")).unwrap();
    fs::write(repo.join("src/lower/ignored.rs"), "use crate::upper::Item;").unwrap();
    assert_dirty("src/lower/ignored.rs", "ignored");
    fs::remove_file(repo.join("src/lower/ignored.rs")).unwrap();
    let tracked = "src/lower/mod.rs";
    fs::write(repo.join(tracked), "use crate::upper::Item;").unwrap();
    assert_dirty(tracked, "unstaged");
    let staged = axiom::base::proc::cmd("git")
        .current_dir(repo)
        .args(["add", "--", tracked])
        .output()
        .unwrap();
    assert!(staged.status.success(), "git add failed: {staged:?}");
    assert_dirty(tracked, "staged");
    git_init_and_commit(repo, "commit the upward dependency");

    let committed = check();
    assert_eq!(
        committed.code, 1,
        "the committed upward import must invalidate the cached clean result: {committed:?}"
    );
    assert!(committed.stdout.contains("rule: upward_edge"));
}

#[test]
fn gate_rejects_uncovered_upward_importer() {
    let (dir, mut baseline) = upward_fixture();
    let repo = dir.path();
    baseline["upward"] = json!([{
        "from": "lower", "to": "upper", "owners": ["first-owner"],
        "method": "seam", "break_side": "from",
        "owner_files": {"first-owner": ["src/lower/mod.rs"]}
    }]);
    let bp = repo.join("baseline.json");
    fs::write(&bp, baseline.to_string()).unwrap();
    fs::write(repo.join("src/lower/mod.rs"), "mod new;").unwrap();
    fs::write(repo.join("src/lower/new.rs"), "use crate::upper::Item;").unwrap();
    git_init_and_commit(repo, "import from outside the assigned partition");

    let outcome = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(
        outcome.code, 1,
        "owner_files: the ruled edge must refuse its uncovered importer: {outcome:?}"
    );
    assert!(
        outcome.stdout.contains("rule: upward_edge")
            && outcome.stdout.contains("file: src/lower/new.rs")
            && outcome.stdout.contains("importer files not covered by owner_files"),
        "owner_files: upward_edge must identify the uncovered importer: {outcome:?}"
    );
}

#[test]
fn presentation_bypass_ratchet_refuses_growth_and_allows_protocol() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("src/service")).unwrap();
    fs::create_dir_all(repo.join("src/desktop")).unwrap();
    fs::create_dir_all(repo.join("src/engine")).unwrap();
    fs::write(
        repo.join("src/lib.rs"),
        "pub mod base; pub mod seams; pub mod engine; pub mod service; pub mod desktop;",
    )
    .unwrap();
    fs::write(repo.join("src/base.rs"), "pub struct Id;").unwrap();
    fs::write(repo.join("src/seams.rs"), "pub trait Port {}").unwrap();
    fs::write(repo.join("src/engine/mod.rs"), "pub fn secret() {}").unwrap();
    fs::write(
        repo.join("src/service/mod.rs"),
        "pub mod client; pub mod protocol; pub mod server; pub use client::Client; pub use protocol::Snapshot;",
    )
    .unwrap();
    fs::write(repo.join("src/service/client.rs"), "pub struct Client;").unwrap();
    fs::write(repo.join("src/service/protocol.rs"), "pub struct Snapshot;").unwrap();
    fs::write(repo.join("src/service/server.rs"), "pub struct Server;").unwrap();
    fs::write(
        repo.join("src/desktop/mod.rs"),
        "use crate::base::Id; use crate::seams::Port; use crate::service::{Client, Snapshot}; use crate::service::protocol;",
    )
    .unwrap();
    let baseline_json = json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [],
        "sccs": [],
        "domain_edges": [],
        "big_files": [],
        "fan_out": {"desktop": ["base", "seams", "service"]},
        "layers": [
            {"layer": 0, "name": "base", "modules": ["base", "seams"]},
            {"layer": 1, "name": "engine", "modules": ["engine"]},
            {"layer": 2, "name": "service", "modules": ["service"]},
            {"layer": 3, "name": "desktop", "modules": ["desktop"]}
        ],
        "upward": [],
        "fan_out_targets": {
            "base": [], "seams": [], "engine": [], "service": [],
            "desktop": ["base", "seams", "service"]
        },
        "presentation_bypass": [],
        "research_bypass": []
    });
    let bp = repo.join("baseline.json");
    fs::write(&bp, serde_json::to_string_pretty(&baseline_json).unwrap()).unwrap();
    git_init_and_commit(repo, "protocol only");
    let ok = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(
        ok.code, 0,
        "R4: desktop using base, seams, service::protocol and service::client (including re-exports) must pass\nstdout:\n{}\nstderr:\n{}",
        ok.stdout, ok.stderr
    );
    fs::write(
        repo.join("src/desktop/mod.rs"),
        "use crate::service::server::Server;",
    )
    .unwrap();
    git_init_and_commit(repo, "non-protocol service bypass");
    let bad = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(
        bad.code, 1,
        "R4: desktop importing service::server must fail presentation_bypass\nstdout:\n{}\nstderr:\n{}",
        bad.stdout, bad.stderr
    );
    assert!(
        bad.stdout.contains("rule: presentation_bypass"),
        "R4: expected rule: presentation_bypass\nstdout:\n{}",
        bad.stdout
    );

    fs::write(
        repo.join("src/service/mod.rs"),
        "pub mod client; pub mod protocol; pub mod server; pub use protocol::Forwarded;",
    ).unwrap();
    fs::write(
        repo.join("src/service/protocol.rs"),
        "pub use super::server::Server as Forwarded;",
    ).unwrap();
    for path in ["crate::service::protocol::Forwarded", "crate::service::Forwarded"] {
        fs::write(repo.join("src/desktop/mod.rs"), format!("use {path};")).unwrap();
        git_init_and_commit(repo, "server item re-exported through the protocol");
        let bad = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
        assert!(
            bad.code == 1 && bad.stdout.contains("rule: presentation_bypass"),
            "R4: {path} must use its defining server file: {bad:?}"
        );
    }

    fs::write(
        repo.join("src/service/mod.rs"),
        "pub mod client; pub mod protocol; pub mod server;",
    )
    .unwrap();
    fs::write(repo.join("src/desktop/mod.rs"), "use crate::service::protocol::*;")
    .unwrap();
    for (visibility, code) in [("pub(in crate::service)", 0), ("pub(crate)", 1), ("pub(in crate)", 1)] {
        fs::write(
            repo.join("src/service/protocol.rs"),
            format!("pub struct Snapshot; {visibility} use super::server::Server;"),
        )
        .unwrap();
        git_init_and_commit(repo, "check host re-export visibility through the protocol glob");
        let outcome = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
        assert_eq!(
            outcome.code, code,
            "R4: a desktop protocol glob must reject {visibility} host re-exports only if crate-visible: {outcome:?}"
        );
        if code == 1 {
            assert!(
                outcome.stdout.contains("rule: presentation_bypass\n")
                    && outcome.stdout.contains("file: src/desktop/mod.rs\n"),
                "R4: a crate-visible host re-export must diagnose the desktop importer: {outcome:?}"
            );
        }
    }

    fs::write(
        repo.join("src/service/mod.rs"),
        "pub mod client; pub mod protocol; pub mod server; pub(super) use server::Server as RootHost;",
    )
    .unwrap();
    fs::write(
        repo.join("src/service/protocol.rs"),
        "pub struct Snapshot; pub(crate) use super::RootHost;",
    )
    .unwrap();
    git_init_and_commit(repo, "re-export a crate-visible alias from the service root");
    let outcome = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert!(
        outcome.code == 1 && outcome.stdout.contains("rule: presentation_bypass\n"),
        "R4: a root pub(super) alias is also visible throughout the crate: {outcome:?}"
    );
}

#[test]
fn research_bypass_ratchet_refuses_growth_and_exempts_compose_and_workshop_protocol() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("src/workshop")).unwrap();
    fs::create_dir_all(repo.join("src/cli")).unwrap();
    fs::write(
        repo.join("src/lib.rs"),
        "pub mod base; pub mod seams; pub mod paper; pub mod research_program; pub mod workshop; pub mod cli;",
    )
    .unwrap();
    fs::write(repo.join("src/base.rs"), "pub struct Id;").unwrap();
    fs::write(repo.join("src/seams.rs"), "pub trait Port {}").unwrap();
    fs::write(
        repo.join("src/workshop/mod.rs"),
        "pub mod manifest; pub mod permissions; pub mod host; pub use manifest::Manifest;",
    )
    .unwrap();
    fs::write(repo.join("src/workshop/manifest.rs"), "pub struct Manifest;").unwrap();
    fs::write(repo.join("src/workshop/permissions.rs"), "pub struct Grants;").unwrap();
    fs::write(repo.join("src/workshop/host.rs"), "pub struct Host;").unwrap();
    fs::write(repo.join("src/research_program.rs"), "pub fn install_domain() {}").unwrap();
    fs::write(
        repo.join("src/paper.rs"),
        "use crate::base::Id; use crate::research_program::install_domain; use crate::workshop::Manifest; use crate::workshop::permissions::Grants;",
    )
    .unwrap();
    fs::write(repo.join("src/cli/mod.rs"), "mod compose;").unwrap();
    fs::write(
        repo.join("src/cli/compose.rs"),
        "pub fn compose() { crate::research_program::install_domain(); }",
    )
    .unwrap();
    let baseline_json = json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [],
        "sccs": [],
        "domain_edges": [],
        "big_files": [],
        "fan_out": {
            "paper": ["base", "research_program", "workshop"],
            "cli": ["research_program"]
        },
        "layers": [
            {"layer": 0, "name": "base", "modules": ["base", "seams"]},
            {"layer": 6, "name": "research", "modules": ["paper", "research_program"]},
            {"layer": 7, "name": "orchestration", "modules": ["workshop"]},
            {"layer": 10, "name": "cli", "modules": ["cli"]}
        ],
        "upward": [],
        "fan_out_targets": {
            "base": [], "seams": [], "workshop": [],
            "paper": ["base", "research_program", "workshop"],
            "research_program": ["base", "seams"],
            "cli": ["base", "seams"]
        },
        "presentation_bypass": [{
            "from": "cli",
            "to": "research_program",
            "owners": ["arch-layers"],
            "owner_files": {"arch-layers": ["src/cli/compose.rs"]},
            "rows": [{
                "from": "cli",
                "to": "research_program",
                "file": "src/cli/compose.rs",
                "uses": 1,
                "test_only": false,
                "owner": "arch-layers"
            }]
        }],
        "research_bypass": []
    });
    let bp = repo.join("baseline.json");
    fs::write(&bp, serde_json::to_string_pretty(&baseline_json).unwrap()).unwrap();
    git_init_and_commit(repo, "exempt research uses");
    let ok = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(
        ok.code, 0,
        "R4: research internal, workshop-protocol, and cli/compose.rs uses must pass research_bypass\nstdout:\n{}\nstderr:\n{}",
        ok.stdout, ok.stderr
    );
    fs::write(repo.join("src/paper.rs"), "use crate::workshop::host::Host;").unwrap();
    git_init_and_commit(repo, "non-protocol workshop bypass");
    let bad = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(
        bad.code, 1,
        "R4: paper importing workshop::host must fail research_bypass\nstdout:\n{}\nstderr:\n{}",
        bad.stdout, bad.stderr
    );
    assert!(
        bad.stdout.contains("rule: research_bypass"),
        "R4: expected rule: research_bypass\nstdout:\n{}",
        bad.stdout
    );
    assert!(bad.stdout.contains("rule: upward_edge"), "R4: workshop host stays at layer 7");
}

#[test]
fn r4_final_fan_out_treats_workshop_protocol_as_layer_zero() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("src/workshop")).unwrap();
    for (path, source) in [
        ("lib.rs", "pub mod base; pub mod seams; pub mod paper; pub mod workshop;"),
        ("base.rs", "pub struct Id;"),
        ("seams.rs", "pub struct Port;"),
        ("paper.rs", "use crate::{base::Id, seams::Port, workshop::Manifest};"),
        ("workshop/mod.rs", "pub mod manifest; pub mod host; pub use manifest::Manifest;"),
        ("workshop/manifest.rs", "pub struct Manifest;"),
        ("workshop/host.rs", "pub struct Host;"),
    ] {
        fs::write(repo.join("src").join(path), source).unwrap();
    }
    let bp = repo.join("baseline.json");
    fs::write(&bp, json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [], "domain_edges": [], "big_files": [], "fan_out": {},
        "layers": [
            {"layer": 0, "name": "base", "modules": ["base", "seams"]},
            {"layer": 6, "name": "research", "modules": ["paper"]},
            {"layer": 7, "name": "orchestration", "modules": ["workshop"]}
        ],
        "upward": [],
        "fan_out_targets": {"base": [], "seams": [], "paper": ["base", "seams"], "workshop": []},
        "presentation_bypass": [], "research_bypass": []
    }).to_string()).unwrap();
    git_init_and_commit(repo, "use layer zero workshop protocol at the final fan-out limit");
    let options = ratchet::CheckOptions { final_check: true, ..Default::default() };
    let clean = ratchet::check_repo(repo, &bp, &options);
    assert_eq!(clean.code, 0, "R4 final: protocol must fit the lowered fan-out target: {clean:?}");

    fs::write(repo.join("src/workshop/manifest.rs"), "pub struct Manifest; pub use super::host::*;").unwrap();
    fs::write(repo.join("src/paper.rs"), "use crate::{base::Id, seams::Port, workshop::Manifest, workshop::manifest::Host};").unwrap();
    git_init_and_commit(repo, "mix a protocol type with a host type re-exported through the protocol");
    let bad = ratchet::check_repo(repo, &bp, &options);
    for rule in ["upward_edge", "research_bypass", "fan_out_target"] {
        assert!(
            bad.code == 1 && bad.stdout.contains(&format!("rule: {rule}\n")),
            "R4 final: mixed protocol/host use must trigger {rule}: {bad:?}"
        );
    }
}

#[test]
fn potato_bypass_reference_only_shrinks_and_final_requires_empty() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("src/desktop")).unwrap();
    fs::write(
        repo.join("src/lib.rs"),
        "pub mod base; pub mod seams; pub mod engine; pub mod desktop;",
    )
    .unwrap();
    fs::write(repo.join("src/base.rs"), "").unwrap();
    fs::write(repo.join("src/seams.rs"), "").unwrap();
    fs::write(repo.join("src/engine.rs"), "pub fn secret() {}").unwrap();
    fs::write(
        repo.join("src/desktop/mod.rs"),
        "#[cfg(test)] mod t { fn f() { crate::engine::secret(); } }",
    )
    .unwrap();
    let base_row = json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [],
        "sccs": [],
        "domain_edges": [],
        "big_files": [],
        "fan_out": {"desktop": ["engine"]},
        "layers": [
            {"layer": 0, "name": "base", "modules": ["base", "seams"]},
            {"layer": 1, "name": "engine", "modules": ["engine"]},
            {"layer": 2, "name": "desktop", "modules": ["desktop"]}
        ],
        "upward": [],
        "fan_out_targets": {"base": [], "seams": [], "engine": [], "desktop": ["base", "seams"]},
        "presentation_bypass": [{
            "from": "desktop",
            "to": "engine",
            "owners": ["arch-live"],
            "owner_files": {"arch-live": ["src/desktop/mod.rs"]},
            "rows": [{
                "from": "desktop",
                "to": "engine",
                "file": "src/desktop/mod.rs",
                "uses": 1,
                "test_only": true,
                "owner": "arch-live"
            }]
        }],
        "research_bypass": []
    });
    let bp = repo.join("baseline.json");
    fs::write(&bp, serde_json::to_string_pretty(&base_row).unwrap()).unwrap();
    git_init_and_commit(repo, "test-only bypass");

    let ok = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(ok.code, 0, "listed test_only bypass must pass: {}", ok.stdout);

    let final_bad = ratchet::check_repo(
        repo,
        &bp,
        &ratchet::CheckOptions {
            reference: None,
            merging: Vec::new(),
            final_check: true,
        },
    );
    assert_eq!(final_bad.code, 1, "--final must reject remaining presentation_bypass");
    assert!(final_bad.stdout.contains("rule: presentation_bypass"));

    fs::write(repo.join("src/desktop/mod.rs"), "pub fn f() { crate::engine::secret(); }").unwrap();
    git_init_and_commit(repo, "promote test_only to prod");
    let promoted = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(promoted.code, 1, "promoting test_only=true bypass to production must fail");
    assert!(promoted.stdout.contains("rule: presentation_bypass"));

    let mut widened = base_row.clone();
    widened["presentation_bypass"][0]["rows"][0]["test_only"] = json!(false);
    fs::write(&bp, serde_json::to_string_pretty(&widened).unwrap()).unwrap();
    let ref_bad = ratchet::check_repo(
        repo,
        &bp,
        &ratchet::CheckOptions {
            reference: Some(base_row.clone()),
            merging: Vec::new(),
            final_check: false,
        },
    );
    assert_eq!(ref_bad.code, 1, "reference must refuse weakening test_only=true to false");
    assert!(ref_bad.stdout.contains("rule: baseline_growth"));

    let mut raised_target = base_row.clone();
    raised_target["fan_out_targets"]["desktop"] = json!(["base", "engine", "seams"]);
    fs::write(&bp, serde_json::to_string_pretty(&raised_target).unwrap()).unwrap();
    let raised = ratchet::check_repo(
        repo,
        &bp,
        &ratchet::CheckOptions {
            reference: Some(base_row.clone()),
            merging: Vec::new(),
            final_check: false,
        },
    );
    assert_eq!(raised.code, 1, "reference must refuse raising lowered fan_out_targets");
    assert!(raised.stdout.contains("rule: baseline_growth"));

    fs::write(repo.join("src/desktop/mod.rs"), "").unwrap();
    fs::write(&bp, base_row.to_string()).unwrap();
    git_init_and_commit(repo, "remove the source import while keeping its allowance");
    let stale = ratchet::check_repo(
        repo, &bp, &ratchet::CheckOptions { final_check: true, ..Default::default() },
    );
    assert_eq!(
        stale.code, 1,
        "R4 final: a stale bypass allowance must be removed even with no measured import: {stale:?}"
    );
    assert!(stale.stdout.contains("rule: presentation_bypass"));

    let mut shrunk = base_row.clone();
    shrunk["presentation_bypass"] = json!([]);
    shrunk["fan_out"] = json!({});
    fs::write(&bp, serde_json::to_string_pretty(&shrunk).unwrap()).unwrap();
    let clean = ratchet::check_repo(
        repo,
        &bp,
        &ratchet::CheckOptions {
            reference: Some(base_row),
            merging: Vec::new(),
            final_check: true,
        },
    );
    assert_eq!(clean.code, 0, "shrunk empty bypass passes reference and --final: {}", clean.stdout);
}

#[test]
fn owner_files_shrinking_dropping_narrowing_and_uncovered_refused() {
    let old_with_of = json!({
        "from": "lower",
        "to": "upper",
        "owners": ["owner-a"],
        "owner_files": {"owner-a": ["src/lower/first.rs", "src/lower/second.rs"]},
        "method": "seam trait",
        "break_side": "from"
    });
    let shrunk = json!({
        "from": "lower",
        "to": "upper",
        "owners": ["owner-a", "owner-b"],
        "owner_files": {"owner-a": ["src/lower/first.rs"], "owner-b": ["src/lower/second.rs"]},
        "method": "seam trait",
        "break_side": "from"
    });
    let active = BTreeSet::from(["src/lower/first.rs".to_owned(), "src/lower/second.rs".to_owned()]);
    assert_eq!(
        ratchet::tightening_problem(&old_with_of, &shrunk, Some(&active)),
        Some("ruled owner files may only be extended")
    );
    let dropped = json!({
        "from": "lower",
        "to": "upper",
        "owners": ["owner-a"],
        "method": "seam trait",
        "break_side": "from"
    });
    assert_eq!(
        ratchet::tightening_problem(&old_with_of, &dropped, Some(&active)),
        Some("ruled owner files may only be extended")
    );
    let old_unpartitioned = json!({
        "from": "lower",
        "to": "upper",
        "owners": ["owner-a"],
        "method": "seam trait",
        "break_side": "from"
    });
    assert_eq!(
        ratchet::tightening_problem(&old_unpartitioned, &shrunk, Some(&active)),
        Some("ruled owner files cannot narrow an unpartitioned owner")
    );
    let uncovered = json!({
        "from": "lower",
        "to": "upper",
        "owners": ["owner-a"],
        "owner_files": {"owner-a": ["src/lower/first.rs"]},
        "method": "seam trait",
        "break_side": "from"
    });
    assert_eq!(
        ratchet::tightening_problem(&old_unpartitioned, &uncovered, Some(&active)),
        Some("owner_files must cover all measured importer files")
    );

    let (dir, mut baseline) = upward_fixture();
    let repo = dir.path();
    fs::write(repo.join("src/lower/mod.rs"), "mod first; mod second;").unwrap();
    for file in ["src/lower/first.rs", "src/lower/second.rs"] {
        fs::write(repo.join(file), "use crate::upper::Item;").unwrap();
    }
    git_init_and_commit(repo, "measure both upward importers");
    baseline["presentation_bypass"] = json!([]);
    baseline["research_bypass"] = json!([]);
    let check_reference = |before, after, case| {
        let mut reference = baseline.clone();
        reference["upward"] = json!([before]);
        let mut candidate = baseline.clone();
        candidate["upward"] = json!([after]);
        let path = repo.join("baseline.json");
        let reference_path = repo.join("reference.json");
        fs::write(&path, candidate.to_string()).unwrap();
        fs::write(&reference_path, reference.to_string()).unwrap();
        let env = ratchet::GateEnv {
            baseline_override: Some(reference_path.to_string_lossy().into_owned()),
            ..Default::default()
        };
        let outcome = ratchet::check_repo_with_env(repo, &path, &env);
        assert!(
            outcome.code == 1 && outcome.stdout.contains("rule: baseline_growth"),
            "owner_files: reference comparison must refuse {case}: {outcome:?}"
        );
    };
    check_reference(old_with_of.clone(), shrunk.clone(), "shrinkage");
    check_reference(old_with_of, dropped, "removal");
    check_reference(old_unpartitioned, shrunk, "narrowing an unpartitioned owner");

    let conflicting_overlap = json!({
        "presentation_bypass": [{
            "from": "cli",
            "to": "research_program",
            "owners": ["arch-layers"],
            "owner_files": {"arch-layers": ["src/cli/mod.rs"]},
            "rows": [{"from": "cli", "to": "research_program", "file": "src/cli/mod.rs", "uses": 1, "test_only": false, "owner": "arch-layers"}]
        }],
        "research_bypass": [{
            "from": "cli",
            "to": "research_program",
            "owners": ["council-followup"],
            "owner_files": {"council-followup": ["src/cli/mod.rs"]},
            "rows": [{"from": "cli", "to": "research_program", "file": "src/cli/mod.rs", "uses": 1, "test_only": false, "owner": "council-followup"}]
        }]
    });
    assert!(
        bypass::validate_bypass_classes(&conflicting_overlap).is_err(),
        "overlap row with conflicting owners must fail validation"
    );
}

#[test]
fn bypass_uses_only_shrink_in_measurement_and_reference() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir(repo.join("src")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub mod desktop; pub mod engine;").unwrap();
    fs::write(repo.join("src/engine.rs"), "pub struct A; pub struct B;").unwrap();
    fs::write(repo.join("src/desktop.rs"), "use crate::engine::{A, B};").unwrap();
    let mut baseline = json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [], "domain_edges": [], "big_files": [],
        "fan_out": {"desktop": ["engine"]},
        "presentation_bypass": [{
            "from": "desktop", "to": "engine", "owners": ["arch-live"],
            "owner_files": {"arch-live": ["src/desktop.rs"]},
            "rows": [{
                "from": "desktop", "to": "engine", "file": "src/desktop.rs",
                "uses": 1, "test_only": false, "owner": "arch-live"
            }]
        }],
        "research_bypass": []
    });
    let bp = repo.join("baseline.json");
    fs::write(&bp, baseline.to_string()).unwrap();
    git_init_and_commit(repo, "two live uses against one allowed");
    let reference = baseline.clone();

    let code_growth = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(
        code_growth.code, 1,
        "R4 uses: measured bypass uses above the baseline must fail: {code_growth:?}"
    );
    assert!(code_growth.stdout.contains("rule: presentation_bypass"));
    assert!(code_growth.stdout.contains("file: src/desktop.rs"));

    baseline["presentation_bypass"][0]["rows"][0]["uses"] = json!(2);
    fs::write(&bp, baseline.to_string()).unwrap();
    let edit_growth = ratchet::check_repo(
        repo, &bp, &ratchet::CheckOptions { reference: Some(reference), ..Default::default() },
    );
    assert_eq!(
        edit_growth.code, 1,
        "R4 uses: raising the allowance to match measured growth must fail: {edit_growth:?}"
    );
    assert!(edit_growth.stdout.contains("rule: baseline_growth"));
}

#[test]
fn introducing_bypasses_rejects_unused_allowance_rows() {
    let (dir, reference) = upward_fixture();
    let repo = dir.path();
    let mut candidate = reference.clone();
    candidate["presentation_bypass"] = json!([{
        "from": "desktop", "to": "upper", "owners": ["arch-live"],
        "owner_files": {"arch-live": ["src/desktop.rs"]},
        "rows": [{
            "from": "desktop", "to": "upper", "file": "src/desktop.rs",
            "uses": 1, "test_only": false, "owner": "arch-live"
        }]
    }]);
    candidate["research_bypass"] = json!([]);
    let bp = repo.join("baseline.json");
    fs::write(&bp, candidate.to_string()).unwrap();
    let opts = ratchet::CheckOptions { reference: Some(reference), ..Default::default() };
    let outcome = ratchet::check_repo(repo, &bp, &opts);
    assert_eq!(
        outcome.code, 1,
        "R4 introduction: a legacy reference cannot authorize an unmeasured allowance: {outcome:?}"
    );
    assert!(outcome.stdout.contains("rule: baseline_growth"));

    candidate["presentation_bypass"] = json!([]);
    fs::write(&bp, candidate.to_string()).unwrap();
    let clean = ratchet::check_repo(repo, &bp, &opts);
    assert_eq!(
        clean.code, 0,
        "R4 introduction: empty classes must pass on a clean tree: {clean:?}"
    );
}

#[test]
fn presentation_bypass_counts_uses_through_reexports_and_module_paths() {
    let dir = common::temp();
    let repo = dir.path();
    fs::create_dir_all(repo.join("src/graph")).unwrap();
    fs::create_dir_all(repo.join("src/desktop")).unwrap();
    fs::write(repo.join("src/lib.rs"), "pub mod desktop; pub mod graph;").unwrap();
    fs::write(repo.join("src/graph/mod.rs"), "pub mod desktop;").unwrap();
    fs::write(repo.join("src/graph/desktop.rs"), "pub struct GraphRef;\npub struct Neighbour;\n").unwrap();
    fs::write(
        repo.join("src/desktop/mod.rs"),
        "pub mod model;\npub mod demo;\npub mod memory;\npub mod own;\n#[cfg(test)]\npub mod check;\nuse crate::graph::desktop::Neighbour as Hidden;\nuse self::own::own;\npub fn local() -> self::own::Own {\n    own();\n    self::own::Own\n}\n",
    )
    .unwrap();
    fs::write(repo.join("src/desktop/model.rs"), "pub use crate::graph::desktop::GraphRef;\n").unwrap();
    fs::write(
        repo.join("src/desktop/demo.rs"),
        "pub fn sample() -> super::model::GraphRef {\n    super::model::GraphRef\n}\npub fn own() -> super::own::Own {\n    super::own::Own\n}\n",
    )
    .unwrap();
    fs::write(repo.join("src/desktop/memory.rs"), "pub fn hidden() -> Option<super::Hidden> {\n    None\n}\n").unwrap();
    fs::write(repo.join("src/desktop/own.rs"), "pub struct Own;\npub fn own() {}\npub fn mk() -> crate::desktop::own::Own {\n    Own\n}\n").unwrap();
    fs::write(
        repo.join("src/desktop/check.rs"),
        "use crate::desktop::model::GraphRef;\npub fn take(_: GraphRef) {}\n",
    )
    .unwrap();
    let row = |file: &str| json!({
        "from": "desktop", "to": "graph", "file": file, "uses": 1, "test_only": false, "owner": "desk-gates"
    });
    let mut baseline = json!({
        "version": 1,
        "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [], "domain_edges": [], "big_files": [],
        "fan_out": {"desktop": ["graph"]},
        "presentation_bypass": [{
            "from": "desktop", "to": "graph", "owners": ["desk-gates"],
            "owner_files": {"desk-gates": ["src/desktop/mod.rs", "src/desktop/model.rs"]},
            "rows": [row("src/desktop/mod.rs"), row("src/desktop/model.rs")]
        }],
        "research_bypass": []
    });
    let bp = repo.join("baseline.json");
    fs::write(&bp, baseline.to_string()).unwrap();
    git_init_and_commit(repo, "a graph type re-exported by desktop::model and reached through module paths");

    let metrics = axiom::slop::edges(repo).expect("measure the re-export fixture");
    let measured = bypass::classify_bypasses(repo, &metrics).expect("classify the re-export fixture");
    let rows: Vec<(String, u64, bool)> = measured
        .presentation
        .get(&("desktop".to_owned(), "graph".to_owned()))
        .into_iter()
        .flatten()
        .map(|(file, row)| (file.clone(), row.uses, row.test_only))
        .collect();
    assert_eq!(
        rows,
        vec![
            ("src/desktop/check.rs".to_owned(), 1, true),
            ("src/desktop/demo.rs".to_owned(), 2, false),
            ("src/desktop/memory.rs".to_owned(), 1, false),
            ("src/desktop/mod.rs".to_owned(), 1, false),
            ("src/desktop/model.rs".to_owned(), 1, false),
        ],
        "AM-178: a graph type reached through desktop::model's re-export or a parent's import must count in the file that names the path"
    );
    assert_eq!(
        measured.presentation.keys().collect::<Vec<_>>(),
        vec![&("desktop".to_owned(), "graph".to_owned())],
        "AM-178: desktop's own items reached through module paths are not bypasses"
    );

    let laundered = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert!(
        laundered.code == 1
            && laundered.stdout.contains("rule: presentation_bypass\n")
            && laundered.stdout.contains("src/desktop/demo.rs")
            && laundered.stdout.contains("src/desktop/memory.rs")
            && laundered.stdout.contains("src/desktop/check.rs")
            && !laundered.stdout.contains("src/desktop/own.rs"),
        "AM-178: uses through a re-export must not hide behind the re-exporting file's row: {laundered:?}"
    );

    let mut test_row = row("src/desktop/check.rs");
    test_row["test_only"] = json!(true);
    let mut demo_row = row("src/desktop/demo.rs");
    demo_row["uses"] = json!(2);
    baseline["presentation_bypass"][0]["owner_files"]["desk-gates"] = json!([
        "src/desktop/check.rs", "src/desktop/demo.rs", "src/desktop/memory.rs", "src/desktop/mod.rs", "src/desktop/model.rs"
    ]);
    baseline["presentation_bypass"][0]["rows"] = json!([
        test_row, demo_row, row("src/desktop/memory.rs"), row("src/desktop/mod.rs"), row("src/desktop/model.rs")
    ]);
    fs::write(&bp, baseline.to_string()).unwrap();
    let allowed = ratchet::check_repo(repo, &bp, &ratchet::CheckOptions::default());
    assert_eq!(
        allowed.code, 0,
        "AM-178: rows that cover every path into graph must pass: {allowed:?}"
    );
}

#[test]
fn presentation_bypass_counts_names_reached_through_glob_imports() {
    let dir = common::temp();
    let repo = dir.path();
    for sub in ["src/memory", "src/graph", "src/desktop/live"] {
        fs::create_dir_all(repo.join(sub)).unwrap();
    }
    fs::write(repo.join("src/lib.rs"), "pub mod desktop; pub mod graph; pub mod memory;").unwrap();
    fs::write(
        repo.join("src/memory/mod.rs"),
        "pub struct Memory;\nimpl Memory {\n    pub fn open() -> Self {\n        Memory\n    }\n}\n",
    )
    .unwrap();
    fs::write(repo.join("src/graph/mod.rs"), "pub struct GraphRef;\n").unwrap();
    fs::write(repo.join("src/desktop/mod.rs"), "pub mod live;\npub mod model;\n").unwrap();
    fs::write(repo.join("src/desktop/model.rs"), "pub use crate::graph::*;\n").unwrap();
    fs::write(
        repo.join("src/desktop/live/mod.rs"),
        "mod mapping;\nuse crate::memory::Memory;\nuse std::collections::*;\npub struct Entry;\npub fn read() -> Vec<Entry> {\n    Vec::new()\n}\n",
    )
    .unwrap();
    fs::write(
        repo.join("src/desktop/live/mapping.rs"),
        concat!(
            "use super::*;\n",
            "pub fn open() -> Memory {\n",
            "    let _ = read();\n",
            "    let _ = Entry;\n",
            "    let _: BTreeMap<u8, u8> = BTreeMap::new();\n",
            "    let _ = String::from(\"x\");\n",
            "    Memory::open()\n",
            "}\n",
            "pub fn graph() -> super::super::model::GraphRef {\n",
            "    super::super::model::GraphRef\n",
            "}\n",
            "pub fn made<T: Default>() -> T {\n",
            "    T::default()\n",
            "}\n",
            "#[cfg(test)]\n",
            "mod tests {\n",
            "    use super::*;\n",
            "    fn opened() {\n",
            "        let _ = Memory::open();\n",
            "        let _ = open();\n",
            "    }\n",
            "}\n",
        ),
    )
    .unwrap();
    git_init_and_commit(repo, "a child module reaches its parent's imports through use super::*");

    let metrics = axiom::slop::edges(repo).expect("measure the glob fixture");
    let measured = bypass::classify_bypasses(repo, &metrics).expect("classify the glob fixture");
    let rows: Vec<(String, String, u64, bool)> = measured
        .presentation
        .iter()
        .flat_map(|((_, to), files)| {
            files
                .iter()
                .map(move |(file, row)| (to.clone(), file.clone(), row.uses, row.test_only))
        })
        .collect();
    assert_eq!(
        rows,
        vec![
            ("graph".to_owned(), "src/desktop/live/mapping.rs".to_owned(), 1, false),
            ("graph".to_owned(), "src/desktop/model.rs".to_owned(), 1, false),
            ("memory".to_owned(), "src/desktop/live/mapping.rs".to_owned(), 3, false),
            ("memory".to_owned(), "src/desktop/live/mod.rs".to_owned(), 1, false),
        ],
        "AM-180: a name a child reaches through use super::* (or a glob re-export) counts in the child; own items, std globs, prelude names and generics do not"
    );

    let direct = bypass::classify_bypasses_with(repo, &metrics, bypass::Reach::DirectOnly)
        .expect("classify the glob fixture direct-only");
    assert_eq!(
        direct.presentation.values().flat_map(|files| files.keys()).collect::<Vec<_>>(),
        vec!["src/desktop/model.rs", "src/desktop/live/mod.rs"],
        "AM-180: the direct-only reach keeps measuring only direct paths"
    );
}
