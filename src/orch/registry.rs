use crate::base::{Failure, Res};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

const REGISTRY: &str = "engine/registry/gates.json";
const RELEASE_GATES: &str = "tests/desktop-smoke/release-gates.json";
const LEVELS: [&str; 5] = ["architecture", "type", "lint", "runtime", "prose"];

mod trusted;
pub use trusted::{check_change_trusted, EvalReceipt, OperatorResolution, TrustedEvidence};

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("registry_invalid", message)
}

fn conflict(message: impl Into<String>) -> Failure {
    Failure::new("registry_conflict", message)
}

fn git(repo: &Path, args: &[&str]) -> Res<String> {
    let output = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .map_err(|err| Failure::new("registry_base", format!("Run git in {repo:?}: {err}")))?;
    if !output.status.success() {
        return Err(Failure::new(
            "registry_base",
            format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|err| Failure::new("registry_base", format!("Git output must be UTF-8: {err}")))
}

#[derive(Deserialize)]
struct Registry {
    version: u32,
    includes: Vec<String>,
    ci_suites: Vec<Value>,
    #[serde(default)]
    windows_only: Vec<Value>,
    #[serde(default)]
    windows_only_owner_signoff: Value,
    #[serde(default)]
    prose_lint: Value,
    entries: Vec<Entry>,
}

#[derive(Deserialize, PartialEq)]
struct Entry {
    id: String,
    kind: Kind,
    scope: Vec<String>,
    asserts: Assertion,
    #[serde(default)]
    value: Value,
    why: String,
    source: Value,
    #[serde(flatten)]
    meta: BTreeMap<String, Value>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Gate,
    Rule,
    PromptCap,
    Ruling,
    Candidate,
    OperatorGate,
    LegacyApi,
}

#[derive(Deserialize, PartialEq)]
#[serde(untagged)]
enum Assertion {
    Test(TestAssertion),
    Text(String),
}

#[derive(Deserialize, PartialEq)]
#[serde(untagged, deny_unknown_fields)]
enum TestAssertion {
    Quantity {
        quantity: String,
        bound: Bound,
    },
    Fact {
        fact: String,
        requires: bool,
    },
    Order {
        workflow: String,
        before: String,
        after: String,
    },
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Bound {
    Max,
    Min,
    Exact,
}

impl Entry {
    fn meta(&self, key: &str) -> &Value {
        self.meta.get(key).unwrap_or(&Value::Null)
    }

    fn validate(&self) -> Res<()> {
        let bad = |field: &str| invalid(format!("{}: supply valid {field}", self.id));
        if self.id.trim().is_empty()
            || self.why.trim().is_empty()
            || text(&self.source["file"]).is_none()
            || (text(&self.source["test"]).is_none()
                && self.source["line"].as_u64().filter(|n| *n > 0).is_none())
        {
            return Err(bad("id, why and source (file and test or line)"));
        }
        if self.scope.is_empty() || !self.scope.iter().all(|s| canonical_scope(s)) {
            return Err(bad("scope (path, path/**, module:name or ** )"));
        }
        match &self.asserts {
            Assertion::Test(TestAssertion::Quantity { quantity, .. })
                if quantity.trim().is_empty() || !self.value.is_number() =>
            {
                return Err(bad("quantity and numeric value"));
            }
            Assertion::Test(TestAssertion::Fact { fact, .. }) if fact.trim().is_empty() => {
                return Err(bad("fact"));
            }
            Assertion::Test(TestAssertion::Order {
                workflow,
                before,
                after,
            }) if workflow.trim().is_empty()
                || before.trim().is_empty()
                || after.trim().is_empty()
                || before == after =>
            {
                return Err(bad("order between distinct steps"));
            }
            Assertion::Text(s) if s.trim().is_empty() => return Err(bad("asserts")),
            _ => {}
        }
        if self.kind == Kind::PromptCap
            && !matches!(
                &self.asserts,
                Assertion::Test(TestAssertion::Quantity {
                    bound: Bound::Max,
                    ..
                })
            )
        {
            return Err(bad("maximum prompt quantity"));
        }
        if self.kind == Kind::LegacyApi && text(self.meta("deleting_module")).is_none() {
            return Err(bad("deleting_module"));
        }
        if let Some(symbols) = self.meta.get("legacy_symbols") {
            if self.kind != Kind::LegacyApi
                || !symbols.as_array().is_some_and(|names| {
                    !names.is_empty()
                        && names
                            .iter()
                            .all(|name| text(name).is_some_and(|s| s.chars().all(ident_char)))
                })
                || self.scope.iter().all(|s| s.starts_with("module:"))
            {
                return Err(bad("legacy_symbols and source path scope"));
            }
        }
        if self.kind == Kind::Ruling
            && self
                .meta
                .get("status")
                .is_some_and(|status| !matches!(status.as_str(), Some("active" | "planned")))
        {
            return Err(bad("ruling status (active or planned)"));
        }
        if self.kind == Kind::Candidate {
            if text(self.meta("pattern")).is_none() || !failures(self.meta("failed_on"), true) {
                return Err(bad("pattern and failed_on evidence list"));
            }
        }
        if self.kind != Kind::Rule {
            return Ok(());
        }
        let enforced = self.meta("enforced_by");
        let file = text(&enforced["file"]).filter(|file| plain_path(file) && !file.ends_with(".md"));
        let test = text(&enforced["test"]).and_then(|s| s.rsplit_once("::"));
        if file.is_none() || !test.is_some_and(|(path, name)| plain_path(path) && !name.trim().is_empty()) {
            return Err(bad("enforced_by (non-doc file and test path::name)"));
        }
        if !failures(self.meta("failed_on"), false) {
            return Err(bad("failed_on (recorded event, unit, commit or fixture)"));
        }
        let level = LEVELS
            .iter()
            .position(|level| self.meta("level") == *level)
            .ok_or_else(|| bad("level"))?;
        for higher in &LEVELS[..level] {
            if text(&self.meta("higher_levels_rejected")[*higher]).is_none() {
                return Err(bad(&format!(
                    "higher_levels_rejected: explain why {higher} cannot enforce the rule"
                )));
            }
        }
        if LEVELS[level] == "prose" {
            let one_sentence = |s: &str| {
                let s = s.trim();
                let stem = s.strip_suffix(['.', '?', '!']).unwrap_or(s);
                !stem.trim().is_empty()
                    && stem.split_whitespace().count() <= 30
                    && !stem.contains(['.', '?', '!'])
            };
            if !matches!(&self.asserts, Assertion::Text(s) if one_sentence(s))
                || text(self.meta("failure_example")).is_none()
            {
                return Err(bad(
                    "asserts (one sentence of at most 30 words) and failure_example",
                ));
            }
            let occurrences = self
                .meta("failed_on")
                .as_array()
                .into_iter()
                .flatten()
                .map(Value::to_string)
                .collect::<BTreeSet<_>>()
                .len();
            if occurrences > 1 || self.meta("occurrences").as_u64().unwrap_or(0) > 1 {
                return Err(bad(
                    "prose rule with repeated failures must move to a higher level",
                ));
            }
        }
        Ok(())
    }
}

fn failures(value: &Value, allow_empty: bool) -> bool {
    value.as_array().is_some_and(|rows| {
        (allow_empty || !rows.is_empty())
            && rows.iter().all(|row| {
                row["event_seq"].as_u64().is_some_and(|n| n > 0)
                    || ["unit", "commit", "fixture"]
                        .iter()
                        .any(|key| text(&row[*key]).is_some())
            })
    })
}

fn plain_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '*', '?', '\0'])
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

fn canonical_scope(scope: &str) -> bool {
    scope == "**"
        || scope.strip_prefix("module:").is_some_and(|m| {
            !m.is_empty() && m.bytes().all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
        })
        || plain_path(scope.strip_suffix("/**").unwrap_or(scope))
}

fn covers(outer: &str, inner: &str) -> bool {
    outer == "**"
        || outer == inner
        || outer.strip_suffix("/**").is_some_and(|prefix| {
            inner
                .strip_prefix(prefix)
                .is_some_and(|tail| tail.starts_with('/'))
        })
}

fn overlap<'a>(a: &'a str, b: &'a str) -> Option<&'a str> {
    if covers(a, b) {
        Some(b)
    } else if covers(b, a) {
        Some(a)
    } else {
        None
    }
}

impl Registry {
    fn parse(data: &str) -> Res<Self> {
        let registry: Self =
            serde_json::from_str(data).map_err(|err| invalid(format!("{REGISTRY}: {err}")))?;
        if registry.version != 1 || registry.includes != [RELEASE_GATES] {
            return Err(invalid(
                "Expected version 1 and the desktop release-gates reference",
            ));
        }
        let mut ids = BTreeSet::new();
        for entry in &registry.entries {
            entry.validate()?;
            if !ids.insert(&entry.id) {
                return Err(invalid(format!("Duplicate entry {}", entry.id)));
            }
        }
        Ok(registry)
    }

    fn get(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|row| row.id == id)
    }

    fn ruling_for(&self, left: &str, right: &str, scope: &str) -> bool {
        self.entries.iter().any(|ruling| {
            ruling.kind == Kind::Ruling
                && ruling.meta("status") != "planned"
                && ruling.scope.iter().any(|s| covers(s, scope))
                && ruling
                    .meta("resolves")
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|pair| {
                        pair.as_array().is_some_and(|p| {
                            p.len() == 2
                                && ((p[0] == left && p[1] == right) || (p[1] == left && p[0] == right))
                        })
                    })
        })
    }

    fn protects(&self, check: &str, path: &str) -> Res<()> {
        if self.ruling_for(check, path, path) {
            Ok(())
        } else {
            Err(conflict(format!(
                "{check} conflicts with {path}; obtain a scoped ruling in the base tree"
            )))
        }
    }

    fn remove(&self, repo: &Path, row: &Entry) -> Res<()> {
        if row.kind == Kind::Candidate {
            return Ok(());
        }
        if row.meta("unskippable") != true {
            let ruled = row.scope.iter().all(|s| self.ruling_for(&row.id, "remove", s));
            if ruled || (row.kind == Kind::LegacyApi && legacy_gone(repo, row)?) {
                return Ok(());
            }
        }
        Err(conflict(format!("remove conflicts with registered {}", row.id)))
    }

    fn compare(&self, prior: Option<&Entry>, row: &Entry) -> Res<()> {
        if let Some(old) = prior {
            let tightened = match (&old.asserts, &row.asserts) {
                (Assertion::Test(TestAssertion::Quantity { bound, .. }), _) if old.asserts == row.asserts => {
                    match (old.value.as_f64(), row.value.as_f64(), bound) {
                        (Some(a), Some(b), Bound::Max) => b <= a,
                        (Some(a), Some(b), Bound::Min) => b >= a,
                        _ => old.value == row.value,
                    }
                }
                _ => old.asserts == row.asserts && old.value == row.value,
            };
            let old_scope_preserved = old.scope.iter().all(|s| row.scope.iter().any(|n| covers(n, s)));
            let loosens = !tightened
                || !old_scope_preserved
                || old.kind != row.kind
                || (old.meta("unskippable") == true && old.source != row.source)
                || old.meta.keys().chain(row.meta.keys()).any(|key| {
                    let before = old.meta(key);
                    let after = row.meta(key);
                    before != after
                        && !match key.as_str() {
                            "unskippable" => after == true,
                            "preapproved_on_green_both" if old.kind == Kind::OperatorGate => after != true,
                            "failed_on" if old.kind == Kind::Candidate => before
                                .as_array()
                                .zip(after.as_array())
                                .is_some_and(|(old, new)| old.iter().all(|event| new.contains(event))),
                            _ => false,
                        }
                });
            let promoted = old.kind == Kind::Candidate
                && row.kind == Kind::Rule
                && failures(row.meta("failed_on"), false)
                && old_scope_preserved;
            if loosens
                && !promoted
                && (old.meta("unskippable") == true
                    || !old.scope.iter().all(|s| self.ruling_for(&old.id, "change", s)))
            {
                return Err(conflict(format!("change conflicts with base gate {}", row.id)));
            }
        }
        if row.kind == Kind::Candidate || (row.kind == Kind::Ruling && row.meta("status") == "planned") {
            return Ok(());
        }
        for base in &self.entries {
            if base.id == row.id
                || base.kind == Kind::Candidate
                || (base.kind == Kind::Ruling && base.meta("status") == "planned")
                || !contradicts(&base.asserts, &row.asserts)
            {
                continue;
            }
            for area in base
                .scope
                .iter()
                .flat_map(|a| row.scope.iter().filter_map(move |b| overlap(a, b)))
            {
                if base.meta("unskippable") == true
                    || row.meta("unskippable") == true
                    || !self.ruling_for(&base.id, &row.id, area)
                {
                    return Err(conflict(format!(
                        "{} conflicts with {} over {area}",
                        row.id, base.id
                    )));
                }
            }
        }
        Ok(())
    }
}

