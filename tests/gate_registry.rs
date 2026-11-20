use axiom::base::Res;
use axiom::orch::registry::{
    check_change, check_change_at, check_change_trusted, correction_candidates, triage_pattern,
    EvalReceipt, OperatorResolution, TrustedEvidence,
};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};
use syn::visit::{self, Visit};
use tempfile::{tempdir, TempDir};

const REGISTRY: &str = "engine/registry/gates.json";

fn check_fixture_change(repo: &Path, change: &Value) -> Res<()> {
    check_change_at(repo, git(repo, &["rev-parse", "HEAD"]).trim(), change)
}

fn git(repo: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "fixture git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn write(repo: &Path, path: &str, data: &str) {
    let path = repo.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, data).unwrap();
}

fn snapshot(entries: &[Value]) -> Value {
    json!({"version":1,"includes":["tests/desktop-smoke/release-gates.json"],"ci_suites":[],"entries":entries})
}

fn fixture(entries: &[Value]) -> TempDir {
    let dir = tempdir().unwrap();
    let repo = dir.path();
    git(repo, &["init", "-q", "--template="]);
    write(repo, REGISTRY, &snapshot(entries).to_string());
    write(
        repo,
        "tests/desktop-smoke/release-gates.json",
        r#"{"version":1,"budgets":{"frame_p95_ms":8.3}}"#,
    );
    write(
        repo,
        "tests/desktop_architecture.rs",
        "group_tests!(run, shell);\n",
    );
    write(
        repo,
        "src/check.rs",
        "#![allow(dead_code)]\nfn enforce_example() {}\n",
    );
    write(repo, "tests/check.rs", "#[test]\nfn rejects_example() {}\n");
    commit(repo, "registry base");
    dir
}

fn commit(repo: &Path, message: &str) -> String {
    git(repo, &["add", "."]);
    git(
        repo,
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            message,
        ],
    );
    git(repo, &["rev-parse", "HEAD"]).trim().to_owned()
}

fn entry(id: &str, kind: &str, scope: &str, asserts: Value, value: Value) -> Value {
    json!({"id":id,"kind":kind,"scope":[scope],"asserts":asserts,"value":value,
        "why":"Preserve the fixed acceptance criterion.","source":{"file":"tests/check.rs","test":"rejects_example"}})
}

fn quantity(id: &str, scope: &str, bytes: u64) -> Value {
    entry(
        id,
        "prompt_cap",
        scope,
        json!({"quantity":"prompt_bytes","bound":"max"}),
        json!(bytes),
    )
}

fn outcome(result: Res<()>, kind: &str, assertion: &str, ids: &[&str]) {
    assert_eq!(
        result.as_ref().err().map(|e| e.kind.as_str()),
        Some(kind),
        "{assertion}: {result:?}"
    );
    let err = result.unwrap_err();
    for id in ids {
        assert!(
            err.message.contains(id),
            "{assertion}: must identify {id}: {err}"
        );
    }
}

fn conflict(base: Value, candidate: Value, assertion: &str) {
    let dir = fixture(&[base.clone()]);
    outcome(
        check_fixture_change(dir.path(), &json!({"op":"add","entry":candidate})),
        "registry_conflict",
        assertion,
        &[
            base["id"].as_str().unwrap(),
            candidate["id"].as_str().unwrap(),
        ],
    );
}

fn require(id: &str, scope: &str, fact: &str, required: bool) -> Value {
    entry(
        id,
        "gate",
        scope,
        json!({"fact":fact,"requires":required}),
        Value::Null,
    )
}

fn order(id: &str, workflow: &str, before: &str, after: &str) -> Value {
    entry(
        id,
        "gate",
        "src/orch/**",
        json!({"workflow":workflow,"before":before,"after":after}),
        Value::Null,
    )
}

#[test]
fn conflicting_gate_refused() {
    conflict(
        require("allow-child", "src/desktop/**", "child_module", true),
        require("ban-child", "src/desktop/shell.rs", "child_module", false),
        "negative control: conflicting gate refused",
    );
}

#[test]
fn historical_prompt_cap_conflict() {
    conflict(
        quantity("phase7-cap", "engine/agents/dispatcher.md", 9862),
        quantity("phase11-cap", "engine/agents/dispatcher.md", 9000),
        "historical phase caps conflict",
    );
}

#[test]
fn historical_seam_conflict() {
    conflict(
        require("seam-rule", "src/desktop/**", "root_seam_open", false),
        require(
            "root-seam-open",
            "src/desktop/mod.rs",
            "root_seam_open",
            true,
        ),
        "historical seam conflict",
    );
}

#[test]
fn historical_module_verified_order_conflict() {
    conflict(
        order(
            "verified-before-tests",
            "module_verified",
            "mark_verified",
            "run_tests",
        ),
        order(
            "tests-before-verified",
            "module_verified",
            "run_tests",
            "mark_verified",
        ),
        "historical module verified order conflict",
    );
}

#[test]
fn historical_guard_reuse_conflict() {
    conflict(
        require(
            "guard-refuses-reuse",
            "src/orch/**",
            "reuse_verified_accept",
            false,
        ),
        require(
            "test-exercises-reuse",
            "src/orch/validation.rs",
            "reuse_verified_accept",
            true,
        ),
        "historical guard versus reuse test conflict",
    );
}

#[test]
fn historical_lock_order_conflict() {
    conflict(
        order("contract-store-first", "lock_order", "store", "claims"),
        order("observed-claims-first", "lock_order", "claims", "store"),
        "historical lock order conflict",
    );
}

#[test]
fn ruling_resolves_only_named_pair_from_base() {
    let base = require("seam-ban", "src/desktop/**", "seam_open", false);
    let candidate = require("seam-open", "src/desktop/mod.rs", "seam_open", true);
    let mut ruling = entry(
        "owner-ruling",
        "ruling",
        "src/desktop/mod.rs",
        json!("Allow the root seam."),
        Value::Null,
    );
    ruling["resolves"] = json!([["seam-ban", "seam-open"]]);
    let repo = fixture(&[base.clone(), ruling.clone()]);
    let result = check_fixture_change(repo.path(), &json!({"op":"add","entry":candidate}));
    assert!(
        result.is_ok(),
        "matching committed ruling should resolve the pair: {result:?}"
    );
    let mut wider = candidate.clone();
    wider["scope"] = json!(["src/desktop/**"]);
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"add","entry":wider})),
        "registry_conflict",
        "narrow ruling cannot authorize a wide conflict",
        &["seam-ban", "seam-open"],
    );
    let no_ruling = fixture(&[base.clone()]);
    write(
        no_ruling.path(),
        REGISTRY,
        &snapshot(&[base, ruling]).to_string(),
    );
    outcome(
        check_fixture_change(no_ruling.path(), &json!({"op":"add","entry":candidate})),
        "registry_conflict",
        "worktree ruling cannot authorize itself",
        &["seam-ban", "seam-open"],
    );
}

#[test]
fn duplicate_quantity_detected() {
    conflict(
        quantity("one-source", "engine/DISPATCH.md", 2824),
        quantity("duplicate-source", "engine/DISPATCH.md", 2824),
        "duplicate quantity has two sources of truth",
    );
}

#[test]
fn disjoint_scopes_are_independent() {
    let repo = fixture(&[quantity("one", "engine/agents/dispatcher.md", 9862)]);
    let result = check_fixture_change(
        repo.path(),
        &json!({"op":"add","entry":quantity("two", "engine/DISPATCH.md", 2824)}),
    );
    assert!(
        result.is_ok(),
        "a different prompt can have a different cap: {result:?}"
    );
}

fn self_loosen() {
    let scope = "engine/DISPATCH.md";
    let repo = fixture(&[quantity("dispatch", scope, 2824)]);
    let proposed = quantity("dispatch", scope, 4000);
    write(
        repo.path(),
        REGISTRY,
        &snapshot(&[proposed.clone()]).to_string(),
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"change","entry":proposed})),
        "registry_conflict",
        "base cap cannot be raised by its candidate",
        &["dispatch"],
    );
    outcome(
        check_fixture_change(
            repo.path(),
            &json!({"op":"remove","entry":{"id":"dispatch"}}),
        ),
        "registry_conflict",
        "base cap cannot be deleted by its candidate",
        &["dispatch"],
    );
    let tightened = check_fixture_change(
        repo.path(),
        &json!({"op":"change","entry":quantity("dispatch",scope,2800)}),
    );
    assert!(tightened.is_ok(), "tightening is allowed: {tightened:?}");
}

#[test]
fn change_cannot_loosen_own_gate() {
    self_loosen();
}

#[test]
fn change_loosening_its_own_gate_refused() {
    self_loosen();
}

#[test]
fn added_ignore_attribute_refused_without_ruling() {
    let repo = fixture(&[]);
    write(
        repo.path(),
        "tests/check.rs",
        "#[test]\n#[ignore = \"weaken\"]\nfn rejects_example() {}\n",
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "added ignore cannot disable acceptance",
        &["tests/check.rs"],
    );
    write(
        repo.path(),
        "tests/check.rs",
        "#[test]\nfn rejects_example() {}\n",
    );
    write(
        repo.path(),
        "tests/desktop_architecture.rs",
        "group_tests!(run: \"skip\", shell);\n",
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "added desktop group skip cannot disable acceptance",
        &["tests/desktop_architecture.rs"],
    );
}

#[test]
fn deleting_registered_test_source_refused_even_with_ruling() {
    let path = "tests/desktop_architecture.rs";
    let mut gate = entry("desktop.run", "gate", path, json!("Test run."), Value::Null);
    gate["source"] = json!({"file":path,"test":"run::violations"});
    gate["unskippable"] = json!(true);
    let mut ruling = entry(
        "permit-skip",
        "ruling",
        path,
        json!("Scoped skip."),
        Value::Null,
    );
    ruling["resolves"] = json!([["added ignore or group skip", path]]);
    let repo = fixture(&[gate, ruling]);
    fs::remove_file(repo.path().join(path)).unwrap();
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "unskippable source deletion must be refused even with a ruling",
        &[path],
    );
}

