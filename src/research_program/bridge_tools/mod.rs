use super::{
    adjudication::MemberAdjudicator,
    budget,
    investigation::{MemberCall, MemberReply, ResearchMember},
    runner::{self, CouncilRunner, Members, ProgramConfig},
};
use crate::{
    base::{self, domain::{CouncilSetup, CrossReply, CrossRequest, Status}, Failure, Res},
    council,
    engine::budgets::{self, Role},
};
use serde_json::{json, Value};
use std::{path::{Path, PathBuf}, sync::atomic::AtomicBool};

type Cross<'a> = dyn Fn(&CrossRequest, &[PathBuf]) -> CrossReply + Sync + 'a;

struct ProgramMember<'a> {
    name: &'static str,
    cross: &'a Cross<'a>,
    setup: &'a CouncilSetup,
    cwd: &'a Path,
    store: &'a Path,
    home: &'a Path,
    /// `council::evidence_dirs` for this program; Fable and Argon may read these, read-only.
    evidence: &'a [PathBuf],
}
impl ProgramMember<'_> {
    /// The call's declared paths, then the program's evidence, each once.
    fn readable(&self, call: &MemberCall) -> Vec<PathBuf> {
        let mut paths = Vec::new();
        for path in call.readable.iter().chain(self.evidence) {
            if (path.is_file() || path.is_dir()) && !paths.contains(path) {
                paths.push(path.clone());
            }
        }
        paths
    }
}

impl ResearchMember for ProgramMember<'_> {
    fn name(&self) -> &str {
        self.name
    }

    fn meters_usage(&self) -> bool { true }

    fn call(
        &self,
        call: &MemberCall,
        stop: &AtomicBool,
    ) -> MemberReply {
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
            let readable = self.readable(call);
            match self.name {
                "astra" => (self.cross)(
                    &CrossRequest {
                        prompt: format!(
                            "{}\nReturn only JSON matching this schema:\n{}",
                            call.prompt, call.schema
                        ),
                        schema: call.schema.clone(),
                        timeout_s: call.timeout_s,
                        token_cap: u64::MAX,
                    },
                    &readable,
                ),
                "fable" => council::ask_fable_once(
                    self.setup,
                    &call.prompt,
                    self.cwd,
                    &readable,
                    &call.schema,
                    std::time::Duration::from_secs(call.timeout_s),
                    stop,
                ),
                _ => council::ask_gemini_reading(
                    self.setup,
                    &call.prompt,
                    self.cwd,
                    call.readable.strip_prefix(&[self.cwd.to_path_buf()]).unwrap_or(&call.readable),
                    &call.schema,
                    &schema_path,
                    std::time::Duration::from_secs(call.timeout_s),
                    stop,
                ),
            }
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
        let model = reply.model.as_deref().unwrap_or(self.name);
        let raw = reply.raw.as_deref();
        let receipt = if self.name == "argon" {
            council::member::gemini::turn_usage(raw, model)
        } else {
            budget::receipt_from_raw(raw, model, reply.tokens)
        };
        let metered = (|| {
            if self.name == "argon" && !self.setup.gemini_api && raw.is_some() {
                crate::usage::pools::charge(
                    self.home, model, council::member::gemini::quota_tokens(raw), receipt.usd, "program",
                )?;
            }
            budget::record_turn(self.store, self.name, &receipt, "program")
        })();
        if let Err(e) = metered {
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

pub(crate) fn run_program(
    setup: &CouncilSetup,
    cfg: &ProgramConfig,
    cross: &Cross<'_>,
    stop: &AtomicBool,
) -> Res<Value> {
    std::fs::create_dir_all(cfg.store.join("reports")).map_err(|e| Failure::new("io", e.to_string()))?;
    let evidence = council::evidence_dirs(&cfg.cwd, &cfg.home, Some(&cfg.store), &cfg.question);
    let member = |name: &'static str| ProgramMember {
        name,
        cross,
        setup,
        cwd: &cfg.cwd,
        store: &cfg.store,
        home: &cfg.home,
        evidence: &evidence,
    };
    let (astra, fable, argon) = (member("astra"), member("fable"), member("argon"));
    let members = Members {
        investigators: vec![&astra, &fable, &argon],
        red_team: &argon,
        pre_mortem: &fable,
        synthesizer: &astra,
    };
    let astra_cross = |request: &CrossRequest| cross(request, &evidence);
    let council = CouncilRunner {
        setup,
        astra: &astra_cross,
        cwd: &cfg.cwd,
    };
    let adjudicator = MemberAdjudicator(&astra);
    runner::run(cfg, &members, &council, &adjudicator, stop)
}
