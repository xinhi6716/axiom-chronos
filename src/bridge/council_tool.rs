//! The `council` tool. It exists only in a session launched with `--advanced-research`.
use super::{codex_tool::destination, server::Bridge};
use crate::{
    base::{self, Failure, Res},
    codex::RunRequest,
    council::{self, CrossReply, CrossRequest, Status},
    engine::{
        adjudicator::{self, Case, Evidence, Outcome},
        budgets::{self, Role},
        dual_core::{self, Decision, Kind},
        policy,
    },
    goal, orch,
};
use serde_json::{json, Value};
use std::{
    io::Write,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};

const HEARTBEAT_TICK: std::time::Duration = std::time::Duration::from_millis(200);
const HEARTBEAT_EVERY: u32 = 75;

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_argument", message.into())
}
fn text<'a>(a: &'a Value, key: &str) -> Res<&'a str> {
    a.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid(format!("{key} is required")))
}

struct Running<'a>(&'a AtomicBool);
impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

// p8: shared with the paper member adapters.
pub(super) fn cross(b: &Bridge, cwd: &str, store: &std::path::Path, request: &CrossRequest, extra_readable: &[PathBuf]) -> CrossReply {
    let failed = |e: Failure| CrossReply {
        status: Status::Failed,
        output: None,
        raw: None,
        tokens: 0,
        model: None,
        detail: Some(e.message),
    };
    let server = match b.codex() {
        Ok(server) => server,
        Err(e) => return failed(e),
    };
    let model = match server.resolve_model("astra") {
        Ok(model) => model,
        Err(e) => return failed(e),
    };
    let mut run = RunRequest {
        brief: request.prompt.clone(),
        cwd: cwd.into(),
        model: model.clone(),
        sandbox: "read-only".into(),
        effort: Some("high".into()),
        output_schema: None,
        developer_instructions: Some(
            "Read the authorized evidence as needed. Work read-only; never read another member's work directory.".into(),
        ),
        timeout_s: request.timeout_s,
        lean: true,
        keep_plugins: vec![],
        web_search: false,
    };
    let home = b.home().unwrap_or(store);
    let mut readable = council::evidence_dirs(std::path::Path::new(cwd), home, Some(store), &request.prompt);
    for dir in extra_readable { if dir.is_dir() && !readable.contains(dir) { readable.push(dir.clone()); } }
    let program = crate::research_program::program_dir(store);
    let mut denied = Vec::new();
    for member in ["fable", "argon"] {
            denied.push(council::plain_path(&program.join(crate::research_program::Stage::Investigation.artifact()).join(member)));
            denied.push(council::plain_path(&program.join(crate::research_program::Stage::Council.artifact()).join("council").join(member)));
            denied.push(council::plain_path(&store.join("astra/council").join(member)));
            denied.push(council::plain_path(&crate::paper::paper_dir(store).join(member)));
    }
    let mut report =
        match server.run_reading(&run, Some(b.council_flags().1), &readable, &denied) {
            Ok(report) => report,
            Err(e) => return failed(e),
        };
    let refusal = report["error"]["message"].as_str().filter(|message| {
        report["status"] != "completed" && message.contains("cannot enforce") && message.contains("read restrictions")
    }).map(str::to_owned);
    if let Some(message) = refusal {
        let mut receipt = crate::research_program::budget::UsageReceipt::from_raw(Some(&report.to_string()), &model, 0);
        receipt.detail = Some(format!("evidence access unavailable: {message}"));
        if let Err(e) = crate::research_program::budget::record_turn(store, "astra", &receipt, "evidence-refused") {
            return failed(e);
        }
        run.developer_instructions = Some("Answer from the text you are given. Do not run commands or read files.".into());
        report = match server.run_cancellable(&run, None, Some(b.council_flags().1)) {
            Ok(report) => report,
            Err(e) => return failed(Failure::new(&e.kind, format!("evidence access unavailable: {message}; {}", e.message))),
        };
        report["evidence_access_unavailable"] = json!(format!("evidence access unavailable: {message}"));
    }
    let kind = report["error"]["kind"]
        .as_str()
        .unwrap_or("")
        .to_lowercase();
    let status = match report["status"].as_str() {
        Some("completed") if report["final_message"].is_string() => Status::Ok,
        Some("completed") => Status::Malformed,
        Some("timeout") => Status::Timeout,
        _ if kind.contains("usagelimit") => Status::Quota,
        _ if kind == "invalid_structured_output" => Status::Malformed,
        _ => Status::Failed,
    };
    CrossReply {
        status,
        output: report["final_message"].as_str().and_then(|raw| serde_json::from_str(raw).ok()),
        raw: Some(report.to_string()),
        tokens: report["usage"]["totalTokens"].as_u64().or_else(|| {
            report["usage"]["inputTokens"].as_u64()?.checked_add(report["usage"]["outputTokens"].as_u64()?)
        }).unwrap_or_default(),
        model: Some(model),
        detail: if status == Status::Ok {
            let details: Vec<_> = [report["evidence_access_unavailable"].as_str(), report["slot_wait"].as_str()].into_iter().flatten().collect();
            (!details.is_empty()).then(|| details.join("; "))
        } else {
            Some(format!(
                "{}{}{}",
                report["error"]["message"],
                report["evidence_access_unavailable"].as_str().map(|s| format!("; {s}")).unwrap_or_default(),
                report["slot_wait"]
                    .as_str()
                    .map(|s| format!("; {s}"))
                    .unwrap_or_default()
            ))
        },
    }
}

