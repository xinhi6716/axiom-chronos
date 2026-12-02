use super::{standing_unit, Evidence, Unit, WAIVE_KIND};
use crate::base::{now_iso, Failure, Res};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub const CHECKED_KIND: &str = "checked";

const ALTERNATIVES: (&str, &str) = ("ALTERNATIVES", "For multiple modules, put the options and reasons on one top-level line before the modules.");
const USAGE: (&str, &str) = ("USAGE", "Start every CONTRACT with a concrete caller example.");
const DEPENDS_REASON: (&str, &str) = ("DEPENDS_REASON", "Give one indented line per dependency, starting with its id and naming the interface it supplies.");
const DOC: (&str, &str) = ("DOC", "If another module depends on this module, include runnable caller examples.");
const YOU_SEE: (&str, &str) = ("YOU_SEE", "For a CLI or desktop module, including any PATHS under src/cli/ or src/desktop/, describe the user-visible outcome.");
const VERIFY_LIVE: (&str, &str) = ("VERIFY_LIVE", "For those same modules, give a command that checks the user-visible outcome.");
const VERIFY_PERF: (&str, &str) = ("VERIFY_PERF", "For a SERVES plan item whose title contains perf or performance, give a command that checks the performance requirement.");

pub(super) fn plan_map_sections() -> String {
    [ALTERNATIVES, USAGE, DEPENDS_REASON, DOC, YOU_SEE, VERIFY_LIVE, VERIFY_PERF]
        .iter().map(|(name, guidance)| format!("- {name}. {guidance}\n")).collect()
}

pub(super) fn plan_lint(
    plan: &str,
    text: &str,
    items: &[super::PlanItem],
    ids: &[&str],
    fields: &[std::collections::HashMap<String, String>],
    paths: &[Vec<String>],
    deps: &[Vec<String>],
) -> Vec<super::MapProblem> {
    let mut problems = Vec::new();
    let mut add = |module: Option<&str>, kind: &str, message: String| {
        problems.push(super::MapProblem {
            module: module.map(str::to_owned),
            kind: kind.into(),
            message,
        })
    };
    for (n, message) in plan_prose(plan) {
        add(None, "plan_prose", format!("plan line {n}: {message}"));
    }
    if items.is_empty() {
        return problems;
    }
    if ids.len() > 1
        && !text.lines().any(|l| {
            l.strip_prefix(ALTERNATIVES.0)
                .and_then(|line| line.strip_prefix(' '))
                .is_some_and(|s| !s.trim().is_empty())
        })
    {
        add(
            None,
            "alternatives",
            "multi-module architecture must record ALTERNATIVES".into(),
        );
    }
    for (i, id) in ids.iter().enumerate() {
        let field = |s: &str| fields[i].get(s).map_or("", |s| s.trim());
        let mut require = |ok: bool, kind: &str, message: String| {
            if !ok {
                add(Some(id), kind, message)
            }
        };
        require(
            field("CONTRACT").strip_prefix(USAGE.0).is_some_and(|s| s.starts_with([' ', ':'])),
            "contract_usage",
            "start CONTRACT with a caller USAGE example".into(),
        );
        let mut accept = field("ACCEPT").split_whitespace();
        if let Some(file) = accept.next() {
            require(
                super::covers(&paths[i], file.trim_end_matches(',')),
                "accept_path",
                format!("ACCEPT test {file} must be inside PATHS"),
            );
        }
        for dep in &deps[i] {
            require(
                field(DEPENDS_REASON.0).lines().any(|l| {
                    l.split_once(char::is_whitespace)
                        .is_some_and(|(name, reason)| {
                            name.trim_end_matches(':') == dep && !reason.trim().is_empty()
                        })
                }),
                "depends_reason",
                format!("give a code-level DEPENDS_REASON for {dep}"),
            );
        }
        if deps.iter().any(|d| d.iter().any(|v| v == id)) {
            require(
                !field(DOC.0).is_empty(),
                "shared_api_doc",
                "shared contract needs a DOC with runnable caller examples".into(),
            );
        }
        if matches!(field("SURFACE"), "cli" | "desktop")
            || paths[i]
                .iter()
                .any(|p| p.starts_with("src/desktop/") || p.starts_with("src/cli/"))
        {
            require(
                !field(YOU_SEE.0).is_empty(),
                "you_see",
                "surface changes need a user-visible YOU_SEE outcome".into(),
            );
            require(
                !field(VERIFY_LIVE.0).is_empty(),
                "verify_live",
                "surface changes need VERIFY_LIVE".into(),
            );
        }
        if items.iter().any(|p| {
            field("SERVES").split_whitespace().any(|s| s == p.id)
                && p.title.split(|c: char| !c.is_alphanumeric()).any(|w| {
                    w.eq_ignore_ascii_case("perf") || w.eq_ignore_ascii_case("performance")
                })
        }) {
            require(
                !field(VERIFY_PERF.0).is_empty(),
                "verify_perf",
                "performance item needs VERIFY_PERF".into(),
            );
        }
    }
    problems
}