#[test]
fn removing_desktop_group_refused_by_identity() {
    let repo = fixture(&[]);
    let path = "tests/desktop_architecture.rs";
    write(repo.path(), path, "group_tests!(other, shell);\n");
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "replacing a desktop group loses its original acceptance test",
        &[path, "run"],
    );
    let mut ruling = entry(
        "permit-skip",
        "ruling",
        path,
        json!("Scoped skip."),
        Value::Null,
    );
    ruling["resolves"] = json!([["added ignore or group skip", path]]);
    let repo = fixture(&[ruling.clone()]);
    write(repo.path(), path, "group_tests!(other, shell);\n");
    let result = check_fixture_change(repo.path(), &json!({"op":"diff"}));
    assert!(
        result.is_ok(),
        "scoped base ruling permits removal of an ordinary group: {result:?}"
    );

    let mut gate = entry("desktop.run", "gate", path, json!("Test run."), Value::Null);
    gate["source"] = json!({"file":path,"test":"run::violations"});
    gate["unskippable"] = json!(true);
    let repo = fixture(&[gate, ruling]);
    write(repo.path(), path, "group_tests!(other, shell);\n");
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "a ruling cannot remove an unskippable group",
        &[path, "run"],
    );
}

#[test]
fn deleting_test_function_refused_by_identity() {
    let repo = fixture(&[]);
    let path = "tests/check.rs";
    write(repo.path(), path, "#[test]\nfn replacement() {}\n");
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "replacing a test function loses its original acceptance test",
        &[path, "rejects_example"],
    );
}

#[test]
fn disabling_test_with_cfg_needs_base_ruling() {
    let repo = fixture(&[]);
    let path = "tests/check.rs";
    write(
        repo.path(),
        path,
        "#![cfg(any())]\n#[test]\nfn rejects_example() {}\n",
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "adding cfg to a test source can disable every test",
        &[path, "rejects_example"],
    );
}

#[test]
fn enabling_operator_preapproval_needs_base_ruling() {
    let mut gate = entry(
        "publish",
        "operator_gate",
        "module:release",
        json!("Require approval."),
        Value::Null,
    );
    let repo = fixture(&[gate.clone()]);
    gate["preapproved_on_green_both"] = json!(true);
    write(repo.path(), REGISTRY, &snapshot(&[gate]).to_string());
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "candidate cannot grant itself operator preapproval",
        &["publish"],
    );
}

#[test]
fn demoting_enforcement_level_needs_base_ruling() {
    let mut gate = rule();
    gate["level"] = json!("architecture");
    let repo = fixture(&[gate.clone()]);
    gate["level"] = json!("prose");
    gate["higher_levels_rejected"] =
        json!({"architecture":"reason","type":"reason","lint":"reason","runtime":"reason"});
    gate["failure_example"] = json!("An unenforced rule.");
    write(repo.path(), REGISTRY, &snapshot(&[gate]).to_string());
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "candidate cannot demote architecture enforcement to prose",
        &["example"],
    );
}

#[test]
fn windows_exception_cannot_self_authorize() {
    let repo = fixture(&[]);
    let mut candidate = snapshot(&[]);
    candidate["windows_only"] =
        json!([{"id":"new-exception","path":"tests/check.rs","why":"skip Linux"}]);
    candidate["windows_only_owner_signoff"] = json!({"approved":true});
    write(repo.path(), REGISTRY, &candidate.to_string());
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "candidate Windows exception requires authority from the base",
        &["windows_only"],
    );
}

#[test]
fn removing_prose_policy_needs_base_ruling() {
    let repo = fixture(&[]);
    let mut manifest = snapshot(&[]);
    manifest["prose_lint"] = json!({"filler_phrases":[{"phrase":"In order to","fix":"To"}]});
    write(repo.path(), REGISTRY, &manifest.to_string());
    commit(repo.path(), "prose policy");
    manifest["prose_lint"]["filler_phrases"] = json!([]);
    write(repo.path(), REGISTRY, &manifest.to_string());
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "candidate cannot empty base prose rules",
        &["prose_lint"],
    );
}

#[test]
fn committed_candidate_cannot_be_its_own_base() {
    let path = "engine/DISPATCH.md";
    let repo = fixture(&[quantity("dispatch", path, 100)]);
    let base = git(repo.path(), &["rev-parse", "HEAD"]);
    let loosened = quantity("dispatch", path, 200);
    let added = quantity("duplicate-dispatch", path, 100);
    let mut ruling = entry(
        "self-ruling", "ruling", path, json!("Accept candidate edits."), Value::Null,
    );
    ruling["resolves"] = json!([["dispatch", "remove"], ["dispatch", "duplicate-dispatch"]]);
    write(
        repo.path(),
        REGISTRY,
        &snapshot(&[loosened.clone(), ruling]).to_string(),
    );
    commit(repo.path(), "loosen prompt gate");
    outcome(
        check_change(repo.path(), &json!({"op":"diff"})),
        "registry_base",
        "committed diff requires an explicit attempt base",
        &["base"],
    );
    outcome(
        check_change(repo.path(), &json!({"op":"change","entry":loosened})),
        "registry_base",
        "committed change requires an explicit attempt base",
        &["base"],
    );
    outcome(
        check_change_at(repo.path(), base.trim(), &json!({"op":"diff"})),
        "registry_conflict",
        "original attempt base still refuses the committed loosened gate",
        &["dispatch"],
    );

    let add = json!({"op":"add","entry":added});
    let remove = json!({"op":"remove","entry":{"id":"dispatch"}});
    let operations = [
        add.clone(),
        remove.clone(),
        json!({"op":"release"}),
        json!({"op":"operator_action","id":"publish"}),
    ];
    let results = operations.map(|change| {
        check_change(repo.path(), &change).err().map(|err| err.kind)
    });
    assert_eq!(
        results,
        [(); 4].map(|()| Some("registry_base".to_owned())),
        "committed self-rulings cannot authorize base-dependent add, remove, release or operator_action"
    );
    for (change, other) in [(add, "duplicate-dispatch"), (remove, "remove")] {
        outcome(
            check_change_at(repo.path(), base.trim(), &change),
            "registry_conflict",
            "the original attempt base has no ruling for this add or remove",
            &["dispatch", other],
        );
    }
}

const PACKAGE: &str = "[package]\nname = 'fixture'\nversion = '0.1.0'\nedition = '2021'\n";

#[test]
fn manifest_cannot_disable_unskippable_cargo_targets() {
    let mut gate = entry(
        "architecture", "gate", "tests/check.rs", json!("Run architecture tests."), Value::Null,
    );
    gate["unskippable"] = json!(true);
    let mut ruling = entry(
        "manifest-ruling", "ruling", "Cargo.toml",
        json!("Allow ordinary test settings to change."), Value::Null,
    );
    ruling["resolves"] = json!([["Cargo test targets", "Cargo.toml"]]);
    let manifest = "Cargo.toml";
    let blocked_suffixes = [
        ("", "\nautotests = false\n"),
        ("", "\n'autotests' = false\n"),
        ("", "\n[[test]]\nname = 'check'\ntest = false\n"),
        ("", "\n[[test]]\nname = 'check'\nharness = false\n"),
        ("", "\n[[test]]\nname = 'check'\nrequired-features = [\n  'disabled',\n]\n"),
        ("", "\n[[\"te\\u0073t\"]]\nname = 'check'\ntest = false\n"),
        ("", "\n[[test]]\nname = '''\ncheck'''\ntest = false\n"),
        ("\n[[test]]\nname = 'check'\n", "\n[[test]]\nname = 'check'\npath = 'tests/other.rs'\n"),
        ("\n[[test]]\nname = 'other'\n", "\n[[test]]\nname = 'other'\npath = './tests/check.rs'\n"),
    ];
    let blocked_manifests = blocked_suffixes
        .map(|(before, after)| (format!("{PACKAGE}{before}"), format!("{PACKAGE}{after}")));
    let extra = [
        (PACKAGE.to_owned(), format!("test = [{{name='check', test=false}}]\n{PACKAGE}")),
        (PACKAGE.to_owned(), "package = { name='fixture', version='0.1.0', edition='2021', autotests=false }\n".to_owned()),
        (PACKAGE.to_owned(), "package.name='fixture'\npackage.version='0.1.0'\npackage.edition='2021'\npackage.'autotests'=false\n".to_owned()),
    ];
    for (before, after) in blocked_manifests.into_iter().chain(extra) {
        let repo = fixture(&[gate.clone(), ruling.clone()]);
        write(repo.path(), manifest, &before);
        let base = commit(repo.path(), "manifest base");
        write(repo.path(), manifest, &after);
        outcome(
            check_change_at(repo.path(), &base, &json!({"op":"diff"})),
            "registry_conflict",
            &format!("unskippable test cannot be disabled via Cargo manifest {after:?}"),
            &[manifest, "unskippable"],
        );
    }
}

#[test]
fn desktop_smoke_manifest_cannot_disable_unskippable_cargo_target() {
    let source = "tests/desktop-smoke/tests/check/main.rs";
    let mut gate = entry(
        "desktop-smoke-check", "gate", source, json!("Run desktop checks."), Value::Null,
    );
    gate["source"]["file"] = json!(source);
    gate["unskippable"] = json!(true);
    let repo = fixture(&[gate]);
    let manifest = "tests/desktop-smoke/Cargo.toml";
    write(repo.path(), manifest, PACKAGE);
    write(repo.path(), source, "#[test]\nfn rejects_example() {}\n");
    let base = commit(repo.path(), "desktop-smoke manifest");
    write(
        repo.path(),
        manifest,
        &format!("{PACKAGE}\n[[test]]\nname = 'check'\ntest = false\n"),
    );
    commit(repo.path(), "disable desktop-smoke test target");
    outcome(
        check_change_at(repo.path(), &base, &json!({"op":"diff"})),
        "registry_conflict",
        "unskippable desktop-smoke test target cannot be disabled via its manifest",
        &[manifest, "unskippable"],
    );
}

