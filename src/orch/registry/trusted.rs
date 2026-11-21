use super::{
    check, conflict, contradicts, git, ident_char, invalid, is_prompt, overlap, plain_path,
    source_file, text, validate_source, Entry, Kind, Registry, REGISTRY, RELEASE_GATES,
};
use crate::base::Res;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

pub struct EvalReceipt {
    pub tree: String,
    pub paths: Vec<String>,
    pub frozen_task: String,
    pub neutral_labels: bool,
    pub read_graph: Vec<String>,
}

pub struct OperatorResolution {
    pub gate: String,
    pub tree: String,
    pub owner_approved: bool,
    pub green_windows: bool,
    pub green_linux: bool,
}

#[derive(Default)]
pub struct TrustedEvidence {
    pub eval_receipts: Vec<EvalReceipt>,
    pub operator_resolutions: Vec<OperatorResolution>,
}

pub fn check_change_trusted(
    repo: &Path,
    base: &str,
    change: &Value,
    evidence: &TrustedEvidence,
) -> Res<()> {
    if !matches!(base.len(), 40 | 64) || !base.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(crate::base::Failure::new(
            "registry_base",
            "Supply a full trusted attempt base object ID",
        ));
    }
    check(repo, base, change, evidence)
}

fn clean_head_tree(repo: &Path, path: &str) -> Res<Option<String>> {
    if !git(repo, &["status", "--porcelain", "-z", "--", path])?.is_empty() {
        return Ok(None);
    }
    Ok(Some(
        git(repo, &["rev-parse", "HEAD^{tree}"])?.trim().to_owned(),
    ))
}

fn prompt_edit_allowed(repo: &Path, path: &str, evidence: &TrustedEvidence) -> Res<()> {
    let tree = clean_head_tree(repo, path)?;
    let bound = tree.is_some_and(|tree| {
        evidence.eval_receipts.iter().any(|receipt| {
            receipt.tree == tree
                && receipt.paths.iter().any(|p| p == path)
                && !receipt.frozen_task.trim().is_empty()
                && receipt.neutral_labels
                && receipt
                    .read_graph
                    .iter()
                    .any(|node| !node.trim().is_empty())
        })
    });
    if bound {
        Ok(())
    } else {
        Err(conflict(format!(
            "Trusted eval evidence bound to the committed tree is required for {path}"
        )))
    }
}

pub(super) fn operator_authorized(
    repo: &Path,
    gate: &Entry,
    evidence: &TrustedEvidence,
) -> Res<()> {
    let tree = clean_head_tree(repo, ".")?;
    let preapproved = gate.meta("preapproved_on_green_both") == true;
    let authorized = tree.is_some_and(|tree| {
        evidence.operator_resolutions.iter().any(|resolution| {
            resolution.gate == gate.id
                && resolution.tree == tree
                && (resolution.owner_approved
                    || (preapproved && resolution.green_windows && resolution.green_linux))
        })
    });
    if authorized {
        Ok(())
    } else {
        Err(conflict(format!(
            "{} requires a trusted operator resolution for the committed tree before executing",
            gate.id
        )))
    }
}

pub(super) fn failure_evidence_exists(repo: &Path, base: &str, row: &Entry) -> Res<()> {
    for item in row.meta("failed_on").as_array().into_iter().flatten() {
        let fail = |what: String| invalid(format!("{}: failed_on {what}", row.id));
        if let Some(commit) = text(&item["commit"]) {
            let hex =
                (7..=64).contains(&commit.len()) && commit.bytes().all(|c| c.is_ascii_hexdigit());
            if !hex || git(repo, &["cat-file", "-e", &format!("{commit}^{{commit}}")]).is_err() {
                return Err(fail(format!(
                    "commit {commit} does not resolve in this repository"
                )));
            }
        }
        if let Some(name) = text(&item["fixture"]) {
            let found = fixture_in_base(repo, base, name).map_err(|err| {
                fail(format!("fixture {name} could not be checked in the base tree: {err}"))
            })?;
            if !found {
                return Err(fail(format!(
                    "fixture {name} names no test declaration in the base tree"
                )));
            }
        }
    }
    Ok(())
}

