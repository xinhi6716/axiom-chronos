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
    let listed = git(repo, &["ls-tree", base, "--", path])?;
    let old = if listed.is_empty() {
        String::new()
    } else {
        git(repo, &["show", &format!("{base}:{path}")])?
    };
    let (old, old_unseen) = tests(&old, path)?;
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

pub(super) fn check_diff(repo: &Path, base: &str, registry: &Registry, evidence: &TrustedEvidence) -> Res<()> {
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
        if path.ends_with(".rs") {
            check_test_changes(repo, base, registry, path)?;
        }
    }
    Ok(())
}