fn plan_prose(plan: &str) -> Vec<(usize, String)> {
    let mut problems = Vec::new();
    let mut fence: Option<(u8, usize)> = None;
    let mut closed = false;
    let links = regex::Regex::new(r"!\[[^\]]*\]\([^)]*\)|\]\([^)]*\)").unwrap();
    let colon = regex::Regex::new(r": \S").unwrap();
    let ticks = regex::Regex::new(r"`+").unwrap();
    let start = if plan.lines().next() == Some("---") {
        plan.lines()
            .skip(1)
            .position(|l| l == "---")
            .map_or(0, |n| n + 2)
    } else {
        0
    };
    for (i, line) in plan.lines().enumerate().skip(start) {
        let trim = line.trim_start_matches(' ');
        let first = trim.bytes().next().unwrap_or(0);
        let k = trim.bytes().take_while(|c| *c == first).count();
        if line.len() - trim.len() <= 3 && matches!(first, b'~' | b'`') && k >= 3 {
            if let Some((opening, n)) = fence {
                if first == opening && k >= n && trim[k..].trim_matches([' ', '\t']).is_empty() {
                    fence = None;
                }
            } else if first == b'~' || !trim[k..].contains('`') {
                fence = Some((first, k));
            }
        }
        if fence.is_some() {
            continue;
        }
        if let Some(title) = line.strip_prefix("## ") {
            if closed && !title.trim().starts_with("Appendix") {
                problems.push((
                    i + 1,
                    format!(
                        "\"## {}\" after Close the program is not an appendix",
                        title.trim()
                    ),
                ));
            }
            closed |= title.trim() == "Close the program";
        }
        let runs: Vec<_> = ticks.find_iter(line).collect();
        let mut cursor = 0;
        let mut prose = String::new();
        let mut j = 0;
        while j < runs.len() {
            if let Some(end) = (j + 1..runs.len()).find(|&end| runs[end].len() == runs[j].len()) {
                prose.push_str(&line[cursor..runs[j].start()]);
                prose.push('`');
                cursor = runs[end].end();
                j = end + 1;
            } else {
                j += 1;
            }
        }
        prose.push_str(&line[cursor..]);
        let prose = links.replace_all(&prose, "");
        for (bad, msg) in [
            (prose.contains(['–', '—']), "long dash"),
            (prose.contains(['‘', '’', '“', '”']), "curly quote"),
            (colon.is_match(&prose), "mid-sentence colon"),
        ] {
            if bad {
                problems.push((i + 1, msg.into()));
            }
        }
    }
    problems
}

fn io(err: impl std::fmt::Display) -> Failure {
    Failure::new("io", err.to_string())
}