// BEGIN research-program bridge
struct ProgramMember<'a> {
    name: &'static str,
    bridge: &'a Bridge,
    setup: &'a council::Setup,
    cwd: &'a std::path::Path,
    store: &'a std::path::Path,
    /// `council::evidence_dirs` for this program; Fable and Argon may read these, read-only.
    evidence: &'a [PathBuf],
}
impl ProgramMember<'_> {
    /// The call's own directories, then the program's evidence, each once.
    fn readable(&self, call: &crate::research_program::investigation::MemberCall) -> Vec<PathBuf> {
        let mut dirs: Vec<PathBuf> = Vec::new();
        for dir in call.readable.iter().chain(self.evidence) {
            if dir.is_dir() && !dirs.contains(dir) {
                dirs.push(dir.clone());
            }
        }
        dirs
    }
}

impl crate::research_program::investigation::ResearchMember for ProgramMember<'_> {
    fn name(&self) -> &str {
        self.name
    }

    fn meters_usage(&self) -> bool { true }

    fn call(
        &self,
        call: &crate::research_program::investigation::MemberCall,
        stop: &AtomicBool,
    ) -> crate::research_program::investigation::MemberReply {
        use crate::research_program::investigation::MemberReply;
        if let Err(e) = budgets::check(self.store, Role::CouncilMember, "program") {
            return MemberReply {
                status: Status::Failed,
                output: None,
                raw: None,
                model: None,
                provider: self.name.into(),
                usd: None,
                tokens: 0,
                detail: Some(e.to_json().to_string()),
            };
        }
        let schema_path = call.out_dir.join("schema.json");
        let mut reply = if let Err(e) = std::fs::write(&schema_path, call.schema.to_string()) {
            CrossReply {
                status: Status::Failed,
                output: None,
                raw: None,
                tokens: 0,
                model: None,
                detail: Some(e.to_string()),
            }
        } else {
            let reply = match self.name {
                "astra" => cross(
                    self.bridge,
                    &self.cwd.to_string_lossy(),
                    self.store,
                    &CrossRequest {
                        prompt: format!(
                            "{}\nReturn only JSON matching this schema:\n{}",
                            call.prompt, call.schema
                        ),
                        schema: call.schema.clone(),
                        timeout_s: call.timeout_s,
                        token_cap: u64::MAX,
                    },
                    self.evidence,
                ),
                "fable" => council::ask_fable_once(
                    self.setup,
                    &call.prompt,
                    self.cwd,
                    &self.readable(call),
                    &call.schema,
                    std::time::Duration::from_secs(call.timeout_s),
                    stop,
                ),
                _ => council::ask_agy_reading(
                    &self.setup.argon,
                    &call.prompt,
                    self.cwd,
                    &self.readable(call),
                    &call.schema,
                    &schema_path,
                    std::time::Duration::from_secs(call.timeout_s),
                    stop,
                ),
            };
            reply
        };
        if reply.status == Status::Failed && reply.detail.as_deref().is_some_and(|d| d.contains("refused")) {
            if let Some(raw) = &reply.raw {
                for line in raw.lines() {
                    if let Ok(value) = serde_json::from_str::<Value>(line) {
                        let envelope = value.get("result").filter(|v| v.is_object()).unwrap_or(&value);
                        let text = envelope["response"].as_str().or_else(|| envelope["result"].as_str());
                        if let Some(output) = text.and_then(|text| serde_json::from_str::<Value>(text).ok()) {
                            if output == json!({"items":[]}) && base::schema::validate(&call.schema, &output).is_ok() {
                                reply.status = Status::Ok;
                                reply.output = Some(output);
                                if let Some(detail) = &mut reply.detail {
                                    if let Some((denial, _)) = detail.split_once("; it replied:") { *detail = denial.to_owned(); }
                                }
                            }
                        }
                    }
                }
            }
        }
        let receipt = crate::research_program::budget::UsageReceipt::from_raw(
            reply.raw.as_deref(), reply.model.as_deref().unwrap_or(self.name), reply.tokens);
        if let Err(e) = crate::research_program::budget::record_turn(self.store, self.name, &receipt, "program") {
            reply.status = Status::Failed;
            reply.detail = Some(e.message);
        }
        if reply.status == Status::Ok && reply.output.is_none() {
            match reply.raw.as_deref().map(serde_json::from_str::<Value>) {
                Some(Ok(value)) => reply.output = Some(value),
                Some(Err(e)) => {
                    reply.status = Status::Malformed;
                    reply.detail = Some(e.to_string());
                }
                None => {
                    reply.status = Status::Malformed;
                    reply.detail = Some("missing output".into());
                }
            }
        }
        MemberReply {
            status: reply.status,
            output: reply.output,
            raw: reply.raw,
            model: Some(receipt.model),
            provider: self.name.into(),
            usd: receipt.usd,
            tokens: reply.tokens,
            detail: reply.detail,
        }
    }
}

