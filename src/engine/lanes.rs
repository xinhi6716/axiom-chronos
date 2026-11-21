use super::{
    budgets::{self, Role},
    calls::EngineCall,
    policy,
};
use crate::{
    base::{self, events, proc, Failure, Family, Res},
    codex::{AppServer, RunRequest},
    orch, sandbox,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Lane {
    Adversary,
    CommentSicko,
    Why,
    Judge,
    TrailAudit,
    BlastRadius,
}

impl Lane {
    pub(crate) fn role(self) -> &'static str {
        match self {
            Self::Adversary => "adversary",
            Self::CommentSicko => "comment-sicko",
            Self::Why => "why",
            Self::Judge => "judge",
            Self::TrailAudit => "trail-audit",
            Self::BlastRadius => "blast-radius",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    Direct,
    Inferred,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaneFinding {
    pub lane: Lane,
    pub severity: String,
    pub location: Option<String>,
    pub command: Option<String>,
    pub output: Option<String>,
    pub expected: Option<String>,
    pub confidence: Confidence,
    pub text: String,
}

pub struct ReviewPacket<'a> {
    pub intent: &'a str,
    pub contract: &'a [String],
    pub scope: &'a [String],
    pub base_tree: &'a str,
    pub verified_tree: &'a str,
}

pub struct ReviewInput<'a> {
    pub home: &'a Path,
    pub store: &'a Path,
    pub repo: &'a Path,
    pub unit: &'a str,
    pub author: Family,
    pub core_model: &'a str,
    pub models: &'a policy::Models,
    pub packet: ReviewPacket<'a>,
}

pub fn run(input: &ReviewInput<'_>, lanes: &[Lane]) -> Res<Vec<LaneFinding>> {
    base::require_slug("unit", input.unit)?;
    let mut requested = lanes.to_vec();
    if !requested.contains(&Lane::CommentSicko) && !input.packet.verified_tree.is_empty() {
        match adds_comments(input.repo, &input.packet) {
            Ok(true) => requested.push(Lane::CommentSicko),
            Ok(false) => {}
            Err(error) => return unavailable_lanes(input.store, input.unit, &requested, error),
        }
    }
    run_with_probe(input, &requested, sandbox::available)
}

#[doc(hidden)]
pub fn run_with_probe(
    input: &ReviewInput<'_>,
    lanes: &[Lane],
    probe: impl FnOnce() -> Result<String, String>,
) -> Res<Vec<LaneFinding>> {
    if lanes.is_empty() {
        return Ok(vec![]);
    }
    let ReviewInput { home, store, repo, unit, author, core_model, models, packet } = input;
    base::require_slug("unit", unit)?;
    let intent = packet.intent.trim();
    if intent.is_empty() {
        return unavailable_lanes(store, unit, lanes, Failure::new("missing_intent", "intent missing"));
    }
    if let Err(reason) = probe() {
        return unavailable_lanes(store, unit, lanes, Failure::new("sandbox_unavailable", reason));
    }
    if *author == Family::Unknown && lanes.iter().any(|lane| *lane != Lane::Adversary) {
        return unavailable_lanes(store, unit, lanes, Failure::new("unknown_family", "review author family is unknown"));
    }
    let tree = packet.verified_tree;
    let prepare = || {
        let verified = orch::evidence(store, unit)?.into_iter().rev().find(|row| row.kind == "verify");
        if !tree.starts_with("tree:") || !verified.is_some_and(|row| row.exit_code == 0 && row.commit == tree)
            || orch::snapshot(repo, packet.scope) != tree
        {
            return Err(Failure::new("no_review_tree", "review lanes require the current verified worktree"));
        }
        models.validate()?;
        let mut scope = proc::ReadScope::new(home, repo);
        scope.tree = orch::report::verified_files(repo, tree)?;
        Ok(scope)
    };
    let scope = match prepare() {
        Ok(scope) => scope,
        Err(error) => return unavailable_lanes(store, unit, lanes, error),
    };
    let plan = json!({
        "intent": intent,
        "unit": unit,
        "contract": packet.contract,
        "scope": packet.scope,
        "tree": tree,
        "paths": scope.tree.keys().collect::<Vec<_>>(),
    });
    let mut findings = Vec::new();
    let mut signatures = BTreeMap::<String, usize>::new();
    let mut first_error = None;
    for (index, &lane) in lanes.iter().enumerate() {
        let mut plan = plan.clone();
        let mut scope = scope.clone();
        let dependents = if lane == Lane::BlastRadius {
            let dependents = resolve_tree(repo, packet.base_tree).and_then(|before| {
                let after = resolve_tree(repo, tree)?;
                orch::validation::blast::out_of_scope_dependents(repo, &before, &after, packet.scope)
            });
            let dependents = match dependents {
                Ok(dependents) => dependents,
                Err(error) => return unavailable_lanes(store, unit, &lanes[index..], error),
            };
            scope.files.extend(dependents.iter().map(|(path, _)| repo.join(path)));
            plan["out_of_scope_dependents"] = json!(dependents);
            dependents
        } else {
            Vec::new()
        };
        let seats = if lane == Lane::Adversary { &models.adversaries } else { &models.cross_judge_pool };
        let mut families = BTreeSet::new();
        let mut ran = false;
        for seat in seats {
            let alias = policy::model_switch(seat).is_none();
            if alias && matches!(lane, Lane::Judge | Lane::TrailAudit) {
                continue;
            }
            let model = if alias { *core_model } else { seat.as_str() };
            let effort = if alias { &models.core.effort } else { &models.reviewer.effort };
            let family = base::family_of(model);
            if family == Family::Unknown
                || (lane != Lane::Adversary && family == *author)
                || (!alias && families.contains(&format!("{family:?}")))
            {
                continue;
            }
            if !alias {
                families.insert(format!("{family:?}"));
            }
            let mut result = run_seat(store, &scope, lane, model, effort, &plan, packet.scope);
            if lane == Lane::CommentSicko {
                if let Err(error) = &result {
                    if matches!(error.kind.as_str(), "invalid_comment" | "invalid_response") {
                        let mut retry = plan.clone();
                        retry["rejected_report"] = json!(error.message);
                        lane_event(store, unit, lane, "retry", json!({"model":model,"reason":error.message}))?;
                        result = run_seat(store, &scope, lane, model, effort, &retry, packet.scope);
                    }
                }
            }
            let (reply, fingerprint) = match result {
                Ok(reply) => reply,
                Err(err) => {
                    lane_event(store, unit, lane, seat_error_status(&err), json!({"model":model,"error_kind":err.kind,"reason":err.message}))?;
                    if err.kind != "not_installed" {
                        first_error.get_or_insert(err);
                    }
                    continue;
                }
            };
            ran = true;
            let mut kept = Vec::new();
            let mut dropped = Vec::new();
            let mut covered = BTreeSet::new();
            let mut cleared = false;
            let checked = (|| -> Res<()> {
                for f in reply {
                    if lane == Lane::BlastRadius && f.severity == "cleared" {
                        if safety_proof(repo, &f)? {
                            cleared = true;
                            if let Some((path, _)) = f.location.as_deref().and_then(|location| location.rsplit_once(':')) {
                                covered.insert(path.replace('\\', "/"));
                            }
                            kept.push(json!({"safety_fact":f}));
                        } else {
                            dropped.push(json!({"finding":f,"reason":"not_reproduced"}));
                        }
                        continue;
                    }
                    if lane == Lane::Adversary || lane == Lane::BlastRadius {
                        let Some(signature) = proof(repo, &f)? else {
                            let reason = if f.command.is_none() { "no_command" } else { "not_reproduced" };
                            dropped.push(json!({"finding":f,"reason":reason}));
                            continue;
                        };
                        let next = findings.len();
                        if let Some((path, _)) = f.location.as_deref().and_then(|location| location.rsplit_once(':')) {
                            covered.insert(path.replace('\\', "/"));
                        }
                        let index = *signatures.entry(signature.clone()).or_insert(next);
                        kept.push(json!({"signature":signature,"finding":f}));
                        if index == next {
                            findings.push(f);
                        }
                    } else {
                        kept.push(json!({"finding":f}));
                        findings.push(f);
                    }
                }
                if lane == Lane::BlastRadius && (!cleared || dependents.iter().any(|(path, _)| !covered.contains(path))) {
                    let reason = "blast radius requires a successful safety check and evidence for each dependent";
                    return Err(Failure::new("blast_radius_unproven", reason));
                }
                Ok(())
            })();
            if let Err(error) = checked {
                lane_event(store, unit, lane, "failed", json!({
                    "model":model,"error_kind":error.kind,"reason":error.message,
                    "pack":plan,"kept":kept,"dropped":dropped,
                }))?;
                return unavailable_lanes(store, unit, &lanes[index + 1..], error);
            }
            lane_event(store, unit, lane, "completed", json!({
                "model":model,"alias":alias.then_some(seat),"effort":effort,"pack":plan,"kept":kept,"dropped":dropped,
                "tree_before":fingerprint,"tree_after":fingerprint,
            }))?;
            if lane != Lane::Adversary {
                break;
            }
        }
        if !ran {
            let reason = "no eligible reviewer completed the lane";
            lane_event(store, unit, lane, "not_run", json!({"reason":reason}))?;
            first_error.get_or_insert_with(|| Failure::new("review_lane_unavailable", reason));
        }
    }
    first_error.map_or(Ok(findings), Err)
}

fn unavailable_lanes<T>(store: &Path, unit: &str, lanes: &[Lane], err: Failure) -> Res<T> {
    for &lane in lanes {
        lane_event(store, unit, lane, "not_run", json!({"reason":err.message,"error_kind":err.kind}))?;
    }
    Err(err)
}

pub(super) fn seat_error_status(error: &Failure) -> &'static str {
    match error.kind.as_str() {
        "sandbox_unavailable" | "not_installed" | "no_confined_launcher" => "not_run",
        _ => "failed",
    }
}

