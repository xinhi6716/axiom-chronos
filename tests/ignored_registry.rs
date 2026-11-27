mod common;

use axiom::base::proc::cmd;
use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};
use syn::{
    punctuated::Punctuated,
    visit::{self, Visit},
    Attribute, Expr, Ident, Meta, Token,
};

const MODULE_IDS: &[&str] = &[
    "ab-freeze", "ab-run", "accept-gate", "arch-close", "arch-core-cycles", "arch-ignores",
    "arch-live", "arch-metrics", "arch-split-mesh", "arch-split-overlays", "arch-split-panels",
    "arch-split-research", "arch-split-run", "arch-split-shell", "arch-split-wishes", "bench",
    "briefs", "capture-harness", "captures-final", "core-session", "council", "council-followup",
    "council-gate", "design-arms", "desk-gates", "desk-mini", "desk-modes", "desk-overlays",
    "desk-panels", "desk-run", "desk-shell", "desk-wishes", "docs", "engine-integration",
    "evolve-loop", "formal-verify", "hygiene", "investigate", "laya-distill", "modes-followup",
    "orch-core", "orch-stubs", "perf-final", "playbook-router", "prompts", "proof-receipts",
    "prose-lint", "pstack-drift-guard", "pstack-gates", "pstack-skills", "pstack-stubs",
    "receipts", "registry", "release", "research-fixes", "ro-sandbox", "scheduler", "serve-steer",
    "slop-lint", "supervise", "verify-harness", "visual-shared", "watch", "worktrees",
];