fn program(b: &Bridge, setup: &council::Setup, store: PathBuf, a: &Value) -> Res<Value> {
    use crate::research_program::{
        adjudication::MemberAdjudicator,
        runner::{self, CouncilRunner, Members, ProgramConfig},
    };
    let brief = text(a, "brief")?;
    let cwd = text(a, "cwd")?;
    base::require_directory(cwd)?;
    let sources = match a.get("sources") {
        None => Vec::new(),
        Some(Value::Array(items)) => items
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| invalid("sources must be an array of strings"))
            })
            .collect::<Res<Vec<_>>>()?,
        Some(_) => return Err(invalid("sources must be an array of strings")),
    };
    if let Err(e) = budgets::check(&store, Role::CouncilMember, "program") {
        if e.kind == "budget_exceeded" || e.kind == "pool_exhausted" {
            return Ok(json!({"status":"refused","error":e.to_json()}));
        }
        return Err(e);
    }
    let cfg = ProgramConfig {
        store,
        cwd: cwd.into(),
        question: brief.into(),
        sources,
        home: b.home()?.into(),
        initial_cap_usd: 0.0,
    };
    // The program writes into its store anyway; create it now so the store is in the list.
    std::fs::create_dir_all(cfg.store.join("reports")).map_err(|e| Failure::new("io", e.to_string()))?;
    let evidence = council::evidence_dirs(&cfg.cwd, &cfg.home, Some(&cfg.store), &cfg.question);
    let member = |name: &'static str| ProgramMember {
        name,
        bridge: b,
        setup,
        cwd: &cfg.cwd,
        store: &cfg.store,
        evidence: &evidence,
    };
    let (astra, fable, argon) = (member("astra"), member("fable"), member("argon"));
    let members = Members {
        investigators: vec![&astra, &fable, &argon],
        red_team: &argon,
        pre_mortem: &fable,
        synthesizer: &astra,
    };
    let astra_cross = |request: &CrossRequest| cross(b, cwd, &cfg.store, request, &evidence);
    let council = CouncilRunner {
        setup,
        astra: &astra_cross,
        cwd: &cfg.cwd,
    };
    let adjudicator = MemberAdjudicator(&astra);
    let (running, stop) = b.council_flags();
    if running.swap(true, Ordering::SeqCst) {
        return Err(Failure::new("busy", "a council is already running"));
    }
    let _running = Running(running);
    stop.store(false, Ordering::SeqCst);
    let progress = base::progress::current();
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let mut ticks = 0;
            while !done.load(Ordering::SeqCst) {
                std::thread::sleep(HEARTBEAT_TICK);
                ticks += 1;
                if ticks % HEARTBEAT_EVERY == 0 {
                    if let Some(progress) = &progress {
                        progress.emit("council");
                    }
                }
            }
        });
        let result = runner::run(&cfg, &members, &council, &adjudicator, stop);
        done.store(true, Ordering::SeqCst);
        result
    })
}
// END research-program bridge