fn lane_event(store: &Path, unit: &str, lane: Lane, status: &str, mut data: Value) -> Res<()> {
    data["lane"] = json!(lane);
    data["status"] = json!(status);
    events::append_event(store, "review_lane", None, Some(unit), data)?;
    Ok(())
}

fn io_failure(err: io::Error) -> Failure {
    Failure::new("io", err.to_string())
}

fn invalid(err: impl ToString) -> Failure {
    Failure::new("invalid_response", err.to_string())
}

fn git(repo: &Path, args: &[&str]) -> Res<Vec<u8>> {
    command_output(proc::checked_cmd("git")?
        .current_dir(repo)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args), "git")
}

pub(crate) fn command_output(command: &mut Command, kind: &str) -> Res<Vec<u8>> {
    let private = ProofHome::create()?;
    let out = private.0.join("stdout");
    let err = private.0.join("stderr");
    command.stdin(Stdio::null())
        .stdout(fs::File::create(&out).map_err(io_failure)?)
        .stderr(fs::File::create(&err).map_err(io_failure)?);
    let child = proc::spawn_group(command).map_err(io_failure);
    command.stdout(Stdio::null()).stderr(Stdio::null());
    let mut child = child?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return fs::read(out).map_err(io_failure),
            Ok(Some(_)) => return Err(Failure::new(kind, String::from_utf8_lossy(&fs::read(err).map_err(io_failure)?))),
            Ok(None) if start.elapsed() < PROOF_DEADLINE => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                proc::kill_tree(&mut child);
                return Err(Failure::new(&format!("{kind}_timeout"), format!("{kind} exceeded its deadline")));
            }
            Err(error) => {
                proc::kill_tree(&mut child);
                return Err(io_failure(error));
            }
        }
    }
}