fn ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn source_file(repo: &Path, path: &str) -> Res<Option<String>> {
    match fs::read_to_string(repo.join(path)) {
        Ok(source) => Ok(Some(source)),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(invalid(format!("Read {path}: {err}"))),
    }
}

fn legacy_gone(repo: &Path, row: &Entry) -> Res<bool> {
    let Some(symbols) = row.meta("legacy_symbols").as_array() else {
        return Ok(false);
    };
    let files = git(
        repo,
        &["ls-files", "-z", "--cached", "--others", "--exclude-standard"],
    )?;
    for path in files
        .split('\0')
        .filter(|p| p.ends_with(".rs") && row.scope.iter().any(|s| covers(s, p)))
    {
        if let Some(source) = source_file(repo, path)? {
            if source
                .split(|c| !ident_char(c))
                .any(|word| symbols.iter().any(|name| name == word))
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn contradicts(a: &Assertion, b: &Assertion) -> bool {
    use TestAssertion::*;
    match (a, b) {
        (Assertion::Test(Quantity { quantity: a, .. }), Assertion::Test(Quantity { quantity: b, .. })) => {
            a == b
        }
        (Assertion::Test(Fact { fact: a, requires: x }), Assertion::Test(Fact { fact: b, requires: y })) => {
            a == b && x != y
        }
        (
            Assertion::Test(Order {
                workflow: a,
                before: x,
                after: y,
            }),
            Assertion::Test(Order {
                workflow: b,
                before: u,
                after: v,
            }),
        ) => a == b && x == v && y == u,
        _ => false,
    }
}

/// The caller selects the trusted attempt base object ID before evaluating a proposed change.
pub fn check_change_at(repo: &Path, base: &str, change: &Value) -> Res<()> {
    check_change_trusted(repo, base, change, &TrustedEvidence::default())
}

fn check(repo: &Path, base: &str, change: &Value, evidence: &TrustedEvidence) -> Res<()> {
    if change.get("op").is_none()
        && matches!(
            change["kind"].as_str(),
            Some("gate_park" | "gate_resolve" | "standing_add")
        )
    {
        return Ok(());
    }
    let base = git(repo, &["rev-parse", "--verify", &format!("{base}^{{tree}}")])?;
    let base = base.trim();
    let registry = Registry::parse(&git(repo, &["show", &format!("{base}:{REGISTRY}")])?)?;
    let op = text(&change["op"]).ok_or_else(|| invalid("Supply registry operation"))?;
    match op {
        "add" | "change" | "remove" => {
            let raw = &change["entry"];
            let id = text(&raw["id"]).ok_or_else(|| invalid("Supply entry.id"))?;
            let prior = registry.get(id);
            if op == "remove" {
                return registry.remove(repo, prior.ok_or_else(|| invalid(format!("Unknown entry {id}")))?);
            }
            if (op == "add") == prior.is_some() {
                return Err(invalid(format!(
                    "Cannot {op} entry {id}: existence differs in the base tree"
                )));
            }
            let row: Entry =
                serde_json::from_value(raw.clone()).map_err(|err| invalid(format!("{id}: {err}")))?;
            row.validate()?;
            trusted::failure_evidence_exists(repo, &row)?;
            validate_source(repo, base, &row)?;
            registry.compare(prior, &row)
        }
        "diff" => check_diff(repo, base, &registry, evidence),
        "module_paths" => {
            let paths = change["paths"]
                .as_array()
                .ok_or_else(|| invalid("Supply module PATHS"))?;
            if !paths.iter().all(|p| p.as_str().is_some_and(canonical_scope)) {
                return Err(invalid("Invalid module PATHS"));
            }
            check_module_paths(paths.iter().filter_map(Value::as_str))
        }
        "operator_action" => {
            let id = text(&change["id"]).ok_or_else(|| invalid("Supply operator gate ID"))?;
            let gate = registry
                .get(id)
                .filter(|r| r.kind == Kind::OperatorGate)
                .ok_or_else(|| invalid(format!("Unknown operator gate {id}")))?;
            trusted::operator_authorized(repo, gate, evidence)
        }
        "release" => {
            if let Some(row) = registry.entries.iter().find(|r| r.kind == Kind::LegacyApi) {
                return Err(conflict(format!(
                    "release conflicts with legacy API {}; {} must remove it",
                    row.id,
                    row.meta("deleting_module")
                )));
            }
            Ok(())
        }
        _ => Err(invalid(format!("Unknown registry operation {op}"))),
    }
}

pub fn check_change(repo: &Path, change: &Value) -> Res<()> {
    if matches!(change["op"].as_str(), Some("diff" | "change" | "release")) {
        return Err(Failure::new(
            "registry_base",
            "Supply the trusted attempt base through check_change_at",
        ));
    }
    check(repo, "HEAD", change, &TrustedEvidence::default())
}

fn validate_source(repo: &Path, base: &str, row: &Entry) -> Res<()> {
    if let Some(source) = row.meta.get("pstack_source") {
        let valid = text(source).filter(|s| plain_path(s)).is_some_and(|source| {
            git(
                repo,
                &["ls-tree", base, "--", &format!("third_party/pstack/{source}")],
            )
            .is_ok_and(|entry| entry.starts_with("100644 blob ") || entry.starts_with("100755 blob "))
        });
        if row.kind != Kind::Ruling || !valid {
            return Err(invalid(format!(
                "{}: pstack_source must be a committed file under third_party/pstack",
                row.id
            )));
        }
    }
    Ok(())
}

fn is_prompt(path: &str) -> bool {
    path == "engine/DISPATCH.md"
        || ["engine/skills", "engine/agents", "engine/roles"]
            .iter()
            .any(|prefix| {
                path == *prefix
                    || path
                        .strip_prefix(prefix)
                        .is_some_and(|tail| tail.starts_with('/'))
            })
}

fn check_module_paths<'a>(paths: impl Iterator<Item = &'a str>) -> Res<()> {
    let mut prompt = None;
    let mut product = None;
    for path in paths {
        if is_prompt(path) {
            prompt = Some(path);
        }
        if path == "src" || path.starts_with("src/") {
            product = Some(path);
        }
    }
    if let (Some(a), Some(b)) = (prompt, product) {
        return Err(conflict(format!(
            "separate engine prompts ({a}) from product paths ({b})"
        )));
    }
    Ok(())
}

type Restrictions = BTreeSet<(String, bool)>;
type TestMap = BTreeMap<String, Vec<Restrictions>>;

fn tests(source: &str, path: &str) -> Res<(TestMap, BTreeSet<String>)> {
    use syn::{parse::ParseStream, punctuated::Punctuated, visit::Visit, Attribute, Meta, Token};

    fn has(meta: &Meta, name: &str) -> bool {
        meta.path().segments.last().is_some_and(|s| s.ident == name)
            || matches!(meta, Meta::List(list) if list.path.is_ident("cfg_attr") && list
                .parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
                .is_ok_and(|args| args.iter().skip(1).any(|attr| has(attr, name))))
    }

    #[derive(Default)]
    struct Scan {
        modules: Vec<String>,
        inherited: Vec<(String, bool)>,
        tests: TestMap,
        unseen: BTreeSet<String>,
        malformed_group: bool,
    }
    impl Scan {
        fn extend(&mut self, attrs: &[Attribute]) {
            self.inherited.extend(attrs.iter().filter_map(|attr| {
                let ignore = has(&attr.meta, "ignore");
                match &attr.meta {
                    Meta::List(list)
                        if list.path.is_ident("cfg")
                            || (list.path.is_ident("cfg_attr")
                                && (ignore || has(&attr.meta, "cfg") || has(&attr.meta, "test"))) =>
                    {
                        Some((format!("{}({})", list.path.get_ident()?, list.tokens), ignore))
                    }
                    _ if ignore => Some(("ignore".into(), true)),
                    _ => None,
                }
            }));
        }

        fn record(&mut self, name: String, ignored: bool) {
            let mut restrictions: Restrictions = self.inherited.iter().cloned().collect();
            if ignored {
                restrictions.insert(("ignore".into(), true));
            }
            let name = self
                .modules
                .iter()
                .cloned()
                .chain([name])
                .collect::<Vec<_>>()
                .join("::");
            self.tests.entry(name).or_default().push(restrictions);
        }
    }
    impl<'ast> Visit<'ast> for Scan {
        fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
            let prev = self.inherited.len();
            self.extend(&module.attrs);
            self.modules.push(module.ident.to_string());
            syn::visit::visit_item_mod(self, module);
            self.modules.pop();
            self.inherited.truncate(prev);
        }

        fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
            if function
                .attrs
                .iter()
                .any(|attr| has(&attr.meta, "test") || has(&attr.meta, "ignore"))
            {
                let prev = self.inherited.len();
                self.extend(&function.attrs);
                self.record(function.sig.ident.to_string(), false);
                self.inherited.truncate(prev);
            }
        }

        fn visit_impl_item_fn(&mut self, function: &'ast syn::ImplItemFn) {
            if function
                .attrs
                .iter()
                .any(|attr| has(&attr.meta, "test") || has(&attr.meta, "ignore"))
            {
                self.unseen.insert(format!("impl fn {}", function.sig.ident));
            }
        }

        fn visit_item_macro(&mut self, item: &'ast syn::ItemMacro) {
            if !item.mac.path.is_ident("group_tests") {
                let known = item.ident.as_ref().is_some_and(|name| name == "group_tests");
                let body = item.mac.tokens.to_string();
                if !known
                    && body
                        .split(|c: char| !ident_char(c))
                        .any(|word| word == "test" || word == "ignore")
                {
                    self.unseen.insert(format!("macro {body}"));
                }
                return;
            }
            let prev = self.inherited.len();
            self.extend(&item.attrs);
            let groups = item.mac.parse_body_with(|input: ParseStream<'_>| {
                input.parse_terminated(
                    |entry| {
                        let name: syn::Ident = entry.parse()?;
                        let ignored = entry.peek(Token![:]);
                        if ignored {
                            entry.parse::<Token![:]>()?;
                            entry.parse::<syn::LitStr>()?;
                        }
                        Ok((name, ignored))
                    },
                    Token![,],
                )
            });
            match groups {
                Ok(groups) => {
                    for (name, ignored) in groups {
                        self.record(format!("{name}::violations"), ignored);
                    }
                }
                Err(_) => self.malformed_group = true,
            }
            self.inherited.truncate(prev);
        }
    }

    let file = syn::parse_file(source).map_err(|err| invalid(format!("Parse {path}: {err}")))?;
    let mut scan = Scan::default();
    scan.extend(&file.attrs);
    scan.visit_file(&file);
    if scan.malformed_group {
        return Err(invalid(format!("Parse group_tests! in {path}")));
    }
    Ok((scan.tests, scan.unseen))
}

