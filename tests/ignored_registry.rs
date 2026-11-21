mod common;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
    process::Command,
};
use syn::{
    parse::{Parse, ParseStream, Parser},
    punctuated::Punctuated,
    visit::{self, Visit},
    Attribute, Expr, Ident, Item, LitStr, Meta, Token,
};

const MODULE_IDS: &[&str] = &[
    "ab-freeze",
    "ab-run",
    "accept-gate",
    "arch-close",
    "arch-core-cycles",
    "arch-ignores",
    "arch-live",
    "arch-metrics",
    "arch-split-mesh",
    "arch-split-overlays",
    "arch-split-panels",
    "arch-split-research",
    "arch-split-run",
    "arch-split-shell",
    "arch-split-wishes",
    "bench",
    "briefs",
    "capture-harness",
    "captures-final",
    "core-session",
    "council",
    "council-followup",
    "council-gate",
    "design-arms",
    "desk-gates",
    "desk-mini",
    "desk-modes",
    "desk-overlays",
    "desk-panels",
    "desk-run",
    "desk-shell",
    "desk-wishes",
    "docs",
    "engine-integration",
    "evolve-loop",
    "formal-verify",
    "hygiene",
    "investigate",
    "laya-distill",
    "modes-followup",
    "orch-core",
    "orch-stubs",
    "perf-final",
    "playbook-router",
    "prompts",
    "proof-receipts",
    "prose-lint",
    "pstack-drift-guard",
    "pstack-gates",
    "pstack-skills",
    "pstack-stubs",
    "receipts",
    "registry",
    "release",
    "research-fixes",
    "ro-sandbox",
    "scheduler",
    "serve-steer",
    "slop-lint",
    "supervise",
    "verify-harness",
    "visual-shared",
    "watch",
    "worktrees",
];

const BETA1_MARKER: &str = "3.0.0-beta.1";
const REGISTRY_PATH: &str = "engine/arch/ignored.toml";
const DESKTOP_ARCH_PATH: &str = "tests/desktop_architecture.rs";
const LAYOUT_MATRIX_PATH: &str = "tests/desktop-smoke/tests/layout_matrix.rs";
const FAULT_MATRIX_PATH: &str = "tests/desktop-smoke/tests/fault_matrix.rs";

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

#[derive(Debug)]
struct Reconciled {
    entries: Vec<RegistryEntry>,
    found: Vec<FoundEntry>,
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
    let decoder = serde_json::Deserializer::from_str(value);
    let mut stream = decoder.into_iter::<String>();
    let text = stream.next()?.ok()?;
    let rest = value[stream.byte_offset()..].trim();
    (rest.is_empty() || rest.starts_with('#')).then_some(text)
}

fn valid_repo_rs_path(path: &str) -> bool {
    if path.is_empty() || path.contains('\\') || path.starts_with('/') || !path.ends_with(".rs") {
        return false;
    }
    if !(path.starts_with("src/") || path.starts_with("tests/")) {
        return false;
    }
    Path::new(path)
        .components()
        .all(|component| matches!(component, Component::Normal(_)))
}