pub(super) fn dispatch_evidence(store: &Path, unit: &str, brief: &str) -> Res<()> {
    use std::collections::BTreeMap;
    crate::base::require_slug("unit", unit)?;
    let units = super::read_units(store)?;
    let Some(track) = units.iter().find(|u| u.id == unit).map(|u| &u.track) else {
        return Err(Failure::new("not_found", format!("unit {unit} not found")));
    };
    let members: BTreeSet<_> = units
        .iter()
        .filter(|u| &u.track == track)
        .map(|u| u.id.as_str())
        .collect();
    let mut now = BTreeMap::<String, String>::new();
    for id in &members {
        crate::base::require_slug("unit", id)?;
        for suffix in [
            "verdict.json",
            "pm-qa.verdict.json",
            "astra.verdict.json",
            "findings.json",
        ] {
            let path = format!("reports/{id}.{suffix}");
            match crate::storage::archive::read(&store.join(&path)) {
                Ok(bytes) => {
                    now.insert(path, crate::seams::sha256_hex(&bytes));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(io(e)),
            }
        }
    }
    for path in [
        "evidence/proof.jsonl",
        "receipts/runs.jsonl",
        "receipts/routing.jsonl",
        "alerts.jsonl",
        "events.jsonl",
    ] {
        let bytes = match crate::storage::archive::read(&store.join(path)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(io(e)),
        };
        for (i, raw) in bytes.split_inclusive(|b| *b == b'\n').enumerate() {
            if !raw.ends_with(b"\n") {
                break;
            }
            let row: Value = serde_json::from_slice(raw).map_err(io)?;
            if path == "events.jsonl"
                && !matches!(row["kind"].as_str(), Some("alert" | "finding" | "receipt"))
            {
                continue;
            }
            if row["module"].as_str() == Some(track)
                || row["unit"].as_str().is_some_and(|u| members.contains(u))
            {
                now.insert(format!("{path}#L{}", i + 1), crate::seams::sha256_hex(raw));
            }
        }
    }
    let base = store
        .join("routing")
        .join(format!("{unit}.brief-evidence.json"));
    match std::fs::read(&base) {
        Ok(bytes) => {
            let last: BTreeMap<String, String> = serde_json::from_slice(&bytes).map_err(io)?;
            for (p, sha) in &now {
                if last.get(p) != Some(sha)
                    && !brief
                        .lines()
                        .any(|l| l.split_whitespace().eq(["EVIDENCE", p, sha]))
                {
                    return Err(Failure::new(
                        "brief_stale_evidence",
                        format!("brief for {unit} needs EVIDENCE {p} {sha}"),
                    ));
                }
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
        Err(e) => return Err(io(e)),
    }
    std::fs::create_dir_all(base.parent().unwrap()).map_err(io)?;
    crate::base::atomic_write(&base, &serde_json::to_vec(&now).map_err(io)?).map_err(io)
}

const DENIED_LINTS: &str = "ambiguous_associated_items ambiguous_glob_imports arithmetic_overflow binary_asm_labels bindings_with_variant_name conflicting_repr_hints dangerous_implicit_autorefs default_overrides_default_fields dependency_on_unit_never_type_fallback deref_nullptr duplicate_features elided_lifetimes_in_associated_constant enum_intrinsics_non_enums explicit_builtin_cfgs_in_flags ill_formed_attribute_input incomplete_include ineffective_unstable_trait_impl invalid_atomic_ordering invalid_from_utf8_unchecked invalid_macro_export_arguments invalid_null_arguments invalid_reference_casting invalid_runtime_symbol_definitions invalid_type_param_default legacy_derive_helpers let_underscore_lock long_running_const_eval macro_expanded_macro_exports_accessed_by_absolute_paths mutable_transmutes named_asm_labels never_type_fallback_flowing_into_unsafe no_mangle_const_items out_of_scope_macro_calls overflowing_literals patterns_in_fns_without_body proc_macro_derive_resolution_fallback pub_use_of_private_extern_crate semicolon_in_expressions_from_macros test_unstable_lint text_direction_codepoint_in_comment text_direction_codepoint_in_literal unconditional_panic undropped_manually_drops uninhabited_static unknown_crate_types useless_deprecated varargs_without_pattern unused_must_use unsafe_op_in_unsafe_fn clippy::correctness";

struct Suppressions<'a> {
    added: Vec<std::ops::Range<usize>>,
    path: &'a str,
    findings: &'a mut Vec<Value>,
}

impl<'a> syn::visit::Visit<'a> for Suppressions<'_> {
    fn visit_attribute(&mut self, attr: &'a syn::Attribute) {
        use syn::{punctuated::Punctuated, spanned::Spanned, Expr, Lit, Meta, Token};
        let span = attr.span();
        if !attr.path().is_ident("allow")
            || !self
                .added
                .iter()
                .any(|r| r.start <= span.end().line && span.start().line < r.end)
        {
            return;
        }
        let Ok(items) = attr.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated)
        else {
            return;
        };
        let reason = items.iter().any(|meta| matches!(meta, Meta::NameValue(n) if n.path.is_ident("reason") && matches!(&n.value, Expr::Lit(e) if matches!(&e.lit, Lit::Str(s) if !s.value().trim().is_empty()))));
        for item in items {
            let Meta::Path(p) = item else { continue };
            let lint = p
                .segments
                .iter()
                .map(|s| s.ident.to_string())
                .collect::<Vec<_>>()
                .join("::");
            let correctness = DENIED_LINTS.split_whitespace().any(|s| s == lint);
            if correctness || !reason {
                self.findings.push(serde_json::json!({"kind":"suppression", "severity": if correctness { "major" } else { "minor" }, "path":self.path, "line":span.start().line, "message": if correctness { format!("Correctness lint {lint} may not be suppressed. Fix the diagnosed condition.") } else { format!("Suppression of {lint} needs a reason.") }}));
            }
        }
    }
}

