use crate::base::{Failure, Res};
use crate::orch::parse::{covers, parse_brief, parse_map, Brief, MatrixKind, MatrixRow};
use crate::seams::contracts::{
    FixRoute, RowKind, TestRow, UnitId, CODEX_INPUT_LIMIT, INPUT_TOO_LARGE,
};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

pub fn routed_store(store: &Path) -> Res<bool> {
    let text = match crate::base::read_view::read_to_string(store.join("modules.md")) {
        Ok(text) => text,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::InvalidData
            ) =>
        {
            return Ok(false)
        }
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    Ok(parse_map(&text).is_ok_and(|map| {
        !map.modules.is_empty()
            && map
                .modules
                .iter()
                .all(|m| m.routing.iter().any(|r| r.key == "default"))
    }))
}

pub fn dispatch_evidence(store: &Path, unit: &str, text: &str) -> Res<()> {
    super::findings::dispatch_evidence(store, unit, text)
}

pub fn for_attempt(
    server: &crate::codex::AppServer,
    store: &Path,
    unit: &str,
    attempt: &str,
    role: &str,
    brief: &Brief,
    explicit: Option<&str>,
    settings: impl FnOnce() -> Res<String>,
) -> Res<crate::codex::routing::RoutingSnapshot> {
    use crate::codex::routing;
    check_input(store, &brief.text)?;
    if let Some(s) = routing::read_snapshot(store, unit)?.filter(|s| s.attempt_id == attempt) {
        routing::check_floor(s.tier, &s.model)?;
        return Ok(s);
    }
    dispatch_evidence(store, unit, &brief.text)?;
    let fix = routing::read_fix(store, unit)?;
    let line = if fix.is_some() {
        None
    } else {
        let track = super::read_units(store)?
            .into_iter()
            .find(|u| u.id == unit)
            .map(|u| u.track);
        let path = store.join("modules.md");
        let map = match crate::base::read_view::read_to_string(&path) {
            Ok(text) => Some(parse_map(&text).map_err(|e| Failure::new("invalid_argument", e))?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(Failure::new("io", format!("read {}: {error}", path.display())));
            }
        };
        map
            .and_then(|m| {
                m.modules
                    .into_iter()
                    .find(|m| Some(&m.id) == track.as_ref())
            })
            .and_then(|m| {
                m.routing
                    .iter()
                    .find(|r| r.key == unit)
                    .or_else(|| m.routing.iter().find(|r| r.key == "default"))
                    .cloned()
            })
    };
    routing::resolve_attempt(
        server,
        store,
        unit,
        attempt,
        role,
        routing::RouteFields {
            tier: brief.tier.as_deref(),
            effort: brief.effort.as_deref(),
            risk: brief.risk.as_deref(),
        },
        fix,
        line,
        explicit,
        settings,
    )
}

pub(super) fn parse_matrix(
    raw_rows: Vec<String>,
    scope: &[String],
) -> Result<Vec<MatrixRow>, String> {
    let mut rows: Vec<MatrixRow> = Vec::new();
    for raw in raw_rows {
        let parts: Vec<_> = raw.splitn(5, '|').map(str::trim).collect();
        let target = parts.get(2).and_then(|s| s.split_once("::"));
        if parts.len() != 5
            || parts.iter().any(|s| s.is_empty())
            || target.is_none_or(|(f, c)| f.trim().is_empty() || c.trim().is_empty())
        {
            return Err(format!("has an incomplete TEST_MATRIX row: {raw}"));
        }
        let id = parts[0];
        let mut chars = id.chars();
        if !chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("has an invalid TEST_MATRIX id {id}"));
        }
        if rows.iter().any(|r| r.id == id) {
            return Err(format!("has a duplicate TEST_MATRIX id {id}"));
        }
        let kind = parts[1].parse()?;
        let (file, case) = target.unwrap();
        let (file, case) = (file.trim(), case.trim());
        if !covers(scope, file) {
            return Err(format!("has a TEST_MATRIX test outside SCOPE: {file}"));
        }
        rows.push(MatrixRow {
            id: id.into(),
            kind,
            file: file.into(),
            case: case.into(),
            assertion: parts[3].into(),
            command: parts[4].into(),
        });
    }
    Ok(rows)
}
fn check_input(store: &Path, text: &str) -> Res<()> {
    let chars = text.chars().count();
    if chars > CODEX_INPUT_LIMIT {
        return Err(Failure::new(
            INPUT_TOO_LARGE,
            format!("brief has {chars} characters (limit {CODEX_INPUT_LIMIT})"),
        ));
    }
    check_wish_goal(store, text)
}