const BETA1_MARKER: &str = "3.0.0-beta.1";
const REGISTRY_PATH: &str = "engine/arch/ignored.toml";
const DESKTOP_ARCH_PATH: &str = "tests/desktop_architecture.rs";
const LAYOUT_MATRIX_PATH: &str = "tests/desktop-smoke/tests/layout_matrix.rs";
const FAULT_MATRIX_PATH: &str = "tests/desktop-smoke/tests/fault_matrix.rs";
const DESKTOP_SMOKE_MANIFEST: &str = "tests/desktop-smoke/Cargo.toml";
const COMPILED_HARNESSES: [(&str, &str, &str); 3] = [
    (DESKTOP_ARCH_PATH, "Cargo.toml", "desktop_architecture"),
    (LAYOUT_MATRIX_PATH, DESKTOP_SMOKE_MANIFEST, "layout_matrix"),
    (FAULT_MATRIX_PATH, DESKTOP_SMOKE_MANIFEST, "fault_matrix"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
enum Resolution {
    Remove,
    ManualRunner { runner: String },
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum EntryKind {
    Ignore,
    GroupSkip { group: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RegistryEntry {
    line: usize,
    kind: EntryKind,
    file: String,
    test: String,
    reason: String,
    owner: String,
    resolution: Resolution,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FoundEntry {
    kind: EntryKind,
    file: String,
    test: String,
    source_reasons: Vec<String>,
}

fn contains_beta1(text: &str) -> bool {
    text.to_ascii_lowercase().contains(BETA1_MARKER)
}

fn toml_string(value: &str) -> Option<String> {
    if let Some(literal) = value.strip_prefix('\'') {
        let (text, rest) = literal.split_once('\'')?;
        let rest = rest.trim();
        return (rest.is_empty() || rest.starts_with('#')).then(|| text.to_owned());
    }
    let mut stream = serde_json::Deserializer::from_str(value).into_iter::<String>();
    let text = stream.next()?.ok()?;
    let rest = value[stream.byte_offset()..].trim();
    (rest.is_empty() || rest.starts_with('#')).then_some(text)
}

fn valid_repo_rs_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && !path.starts_with('/')
        && path.ends_with(".rs")
        && (path.starts_with("src/") || path.starts_with("tests/"))
        && Path::new(path).components().all(|c| matches!(c, Component::Normal(_)))
}

fn parse_registry(text: &str) -> Result<Vec<RegistryEntry>, Vec<String>> {
    struct RawEntry { line: usize, header: String, fields: BTreeMap<String, String> }
    let mut errors = Vec::new();
    let mut raw_entries: Vec<RawEntry> = Vec::new();
    let mut saw_version = false;

    for (index, raw) in text.lines().enumerate() {
        let line_no = index + 1;
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') {
            if matches!(line, "[[ignore]]" | "[[group_skip]]") {
                raw_entries.push(RawEntry { line: line_no, header: line.to_owned(), fields: BTreeMap::new() });
            } else {
                errors.push(format!("{REGISTRY_PATH}:{line_no}: unsupported table header {line:?}"));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            errors.push(format!("{REGISTRY_PATH}:{line_no}: expected key = value"));
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if raw_entries.is_empty() {
            if line == "version = 1" && !saw_version {
                saw_version = true;
            } else {
                errors.push(format!("{REGISTRY_PATH}:{line_no}: unexpected header key {key:?} = {value:?}"));
            }
            continue;
        }
        let Some(parsed) = toml_string(value) else {
            errors.push(format!("{REGISTRY_PATH}:{line_no}: invalid string value for {key:?}"));
            continue;
        };
        let current = raw_entries.last_mut().expect("entry exists");
        if current.fields.insert(key.to_owned(), parsed).is_some() {
            errors.push(format!("{REGISTRY_PATH}:{line_no}: duplicate key {key:?} in entry starting at line {}", current.line));
        }
    }

    if !saw_version {
        errors.push(format!("{REGISTRY_PATH}: missing version = 1 header"));
    }
    let mut entries = Vec::with_capacity(raw_entries.len());
    let mut seen = BTreeSet::new();
    let module_set: BTreeSet<&str> = MODULE_IDS.iter().copied().collect();

    for raw in raw_entries {
        let is_group_skip = raw.header == "[[group_skip]]";
        let allowed: &[&str] = if is_group_skip {
            &["file", "group", "test", "reason", "owner", "resolution", "runner"]
        } else {
            &["file", "test", "reason", "owner", "resolution", "runner"]
        };
        for key in raw.fields.keys() {
            if !allowed.contains(&key.as_str()) {
                errors.push(format!("{REGISTRY_PATH}:{}: unknown key {key:?}", raw.line));
            }
        }
        let file = raw.fields.get("file").cloned().unwrap_or_default();
        if !valid_repo_rs_path(&file) {
            errors.push(format!("{REGISTRY_PATH}:{}: invalid file path {file:?}", raw.line));
        }
        let test = raw.fields.get("test").cloned().unwrap_or_default();
        if test.is_empty() || test.trim() != test || test.chars().any(char::is_whitespace) {
            errors.push(format!("{REGISTRY_PATH}:{}: invalid test name {test:?}", raw.line));
        }
        let reason = raw.fields.get("reason").cloned().unwrap_or_default();
        if reason.trim().is_empty() {
            errors.push(format!("{REGISTRY_PATH}:{}: missing reason", raw.line));
        } else if contains_beta1(&reason) {
            errors.push(format!("{REGISTRY_PATH}:{}: reason must not contain {BETA1_MARKER}: {reason:?}", raw.line));
        }
        let owner = raw.fields.get("owner").cloned().unwrap_or_default();
        if !module_set.contains(owner.as_str()) {
            errors.push(format!("{REGISTRY_PATH}:{}: unknown owner module {owner:?}", raw.line));
        }
        let runner = raw.fields.get("runner").cloned();
        let resolution = match raw.fields.get("resolution").map(String::as_str) {
            Some("remove") => {
                if runner.is_some() {
                    errors.push(format!("{REGISTRY_PATH}:{}: remove entry must not specify runner", raw.line));
                }
                Resolution::Remove
            }
            Some("manual_runner") => match runner {
                Some(value) if !value.trim().is_empty() => {
                    if contains_beta1(&value) {
                        errors.push(format!("{REGISTRY_PATH}:{}: runner must not contain {BETA1_MARKER}: {value:?}", raw.line));
                    }
                    Resolution::ManualRunner { runner: value }
                }
                _ => {
                    errors.push(format!("{REGISTRY_PATH}:{}: manual_runner requires non-empty runner", raw.line));
                    Resolution::ManualRunner { runner: String::new() }
                }
            },
            other => {
                errors.push(format!("{REGISTRY_PATH}:{}: invalid resolution {other:?}", raw.line));
                Resolution::Remove
            }
        };
        let kind = if is_group_skip {
            let group = raw.fields.get("group").cloned().unwrap_or_default();
            if group.trim().is_empty() {
                errors.push(format!("{REGISTRY_PATH}:{}: group_skip requires non-empty group", raw.line));
            } else if file != DESKTOP_ARCH_PATH {
                errors.push(format!("{REGISTRY_PATH}:{}: group_skip file must be {DESKTOP_ARCH_PATH}, got {file:?}", raw.line));
            } else if test != format!("{group}::violations") {
                errors.push(format!("{REGISTRY_PATH}:{}: group_skip test {test:?} must equal {group}::violations", raw.line));
            }
            EntryKind::GroupSkip { group }
        } else {
            EntryKind::Ignore
        };
        if !file.is_empty() && !test.is_empty() && !seen.insert((file.clone(), test.clone())) {
            errors.push(format!("{REGISTRY_PATH}:{}: duplicate registry entry for {file}::{test}", raw.line));
        }
        entries.push(RegistryEntry { line: raw.line, kind, file, test, reason, owner, resolution });
    }
    if errors.is_empty() { Ok(entries) } else { Err(errors) }
}

fn clean_ident(ident: &Ident) -> String {
    let raw = ident.to_string();
    raw.strip_prefix("r#").unwrap_or(&raw).to_owned()
}

fn collect_ignore_reasons(meta: &Meta, out: &mut Vec<String>) -> syn::Result<()> {
    if meta.path().is_ident("ignore") {
        let reason = match meta {
            Meta::NameValue(v) => match &v.value {
                Expr::Lit(expr) => match &expr.lit {
                    syn::Lit::Str(text) => text.value(),
                    _ => String::new(),
                },
                _ => String::new(),
            },
            _ => String::new(),
        };
        out.push(reason);
    } else if let Meta::List(list) = meta {
        if list.path.is_ident("cfg_attr") {
            let args = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)?;
            for item in args.iter().skip(1) {
                collect_ignore_reasons(item, out)?;
            }
        }
    }
    Ok(())
}

fn attrs_ignore_reasons(attrs: &[Attribute]) -> syn::Result<Vec<String>> {
    let mut reasons = Vec::new();
    for attr in attrs {
        collect_ignore_reasons(&attr.meta, &mut reasons)?;
    }
    Ok(reasons)
}

fn bracket_tokens_contain_ignore(stream: TokenStream) -> bool {
    stream.into_iter().any(|tree| match tree {
        TokenTree::Ident(ident) => ident == "ignore",
        TokenTree::Group(group) => bracket_tokens_contain_ignore(group.stream()),
        _ => false,
    })
}

fn tokens_contain_ignore_attr(stream: TokenStream) -> bool {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    for index in 0..trees.len() {
        match &trees[index] {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                if let Some(TokenTree::Group(group)) = trees.get(index + 1) {
                    if group.delimiter() == Delimiter::Bracket && bracket_tokens_contain_ignore(group.stream()) {
                        return true;
                    }
                }
            }
            TokenTree::Group(group) if tokens_contain_ignore_attr(group.stream()) => return true,
            _ => {}
        }
    }
    false
}

struct FileScanner<'a> {
    file: &'a str,
    modules: Vec<String>,
    found: BTreeMap<String, Vec<String>>,
    errors: Vec<String>,
}

impl FileScanner<'_> {
    fn qualified(&self, name: &str) -> String {
        if self.modules.is_empty() { name.to_owned() } else { format!("{}::{name}", self.modules.join("::")) }
    }

    fn is_known_skip_macro(&self, name: &str) -> bool {
        (self.file == DESKTOP_ARCH_PATH && name == "group_tests")
            || (self.file == LAYOUT_MATRIX_PATH && name == "group")
            || (self.file == FAULT_MATRIX_PATH && name == "groups")
    }

    fn check_fn_attrs(&mut self, ident: &Ident, attrs: &[Attribute]) {
        match attrs_ignore_reasons(attrs) {
            Ok(reasons) if !reasons.is_empty() => {
                let test = self.qualified(&clean_ident(ident));
                self.found.entry(test).or_default().extend(reasons);
            }
            Ok(_) => {}
            Err(error) => self.errors.push(format!("{}: invalid ignore attribute: {error}", self.file)),
        }
    }
}

impl<'ast> Visit<'ast> for FileScanner<'_> {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        if let Some((_, items)) = &node.content {
            self.modules.push(clean_ident(&node.ident));
            for item in items { self.visit_item(item); }
            self.modules.pop();
        }
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        self.check_fn_attrs(&node.sig.ident, &node.attrs);
        visit::visit_item_fn(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        self.check_fn_attrs(&node.sig.ident, &node.attrs);
        visit::visit_impl_item_fn(self, node);
    }

    fn visit_macro(&mut self, node: &'ast syn::Macro) {
        if tokens_contain_ignore_attr(node.tokens.clone()) {
            let name = &node.path.segments.last().expect("macro path").ident;
            self.errors.push(format!("{}: unhandled macro `{name}!` takes #[ignore]", self.file));
        }
    }

    fn visit_item_macro(&mut self, node: &'ast syn::ItemMacro) {
        if node.mac.path.is_ident("macro_rules") {
            let name = node.ident.as_ref().map(clean_ident).unwrap_or_else(|| "<unnamed>".into());
            if tokens_contain_ignore_attr(node.mac.tokens.clone()) && !self.is_known_skip_macro(&name) {
                self.errors.push(format!("{}: unhandled macro_rules! `{name}` defines #[ignore]", self.file));
            }
            return;
        }
        self.visit_macro(&node.mac);
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir).map_err(|e| format!("cannot read directory {}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| format!("cannot read entry in {}: {e}", dir.display()))?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|e| format!("cannot stat {}: {e}", path.display()))?;
        if file_type.is_dir() {
            let name = entry.file_name();
            if name != "target" && name != ".git" {
                collect_rs_files(&path, out)?;
            }
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

fn scan_tree(repo: &Path) -> Result<Vec<FoundEntry>, Vec<String>> {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    for root in ["src", "tests"] {
        let dir = repo.join(root);
        if let Err(error) = collect_rs_files(&dir, &mut files) {
            errors.push(error);
        }
    }
    files.sort();
    let mut found = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(repo)
            .map_err(|e| vec![format!("path prefix error for {}: {e}", path.display())])?
            .to_string_lossy()
            .replace('\\', "/");
        let source = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) => { errors.push(format!("cannot read {relative}: {e}")); continue; }
        };
        let parsed = match syn::parse_file(&source) {
            Ok(ast) => ast,
            Err(e) => { errors.push(format!("cannot parse {relative}: {e}")); continue; }
        };
        let mut scanner = FileScanner { file: &relative, modules: Vec::new(), found: BTreeMap::new(), errors: Vec::new() };
        for item in &parsed.items { scanner.visit_item(item); }
        errors.extend(scanner.errors);
        for (test, source_reasons) in scanner.found {
            found.push(FoundEntry { kind: EntryKind::Ignore, file: relative.clone(), test, source_reasons });
        }
    }
    if errors.is_empty() { Ok(found) } else { Err(errors) }
}

fn reconcile(repo: &Path) -> Result<Vec<RegistryEntry>, Vec<String>> {
    let text = fs::read_to_string(repo.join(REGISTRY_PATH))
        .map_err(|e| vec![format!("missing or unreadable {REGISTRY_PATH}: {e}")])?;
    let mut errors = Vec::new();
    let entries = parse_registry(&text).unwrap_or_else(|e| { errors.extend(e); Vec::new() });
    let mut found = scan_tree(repo).unwrap_or_else(|e| { errors.extend(e); Vec::new() });
    if !errors.is_empty() { return Err(errors); }
    add_compiled_ignores(repo, &mut found).map_err(|error| vec![error])?;

    let by_key: BTreeMap<_, _> = entries
        .iter()
        .map(|entry| ((entry.kind.clone(), entry.file.clone(), entry.test.clone()), entry))
        .collect();
    let mut found_keys = BTreeSet::new();
    for item in &found {
        let key = (item.kind.clone(), item.file.clone(), item.test.clone());
        found_keys.insert(key.clone());
        if !by_key.contains_key(&key) {
            match &item.kind {
                EntryKind::Ignore => errors.push(format!("unregistered ignore: {}::{}", item.file, item.test)),
                EntryKind::GroupSkip { group } => errors.push(format!("unregistered group_skip: {} {} ({})", item.file, group, item.test)),
            }
        }
    }
    for entry in &entries {
        let key = (entry.kind.clone(), entry.file.clone(), entry.test.clone());
        if !found_keys.contains(&key) {
            errors.push(format!("stale registry entry (line {}): {}::{}", entry.line, entry.file, entry.test));
        }
    }
    if errors.is_empty() { Ok(entries) } else { Err(errors) }
}

fn write_file(root: &Path, relative: &str, content: &str) {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn base_fixture() -> tempfile::TempDir {
    let dir = common::temp();
    write_file(dir.path(), "src/lib.rs", "pub fn ok() {}\n");
    write_file(dir.path(), "tests/ok.rs", "#[test]\nfn runs() {}\n");
    dir
}

fn compiled_ignored_names(repo: &Path, manifest: &str, target: &str) -> Result<BTreeSet<String>, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = cmd(cargo)
        .current_dir(repo)
        .args(["test", "--locked", "--offline", "--manifest-path", manifest, "--test", target])
        .args(["--", "--list", "--ignored"])
        .output()
        .map_err(|e| format!("cannot list ignored tests for {target}: {e}"))?;
    if !output.status.success() {
        return Err(format!("cannot list ignored tests for {target}: {}\n{}", output.status, String::from_utf8_lossy(&output.stderr)));
    }
    let stdout = String::from_utf8(output.stdout).map_err(|e| format!("invalid test listing for {target}: {e}"))?;
    let mut lines = stdout.trim_end().lines();
    let summary = lines.next_back();
    let names: BTreeSet<_> = lines.filter_map(|line| line.strip_suffix(": test").map(str::to_owned)).collect();
    let unit = if names.len() == 1 { "test" } else { "tests" };
    if summary != Some(format!("{} {unit}, 0 benchmarks", names.len()).as_str()) {
        return Err(format!("invalid ignored test count for {target}: {stdout}"));
    }
    Ok(names)
}

fn add_compiled_ignores(repo: &Path, found: &mut Vec<FoundEntry>) -> Result<(), String> {
    for (file, manifest, target) in COMPILED_HARNESSES {
        if !repo.join(file).try_exists().map_err(|e| format!("cannot check {file}: {e}"))? {
            continue;
        }
        for test in compiled_ignored_names(repo, manifest, target)? {
            if found.iter().any(|entry| entry.file == file && entry.test == test) {
                continue;
            }
            let kind = match (file, test.strip_suffix("::violations")) {
                (DESKTOP_ARCH_PATH, Some(group)) => EntryKind::GroupSkip { group: group.to_owned() },
                _ => EntryKind::Ignore,
            };
            found.push(FoundEntry { kind, file: file.to_owned(), test, source_reasons: Vec::new() });
        }
    }
    Ok(())
}

fn write_fixture_manifest(root: &Path, name: &str) {
    write_file(root, "Cargo.toml", &format!("[package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2021\"\n\n[workspace]\n"));
    write_file(root, "Cargo.lock", &format!("version = 4\n\n[[package]]\nname = \"{name}\"\nversion = \"0.0.0\"\n"));
}

#[test]
fn every_ignore_registered() {
    let repo = common::repo_root();
    let result = reconcile(&repo);
    assert!(
        result.is_ok(),
        "engine/arch/ignored.toml must exist and reconcile every ignore and group skip:\n{}",
        result.err().unwrap_or_default().join("\n")
    );
    assert!(!result.unwrap().is_empty(), "real checkout must register its active manual runners and tracked skips");
}

#[test]
fn known_macro_definition_cannot_hide_compiled_ignores() {
    let dir = base_fixture();
    let repo = dir.path();
    write_fixture_manifest(repo, "ignore-macro-definition-fixture");
    write_file(repo, REGISTRY_PATH, "version = 1\n\n[[group_skip]]\nfile = \"tests/desktop_architecture.rs\"\ngroup = \"tokens::mini\"\ntest = \"tokens::mini::violations\"\nreason = \"migration pending\"\nowner = \"desk-gates\"\nresolution = \"remove\"\n");
    let source = r#"
        macro_rules! group_tests {
            ($($name:ident $(: $skip:literal)?),*) => {
                $(mod $name { #[test] $(#[ignore = $skip])? fn violations() {} })*
            };
        }
        mod tokens { group_tests!(root, mini: "pending"); }
    "#;
    let check = |source: &str| {
        write_file(repo, DESKTOP_ARCH_PATH, source);
        reconcile(repo)
    };
    assert!(check(source).is_ok(), "the compiled registered macro skip must pass");
    let changed = source.replace("$(#[ignore = $skip])?", "#[ignore] $(#[doc = $skip])?");
    let result = check(&changed);
    assert!(matches!(&result, Err(errors) if errors.iter().any(|error| error.contains("unregistered group_skip") && error.contains("tokens::root::violations"))),
        "the registry gate must reject a new compiled macro ignore even when its invocation did not change: {result:?}");
    let changed = source.replace("$(#[ignore = $skip])?", "$(#[doc = $skip])?");
    let result = check(&changed);
    assert!(matches!(&result, Err(errors) if errors.iter().any(|error| error.contains("stale registry entry") && error.contains("tokens::mini::violations"))),
        "the registry gate must also reject a stale macro skip after the compiler enables the test: {result:?}");
}

#[test]
fn owned_files_resolved_without_beta1_reasons() {
    let repo = common::repo_root();
    let found = scan_tree(&repo).expect("test sources must be readable and valid");
    let entries = parse_registry(&fs::read_to_string(repo.join(REGISTRY_PATH)).unwrap()).unwrap();
    assert!(!found.iter().any(|entry| entry.file == "tests/graph_seed_words.rs" && entry.test == "print_after"),
        "tests/graph_seed_words.rs::print_after must be enabled by default (not #[ignore])");
    for (file, test) in [
        ("tests/graph_ab_live.rs", "live_graph_ab"),
        ("tests/graph_seed_words.rs", "write_baseline"),
        ("tests/scheduler_wall_clock.rs", "scheduler_wall_clock_development"),
        ("tests/resume_201.rs", "heldout_rram_copy"),
        ("tests/desktop-smoke/tests/ux_before.rs", "a0_record_before"),
    ] {
        let item = found.iter().find(|i| i.file == file && i.test == test)
            .unwrap_or_else(|| panic!("{file}::{test} must remain an ignored manual runner"));
        assert!(
            item.source_reasons.iter().all(|r| !r.trim().is_empty() && !contains_beta1(r)),
            "{file}::{test} must declare a non-empty non-beta.1 #[ignore = ...] reason, got {:?}",
            item.source_reasons
        );
        let entry = entries.iter().find(|e| e.file == file && e.test == test)
            .unwrap_or_else(|| panic!("{file}::{test} missing from registry"));
        assert!(matches!(entry.resolution, Resolution::ManualRunner { .. }), "{file}::{test} must be registered as manual_runner");
    }
}

#[test]
fn embedded_engine_includes_ignored_registry() {
    let repo = common::repo_root();
    let embedded = axiom::engine::asset("arch/ignored.toml");
    assert!(embedded.is_some(), "engine::asset(\"arch/ignored.toml\") must expose the embedded ignore registry");
    let disk = fs::read_to_string(repo.join(REGISTRY_PATH)).expect("engine/arch/ignored.toml must exist on disk");
    assert_eq!(embedded.unwrap().replace("\r\n", "\n"), disk.replace("\r\n", "\n"), "embedded arch/ignored.toml must match disk");
}

#[test]
fn heldout_registry_does_not_embed_default_home_paths() {
    let registry = axiom::engine::asset("arch/ignored.toml").expect("embedded registry");
    assert!(!registry.contains("~/.axiom"), "embedded ignore registry exposes a private default-home path");
}

#[test]
fn p3_registry_names_the_complete_evidence_command() {
    let entries = parse_registry(axiom::engine::asset("arch/ignored.toml").expect("embedded registry")).unwrap();
    for test in ["p3_manual", "p3_events_holder"] {
        let entry = entries.iter().find(|row| row.file == "tests/p3_repro.rs" && row.test == test).unwrap();
        let Resolution::ManualRunner { runner } = &entry.resolution else { panic!("{test} needs a runner") };
        for arg in ["tools/investigate/p3.py", "--binary", "--source-store", "--output", "results.json"] {
            assert!(runner.contains(arg), "{test} E3 runner must specify {arg}: {runner}");
        }
    }
}

#[test]
fn slop_lint_parses_real_ignored_registry() {
    let repo = common::repo_root();
    let registry_path = repo.join(REGISTRY_PATH);
    assert!(registry_path.is_file(), "engine/arch/ignored.toml must exist on disk for slop-lint S04 schema verification");
    let real_registry = fs::read_to_string(&registry_path).unwrap();
    let temp = common::temp();
    let git = |args: &[&str]| {
        let out = cmd("git").current_dir(temp.path()).args(args).output().unwrap();
        assert!(out.status.success(), "git {} failed: {}", args.join(" "), String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    write_file(temp.path(), "src/lib.rs", "pub fn seed() {}\n");
    write_file(temp.path(), REGISTRY_PATH, &real_registry);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    let base = git(&["rev-parse", "HEAD"]);

    write_file(temp.path(), "tests/new_manual.rs", "#[test]\n#[ignore = \"runs manual verification step\"]\nfn manual_check() {}\n");
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "unregistered"]);
    let unregistered = git(&["rev-parse", "HEAD"]);
    let violations = axiom::slop::lint_diff(temp.path(), &base, &unregistered, None)
        .expect("slop::lint_diff must parse real engine/arch/ignored.toml without schema error");
    assert!(violations.iter().any(|v| v.rule_id == "S04"), "unregistered ignore must trigger S04 against real registry: {violations:?}");

    let extended = format!("{real_registry}\n[[ignore]]\nfile = \"tests/new_manual.rs\"\ntest = \"manual_check\"\nreason = \"runs manual verification step\"\nowner = \"release\"\nresolution = \"manual_runner\"\nrunner = \"release manual step\"\n");
    write_file(temp.path(), REGISTRY_PATH, &extended);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "registered"]);
    let registered = git(&["rev-parse", "HEAD"]);
    let after = axiom::slop::lint_diff(temp.path(), &base, &registered, None)
        .expect("slop::lint_diff must accept extended real engine/arch/ignored.toml");
    assert!(after.is_empty(), "registered ignore must pass S04 cleanly: {after:?}");

    let invalid = extended.replacen("version = 1", "version=1", 1);
    write_file(temp.path(), REGISTRY_PATH, &invalid);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "invalid version spelling"]);
    let invalid_head = git(&["rev-parse", "HEAD"]);
    let slop = axiom::slop::lint_diff(temp.path(), &base, &invalid_head, None);
    assert!(matches!(slop, Err(ref e) if e.kind == "slop_ignore_registry"), "S04 must reject noncanonical version: {slop:?}");
    assert!(parse_registry(&invalid).is_err(), "registry gate must reject the same noncanonical version as S04");

    let versionless = extended.replacen("version = 1", "", 1);
    write_file(temp.path(), REGISTRY_PATH, &versionless);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "missing registry version"]);
    let versionless_head = git(&["rev-parse", "HEAD"]);
    let slop = axiom::slop::lint_diff(temp.path(), &base, &versionless_head, None);
    assert!(matches!(slop, Err(ref error) if error.kind == "slop_ignore_registry"),
        "S04 must reject a present registry with no version: {slop:?}");
    assert!(parse_registry(&versionless).is_err(),
        "registry gate must reject a registry with no version header (S04 result: {slop:?})");
}