fn check_test_changes(repo: &Path, base: &str, registry: &Registry, path: &str) -> Res<()> {
    let new = source_file(repo, path)?;
    let unskippable = |name: &str| {
        registry.entries.iter().any(|row| {
            row.meta("unskippable") == true
                && row.source["file"] == path
                && (new.is_none() || path == "tests/arch_gates.rs" || row.source["test"] == name)
        })
    };
    if new.is_none() && unskippable("") {
        return Err(conflict(format!("Cannot delete unskippable test source {path}")));
    }
    let listed = git(repo, &["ls-tree", base, "--", path])?;
    let old = if listed.is_empty() {
        String::new()
    } else {
        git(repo, &["show", &format!("{base}:{path}")])?
    };
    let (old, old_unseen) = tests(&old, path)?;
    let (new, new_unseen) = tests(new.as_deref().unwrap_or_default(), path)?;
    if old_unseen != new_unseen {
        registry.protects("unseen test definition", path)?;
    }
    for name in old
        .keys()
        .chain(new.keys().filter(|name| !old.contains_key(*name)))
    {
        let disabled = match (old.get(name), new.get(name)) {
            (Some(before), Some(after)) => before
                .iter()
                .any(|old| !after.iter().any(|new| new.is_subset(old))),
            (Some(_), None) => true,
            (None, Some(after)) => after.iter().any(|attrs| attrs.iter().any(|(_, ignore)| *ignore)),
            (None, None) => false,
        };
        if disabled {
            if unskippable(name) {
                return Err(conflict(format!(
                    "Cannot disable unskippable test {path}::{name}"
                )));
            }
            registry
                .protects("added ignore or group skip", path)
                .map_err(|err| conflict(format!("{path}::{name} lost test coverage; {}", err.message)))?;
        }
    }
    Ok(())
}