fn parse_registry(text: &str) -> Result<Vec<RegistryEntry>, Vec<String>> {
    struct RawEntry {
        line: usize,
        header: String,
        fields: BTreeMap<String, String>,
    }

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
                raw_entries.push(RawEntry {
                    line: line_no,
                    header: line.to_owned(),
                    fields: BTreeMap::new(),
                });
            } else {
                errors.push(format!(
                    "{REGISTRY_PATH}:{line_no}: unsupported table header {line:?}"
                ));
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            errors.push(format!("{REGISTRY_PATH}:{line_no}: expected key = value"));
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        if raw_entries.is_empty() {
            if key == "version" && value == "1" && !saw_version {
                saw_version = true;
            } else {
                errors.push(format!(
                    "{REGISTRY_PATH}:{line_no}: unexpected header key {key:?} = {value:?}"
                ));
            }
            continue;
        }
        let Some(parsed) = toml_string(value) else {
            errors.push(format!(
                "{REGISTRY_PATH}:{line_no}: invalid string value for {key:?}"
            ));
            continue;
        };
        let current = raw_entries.last_mut().expect("entry exists");
        if current.fields.insert(key.to_owned(), parsed).is_some() {
            errors.push(format!(
                "{REGISTRY_PATH}:{line_no}: duplicate key {key:?} in entry starting at line {}",
                current.line
            ));
        }
    }

    let mut entries = Vec::with_capacity(raw_entries.len());
    let mut seen = BTreeSet::new();
    let module_set: BTreeSet<&str> = MODULE_IDS.iter().copied().collect();

    for raw in raw_entries {
        let is_group_skip = raw.header == "[[group_skip]]";
        let allowed_keys: &[&str] = if is_group_skip {
            &["file", "group", "test", "reason", "owner", "resolution", "runner"]
        } else {
            &["file", "test", "reason", "owner", "resolution", "runner"]
        };
        for key in raw.fields.keys() {
            if !allowed_keys.contains(&key.as_str()) {
                errors.push(format!(
                    "{REGISTRY_PATH}:{}: unknown key {key:?}",
                    raw.line
                ));
            }
        }

        let file = raw.fields.get("file").cloned().unwrap_or_default();
        if !valid_repo_rs_path(&file) {
            errors.push(format!(
                "{REGISTRY_PATH}:{}: invalid file path {file:?}",
                raw.line
            ));
        }
        let test = raw.fields.get("test").cloned().unwrap_or_default();
        if test.is_empty() || test.trim() != test || test.chars().any(char::is_whitespace) {
            errors.push(format!(
                "{REGISTRY_PATH}:{}: invalid test name {test:?}",
                raw.line
            ));
        }
        let reason = raw.fields.get("reason").cloned().unwrap_or_default();
        if reason.trim().is_empty() {
            errors.push(format!("{REGISTRY_PATH}:{}: missing reason", raw.line));
        } else if contains_beta1(&reason) {
            errors.push(format!(
                "{REGISTRY_PATH}:{}: reason must not contain {BETA1_MARKER}: {reason:?}",
                raw.line
            ));
        }
        let owner = raw.fields.get("owner").cloned().unwrap_or_default();
        if !module_set.contains(owner.as_str()) {
            errors.push(format!(
                "{REGISTRY_PATH}:{}: unknown owner module {owner:?}",
                raw.line
            ));
        }

        let runner = raw.fields.get("runner").cloned();
        let resolution = match raw.fields.get("resolution").map(String::as_str) {
            Some("remove") => {
                if runner.is_some() {
                    errors.push(format!(
                        "{REGISTRY_PATH}:{}: remove entry must not specify runner",
                        raw.line
                    ));
                }
                Resolution::Remove
            }
            Some("manual_runner") => match runner {
                Some(value) if !value.trim().is_empty() => {
                    if contains_beta1(&value) {
                        errors.push(format!(
                            "{REGISTRY_PATH}:{}: runner must not contain {BETA1_MARKER}: {value:?}",
                            raw.line
                        ));
                    }
                    Resolution::ManualRunner { runner: value }
                }
                _ => {
                    errors.push(format!(
                        "{REGISTRY_PATH}:{}: manual_runner requires non-empty runner",
                        raw.line
                    ));
                    Resolution::ManualRunner {
                        runner: String::new(),
                    }
                }
            },
            other => {
                errors.push(format!(
                    "{REGISTRY_PATH}:{}: invalid resolution {other:?}",
                    raw.line
                ));
                Resolution::Remove
            }
        };

        let kind = if is_group_skip {
            let group = raw.fields.get("group").cloned().unwrap_or_default();
            if group.trim().is_empty() {
                errors.push(format!(
                    "{REGISTRY_PATH}:{}: group_skip requires non-empty group",
                    raw.line
                ));
            } else if file != DESKTOP_ARCH_PATH {
                errors.push(format!(
                    "{REGISTRY_PATH}:{}: group_skip file must be {DESKTOP_ARCH_PATH}, got {file:?}",
                    raw.line
                ));
            } else if test != format!("{group}::violations") {
                errors.push(format!(
                    "{REGISTRY_PATH}:{}: group_skip test {test:?} must equal {group}::violations",
                    raw.line
                ));
            }
            EntryKind::GroupSkip { group }
        } else {
            EntryKind::Ignore
        };

        if !file.is_empty() && !test.is_empty() && !seen.insert((file.clone(), test.clone())) {
            errors.push(format!(
                "{REGISTRY_PATH}:{}: duplicate registry entry for {file}::{test}",
                raw.line
            ));
        }

        entries.push(RegistryEntry {
            line: raw.line,
            kind,
            file,
            test,
            reason,
            owner,
            resolution,
        });
    }

    if errors.is_empty() {
        Ok(entries)
    } else {
        Err(errors)
    }
}