pub(super) fn refuse_deferred_race(text: &str) -> Res<()> {
    if text
        .lines()
        .take_while(|line| field(line, "CONTEXT").is_none())
        .any(|line| field(line, "RACE").is_some() || field(line, "RACE_ARM").is_some())
    {
        return Err(Failure::new("planned_feature", "RACE dispatch is planned (3.1) by race-dispatch"));
    }
    Ok(())
}

pub fn check_brief(store: &Path, module: &str, text: &str) -> Res<()> {
    check_input(store, text)?;
    refuse_deferred_race(text)?;
    if let Ok(brief) = parse_brief(text) {
        if super::unit_kind(&brief) == Some("prototype") {
            if brief.decision.is_none() {
                return Err(Failure::new("prototype_decision_required", "prototype briefs require DECISION"));
            }
            let root = crate::base::arena::scratch_root(store)?;
            crate::base::arena::require_prototype_scope(&root, &brief.scope)?;
        }
    }
    let map_path = store.join("modules.md");
    let map_text = match crate::base::read_view::read_to_string(&map_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Failure::new("io", format!("{}: {e}", map_path.display()))),
    };
    let incomplete =
        |section: &str| Failure::new("brief_incomplete", format!("module {module}: {section}"));
    let map = parse_map(&map_text).map_err(|e| incomplete(&format!("invalid module map: {e}")))?;
    let Some(entry) = map.modules.iter().find(|entry| entry.id == module) else {
        return Ok(());
    };
    if let Ok(brief) = parse_brief(text) {
        let named: std::collections::BTreeSet<_> = brief
            .contract
            .iter()
            .flat_map(|s| s.split(|c: char| !(c.is_alphanumeric() || "_/.-\\".contains(c))))
            .map(|s| s.trim_end_matches('.'))
            .filter(|s| {
                !s.is_empty()
                    && (s.contains('/') || s.contains('.') || s.contains('\\'))
                    && covers(&entry.paths, s)
                    && !covers(&brief.scope, s)
            })
            .collect();
        for path in named {
            eprintln!("warning: {module} CONTRACT names {path} outside SCOPE");
        }
    }
    if entry.serves.is_empty() && !store.join("astra/plan-final.md").is_file() {
        return Ok(());
    }
    let brief = parse_brief(text).map_err(|e| incomplete(&e))?;
    if brief.contract.is_empty() {
        return Err(incomplete("missing CONTRACT"));
    }
    let before_context = text
        .lines()
        .take_while(|line| field(line, "CONTEXT").is_none())
        .collect::<Vec<_>>();
    let serves = before_context
        .iter()
        .find_map(|line| field(line, "SERVES"))
        .unwrap_or("");
    if !serves
        .split_whitespace()
        .any(|id| entry.serves.iter().any(|item| item == id))
    {
        return Err(incomplete(
            "SERVES must name a plan item owned by the module",
        ));
    }
    if !brief.contract.iter().any(|line| {
        ["fn ", "struct ", "enum ", "type ", "schema ", "trait "]
            .iter()
            .any(|shape| line.contains(shape))
    }) {
        return Err(incomplete("CONTRACT must name a data shape"));
    }
    let contract = brief.contract.join("\n");
    if brief.risk.as_deref() == Some("state_machine")
        && (!(contract.contains("enum ") || contract.contains("STATE_TYPE "))
            || !contract.to_ascii_lowercase().contains("transition"))
    {
        return Err(incomplete(
            "state_machine CONTRACT must name its state type and transition table",
        ));
    }
    if contract
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case("invariant"))
        && !brief.test_matrix.iter().any(|r| {
            (r.kind == MatrixKind::Failure || r.id.starts_with("negative"))
                && brief
                    .test_matrix
                    .iter()
                    .any(|other| r.file != other.file || r.case != other.case)
        })
    {
        return Err(incomplete(
            "invariant requires a distinct negative control in TEST_MATRIX",
        ));
    }
    let context = brief.context.as_deref().unwrap_or("");
    if let Some(block) = super::restore::contract_block(&map_text, module) {
        let digest = crate::seams::sha256_hex(map_text.as_bytes());
        let reference = context.lines().any(|line| {
            line.contains("CONTRACT_BUDGET")
                && line.contains(&digest)
                && line.contains(map_path.to_string_lossy().as_ref())
        });
        for amendment in block.lines().filter_map(|line| field(line, "AMENDMENT")) {
            if !reference
                && !text
                    .lines()
                    .any(|line| field(line.trim(), "AMENDMENT") == Some(amendment))
            {
                return Err(incomplete(&format!("missing AMENDMENT {amendment}")));
            }
        }
    }
    for (key, items) in [
        ("PATHS", &entry.paths),
        ("FILE_MAP", &entry.paths),
        ("INTERFACES", &entry.depends),
    ] {
        if items.is_empty() {
            continue;
        }
        let values = context
            .lines()
            .find_map(|line| field(line.trim(), key))
            .unwrap_or("");
        if let Some(missing) = items
            .iter()
            .find(|item| !values.split_whitespace().any(|word| word == *item))
        {
            return Err(incomplete(&format!("{key} is missing {missing}")));
        }
    }
    if !context
        .lines()
        .any(|line| field(line.trim(), "GRAPH_PACKET").is_some_and(|value| !value.is_empty()))
    {
        return Err(incomplete("missing GRAPH_PACKET"));
    }
    let commands =
        portable_steps(&brief.verify).map_err(|e| incomplete(&format!("VERIFY: {}", e.message)))?;
    if !brief.test_matrix.iter().any(|row| {
        let expected = portable_steps(&row.command).ok();
        expected.is_some_and(|expected| expected.len() == 1 && commands.contains(&expected[0]))
            && commands.iter().any(|step| runs_test(step, &row.file))
    }) {
        return Err(incomplete(
            "VERIFY must run a TEST_MATRIX test file in SCOPE",
        ));
    }
    if before_context
        .iter()
        .any(|line| field(line, "PLAYBOOK") == Some("bug_fix"))
        && !brief.test_matrix.iter().any(|row| row.kind == MatrixKind::Repro)
    {
        return Err(incomplete("bug_fix requires a repro TEST_MATRIX row"));
    }
    Ok(())
}

