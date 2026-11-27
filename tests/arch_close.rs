#![allow(dead_code)]

mod common;
#[path = "../tools/arch/bypass.rs"]
mod bypass;
#[path = "../tools/arch/protocol.rs"]
mod protocol;
#[allow(unused_imports)]
#[path = "../tools/arch/ratchet.rs"]
mod ratchet;
#[path = "../tools/arch/validate.rs"]
mod validate;

use axiom::base::proc::cmd;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use syn::visit::{self, Visit};

fn git(repo: &Path, args: &[&str]) -> String {
    let out = cmd("git").current_dir(repo).args(args).output().expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("git output is UTF-8")
}

fn rust_paths(repo: &Path) -> Vec<String> {
    git(repo, &["ls-tree", "-rz", "--name-only", "HEAD", "--", "src", "tests"])
        .split('\0')
        .filter(|file| file.ends_with(".rs"))
        .map(str::to_owned)
        .collect()
}

fn parse(repo: &Path, file: &str) -> syn::File {
    let source = fs::read_to_string(repo.join(file)).unwrap_or_else(|err| panic!("{file}: {err}"));
    syn::parse_file(&source).unwrap_or_else(|err| panic!("{file}: {err}"))
}

fn read_json(repo: &Path, file: &str) -> Value {
    let bytes = fs::read(repo.join(file)).unwrap_or_else(|err| panic!("{file}: {err}"));
    serde_json::from_slice(&bytes).unwrap_or_else(|err| panic!("{file}: {err}"))
}

fn rows<'a>(value: &'a Value, key: &str) -> &'a [Value] {
    value[key].as_array().unwrap_or_else(|| panic!("missing array: {key}"))
}

fn field<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_else(|| panic!("missing text: {key}"))
}

fn measure(repo: &Path) -> Value {
    axiom::slop::edges(repo).expect("measure architecture from the Git tree")
}

fn root_metrics() -> &'static Value {
    static METRICS: OnceLock<Value> = OnceLock::new();
    METRICS.get_or_init(|| {
        let repo = common::repo_root();
        ratchet::measure_repo_cached(&repo, Some(&repo)).expect("measure architecture from the Git tree")
    })
}

struct ExternalModules<'a> {
    modules: &'a BTreeSet<String>,
    uses: BTreeSet<String>,
}

impl ExternalModules<'_> {
    fn record(&mut self, name: &syn::Ident) {
        let name = name.to_string();
        let name = name.trim_start_matches("r#");
        if self.modules.contains(name) {
            self.uses.insert(name.to_owned());
        }
    }

    fn use_member(&mut self, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => self.record(&path.ident),
            syn::UseTree::Name(name) => self.record(&name.ident),
            syn::UseTree::Rename(rename) => self.record(&rename.ident),
            syn::UseTree::Group(group) => group.items.iter().for_each(|item| self.use_member(item)),
            syn::UseTree::Glob(_) => self.uses.extend(self.modules.iter().cloned()),
        }
    }
}

impl<'ast> Visit<'ast> for ExternalModules<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let mut parts = path.segments.iter();
        if parts.next().is_some_and(|part| part.ident == "axiom") {
            if let Some(part) = parts.next() {
                self.record(&part.ident);
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_use_tree(&mut self, tree: &'ast syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) if path.ident == "axiom" => self.use_member(&path.tree),
            syn::UseTree::Group(group) => group.items.iter().for_each(|item| self.visit_use_tree(item)),
            _ => {}
        }
    }
}

fn external_users(
    repo: &Path,
    paths: &[String],
    modules: &BTreeSet<String>,
) -> BTreeMap<String, BTreeSet<String>> {
    let mut users = BTreeMap::<String, BTreeSet<String>>::new();
    for file in paths.iter().filter(|path| {
        path.starts_with("tests/") || path.starts_with("src/bin/") || *path == "src/main.rs"
    }) {
        let mut visitor = ExternalModules { modules, uses: BTreeSet::new() };
        visitor.visit_file(&parse(repo, file));
        for module in visitor.uses {
            users.entry(module).or_default().insert(file.clone());
        }
    }
    users
}

#[derive(Default)]
struct Backgrounds(Vec<usize>);

impl<'ast> Visit<'ast> for Backgrounds {
    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        if item.ident == "ServiceBackground" {
            self.0.push(item.ident.span().start().line);
        }
        visit::visit_item_struct(self, item);
    }
}