fn clean_ident(ident: &Ident) -> String {
    let raw = ident.to_string();
    raw.strip_prefix("r#").unwrap_or(&raw).to_owned()
}

fn collect_ignore_reasons(meta: &Meta, out: &mut Vec<String>) -> syn::Result<()> {
    if meta.path().is_ident("ignore") {
        let reason = match meta {
            Meta::NameValue(value) => match &value.value {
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

fn tokens_contain_ignore_attr(stream: TokenStream) -> bool {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    for index in 0..trees.len() {
        match &trees[index] {
            TokenTree::Punct(p) if p.as_char() == '#' => {
                if let Some(TokenTree::Group(group)) = trees.get(index + 1) {
                    if group.delimiter() == Delimiter::Bracket
                        && bracket_tokens_contain_ignore(group.stream())
                    {
                        return true;
                    }
                }
            }
            TokenTree::Group(group) => {
                if tokens_contain_ignore_attr(group.stream()) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

fn bracket_tokens_contain_ignore(stream: TokenStream) -> bool {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    for tree in trees {
        match tree {
            TokenTree::Ident(ident) if ident == "ignore" => return true,
            TokenTree::Group(group) => {
                if bracket_tokens_contain_ignore(group.stream()) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

struct SkipPair {
    name: Ident,
    skip: Option<LitStr>,
}

impl Parse for SkipPair {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        let skip = if input.peek(Token![:]) {
            let _: Token![:] = input.parse()?;
            Some(input.parse::<LitStr>()?)
        } else {
            None
        };
        Ok(Self { name, skip })
    }
}

struct LayoutTarget {
    name: Ident,
    skip: Option<LitStr>,
}

impl Parse for LayoutTarget {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let name: Ident = input.parse()?;
        let _: Token![=>] = input.parse()?;
        let _: LitStr = input.parse()?;
        let skip = if input.peek(Token![:]) {
            let _: Token![:] = input.parse()?;
            Some(input.parse::<LitStr>()?)
        } else {
            None
        };
        Ok(Self { name, skip })
    }
}

struct LayoutGroup {
    group: Ident,
    targets: Vec<LayoutTarget>,
}

impl Parse for LayoutGroup {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        let group: Ident = input.parse()?;
        let content;
        syn::braced!(content in input);
        let items = Punctuated::<LayoutTarget, Token![,]>::parse_terminated(&content)?;
        Ok(Self {
            group,
            targets: items.into_iter().collect(),
        })
    }
}

struct FileScanner<'a> {
    file: &'a str,
    modules: Vec<String>,
    found: BTreeMap<(EntryKind, String), Vec<String>>,
    errors: Vec<String>,
}

impl<'a> FileScanner<'a> {
    fn record(&mut self, kind: EntryKind, test: String, reasons: Vec<String>) {
        self.found
            .entry((kind, test))
            .or_default()
            .extend(reasons);
    }

    fn qualified(&self, name: &str) -> String {
        if self.modules.is_empty() {
            name.to_owned()
        } else {
            format!("{}::{name}", self.modules.join("::"))
        }
    }

    fn is_known_skip_macro(&self, macro_name: &str) -> bool {
        (self.file == DESKTOP_ARCH_PATH && macro_name == "group_tests")
            || (self.file == LAYOUT_MATRIX_PATH && macro_name == "group")
            || (self.file == FAULT_MATRIX_PATH && macro_name == "groups")
    }
}

impl<'ast> Visit<'ast> for FileScanner<'_> {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        if let Some((_, items)) = &node.content {
            self.modules.push(clean_ident(&node.ident));
            for item in items {
                self.visit_item(item);
            }
            self.modules.pop();
        }
    }

    fn visit_item_fn(&mut self, node: &'ast syn::ItemFn) {
        match attrs_ignore_reasons(&node.attrs) {
            Ok(reasons) if !reasons.is_empty() => {
                let test = self.qualified(&clean_ident(&node.sig.ident));
                self.record(EntryKind::Ignore, test, reasons);
            }
            Ok(_) => {}
            Err(error) => self
                .errors
                .push(format!("{}: invalid ignore attribute: {error}", self.file)),
        }
        visit::visit_item_fn(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast syn::ImplItemFn) {
        match attrs_ignore_reasons(&node.attrs) {
            Ok(reasons) if !reasons.is_empty() => {
                let test = self.qualified(&clean_ident(&node.sig.ident));
                self.record(EntryKind::Ignore, test, reasons);
            }
            Ok(_) => {}
            Err(error) => self
                .errors
                .push(format!("{}: invalid ignore attribute: {error}", self.file)),
        }
        visit::visit_impl_item_fn(self, node);
    }

    fn visit_item_macro(&mut self, node: &'ast syn::ItemMacro) {
        if node.mac.path.is_ident("macro_rules") {
            let name = node
                .ident
                .as_ref()
                .map(clean_ident)
                .unwrap_or_else(|| "<unnamed>".into());
            if tokens_contain_ignore_attr(node.mac.tokens.clone())
                && !self.is_known_skip_macro(&name)
            {
                self.errors.push(format!(
                    "{}: unhandled macro_rules! `{name}` defines #[ignore]",
                    self.file
                ));
            }
            return;
        }
        if self.file == DESKTOP_ARCH_PATH && node.mac.path.is_ident("group_tests") {
            let parser = Punctuated::<SkipPair, Token![,]>::parse_terminated;
            match parser.parse2(node.mac.tokens.clone()) {
                Ok(pairs) => {
                    for pair in pairs {
                        if let Some(reason) = pair.skip {
                            let group = self.qualified(&clean_ident(&pair.name));
                            let test = format!("{group}::violations");
                            self.record(
                                EntryKind::GroupSkip { group },
                                test,
                                vec![reason.value()],
                            );
                        }
                    }
                }
                Err(error) => self.errors.push(format!(
                    "{}: failed to parse group_tests! invocation: {error}",
                    self.file
                )),
            }
        } else if self.file == LAYOUT_MATRIX_PATH && node.mac.path.is_ident("group") {
            match syn::parse2::<LayoutGroup>(node.mac.tokens.clone()) {
                Ok(parsed) => {
                    let group = clean_ident(&parsed.group);
                    for target in parsed.targets {
                        if let Some(reason) = target.skip {
                            let test = format!("{group}::{}", clean_ident(&target.name));
                            self.record(EntryKind::Ignore, test, vec![reason.value()]);
                        }
                    }
                }
                Err(error) => self.errors.push(format!(
                    "{}: failed to parse group! invocation: {error}",
                    self.file
                )),
            }
        } else if self.file == FAULT_MATRIX_PATH && node.mac.path.is_ident("groups") {
            let parser = Punctuated::<SkipPair, Token![,]>::parse_terminated;
            match parser.parse2(node.mac.tokens.clone()) {
                Ok(pairs) => {
                    for pair in pairs {
                        if let Some(reason) = pair.skip {
                            let group = clean_ident(&pair.name);
                            let test = format!("{group}::fault_matrix");
                            self.record(EntryKind::Ignore, test, vec![reason.value()]);
                        }
                    }
                }
                Err(error) => self.errors.push(format!(
                    "{}: failed to parse groups! invocation: {error}",
                    self.file
                )),
            }
        }
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    let entries = fs::read_dir(dir)
        .map_err(|error| format!("cannot read directory {}: {error}", dir.display()))?;
    for entry in entries {
        let entry =
            entry.map_err(|error| format!("cannot read entry in {}: {error}", dir.display()))?;
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| format!("cannot stat {}: {error}", path.display()))?;
        if file_type.is_dir() {
            let name = entry.file_name();
            if name == "target" || name == ".git" {
                continue;
            }
            collect_rs_files(&path, out)?;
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
        if !dir.is_dir() {
            errors.push(format!("missing required directory {}", dir.display()));
            continue;
        }
        if let Err(error) = collect_rs_files(&dir, &mut files) {
            errors.push(error);
        }
    }
    files.sort();
    let mut found = Vec::new();
    for path in files {
        let relative = path
            .strip_prefix(repo)
            .map_err(|error| vec![format!("path prefix error for {}: {error}", path.display())])?
            .to_string_lossy()
            .replace('\\', "/");
        let source = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) => {
                errors.push(format!("cannot read {relative}: {error}"));
                continue;
            }
        };
        let parsed = match syn::parse_file(&source) {
            Ok(ast) => ast,
            Err(error) => {
                errors.push(format!("cannot parse {relative}: {error}"));
                continue;
            }
        };
        let mut scanner = FileScanner {
            file: &relative,
            modules: Vec::new(),
            found: BTreeMap::new(),
            errors: Vec::new(),
        };
        for item in &parsed.items {
            scanner.visit_item(item);
        }
        errors.extend(scanner.errors);
        for ((kind, test), source_reasons) in scanner.found {
            found.push(FoundEntry {
                kind,
                file: relative.clone(),
                test,
                source_reasons,
            });
        }
    }
    if errors.is_empty() {
        found.sort_by(|a, b| (&a.file, &a.test, &a.kind).cmp(&(&b.file, &b.test, &b.kind)));
        Ok(found)
    } else {
        Err(errors)
    }
}

fn reconcile(repo: &Path) -> Result<Reconciled, Vec<String>> {
    let registry_path = repo.join(REGISTRY_PATH);
    let text = fs::read_to_string(&registry_path).map_err(|error| {
        vec![format!(
            "missing or unreadable {REGISTRY_PATH}: {error}"
        )]
    })?;
    let mut errors = Vec::new();
    let entries = match parse_registry(&text) {
        Ok(entries) => entries,
        Err(parse_errors) => {
            errors.extend(parse_errors);
            Vec::new()
        }
    };
    let found = match scan_tree(repo) {
        Ok(found) => found,
        Err(scan_errors) => {
            errors.extend(scan_errors);
            Vec::new()
        }
    };
    if !errors.is_empty() {
        return Err(errors);
    }

    let mut by_key: BTreeMap<(EntryKind, String, String), &RegistryEntry> = BTreeMap::new();
    for entry in &entries {
        by_key.insert(
            (entry.kind.clone(), entry.file.clone(), entry.test.clone()),
            entry,
        );
    }

    let mut found_keys = BTreeSet::new();
    for item in &found {
        let key = (item.kind.clone(), item.file.clone(), item.test.clone());
        found_keys.insert(key.clone());
        if !by_key.contains_key(&key) {
            match &item.kind {
                EntryKind::Ignore => {
                    errors.push(format!("unregistered ignore: {}::{}", item.file, item.test));
                }
                EntryKind::GroupSkip { group } => {
                    errors.push(format!(
                        "unregistered group_skip: {} {} ({})",
                        item.file, group, item.test
                    ));
                }
            }
        }
    }

    for entry in &entries {
        let key = (entry.kind.clone(), entry.file.clone(), entry.test.clone());
        if !found_keys.contains(&key) {
            errors.push(format!(
                "stale registry entry (line {}): {}::{}",
                entry.line, entry.file, entry.test
            ));
        }
    }

    if errors.is_empty() {
        Ok(Reconciled { entries, found })
    } else {
        Err(errors)
    }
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

#[test]
fn every_ignore_registered() {
    let repo = common::repo_root();
    let result = reconcile(&repo);
    assert!(
        result.is_ok(),
        "engine/arch/ignored.toml must exist and reconcile every ignore and group skip:\n{}",
        result.err().unwrap_or_default().join("\n")
    );
    let reconciled = result.unwrap();
    assert!(
        !reconciled.entries.is_empty(),
        "real checkout must register its active manual runners and tracked skips"
    );
}

#[test]
fn owned_files_resolved_without_beta1_reasons() {
    let repo = common::repo_root();
    let found = scan_tree(&repo).expect("real tree must scan cleanly");
    for (file, test) in [
        ("tests/graph_seed_words.rs", "print_after"),
        ("tests/scheduler_wall_clock.rs", "scheduler_wall_clock_development"),
    ] {
        assert!(
            !found.iter().any(|item| item.file == file && item.test == test),
            "{file}::{test} must be enabled by default (not #[ignore])"
        );
    }

    let reconciled = reconcile(&repo).expect("registry must reconcile real tree");
    for (file, test) in [
        ("tests/graph_ab_live.rs", "live_graph_ab"),
        ("tests/graph_seed_words.rs", "write_baseline"),
        ("tests/resume_201.rs", "heldout_rram_copy"),
        ("tests/desktop-smoke/tests/ux_before.rs", "a0_record_before"),
    ] {
        let item = reconciled
            .found
            .iter()
            .find(|item| item.file == file && item.test == test)
            .unwrap_or_else(|| panic!("{file}::{test} must remain an ignored manual runner"));
        assert!(
            item.source_reasons
                .iter()
                .all(|reason| !reason.trim().is_empty() && !contains_beta1(reason)),
            "{file}::{test} must declare a non-empty non-beta.1 #[ignore = ...] reason, got {:?}",
            item.source_reasons
        );
        let entry = reconciled
            .entries
            .iter()
            .find(|entry| entry.file == file && entry.test == test)
            .unwrap_or_else(|| panic!("{file}::{test} missing from registry"));
        assert!(
            matches!(entry.resolution, Resolution::ManualRunner { .. }),
            "{file}::{test} must be registered as manual_runner"
        );
    }
}

#[test]
fn embedded_engine_includes_ignored_registry() {
    let repo = common::repo_root();
    let embedded = axiom::engine::asset("arch/ignored.toml");
    assert!(
        embedded.is_some(),
        "engine::asset(\"arch/ignored.toml\") must expose the embedded ignore registry"
    );
    let disk = fs::read_to_string(repo.join(REGISTRY_PATH))
        .expect("engine/arch/ignored.toml must exist on disk");
    assert_eq!(
        embedded.unwrap().replace("\r\n", "\n"),
        disk.replace("\r\n", "\n"),
        "embedded arch/ignored.toml must match disk"
    );
}

#[test]
fn slop_lint_parses_real_ignored_registry() {
    let repo = common::repo_root();
    let registry_path = repo.join(REGISTRY_PATH);
    assert!(
        registry_path.is_file(),
        "engine/arch/ignored.toml must exist on disk for slop-lint S04 schema verification"
    );
    let real_registry = fs::read_to_string(&registry_path).unwrap();
    let temp = common::temp();
    let git = |args: &[&str]| {
        let output = Command::new("git")
            .current_dir(temp.path())
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    git(&["init", "-q"]);
    git(&["config", "user.email", "test@example.com"]);
    git(&["config", "user.name", "Test"]);
    write_file(temp.path(), "src/lib.rs", "pub fn seed() {}\n");
    write_file(temp.path(), REGISTRY_PATH, &real_registry);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "base"]);
    let base = git(&["rev-parse", "HEAD"]);

    write_file(
        temp.path(),
        "tests/new_manual.rs",
        "#[test]\n#[ignore = \"runs manual verification step\"]\nfn manual_check() {}\n",
    );
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "unregistered"]);
    let unregistered = git(&["rev-parse", "HEAD"]);
    let violations = axiom::slop::lint_diff(temp.path(), &base, &unregistered, None)
        .expect("slop::lint_diff must parse real engine/arch/ignored.toml without schema error");
    assert!(
        violations.iter().any(|v| v.rule_id == "S04"),
        "unregistered ignore must trigger S04 against real registry: {violations:?}"
    );

    let extended = format!(
        "{real_registry}\n[[ignore]]\nfile = \"tests/new_manual.rs\"\ntest = \"manual_check\"\nreason = \"runs manual verification step\"\nowner = \"release\"\nresolution = \"manual_runner\"\nrunner = \"release manual step\"\n"
    );
    write_file(temp.path(), REGISTRY_PATH, &extended);
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "registered"]);
    let registered = git(&["rev-parse", "HEAD"]);
    let after = axiom::slop::lint_diff(temp.path(), &base, &registered, None)
        .expect("slop::lint_diff must accept extended real engine/arch/ignored.toml");
    assert!(
        after.is_empty(),
        "registered ignore must pass S04 cleanly: {after:?}"
    );
}

#[test]
fn missing_registry_fails() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/a.rs", "#[test]\n#[ignore]\nfn skipped() {}\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("missing or unreadable engine/arch/ignored.toml")),
        "expected missing registry error, got {errors:?}"
    );
}