pub fn council(b: &Bridge, a: &Value) -> Res<Value> {
    let Some(setup) = b.council_setup() else {
        return Err(Failure::new("unknown_tool", "unknown tool council"));
    };
    let store = orch::store_for(b.home()?, text(a, "project")?)?;
    // BEGIN research-program dispatch
    if a.get("action").and_then(Value::as_str) == Some("program") {
        return program(b, setup, store, a);
    }
    // END research-program dispatch
    let plan_path = destination(&store, text(a, "plan_path")?)?;
    match a.get("action").and_then(Value::as_str).unwrap_or("run") {
        "run" => {
            let cwd = text(a, "cwd")?;
            base::require_directory(cwd)?;
            let request = council::Request {
                brief: text(a, "brief")?.to_owned(),
                cwd: cwd.into(),
                plan_path,
                schema_path: PathBuf::from(text(a, "schema_path")?),
            };
            if let Err(e) = if setup.argon_every_round {
                budgets::check_model(
                    &store,
                    b.home()?,
                    Role::CouncilMember,
                    "council",
                    council::ARGON_MODEL,
                )
            } else {
                budgets::check(&store, Role::CouncilMember, "council")
            } {
                if e.kind == "budget_exceeded" || e.kind == "pool_exhausted" {
                    return Ok(json!({"status":"refused","error":e.to_json()}));
                }
                return Err(e);
            }
            let (running, stop) = b.council_flags();
            if running.swap(true, Ordering::SeqCst) {
                return Err(Failure::new("busy", "a council is already running"));
            }
            let _running = Running(running);
            stop.store(false, Ordering::SeqCst);
            // Members run on their own threads; this keeps the client from timing the call out.
            let progress = base::progress::current();
            let done = AtomicBool::new(false);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let mut ticks = 0;
                    while !done.load(Ordering::SeqCst) {
                        std::thread::sleep(HEARTBEAT_TICK);
                        ticks += 1;
                        if ticks % HEARTBEAT_EVERY == 0 {
                            if let Some(progress) = &progress {
                                progress.emit("council");
                            }
                        }
                    }
                });
                let events_path = request
                    .plan_path
                    .parent()
                    .unwrap()
                    .join("council-events.jsonl");
                let event_error = std::sync::Mutex::new(None);
                let sink = |event: &Value| {
                    let message = event.to_string();
                    if let Some(progress) = &progress {
                        progress.emit(&message);
                    }
                    let write = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&events_path)
                        .and_then(|mut f| writeln!(f, "{message}"));
                    if let Err(e) = write {
                        *event_error.lock().unwrap() = Some(e.to_string());
                    }
                };
                let mut result =
                    council::run_with_events(setup, &request, &|r| cross(b, cwd, &store, r, &[]), stop, &sink);
                if result.is_ok() {
                    if let Err(e) = crate::research_program::budget::record_council(
                        &store, &request.plan_path.parent().unwrap().join("council.json"), "council") {
                        result = Err(e);
                    }
                }
                if let Some(e) = event_error.into_inner().unwrap() {
                    result = Err(Failure::new("io", e));
                }
                done.store(true, Ordering::SeqCst);
                result
            })
        }
        "rule" => {
            let rulings = a
                .get("rulings")
                .and_then(Value::as_array)
                .ok_or_else(|| invalid("rulings must be an array"))?
                .iter()
                .map(|r| {
                    Ok((
                        text(r, "id")?.to_owned(),
                        text(r, "decision")?.to_owned(),
                        text(r, "reason")?.to_owned(),
                    ))
                })
                .collect::<Res<Vec<_>>>()?;
            let mut result = council::rule(&plan_path, &rulings)?;
            let policy = policy::load(&store)?;
            if !policy.dual_core && !policy.adjudicator.enabled {
                return Ok(result);
            }
            let project = text(a, "project")?;
            let cwd = goal::find_active(b.home()?, project)?
                .and_then(|(_, g)| g.cwd.map(PathBuf::from))
                .or_else(|| b.project_cwd(project))
                .unwrap_or_else(|| store.clone());
            let codex = b.codex()?;
            let path = plan_path.parent().unwrap().join("council.json");
            let council: council::Council = serde_json::from_slice(
                &std::fs::read(&path).map_err(|e| Failure::new("io", e.to_string()))?,
            )
            .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
            if policy.dual_core {
                let mut verdicts = Vec::new();
                for (id, choice, reason) in &rulings {
                    let claim = council
                        .claims
                        .iter()
                        .find(|c| c.id == *id)
                        .ok_or_else(|| invalid(format!("unknown claim {id}")))?;
                    let detail = serde_json::to_string(claim)
                        .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
                    let d = Decision {
                        kind: Kind::CouncilRuling,
                        id: id.clone(),
                        question: format!(
                            "Council ruling for {id}: {detail}\nCore reason: {reason}"
                        ),
                        inputs: vec![],
                        core_choice: choice.clone(),
                        core_reasoning: reason.clone(),
                        irreversible: false,
                        reserved: adjudicator::is_reserved(&claim.text)
                            || adjudicator::is_reserved(reason),
                    };
                    let verdict = dual_core::judge(codex.as_ref(), &store, &cwd, &d)?;
                    verdicts.push(json!({"id":id,"verdict":format!("{verdict:?}")}));
                }
                result["dual_core"] = json!(verdicts);
            }
            if policy.adjudicator.enabled {
                let mut outcomes = Vec::new();
                for claim in council
                    .claims
                    .iter()
                    .filter(|c| c.status != council::ClaimStatus::Consensus && c.ruling.is_none())
                {
                    let detail = serde_json::to_string(claim)
                        .map_err(|e| Failure::new("invalid_argument", e.to_string()))?;
                    let case = Case::CouncilDispute {
                        claim: claim.text.clone(),
                        positions: vec![detail.clone()],
                    };
                    let evidence = vec![Evidence {
                        id: "E1".into(),
                        path: Some(path.clone()),
                        text: detail,
                    }];
                    let outcome = adjudicator::adjudicate(
                        codex.as_ref(),
                        &store,
                        &cwd,
                        &case,
                        evidence,
                        false,
                    )?;
                    match outcome {
                        Outcome::Ruled(ruling) => {
                            adjudicator::apply(&store, &case, &ruling)?;
                            outcomes.push(json!({"id":claim.id,"ruling_id":ruling.id,"decision":ruling.decision,"reason":ruling.reason,"evidence":ruling.evidence,"answer":ruling.answer}));
                        }
                        Outcome::Person { reason } => {
                            outcomes.push(json!({"id":claim.id,"person":reason}))
                        }
                    }
                }
                result["adjudications"] = json!(outcomes);
            }
            Ok(result)
        }
        other => Err(invalid(format!("unknown action {other}"))),
    }
}