fn cargo_selection_fixture(suite: &str) -> TempDir {
    let source = format!("{suite}tests/check.rs");
    let mut gate = entry(
        "cargo-selection", "gate", &source, json!("Run the registered test."), Value::Null,
    );
    gate["source"]["file"] = json!(source);
    gate["unskippable"] = json!(true);
    let manifest = format!("{suite}Cargo.toml");
    let mut ruling = entry(
        "cargo-selection-ruling", "ruling", &manifest,
        json!("Allow ordinary test settings to change."), Value::Null,
    );
    ruling["resolves"] = json!([["Cargo test targets", manifest]]);
    let repo = fixture(&[gate, ruling]);
    write(repo.path(), &source, "#[test]\nfn rejects_example() {}\n");
    write(repo.path(), &format!("{suite}stub/Cargo.toml"), &PACKAGE.replace("fixture", "stub"));
    write(repo.path(), &format!("{suite}stub/src/lib.rs"), "");
    repo
}

#[test]
fn root_workspace_selection_cannot_skip_unskippable_tests() {
    let repo = cargo_selection_fixture("");
    let manifest = "Cargo.toml";
    write(repo.path(), manifest, &format!("{PACKAGE}\n[workspace]\n"));
    let base = commit(repo.path(), "root Cargo suite");
    for candidate in [
        format!("{PACKAGE}\n[workspace]\nmembers = ['stub']\ndefault-members = ['stub']\n"),
        format!("{PACKAGE}\n[workspace]\nmembers = ['stub']\n"),
        format!("{PACKAGE}\n[workspace]\n'exclude' = ['stub']\n"),
        format!("{PACKAGE}\nworkspace = 'stub'\n"),
        format!("workspace.\"default-members\" = ['stub']\nworkspace.members = ['stub']\n{PACKAGE}"),
        format!("workspace = {{ members = ['stub'], 'default-members' = ['stub'] }}\n{PACKAGE}"),
        PACKAGE.to_owned(),
    ] {
        write(repo.path(), manifest, &candidate);
        outcome(
            check_change_at(repo.path(), &base, &json!({"op":"diff"})),
            "registry_conflict",
            &format!("root workspace selection cannot skip unskippable tests {candidate:?}"),
            &[manifest, "unskippable"],
        );
    }
}

#[test]
fn desktop_smoke_workspace_selection_cannot_skip_unskippable_tests() {
    let suite = "tests/desktop-smoke/";
    let repo = cargo_selection_fixture(suite);
    let manifest = "tests/desktop-smoke/Cargo.toml";
    let workspace = format!("{PACKAGE}\n[workspace]\n");
    write(repo.path(), manifest, &workspace);
    let base = commit(repo.path(), "desktop-smoke Cargo suite");
    write(
        repo.path(),
        manifest,
        &format!("{workspace}members = ['stub']\ndefault-members = ['stub']\n"),
    );
    commit(repo.path(), "change desktop-smoke workspace selection");
    outcome(
        check_change_at(repo.path(), &base, &json!({"op":"diff"})),
        "registry_conflict",
        "desktop-smoke default-members cannot replace its unskippable suite",
        &[manifest, "unskippable"],
    );
}

#[test]
fn inherited_edition_cannot_hide_unskippable_auto_discovered_tests() {
    let repo = cargo_selection_fixture("");
    let manifest = "Cargo.toml";
    let base_manifest = "workspace = { package = { edition = '2015' } }\n[package]\nname = 'fixture'\nversion = '0.1.0'\nedition = { workspace = true }\n";
    write(repo.path(), manifest, base_manifest);
    let base = commit(repo.path(), "suite inherits edition with automatic test discovery");
    write(repo.path(), "tests/other.rs", "#[test]\nfn another_check() {}\n");
    write(
        repo.path(),
        manifest,
        &format!("{base_manifest}\n[[test]]\nname = 'other'\n"),
    );
    outcome(
        check_change_at(repo.path(), &base, &json!({"op":"diff"})),
        "registry_conflict",
        "edition 2015 implicit discovery cannot be disabled by an unrelated explicit test",
        &[manifest, "unskippable"],
    );
}

#[test]
fn cargo_configs_at_suite_roots_and_ancestors_cannot_skip_unskippable_tests() {
    let runner = "[target.'cfg(all())']\nrunner = ['./test-runner']\n";
    for (suite, dirs) in [
        ("", &[".cargo"][..]),
        ("tests/desktop-smoke/", &[".cargo", "tests/.cargo", "tests/desktop-smoke/.cargo"][..]),
    ] {
        for dir in dirs {
            for filename in ["config", "config.toml"] {
                let path = format!("{dir}/{filename}");
                let mut gate = entry(
                    "cargo-runner", "gate", "tests/check.rs", json!("Run the registered test."), Value::Null,
                );
                let source = format!("{suite}tests/check.rs");
                gate["source"]["file"] = json!(source);
                gate["unskippable"] = json!(true);
                let mut ruling = entry(
                    "runner-ruling", "ruling", &path, json!("Allow ordinary Cargo config edits."), Value::Null,
                );
                ruling["resolves"] = json!([["Cargo test targets", path]]);
                let repo = fixture(&[gate, ruling]);
                write(repo.path(), &source, "#[test]\nfn rejects_example() {}\n");
                write(repo.path(), &format!("{suite}Cargo.toml"), PACKAGE);
                let base = commit(repo.path(), "Cargo suite without a runner override");
                write(repo.path(), &path, runner);
                outcome(
                    check_change_at(repo.path(), &base, &json!({"op":"diff"})),
                    "registry_conflict",
                    &format!("Cargo config {path} cannot override execution of {suite}unskippable tests"),
                    &[&path, "unskippable"],
                );
            }
        }
    }
}

#[test]
fn ignored_cargo_config_cannot_skip_unskippable_tests() {
    let repo = cargo_selection_fixture("");
    let path = ".cargo/config.toml";
    write(repo.path(), ".gitignore", &format!("/{path}\n"));
    let base = commit(repo.path(), "root suite ignores local Cargo config");
    write(repo.path(), path, "[target.'cfg(all())']\nrunner = ['./test-runner']\n");
    outcome(
        check_change_at(repo.path(), &base, &json!({"op":"diff"})),
        "registry_conflict",
        "Cargo can load a local runner even when Git ignores it",
        &[path, "unskippable"],
    );
}

#[test]
fn ordinary_cargo_config_changes_follow_the_scoped_base_ruling() {
    let path = ".cargo/config";
    let rejected = fixture(&[]);
    let base = commit_with_cargo_config(rejected.path(), path);
    fs::remove_file(rejected.path().join(path)).unwrap();
    outcome(
        check_change_at(rejected.path(), &base, &json!({"op":"diff"})),
        "registry_conflict",
        "removing ordinary Cargo config requires a scoped base ruling",
        &[path, "scoped ruling"],
    );

    let mut ruling = entry(
        "config-ruling", "ruling", path, json!("Allow ordinary Cargo config edits."), Value::Null,
    );
    ruling["resolves"] = json!([["Cargo test targets", path]]);
    let allowed = fixture(&[ruling]);
    let base = commit_with_cargo_config(allowed.path(), path);
    write(allowed.path(), path, "[build]\ntarget-dir = 'new-target'\n");
    let result = check_change_at(allowed.path(), &base, &json!({"op":"diff"}));
    assert!(result.is_ok(), "a scoped base ruling may govern ordinary Cargo config: {result:?}");
}

fn commit_with_cargo_config(repo: &Path, path: &str) -> String {
    write(repo, path, "[build]\ntarget-dir = 'target'\n");
    commit(repo, "base with ordinary Cargo config")
}

#[test]
fn manifest_test_settings_need_a_scoped_base_ruling() {
    let repo = fixture(&[]);
    let manifest = "Cargo.toml";
    write(repo.path(), manifest, PACKAGE);
    let base = commit(repo.path(), "ordinary manifest");
    write(repo.path(), manifest, &format!("{PACKAGE}\n[[test]]\nname = 'check'\ntest = false\n"));
    outcome(
        check_change_at(repo.path(), &base, &json!({"op":"diff"})),
        "registry_conflict",
        "changing a Cargo test target requires a scoped base ruling",
        &[manifest, "scoped ruling"],
    );

    let unrelated = format!(
        "{PACKAGE}\ndescription = '''\n[[test]]\nautotests = false\n'''\n# [[test]]\n"
    );
    write(repo.path(), manifest, &unrelated);
    let result = check_change_at(repo.path(), &base, &json!({"op":"diff"}));
    assert!(result.is_ok(), "comments and package description do not change Cargo test settings: {result:?}");

    let mut ruling = entry(
        "manifest-ruling", "ruling", manifest, json!("Allow changes to ordinary test settings."), Value::Null,
    );
    ruling["resolves"] = json!([["Cargo test targets", manifest]]);
    let ruled = fixture(&[ruling]);
    write(ruled.path(), manifest, PACKAGE);
    let base = commit(ruled.path(), "ordinary manifest with scoped ruling");
    write(ruled.path(), manifest, &format!("{PACKAGE}\n[[test]]\nname = 'check'\ntest = false\n"));
    let result = check_change_at(ruled.path(), &base, &json!({"op":"diff"}));
    assert!(result.is_ok(), "a scoped base ruling may govern an ordinary Cargo target: {result:?}");
}