#[test]
fn unregistered_ignore_and_cfg_attr_fail() {
    let dir = base_fixture();
    write_file(
        dir.path(),
        "src/lib.rs",
        concat!(
            "#[cfg(test)]\nmod inner {\n",
            "    #[test]\n    #[ignore = \"kept\"]\n    fn registered() {}\n",
            "    #[test]\n    #[ignore]\n    fn stray() {}\n",
            "}\n",
        ),
    );
    write_file(
        dir.path(),
        "tests/cond.rs",
        "#[test]\n#[cfg_attr(windows, cfg_attr(debug_assertions, ignore = \"cond\"))]\nfn hidden() {}\n",
    );
    write_file(
        dir.path(),
        REGISTRY_PATH,
        concat!(
            "version = 1\n\n",
            "[[ignore]]\n",
            "file = \"src/lib.rs\"\n",
            "test = \"inner::registered\"\n",
            "reason = \"kept\"\n",
            "owner = \"arch-ignores\"\n",
            "resolution = \"remove\"\n",
        ),
    );
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("unregistered ignore: src/lib.rs::inner::stray")),
        "expected unregistered src ignore, got {errors:?}"
    );
    assert!(
        errors.iter().any(|e| e.contains("unregistered ignore: tests/cond.rs::hidden")),
        "expected unregistered cfg_attr ignore, got {errors:?}"
    );
}