// BEGIN research-program descriptor
pub fn descriptor() -> Value {
    json!({
        "name": "council",
        "description": "Advanced research, available only because this session opted in. `program` runs the research program before planning and returns its bounded digest. After Astra has written its plan, `run` conducts an ordered Astra/Fable/Argon dialogue and review, then replies to objections (or one Argon review when argon_every_round is off). Dialogue phases stop on agreement, budgets or their round cap; the digest identifies each phase and turn. The reply is a bounded digest; do not read the position files. `rule` records your rulings and its reply carries the next unruled claims until none remain.",
        "inputSchema": {"type": "object", "properties": {
            "action": {"type": "string", "enum": ["run", "rule", "program"], "default": "run"},
            "project": {"type": "string", "description": "Program slug."},
            "plan_path": {"type": "string", "description": "Absolute path of the plan Astra saved in the store."},
            "cwd": {"type": "string", "description": "Absolute project directory (run or program)."},
            "brief": {"type": "string", "description": "The exact brief (run or program)."},
            "sources": {"type": "array", "description": "Project-relative source paths (program).", "items": {"type": "string"}},
            "schema_path": {"type": "string", "description": "Absolute path of the schema Astra answered (run)."},
            "rulings": {"type": "array", "description": "One entry per open claim (rule).", "items": {"type": "object", "properties": {
                "id": {"type": "string"},
                "decision": {"type": "string", "enum": ["upheld", "rejected", "narrowed"]},
                "reason": {"type": "string"}
            }, "required": ["id", "decision", "reason"]}}
        }, "required": ["project"]}
    })
}

// END research-program descriptor

// BEGIN research-program bridge test
#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::server::Config;

    #[test]
    fn program_is_offered_and_requires_brief() {
        assert!(descriptor()["inputSchema"]["properties"]["action"]["enum"]
            .as_array()
            .unwrap()
            .contains(&json!("program")));
        let bridge = Bridge::new(Config {
            data_home: Some(std::env::temp_dir().join(format!("council-test-{}", base::unique()))),
            codex: Ok(vec![]),
            wsl: None,
            on_windows: false,
        })
        .with_council(council::Setup::new(Ok(vec![]), Ok(vec![])));
        let error = council(&bridge, &json!({"action":"program", "project":"test"})).unwrap_err();
        assert_eq!(error.kind, "invalid_argument");
        assert_eq!(error.message, "brief is required");
    }
}
// END research-program bridge test
