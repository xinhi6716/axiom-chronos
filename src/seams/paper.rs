use crate::base::{domain::{CouncilSetup, MemberCall, MemberReply, PaperMember}, Res};
use serde_json::Value;
use std::{path::Path, sync::atomic::AtomicBool};

type FableCall = fn(&Res<Vec<String>>, &Path, f64, &MemberCall, &str, &AtomicBool) -> MemberReply;
type GeminiCall = fn(&Res<Vec<String>>, &MemberCall, &str, &AtomicBool) -> MemberReply;
type CheckModel = fn(&Path, &Path, &str, &str) -> Res<()>;
type Charge = fn(&Path, &Path, &str, &str, Option<u64>, Option<f64>, &Value) -> Res<()>;

pub(crate) struct Providers {
    pub fable: Box<dyn PaperMember>,
    pub gemini: Box<dyn PaperMember>,
}

pub(crate) struct Ports {
    pub fable: FableCall,
    pub gemini: GeminiCall,
    pub gemini_model: &'static str,
    pub check_model: CheckModel,
    pub charge: Charge,
    pub providers: fn(&CouncilSetup, &Path) -> Providers,
}
