use crate::base::{domain::{CouncilSetup, CrossReply, CrossRequest, RaiseReceipt}, Res};
use serde_json::Value;
use std::{path::{Path, PathBuf}, sync::atomic::AtomicBool};

type Debate = fn(
    &CouncilSetup, &(dyn Fn(&CrossRequest) -> CrossReply + Sync), &Path, &Path,
    &Path, &str, &AtomicBool,
) -> Res<Value>;
type MemberPack = fn(&Path, &str, &str, &[PathBuf], Option<&Path>) -> Res<String>;
type CouncilModels = fn(&mut Vec<String>, &Path) -> Res<()>;

type Raise = fn(&Path, f64, &dyn super::PersonApproval) -> Res<Option<RaiseReceipt>>;

pub(crate) struct Ports {
    pub estimate: fn(&Path, &[String], bool) -> Res<String>,
    pub raise: Raise,
    pub debate: Debate,
    pub max_digest_chars: usize,
    pub member_pack: MemberPack,
    pub council_models: CouncilModels,
    pub principle_ids: fn() -> Vec<String>,
    pub skill: fn(&str) -> Res<String>,
    pub check_budget: fn(&Path) -> Res<()>,
    pub role: fn() -> &'static str,
    pub spend_event: &'static str,
}