#[test]
fn stale_entry_fails() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/a.rs", "#[test]\nfn now_enabled() {}\n");
    write_file(
        dir.path(),
        REGISTRY_PATH,
        concat!(
            "version = 1\n\n",
            "[[ignore]]\n",
            "file = \"tests/a.rs\"\n",
            "test = \"now_enabled\"\n",
            "reason = \"was skipped\"\n",
            "owner = \"arch-ignores\"\n",
            "resolution = \"remove\"\n",
        ),
    );
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("stale registry entry") && e.contains("tests/a.rs::now_enabled")),
        "expected stale entry error, got {errors:?}"
    );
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
    assert!(
        errors.iter().any(|e| e.contains("duplicate registry entry")),
        "expected duplicate entry error, got {errors:?}"
    );
}

#[test]
fn invalid_owner_resolution_runner_and_beta1_reason_fail() {
    let dir = base_fixture();
    write_file(
        dir.path(),
        REGISTRY_PATH,
        concat!(
            "version = 1\n\n",
            "[[entry]]\n",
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
        assert!(
            errors.iter().any(|e| e.contains(expected)),
            "expected {expected:?} in {errors:?}"
        );
    }
}

#[test]
fn macro_generated_skips_reconciled_and_unhandled_macro_fails_closed() {
    let dir = base_fixture();
    write_file(
        dir.path(),
        DESKTOP_ARCH_PATH,
        concat!(
            "macro_rules! group_tests { ($($name:ident $(: $skip:literal)?),* $(,)?) => { $(mod $name { #[test] $(#[ignore = $skip])? fn violations() {} })* }; }\n",
            "mod tokens { group_tests!(root, mini: \"pending\"); }\n",
        ),
    );
    write_file(
        dir.path(),
        LAYOUT_MATRIX_PATH,
        concat!(
            "macro_rules! group { ($group:ident { $($name:ident => $id:literal $(: $skip:literal)?),+ $(,)? }) => { pub mod $group { $(#[gpui_kit::test] $(#[ignore = $skip])? fn $name() {})+ } }; }\n",
            "group!(shell { run => \"run\": \"pending\", memory => \"memory\" });\n",
        ),
    );
    write_file(
        dir.path(),
        FAULT_MATRIX_PATH,
        concat!(
            "macro_rules! groups { ($($group:ident $(: $skip:literal)?),* $(,)?) => { $(mod $group { #[gpui_kit::test] $(#[ignore = $skip])? fn fault_matrix() {} })* }; }\n",
            "groups!(shell, mini: \"pending\");\n",
        ),
    );
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n");

    let missing = reconcile(dir.path()).unwrap_err();
    for expected in [
        "unregistered group_skip: tests/desktop_architecture.rs tokens::mini (tokens::mini::violations)",
        "unregistered ignore: tests/desktop-smoke/tests/layout_matrix.rs::shell::run",
        "unregistered ignore: tests/desktop-smoke/tests/fault_matrix.rs::mini::fault_matrix",
    ] {
        assert!(
            missing.iter().any(|e| e.contains(expected)),
            "expected {expected:?} in {missing:?}"
        );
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
    assert!(
        reconcile(dir.path()).is_ok(),
        "registered macro skips must pass: {:?}",
        reconcile(dir.path()).err()
    );

    write_file(
        dir.path(),
        "tests/sneaky.rs",
        "macro_rules! sneaky { ($n:ident) => { #[test] #[ignore] fn $n() {} }; }\nsneaky!(hidden);\n",
    );
    let unhandled = reconcile(dir.path()).unwrap_err();
    assert!(
        unhandled.iter().any(|e| e.contains("unhandled macro_rules! `sneaky`")),
        "unhandled ignore-defining macro must fail closed, got {unhandled:?}"
    );
}

#[test]
fn malformed_rust_source_fails_closed() {
    let dir = base_fixture();
    write_file(dir.path(), "tests/broken.rs", "fn unclosed( {\n");
    write_file(dir.path(), REGISTRY_PATH, "version = 1\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("cannot parse tests/broken.rs")),
        "malformed Rust file must fail closed, got {errors:?}"
    );
}

#[test]
fn in_flight_remove_entry_passes_while_ignore_remains() {
    let dir = base_fixture();
    write_file(
        dir.path(),
        "tests/in_flight.rs",
        "#[test]\n#[ignore = \"waiting on owner\"]\nfn pending_fix() {}\n",
    );
    write_file(
        dir.path(),
        REGISTRY_PATH,
        concat!(
            "version = 1\n\n",
            "[[ignore]]\nfile = \"tests/in_flight.rs\"\ntest = \"pending_fix\"\nreason = \"waiting on owner\"\nowner = \"desk-shell\"\nresolution = \"remove\"\n",
        ),
    );
    assert!(
        reconcile(dir.path()).is_ok(),
        "remove entry must be allowed while the ignore still exists"
    );

    write_file(dir.path(), "tests/in_flight.rs", "#[test]\nfn pending_fix() {}\n");
    let errors = reconcile(dir.path()).unwrap_err();
    assert!(
        errors.iter().any(|e| e.contains("stale registry entry") && e.contains("tests/in_flight.rs::pending_fix")),
        "removing ignore without updating registry must fail as stale, got {errors:?}"
    );
}