fn fixture_in_base(repo: &Path, base: &str, name: &str) -> Res<bool> {
    if !name.chars().all(ident_char) {
        return Ok(false);
    }
    let hits = git(
        repo,
        &["grep", "-l", "-z", "-F", "-e", name, base, "--", "tests", "src"],
    )?;
    let prefix = format!("{base}:");
    for hit in hits.split_terminator('\0').filter(|hit| hit.ends_with(".rs")) {
        let path = hit.strip_prefix(&prefix).ok_or_else(|| {
            invalid(format!("Unexpected base-tree search result {hit}"))
        })?;
        let source = git(repo, &["show", hit])?;
        let (declared, _) = tests(&source, path)?;
        if declared
            .keys()
            .any(|qualified| qualified.rsplit("::").next() == Some(name))
        {
            return Ok(true);
        }
    }
    Ok(false)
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
                .any(|attr| has(&attr.meta, "test"))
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
                let group_definition = item.ident.as_ref().is_some_and(|name| name == "group_tests");
                let body = item.mac.tokens.to_string();
                if group_definition
                    || body
                        .split(|c: char| !ident_char(c))
                        .any(|word| word == "test" || word == "ignore")
                {
                    let prev = self.inherited.len();
                    self.extend(&item.attrs);
                    let name = item
                        .ident
                        .as_ref()
                        .or_else(|| item.mac.path.get_ident())
                        .map(ToString::to_string)
                        .unwrap_or_default();
                    self.unseen.insert(format!(
                        "{} macro {name} {body} {:?}",
                        self.modules.join("::"),
                        self.inherited
                    ));
                    self.inherited.truncate(prev);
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
    let unskippable = |name: Option<&str>| {
        registry.entries.iter().any(|row| {
            row.meta("unskippable") == true
                && row.source["file"] == path
                && (path == "tests/arch_gates.rs"
                    || name.is_none_or(|name| row.source["test"] == name))
        })
    };
    if new.is_none() && unskippable(None) {
        return Err(conflict(format!("Cannot delete unskippable test source {path}")));
    }
    let old = base_source_file(repo, base, path)?;
    let (old, old_unseen) = tests(old.as_deref().unwrap_or_default(), path)?;
    let (new, new_unseen) = tests(new.as_deref().unwrap_or_default(), path)?;
    if old_unseen != new_unseen {
        if unskippable(None) {
            return Err(conflict(format!(
                "Cannot change an unseen test definition in unskippable test source {path}"
            )));
        }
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
            if unskippable(Some(name)) {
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

fn base_source_file(repo: &Path, base: &str, path: &str) -> Res<Option<String>> {
    if git(repo, &["ls-tree", base, "--", path])?.is_empty() {
        return Ok(None);
    }
    git(repo, &["show", &format!("{base}:{path}")]).map(Some)
}

type CargoFields<'a> = BTreeMap<String, Vec<&'a str>>;

#[derive(Default)]
struct CargoTests<'a> {
    package: CargoFields<'a>,
    workspace: CargoFields<'a>,
    workspace_package: CargoFields<'a>,
    workspace_root: bool,
    targets: Vec<CargoFields<'a>>,
}

impl CargoTests<'_> {
    fn workspace_selection_changed(&self, candidate: &Self) -> bool {
        self.workspace_root != candidate.workspace_root
            || self.package.contains_key("name") != candidate.package.contains_key("name")
            || self.package.get("workspace") != candidate.package.get("workspace")
            || ["members", "default-members", "exclude"]
                .iter()
                .any(|key| self.workspace.get(*key) != candidate.workspace.get(*key))
    }

    fn legacy_auto_discovery_disabled(&self) -> bool {
        if self.targets.is_empty() || self.package.contains_key("autotests") {
            return false;
        }
        let workspace_edition = || {
            self.workspace_package.get("edition")
                .or_else(|| self.workspace.get("package.edition"))
                .and_then(|edition| edition.first().copied())
        };
        let edition = match self.package.get("edition").map(Vec::as_slice) {
            Some([edition]) => Some(*edition),
            Some(["{", .., "}"]) | None if self.package.contains_key("edition")
                || self.package.contains_key("edition.workspace") => workspace_edition(),
            _ => None,
        };
        edition.and_then(cargo_word).is_none_or(|edition| edition == "2015")
    }
}

fn cargo_word(token: &str) -> Option<String> {
    if let Some(literal) = token.strip_prefix("'''").and_then(|s| s.strip_suffix("'''")) {
        return Some(literal.strip_prefix("\r\n")
            .or_else(|| literal.strip_prefix('\n')).unwrap_or(literal).to_owned());
    }
    if let Some(literal) = token.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')) {
        return Some(literal.to_owned());
    }
    if token.starts_with('"') {
        return serde_json::from_str(token).ok();
    }
    Some(token.to_owned())
}

fn cargo_items<'a>(
    tokens: impl Iterator<Item = &'a str>,
    separator: &str,
) -> Option<Vec<Vec<&'a str>>> {
    let mut items = Vec::new();
    let mut item = Vec::new();
    let mut closing = Vec::new();
    for token in tokens {
        match token {
            "[" => closing.push("]"),
            "{" => closing.push("}"),
            "]" | "}" => {
                if closing.pop() != Some(token) {
                    return None;
                }
            }
            "'" | "\"" => return None,
            token if token == separator && closing.is_empty() => {
                if !item.is_empty() {
                    items.push(std::mem::take(&mut item));
                }
                continue;
            }
            _ => {}
        }
        if token != "\n" {
            item.push(token);
        }
    }
    if !item.is_empty() {
        items.push(item);
    }
    closing.is_empty().then_some(items)
}