#[test]
fn manifest_read_failure_is_refused() {
    let repo = fixture(&[]);
    let manifest = "Cargo.toml";
    write(repo.path(), manifest, PACKAGE);
    let base = commit(repo.path(), "readable manifest");
    fs::remove_file(repo.path().join(manifest)).unwrap();
    fs::create_dir(repo.path().join(manifest)).unwrap();
    outcome(
        check_change_at(repo.path(), &base, &json!({"op":"diff"})),
        "registry_invalid",
        "an unreadable Cargo manifest must fail closed",
        &[manifest],
    );
}

#[test]
fn engine_installs_registry_assets_and_release_preapproval() {
    let home = tempdir().unwrap();
    let engine = axiom::engine::plugin_dir(home.path()).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("engine");
    for path in [
        "pstack-map/registry.toml",
        "registry/ask-by-default.toml",
        "registry/bugbot-patterns.toml",
        "registry/failure-actions.json",
        "registry/gates.json",
    ] {
        let expected = fs::read(source.join(path)).unwrap();
        assert!(
            fs::read(engine.join(path)).is_ok_and(|actual| actual == expected),
            "the engine installer must ship registry asset {path}"
        );
    }
    let installed: Value = serde_json::from_slice(&fs::read(engine.join("registry/gates.json")).unwrap()).unwrap();
    assert!(
        installed["entries"].as_array().unwrap().iter().any(|row| {
            row["id"] == "release.publish"
                && row["kind"] == "operator_gate"
                && row["scope"] == json!(["module:release"])
                && row["preapproved_on_green_both"] == true
        }),
        "PM-22 release preapproval must ship as a conditional release-scoped gate",
    );
}

#[test]
fn png_threshold_change_refused_without_ruling() {
    let repo = fixture(&[]);
    write(
        repo.path(),
        "tests/desktop-smoke/release-gates.json",
        r#"{"version":1,"budgets":{"frame_p95_ms":10}}"#,
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "base thresholds cannot be edited without a ruling",
        &["release-gates.json"],
    );
}

fn rule() -> Value {
    let mut rule = entry(
        "example",
        "rule",
        "src/check.rs",
        json!("Reject the known error."),
        Value::Null,
    );
    rule["level"] = json!("lint");
    rule["higher_levels_rejected"] = json!({"architecture":"The module edge is valid.","type":"The same type allows both values."});
    rule["enforced_by"] = json!({"file":"src/check.rs","test":"tests/check.rs::rejects_example"});
    rule["failed_on"] = json!([{"unit":"old-example"}]);
    rule
}

fn refuse_rule(rule: Value, message: &str, field: &str) {
    let repo = fixture(&[]);
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"add","entry":rule})),
        "registry_invalid",
        message,
        &[field],
    );
}

#[test]
fn rule_without_enforcer_refused() {
    let mut item = rule();
    item["enforced_by"] = Value::Null;
    refuse_rule(item, "rule must name its enforcer", "enforced_by");
    let mut docs = rule();
    docs["enforced_by"]["file"] = json!("engine/agents/dispatcher.md");
    refuse_rule(
        docs,
        "docs alone do not enforce a structural rule",
        "enforced_by",
    );
}

#[test]
fn rule_without_past_failure_refused() {
    let mut item = rule();
    item["failed_on"] = json!([]);
    refuse_rule(item, "rule needs a recorded failure", "failed_on");
}

#[test]
fn rule_without_higher_level_reason_refused() {
    let mut item = rule();
    item["higher_levels_rejected"] = json!({"architecture":"No invalid edges."});
    refuse_rule(
        item,
        "lint rule must explain rejecting both higher levels",
        "higher_levels_rejected",
    );
}

fn prose_rule() -> Value {
    let mut item = rule();
    item["level"] = json!("prose");
    item["higher_levels_rejected"] = json!({"architecture":"No boundary.","type":"Legal inputs.","lint":"Intent not in syntax.","runtime":"Intent not observable."});
    item["failure_example"] = json!("The example omitted the context needed to make the decision.");
    item
}

#[test]
fn judgment_rule_longer_than_one_sentence_refused() {
    let mut item = prose_rule();
    item["asserts"] = json!("Make a judgment. Then add another sentence.");
    refuse_rule(item, "judgment-only rule is one sentence", "asserts");
    let mut item = prose_rule();
    item["asserts"] = json!(format!("{}criterion.", "generic ".repeat(30)));
    refuse_rule(
        item,
        "judgment-only rule is at most thirty words",
        "asserts",
    );
}

#[test]
fn doc_level_rule_with_two_occurrences_fails() {
    let mut item = prose_rule();
    item["failed_on"] = json!([{"unit":"one"},{"unit":"two"}]);
    refuse_rule(
        item,
        "repeated prose rule must move up the enforcement ladder",
        "prose",
    );
}

#[test]
fn ruling_citing_missing_principle_refused() {
    let repo = fixture(&[]);
    let mut ruling = entry(
        "unfounded",
        "ruling",
        "src/check.rs",
        json!("Keep the baseline."),
        Value::Null,
    );
    ruling["pstack_source"] = json!("skills/no-such-principle/SKILL.md");
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"add","entry":ruling})),
        "registry_invalid",
        "missing vendored principle cannot justify a ruling",
        &["pstack_source"],
    );
}

#[test]
fn engine_prompt_change_without_eval_record_refused() {
    let repo = fixture(&[]);
    write(repo.path(), "engine/agents/example.md", "changed prompt");
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "engine prompt edits need an eval record",
        &["eval", "engine/agents/example.md"],
    );
}

#[test]
fn module_mixing_engine_prompts_and_product_paths_refused() {
    let repo = fixture(&[]);
    outcome(
        check_change(
            repo.path(),
            &json!({"op":"module_paths","paths":["engine/agents/**", "src/orch/**"]}),
        ),
        "registry_conflict",
        "product and prompt edits are separate review units",
        &["engine/agents/**", "src/orch/**"],
    );
}

#[test]
fn candidate_cannot_supply_operator_approval() {
    let mut gate = entry(
        "publish",
        "operator_gate",
        "module:release",
        json!("Require approval to publish."),
        Value::Null,
    );
    gate["preapproved_on_green_both"] = json!(true);
    let repo = fixture(&[gate]);
    for evidence in [
        json!({}),
        json!({"resolved":true}),
        json!({"passed_both_on_same_tree":true}),
    ] {
        let mut change = evidence;
        change["op"] = json!("operator_action");
        change["id"] = json!("publish");
        outcome(
            check_fixture_change(repo.path(), &change),
            "registry_conflict",
            "operator evidence supplied by the candidate cannot authorize publish",
            &["publish", "trusted operator resolution"],
        );
    }
}

#[test]
fn candidate_cannot_supply_prompt_eval_receipt() {
    let repo = fixture(&[]);
    let path = "engine/agents/example.md";
    write(repo.path(), path, "changed prompt");
    outcome(
        check_fixture_change(
            repo.path(),
            &json!({"op":"diff","eval":{
                "frozen_task":"candidate-task","neutral_labels":true,"read_graph":["candidate transcript"]
            }}),
        ),
        "registry_conflict",
        "prompt edit requires eval evidence outside the candidate payload",
        &[path, "eval"],
    );
}

#[test]
fn live_legacy_entry_blocks_release() {
    let mut legacy = entry(
        "old-api",
        "legacy_api",
        "src/check.rs",
        json!("Remove old API."),
        Value::Null,
    );
    legacy["deleting_module"] = json!("desk-gates");
    let repo = fixture(&[legacy]);
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"release"})),
        "registry_conflict",
        "release must not retain a registered legacy API",
        &["old-api", "desk-gates"],
    );
}

#[test]
fn removing_live_legacy_entry_refused_by_direct_and_diff_checks() {
    let mut legacy = entry(
        "old-api",
        "legacy_api",
        "src/**",
        json!("Remove old API."),
        Value::Null,
    );
    legacy["deleting_module"] = json!("desk-gates");
    legacy["legacy_symbols"] = json!(["enforce_example"]);
    let repo = fixture(&[legacy]);
    write(repo.path(), REGISTRY, &snapshot(&[]).to_string());
    let remove = json!({"op":"remove","entry":{"id":"old-api"}});
    let diff = json!({"op":"diff"});
    let errors = [&remove, &diff].map(|change| check_fixture_change(repo.path(), change).is_err());
    assert_eq!(
        errors,
        [true, true],
        "registry removal cannot hide a live legacy API"
    );
    write(repo.path(), "src/check.rs", "fn new_api() {}\n");
    for change in [&remove, &diff] {
        let result = check_fixture_change(repo.path(), change);
        assert!(
            result.is_ok(),
            "removed legacy API may be unregistered: {result:?}"
        );
    }
}

#[test]
fn committed_registry_validates_through_production_parser() {
    outcome(
        check_fixture_change(root(), &json!({"op":"release"})),
        "registry_conflict",
        "committed registry validates before its release guard reports the live API",
        &["legacy.council-cap-fields", "desk-gates"],
    );
}

fn manifest() -> Value {
    let data = fs::read_to_string(root().join(REGISTRY));
    assert!(
        data.is_ok(),
        "registry must exist and describe the acceptance gates: {data:?}"
    );
    let parsed = serde_json::from_str(&data.unwrap());
    assert!(parsed.is_ok(), "registry must parse as JSON: {parsed:?}");
    parsed.unwrap()
}

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn moving_ignore_to_another_test_is_not_a_net_zero_change() {
    let repo = fixture(&[]);
    let path = "tests/check.rs";
    write(
        repo.path(),
        path,
        "#[test]\n#[ignore]\nfn old_test() {}\n#[test]\nfn live_test() {}\n",
    );
    git(repo.path(), &["add", "."]);
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "old ignore",
        ],
    );
    write(
        repo.path(),
        path,
        "#[test]\nfn old_test() {}\n#[test]\n#[ignore]\nfn live_test() {}\n",
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "moving an ignore disables a different test",
        &[path],
    );
}

