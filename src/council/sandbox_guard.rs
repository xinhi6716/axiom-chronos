use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::Command;
use std::sync::{Arc, Mutex};

pub const OPT_OUT_ENV: &str = "AXIOM_SANDBOX_OPT_OUT";
pub const OPT_OUT_SETTING: &str = "sandbox.opt_out";
pub const SANDBOX_UNAVAILABLE: &str = "sandbox_unavailable";

pub type HookFn =
    dyn Fn(&mut Command, &crate::sandbox::Policy) -> Res<crate::sandbox::Guard> + Send + Sync;

static HOOK: Mutex<Option<Arc<HookFn>>> = Mutex::new(None);

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct OwnerAlert {
    pub cause: String,
    pub reason: String,
    pub opt_out_setting: String,
    pub degraded_rounds: u32,
    pub halted: bool,
    pub message: String,
}

pub struct HookGuard {
    previous: Option<Arc<HookFn>>,
}

impl Drop for HookGuard {
    fn drop(&mut self) {
        let mut slot = HOOK.lock().unwrap_or_else(|e| e.into_inner());
        *slot = self.previous.take();
    }
}

#[doc(hidden)]
pub fn install_test_hook(hook: Arc<HookFn>) -> HookGuard {
    let mut slot = HOOK.lock().unwrap_or_else(|e| e.into_inner());
    let previous = slot.replace(hook);
    HookGuard { previous }
}

pub fn opted_out(_home: &Path) -> bool {
    false
}

pub fn set_opt_out(_home: &Path, _enabled: bool) -> Res<()> {
    Err(Failure::new(
        "not_implemented",
        "not_implemented: sandbox opt_out",
    ))
}