fn cargo_assignment<'a>(fields: &mut CargoFields<'a>, item: &[&'a str]) -> Option<()> {
    let mut parts = item.splitn(2, |token| *token == "=");
    let key = parts.next()?.iter().map(|token| {
        if *token == "." { Some(".".into()) } else { Some(cargo_word(token)?.replace('.', "\\.")) }
    }).collect::<Option<Vec<_>>>()?;
    fields.insert(key.join(""), parts.next()?.to_vec());
    Some(())
}

fn cargo_inline_fields<'a>(tokens: &[&'a str]) -> Option<CargoFields<'a>> {
    let mut fields = CargoFields::new();
    for item in cargo_items(tokens.iter().copied(), ",")? {
        cargo_assignment(&mut fields, &item)?;
    }
    Some(fields)
}

fn cargo_test_settings(source: &str) -> Option<CargoTests<'_>> {
    static TOKENS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r#"(?xs)
            """(?:[^"\\]|\\.|"{1,2}(?:[^"\\]|\\.))*"{3,5}
            |'''(?:[^']|'{1,2}[^'])*'{3,5}
            |"(?:[^"\\\r\n]|\\[^\r\n])*"
            |'[^'\r\n]*'
            |\#[^\r\n]*|[\x20\t\r]+|[A-Za-z0-9_-]+|.
        "#).expect("valid manifest token expression")
    });
    let tokens = TOKENS.find_iter(source).map(|m| m.as_str())
        .filter(|token| !token.starts_with('#') && (!token.trim().is_empty() || *token == "\n"));
    let mut result = CargoTests::default();
    let mut table = "";
    for item in cargo_items(tokens, "\n")? {
        match item.as_slice() {
            ["[", "[", key, "]", "]"] if cargo_word(key)? == "test" => {
                table = "test";
                result.targets.push(CargoFields::new());
            }
            ["[", key, "]"] if matches!(cargo_word(key)?.as_str(), "package" | "project") => {
                table = "package";
            }
            ["[", key, "]"] if cargo_word(key)? == "workspace" => {
                table = "workspace";
                result.workspace_root = true;
            }
            ["[", parent, ".", key, "]"]
                if cargo_word(parent)? == "workspace" && cargo_word(key)? == "package" =>
            {
                table = "workspace.package";
                result.workspace_root = true;
            }
            ["[", parent, ".", ..] if cargo_word(parent)? == "workspace" => {
                table = "other";
                result.workspace_root = true;
            }
            ["[", ..] => table = "other",
            _ if table == "test" => cargo_assignment(result.targets.last_mut()?, &item)?,
            _ if table == "package" => cargo_assignment(&mut result.package, &item)?,
            _ if table == "workspace" => cargo_assignment(&mut result.workspace, &item)?,
            _ if table == "workspace.package" => cargo_assignment(&mut result.workspace_package, &item)?,
            [package, ".", rest @ ..] if table.is_empty()
                && matches!(cargo_word(package)?.as_str(), "package" | "project") =>
            {
                cargo_assignment(&mut result.package, rest)?;
            }
            [workspace, ".", package, ".", rest @ ..] if table.is_empty()
                && cargo_word(workspace)? == "workspace" && cargo_word(package)? == "package" =>
            {
                result.workspace_root = true;
                cargo_assignment(&mut result.workspace_package, rest)?;
            }
            [workspace, ".", rest @ ..] if table.is_empty()
                && cargo_word(workspace)? == "workspace" =>
            {
                result.workspace_root = true;
                cargo_assignment(&mut result.workspace, rest)?;
            }
            [workspace, "=", "{", fields @ .., "}"]
                if table.is_empty() && cargo_word(workspace)? == "workspace" =>
            {
                result.workspace_root = true;
                result.workspace = cargo_inline_fields(fields)?;
                if let Some(["{", package @ .., "}"]) = result.workspace.get("package").map(Vec::as_slice) {
                    result.workspace_package = cargo_inline_fields(package)?;
                }
            }
            [package, "=", "{", fields @ .., "}"]
                if table.is_empty() && matches!(cargo_word(package)?.as_str(), "package" | "project") =>
            {
                result.package = cargo_inline_fields(fields)?;
            }
            [test, "=", "[", targets @ .., "]"]
                if table.is_empty() && cargo_word(test)? == "test" =>
            {
                for target in cargo_items(targets.iter().copied(), ",")? {
                    let ["{", fields @ .., "}"] = target.as_slice() else { return None };
                    result.targets.push(cargo_inline_fields(fields)?);
                }
            }
            _ => {}
        }
    }
    Some(result)
}

fn auto_test_name(source: &str) -> Option<&str> {
    let path = source.strip_prefix("tests/")?;
    match path.split_once('/') {
        Some((name, _)) => Some(name),
        None => path.strip_suffix(".rs"),
    }
}

fn cargo_test_path(package: &str, path: &str) -> Option<String> {
    let path = path.replace('\\', "/");
    if path.starts_with('/') || path.contains(':') {
        return None;
    }
    let mut parts: Vec<_> = package.split('/').filter(|part| !part.is_empty()).collect();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => { parts.pop()?; }
            part => parts.push(part),
        }
    }
    Some(parts.join("/"))
}

fn unskippable_sources(registry: &Registry) -> impl Iterator<Item = &str> {
    registry.entries.iter()
        .filter(|row| row.meta("unskippable") == true)
        .filter_map(|row| row.source["file"].as_str())
}

fn check_cargo_test_changes(repo: &Path, base: &str, registry: &Registry, path: &str) -> Res<()> {
    let package = path.strip_suffix("Cargo.toml").unwrap_or_default();
    let old = base_source_file(repo, base, path)?;
    let new = source_file(repo, path)?;
    let removal = old.is_some() && new.is_none();
    let malformed = || invalid(format!("Cannot inspect Cargo test targets in {path}"));
    let old = cargo_test_settings(old.as_deref().unwrap_or_default()).ok_or_else(malformed)?;
    let new = cargo_test_settings(new.as_deref().unwrap_or_default()).ok_or_else(malformed)?;
    let selection_changed = removal || old.workspace_selection_changed(&new)
        || old.package.get("autotests") != new.package.get("autotests")
        || old.legacy_auto_discovery_disabled() != new.legacy_auto_discovery_disabled();
    let cannot_disable = || conflict(format!("Cannot change unskippable Cargo test targets in {path}"));
    if selection_changed && unskippable_sources(registry).any(|source| {
        source.strip_prefix(package).and_then(auto_test_name).is_some()
    }) {
        return Err(cannot_disable());
    }
    let mut target_changed = false;
    for target in old.targets.iter().filter(|t| selection_changed || !new.targets.contains(t))
        .chain(new.targets.iter().filter(|t| !old.targets.contains(t)))
    {
        target_changed = true;
        let word = |key: &str| -> Res<Option<String>> {
            target.get(key).map(|value| match value.as_slice() {
                [word] => cargo_word(word).ok_or_else(malformed),
                _ => Err(malformed()),
            }).transpose()
        };
        let name = word("name")?;
        let source = word("path")?.as_deref().and_then(|source| cargo_test_path(package, source));
        if unskippable_sources(registry).any(|entry| {
            source.as_deref().is_some_and(|source| entry.eq_ignore_ascii_case(source))
                || entry.strip_prefix(package).and_then(auto_test_name).is_some_and(|entry| {
                    name.as_deref() == Some(entry) || (target.contains_key("path") && source.is_none())
                })
        }) {
            return Err(cannot_disable());
        }
    }
    if target_changed || selection_changed {
        registry.protects("Cargo test targets", path)?;
    }
    Ok(())
}

fn check_cargo_configs(repo: &Path, base: &str, registry: &Registry, paths: &BTreeSet<&str>) -> Res<()> {
    for directory in [".cargo", "tests/.cargo", "tests/desktop-smoke/.cargo"] {
        for filename in ["config", "config.toml"] {
            let path = format!("{directory}/{filename}");
            let listed = paths.contains(path.as_str()) || (cfg!(windows)
                && paths.iter().any(|changed| changed.eq_ignore_ascii_case(&path)));
            if !listed {
                match fs::symlink_metadata(repo.join(&path)) {
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
                    Err(err) => return Err(invalid(format!("Inspect {path}: {err}"))),
                    Ok(metadata) if !metadata.is_file() => {
                        return Err(invalid(format!("Cargo config is not a regular file: {path}")));
                    }
                    Ok(_) => {}
                }
                let candidate = source_file(repo, &path)?.map(|text| text.replace("\r\n", "\n"));
                let trusted = base_source_file(repo, base, &path)?.map(|text| text.replace("\r\n", "\n"));
                if candidate == trusted {
                    continue;
                }
            }
            if unskippable_sources(registry).any(|source| {
                directory == ".cargo" || source.starts_with("tests/desktop-smoke/")
            }) {
                return Err(conflict(format!("Cannot change unskippable Cargo test targets via {path}")));
            }
            registry.protects("Cargo test targets", &path)?;
        }
    }
    Ok(())
}

pub(super) fn check_diff(repo: &Path, base: &str, registry: &Registry, evidence: &TrustedEvidence) -> Res<()> {
    let tracked = git(repo, &["diff", "--no-renames", "--name-only", "-z", base, "--"])?;
    let untracked = git(repo, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let paths: BTreeSet<_> = tracked
        .split('\0')
        .chain(untracked.split('\0'))
        .filter(|p| !p.is_empty())
        .collect();
    check_cargo_configs(repo, base, registry, &paths)?;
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
                    failure_evidence_exists(repo, base, row)?;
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
            prompt_edit_allowed(repo, path, evidence)?;
        }
        if matches!(path, "Cargo.toml" | "tests/desktop-smoke/Cargo.toml") {
            check_cargo_test_changes(repo, base, registry, path)?;
        }
        if path.ends_with(".rs") {
            check_test_changes(repo, base, registry, path)?;
        }
    }
    Ok(())
}