#[test]
fn missing_registry_fails() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/a.rs", "#[test]\n#[ignore]\nfn skipped() {}\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("missing or unreadable engine/arch/ignored.toml")), "got {errors:?}");
}

#[test]
fn unregistered_ignore_and_cfg_attr_fail() {
    let dir = base_fixture();
    write_file(dir.path(), "src/lib.rs", "#[cfg(test)]\nmod inner {\n    #[test]\n    #[ignore = \"kept\"]\n    fn registered() {}\n    #[test]\n    #[ignore]\n    fn stray() {}\n}\n");
    write_file(dir.path(), "tests/cond.rs", "#[test]\n#[cfg_attr(windows, cfg_attr(debug_assertions, ignore = \"cond\"))]\nfn hidden() {}\n");
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n\n[[ignore]]\nfile = \"src/lib.rs\"\ntest = \"inner::registered\"\nreason = \"kept\"\nowner = \"arch-ignores\"\nresolution = \"remove\"\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("unregistered ignore: src/lib.rs::inner::stray")), "got {errors:?}");
    assert!(errors.iter().any(|e| e.contains("unregistered ignore: tests/cond.rs::hidden")), "got {errors:?}");
}

#[test]
fn stale_entry_fails() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/a.rs", "#[test]\nfn now_enabled() {}\n");
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n\n[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"now_enabled\"\nreason = \"was skipped\"\nowner = \"arch-ignores\"\nresolution = \"remove\"\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("stale registry entry") && e.contains("tests/a.rs::now_enabled")), "got {errors:?}");
}

