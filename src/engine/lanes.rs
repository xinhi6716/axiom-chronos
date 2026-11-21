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
    process::Stdio,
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
    fn role(self) -> &'static str {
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
    run_with_probe(input, lanes, sandbox::available)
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
    let tree = packet.verified_tree;
    if !tree.starts_with("tree:") || orch::snapshot(repo, packet.scope) != tree {
        return Err(Failure::new("no_review_tree", "verified tree differs from the worktree"));
    }
    models.validate()?;
    let mut scope = proc::ReadScope::new(home, repo);
    scope.tree = orch::report::verified_files(repo, tree)?;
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
    for &lane in lanes {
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
            let reply = match result {
                Ok(reply) => reply,
                Err(err) => {
                    let status = if matches!(err.kind.as_str(), "sandbox_unavailable" | "not_installed") { "not_run" } else { "failed" };
                    lane_event(store, unit, lane, status, json!({"model":model,"reason":err.message}))?;
                    if err.kind != "not_installed" {
                        first_error.get_or_insert(err);
                    }
                    continue;
                }
            };
            ran = true;
            let mut kept = Vec::new();
            let mut dropped = Vec::new();
            for f in reply {
                if lane == Lane::Adversary || lane == Lane::BlastRadius {
                    let Some(signature) = proof(repo, &f)? else {
                        let reason = if f.command.is_none() { "no_command" } else { "not_reproduced" };
                        dropped.push(json!({"finding":f,"reason":reason}));
                        continue;
                    };
                    let next = findings.len();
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
            lane_event(store, unit, lane, "completed", json!({
                "model":model,"alias":alias.then_some(seat),"effort":effort,"pack":plan,"kept":kept,"dropped":dropped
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
        lane_event(store, unit, lane, "not_run", json!({"reason":err.message}))?;
    }
    Err(err)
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
    let output = proc::spawn_group(proc::checked_cmd("git")?
        .current_dir(repo)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()))
        .map_err(io_failure)?;
    let output = proc::capture(output, Duration::from_secs(120))?;
    if output.timed_out || output.holders_ended {
        return Err(Failure::new("git_timeout", format!("git {} exceeded its deadline", args.join(" "))));
    }
    if output.exit_code != 0 {
        return Err(Failure::new("git", format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&output.stderr))));
    }
    Ok(output.stdout)
}

fn fingerprint(repo: &Path) -> Res<Vec<u8>> {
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
    Ok(hash.finalize().to_vec())
}

fn checked_tree<T>(repo: &Path, call: impl FnOnce() -> Res<T>) -> Res<T> {
    let before = fingerprint(repo)?;
    let result = call();
    if before != fingerprint(repo)? {
        return Err(Failure::new("review_tree_changed", "read-only lane changed the tree"));
    }
    result
}

fn run_seat(store: &Path, scope: &proc::ReadScope, lane: Lane, model: &str, effort: &str, plan: &Value, paths: &[String]) -> Res<Vec<LaneFinding>> {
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
    let pack = format!("{instructions}\n{plan}\n{fields}");
    let call = EngineCall { role: Role::Reviewer, case: lane.role(), pack, cwd: repo, schema, timeout_s: 900 };
    let answer = checked_tree(repo, || confined_seat(store, scope, model, effort, &call))?;
    if lane == Lane::CommentSicko {
        return comment_findings(repo, paths, &answer["comments"]);
    }
    let mut findings: Vec<LaneFinding> = serde_json::from_value(answer["findings"].clone()).map_err(invalid)?;
    for f in &mut findings {
        if f.lane != lane || f.text.trim().is_empty() {
            return Err(invalid("finding does not match its lane"));
        }
        if f.confidence == Confidence::Direct && !resolving_quote(&f.text, repo) {
            return Err(invalid("direct finding requires a resolving quote"));
        }
        if matches!(lane, Lane::Adversary | Lane::BlastRadius) && !matches!(f.severity.as_str(), "major" | "blocker") {
            return Err(invalid("a reproduced issue must be major or blocker"));
        }
    }
    Ok(findings)
}

pub(crate) fn resolving_quote(text: &str, repo: &Path) -> bool {
    static QUOTE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let quote = QUOTE.get_or_init(|| regex::Regex::new(r#"^\s*>\s*"(.+)"\s+-\s+(.+?)\s*$"#).expect("constant quote pattern"));
    text.lines().any(|line| quote.is_match(line))
        && crate::memory::lint::check_quotes(text, repo, "finding").is_empty()
}

pub(crate) fn confined_seat(store: &Path, scope: &proc::ReadScope, model: &str, effort: &str, call: &EngineCall<'_>) -> Res<Value> {
    if base::family_of(model) != Family::OpenAi {
        return Err(Failure::new("not_installed", "no confined launcher for this reviewer model"));
    }
    let private = ProofHome::create()?;
    let argv = base::resolve_command("AXIOM_CODEX_CMD", "codex")?;
    let mut packet = scope.clone();
    packet.home = private.0.clone();
    let server = AppServer::in_home(argv, scope.home.clone()).confined(Box::new(move |argv, args| {
        sandbox::provider::launch(sandbox::provider::Provider::Codex, argv, args, &packet, None)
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
    let run = checked_tree(repo, || capture_proof(repo, &executable, &args[1..], timeout))?;
    let normalize = crate::memory::lint::normalize;
    if !run.0 || !normalize(&run.1).contains(&normalize(observed)) {
        return Ok(None);
    }
    let first = observed.lines().map(str::trim).find(|line| !line.is_empty()).unwrap_or(observed);
    let location = run.1.lines().find(|line| line.contains(first))
        .and_then(|line| {
            static LOCATION: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
            LOCATION.get_or_init(|| regex::Regex::new(r"[\w./\\-]+\.[\w]+:\d+").expect("file and line pattern"))
                .find(line).map(|m| m.as_str())
        });
    Ok(Some(match location {
        Some(location) => format!("{location}|{}", normalize(first)),
        None => normalize(first),
    }))
}

fn capture_proof(repo: &Path, executable: &Path, args: &[String], timeout: Duration) -> Res<(bool, String)> {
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
        Ok((status.code().is_some_and(|code| code != 0),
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

pub fn close_audit(store: &Path) -> Res<Value> {
    super::finding_verification::close_audit(store)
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