#[test]
fn moving_desktop_skip_to_another_group_is_not_a_net_zero_change() {
    let repo = fixture(&[]);
    let path = "tests/desktop_architecture.rs";
    write(repo.path(), path, "group_tests!(run: \"old\", shell);\n");
    git(repo.path(), &["add", "."]);
    git(
        repo.path(),
        &[
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "old skip",
        ],
    );
    write(repo.path(), path, "group_tests!(run, shell: \"new\");\n");
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "moving a skip disables a different architecture group",
        &[path],
    );
}

fn entries(manifest: &Value) -> &[Value] {
    manifest["entries"].as_array().unwrap()
}

#[derive(Default)]
struct FailureCalls {
    literal: BTreeSet<String>,
    dynamic: usize,
}

impl<'ast> Visit<'ast> for FailureCalls {
    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(path) = call.func.as_ref() {
            let mut names = path.path.segments.iter().rev().map(|s| &s.ident);
            if names.next().is_some_and(|s| s == "new")
                && names.next().is_some_and(|s| s == "Failure")
            {
                if let Some(syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(kind),
                    ..
                })) = call.args.first()
                {
                    self.literal.insert(kind.value());
                } else {
                    self.dynamic += 1;
                }
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        if let Ok(args) = mac.parse_body_with(
            syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated,
        ) {
            for arg in &args {
                self.visit_expr(arg);
            }
        }
    }
}

#[test]
fn every_failure_kind_has_actionable_message() {
    let inventory_path = root().join("engine/registry/failure-actions.json");
    assert!(
        inventory_path.is_file(),
        "register Failure recovery actions and nonliteral sources"
    );
    let inventory: Value =
        serde_json::from_str(&fs::read_to_string(inventory_path).unwrap()).unwrap();
    assert_eq!(inventory["version"], 1, "versioned Failure inventory");
    let mut literals = BTreeSet::new();
    let mut dynamics = BTreeMap::new();
    for file in git(root(), &["ls-files", "--", "src"])
        .lines()
        .filter(|p| p.ends_with(".rs"))
    {
        let source = fs::read_to_string(root().join(file)).unwrap();
        if !source.contains("Failure") {
            continue;
        }
        let mut calls = FailureCalls::default();
        calls.visit_file(
            &syn::parse_file(&source).unwrap_or_else(|err| panic!("parse {file}: {err}")),
        );
        literals.extend(calls.literal);
        if calls.dynamic > 0 {
            dynamics.insert(file.to_owned(), calls.dynamic);
        }
    }
    assert!(
        !literals.is_empty(),
        "scan must find real Failure constructors"
    );
    let dynamic = inventory["dynamic"].as_object().unwrap();
    let registered: BTreeMap<_, _> = dynamic
        .iter()
        .map(|(site, row)| (site.clone(), row["calls"].as_u64().unwrap() as usize))
        .collect();
    assert_eq!(
        registered, dynamics,
        "enumerate the kinds at every nonliteral Failure source"
    );
    for (site, row) in dynamic {
        let kinds = row["kinds"].as_array().unwrap();
        assert!(
            !kinds.is_empty()
                || row["forwards"]
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty()),
            "list possible kinds or identify the upstream source of forwarded kinds for {site}"
        );
        for kind in kinds {
            literals.insert(kind.as_str().unwrap().to_owned());
        }
    }
    let messages = inventory["actions"].as_object().unwrap();
    let registered: BTreeSet<_> = messages.keys().cloned().collect();
    let missing: Vec<_> = literals.difference(&registered).collect();
    let stale: Vec<_> = registered.difference(&literals).collect();
    assert!(
        missing.is_empty() && stale.is_empty(),
        "Failure actions missing {missing:?}; stale {stale:?}"
    );
    for (kind, message) in messages {
        assert!(
            message
                .as_str()
                .is_some_and(|s| s.split_whitespace().count() >= 4),
            "give {kind} a concrete next step"
        );
    }
}

#[test]
fn active_rulings_match_core_roster() {
    let data = manifest();
    let rulings: Vec<_> = entries(&data)
        .iter()
        .filter(|row| row["kind"] == "ruling")
        .collect();
    assert!(
        rulings
            .iter()
            .all(|row| matches!(row["status"].as_str(), Some("active" | "planned"))),
        "each ruling must explicitly be active or planned"
    );
    let active: BTreeSet<_> = rulings
        .iter()
        .filter(|row| row["status"] == "active")
        .map(|row| {
            row["id"]
                .as_str()
                .unwrap()
                .strip_prefix("ruling.")
                .unwrap()
                .to_owned()
        })
        .collect();
    let expected: BTreeSet<_> = (2..=16)
        .map(|n| format!("D{n}"))
        .chain((1..=6).map(|n| format!("R2-{n}")))
        .chain([3, 4, 8, 9, 10, 11, 12, 13, 14, 18, 21, 22, 23, 24, 25].map(|n| format!("PB-{n}")))
        .collect();
    assert_eq!(
        active, expected,
        "active rulings must match the core-authorized roster"
    );
}

#[test]
fn planned_ruling_cannot_resolve_conflict() {
    let base = require("seam-ban", "src/desktop/**", "seam_open", false);
    let candidate = require("seam-open", "src/desktop/mod.rs", "seam_open", true);
    let mut ruling = entry(
        "planned-ruling",
        "ruling",
        "src/desktop/mod.rs",
        json!("Allow the root seam."),
        Value::Null,
    );
    ruling["resolves"] = json!([["seam-ban", "seam-open"]]);
    ruling["status"] = json!("planned");
    let repo = fixture(&[base, ruling.clone()]);
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"add", "entry":candidate})),
        "registry_conflict",
        "planned ruling is not authority",
        &["seam-ban", "seam-open"],
    );
    ruling["status"] = json!("active");
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"change", "entry":ruling})),
        "registry_conflict",
        "a candidate cannot promote its own planned ruling",
        &["planned-ruling"],
    );
}

#[test]
fn prompt_and_core_packet_budgets_are_registered() {
    let data = manifest();
    for (path, cap) in [
        ("engine/DISPATCH.md", 2824),
        ("engine/agents/architect.md", 3623),
        ("engine/agents/astra.md", 1900),
        ("engine/agents/critic.md", 521),
        ("engine/agents/dispatcher.md", 9862),
        ("engine/agents/memory-keeper.md", 3006),
        ("engine/agents/narrator.md", 643),
        ("engine/agents/pm-qa.md", 1442),
        ("engine/agents/reviewer.md", 3041),
        ("engine/roles/adjudicator.md", 228),
        ("engine/roles/arbiter.md", 209),
        ("engine/roles/astra-reviewer.md", 832),
        ("engine/roles/co-core.md", 216),
        ("engine/roles/self-check.md", 995),
        ("engine/roles/verifier.md", 216),
        ("engine/skills/research/SKILL.md", 3566),
        ("engine/skills/wish/SKILL.md", 8072),
    ] {
        let caps: Vec<_> = entries(&data)
            .iter()
            .filter(|row| row["kind"] == "prompt_cap" && row["scope"] == json!([path]))
            .collect();
        assert!(
            caps.len() == 1
                && caps[0]["value"] == cap
                && caps[0]["asserts"] == json!({"quantity":"prompt_bytes","bound":"max"}),
            "register the prompts handoff cap for {path}"
        );
    }
    assert!(
        entries(&data)
            .iter()
            .any(|row| row["id"] == "budget.core-packet"
                && row["scope"] == json!(["module:core-session"])
                && row["value"] == 4000
                && row["asserts"] == json!({"quantity":"estimated_context_tokens","bound":"max"})),
        "register the core packet's 4000 estimated-token context budget"
    );
}

#[test]
fn existing_command_line_prompt_limits_are_registered() {
    let data = manifest();
    let member = include_str!("../src/council/member.rs");
    let limit = regex::Regex::new(r"\bARGV_LIMIT_UTF16: usize = ([\d_]+);")
        .unwrap()
        .captures(member)
        .expect("Argon argv limit has a source")[1]
        .replace('_', "")
        .parse::<u64>()
        .unwrap();
    let row = entries(&data)
        .iter()
        .find(|row| row["id"] == "prompt.agy-argv");
    assert!(
        row.is_some_and(|row| row["kind"] == "prompt_cap" && row["value"] == limit),
        "existing UTF-16 argv prompt limit must be registered at its exact value"
    );
    let review = include_str!("../src/review/mod.rs");
    let headroom = regex::Regex::new(r"\bAGY_BUDGET: usize = AGY_PROMPT_LIMIT - ([\d_]+);")
        .unwrap()
        .captures(review)
        .expect("review argv headroom has a source")[1]
        .replace('_', "")
        .parse::<u64>()
        .unwrap();
    let row = entries(&data)
        .iter()
        .find(|row| row["id"] == "prompt.agy-review");
    assert!(
        row.is_some_and(|row| row["kind"] == "prompt_cap" && row["value"] == limit - headroom),
        "derived review prompt size must agree with its transport headroom"
    );
}

#[test]
fn word_rules_are_registered_for_prose_lint() {
    let data = manifest();
    let rules = &data["prose_lint"];
    for phrase in [
        "In order to",
        "Due to the fact that",
        "It is important to note that",
    ] {
        assert!(
            rules["filler_phrases"].as_array().is_some_and(|rows| rows
                .iter()
                .any(|row| row["phrase"] == phrase && row["fix"].is_string())),
            "vendored filler phrase needs a deterministic rule and fix: {phrase}"
        );
    }
    assert_eq!(
        rules["source"], "skills/unslop/SKILL.md",
        "prose rules point to the vendored Pstack source"
    );
}