#[test]
fn duplicate_entry_fails() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/a.rs", "#[test]\n#[ignore]\nfn skipped() {}\n");
    write_file(
        dir.path(),
        REGISTRY_PATH,
        concat!(
            "version = 1\n\n",
            "[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"skipped\"\nreason = \"first\"\nowner = \"arch-ignores\"\nresolution = \"remove\"\n\n",
            "[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"skipped\"\nreason = \"second\"\nowner = \"arch-ignores\"\nresolution = \"remove\"\n",
        ),
    );
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("duplicate registry entry")), "got {errors:?}");
}

#[test]
fn invalid_owner_resolution_runner_and_beta1_reason_fail() {
    let dir = base_fixture();
    write_file(
        dir.path(),
        REGISTRY_PATH,
        concat!(
            "version = 1\n\n[[entry]]\n",
            "[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"t1\"\nreason = \"3.0.0-beta.1: legacy\"\nowner = \"not-a-module\"\nresolution = \"manual_runner\"\n\n",
            "[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"t2\"\nreason = \"3.0.0-BETA.1 uppercase\"\nowner = \"arch-ignores\"\nresolution = \"remove\"\nrunner = \"should not exist\"\nextra = \"bad\"\n\n",
            "[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"t3\"\nreason = \"   \"\nowner = \"arch-ignores\"\nresolution = \"bogus\"\n",
        ),
    );
    let errors = reconcile(dir.path()).unwrap_err();
    for expected in [
        "unsupported table header",
        "reason must not contain 3.0.0-beta.1",
        "unknown owner module \"not-a-module\"",
        "manual_runner requires non-empty runner",
        "remove entry must not specify runner",
        "unknown key \"extra\"",
        "missing reason",
        "invalid resolution Some(\"bogus\")",
    ] {
        assert!(errors.iter().any(|e| e.contains(expected)), "expected {expected:?} in {errors:?}");
    }
}