fn service_backgrounds(repo: &Path, paths: &[String]) -> Vec<String> {
    let mut definitions = Vec::new();
    for file in paths.iter().filter(|path| path.starts_with("src/")) {
        let mut backgrounds = Backgrounds::default();
        backgrounds.visit_file(&parse(repo, file));
        definitions.extend(backgrounds.0.into_iter().map(|line| format!("{file}:{line}")));
    }
    definitions
}

fn class_rows(class: &bypass::ClassMap) -> usize {
    class.values().map(BTreeMap::len).sum()
}

fn classified(repo: &Path, metrics: &Value) -> bypass::MeasuredBypasses {
    bypass::classify_bypasses(repo, metrics).expect("classify R4 bypasses")
}

fn outside_layer4(metrics: &Value, measured: &bypass::MeasuredBypasses) -> Value {
    let mut counts = BTreeMap::new();
    for usage in rows(metrics, "uses").iter().chain(rows(metrics, "reexport_uses")) {
        let from = field(usage, "from");
        let to = field(usage, "to");
        let symbol = field(usage, "symbol");
        if matches!(from, "desktop" | "cli")
            && !matches!(to, "base" | "seams")
            && measured.protocol_targets.get(symbol) != Some(&Some(protocol::Protocol::Service))
        {
            let test_only = usage["test_only"].as_bool().expect("use test_only flag");
            let count = counts
                .entry((from, to, field(usage, "file"), symbol, test_only))
                .or_insert(0usize);
            *count = count.checked_add(1).expect("crate map use count overflow");
        }
    }
    Value::Array(counts.into_iter().map(|((from, to, file, symbol, test_only), uses)| {
        json!({"from": from, "to": to, "file": file, "symbol": symbol, "test_only": test_only, "uses": uses})
    }).collect())
}

fn old_sink_reexports(metrics: &Value) -> Vec<&Value> {
    rows(metrics, "reexports").iter()
        .filter(|row| matches!(field(row, "to"), "base" | "seams"))
        .collect()
}

fn final_gate(repo: &Path) -> ratchet::GateOutcome {
    ratchet::check_repo_inner(
        repo,
        &repo.join("engine/arch/baseline.json"),
        &ratchet::CheckOptions { reference: None, merging: vec![], final_check: true },
        Some(repo),
    )
}

fn root_final_gate() -> &'static ratchet::GateOutcome {
    static GATE: OnceLock<ratchet::GateOutcome> = OnceLock::new();
    GATE.get_or_init(|| {
        root_metrics();
        final_gate(&common::repo_root())
    })
}

fn rule_diagnostics(gate: &ratchet::GateOutcome, rule: &str) -> Vec<String> {
    assert!(gate.code < 2, "architecture measurement failed: {gate:?}");
    let rule = format!("rule: {rule}\n");
    gate.stdout.split("\n\n").filter(|block| block.starts_with(&rule)).map(str::to_owned).collect()
}

const CRATE_MAP: &str = "tools/arch/crate_map_3_1.json";
const RULING: &str = "docs/investigation/council/record.json";

fn codegraph_paths(repo: &Path) -> Vec<String> {
    let mut found: Vec<_> = rust_paths(repo).into_iter()
        .filter(|file| file == "src/codegraph.rs" || file.starts_with("src/codegraph/"))
        .collect();
    if library_modules(repo).1.contains("codegraph") {
        found.push("codegraph module".to_owned());
    }
    for path in ["src/codegraph.rs", "src/codegraph/"] {
        if repo.join(path).exists() && !found.iter().any(|file| file == path) {
            found.push(path.to_owned());
        }
    }
    found
}

fn library_modules(repo: &Path) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut public = BTreeSet::new();
    let mut declared = BTreeSet::new();
    for item in parse(repo, "src/lib.rs").items {
        if let syn::Item::Mod(module) = item {
            let name = module.ident.to_string().trim_start_matches("r#").to_owned();
            if matches!(module.vis, syn::Visibility::Public(_)) {
                public.insert(name.clone());
            }
            declared.insert(name);
        }
    }
    (public, declared)
}

fn facade_problem(repo: &Path) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>) {
    let (public, declared) = library_modules(repo);
    let users: BTreeSet<_> = external_users(repo, &rust_paths(repo), &declared).into_keys().collect();
    let ruling = read_json(repo, RULING);
    let allowed: BTreeSet<_> = rows(&ruling["structure"], "public").iter()
        .map(|value| value.as_str().expect("ruled public module").to_owned()).collect();
    let unapproved = public.difference(&allowed).cloned().collect();
    (public, users, unapproved)
}

