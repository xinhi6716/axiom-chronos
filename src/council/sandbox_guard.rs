use crate::{
    base::{self, Failure, Res},
    sandbox,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    fs,
    io::ErrorKind,
    path::Path,
    process::Command,
    sync::Arc,
};

pub const OPT_OUT_SETTING: &str = "sandbox.allow_unsandboxed";
pub const SANDBOX_UNAVAILABLE: &str = "sandbox_unavailable";

pub type HookFn = dyn Fn(&Command, &sandbox::Policy) -> Res<()> + Send + Sync;

thread_local! {
    static HOOK: RefCell<Option<Arc<HookFn>>> = const { RefCell::new(None) };
    static OBSERVATION: RefCell<Option<Observation>> = const { RefCell::new(None) };
    static CLAUDE_REVIEW_SCOPE: RefCell<Option<base::proc::ReadScope>> = const { RefCell::new(None) };
}

#[derive(Default)]
pub(super) struct Observation {
    pub(super) opted_out: bool,
    pub(super) unavailable: Option<String>,
}

impl Observation {
    pub(super) fn record(self, opted_out: &mut bool, reason: &mut Option<String>) {
        *opted_out |= self.opted_out;
        if reason.is_none() {
            *reason = self.unavailable;
        }
    }
}

pub(super) fn observe<T>(call: impl FnOnce() -> T) -> (T, Observation) {
    struct Restore(Option<Observation>);
    impl Drop for Restore {
        fn drop(&mut self) {
            OBSERVATION.set(self.0.take());
        }
    }
    let _restore = Restore(OBSERVATION.replace(Some(Observation::default())));
    let result = call();
    (result, OBSERVATION.take().unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct OwnerAlert {
    pub cause: String,
    pub reason: String,
    pub opt_out_setting: String,
    pub degraded_rounds: u32,
    pub halted: bool,
    pub message: String,
}

impl OwnerAlert {
    pub(super) fn new(reason: &str) -> Self {
        Self {
            cause: SANDBOX_UNAVAILABLE.into(), reason: reason.into(),
            opt_out_setting: OPT_OUT_SETTING.into(), degraded_rounds: 2, halted: true,
            message: format!("{SANDBOX_UNAVAILABLE}: {reason}. Review {OPT_OUT_SETTING} in config.toml before starting another council."),
        }
    }
}

pub struct HookGuard {
    previous: Option<Arc<HookFn>>,
    _local: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl Drop for HookGuard {
    fn drop(&mut self) {
        HOOK.set(self.previous.take());
    }
}

#[doc(hidden)]
pub fn install_test_hook(hook: Arc<HookFn>) -> HookGuard {
    HookGuard {
        previous: HOOK.replace(Some(hook)),
        _local: Default::default(),
    }
}

pub fn opted_out(home: &Path) -> bool {
    owner_opt_out(home).unwrap_or(false)
}

pub(super) fn owner_opt_out(home: &Path) -> Res<bool> {
    sandbox::opt_out_enabled(home)
}

#[doc(hidden)]
pub fn set_opt_out(home: &Path, enabled: bool) -> Res<()> {
    let path = home.join("config.toml");
    match fs::read_to_string(&path) {
        Ok(s) if s != "[sandbox]\nallow_unsandboxed = true\n"
            && s != "[sandbox]\nallow_unsandboxed = false\n" => {
            return Err(Failure::new("sandbox_settings", "the sandbox fixture requires an isolated config.toml"));
        }
        Ok(_) => {}
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(super::io(e)),
    }
    fs::create_dir_all(home).map_err(super::io)?;
    base::atomic_write(&path, format!("[sandbox]\nallow_unsandboxed = {enabled}\n").as_bytes()).map_err(super::io)
}

pub(crate) fn launch(
    provider: sandbox::provider::Provider,
    argv: &[String],
    args: &[String],
    scope: &base::proc::ReadScope,
) -> Res<sandbox::provider::Child> {
    if matches!(provider, sandbox::provider::Provider::Claude) {
        if let Some(scope) = CLAUDE_REVIEW_SCOPE.with_borrow(Clone::clone) {
            return launch_with(provider, argv, args, &scope, sandbox::Confinement::Required);
        }
    }
    launch_with(provider, argv, args, scope, sandbox::Confinement::OwnerOptOut)
}

pub(super) fn claude_review_required() -> bool {
    CLAUDE_REVIEW_SCOPE.with_borrow(Option::is_some)
}

pub(crate) fn with_required_claude_review<T>(
    scope: &base::proc::ReadScope,
    call: impl FnOnce() -> Res<T>,
) -> Res<T> {
    struct Restore(Option<base::proc::ReadScope>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CLAUDE_REVIEW_SCOPE.set(self.0.take());
        }
    }
    let _restore = Restore(CLAUDE_REVIEW_SCOPE.replace(Some(scope.clone())));
    let (result, observed) = observe(call);
    result.map_err(|error| {
        if let Some(reason) = observed.unavailable {
            Failure::new(SANDBOX_UNAVAILABLE, reason)
        } else if error.kind == "claude_call"
            && ["403 Forbidden", "HTTP 403", "API Error: 403"]
                .iter()
                .any(|text| error.message.contains(text))
        {
            Failure::new("security_403", error.message)
        } else {
            error
        }
    })
}

fn launch_with(
    provider: sandbox::provider::Provider,
    argv: &[String],
    args: &[String],
    scope: &base::proc::ReadScope,
    confinement: sandbox::Confinement,
) -> Res<sandbox::provider::Child> {
    let hook = HOOK.with_borrow(Clone::clone);
    let result = sandbox::provider::launch(
        provider, argv, args, scope, confinement,
        hook.as_deref().map(|hook| hook as &sandbox::provider::Inspect),
    );
    OBSERVATION.with_borrow_mut(|slot| {
        if let Some(observed) = slot {
            match &result {
                Ok(child) => observed.opted_out |= child.guard.opted_out_reason().is_some(),
                Err(err) if err.kind == SANDBOX_UNAVAILABLE => observed.unavailable = Some(err.message.clone()),
                Err(_) => {}
            }
        }
    });
    result
}

pub(crate) fn launch_codex(argv: &[String], args: &[String], scope: &base::proc::ReadScope) -> Res<base::proc::ManagedLaunch> {
    launch(sandbox::provider::Provider::Codex, argv, args, scope).map(sandbox::provider::Child::app)
}

pub(crate) fn install_codex_launcher() {
    crate::seams::install_codex_launcher(launch_codex_required);
}

pub(crate) fn launch_codex_required(
    argv: &[String], args: &[String], scope: &base::proc::ReadScope,
) -> Res<base::proc::ManagedLaunch> {
    launch_with(sandbox::provider::Provider::Codex, argv, args, scope, sandbox::Confinement::Required)
        .map(sandbox::provider::Child::app)
}

pub(super) fn record(work: &Path) -> Res<Option<super::Council>> {
    let path = work.join("record.json");
    match fs::read(&path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| Failure::new("council_record", format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(super::io(e)),
    }
}

pub(super) fn alert_event(alert: &OwnerAlert) -> serde_json::Value {
    serde_json::json!({"type":"council", "subtype":"owner_alert", "cause":alert.cause, "reason":alert.reason,
        "opt_out_setting":alert.opt_out_setting, "degraded_rounds":alert.degraded_rounds, "halted":true})
}