#[test]
fn macro_generated_skips_reconciled_and_unhandled_macro_fails_closed() {
    let dir = base_fixture();
    write_fixture_manifest(dir.path(), "ignore-macro-skips-fixture");
    write_fixture_manifest(&dir.path().join("tests/desktop-smoke"), "ignore-desktop-macro-skips-fixture");
    write_file(dir.path(), DESKTOP_ARCH_PATH, "macro_rules! group_tests { ($($name:ident $(: $skip:literal)?),* $(,)?) => { $(mod $name { #[test] $(#[ignore = $skip])? fn violations() {} })* }; }\nmod tokens { group_tests!(root, mini: \"pending\"); }\n");
    write_file(dir.path(), LAYOUT_MATRIX_PATH, "macro_rules! group { ($group:ident { $($name:ident => $id:literal $(: $skip:literal)?),+ $(,)? }) => { pub mod $group { $(#[test] $(#[ignore = $skip])? fn $name() {})+ } }; }\ngroup!(shell { run => \"run\": \"pending\", memory => \"memory\" });\n");
    write_file(dir.path(), FAULT_MATRIX_PATH, "macro_rules! groups { ($($group:ident $(: $skip:literal)?),* $(,)?) => { $(mod $group { #[test] $(#[ignore = $skip])? fn fault_matrix() {} })* }; }\ngroups!(shell, mini: \"pending\");\n");
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n");

    let missing = reconcile(dir.path()).unwrap_err();
    for expected in [
        "unregistered group_skip: tests/desktop_architecture.rs tokens::mini (tokens::mini::violations)",
        "unregistered ignore: tests/desktop-smoke/tests/layout_matrix.rs::shell::run",
        "unregistered ignore: tests/desktop-smoke/tests/fault_matrix.rs::mini::fault_matrix",
    ] {
        assert!(missing.iter().any(|e| e.contains(expected)), "expected {expected:?} in {missing:?}");
    }

    write_file(
        dir.path(),
        REGISTRY_PATH,
        concat!(
            "version = 1\n\n",
            "[[group_skip]]\nfile = \"tests/desktop_architecture.rs\"\ngroup = \"tokens::mini\"\ntest = \"tokens::mini::violations\"\nreason = \"mini migration pending\"\nowner = \"desk-gates\"\nresolution = \"remove\"\n\n",
            "[[ignore]]\nfile = \"tests/desktop-smoke/tests/layout_matrix.rs\"\ntest = \"shell::run\"\nreason = \"run migration pending\"\nowner = \"desk-gates\"\nresolution = \"remove\"\n\n",
            "[[ignore]]\nfile = \"tests/desktop-smoke/tests/fault_matrix.rs\"\ntest = \"mini::fault_matrix\"\nreason = \"mini fault migration pending\"\nowner = \"desk-gates\"\nresolution = \"remove\"\n",
        ),
    );
    assert!(reconcile(dir.path()).is_ok(), "registered macro skips must pass: {:?}", reconcile(dir.path()).err());

    write_file(dir.path(), "tests/sneaky.rs", "macro_rules! sneaky { ($n:ident) => { #[test] #[ignore] fn $n() {} }; }\nsneaky!(hidden);\n");
    let unhandled = reconcile(dir.path()).unwrap_err();
    assert!(unhandled.iter().any(|e| e.contains("unhandled macro_rules! `sneaky`")), "got {unhandled:?}");
}