pub(super) fn plan_restated_goal(store: &Path) -> Res<Option<String>> {
    let path = store.join("astra/plan.json");
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Failure::new("io", format!("{}: {e}", path.display()))),
    };
    let plan: Value = serde_json::from_str(&text)
        .map_err(|e| Failure::new("invalid_plan", format!("{}: {e}", path.display())))?;
    let Some(value) = plan.get("restated_goal") else {
        return Ok(None);
    };
    value
        .as_str()
        .map(str::trim)
        .filter(|goal| !goal.is_empty() && !goal.chars().any(char::is_control))
        .map(|goal| Some(goal.to_owned()))
        .ok_or_else(|| {
            Failure::new(
                "invalid_plan",
                "astra/plan.json restated_goal must contain the wish restatement on one line",
            )
        })
}

fn check_wish_goal(store: &Path, brief: &str) -> Res<()> {
    let Some(goal) = plan_restated_goal(store)? else {
        return Ok(());
    };
    let mut restatement = None;
    for line in brief.lines().take_while(|line| field(line, "CONTEXT").is_none()) {
        if field(line, "GOAL").is_some() {
            if restatement == Some(goal.as_str()) {
                return Ok(());
            }
            break;
        }
        restatement = field(line, "RESTATED_GOAL");
    }
    Err(Failure::new(
        "brief_incomplete",
        "RESTATED_GOAL immediately before GOAL must match astra/plan.json restated_goal",
    ))
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(key)?;
    if let Some(rest) = rest.strip_prefix(':') {
        Some(rest.trim())
    } else if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

fn runs_test(step: &[String], file: &str) -> bool {
    let file = Path::new(file);
    let program = Path::new(&step[0]).file_stem().and_then(|p| p.to_str());
    if program == Some("cargo") {
        return step.get(1).is_some_and(|s| s == "test")
            && step.windows(2).any(|pair| {
                pair[0] == "--test"
                    && file
                        .file_stem()
                        .is_some_and(|name| name == pair[1].as_str())
            });
    }
    if step
        .iter()
        .any(|arg| ["-c", "-e", "--eval", "--command"].contains(&arg.as_str()))
    {
        return false;
    }
    step.iter()
        .skip(1)
        .any(|argument| Path::new(argument) == file)
}

pub(super) fn portable_steps(command: &str) -> Res<Vec<Vec<String>>> {
    let invalid = |message| {
        Failure::new("accept_shell", format!("{message}. Use the wish environment and a plain executable"))
    };
    let parsed = super::validation::parse_portable(command).map_err(|e| invalid(e.message))?;
    if parsed.steps.iter().any(|step| {
        let program = Path::new(&step[0]).file_stem().and_then(|stem| stem.to_str());
        program.is_some_and(|name| ["set", "export", "cd"].iter().any(|s| name.eq_ignore_ascii_case(s)))
    }) {
        return Err(invalid("shell built-in is not portable".into()));
    }
    Ok(parsed.steps)
}
type CandidateLint = fn(&Path, &str, &str, Option<&Value>, Option<&BTreeSet<String>>) -> Res<Vec<Value>>;
type CommentReview = fn(&Path, &str, &Path, &str, &str, &mut Vec<Value>) -> Res<()>;
static CANDIDATE_LINT: std::sync::OnceLock<CandidateLint> = std::sync::OnceLock::new();
static COMMENT_REVIEW: std::sync::OnceLock<CommentReview> = std::sync::OnceLock::new();

pub(crate) fn install_candidate_lint(lint: CandidateLint) {
    CANDIDATE_LINT.set(lint).expect("candidate lint already installed");
}

pub(crate) fn install_comment_review(review: CommentReview) {
    COMMENT_REVIEW.set(review).expect("comment review already installed");
}

/// The installed code lint (the rules of `axiom lint --code`); None before application composition.
pub(super) fn code_lint() -> Option<CandidateLint> {
    CANDIDATE_LINT.get().copied()
}

pub fn pre_review_lint(store: &Path, unit: &str, repo: &Path) -> Res<Vec<Value>> {
    pre_review_lint_candidate(store, unit, repo, |repo, base, head, layers, paths| {
        let lint = CANDIDATE_LINT.get().ok_or_else(|| {
            Failure::new("seam_not_installed", "install candidate lint during application composition")
        })?;
        lint(repo, base, head, layers, paths)
    })
}

pub fn pre_review_lint_with(
    store: &Path,
    unit: &str,
    repo: &Path,
    lint: impl FnOnce(&Path, &str, &str, Option<&Value>) -> Res<Vec<Value>>,
) -> Res<Vec<Value>> {
    pre_review_lint_candidate(store, unit, repo, |repo, base, head, layers, _| {
        lint(repo, base, head, layers)
    })
}

fn pre_review_lint_candidate(
    store: &Path,
    unit: &str,
    repo: &Path,
    lint: impl FnOnce(&Path, &str, &str, Option<&Value>, Option<&BTreeSet<String>>) -> Res<Vec<Value>>,
) -> Res<Vec<Value>> {
    crate::base::require_slug("unit id", unit)?;
    let worker = super::lifecycle::active_worker_base(store, unit)?;
    let (changed, verified) = if let Some((_, base)) = &worker {
        let brief = super::unit_brief(store, unit)?;
        let head = super::snapshot(repo, &brief.scope);
        let base = lint_tree(unit, base)?;
        let head = lint_tree(unit, &head)?;
        (Vec::new(), Some((base, head)))
    } else {
        let changed_path = store.join("reports").join(format!("{unit}.changed.json"));
        let changed = match crate::storage::archive::read_to_string(&changed_path) {
            Ok(text) => serde_json::from_str::<Vec<String>>(&text).map_err(|e| {
                Failure::new("invalid_evidence", format!("{}: {e}", changed_path.display()))
            })?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(Failure::new("io", format!("{}: {e}", changed_path.display()))),
        };
        (changed, super::premise::capture_candidate(store, unit, repo)?)
    };
    let mut paths: std::collections::BTreeSet<_> =
        changed.iter().map(|path| normalized_path(path)).collect();
    if let Some((base, head)) = &verified {
        let names = super::report::git(
            repo,
            &["diff", "--no-ext-diff", "--no-renames", "--name-only", "-z", base, head],
        )?;
        let names = std::str::from_utf8(&names)
            .map_err(|e| Failure::new("invalid_evidence", format!("changed paths: {e}")))?;
        paths.extend(names.split_terminator('\0').map(normalized_path));
    }
    let map_path = store.join("modules.md");
    if paths.is_empty()
        && !map_path.try_exists().map_err(|e| Failure::new("io", e.to_string()))?
    {
        return Ok(Vec::new());
    }
    let track = super::read_units(store)?
        .into_iter()
        .find(|row| row.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?
        .track;
    let module = match crate::base::read_view::read_to_string(map_path) {
        Ok(text) => parse_map(&text)
            .map_err(|e| Failure::new("invalid_argument", e))?
            .modules
            .into_iter()
            .find(|entry| entry.id == track),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let mut findings = Vec::new();
    if let Some(module) = &module {
        architecture_lint(repo, &module.accept_command, &mut findings)?;
    }
    if paths.is_empty() {
        return Ok(findings);
    }
    let brief = super::unit_brief(store, unit)?;
    let mut base_tree = verified.as_ref().map(|(base, _)| base.clone());
    for path in paths.iter().filter(|_| worker.is_none()) {
        let outside_scope = !covers(&brief.scope, &path);
        let outside_paths = module
            .as_ref()
            .is_some_and(|entry| !covers(&entry.paths, &path));
        let invalid_path = path.is_empty()
            || path.starts_with('/')
            || path.contains(':')
            || path.split('/').any(|part| matches!(part, "." | ".." | ""));
        let message = if invalid_path {
            "path is not a project-relative file"
        } else if outside_scope && outside_paths {
            "path is outside unit SCOPE and module PATHS"
        } else if outside_scope {
            "path is outside unit SCOPE"
        } else if outside_paths {
            "path is outside module PATHS"
        } else if Path::new(&path)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && !brief
                .scope
                .iter()
                .any(|entry| &normalized_path(entry) == path)
            && match &verified {
                Some((_, head)) => path_in_tree(repo, head, path)?,
                None => repo.join(path).is_file(),
            }
        {
            if base_tree.is_none() {
                let tree = super::evidence(store, unit)?
                    .into_iter()
                    .rev()
                    .find(|row| row.kind == "run")
                    .and_then(|row| row.commit.strip_prefix("tree:").map(str::to_owned))
                    .filter(|tree| {
                        matches!(tree.len(), 40 | 64) && tree.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    .ok_or_else(|| {
                        Failure::new(
                            "missing_lint_base",
                            format!("unit {unit} needs its recorded base tree to classify {path}"),
                        )
                    })?;
                base_tree = Some(tree);
            }
            if path_in_tree(repo, base_tree.as_deref().unwrap(), path)? {
                continue;
            }
            "new Markdown file must be named explicitly in unit SCOPE"
        } else {
            continue;
        };
        findings.push(serde_json::json!({"kind": "scope", "path": path, "message": message}));
    }
    let lint_trees = if verified.is_some() {
        verified
    } else if paths.iter().any(|p| {
        covers(&brief.scope, p) && super::parse::repo_path_exists(repo, p) && repo.join(p).is_file()
    }) {
        let tree = super::evidence(store, unit)?
            .into_iter()
            .rev()
            .find(|r| r.kind == "run")
            .ok_or_else(|| {
                Failure::new("missing_lint_base", format!("no run tree for unit {unit}"))
            })?;
        let base = lint_tree(unit, &tree.commit)?;
        let head = lint_tree(unit, &super::snapshot(repo, &brief.scope))?;
        Some((base, head))
    } else {
        None
    };
    if let Some((base, head)) = lint_trees {
        super::findings::lint_suppressions(repo, &base, &head, &paths, &mut findings)?;
        let record = match std::fs::read(repo.join("docs/investigation/council/record.json")) {
            Ok(bytes) => Some(
                serde_json::from_slice::<Value>(&bytes)
                    .map_err(|e| Failure::new("invalid_council_record", e.to_string()))?,
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(Failure::new("io", e.to_string())),
        };
        let mut candidate_findings = lint(
            repo,
            &base,
            &head,
            record.as_ref().and_then(|r| r.pointer("/structure/layers")),
            worker.is_some().then_some(&paths),
        )?;
        if candidate_findings.iter().any(|row| row["lane"] == "comment-sicko") {
            let review = COMMENT_REVIEW.get().ok_or_else(|| {
                Failure::new("seam_not_installed", "install CommentSicko during application composition")
            })?;
            review(store, unit, repo, &base, &head, &mut candidate_findings)?;
        }
        if let Some((attempt, _)) = &worker {
            if let Some(row) = candidate_findings.iter().find(|row| {
                row["rule_id"].is_string() && row["location"].is_string()
            }) {
                super::events::append_event(store, "candidate_slop", None, Some(unit), serde_json::json!({
                    "attempt": attempt,
                    "detail": {
                        "check_id": format!("{attempt}:{head}"),
                        "slop": {"rule_id": row["rule_id"], "location": row["location"]}
                    },
                }))?;
            }
        }
        findings.extend(candidate_findings);
    }
    Ok(findings)
}

fn lint_tree(unit: &str, snapshot: &str) -> Res<String> {
    snapshot.strip_prefix("tree:")
        .filter(|s| matches!(s.len(), 40 | 64) && s.bytes().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_owned)
        .ok_or_else(|| Failure::new("missing_lint_base", format!("invalid tree for unit {unit}")))
}

fn architecture_lint(repo: &Path, accept: &str, findings: &mut Vec<Value>) -> Res<()> {
    if !accept.contains("desktop_architecture") {
        return Ok(());
    }
    for step in portable_steps(accept)? {
        let sep = step.iter().position(|s| s == "--").unwrap_or(step.len());
        let (cargo, args) = step.split_at(sep);
        if !cargo.starts_with(&["cargo".into(), "test".into()])
            || !cargo
                .windows(2)
                .any(|w| w == ["--test", "desktop_architecture"])
        {
            continue;
        }
        let args = args.get(1..).unwrap_or(&[]);
        let mut filters: Vec<String> = args
            .iter()
            .filter(|s| s.starts_with("deps::") || s.starts_with("tokens::"))
            .cloned()
            .collect();
        if filters.is_empty() {
            if args.iter().any(|s| !s.starts_with('-')) {
                continue;
            }
            filters.extend(["deps::".into(), "tokens::".into()]);
        }
        let mut words = Vec::<String>::new();
        let mut i = 0;
        while i < cargo.len() {
            if cargo[i] == "--test"
                && cargo
                    .get(i + 1)
                    .is_some_and(|s| s != "desktop_architecture")
            {
                i += 2;
                continue;
            }
            words.push(cargo[i].clone());
            i += 1;
        }
        words.push("--".into());
        words.extend(filters);
        words.extend(
            args.iter()
                .filter(|s| matches!(s.as_str(), "--ignored" | "--include-ignored" | "--exact"))
                .cloned(),
        );
        if words.iter().any(|w| {
            w.is_empty()
                || !w
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-.=/:,".contains(&b))
        }) {
            return Err(Failure::new(
                "accept_shell",
                "unsupported argument in desktop_architecture ACCEPT",
            ));
        }
        let cmd = super::validation::PortableCommand {
            text: words.join(" "),
            steps: vec![words],
        };
        let run =
            super::validation::run_portable(&cmd, repo, std::time::Duration::from_secs(1800), &[])?;
        if run.exit_code == 0 && !run.timed_out {
            continue;
        }
        let before = findings.len();
        for diagnostic in run.output.lines() {
            let Some((location, rule)) = diagnostic.trim().rsplit_once(": ") else {
                continue;
            };
            let Some((path, line)) = location.rsplit_once(':') else {
                continue;
            };
            let Ok(line) = line.parse::<usize>() else {
                continue;
            };
            let remedy = match rule {
                "view widget" => "Views cannot construct kit widgets directly. Use the shared desktop component.",
                "token literal" => "Raw visual values bypass the design system. Use the matching theme token.",
                "view dependency" | "view imports view" => "Views must not couple to another view or its backend. Use the view model or a UX seam.",
                "seam dependency" => "Seams must stay independent of implementations. Use a base type or a sibling seam.",
                "foundation dependency" => "Foundation components cannot depend on feature implementations. Use a foundation primitive.",
                _ => continue,
            };
            findings.push(serde_json::json!({"kind":"architecture_rule", "cause":"engine", "rule":rule, "path":path, "line":line, "message":format!("{path}:{line}: {rule}. {remedy}")}));
        }
        if findings.len() == before || run.timed_out {
            return Err(Failure::new(
                "architecture_check_failed",
                format!("{}: {}", cmd.text, run.output),
            ));
        }
    }
    Ok(())
}

fn path_in_tree(repo: &Path, tree: &str, path: &str) -> Res<bool> {
    let entry = super::report::git(
        repo,
        &["--literal-pathspecs", "ls-tree", "-z", tree, "--", path],
    )?;
    Ok(!entry.is_empty())
}

fn normalized_path(path: &str) -> String {
    let path = path.replace('\\', "/");
    path.trim_start_matches("./").to_owned()
}

pub fn fix_route(store: &Path, unit: &UnitId, fix_round: u32, findings: &[Value]) -> Res<FixRoute> {
    super::premise::route(store, unit.as_str(), fix_round, findings)
}

pub fn matrix_rows(brief: &Brief) -> Vec<TestRow> {
    brief
        .test_matrix
        .iter()
        .map(|row| TestRow {
            id: row.id.clone(),
            kind: match row.kind {
                MatrixKind::New | MatrixKind::Behaviour | MatrixKind::Edge | MatrixKind::Failure => RowKind::New,
                MatrixKind::Existing => RowKind::Existing,
                MatrixKind::Check => RowKind::Check,
                MatrixKind::Pin => RowKind::Pin,
                MatrixKind::Repro => RowKind::Repro,
                MatrixKind::Command => RowKind::Command,
            },
            class: row.kind.as_str().into(),
            file: row.file.clone(),
            case: row.case.clone(),
            assertion: row.assertion.clone(),
            command: row.command.clone(),
        })
        .collect()
}

pub fn scratch_dir(store: &Path, unit: &UnitId) -> Res<PathBuf> {
    Ok(store.join("scratch").join(unit.as_str()))
}