fn size_violations(metrics: &Value) -> (Vec<&Value>, Vec<&Value>) {
    rows(metrics, "big_files").iter()
        .partition(|file| file["lines"].as_u64().expect("source line count") > 1000)
}

fn workspace_has_map(repo: &Path) -> bool {
    read_json(repo, RULING)["structure"]["workspace"] == "deferred"
        && fs::read(repo.join(CRATE_MAP)).ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|map| map["outside_layer4"].is_array())
}

fn measured_map(repo: &Path, metrics: &Value) -> Value {
    json!({"outside_layer4": outside_layer4(metrics, &classified(repo, metrics))})
}

#[test]
fn codegraph_deleted() {
    let paths = codegraph_paths(&common::repo_root());
    assert!(paths.is_empty(), "codegraph: legacy wrapper and its module must be absent: {paths:?}");
}

#[test]
#[ignore = "arch-close: unapproved facade modules not yet empty: 1 rows; see report.md"]
fn pub_mods_equal_facade() {
    let (public, used, unapproved) = facade_problem(&common::repo_root());
    assert_eq!(public, used, "facade: pub modules must equal the modules used by tests and binaries");
    assert!(unapproved.is_empty(), "facade: public modules must be council-approved: {unapproved:?}");
}

#[test]
fn no_src_file_over_800_lines() {
    let (big, medium) = size_violations(root_metrics());
    assert!(big.is_empty() && medium.is_empty(),
        "source budget: no file over 800 lines (801–1000: {medium:?}; over 1000: {big:?})");
}

#[test]
fn exactly_one_service_background() {
    let repo = common::repo_root();
    let backgrounds = service_backgrounds(&repo, &rust_paths(&repo));
    assert_eq!(backgrounds.len(), 1, "ServiceBackground: exactly one struct under src/: {backgrounds:?}");
}

#[test]
fn no_bidirectional_pair() {
    let cycles = rows(root_metrics(), "cycles");
    assert!(cycles.is_empty(), "module graph: no bidirectional pair: {cycles:?}");
}

#[test]
fn no_scc_above_one() {
    let sccs = rows(root_metrics(), "sccs");
    assert!(sccs.is_empty(), "module graph: no SCC above size one: {sccs:?}");
}

#[test]
fn every_edge_respects_ruled_layers() {
    let upward = rule_diagnostics(root_final_gate(), "upward_edge");
    assert!(upward.is_empty(), "ruled layers: no upward edge:\n{}", upward.join("\n\n"));
}

#[test]
#[ignore = "arch-close: ruled fan-out violations not yet empty: 4 rows; see report.md"]
fn fan_out_within_structure() {
    let excess = rule_diagnostics(root_final_gate(), "fan_out_target");
    assert!(excess.is_empty(), "ruled fan-out: every module must fit its target:\n{}", excess.join("\n\n"));
}

#[test]
fn paper_fan_out_fits_ruled_target() {
    let targets = root_metrics()["fan_out"]["paper"].as_array().unwrap();
    assert!(
        targets.iter().all(|target| matches!(target.as_str(), Some("base" | "research_program" | "seams"))),
        "paper fan-out: use only the ruled base, research_program and seams targets: {targets:?}"
    );
}

#[test]
#[ignore = "arch-close: domain edges from orch or bridge not yet empty: 1 rows; see report.md"]
fn no_domain_edge_from_orch_or_bridge() {
    let domains = rows(root_metrics(), "domain_edges");
    assert!(domains.is_empty(), "domain boundary: no orch or bridge edge into academic modules: {domains:?}");
}

#[test]
fn workspace_deferred_with_crate_map() {
    assert!(workspace_has_map(&common::repo_root()),
        "workspace: council ruling must remain deferred with a 3.1 crate map");
}

#[test]
fn workspace_map_lists_desktop_cli_edges_outside_layer4() {
    let repo = common::repo_root();
    let measured = measured_map(&repo, root_metrics());
    let recorded = fs::read(repo.join(CRATE_MAP)).ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
    assert!(recorded.as_ref() == Some(&measured),
        "crate map: recorded desktop and CLI edges must equal measurement\n{}",
        serde_json::to_string_pretty(&measured).expect("serialize measured crate map"));
}

#[test]
#[ignore = "arch-close: old sink re-exports not yet empty: 41 rows; see report.md"]
fn no_reexport_at_old_sink_path() {
    let reexports = old_sink_reexports(root_metrics());
    assert!(reexports.is_empty(), "old sinks: no base or seams re-export at an old path: {reexports:?}");
}