#[test]
fn ignore_passed_to_generic_macro_fails_closed() {
    let dir = base_fixture();
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n");
    write_file(dir.path(), "tests/generated.rs", r#"
        macro_rules! generate { ($item:item) => { $item }; }
        generate! {
            #[test]
            #[cfg_attr(all(), cfg_attr(all(), ignore = "fixture"))]
            fn generated() {}
        }
    "#);
    let result = reconcile(dir.path());
    assert!(matches!(&result, Err(errors) if errors.iter().any(|e| e.contains("unhandled macro `generate!`"))),
        "ignore passed to an unhandled macro must fail the registry gate: {result:?}");
}

#[test]
fn malformed_rust_source_fails_closed() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/broken.rs", "fn unclosed( {\n");
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("cannot parse tests/broken.rs")), "got {errors:?}");
}

#[test]
fn deferred_3_1_requires_approved_metadata() {
    let entry = |owner: &str, ruling: &str, readiness: &str| {
        format!(concat!(
            "version = 1\n[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"skipped\"\n",
            "reason = \"waiting for 3.1\"\nowner = \"{}\"\nresolution = \"deferred_3_1\"\n{}{}",
        ), owner, ruling, readiness)
    };
    let ruling = "ruling = \"AM-2026-11-27-210\"\n";
    let note = "readiness = \"Complete the architecture work in 3.1.\"\n";
    for (text, expected) in [
        (entry("arch-3-1", "", note), "deferred_3_1 requires an approved PB-51 ruling"),
        (entry("arch-close", ruling, note), "deferred_3_1 requires an approved 3.1 owner"),
        (entry("arch-3-1", "ruling = \"AM-2026-11-27-209\"\n", note), "deferred_3_1 requires an approved PB-51 ruling"),
        (entry("arch-3-1", ruling, "readiness = \"  \"\n"), "deferred_3_1 requires a non-empty readiness note"),
    ] {
        let errors = parse_registry(&text).expect_err("invalid deferral must be refused");
        assert!(errors.iter().any(|e| e.contains(expected)), "expected {expected:?}, got {errors:?}");
    }
    for owner in ["arch-3-1", "evolve-loop"] {
        let result = parse_registry(&entry(owner, ruling, note));
        assert!(result.is_ok(), "approved deferral for {owner} must pass: {result:?}");
    }
}