#[test]
fn scans_desktop_architecture_and_prompt_caps() {
    let data = manifest();
    assert_eq!(data["version"], 1, "versioned registry schema");
    assert_eq!(
        data["includes"],
        json!(["tests/desktop-smoke/release-gates.json"]),
        "reference release gates without duplicating them"
    );
    let arch = include_str!("desktop_architecture.rs");
    for family in ["tokens", "deps"] {
        let body = arch.split_once(&format!("mod {family} {{")).unwrap().1;
        let body = body
            .split_once("group_tests!(")
            .unwrap()
            .1
            .split_once(");")
            .unwrap()
            .0;
        let expected: BTreeSet<_> = body
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(|line| line.split([':', ',']).next().unwrap())
            .collect();
        let registered: BTreeSet<_> = entries(&data)
            .iter()
            .filter_map(|row| {
                row["id"]
                    .as_str()?
                    .strip_prefix(&format!("desktop_architecture.{family}."))
            })
            .collect();
        assert_eq!(
            registered, expected,
            "every {family} group must have exactly one registry entry"
        );
    }
    let caps = include_str!("prompt_size.rs");
    let list = caps
        .split_once("let files = [")
        .unwrap()
        .1
        .split_once("];")
        .unwrap()
        .0;
    for path in list.split('"').skip(1).step_by(2) {
        assert_eq!(
            entries(&data)
                .iter()
                .filter(|row| row["kind"] == "prompt_cap" && row["scope"] == json!([path]))
                .count(),
            1,
            "one cap for {path}"
        );
    }
    let max = caps
        .split_once("total <= ")
        .unwrap()
        .1
        .lines()
        .next()
        .unwrap()
        .parse::<u64>()
        .unwrap();
    assert!(
        entries(&data)
            .iter()
            .any(|row| row["id"] == "prompt.aggregate" && row["value"] == max),
        "existing aggregate cap was not registered"
    );
    assert!(
        entries(&data)
            .iter()
            .any(|row| row["id"] == "arch_gates" && row["unskippable"] == true),
        "architecture ratchet is unskippable"
    );
}

#[test]
fn ci_suites_equal_workflow_steps() {
    let suites = section8_commands();
    let ci = include_str!("../.github/workflows/ci.yml").replace("\r\n", "\n");
    let jobs = regex::Regex::new(r"(?m)^  [\w-]+:[ \t]*$").unwrap();
    let steps = regex::Regex::new(r"(?m)^      - ").unwrap();
    let mut actual = BTreeMap::<_, BTreeSet<_>>::new();
    for job in jobs.split(&ci).skip(1) {
        let (header, body) = job.split_once("\n    steps:").expect("CI job has steps");
        let field = |prefix| {
            header
                .lines()
                .find_map(|line| line.trim().strip_prefix(prefix))
        };
        let runner = field("runs-on: ").expect("CI job has runs-on");
        let matrix = field("os: ").unwrap_or_default();
        let job_condition = field("if: ");
        for step in steps.split(body).skip(1) {
            let field = |prefix| {
                step.lines()
                    .find_map(|line| line.trim().strip_prefix(prefix))
            };
            let Some(run) = field("run: ") else { continue };
            if run == "python tools/laya/fetch.py --runtime" || run.starts_with("echo 'CARGO_HOME=")
            {
                continue;
            }
            let dir = field("working-directory: ").unwrap_or(".");
            for (platform, label, os) in [
                ("windows", "windows-latest", "Windows"),
                ("linux", "ubuntu-latest", "Linux"),
            ] {
                let scheduled =
                    runner == label || (runner == "${{ matrix.os }}" && matrix.contains(label));
                let condition = format!("runner.os == '{os}'");
                if scheduled
                    && job_condition.is_none_or(|value| value == condition)
                    && field("if: ").is_none_or(|value| value == condition)
                {
                    actual
                        .entry(platform)
                        .or_default()
                        .insert(suite_command(run, dir));
                }
            }
        }
    }
    let mut differences = Vec::new();
    for (platform, expected) in suites {
        let actual = actual.remove(platform).unwrap_or_default();
        if expected != actual {
            differences.push(format!(
                "{platform}: missing {:?}; unexpected {:?}",
                expected.difference(&actual).collect::<Vec<_>>(),
                actual.difference(&expected).collect::<Vec<_>>()
            ));
        }
    }
    assert!(
        differences.is_empty(),
        "D7 full workflow parity NOT PASSED\n{}",
        differences.join("\n")
    );
}

#[test]
fn ci_suites_match_section8_on_both_platforms() {
    section8_commands();
}

fn section8_commands() -> BTreeMap<&'static str, BTreeSet<String>> {
    let data = manifest();
    let suites = data["ci_suites"].as_array().unwrap();
    let ct = "cargo test --locked --offline --no-fail-fast";
    let mut section8 = BTreeMap::new();
    for (id, command) in [
        (
            "readme-workflow",
            "python tools/render_readme_workflow.py --check",
        ),
        (
            "readme-assets",
            "python -m unittest discover -s tests -p test_readme_workflow_assets.py",
        ),
        (
            "package-release",
            "python -m unittest discover -s tests -p test_package_release.py",
        ),
        ("build", "cargo build --locked"),
        ("version", "cargo run --locked -- --version"),
        ("default", ct),
    ] {
        section8.insert(id.to_owned(), (command.to_owned(), None, None));
    }
    for (id, args, stage) in [
        ("desktop-lib", "--features app --lib desktop::", None),
        (
            "desktop-smoke",
            "--manifest-path tests/desktop-smoke/Cargo.toml -j 1",
            None,
        ),
        (
            "pstack-drift-real-tree",
            "--test pstack_drift -- --ignored real_tree_",
            Some("engine-integration"),
        ),
        (
            "pstack-drift-release",
            "--test pstack_drift -- --ignored release_",
            Some("F8"),
        ),
        (
            "formal-models",
            "--test formal_models",
            Some("formal-verify"),
        ),
        (
            "formal-verify",
            "--test formal_verify",
            Some("formal-verify"),
        ),
        ("statechart", "--test statechart", Some("formal-verify")),
        (
            "formal-virtual-list",
            "--features app --test formal_virtual_list",
            Some("formal-verify"),
        ),
    ] {
        section8.insert(
            id.to_owned(),
            (format!("{ct} {args}"), None, stage.map(str::to_owned)),
        );
    }
    for tool in ["ab", "bench", "arch", "pstack", "investigate"] {
        let dir = format!("tools/{tool}");
        section8.insert(
            format!("tools-{tool}"),
            (
                format!("python -m unittest discover -s {dir} -p test_*.py"),
                Some(dir),
                None,
            ),
        );
    }
    let mut expected = BTreeMap::new();
    for platform in ["windows", "linux"] {
        let mut registered = BTreeMap::new();
        for row in suites {
            let platforms = row["platforms"].as_array().expect("suite has platforms");
            assert!(
                platforms.iter().all(|p| p == "linux" || p == "windows"),
                "D7 suite uses known platforms: {row}"
            );
            if platforms.contains(&json!(platform)) {
                let value = |field: &str| row[field].as_str().map(str::to_owned);
                let prior = registered.insert(
                    value("id").expect("suite has id"),
                    (
                        value("command").expect("suite has command"),
                        value("when_path"),
                        value("stage"),
                    ),
                );
                assert!(prior.is_none(), "duplicate D7 suite on {platform}: {row}");
            }
        }
        assert_eq!(
            registered, section8,
            "registry must match every §8 suite on {platform}"
        );
        expected.insert(
            platform,
            registered.values().map(|(run, _, _)| suite_command(run, ".")).collect(),
        );
    }
    expected
}

fn suite_command(run: &str, mut dir: &str) -> String {
    let mut words: Vec<_> = run
        .split_whitespace()
        .filter(|word| *word != "--offline")
        .map(|word| word.trim_matches(['\'', '"']))
        .collect();
    if dir == "." && words.starts_with(&["cargo", "test"]) {
        if let Some(index) = words
            .windows(2)
            .position(|args| args == ["--manifest-path", "tests/desktop-smoke/Cargo.toml"])
        {
            words.drain(index..index + 2);
            dir = "tests/desktop-smoke";
        }
    }
    if dir != "." {
        words.insert(0, dir);
    }
    words.join(" ")
}

#[test]
fn windows_only_roster_names_individual_tests() {
    let manifest = manifest();
    let rows = manifest["windows_only"].as_array().unwrap();
    let mut ids = BTreeSet::new();
    let mut tests = BTreeSet::new();
    for row in rows {
        let id = row["id"].as_str().expect("exception has an ID");
        assert!(ids.insert(id), "duplicate Windows-only exception {id}");
        assert!(row["why"].as_str().is_some_and(|why| !why.trim().is_empty()), "reason for {id}");
        if matches!(id, "F2" | "F3") {
            continue;
        }
        let (path, name) = row["path"].as_str().zip(row["test"].as_str()).unwrap_or_else(|| {
            panic!("D7 Windows-only exception {id} must name an individual test")
        });
        assert!(tests.insert((path, name)), "duplicate D7 exception {path}::{name}");
        let source = fs::read_to_string(root().join(path)).expect("D7 test source");
        let file = syn::parse_file(&source).expect("D7 Rust test source");
        assert!(declared_test(&file.items, name), "D7 exception must name a real test: {path}::{name}");
        if id.starts_with("win32-") {
            assert!(
                row["win32_api"].as_array().is_some_and(|apis| {
                    !apis.is_empty() && apis.iter().all(|api| api.as_str().is_some_and(|s| !s.trim().is_empty()))
                }),
                "D7 exception {id} must name its Win32 API"
            );
        }
    }
    assert!(!tests.is_empty(), "D7 records individual Windows-only tests");
}

