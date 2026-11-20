use super::{council_tool::cross, Bridge};
use crate::{
    council::{
        self,
        paper_member::{PaperFable, PaperGemini},
        CrossRequest, Status,
    },
    engine::budgets::{self, Role},
    paper::{
        members::{PaperMember, PaperMembers},
        models::DEFAULT_ASTRA_MODEL,
        paper_dir,
    },
    research_program::investigation::{MemberCall, MemberReply, ResearchMember},
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

pub(super) fn private_member_dirs(store: &Path) -> [PathBuf; 2] {
    ["fable", "argon"].map(|member| council::plain_path(&paper_dir(store).join(member)))
}

struct CrossMember<'a> {
    name: &'static str,
    role: Role,
    bridge: &'a Bridge,
    store: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
}

impl ResearchMember for CrossMember<'_> {
    fn name(&self) -> &str {
        self.name
    }

    fn call(&self, call: &MemberCall, stop: &AtomicBool) -> MemberReply {
        self.call_model(call, DEFAULT_ASTRA_MODEL, stop)
    }
}

impl PaperMember for CrossMember<'_> {
    fn call_model(&self, call: &MemberCall, model: &str, _stop: &AtomicBool) -> MemberReply {
        if let Err(e) = budgets::check_model(&self.store, &self.home, self.role, "paper", model) {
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
        let mut reply = cross(
            self.bridge,
            &self.cwd.to_string_lossy(),
            &self.store,
            &CrossRequest {
                prompt: format!(
                    "{}\nReturn only JSON matching this schema:\n{}",
                    call.prompt, call.schema
                ),
                schema: call.schema.clone(),
                timeout_s: call.timeout_s,
                token_cap: u64::MAX,
            },
            &[],
        );
        let receipt = crate::research_program::budget::UsageReceipt::from_raw(
            reply.raw.as_deref(), reply.model.as_deref().unwrap_or(model), reply.tokens);
        if let Err(e) = budgets::record_receipt(&self.store, self.role, &serde_json::json!(receipt), "paper")
            .and_then(|_| crate::usage::pools::charge(&self.home, &receipt.model,
                (!receipt.usage_unknown).then(|| receipt.input_tokens.saturating_add(receipt.output_tokens)), receipt.usd, "paper").map(|_| ()))
        {
            reply.status = Status::Failed;
            reply.output = None;
            reply.detail = Some(e.message);
        }
        let reply = map_raw_output(reply);
        MemberReply {
            status: reply.status,
            output: reply.output,
            raw: reply.raw,
            model: reply.model,
            provider: self.name.into(),
            usd: receipt.usd,
            tokens: reply.tokens,
            detail: reply.detail,
        }
    }
}

fn map_raw_output(mut reply: council::CrossReply) -> council::CrossReply {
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
    reply
}

pub struct ProductionMembers<'a> {
    astra: CrossMember<'a>,
    fable: PaperFable,
    gemini: PaperGemini,
    reviewer: CrossMember<'a>,
}

impl<'a> ProductionMembers<'a> {
    pub fn new(bridge: &'a Bridge, setup: &'a council::Setup, store: &Path, cwd: &Path) -> Self {
        let member = |name, role| CrossMember {
            name,
            role,
            bridge,
            store: store.to_owned(),
            cwd: cwd.to_owned(),
            home: bridge
                .config
                .data_home
                .clone()
                .unwrap_or_else(|| store.to_owned()),
        };
        Self {
            astra: member("astra", Role::CouncilMember),
            fable: PaperFable::new(
                setup.fable.clone(),
                paper_dir(store).join("fable-meter.json"),
                f64::INFINITY,
            ),
            gemini: PaperGemini::new(setup.argon.clone()),
            reviewer: member("reviewer", Role::Reviewer),
        }
    }

    pub fn members(&self) -> PaperMembers<'_> {
        PaperMembers {
            astra: &self.astra,
            fable: &self.fable,
            gemini: &self.gemini,
            reviewer: &self.reviewer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{base::Failure, bridge::Config, engine::policy, orch::events};
    use serde_json::json;
    use tempfile::tempdir;

    fn call(path: &Path) -> MemberCall {
        MemberCall {
            member: "paper".into(),
            stage: "test".into(),
            prompt: "test".into(),
            readable: vec![],
            out_dir: path.into(),
            schema: json!({}),
            timeout_s: 1,
        }
    }

    #[test]
    fn cross_members_report_budgets_and_still_attempt_cross() {
        let dir = tempdir().unwrap();
        let bridge = Bridge::new(Config {
            data_home: Some(dir.path().into()),
            codex: Err(Failure::new("unavailable", "codex unavailable")),
            wsl: None,
            on_windows: false,
        });
        let setup = council::Setup::new(Ok(vec![]), Ok(vec![]));
        let members = ProductionMembers::new(&bridge, &setup, dir.path(), dir.path());
        let stop = AtomicBool::new(false);
        let request = call(dir.path());
        for (member, role) in [
            (&members.astra, Role::CouncilMember),
            (&members.reviewer, Role::Reviewer),
        ] {
            policy::set(dir.path(), &format!("budget.{}", role.name()), "0").unwrap();
            let reply = member.call(&request, &stop);
            assert_eq!(reply.status, Status::Failed);
            assert!(reply.detail.as_deref().unwrap().contains("codex unavailable"));
            let recorded = events::read_events(dir.path(), 0).unwrap();
            assert_eq!(recorded.iter().filter(|e| e.kind == crate::engine::kinds::BUDGET_EXCEEDED && e.data["role"] == role.name()).count(), 1);
            assert!(recorded.iter().any(|e| e.kind == crate::engine::kinds::ROLE_SPEND && e.data["role"] == role.name()));
        }
    }

    #[test]
    fn unavailable_codex_fails_for_both_cross_members() {
        let dir = tempdir().unwrap();
        let bridge = Bridge::new(Config {
            data_home: Some(dir.path().into()),
            codex: Err(Failure::new("unavailable", "codex unavailable")),
            wsl: None,
            on_windows: false,
        });
        let setup = council::Setup::new(Ok(vec![]), Ok(vec![]));
        let members = ProductionMembers::new(&bridge, &setup, dir.path(), dir.path());
        for member in [&members.astra, &members.reviewer] {
            let reply = member.call(&call(dir.path()), &AtomicBool::new(false));
            assert_eq!(reply.status, Status::Failed);
            assert!(reply.detail.unwrap().contains("codex unavailable"));
        }
    }

    #[test]
    fn raw_response_json_mapping() {
        let make = |raw: &str| council::CrossReply {
            status: Status::Ok,
            output: None,
            raw: Some(raw.into()),
            tokens: 0,
            model: None,
            detail: None,
        };
        let valid = map_raw_output(make("{\"result\":42}"));
        assert_eq!(valid.status, Status::Ok);
        assert_eq!(valid.output, Some(json!({"result":42})));
        let invalid = map_raw_output(make("not json"));
        assert_eq!(invalid.status, Status::Malformed);
        assert!(invalid.output.is_none());
        assert!(invalid.detail.is_some());
    }
}
