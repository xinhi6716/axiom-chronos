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
use syn::ext::IdentExt;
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

const ROOT_ENTRY_POINTS: &[&str] = &[
    "compose_graph",
    "compose_routines",
    "install_arena_records",
    "install_cli_candidate_lint",
    "install_cli_engine_commands",
    "install_cli_evidence_gates",
    "install_cli_laya_receipt_reader",
    "install_cli_owner_lint",
    "install_cli_review_store",
    "install_cli_schedule_ports",
    "install_council_transport",
];

struct RootReferences<'a> {
    blocked: &'a BTreeSet<String>,
    depth: usize,
    found: BTreeSet<String>,
}

impl RootReferences<'_> {
    fn root_namespace(&self, parts: &[String]) -> bool {
        parts == ["crate"] || (!parts.is_empty() && parts.len() == self.depth
            && parts.iter().all(|part| part == "super"))
    }

    fn check_path(&mut self, parts: &[String]) {
        let member = if parts.first().is_some_and(|part| part == "crate") {
            parts.get(1)
        } else {
            parts.get(self.depth).filter(|_| self.root_namespace(&parts[..self.depth]))
        };
        match member.map(String::as_str) {
            Some("*") if !self.blocked.is_empty() => self.found.insert("crate-root glob".into()),
            Some(name) if self.blocked.contains(name) => self.found.insert(name.into()),
            _ => false,
        };
    }

    fn check_tokens(&mut self, tokens: proc_macro2::TokenStream) {
        use proc_macro2::TokenTree;
        let tokens: Vec<_> = tokens.into_iter().collect();
        for (index, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Group(group) => self.check_tokens(group.stream()),
                TokenTree::Ident(root) if root == "crate" => {
                    if let [TokenTree::Punct(a), TokenTree::Punct(b), member, ..] =
                        &tokens[index + 1..]
                    {
                        if a.as_char() == ':' && b.as_char() == ':' {
                            match member {
                                TokenTree::Ident(name) => {
                                    self.check_path(&[root.to_string(), name.unraw().to_string()]);
                                }
                                TokenTree::Group(group) if group.delimiter() == proc_macro2::Delimiter::Brace => {
                                    if let Ok(tree) = syn::parse2(proc_macro2::TokenStream::from(member.clone())) {
                                        self.check_use(&mut vec![root.to_string()], &tree);
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    fn check_use(&mut self, prefix: &mut Vec<String>, tree: &syn::UseTree) {
        match tree {
            syn::UseTree::Path(path) => {
                prefix.push(path.ident.unraw().to_string());
                self.check_use(prefix, &path.tree);
                prefix.pop();
            }
            syn::UseTree::Group(group) => {
                for item in &group.items {
                    self.check_use(prefix, item);
                }
            }
            leaf => {
                prefix.push(match leaf {
                    syn::UseTree::Name(name) => name.ident.unraw().to_string(),
                    syn::UseTree::Rename(rename) => rename.ident.unraw().to_string(),
                    syn::UseTree::Glob(_) => "*".into(),
                    _ => unreachable!(),
                });
                if self.root_namespace(prefix) || (prefix.last().is_some_and(|name| name == "self")
                    && self.root_namespace(&prefix[..prefix.len() - 1]))
                {
                    self.found.insert("crate-root namespace import".into());
                } else {
                    self.check_path(prefix);
                }
                prefix.pop();
            }
        }
    }
}

impl<'ast> Visit<'ast> for RootReferences<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        let parts = path.segments.iter().map(|segment| segment.ident.unraw().to_string()).collect::<Vec<_>>();
        self.check_path(&parts);
        visit::visit_path(self, path);
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        self.check_use(&mut Vec::new(), &item.tree);
    }

    fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
        if item.ident == "self" {
            self.found.insert("crate-root namespace import".into());
        }
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        self.depth += 1;
        visit::visit_item_mod(self, module);
        self.depth -= 1;
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        visit::visit_macro(self, node);
        self.check_tokens(node.tokens.clone());
    }
}

#[test]
fn only_composition_entry_points_may_be_named_at_crate_root() {
    let repo = common::repo_root();
    let blocked = parse(&repo, "src/lib.rs").items.into_iter().filter_map(|item| match item {
        syn::Item::Const(item) => Some(item.ident.unraw().to_string()),
        syn::Item::Static(item) => Some(item.ident.unraw().to_string()),
        syn::Item::Fn(item) if !ROOT_ENTRY_POINTS.iter().any(|name| item.sig.ident == *name) => {
            Some(item.sig.ident.unraw().to_string())
        }
        _ => None,
    }).collect();
    let mut violations = Vec::new();
    for file in rust_paths(&repo).into_iter().filter(|file| {
        file.starts_with("src/") && !file.starts_with("src/bin/")
            && !matches!(file.as_str(), "src/lib.rs" | "src/main.rs")
    }) {
        let depth = file.matches('/').count() - usize::from(file.ends_with("/mod.rs"));
        let mut references = RootReferences { blocked: &blocked, depth, found: BTreeSet::new() };
        references.visit_file(&parse(&repo, &file));
        violations.extend(references.found.into_iter().map(|name| format!("{file}: {name}")));
    }
    assert!(violations.is_empty(),
        "crate root: only allowlisted compose/install functions may be named outside entry files:\n{}",
        violations.join("\n"));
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
    counted_uses(
        rows(metrics, "uses").iter().chain(rows(metrics, "reexport_uses")).filter(|usage| {
            matches!(field(usage, "from"), "desktop" | "cli")
                && !matches!(field(usage, "to"), "base" | "seams")
                && measured.protocol_targets.get(field(usage, "symbol")) != Some(&Some(protocol::Protocol::Service))
        }),
    )
}

fn restored_domain_uses(metrics: &Value) -> Value {
    counted_uses(rows(metrics, "uses").iter().filter(|usage| {
        match (field(usage, "from"), field(usage, "to")) {
            ("cli", "research_program") => matches!(
                field(usage, "file"), "src/cli/research_budget.rs" | "src/cli/sessions.rs"
            ),
            ("bridge", "paper")
            | ("paper", "council" | "engine" | "usage")
            | ("research_program", "council" | "engine") => true,
            _ => false,
        }
    }))
}

fn counted_uses<'a>(usages: impl Iterator<Item = &'a Value>) -> Value {
    let mut counts = BTreeMap::new();
    for usage in usages {
        let key = (
            field(usage, "from"), field(usage, "to"), field(usage, "file"),
            field(usage, "symbol"), usage["test_only"].as_bool().expect("use test_only flag"),
        );
        let count = counts.entry(key).or_insert(0usize);
        *count = count.checked_add(1).expect("crate map use count overflow");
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
    json!({
        "outside_layer4": outside_layer4(metrics, &classified(repo, metrics)),
        "am211_direct_edges": restored_domain_uses(metrics),
    })
}

#[test]
fn codegraph_deleted() {
    let paths = codegraph_paths(&common::repo_root());
    assert!(paths.is_empty(), "codegraph: legacy wrapper and its module must be absent: {paths:?}");
}

#[test]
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
#[ignore = "PB-51, AM-202 and AM-208: this branch retains fan-out targets above the strict R4 limits"]
fn fan_out_within_structure() {
    let excess = rule_diagnostics(root_final_gate(), "fan_out_target");
    assert!(excess.is_empty(), "ruled fan-out: every module must fit its target:\n{}", excess.join("\n\n"));
}

#[test]
#[ignore = "PB-51, AM-202, AM-208 and AM-211: paper still names council, engine and usage directly"]
fn paper_fan_out_fits_ruled_target() {
    let targets = root_metrics()["fan_out"]["paper"].as_array().unwrap();
    assert!(
        targets.iter().all(|target| matches!(target.as_str(), Some("base" | "research_program" | "seams"))),
        "paper fan-out: use only the ruled base, research_program and seams targets: {targets:?}"
    );
}

#[test]
#[ignore = "PB-51, AM-202, AM-208 and AM-211: bridge paper providers still depend directly on paper"]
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
#[ignore = "PB-51, AM-202 and AM-208: 36 old-sink symbols remain in protected or pinned paths"]
fn no_reexport_at_old_sink_path() {
    let reexports = old_sink_reexports(root_metrics());
    assert!(reexports.is_empty(), "old sinks: no base or seams re-export at an old path: {reexports:?}");
}

#[test]
#[ignore = "PB-51, AM-202 and AM-208: desktop and CLI presentation bypass remains"]
fn desktop_cli_edges_only_to_base_seams_protocol() {
    let repo = common::repo_root();
    let bypasses = classified(&repo, root_metrics());
    assert!(bypasses.presentation.is_empty(),
        "R4 presentation: the bypass class must be empty ({} rows): {:?}", class_rows(&bypasses.presentation), bypasses.presentation);
}

#[test]
#[ignore = "PB-51, AM-202 and AM-208: desktop and protected non-desktop research bypass remains"]
fn research_edges_only_through_seams() {
    let repo = common::repo_root();
    let bypasses = classified(&repo, root_metrics());
    assert!(bypasses.research.is_empty(),
        "R4 research: the bypass class must be empty ({} rows): {:?}", class_rows(&bypasses.research), bypasses.research);
}

#[test]
#[ignore = "PB-51, AM-202 and AM-208: full R4 final still reports the recorded 3.1 residuals"]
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

const REFRESH: &str = "tools/arch/refresh_arch_close.json";

fn bypass_deferrals(class: &bypass::ClassMap) -> Vec<Value> {
    class.iter().flat_map(|((from, to), files)| {
        files.iter().map(move |(file, row)| {
            json!({"from": from, "to": to, "file": file, "uses": row.uses, "test_only": row.test_only})
        })
    }).collect()
}

fn root_deferrals() -> &'static Value {
    static DEFERRALS: OnceLock<Value> = OnceLock::new();
    DEFERRALS.get_or_init(measured_deferrals)
}

fn measured_deferrals() -> Value {
    let repo = common::repo_root();
    let metrics = root_metrics();
    let measured = classified(&repo, metrics);
    let baseline = read_json(&repo, "engine/arch/baseline.json");
    let mut extra_targets = BTreeMap::new();
    for (module, current) in metrics["fan_out"].as_object().expect("measured fan-out") {
        let allowed = baseline["fan_out"].get(module).and_then(Value::as_array)
            .map(Vec::as_slice).unwrap_or_default();
        let extra: Vec<_> = current.as_array().expect("measured fan-out targets").iter()
            .filter(|target| !allowed.contains(target)).collect();
        if !extra.is_empty() {
            extra_targets.insert(module, extra);
        }
    }
    let reexports: Vec<_> = old_sink_reexports(metrics).into_iter().map(|row| {
        json!({"from": row["from"], "to": row["to"], "file": row["file"], "symbol": row["symbol"]})
    }).collect();
    json!({
        "presentation_bypass": bypass_deferrals(&measured.presentation),
        "research_bypass": bypass_deferrals(&measured.research),
        "old_sink_reexports": reexports,
        "fan_out_unrecorded": extra_targets,
        "fan_out_target": rule_diagnostics(root_final_gate(), "fan_out_target"),
        "domain_edges": metrics["domain_edges"],
        "am211_direct_edges": restored_domain_uses(metrics),
    })
}

fn bypass_totals<'a>(selected: impl Iterator<Item = &'a Value> + Clone) -> (usize, u64) {
    let uses = selected.clone().try_fold(0_u64, |count, row| {
        count.checked_add(row["uses"].as_u64().expect("bypass per-file uses"))
    }).expect("bypass count overflow");
    (selected.count(), uses)
}

#[test]
fn release_3_0_bypasses_do_not_grow() {
    let measured = root_deferrals();
    for (class, from, rows_limit, uses_limit) in [
        ("presentation_bypass", "desktop", 174, 1548),
        ("presentation_bypass", "cli", 41, 225),
        ("research_bypass", "desktop", 21, 512),
        ("research_bypass", "bridge", 1, 5),
        ("research_bypass", "cli", 2, 11),
        ("research_bypass", "paper", 5, 22),
        ("research_bypass", "research_program", 10, 37),
    ] {
        let (rows_now, uses_now) =
            bypass_totals(rows(measured, class).iter().filter(|row| row["from"] == from));
        assert!(
            rows_now <= rows_limit && uses_now <= uses_limit,
            "3.0 {from} {class}: measured ({rows_now}, {uses_now}) exceeds ({rows_limit}, {uses_limit})"
        );
    }
    let (rows_now, uses_now) = bypass_totals(
        rows(measured, "research_bypass").iter().filter(|row| row["from"] != "desktop"),
    );
    assert!(rows_now <= 18 && uses_now <= 75,
        "3.0 non-desktop research bypass: measured ({rows_now}, {uses_now}) exceeds (18, 75)");
}

const FAN_OUT_LIMITS: &[(&str, usize)] = &[
    ("app", 6),
    ("board", 2),
    ("bridge", 15),
    ("cli", 22),
    ("codex", 2),
    ("compute", 3),
    ("council", 7),
    ("desktop", 21),
    ("engine", 8),
    ("evolve", 9),
    ("goal", 3),
    ("graph", 9),
    ("hook", 6),
    ("host", 5),
    ("laya", 6),
    ("linux", 1),
    ("memory", 3),
    ("modes", 8),
    ("orch", 4),
    ("paper", 6),
    ("playbook", 1),
    ("provenance", 2),
    ("research_program", 6),
    ("research_workspace", 4),
    ("review", 6),
    ("routines", 2),
    ("sandbox", 1),
    ("seams", 1),
    ("service", 12),
    ("session", 12),
    ("setup", 3),
    ("slop", 1),
    ("storage", 1),
    ("usage", 2),
    ("verify_harness", 1),
    ("workshop", 5),
];

#[test]
fn release_3_0_reexports_and_fan_out_do_not_grow() {
    let actual = root_deferrals();
    for (key, limit) in [("old_sink_reexports", 36), ("fan_out_target", 4)] {
        let current = rows(actual, key).len();
        assert!(current <= limit, "3.0 {key}: measured {current} exceeds {limit}");
    }
    let actual_targets = root_metrics()["fan_out"].as_object().expect("measured fan-out");
    let total: usize = actual_targets.values().map(|targets| targets.as_array().expect("targets").len()).sum();
    assert!(total <= 206, "3.0 fan-out: measured {total} exceeds 206 total targets");
    let limits: BTreeMap<_, _> = FAN_OUT_LIMITS.iter().copied().collect();
    for (module, targets) in actual_targets {
        let current = targets.as_array().expect("current targets").len();
        let limit = limits.get(module.as_str()).copied().unwrap_or(0);
        assert!(current <= limit, "3.0 {module} fan-out: measured {current} exceeds {limit}");
    }
}

#[test]
fn release_3_0_domain_edges_do_not_grow() {
    let edges = rows(root_metrics(), "domain_edges");
    let deferred = json!({
        "from": "bridge", "to": "paper", "files": ["src/bridge/paper_tool.rs"], "test_only": false,
    });
    assert!(edges.is_empty() || edges == [deferred],
        "3.0 guarded domain edges: only the AM-211 bridge to paper edge is deferred: {edges:?}");
}

#[test]
fn release_3_1_deferrals_equal_the_measurement() {
    let refreshed = read_json(&common::repo_root(), REFRESH);
    assert_eq!(
        &refreshed["deferrals_3_1"], root_deferrals(),
        "3.1 deferrals must exactly describe the current architecture residuals"
    );
}
