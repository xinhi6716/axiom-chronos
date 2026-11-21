use super::{
    budgets::{self, Role},
    calls::{self, EngineCall},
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
    thread,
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

pub fn run(store: &Path, repo: &Path, unit: &str, lanes: &[Lane]) -> Res<Vec<LaneFinding>> {
    run_with_probe(store, repo, unit, lanes, sandbox::available)
}

#[doc(hidden)]
pub fn run_with_probe(
    store: &Path,
    repo: &Path,
    unit: &str,
    lanes: &[Lane],
    probe: impl FnOnce() -> Result<String, String>,
) -> Res<Vec<LaneFinding>> {
    if lanes.is_empty() {
        return Ok(vec![]);
    }
    base::require_slug("unit", unit)?;
    let intent = read_optional(&store.join("astra/plan.json"))?
        .map(|text| serde_json::from_str::<Value>(&text).map_err(invalid))
        .transpose()?
        .and_then(|plan| plan["restated_goal"].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned));
    let Some(intent) = intent else {
        return unavailable_lanes(store, unit, lanes, Failure::new("missing_intent", "intent missing"));
    };
    if let Err(reason) = probe() {
        return unavailable_lanes(store, unit, lanes, Failure::new("sandbox_unavailable", reason));
    }
    let home = base::axiom_home()?;
    if sandbox::opt_out_enabled(&home)? {
        return unavailable_lanes(store, unit, lanes, Failure::new(
            "sandbox_unavailable", "review lanes require sandbox confinement",
        ));
    }
    let brief = orch::unit_brief(store, unit)?;
    let tree = orch::evidence(store, unit)?
        .into_iter()
        .rev()
        .find(|r| r.kind == "verify")
        .filter(|r| r.exit_code == 0 && r.commit.starts_with("tree:"))
        .map(|r| r.commit)
        .ok_or_else(|| Failure::new("no_review_tree", "review lanes require a verified tree"))?;
    if orch::snapshot(repo, &brief.scope) != tree {
        return Err(Failure::new("no_review_tree", "verified tree differs from the worktree"));
    }
    let mut scope = proc::ReadScope::new(&home, repo);
    scope.tree = orch::report::verified_files(repo, &tree)?;
    let plan = json!({
        "intent": intent,
        "unit": unit,
        "contract": brief.contract,
        "scope": brief.scope,
        "tree": tree,
        "paths": scope.tree.keys().collect::<Vec<_>>(),
    });
    let models = policy::effective_models(Some(&home), store)?.models;
    let mut findings = Vec::new();
    let mut signatures = BTreeMap::<String, usize>::new();
    let mut first_error = None;
    for &lane in lanes {
        let seats = if lane == Lane::Adversary { &models.adversaries } else { &models.cross_judge_pool };
        let mut families = BTreeSet::new();
        let mut ran = false;
        for seat in seats {
            let Some(model) = policy::model_switch(seat) else { continue };
            let family = base::family_of(model);
            if family == Family::Unknown
                || (!matches!(lane, Lane::Adversary) && family == base::family_of(&models.core.planning))
                || !families.insert(format!("{family:?}"))
            {
                continue;
            }
            let mut result = run_seat(store, repo, &scope, lane, model, &plan)
                .and_then(|findings| validate_lane(repo, &brief.scope, lane, findings));
            if lane == Lane::CommentSicko {
                if let Err(error) = &result {
                    if matches!(error.kind.as_str(), "invalid_comment" | "invalid_response") {
                        let mut retry = plan.clone();
                        retry["rejected_report"] = json!(error.message);
                        lane_event(store, unit, lane, "retry", json!({"model":model,"reason":error.message}))?;
                        result = run_seat(store, repo, &scope, lane, model, &retry)
                            .and_then(|findings| validate_lane(repo, &brief.scope, lane, findings));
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
            lane_event(store, unit, lane, "completed", json!({"model":model,"pack":plan,"kept":kept,"dropped":dropped}))?;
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

fn read_optional(path: &Path) -> Res<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(err) => Err(io_failure(err)),
    }
}

fn git(repo: &Path, args: &[&str]) -> Res<Vec<u8>> {
    let output = proc::checked_cmd("git")?
        .current_dir(repo)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args)
        .output()
        .map_err(io_failure)?;
    if !output.status.success() {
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

fn run_seat(store: &Path, repo: &Path, scope: &proc::ReadScope, lane: Lane, model: &str, plan: &Value) -> Res<Vec<LaneFinding>> {
    let schema = json!({"type":"object","required":["findings"],"properties":{"findings":{"type":"array","items":{
        "type":"object","required":["lane","severity","location","command","output","expected","confidence","text"],
        "properties":{
            "lane":{"type":"string"},"severity":{"type":"string"},"location":{"type":["string","null"]},
            "command":{"type":["string","null"]},"output":{"type":["string","null"]},"expected":{"type":["string","null"]},
            "confidence":{"enum":["direct","inferred","unknown"]},"text":{"type":"string"}
        },"additionalProperties":false
    }}},"additionalProperties":false});
    let instructions = super::pstack::role(lane.role())
        .or_else(|_| super::pstack::skill(lane.role()))?;
    let pack = format!("{instructions}\n{plan}\nReturn findings with lane, severity, location, command (JSON argv), output, expected, confidence and text.");
    let call = EngineCall { role: Role::Reviewer, case: lane.role(), pack, cwd: repo, schema, timeout_s: 900 };
    let answer = checked_tree(repo, || {
        match base::family_of(model) {
            Family::OpenAi => codex_seat(store, scope, model, &call),
            Family::Anthropic => calls::claude_quick(store, &call, model),
            _ => Err(Failure::new("not_installed", "no confined launcher for this reviewer model")),
        }
    })?;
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

pub(crate) fn codex_seat(store: &Path, scope: &proc::ReadScope, model: &str, call: &EngineCall<'_>) -> Res<Value> {
    let argv = base::resolve_command("AXIOM_CODEX_CMD", "codex")?;
    let packet = scope.clone();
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
        effort: None,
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
        return Err(Failure::new("lane_call_failed", report["error"].to_string()));
    }
    Ok(report["structured_output"].clone())
}

pub fn rerun_proof(store: &Path, repo: &Path, f: &LaneFinding) -> Res<bool> {
    let _ = store;
    proof(repo, f).map(|signature| signature.is_some())
}

fn validate_lane(repo: &Path, scope: &[String], lane: Lane, findings: Vec<LaneFinding>) -> Res<Vec<LaneFinding>> {
    if lane != Lane::CommentSicko {
        return Ok(findings);
    }
    let mut deletions = Vec::new();
    for mut finding in findings {
        let (Some(location), Some(snippet)) = (&finding.location, &finding.output) else {
            return Err(Failure::new("invalid_comment", "comment finding requires location and snippet"));
        };
        if !validate_comment_finding(repo, scope, location, snippet)? {
            finding.severity = "held_comment".into();
        }
        deletions.push(finding);
    }
    Ok(deletions)
}

#[doc(hidden)]
pub fn validate_comment_finding(repo: &Path, scope: &[String], location: &str, snippet: &str) -> Res<bool> {
    let reject = |message| Failure::new("invalid_comment", message);
    let (name, row) = location.rsplit_once(':').ok_or_else(|| reject("expected file and line"))?;
    let path = Path::new(name);
    if path.as_os_str().is_empty()
        || !path.components().all(|component| matches!(component, std::path::Component::Normal(_)))
        || !scope.iter().any(|prefix| path.starts_with(Path::new(prefix)))
    {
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
    if trimmed.starts_with("///") || trimmed.starts_with("//!")
        || ["copyright", "spdx-", "license", "prettier-ignore", "http://", "https://", "rfc", "important", "do not remove", "do not change wording", "too risky", "fine for now"]
            .iter().any(|text| lower.contains(text))
        || (lower.contains("talk to ") && lower.contains(" before changing"))
    {
        return Ok(false);
    }
    lines.remove(index);
    let tokens = |source: &str| source.parse::<proc_macro2::TokenStream>()
        .map(|tokens| tokens.to_string()).map_err(|_| reject("unable to validate proposed deletion"));
    if tokens(&original)? != tokens(&lines.concat())? {
        return Err(reject("proposed deletion changes code tokens"));
    }
    Ok(true)
}

fn proof(repo: &Path, f: &LaneFinding) -> Res<Option<String>> {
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
    let run = checked_tree(repo, || capture_proof(repo, &executable, &args[1..]))?;
    let output = crate::memory::lint::normalize(&run.1);
    let signature = crate::memory::lint::normalize(observed);
    if !run.0 || !output.contains(&signature) {
        return Ok(None);
    }
    Ok(Some(format!("{}|{signature}", f.location.as_deref().unwrap_or_default())))
}

fn capture_proof(repo: &Path, executable: &Path, args: &[String]) -> Res<(bool, String)> {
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
        let status = child.wait().map_err(|err| {
            let _ = child.kill();
            io_failure(err)
        })?;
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
    let path = store.join("attention.json");
    if let Some(text) = read_optional(&path)? {
        let record: Value = serde_json::from_str(&text).map_err(invalid)?;
        let decisions = read_optional(&store.join("decisions.tsv"))?.unwrap_or_default();
        let history = events::read_events(store, 0)?;
        validate_audit(&record, &decisions, &history)?;
        return Ok(record);
    }
    super::finding_verification::run_close_audit(store)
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