pub(super) fn lint_suppressions(
    repo: &Path,
    base: &str,
    head: &str,
    paths: &BTreeSet<String>,
    findings: &mut Vec<Value>,
) -> Res<()> {
    use syn::visit::Visit;
    for path in paths.iter().filter(|p| p.ends_with(".rs")) {
        let diff = super::report::git(
            repo,
            &[
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--unified=0",
                base,
                head,
                "--",
                path,
            ],
        )?;
        let added: Vec<_> = String::from_utf8_lossy(&diff)
            .lines()
            .filter_map(|l| {
                let range = l
                    .strip_prefix("@@ -")?
                    .split_whitespace()
                    .nth(1)?
                    .strip_prefix('+')?;
                let (start, count) = range.split_once(',').unwrap_or((range, "1"));
                let start = start.parse::<usize>().ok()?;
                let count = count.parse::<usize>().ok()?;
                (count != 0).then_some(start..start + count)
            })
            .collect();
        if added.is_empty() {
            continue;
        }
        let source = super::report::git(repo, &["show", &format!("{head}:{path}")])?;
        let source = std::str::from_utf8(&source)
            .map_err(|e| Failure::new("lint_source", format!("{path}: {e}")))?;
        let ast = syn::parse_file(source)
            .map_err(|e| Failure::new("lint_source", format!("{path}: {e}")))?;
        Suppressions {
            added,
            path,
            findings,
        }
        .visit_file(&ast);
    }
    Ok(())
}

pub fn review_verdict_path(store: &Path, unit: &str, reviewer: &str) -> PathBuf {
    let suffix = if reviewer == "chronos:pm-qa" {
        ".pm-qa.verdict.json"
    } else if reviewer.starts_with("engine-astra:") {
        ".astra.verdict.json"
    } else {
        ".verdict.json"
    };
    store.join("reports").join(format!("{unit}{suffix}"))
}

pub fn review_id(unit: &str, n: usize) -> String {
    format!("{unit}#{n}")
}

pub fn rejections(rows: &[Evidence]) -> Vec<(usize, String)> {
    let Some(index) = rows.iter().rposition(|row| row.kind == "review") else {
        return Vec::new();
    };
    let review = &rows[index];
    rows[index + 1..]
        .iter()
        .filter(|row| row.kind == CHECKED_KIND && row.commit == review.commit)
        .filter_map(|row| {
            let (number, reason) = row.command.split_once(" rejected ")?;
            if number.is_empty()
                || !number.bytes().all(|c| c.is_ascii_digit())
                || reason.trim().is_empty()
            {
                return None;
            }
            Some((number.parse().ok().filter(|&n| n > 0)?, reason.to_owned()))
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Severity {
    Blocker,
    Major,
    Minor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Needs {
    Smoke,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub number: usize,
    pub check: String,
    pub severity: Severity,
    pub location: String,
    pub evidence: String,
    pub fix: String,
    pub needs: Option<Needs>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub unit: String,
    pub tree: String,
    pub verdict: String,
    pub findings: Vec<Finding>,
}

pub fn parse_verdict(text: &str) -> Res<Verdict> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
    let required = |name: &str| -> Res<String> {
        value
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Failure::new("invalid_argument", format!("missing {name}")))
    };
    let verdict = required("verdict")?;
    let items = value
        .get("findings")
        .and_then(Value::as_array)
        .ok_or_else(|| Failure::new("invalid_argument", "missing findings"))?;
    let unit = required("unit")?;
    let tree = required("tree")?;
    let findings = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let number = index + 1;
            let string = |key: &str| {
                item.get(key)
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned()
            };
            let severity = match string("severity").to_ascii_lowercase().as_str() {
                "blocker" => Severity::Blocker,
                "major" => Severity::Major,
                _ => Severity::Minor,
            };
            let needs = match item.get("needs") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if s == "smoke" => Some(Needs::Smoke),
                Some(Value::String(s)) if s == "manual" => Some(Needs::Manual),
                Some(other) => {
                    return Err(Failure::new(
                        "invalid_argument",
                        format!("finding {number}: invalid needs {other}"),
                    ))
                }
            };
            Ok(Finding {
                number,
                check: string("check"),
                severity,
                location: string("location"),
                evidence: string("evidence"),
                fix: string("fix"),
                needs,
            })
        })
        .collect::<Res<Vec<_>>>()?;
    Ok(Verdict {
        unit,
        tree,
        verdict,
        findings,
    })
}