fn check_diff(repo: &Path, base: &str, registry: &Registry, evidence: &TrustedEvidence) -> Res<()> {
    let tracked = git(repo, &["diff", "--no-renames", "--name-only", "-z", base, "--"])?;
    let untracked = git(repo, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let paths: BTreeSet<_> = tracked
        .split('\0')
        .chain(untracked.split('\0'))
        .filter(|p| !p.is_empty())
        .collect();
    for path in paths {
        if !plain_path(path) {
            return Err(invalid(format!("Invalid changed path: {path}")));
        }
        if path == REGISTRY {
            let candidate = fs::read_to_string(repo.join(path))
                .map_err(|err| conflict(format!("Cannot remove registry {path}: {err}")))?;
            let candidate = Registry::parse(&candidate)?;
            if registry
                .ci_suites
                .iter()
                .any(|suite| !candidate.ci_suites.contains(suite))
            {
                registry.protects("ci_suites", path)?;
            }
            for (changed, section) in [
                (registry.windows_only != candidate.windows_only, "windows_only"),
                (
                    registry.windows_only_owner_signoff != candidate.windows_only_owner_signoff,
                    "windows_only_owner_signoff",
                ),
                (registry.prose_lint != candidate.prose_lint, "prose_lint"),
            ] {
                if changed {
                    registry.protects(section, path)?;
                }
            }
            for row in &candidate.entries {
                validate_source(repo, base, row)?;
                if registry.get(&row.id) != Some(row) {
                    trusted::failure_evidence_exists(repo, row)?;
                    registry.compare(registry.get(&row.id), row)?;
                }
                if candidate.entries.iter().any(|other| {
                    registry.get(&other.id) != Some(other)
                        && other.id != row.id
                        && row.kind != Kind::Candidate
                        && other.kind != Kind::Candidate
                        && contradicts(&other.asserts, &row.asserts)
                        && other.scope.iter().any(|a| {
                            row.scope
                                .iter()
                                .filter_map(|b| overlap(a, b))
                                .any(|scope| !registry.ruling_for(&other.id, &row.id, scope))
                        })
                }) {
                    return Err(conflict(format!(
                        "{} conflicts with another changed registry entry",
                        row.id
                    )));
                }
            }
            for row in &registry.entries {
                if candidate.get(&row.id).is_none() {
                    registry.remove(repo, row)?;
                }
            }
        }
        if path == RELEASE_GATES || path.starts_with("tests/desktop-smoke/captures/png/") {
            registry.protects("base thresholds and baselines", path)?;
        }
        if is_prompt(path) {
            trusted::prompt_edit_allowed(repo, path, evidence)?;
        }
        if path.ends_with(".rs") {
            check_test_changes(repo, base, registry, path)?;
        }
    }
    Ok(())
}

pub fn correction_candidates(observations: &[Value]) -> Vec<Value> {
    let mut groups: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    for row in observations {
        let Some(kind @ ("correction" | "approval_denial" | "rejected_finding")) = text(&row["kind"]) else {
            continue;
        };
        let Some(key) = text(
            &row[if kind == "approval_denial" {
                "reason"
            } else {
                "check"
            }],
        ) else {
            continue;
        };
        let Some(unit) = text(&row["unit"]).or_else(|| text(&row["event"])) else {
            continue;
        };
        let location = if kind == "rejected_finding" {
            if ask_by_default(row) {
                continue;
            }
            let Some(location) = text(&row["location"]) else {
                continue;
            };
            location
        } else {
            ""
        };
        groups.entry((kind, key, location)).or_default().insert(unit);
    }
    groups.into_iter().filter_map(|((kind, check, location), units)| {
        let count = units.len();
        if kind == "rejected_finding" {
            Some(json!({"kind":"ruling", "check":check, "location":location, "occurrences":count,
                "confidence":if count >= 3 { "recurring" } else { "candidate" }, "owner_approved":false, "evidence":units}))
        } else if count >= 2 {
            Some(json!({"kind":"candidate", "pattern":check, "failed_on":[], "occurrences":count, "evidence":units}))
        } else { None }
    }).collect()
}

fn ask_by_default(finding: &Value) -> bool {
    const TABLE: &str = include_str!("../../engine/registry/ask-by-default.toml");
    let class = |value: &Value| {
        text(value).is_some_and(|name| {
            TABLE
                .lines()
                .filter_map(|line| line.trim().strip_prefix('"'))
                .filter_map(|line| line.split_once('"'))
                .any(|(key, _)| key == name)
        })
    };
    class(&finding["check_class"])
        || class(&finding["risk_class"])
        || matches!(
            finding["severity"].as_str(),
            Some("major" | "blocker" | "high" | "critical")
        )
        || finding["fix_lines"].as_u64().is_some_and(|lines| lines <= 20)
}

pub fn triage_pattern(pattern: &Value, finding: &Value) -> &'static str {
    if ask_by_default(finding) {
        return "ask";
    }
    if !["check", "location"]
        .iter()
        .all(|k| text(&pattern[*k]).is_some() && pattern[*k] == finding[*k])
    {
        return "review";
    }
    if finding["matches_exception"] == true {
        return "review";
    }
    if let Some(test) = text(&pattern["verify_first"]) {
        let verified = &finding["verification"];
        if verified["test"] != test || text(&finding["tree"]).is_none() || finding["tree"] != verified["tree"]
        {
            return "verify_first";
        }
        if verified["passed"] != true {
            return "review";
        }
    }
    if pattern["confidence"] == "strong" && pattern["owner_approved"] == true {
        "dismiss"
    } else {
        "review"
    }
}
