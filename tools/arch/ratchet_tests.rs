use crate::{bypass, common, git_init_and_commit, ratchet};
use serde_json::json;
use std::collections::BTreeSet;
use std::fs;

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
            {"layer": 1, "name": "workshop", "modules": ["workshop"]},
            {"layer": 2, "name": "research", "modules": ["paper", "research_program"]},
            {"layer": 3, "name": "cli", "modules": ["cli"]}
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
    let mut shrunk = base_row.clone();
    shrunk["presentation_bypass"] = json!([]);
    shrunk["fan_out"] = json!({});
    fs::write(&bp, serde_json::to_string_pretty(&shrunk).unwrap()).unwrap();
    git_init_and_commit(repo, "remove bypass");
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
        "from": "a",
        "to": "b",
        "owners": ["owner-a"],
        "owner_files": {"owner-a": ["src/a/first.rs", "src/a/second.rs"]},
        "method": "seam trait",
        "break_side": "from"
    });
    let shrunk = json!({
        "from": "a",
        "to": "b",
        "owners": ["owner-a", "owner-b"],
        "owner_files": {"owner-a": ["src/a/first.rs"], "owner-b": ["src/a/second.rs"]},
        "method": "seam trait",
        "break_side": "from"
    });
    let active = BTreeSet::from(["src/a/first.rs".to_owned(), "src/a/second.rs".to_owned()]);
    assert_eq!(
        ratchet::tightening_problem(&old_with_of, &shrunk, Some(&active)),
        Some("ruled owner files may only be extended")
    );
    let dropped = json!({
        "from": "a",
        "to": "b",
        "owners": ["owner-a"],
        "method": "seam trait",
        "break_side": "from"
    });
    assert_eq!(
        ratchet::tightening_problem(&old_with_of, &dropped, Some(&active)),
        Some("ruled owner files may only be extended")
    );
    let old_unpartitioned = json!({
        "from": "a",
        "to": "b",
        "owners": ["owner-a"],
        "method": "seam trait",
        "break_side": "from"
    });
    assert_eq!(
        ratchet::tightening_problem(&old_unpartitioned, &shrunk, Some(&active)),
        Some("ruled owner files cannot narrow an unpartitioned owner")
    );
    let uncovered = json!({
        "from": "a",
        "to": "b",
        "owners": ["owner-a"],
        "owner_files": {"owner-a": ["src/a/first.rs"]},
        "method": "seam trait",
        "break_side": "from"
    });
    assert_eq!(
        ratchet::tightening_problem(&old_unpartitioned, &uncovered, Some(&active)),
        Some("owner_files must cover all measured importer files")
    );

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