fn declared_test(items: &[syn::Item], name: &str) -> bool {
    if let Some((module, tail)) = name.split_once("::") {
        return items.iter().any(|item| match item {
            syn::Item::Mod(m) if m.ident == module => m.content.as_ref().is_some_and(|(_, items)| declared_test(items, tail)),
            _ => false,
        });
    }
    items.iter().any(|item| matches!(item, syn::Item::Fn(f)
        if f.sig.ident == name && f.attrs.iter().any(|attr| attr.path().is_ident("test"))))
}

#[test]
fn every_rule_names_enforcer_and_test() {
    let data = manifest();
    let rules: Vec<_> = entries(&data)
        .iter()
        .filter(|row| row["kind"] == "rule")
        .collect();
    assert!(!rules.is_empty(), "registry must enroll real enforcers");
    for row in rules {
        assert!(
            row["enforced_by"]["file"]
                .as_str()
                .is_some_and(|p| root().join(p).is_file()),
            "rule must name existing enforcer: {row}"
        );
        let test = row["enforced_by"]["test"]
            .as_str()
            .and_then(|s| s.rsplit_once("::"));
        assert!(
            test.is_some_and(|(path, name)| fs::read_to_string(root().join(path))
                .is_ok_and(|src| src.contains(&format!("fn {name}(")))),
            "rule must name existing test: {row}"
        );
    }
}

#[test]
fn new_check_fails_on_recorded_past_mistake() {
    let data = manifest();
    let past = entries(&data)
        .iter()
        .find(|row| row["id"] == "rule.lock-order");
    assert!(
        past.is_some_and(|row| row["failed_on"][0]["fixture"] == "historical_lock_order_conflict"),
        "registry cites lock-order reproduction"
    );
    historical_lock_order_conflict();
}

#[test]
fn render_effect_candidate_inactive_until_failure() {
    let data = manifest();
    let row = entries(&data)
        .iter()
        .find(|row| row["id"] == "render-effect");
    assert!(
        row.is_some_and(|row| row["kind"] == "candidate"
            && row["failed_on"] == json!([])
            && row["promote_to"] == "S06"),
        "render effect must stay inactive until a failure is recorded"
    );
    let repo = fixture(&[row.unwrap().clone()]);
    let mut changed = row.unwrap().clone();
    changed["failed_on"] = json!([{"event_seq":42}]);
    let result = check_fixture_change(repo.path(), &json!({"op":"change","entry":changed}));
    assert!(
        result.is_ok(),
        "recorded evidence permits candidate promotion: {result:?}"
    );
}

#[test]
fn repeated_correction_opens_candidate() {
    let one = json!({"kind":"correction","check":"wrong-layer","unit":"a"});
    let two = json!({"kind":"correction","check":"wrong-layer","unit":"b"});
    assert!(
        correction_candidates(&[one.clone(), one.clone()]).is_empty(),
        "repeating a receipt is not an independent correction"
    );
    let candidates = correction_candidates(&[one, two]);
    assert_eq!(
        candidates.len(),
        1,
        "two independent corrections open one candidate"
    );
    assert_eq!(
        candidates[0]["kind"], "candidate",
        "corrections do not automatically activate a rule"
    );
}

#[test]
fn rejected_pattern_becomes_candidate_entry() {
    let one = json!({"kind":"rejected_finding","check":"unused-export","location":"src/example.rs","unit":"a","severity":"minor"});
    let candidates = correction_candidates(&[one]);
    assert_eq!(
        candidates.len(),
        1,
        "a rejected finding seeds a review-only pattern"
    );
    assert_eq!(
        candidates[0]["confidence"], "candidate",
        "one rejected finding is not a strong pattern"
    );
}

fn strong_pattern() -> Value {
    json!({"id":"noise-pattern","kind":"ruling","check":"unused-export","location":"src/example.rs","confidence":"strong","owner_approved":true})
}

fn finding() -> Value {
    json!({"check":"unused-export","location":"src/example.rs","severity":"minor","check_class":"style","risk_class":"style"})
}

#[test]
fn recurring_rejected_pattern_preclassifies_dismiss() {
    assert_eq!(
        triage_pattern(&strong_pattern(), &finding()),
        "dismiss",
        "only an approved matching pattern can preclassify dismissal"
    );
}

#[test]
fn candidate_pattern_never_auto_dismisses() {
    let mut pattern = strong_pattern();
    for confidence in ["candidate", "recurring"] {
        pattern["confidence"] = json!(confidence);
        assert_eq!(
            triage_pattern(&pattern, &finding()),
            "review",
            "unapproved confidence must not dismiss"
        );
    }
}

#[test]
fn verify_first_pattern_requires_test_run() {
    let mut pattern = strong_pattern();
    pattern["verify_first"] = json!("contract_check");
    let mut finding = finding();
    assert_eq!(
        triage_pattern(&pattern, &finding),
        "verify_first",
        "verify-first pattern needs the named test before disposition"
    );
    finding["verification"] = json!({"test":"contract_check","passed":true,"tree":"fixture-tip"});
    finding["tree"] = json!("fixture-tip");
    assert_eq!(
        triage_pattern(&pattern, &finding),
        "dismiss",
        "green evidence of the named test at the same tip can resolve the finding"
    );
}

#[test]
fn every_ask_by_default_class_never_auto_dismissed() {
    let classes = [
        "security",
        "privacy",
        "auth",
        "billing",
        "data_retention",
        "training_data",
        "permission_boundary",
        "migration",
        "schema",
        "idempotency",
        "concurrency",
        "cross_system_behavior",
        "data_loss",
    ];
    for class in classes {
        for key in ["check_class", "risk_class"] {
            let mut finding = finding();
            finding[key] = json!(class);
            assert_eq!(
                triage_pattern(&strong_pattern(), &finding),
                "ask",
                "{key} {class} must remain visible for judgment"
            );
        }
    }
    for (key, value) in [
        ("severity", json!("major")),
        ("severity", json!("blocker")),
        ("fix_lines", json!(20)),
    ] {
        let mut finding = finding();
        finding[key] = value;
        assert_eq!(
            triage_pattern(&strong_pattern(), &finding),
            "ask",
            "{key} requires explicit judgment"
        );
    }
}

#[test]
fn vendored_bugbot_patterns_seeded_with_vendored_confidence() {
    let vendored = fs::read_to_string(root().join(
        "third_party/pstack/skills/poteto-mode/references/bugbot-triage.md",
    )).expect("vendored Bugbot reference");
    let mut expected: Vec<_> = vendored.split("\n### ").skip(1).filter_map(|section| {
        let (name, body) = section.split_once('\n').expect("Bugbot pattern heading");
        let name = name.trim();
        if name == "<short pattern name>" {
            return None;
        }
        let confidence = body.lines().find_map(|line| line.strip_prefix("- Confidence: "))
            .expect("vendored pattern has a confidence");
        Some((name, confidence))
    }).collect();
    assert!(!expected.is_empty(), "vendored Bugbot pattern headings are present");

    let patterns = fs::read_to_string(root().join("engine/registry/bugbot-patterns.toml"))
        .expect("vendored triage patterns must be seeded");
    let mut actual: Vec<_> = patterns.split("[[pattern]]").skip(1).map(|row| {
        let field = |prefix| row.lines()
            .find_map(|line| line.strip_prefix(prefix).and_then(|value| value.strip_suffix('"')))
            .expect("pattern record has a quoted name and confidence");
        (field("name = \""), field("confidence = \""))
    }).collect();
    expected.sort_unstable();
    actual.sort_unstable();
    assert_eq!(
        actual, expected,
        "seeded Bugbot headings and confidences must match the vendored reference"
    );
}

fn commit_prompt(path: &str) -> (TempDir, String, String) {
    let repo = fixture(&[]);
    let base = git(repo.path(), &["rev-parse", "HEAD"]).trim().to_owned();
    write(repo.path(), path, "changed prompt");
    commit(repo.path(), "edit prompt");
    let tree = git(repo.path(), &["rev-parse", "HEAD^{tree}"]).trim().to_owned();
    (repo, base, tree)
}

fn receipt(tree: &str, path: &str) -> EvalReceipt {
    EvalReceipt {
        tree: tree.to_owned(),
        paths: vec![path.to_owned()],
        frozen_task: "frozen-task".to_owned(),
        neutral_labels: true,
        read_graph: vec!["graph-node".to_owned()],
    }
}

#[test]
fn trusted_eval_receipt_permits_bound_prompt_edit() {
    let path = "engine/agents/example.md";
    let (repo, base, tree) = commit_prompt(path);
    let evidence = TrustedEvidence {
        eval_receipts: vec![receipt(&tree, path)],
        ..Default::default()
    };
    let result = check_change_trusted(repo.path(), &base, &json!({"op":"diff"}), &evidence);
    assert!(
        result.is_ok(),
        "a trusted eval receipt bound to this tree and path permits the prompt edit: {result:?}"
    );
}

#[test]
fn unbound_eval_receipts_do_not_permit_prompt_edit() {
    let path = "engine/agents/example.md";
    let (repo, base, tree) = commit_prompt(path);
    let mut neutral = receipt(&tree, path);
    neutral.neutral_labels = false;
    let mut empty_graph = receipt(&tree, path);
    empty_graph.read_graph.clear();
    let mut blank_task = receipt(&tree, path);
    blank_task.frozen_task = " ".into();
    for (name, bad) in [
        ("other tree", receipt(&"0".repeat(40), path)),
        ("other path", receipt(&tree, "engine/agents/other.md")),
        ("labels not neutral", neutral),
        ("empty read graph", empty_graph),
        ("blank frozen task", blank_task),
    ] {
        let evidence = TrustedEvidence {
            eval_receipts: vec![bad],
            ..Default::default()
        };
        outcome(
            check_change_trusted(repo.path(), &base, &json!({"op":"diff"}), &evidence),
            "registry_conflict",
            &format!("eval receipt with {name} cannot permit the prompt edit"),
            &[path],
        );
    }
}