#[test]
fn deferred_3_1_requires_its_readiness_row() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/a.rs", "#[test]\n#[ignore = \"waiting for 3.1\"]\nfn skipped() {}\n");
    write_file(dir.path(), REGISTRY_PATH, concat!(
        "version = 1\n[[ignore]]\nfile = \"tests/a.rs\"\ntest = \"skipped\"\n",
        "reason = \"waiting for 3.1\"\nowner = \"arch-3-1\"\nresolution = \"deferred_3_1\"\n",
        "ruling = \"AM-2026-11-27-210\"\nreadiness = \"Complete the architecture work in 3.1.\"\n",
    ));
    let path = "docs/release-readiness-3.0.0.md";
    let row = "| `tests/a.rs::skipped` | Complete the architecture work in 3.1. |\n";
    write_file(dir.path(), path, &format!("## Skipped and ignored\n\n## Planned (3.1)\n{row}"));
    let errors = reconcile(dir.path()).expect_err("a deferral needs a row under Skipped and ignored");
    assert!(errors.iter().any(|e| e.contains("missing Skipped and ignored row for tests/a.rs::skipped")), "got {errors:?}");

    write_file(dir.path(), path, &format!("## Skipped and ignored\n\n| Test | Readiness |\n| --- | --- |\n{row}"));
    let result = reconcile(dir.path());
    assert!(result.is_ok(), "a fully recorded deferral must reconcile: {result:?}");
}

#[test]
fn in_flight_remove_entry_passes_while_ignore_remains() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/in_flight.rs", "#[test]\n#[ignore = \"waiting on owner\"]\nfn pending_fix() {}\n");
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n\n[[ignore]]\nfile = \"tests/in_flight.rs\"\ntest = \"pending_fix\"\nreason = \"waiting on owner\"\nowner = \"desk-shell\"\nresolution = \"remove\"\n");
    assert!(reconcile(dir.path()).is_ok(), "remove entry must be allowed while the ignore still exists");

    write_file(dir.path(), "tests/in_flight.rs", "#[test]\nfn pending_fix() {}\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(errors.iter().any(|e| e.contains("stale registry entry") && e.contains("tests/in_flight.rs::pending_fix")), "got {errors:?}");
}