#[test]
#[ignore = "arch-close: presentation bypass not yet empty: 216 rows; see report.md"]
fn desktop_cli_edges_only_to_base_seams_protocol() {
    let repo = common::repo_root();
    let bypasses = classified(&repo, root_metrics());
    assert!(bypasses.presentation.is_empty(),
        "R4 presentation: the bypass class must be empty ({} rows): {:?}", class_rows(&bypasses.presentation), bypasses.presentation);
}

#[test]
#[ignore = "arch-close: research bypass not yet empty: 39 rows; see report.md"]
fn research_edges_only_through_seams() {
    let repo = common::repo_root();
    let bypasses = classified(&repo, root_metrics());
    assert!(bypasses.research.is_empty(),
        "R4 research: the bypass class must be empty ({} rows): {:?}", class_rows(&bypasses.research), bypasses.research);
}

#[test]
#[ignore = "arch-close: final R4 diagnostics not yet empty: 57 rows; see report.md"]
fn final_architecture_gate_passes() {
    let gate = root_final_gate();
    assert_eq!(gate.code, 0, "R4 final: the absolute architecture gate must pass\n{}\n{}", gate.stdout, gate.stderr);
}

#[test]
fn structural_checks_detect_injected_violations() {
    let temp = common::temp();
    let repo = temp.path();
    let write = |path: &str, contents: &str| {
        let path = repo.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    };
    let commit = |message: &str| {
        git(repo, &["add", "-A"]);
        git(repo, &["commit", "-m", message]);
    };
    git(repo, &["init", "-b", "main"]);
    git(repo, &["config", "user.name", "Axiom Test"]);
    git(repo, &["config", "user.email", "test@axiom.invalid"]);
    write("src/lib.rs", "pub mod base; mod bridge; mod paper;");
    write("src/base.rs", &format!("pub struct ServiceBackground;\n{}\n", "\n".repeat(798)));
    write("src/bridge.rs", "");
    write("src/paper.rs", "");
    write("tests/external.rs", "use axiom::{base::ServiceBackground};");
    write(RULING, &json!({"structure": {"public": ["base"], "workspace": "deferred"}}).to_string());
    write(CRATE_MAP, &json!({"outside_layer4": []}).to_string());
    write("engine/arch/baseline.json", &json!({
        "version": 1, "commit": "1111111111111111111111111111111111111111",
        "cycles": [], "sccs": [], "domain_edges": [], "big_files": [], "fan_out": {},
        "layers": [
            {"layer": 0, "modules": ["base"]},
            {"layer": 6, "modules": ["paper"]},
            {"layer": 8, "modules": ["bridge", "unused_inline"]}
        ],
        "upward": [], "presentation_bypass": [], "research_bypass": [],
        "fan_out_targets": {"base": [], "paper": [], "bridge": ["base"], "unused_inline": []}
    }).to_string());
    commit("clean architecture fixture");

    let clean = measure(repo);
    let (public, used, unapproved) = facade_problem(repo);
    assert_eq!(public, used, "fixture: a used public module satisfies the facade");
    assert!(unapproved.is_empty(), "fixture: the facade is ruled");
    assert_eq!(service_backgrounds(repo, &rust_paths(repo)).len(), 1, "fixture: one background");
    assert_eq!(size_violations(&clean), (vec![], vec![]), "fixture: 800 lines allowed");
    assert!(workspace_has_map(repo), "fixture: deferred with a map");
    assert_eq!(final_gate(repo).code, 0, "fixture: clean architecture");

    write("src/lib.rs", "pub mod base; pub mod bridge; mod paper; pub mod unused_inline {}");
    write("src/base.rs", &format!("pub struct ServiceBackground;\nuse crate::bridge::ServiceBackground as Other;\n{}", "\n".repeat(799)));
    write("src/bridge.rs", "pub struct ServiceBackground; use crate::base::ServiceBackground as Other; use crate::paper::Paper;");
    write("src/paper.rs", &format!("pub struct Paper;\n{}", "\n".repeat(1000)));
    fs::remove_file(repo.join(CRATE_MAP)).unwrap();
    commit("inject architecture regressions");

    let bad = measure(repo);
    let (public, used, unapproved) = facade_problem(repo);
    assert_ne!(public, used, "fixture: facade rejects an unused public module");
    assert_eq!(unapproved, BTreeSet::from(["bridge".to_owned(), "unused_inline".to_owned()]),
        "fixture: facade rejects both file-backed and inline unruled modules");
    assert_eq!(service_backgrounds(repo, &rust_paths(repo)).len(), 2, "fixture: background count detects a duplicate");
    let (big, medium) = size_violations(&bad);
    assert_eq!(medium, vec![&json!({"path": "src/base.rs", "lines": 801})], "fixture: rejects 801 lines");
    assert_eq!(big, vec![&json!({"path": "src/paper.rs", "lines": 1001})], "fixture: rejects 1001 lines");
    assert_eq!(rows(&bad, "cycles"), &[json!(["base", "bridge"])], "fixture: detects bidirectional pair");
    assert_eq!(rows(&bad, "sccs"), &[json!(["base", "bridge"])], "fixture: detects SCC");
    assert_eq!(rows(&bad, "domain_edges").len(), 1, "fixture: detects bridge domain edge");
    assert!(!workspace_has_map(repo), "fixture: deferred workspace requires a map");
    let gate = final_gate(repo);
    assert_eq!(gate.code, 1, "fixture: the final gate rejects an injected violation: {gate:?}");
    assert_eq!(rule_diagnostics(&gate, "upward_edge").len(), 1, "fixture: detects upward edge");
    assert_eq!(rule_diagnostics(&gate, "fan_out_target").len(), 2, "fixture: detects excess fan-out");
}