#[test]
fn uncommitted_prompt_edit_has_no_trusted_receipt() {
    let repo = fixture(&[]);
    let base = git(repo.path(), &["rev-parse", "HEAD"]).trim().to_owned();
    let tree = git(repo.path(), &["rev-parse", "HEAD^{tree}"]).trim().to_owned();
    let path = "engine/agents/example.md";
    write(repo.path(), path, "changed prompt");
    let evidence = TrustedEvidence {
        eval_receipts: vec![receipt(&tree, path)],
        ..Default::default()
    };
    outcome(
        check_change_trusted(repo.path(), &base, &json!({"op":"diff"}), &evidence),
        "registry_conflict",
        "a receipt cannot cover an uncommitted edit",
        &[path],
    );
}

fn publish_gate(preapproved: bool) -> Value {
    let mut gate = entry(
        "publish",
        "operator_gate",
        "module:release",
        json!("Require approval to publish."),
        Value::Null,
    );
    if preapproved {
        gate["preapproved_on_green_both"] = json!(true);
    }
    gate
}

fn resolution(tree: &str, owner: bool, windows: bool, linux: bool) -> OperatorResolution {
    OperatorResolution {
        gate: "publish".into(),
        tree: tree.to_owned(),
        owner_approved: owner,
        green_windows: windows,
        green_linux: linux,
    }
}

fn operator_result(preapproved: bool, resolutions: impl FnOnce(&str) -> Vec<OperatorResolution>) -> Res<()> {
    let repo = fixture(&[publish_gate(preapproved)]);
    let base = git(repo.path(), &["rev-parse", "HEAD"]).trim().to_owned();
    let tree = git(repo.path(), &["rev-parse", "HEAD^{tree}"]).trim().to_owned();
    let evidence = TrustedEvidence {
        operator_resolutions: resolutions(&tree),
        ..Default::default()
    };
    check_change_trusted(
        repo.path(),
        &base,
        &json!({"op":"operator_action","id":"publish"}),
        &evidence,
    )
}

#[test]
fn trusted_operator_resolution_permits_action_on_its_tree() {
    let owner = operator_result(false, |tree| vec![resolution(tree, true, false, false)]);
    assert!(owner.is_ok(), "owner approval for this tree permits the action: {owner:?}");
    let green = operator_result(true, |tree| vec![resolution(tree, false, true, true)]);
    assert!(
        green.is_ok(),
        "a preapproved gate passes on both platforms green at this tree: {green:?}"
    );
}

#[test]
fn operator_resolution_that_does_not_bind_is_refused() {
    let cases: [(&str, bool, fn(&str) -> Vec<OperatorResolution>); 4] = [
        ("another tree", true, |_| vec![resolution(&"1".repeat(40), true, true, true)]),
        ("one platform green", true, |tree| vec![resolution(tree, false, true, false)]),
        ("green without a preapproved gate", false, |tree| vec![resolution(tree, false, true, true)]),
        ("no resolution", true, |_| vec![]),
    ];
    for (name, preapproved, resolutions) in cases {
        outcome(
            operator_result(preapproved, resolutions),
            "registry_conflict",
            &format!("operator resolution with {name} cannot authorize publish"),
            &["publish"],
        );
    }
}

#[test]
fn fabricated_failure_evidence_refused() {
    for (name, evidence) in [
        ("fixture", json!({"fixture":"no_such_test_anywhere"})),
        ("commit", json!({"commit":"0123456789abcdef0123456789abcdef01234567"})),
    ] {
        let mut row = rule();
        row["failed_on"] = json!([evidence]);
        let repo = fixture(&[]);
        outcome(
            check_fixture_change(repo.path(), &json!({"op":"add","entry":row})),
            "registry_invalid",
            &format!("failed_on {name} must name existing evidence"),
            &["example", "failed_on"],
        );
    }
}

#[test]
fn failure_evidence_requires_an_actual_test_declaration() {
    let repo = fixture(&[]);
    write(
        repo.path(),
        "tests/check.rs",
        "// fn only_in_comment() {}\nfn ordinary_helper() {}\n#[ignore]\nfn ignored_helper() {}\n",
    );
    commit(repo.path(), "record source without test declarations");
    for name in ["only_in_comment", "ordinary_helper", "ignored_helper"] {
        let mut row = rule();
        row["failed_on"] = json!([{"fixture":name}]);
        outcome(
            check_fixture_change(repo.path(), &json!({"op":"add","entry":row})),
            "registry_invalid",
            "failed_on fixture must identify a Rust test declaration",
            &[name, "failed_on"],
        );
    }
}

#[test]
fn failure_fixture_must_exist_in_the_trusted_base() {
    let repo = fixture(&[]);
    let base = git(repo.path(), &["rev-parse", "HEAD"]);
    write(repo.path(), "tests/proposed.rs", "#[test]\nfn proposed_test() {}\n");
    commit(repo.path(), "add candidate test");
    let mut row = rule();
    row["failed_on"] = json!([{"fixture":"proposed_test"}]);
    outcome(
        check_change_at(repo.path(), base.trim(), &json!({"op":"add","entry":row})),
        "registry_invalid",
        "failed_on fixture must predate the candidate tree",
        &["proposed_test", "failed_on"],
    );
}

#[test]
fn real_failure_evidence_accepted() {
    let repo = fixture(&[]);
    let commit_id = git(repo.path(), &["rev-parse", "HEAD"]).trim().to_owned();
    for evidence in [json!({"fixture":"rejects_example"}), json!({"commit":commit_id})] {
        let mut row = rule();
        row["failed_on"] = json!([evidence]);
        let result = check_fixture_change(repo.path(), &json!({"op":"add","entry":row}));
        assert!(result.is_ok(), "existing evidence is accepted: {result:?}");
    }
}

#[test]
fn macro_defined_tests_cannot_be_ignored_unseen() {
    let repo = fixture(&[]);
    write(
        repo.path(),
        "tests/check.rs",
        "macro_rules! t { ($n:ident) => { #[test] #[ignore] fn $n() {} } }\nt!(rejects_example);\n",
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "unrecognised test-defining macro must be flagged",
        &["tests/check.rs", "unseen test definition"],
    );
    write(
        repo.path(),
        "tests/check.rs",
        "struct S;\nimpl S {\n    #[test]\n    #[ignore]\n    fn rejects_example() {}\n}\n",
    );
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "test attributes inside impl blocks must be flagged",
        &["tests/check.rs", "unseen test definition"],
    );
}

#[test]
fn group_macro_cannot_disable_unskippable_tests() {
    let path = "tests/desktop_architecture.rs";
    let mut gate = entry("arch-run", "gate", path, json!("Run the architecture check."), Value::Null);
    gate["source"] = json!({"file":path,"test":"run::violations"});
    gate["unskippable"] = json!(true);
    let mut ruling = entry("macro-ruling", "ruling", path, json!("Permit test macro changes."), Value::Null);
    ruling["resolves"] = json!([["unseen test definition", path]]);
    let repo = fixture(&[gate, ruling]);
    let definition = concat!(
        "macro_rules! group_tests { ($group:ident) => { ",
        "mod $group { #[test] fn violations() {} } }; }\n",
        "group_tests!(run);\n",
    );
    write(repo.path(), path, definition);
    commit(repo.path(), "record architecture gate definition");
    write(repo.path(), path, &definition.replace("#[test]", "#[test] #[ignore]"));
    outcome(
        check_fixture_change(repo.path(), &json!({"op":"diff"})),
        "registry_conflict",
        "group macro changes cannot disable an unskippable test",
        &[path, "unskippable"],
    );
}

fn architecture_tests(module: &str) -> BTreeSet<String> {
    let arch = include_str!("desktop_architecture.rs").replace("\r\n", "\n");
    let body = arch.split_once(&format!("\nmod {module} {{")).unwrap().1;
    let body = body.split_once("\n}\n").unwrap().0;
    let lines: Vec<_> = body.lines().map(str::trim).collect();
    lines
        .windows(2)
        .filter(|pair| pair[0] == "#[test]")
        .map(|pair| pair[1].strip_prefix("fn ").unwrap().split('(').next().unwrap().to_owned())
        .collect()
}

#[test]
fn every_classify_and_rules_architecture_test_is_registered() {
    let data = manifest();
    for module in ["classify", "rules"] {
        let expected = architecture_tests(module);
        let registered: BTreeSet<String> = entries(&data)
            .iter()
            .filter_map(|row| {
                row["id"]
                    .as_str()?
                    .strip_prefix(&format!("desktop_architecture.{module}."))
                    .map(str::to_owned)
            })
            .collect();
        assert!(!expected.is_empty(), "scan found the {module} tests");
        assert_eq!(
            registered, expected,
            "every desktop_architecture {module} test must have exactly one registry entry"
        );
    }
}

#[test]
fn per_file_prompt_caps_equal_prompt_size_test() {
    let data = manifest();
    let caps = include_str!("prompt_size.rs");
    let list = caps.split_once("let files = [").unwrap().1.split_once("];").unwrap().0;
    let mut checked = 0;
    for line in list.lines().filter(|line| line.contains('"')) {
        let path = line.split('"').nth(1).unwrap();
        let size: u64 = line.rsplit(',').nth(1).unwrap().trim().trim_end_matches(')').parse().unwrap();
        let rows: Vec<_> = entries(&data)
            .iter()
            .filter(|row| row["kind"] == "prompt_cap" && row["scope"] == json!([path]))
            .collect();
        assert_eq!(rows.len(), 1, "one cap for {path}");
        assert_eq!(rows[0]["value"], size, "registered cap for {path} equals prompt_size.rs");
        checked += 1;
    }
    assert_eq!(checked, 3, "prompt_size.rs lists three capped files");
}
