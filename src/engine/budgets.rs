use super::{kinds, policy};
use crate::{
    base::{Failure, Res},
    orch::events::{self, Event},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::Path, str::FromStr};
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Core,
    Dispatcher,
    Reviewer,
    Verifier,
    Adjudicator,
    CouncilMember,
    CoCore,
    Arbiter,
}
impl Role {
    pub fn name(self) -> &'static str {
        match self {
            Self::Core => "core",
            Self::Dispatcher => "dispatcher",
            Self::Reviewer => "reviewer",
            Self::Verifier => "verifier",
            Self::Adjudicator => "adjudicator",
            Self::CouncilMember => "council_member",
            Self::CoCore => "co_core",
            Self::Arbiter => "arbiter",
        }
    }
}
impl FromStr for Role {
    type Err = Failure;
    fn from_str(s: &str) -> Res<Self> {
        match s {
            "core" => Ok(Self::Core),
            "dispatcher" => Ok(Self::Dispatcher),
            "reviewer" => Ok(Self::Reviewer),
            "verifier" => Ok(Self::Verifier),
            "adjudicator" => Ok(Self::Adjudicator),
            "council_member" => Ok(Self::CouncilMember),
            "co_core" => Ok(Self::CoCore),
            "arbiter" => Ok(Self::Arbiter),
            _ => Err(Failure::new(
                "invalid_argument",
                format!("unknown role: {s}"),
            )),
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spend {
    pub usd: f64,
    pub unknown: bool,
}
pub fn spent(store: &Path, role: Role) -> Res<Spend> {
    let mut spend = Spend {
        usd: 0.0,
        unknown: false,
    };
    for e in events::read_events(store, 0)? {
        if e.kind == kinds::ROLE_SPEND && e.data["role"] == role.name() {
            match e.data.get("usd") {
                Some(Value::Number(n)) => match n.as_f64() {
                    Some(v) if v.is_finite() && v >= 0.0 => {
                        spend.usd += v;
                        if !spend.usd.is_finite() {
                            spend.unknown = true;
                        }
                    }
                    _ => spend.unknown = true,
                },
                _ => spend.unknown = true,
            }
        }
    }
    Ok(spend)
}
pub fn spent_in(store: &Path, ledger_root: &Path, role: Role) -> Res<Spend> {
    let live = spent(store, role)?;
    if store == ledger_root || store.canonicalize().ok().zip(ledger_root.canonicalize().ok()).is_some_and(|(a, b)| a == b) {
        return Ok(live);
    }
    let isolated = spent(ledger_root, role)?;
    let usd = live.usd + isolated.usd;
    Ok(Spend { usd, unknown: live.unknown || isolated.unknown || !usd.is_finite() })
}
pub fn check(store: &Path, role: Role, call: &str) -> Res<()> {
    check_in(store, store, role, call)
}

pub fn check_in(ledger_root: &Path, store: &Path, role: Role, call: &str) -> Res<()> {
    let Some(limit) = policy::load(store)?.budgets.get(&role).copied() else {
        return Ok(());
    };
    let s = spent_in(store, ledger_root, role)?;
    if s.unknown || s.usd >= limit {
        let reason = if s.unknown { "unknown_spend" } else { "spent" };
        let result = events::append_if(
            ledger_root,
            kinds::BUDGET_EXCEEDED,
            None,
            None,
            json!({"role":role.name(),"limit_usd":limit,"spent_usd":if s.unknown { None } else { Some(s.usd) },"reason":reason,"call":call}),
            |events| {
                if events.iter().any(|e| e.kind == kinds::BUDGET_EXCEEDED && e.data["role"] == role.name()) {
                    Err(Failure::new("already_notified", "role budget already reported"))
                } else {
                    Ok(())
                }
            },
        );
        if let Err(e) = result {
            if e.kind != "already_notified" { return Err(e); }
        }
    }
    Ok(())
}
pub fn record(
    store: &Path,
    role: Role,
    model: &str,
    usd: Option<f64>,
    input_tokens: u64,
    output_tokens: u64,
    call: &str,
) -> Res<Event> {
    record_in(store, role, model, usd, input_tokens, output_tokens, call)
}

pub fn record_in(
    ledger_root: &Path,
    role: Role,
    model: &str,
    usd: Option<f64>,
    input_tokens: u64,
    output_tokens: u64,
    call: &str,
) -> Res<Event> {
    if usd.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return Err(Failure::new("invalid_argument", "invalid spend"));
    }
    let unpriced = if usd.is_none() { input_tokens.checked_add(output_tokens) } else { Some(0) };
    events::append_event(
        ledger_root,
        kinds::ROLE_SPEND,
        None,
        None,
        json!({"role":role.name(),"model":model,"usd":usd,"input_tokens":input_tokens,"cached_input_tokens":null,"uncached_input_tokens":null,"output_tokens":output_tokens,"unpriced_tokens":unpriced,"call":call}),
    )
}
pub fn check_model(store: &Path, _home: &Path, role: Role, call: &str, model: &str) -> Res<()> {
    check_model_in(store, store, role, call, model)
}

pub fn check_model_in(ledger_root: &Path, store: &Path, role: Role, call: &str, _model: &str) -> Res<()> {
    check_in(ledger_root, store, role, call)
}

/// A provider's complete receipt, including cache accounting and unknown pricing.
pub fn record_receipt(store: &Path, role: Role, receipt: &Value, call: &str) -> Res<Event> {
    events::append_event(store, kinds::ROLE_SPEND, None, None, receipt_data(role, receipt, call)?)
}

fn receipt_data(role: Role, receipt: &Value, call: &str) -> Res<Value> {
    let mut data = receipt.clone();
    if !data.is_object() { return Err(Failure::new("invalid_argument", "invalid usage receipt")); }
    data["role"] = json!(role.name());
    data["call"] = json!(call);
    Ok(data)
}

pub(crate) fn settle_session_receipt(store: &Path, id: &str, receipt: &Value) -> Res<()> {
    let mut data = receipt_data(Role::Core, receipt, "session")?;
    data["pending_receipt_id"] = json!(id);
    match events::append_if(store, kinds::ROLE_SPEND, None, None, data.clone(), |history| {
        if let Some(prior) = history.iter().find(|event| event.kind == kinds::ROLE_SPEND
            && event.data["pending_receipt_id"] == id) {
            return Err(if prior.data == data {
                Failure::new("receipt_settled", id)
            } else {
                Failure::new("conflict", format!("session spend receipt {id} changed"))
            });
        }
        Ok(())
    }) {
        Ok(_) => Ok(()),
        Err(e) if e.kind == "receipt_settled" => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn record_model(
    store: &Path,
    home: &Path,
    role: Role,
    model: &str,
    usd: Option<f64>,
    input_tokens: u64,
    output_tokens: u64,
    call: &str,
) -> Res<Event> {
    record_model_at(store, home, role, model, usd, input_tokens, output_tokens, call)
}

pub fn record_model_in(
    ledger_root: &Path, role: Role, model: &str, usd: Option<f64>,
    input_tokens: u64, output_tokens: u64, call: &str,
) -> Res<Event> {
    record_model_at(ledger_root, ledger_root, role, model, usd, input_tokens, output_tokens, call)
}

fn record_model_at(
    role_root: &Path, pool_root: &Path, role: Role, model: &str, usd: Option<f64>,
    input_tokens: u64, output_tokens: u64, call: &str,
) -> Res<Event> {
    let event = record_in(role_root, role, model, usd, input_tokens, output_tokens, call)?;
    crate::usage::pools::charge_in(pool_root, model, input_tokens.checked_add(output_tokens), usd, call)?;
    Ok(event)
}
pub fn role_for_agent(subagent: &str) -> Option<Role> {
    let name = subagent.strip_prefix("chronos:")?;
    Some(match name {
        "dispatcher" => Role::Dispatcher,
        "reviewer" | "pm-qa" => Role::Reviewer,
        _ => Role::Core,
    })
}
pub fn role_for_codex(role: &str) -> Role {
    match role {
        "terra" | "sol" => Role::Dispatcher,
        _ => Role::Core,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn record_keeps_unknown_cache_split_null() {
        let home = tempfile::tempdir().unwrap();
        let event = record(home.path(), Role::Reviewer, "model", Some(0.5), 10, 2, "test").unwrap();
        for field in ["cached_input_tokens", "uncached_input_tokens"] {
            assert!(event.data.get(field).is_some_and(Value::is_null),
                "record must preserve an unknown cache split as present null: {field}");
        }
    }
    #[test]
    fn spend_limits_and_unknown_are_advisory() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        record(p, Role::Reviewer, "model", Some(0.5), 10, 2, "first").unwrap();
        assert_eq!(
            spent(p, Role::Reviewer).unwrap(),
            Spend {
                usd: 0.5,
                unknown: false
            }
        );
        assert!(check(p, Role::Reviewer, "x").is_ok());
        policy::set(p, "budget.reviewer", "0.5").unwrap();
        check(p, Role::Reviewer, "second").unwrap();
        check(p, Role::Reviewer, "third").unwrap();
        let e = events::read_events(p, 0).unwrap();
        assert_eq!(
            e[1].data,
            json!({"role":"reviewer","limit_usd":0.5,"spent_usd":0.5,"reason":"spent","call":"second"})
        );
        policy::set(p, "budget.core", "2").unwrap();
        record(p, Role::Core, "unknown", None, 1, 1, "x").unwrap();
        assert!(spent(p, Role::Core).unwrap().unknown);
        check(p, Role::Core, "y").unwrap();
        let e = events::read_events(p, 0).unwrap();
        assert_eq!(e.last().unwrap().data["reason"], "unknown_spend");
        assert!(e.last().unwrap().data["spent_usd"].is_null());
        assert!(record(p, Role::Core, "bad", Some(f64::NAN), 0, 0, "x").is_err());
    }
    #[test]
    fn routing_and_names() {
        for r in [
            Role::Core,
            Role::Dispatcher,
            Role::Reviewer,
            Role::Verifier,
            Role::Adjudicator,
            Role::CouncilMember,
            Role::CoCore,
            Role::Arbiter,
        ] {
            assert_eq!(r.name().parse::<Role>().unwrap(), r);
        }
        assert!("unknown".parse::<Role>().is_err());
        assert_eq!(role_for_agent("other:reviewer"), None);
        assert_eq!(role_for_agent("chronos:pm-qa"), Some(Role::Reviewer));
        assert_eq!(role_for_agent("chronos:dispatcher"), Some(Role::Dispatcher));
        assert_eq!(role_for_agent("chronos:architect"), Some(Role::Core));
        assert_eq!(role_for_codex("sol"), Role::Dispatcher);
        assert_eq!(role_for_codex("terra"), Role::Dispatcher);
        assert_eq!(role_for_codex("astra"), Role::Core);
    }
}