#[test]
fn workshop_permissions_depend_only_on_base_and_own_protocol() {
    let found: Vec<_> = rule_diagnostics(root_final_gate(), "protocol_dependency").into_iter()
        .filter(|block| block.lines().any(|line| line == "file: src/workshop/permissions.rs"))
        .collect();
    assert!(found.is_empty(), "workshop permissions: no dependency outside base and its protocol: {found:?}");
}


#[test]
fn research_budget_uses_base_event_log() {
    let usage: Vec<_> = rows(root_metrics(), "uses").iter().filter(|usage|
        usage["file"] == "src/research_program/budget.rs" && usage["to"] == "orch"
    ).collect();
    assert!(usage.is_empty(), "research budget: event log is accessed through base: {usage:?}");
}

#[test]
fn paper_assets_are_bundled_in_the_domain() {
    let usage: Vec<_> = rows(root_metrics(), "uses").iter().filter(|usage|
        usage["from"] == "paper" && usage["symbol"] == "engine::asset"
    ).collect();
    assert!(usage.is_empty(), "paper assets: use the domain's bundled resources: {usage:?}");
}

#[test]
fn research_model_defaults_use_base() {
    let metrics = root_metrics();
    let usage: Vec<_> = rows(metrics, "uses").iter().filter(|usage|
        usage["symbol"] == "paper::models::DEFAULT_ASTRA_MODEL"
    ).collect();
    assert!(usage.is_empty(), "research defaults: callers use base::models::ASTRA: {usage:?}");
    assert!(!rows(metrics, "reexports").iter().any(|row|
        row["file"] == "src/paper/models.rs" && row["symbol"] == "base::models::ASTRA"
    ), "research defaults: the old paper model re-export is absent");
}

#[test]
fn research_uses_shared_council_types_and_defaults() {
    let metrics = root_metrics();
    let uses: Vec<_> = rows(metrics, "uses").iter().chain(rows(metrics, "reexport_uses"))
        .filter(|usage| {
            matches!(field(usage, "from"), "paper" | "research_program")
                && field(usage, "symbol").strip_prefix("council::").is_some_and(|symbol| {
                    matches!(symbol.split("::").next(),
                        Some("Status" | "Setup" | "CrossRequest" | "CrossReply" | "FABLE_MODEL" | "DEFAULT_FABLE_CAP_USD"))
                })
        }).collect();
    assert!(uses.is_empty(), "academic DTOs and defaults: shared definitions come from base: {uses:?}");
}

#[test]
fn cli_lint_and_review_store_are_installed_at_root() {
    let metrics = root_metrics();
    let bypasses: Vec<_> = rows(metrics, "uses").iter().chain(rows(metrics, "reexport_uses"))
        .filter(|usage| {
            usage["file"] == "src/cli/compose.rs"
                && (matches!(field(usage, "to"), "prose" | "slop" | "usage" | "storage")
                    && field(usage, "symbol") != "prose::install_command_factory")
        }).collect();
    assert!(bypasses.is_empty(),
        "CLI composition: root owns lint and review store dependencies: {bypasses:?}");
}