pub fn verdict_path(store: &Path, unit: &str) -> PathBuf {
    store.join("reports").join(format!("{unit}.verdict.json"))
}

pub fn read_verdict(store: &Path, unit: &str) -> Res<Option<Verdict>> {
    match std::fs::read_to_string(verdict_path(store, unit)) {
        Ok(text) => parse_verdict(&text).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Failure::new("io", e.to_string())),
    }
}

impl Finding {
    pub fn is_serious(&self) -> bool {
        matches!(self.severity, Severity::Blocker | Severity::Major)
    }
    pub fn needs_check(&self) -> bool {
        self.check == "untested" && self.needs.is_some()
    }
    pub fn fails(&self) -> bool {
        self.is_serious() && !self.needs_check()
    }
}

pub fn passes(v: &Verdict, waived: &BTreeSet<usize>) -> bool {
    v.findings
        .iter()
        .all(|f| !f.fails() || waived.contains(&f.number))
        && (v.verdict.eq_ignore_ascii_case("pass") || v.findings.iter().any(Finding::is_serious))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiver {
    pub number: usize,
    pub reason: String,
    pub tree: String,
    pub closes: bool,
}

pub fn waivers(rows: &[Evidence]) -> Vec<Waiver> {
    let Some(index) = rows.iter().rposition(|row| row.kind == "review") else {
        return Vec::new();
    };
    let review = &rows[index];
    rows[index + 1..]
        .iter()
        .filter(|row| row.kind == WAIVE_KIND && row.commit == review.commit)
        .filter_map(|row| {
            let (number, reason) = row.command.split_once(' ')?;
            if number.is_empty()
                || !number.bytes().all(|c| c.is_ascii_digit())
                || reason.trim().is_empty()
            {
                return None;
            }
            let number = number.parse().ok().filter(|&n| n > 0)?;
            Some(Waiver {
                number,
                reason: reason.to_owned(),
                tree: row.commit.clone(),
                closes: row.exit_code == 0,
            })
        })
        .collect()
}

pub fn waive_row(number: usize, reason: &str, tree: &str, closes: bool) -> Evidence {
    Evidence {
        kind: WAIVE_KIND.into(),
        command: format!("{number} {reason}"),
        exit_code: if closes { 0 } else { 1 },
        commit: tree.into(),
        ts: now_iso(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Class {
    Open,
    Answered,
    NeedsCheck,
    Ruled(String),
    Resolved,
    Minor,
}

pub fn classify(units: &[Unit], unit: &Unit, f: &Finding, waivers: &[Waiver]) -> Class {
    if let Some(waiver) = waivers.iter().find(|w| w.number == f.number) {
        return Class::Ruled(waiver.reason.clone());
    }
    if f.needs_check() {
        return Class::NeedsCheck;
    }
    if !f.is_serious() {
        return Class::Minor;
    }
    match standing_unit(units, unit) {
        Some(standing) if standing.state == "verified" && standing.id == unit.id => Class::Resolved,
        Some(standing) if standing.state == "verified" => Class::Answered,
        _ => Class::Open,
    }
}
