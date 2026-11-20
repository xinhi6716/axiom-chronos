use crate::{
    base::{self, Failure, Res},
    sandbox,
};
use serde::{Deserialize, Serialize};
use std::{
    cell::RefCell,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

pub const OPT_OUT_SETTING: &str = "sandbox.opt_out";
pub const SANDBOX_UNAVAILABLE: &str = "sandbox_unavailable";

pub type HookFn = dyn Fn(&Command, &sandbox::Policy) -> Res<()> + Send + Sync;

thread_local! {
    static HOOK: RefCell<Option<Arc<HookFn>>> = const { RefCell::new(None) };
    static OBSERVATION: RefCell<Option<Observation>> = const { RefCell::new(None) };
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
            message: format!("{SANDBOX_UNAVAILABLE}: {reason}. Review {OPT_OUT_SETTING} in settings/sandbox.json before starting another council."),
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

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    opt_out: bool,
}

fn settings_path(home: &Path) -> PathBuf {
    home.join("settings/sandbox.json")
}

pub fn opted_out(home: &Path) -> bool {
    owner_opt_out(home).unwrap_or(false)
}

pub(super) fn owner_opt_out(home: &Path) -> Res<bool> {
    match fs::read(settings_path(home)) {
        Ok(bytes) => serde_json::from_slice::<Settings>(&bytes)
            .map(|s| s.opt_out)
            .map_err(|e| Failure::new("sandbox_settings", e.to_string())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(super::io(e)),
    }
}

pub fn set_opt_out(home: &Path, enabled: bool) -> Res<()> {
    let bytes = serde_json::to_vec_pretty(&Settings { opt_out: enabled }).map_err(super::io)?;
    fs::create_dir_all(home.join("settings")).map_err(super::io)?;
    base::atomic_write(&settings_path(home), &bytes).map_err(super::io)
}

pub(crate) fn attach(
    cmd: &mut Command,
    cwd: &Path,
    readable: &[PathBuf],
    staging: &Path,
) -> Res<Option<sandbox::Guard>> {
    fs::create_dir_all(staging).map_err(super::io)?;
    let mut read = readable.to_vec();
    if !read.iter().any(|p| p == cwd) {
        read.push(cwd.to_owned());
    }
    let policy = sandbox::Policy {
        read,
        write: vec![staging.to_owned()],
        network: true,
    };
    let hook = HOOK.with_borrow(Clone::clone);
    let applied = hook
        .map_or(Ok(()), |check| check(cmd, &policy))
        .and_then(|_| sandbox::available().map_err(|why| Failure::new(SANDBOX_UNAVAILABLE, why)))
        .and_then(|_| sandbox::readonly(cmd, &policy));
    match applied {
        Ok(guard) => Ok(Some(guard)),
        Err(e) if e.kind == SANDBOX_UNAVAILABLE => {
            let opted_out = owner_opt_out(&base::axiom_home()?)?;
            OBSERVATION.with_borrow_mut(|slot| {
                if let Some(observed) = slot {
                    if opted_out {
                        observed.opted_out = true;
                    } else {
                        observed.unavailable = Some(e.message.clone());
                    }
                }
            });
            if opted_out {
                Ok(None)
            } else {
                Err(e)
            }
        }
        Err(e) => Err(e),
    }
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
