//! Paper-specific research members, isolated from council calls.
use crate::{
    base::{domain::{MemberCall, MemberReply, ResearchMember}, Res, FABLE_MODEL},
    paper::members::PaperMember,
};
use std::{path::PathBuf, sync::atomic::AtomicBool};

pub struct PaperFable {
    command: Res<Vec<String>>,
    ledger: PathBuf,
    cap_usd: f64,
}
impl PaperFable {
    pub fn new(command: Res<Vec<String>>, ledger: PathBuf, cap_usd: f64) -> Self {
        Self {
            command,
            ledger,
            cap_usd,
        }
    }
}
pub struct PaperGemini {
    command: Res<Vec<String>>,
}
impl PaperGemini {
    pub fn new(command: Res<Vec<String>>) -> Self {
        Self { command }
    }
}

impl ResearchMember for PaperFable {
    fn name(&self) -> &str {
        "fable"
    }
    fn call(&self, call: &MemberCall, stop: &AtomicBool) -> MemberReply {
        self.call_model(call, FABLE_MODEL, stop)
    }
}
impl PaperMember for PaperFable {
    fn call_model(&self, call: &MemberCall, model: &str, stop: &AtomicBool) -> MemberReply {
        (crate::PAPER_PORTS.fable)(&self.command, &self.ledger, self.cap_usd, call, model, stop)
    }
}
impl ResearchMember for PaperGemini {
    fn name(&self) -> &str {
        "gemini"
    }
    fn call(&self, call: &MemberCall, stop: &AtomicBool) -> MemberReply {
        self.call_model(call, crate::PAPER_PORTS.gemini_model, stop)
    }
}
impl PaperMember for PaperGemini {
    fn call_model(&self, call: &MemberCall, model: &str, stop: &AtomicBool) -> MemberReply {
        (crate::PAPER_PORTS.gemini)(&self.command, call, model, stop)
    }
}