fn resolve_tree(repo: &Path, tree: &str) -> Res<String> {
    let tree = tree.strip_prefix("tree:").unwrap_or(tree);
    let bytes = git(repo, &["rev-parse", "--verify", "--end-of-options", &format!("{tree}^{{tree}}")])?;
    Ok(String::from_utf8(bytes).map_err(invalid)?.trim().to_owned())
}

fn adds_comments(repo: &Path, packet: &ReviewPacket<'_>) -> Res<bool> {
    let before = resolve_tree(repo, packet.base_tree)?;
    let after = resolve_tree(repo, packet.verified_tree)?;
    let mut args = vec!["--literal-pathspecs", "diff", "--no-ext-diff", "--no-textconv", "--unified=0", &before, &after, "--"];
    args.extend(packet.scope.iter().map(String::as_str));
    let diff = String::from_utf8(git(repo, &args)?).map_err(invalid)?;
    Ok(diff.lines().any(|line| line.strip_prefix('+').is_some_and(|added| added.trim_start().starts_with("//"))))
}

fn fingerprint(repo: &Path) -> Res<String> {
    let mut hash = Sha256::new();
    for args in [
        &["rev-parse", "HEAD^{tree}"][..],
        &["diff", "--binary", "--no-ext-diff", "--no-textconv", "HEAD", "--"],
        &["diff", "--cached", "--binary", "--no-ext-diff", "--no-textconv", "HEAD", "--"],
    ] {
        let data = git(repo, args)?;
        hash.update(data.len().to_le_bytes());
        hash.update(data);
    }
    let files = git(repo, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    hash.update(&files);
    for file in files.split(|byte| *byte == 0).filter(|file| !file.is_empty()) {
        let name = std::str::from_utf8(file).map_err(invalid)?;
        let path = repo.join(name);
        let meta = fs::symlink_metadata(&path).map_err(io_failure)?;
        if meta.is_symlink() {
            hash.update(fs::read_link(&path).map_err(io_failure)?.as_os_str().as_encoded_bytes());
        } else if meta.is_file() {
            let mut file = fs::File::open(path).map_err(io_failure)?;
            io::copy(&mut file, &mut hash).map_err(io_failure)?;
        } else {
            return Err(Failure::new("invalid_tree", format!("unsupported untracked path {name}")));
        }
    }
    Ok(format!("{:x}", hash.finalize()))
}

fn checked_tree<T>(repo: &Path, call: impl FnOnce() -> Res<T>) -> Res<(T, String)> {
    let before = fingerprint(repo)?;
    let result = call();
    if before != fingerprint(repo)? {
        return Err(Failure::new("review_tree_changed", "read-only lane changed the tree"));
    }
    result.map(|result| (result, before))
}

fn run_seat(store: &Path, scope: &proc::ReadScope, lane: Lane, model: &str, effort: &str, plan: &Value, paths: &[String]) -> Res<(Vec<LaneFinding>, String)> {
    let repo = &scope.cwd;
    let (schema, fields) = if lane == Lane::CommentSicko {
        (comment_schema(), "Return comments with file, line, exact snippet, verdict, directive, and encoding when required.")
    } else {
        (json!({"type":"object","required":["findings"],"properties":{"findings":{"type":"array","items":{
        "type":"object","required":["lane","severity","location","command","output","expected","confidence","text"],
        "properties":{
            "lane":{"type":"string"},"severity":{"type":"string"},"location":{"type":["string","null"]},
            "command":{"type":["string","null"]},"output":{"type":["string","null"]},"expected":{"type":["string","null"]},
            "confidence":{"enum":["direct","inferred","unknown"]},"text":{"type":"string"}
        },"additionalProperties":false
        }}},"additionalProperties":false}), "Return findings with lane, severity, location, command (JSON argv), output, expected, confidence and text.")
    };
    let instructions = super::pstack::role(lane.role())
        .or_else(|_| super::pstack::skill(lane.role()))?;
    let safety = if lane == Lane::BlastRadius {
        "\nFor a cleared dependent or safety fact, use severity 'cleared' and supply a check that exits successfully with the expected output. Cite each dependent as a risk or clearance."
    } else { "" };
    let pack = format!("{instructions}\n{plan}\n{fields}{safety}");
    let call = EngineCall { role: Role::Reviewer, case: lane.role(), pack, cwd: repo, schema, timeout_s: 900 };
    let (answer, fingerprint) = checked_tree(repo, || confined_seat(store, scope, model, effort, &call))?;
    if lane == Lane::CommentSicko {
        return Ok((comment_findings(repo, paths, &answer["comments"])?, fingerprint));
    }
    let mut findings: Vec<LaneFinding> = serde_json::from_value(answer["findings"].clone()).map_err(invalid)?;
    for f in &mut findings {
        if f.lane != lane || f.text.trim().is_empty() {
            return Err(invalid("finding does not match its lane"));
        }
        if f.confidence == Confidence::Direct && !resolving_quote(&f.text, repo) {
            return Err(invalid("direct finding requires a resolving quote"));
        }
        let safety_fact = lane == Lane::BlastRadius && f.severity == "cleared";
        if matches!(lane, Lane::Adversary | Lane::BlastRadius)
            && !safety_fact && !matches!(f.severity.as_str(), "major" | "blocker")
        {
            return Err(invalid("a reproduced issue must be major or blocker"));
        }
    }
    Ok((findings, fingerprint))
}

pub(crate) fn resolving_quote(text: &str, repo: &Path) -> bool {
    static QUOTE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let quote = QUOTE.get_or_init(|| regex::Regex::new(r#"^\s*>\s*"(.+)"\s+-\s+(.+?)\s*$"#).expect("constant quote pattern"));
    text.lines().any(|line| quote.is_match(line))
        && base::quote::check_quotes(text, repo, "finding").is_empty()
}

pub(crate) fn confined_seat(store: &Path, scope: &proc::ReadScope, model: &str, effort: &str, call: &EngineCall<'_>) -> Res<Value> {
    let family = base::family_of(model);
    if !matches!(family, Family::OpenAi | Family::Anthropic) {
        return Err(Failure::new("no_confined_launcher", format!("no confined launcher for {model}")));
    }
    let private = ProofHome::create()?;
    let mut packet = scope.clone();
    packet.home = private.0.clone();
    if family == Family::Anthropic {
        return super::finding_verification::claude_seat(store, &packet, model, effort, call);
    }
    let argv = base::resolve_command("AXIOM_CODEX_CMD", "codex")?;
    let server = AppServer::in_home(argv, scope.home.clone()).confined(Box::new(move |argv, args| {
        sandbox::provider::launch(
            sandbox::provider::Provider::Codex, argv, args, &packet,
            sandbox::Confinement::Required, None,
        )
            .map(sandbox::provider::Child::app)
    }));
    let choices = server.list_models()?;
    if !choices.iter().any(|choice| choice == model) {
        return Err(Failure::new("not_installed", format!("{model} unavailable; available: {}", choices.join(", "))));
    }
    let report = server.run(&RunRequest {
        model: model.into(),
        effort: Some(effort.into()),
        sandbox: "read-only".into(),
        developer_instructions: None,
        lean: true,
        web_search: false,
        output_schema: Some(call.schema.clone()),
        brief: call.pack.clone(),
        cwd: call.cwd.to_string_lossy().into_owned(),
        timeout_s: call.timeout_s,
        keep_plugins: vec![],
    })?;
    let usage = &report["usage"];
    let input = usage["inputTokens"].as_u64();
    let cached = usage["cachedInputTokens"].as_u64();
    let output = usage["outputTokens"].as_u64();
    let uncached = input.zip(cached).and_then(|(input, cached)| input.checked_sub(cached));
    let usd = input.zip(cached).zip(output).filter(|_| uncached.is_some())
        .and_then(|((input, cached), output)| base::price::council_usd(model, input, cached, output));
    budgets::record_receipt(store, call.role, &json!({
        "model":model, "usd":usd, "input_tokens":input, "cached_input_tokens":cached,
        "uncached_input_tokens":uncached, "output_tokens":output,
        "unpriced_tokens":if usd.is_none() { input.zip(output).and_then(|(i,o)| i.checked_add(o)) } else { Some(0) },
    }), call.case)?;
    if report["status"] != "completed" {
        let kind = report["error"]["kind"].as_str().unwrap_or("lane_call_failed");
        let kind = if kind == "invalid_structured_output" { "invalid_response" } else { kind };
        return Err(Failure::new(kind, report["error"].to_string()));
    }
    Ok(report["structured_output"].clone())
}

pub fn rerun_proof(store: &Path, repo: &Path, f: &LaneFinding) -> Res<bool> {
    rerun_proof_with_timeout(store, repo, f, PROOF_DEADLINE)
}

#[doc(hidden)]
pub fn rerun_proof_with_timeout(_store: &Path, repo: &Path, f: &LaneFinding, timeout: Duration) -> Res<bool> {
    proof_with_timeout(repo, f, timeout).map(|signature| signature.is_some())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommentRow {
    file: String,
    line: usize,
    snippet: String,
    verdict: CommentVerdict,
    directive: String,
    encoding: Option<Encoding>,
}

#[derive(Deserialize)]
enum CommentVerdict {
    #[serde(rename = "MUST KILL")]
    Kill,
    #[serde(rename = "KEEP (VERIFIED)")]
    Keep,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Encoding {
    kind: EncodingKind,
    target: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum EncodingKind { Type, RuntimeCheck, Test, Lint }

fn comment_schema() -> Value {
    json!({"type":"object","required":["comments"],"additionalProperties":false,"properties":{
        "comments":{"type":"array","items":{
            "type":"object","additionalProperties":false,"required":["file","line","snippet","verdict","directive"],
            "properties":{
                "file":{"type":"string"},"line":{"type":"integer"},"snippet":{"type":"string"},
                "verdict":{"enum":["MUST KILL","KEEP (VERIFIED)"]},"directive":{"type":"string"},
                "encoding":{"type":["object","null"],"required":["kind","target"],"additionalProperties":false,
                    "properties":{"kind":{"enum":["type","runtime_check","test","lint"]},"target":{"type":"string"}}}
            }
        }}
    }})
}

fn comment_findings(repo: &Path, scope: &[String], rows: &Value) -> Res<Vec<LaneFinding>> {
    let rows: Vec<CommentRow> = serde_json::from_value(rows.clone()).map_err(invalid)?;
    let mut findings = Vec::new();
    for row in rows {
        let location = format!("{}:{}", row.file, row.line);
        if row.directive.trim().is_empty() {
            return Err(Failure::new("invalid_comment", "comment row requires a directive"));
        }
        let deletable = validate_comment_finding(repo, scope, &location, &row.snippet)?;
        let constraint = constraint_comment(&row.snippet);
        if constraint && !row.encoding.as_ref().is_some_and(|encoding| in_scope(Path::new(&encoding.target), scope)) {
            return Err(Failure::new("invalid_comment", "constraint comment requires an in-scope encoding"));
        }
        if !constraint && (!deletable || matches!(row.verdict, CommentVerdict::Keep) && resolving_quote(&row.directive, repo)) {
            continue;
        }
        findings.push(LaneFinding {
            lane: Lane::CommentSicko,
            severity: if constraint { "held_comment" } else { "minor" }.into(),
            location: Some(location),
            command: None,
            output: Some(row.snippet),
            expected: row.encoding.map(|encoding| json!(encoding).to_string()),
            confidence: Confidence::Inferred,
            text: row.directive,
        });
    }
    Ok(findings)
}

fn in_scope(path: &Path, scope: &[String]) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| matches!(part, std::path::Component::Normal(_)))
        && scope.iter().any(|prefix| path.starts_with(Path::new(prefix)))
}

fn constraint_comment(snippet: &str) -> bool {
    let lower = snippet.to_ascii_lowercase();
    ["do not remove", "do not change wording", "too risky", "fine for now"]
        .iter().any(|phrase| lower.contains(phrase))
        || (lower.contains("talk to ") && lower.contains(" before changing"))
}

#[doc(hidden)]
pub fn validate_comment_finding(repo: &Path, scope: &[String], location: &str, snippet: &str) -> Res<bool> {
    let reject = |message| Failure::new("invalid_comment", message);
    let (name, row) = location.rsplit_once(':').ok_or_else(|| reject("expected file and line"))?;
    let path = Path::new(name);
    if !in_scope(path, scope) {
        return Err(reject("comment is outside the unit scope"));
    }
    let root = repo.canonicalize().map_err(io_failure)?;
    let file = root.join(path).canonicalize().map_err(io_failure)?;
    if !file.starts_with(root) || path.extension().is_none_or(|ext| ext != "rs") {
        return Err(reject("comment must resolve to a Rust file within the worktree"));
    }
    let original = fs::read_to_string(file).map_err(io_failure)?;
    let index = row.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).ok_or_else(|| reject("invalid comment line"))?;
    let mut lines: Vec<_> = original.split_inclusive('\n').collect();
    let line = lines.get(index).map(|line| line.trim_end_matches(['\r', '\n']))
        .filter(|line| *line == snippet).ok_or_else(|| reject("comment snippet does not match the reviewed line"))?;
    let trimmed = line.trim_start();
    if !trimmed.starts_with("//") {
        return Err(reject("deletion must name a full comment line"));
    }
    let lower = trimmed.to_ascii_lowercase();
    let exception = trimmed.starts_with("///") || trimmed.starts_with("//!")
        || ["copyright", "spdx-", "license", "rustfmt", "prettier-ignore", "http://", "https://", "rfc", "safety:"]
            .iter().any(|text| lower.contains(text))
        || constraint_comment(line);
    if trimmed.starts_with("///") || trimmed.starts_with("//!") {
        return Ok(false);
    }
    lines.remove(index);
    let tokens = |source: &str| source.parse::<proc_macro2::TokenStream>()
        .map(|tokens| tokens.to_string()).map_err(|_| reject("unable to validate proposed deletion"));
    if tokens(&original)? != tokens(&lines.concat())? {
        return Err(reject("proposed deletion changes code tokens"));
    }
    Ok(!exception)
}

const PROOF_DEADLINE: Duration = Duration::from_secs(120);

fn proof(repo: &Path, f: &LaneFinding) -> Res<Option<String>> {
    proof_with_timeout(repo, f, PROOF_DEADLINE)
}

fn proof_with_timeout(repo: &Path, f: &LaneFinding, timeout: Duration) -> Res<Option<String>> {
    let (Some(command), Some(observed), Some(expected)) = (&f.command, &f.output, &f.expected) else {
        return Ok(None);
    };
    if observed.trim().is_empty() || expected.trim().is_empty() || observed.trim() == expected.trim() {
        return Ok(None);
    }
    let Some((code, output)) = execute_proof(repo, command, timeout)? else { return Ok(None); };
    if code == 0 || !normalize_failure(&output).contains(&normalize_failure(observed)) {
        return Ok(None);
    }
    let first = observed.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or(observed);
    let signature = normalize_failure(first);
    let reported_location = failure_location(first);
    let Some(line) = output.lines().find(|line| {
        normalize_failure(line).contains(&signature)
            && reported_location.is_none_or(|location| failure_location(line) == Some(location))
    }) else { return Ok(None); };
    let location = failure_location(line);
    Ok(Some(match location {
        Some(location) => format!("{location}|{signature}"),
        None => signature,
    }))
}

fn failure_location(line: &str) -> Option<&str> {
    static LOCATION: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    LOCATION.get_or_init(|| regex::Regex::new(r"[\w./\\-]+\.[\w]+:\d+").expect("file and line pattern"))
        .find(line).map(|matched| matched.as_str())
}

fn normalize_failure(text: &str) -> String {
    static VOLATILE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let pattern = VOLATILE.get_or_init(|| regex::Regex::new(
        r#"(?i)(?:[a-z]:)?(?:[/\\][^ \t\r\n"'/:\\]+)*[/\\](?:tmp|temp)[/\\][^\s"']+|\b0x[0-9a-f]+\b|\b[0-9a-f]{12,64}\b|\b[0-9]+\b"#,
    ).expect("volatile failure evidence pattern"));
    base::quote::normalize(&pattern.replace_all(text, "<value>"))
}

fn safety_proof(repo: &Path, finding: &LaneFinding) -> Res<bool> {
    let (Some(command), Some(expected)) = (&finding.command, &finding.expected) else { return Ok(false); };
    let expected = base::quote::normalize(expected);
    if expected.is_empty() {
        return Ok(false);
    }
    Ok(execute_proof(repo, command, PROOF_DEADLINE)?.is_some_and(|(code, output)| {
        code == 0 && base::quote::normalize(&output).contains(&expected)
    }))
}

fn execute_proof(repo: &Path, command: &str, timeout: Duration) -> Res<Option<(i32, String)>> {
    let args: Vec<String> = serde_json::from_str(command).map_err(invalid)?;
    let Some(program) = args.first().filter(|arg| !arg.trim().is_empty()) else {
        return Ok(None);
    };
    let executable = if Path::new(program).is_absolute() {
        PathBuf::from(program)
    } else if Path::new(program).components().count() == 1 {
        base::on_path(program).map(PathBuf::from).ok_or_else(|| Failure::new("not_installed", "reproducer executable unavailable"))?
    } else {
        repo.join(program)
    }.canonicalize().map_err(io_failure)?;
    let ((status, output), _) = checked_tree(repo, || capture_proof(repo, &executable, &args[1..], timeout))?;
    Ok(status.map(|code| (code, output)))
}

fn capture_proof(repo: &Path, executable: &Path, args: &[String], timeout: Duration) -> Res<(Option<i32>, String)> {
    let private = ProofHome::create()?;
    let output = private.0.join("output");
    fs::create_dir(&output).map_err(io_failure)?;
    let repo = repo.canonicalize().map_err(io_failure)?;
    let mut read = vec![repo.clone()];
    if !executable.starts_with(&repo) {
        read.push(executable.to_owned());
    }
    let policy = sandbox::Policy { read, write: vec![output.clone()], network: false };
    let mut cmd = proc::checked_cmd(executable)?;
    cmd.args(args).current_dir(&repo).env_clear()
        .env("TMP", &output).env("TEMP", &output).env("TMPDIR", &output);
    let (mut child, _guard) = sandbox::spawn_in(cmd, &policy, &private.0)?;
    child.stdin.take();
    let stdout = child.stdout.take().ok_or_else(|| invalid("sandbox did not pipe stdout"))?;
    let stderr = child.stderr.take().ok_or_else(|| invalid("sandbox did not pipe stderr"))?;
    thread::scope(|scope| {
        let drain = |mut file: fs::File| {
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes).map_err(io_failure)?;
            Ok::<_, Failure>(bytes)
        };
        let out = scope.spawn(move || drain(stdout));
        let err = scope.spawn(move || drain(stderr));
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
                Ok(None) => {
                    let _ = proc::kill_pid_tree(child.id());
                    child.kill().map_err(io_failure)?;
                    return Err(Failure::new("proof_timeout", "sandboxed reproducer exceeded its deadline"));
                }
                Err(err) => {
                    let _ = child.kill();
                    return Err(io_failure(err));
                }
            }
        };
        let out = out.join().map_err(|_| invalid("stdout capture failed"))??;
        let err = err.join().map_err(|_| invalid("stderr capture failed"))??;
        Ok((status.code(),
            format!("{}\n{}", String::from_utf8_lossy(&out), String::from_utf8_lossy(&err))))
    })
}

struct ProofHome(PathBuf);

impl ProofHome {
    fn create() -> Res<Self> {
        let path = std::env::temp_dir().join(format!("axiom-proof-{}", base::unique()));
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.recursive(false);
        builder.create(&path).map_err(io_failure)?;
        Ok(Self(path))
    }
}

impl Drop for ProofHome {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn close_audit(home: &Path, store: &Path) -> Res<Value> {
    super::finding_verification::close_audit(home, store)
}

pub(crate) fn validate_audit(record: &Value, decisions: &str, history: &[events::Event]) -> Res<()> {
    let family = |key: &str| record[key].as_str().map(base::family_of).unwrap_or(Family::Unknown);
    if family("reviewed_by") == Family::Unknown || family("core_model") == Family::Unknown
        || family("reviewed_by") == family("core_model")
    {
        return Err(invalid("close audit requires an independent model family"));
    }
    let rows = u64::try_from(decisions.lines().count()).map_err(invalid)?;
    let flags = record["flags"].as_array().ok_or_else(|| invalid("close audit requires flags"))?;
    for flag in flags {
        let row = flag["row"].as_u64();
        let event = flag["event"].as_u64();
        let known = match (row, event) {
            (Some(row), None) => row > 1 && row <= rows,
            (None, Some(event)) => history.iter().any(|candidate| candidate.seq == event),
            _ => false,
        };
        if !known || flag["why"].as_str().is_none_or(|why| why.trim().is_empty()) {
            return Err(invalid("close audit flag requires a valid decision row or event and a reason"));
        }
    }
    Ok(())
}
