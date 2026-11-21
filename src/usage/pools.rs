//! Independent usage pools for Gemini models.

use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

pub const HYDROGEN_XHIGH: &str = "gemini-4-hydrogen-xhigh";

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Pool {
    HydrogenFlash,
    Argon,
    Neon,
}
impl Pool {
    pub const ALL: [Pool; 3] = [Pool::HydrogenFlash, Pool::Argon, Pool::Neon];
    pub fn id(self) -> &'static str {
        match self {
            Self::HydrogenFlash => "hydrogen_flash",
            Self::Argon => "argon",
            Self::Neon => "neon",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::HydrogenFlash => "Hydrogen/Flash",
            Self::Argon => "Argon",
            Self::Neon => "Neon",
        }
    }
}

pub fn pool_for_model(model: &str) -> Option<Pool> {
    if model.starts_with("gemini-4-hydrogen") || model.starts_with("gemini-3.8-flash") {
        Some(Pool::HydrogenFlash)
    } else if model.starts_with("gemini-4-argon") {
        Some(Pool::Argon)
    } else if model.starts_with("gemini-4-neon") {
        Some(Pool::Neon)
    } else {
        None
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Entry {
    Charge {
        pool: Pool,
        model: String,
        tokens: Option<u64>,
        cost_usd: Option<f64>,
        caller: String,
    },
    Exhausted {
        pool: Pool,
        until_ms: i64,
        reason: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Remaining {
    Known { tokens: u64 },
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PoolStatus {
    pub pool: Pool,
    pub used_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
    pub remaining: Remaining,
    pub exhausted_until_ms: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct PoolStrip(pub Vec<PoolStatus>);

#[derive(Default, Deserialize)]
struct Limit {
    token_limit: Option<u64>,
}
#[derive(Default, Deserialize)]
struct Limits {
    #[serde(default)]
    hydrogen_flash: Limit,
    #[serde(default)]
    argon: Limit,
    #[serde(default)]
    neon: Limit,
}

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}
fn invalid(e: impl std::fmt::Display) -> Failure {
    Failure::new("invalid_argument", e.to_string())
}

fn append(ledger_root: &Path, entry: &Entry) -> Res<()> {
    let dir = ledger_root.join("usage");
    fs::create_dir_all(&dir).map_err(io)?;
    let mut line = serde_json::to_vec(entry).map_err(invalid)?;
    line.push(b'\n');
    let mut file = OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(dir.join("pools.jsonl"))
        .map_err(io)?;
    file.lock().map_err(io)?;
    file.write_all(&line).map_err(io)
}

pub fn charge(
    home: &Path,
    model: &str,
    tokens: Option<u64>,
    cost_usd: Option<f64>,
    caller: &str,
) -> Res<Option<Pool>> {
    charge_in(home, model, tokens, cost_usd, caller)
}

pub fn charge_in(
    ledger_root: &Path,
    model: &str,
    tokens: Option<u64>,
    cost_usd: Option<f64>,
    caller: &str,
) -> Res<Option<Pool>> {
    let Some(pool) = pool_for_model(model) else {
        return Ok(None);
    };
    if cost_usd.is_some_and(|cost| !cost.is_finite() || cost < 0.0) {
        return Err(invalid("invalid cost"));
    }
    append(
        ledger_root,
        &Entry::Charge {
            pool,
            model: model.into(),
            tokens,
            cost_usd,
            caller: caller.into(),
        },
    )?;
    Ok(Some(pool))
}

/// Record a provider exhaustion mark. When the provider gives no reset time,
/// callers should pass the current time plus 60 minutes as `until_ms`.
pub fn mark_exhausted(home: &Path, pool: Pool, until_ms: i64, reason: &str) -> Res<()> {
    mark_exhausted_in(home, pool, until_ms, reason)
}

pub fn mark_exhausted_in(ledger_root: &Path, pool: Pool, until_ms: i64, reason: &str) -> Res<()> {
    append(
        ledger_root,
        &Entry::Exhausted {
            pool,
            until_ms,
            reason: reason.into(),
        },
    )
}

pub fn status(home: &Path, now_ms: i64) -> Res<Vec<PoolStatus>> {
    status_in(home, home, now_ms)
}

pub fn status_in(home: &Path, ledger_root: &Path, now_ms: i64) -> Res<Vec<PoolStatus>> {
    let limits: Limits = match fs::read(home.join("settings/pools.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(invalid)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Limits::default(),
        Err(e) => return Err(io(e)),
    };
    let mut statuses: Vec<_> = Pool::ALL
        .into_iter()
        .map(|pool| PoolStatus {
            pool,
            used_tokens: Some(0),
            cost_usd: Some(0.0),
            remaining: Remaining::Unknown,
            exhausted_until_ms: None,
        })
        .collect();
    let shared = home == ledger_root || home.canonicalize().ok().zip(ledger_root.canonicalize().ok()).is_some_and(|(a, b)| a == b);
    read_ledger(home, now_ms, &mut statuses)?;
    if !shared {
        read_ledger(ledger_root, now_ms, &mut statuses)?;
    }
    for (s, limit) in statuses
        .iter_mut()
        .zip([limits.hydrogen_flash.token_limit, limits.argon.token_limit, limits.neon.token_limit])
    {
        s.remaining = match (limit, s.used_tokens) {
            (Some(limit), Some(used)) => Remaining::Known {
                tokens: limit.saturating_sub(used),
            },
            _ => Remaining::Unknown,
        };
    }
    Ok(statuses)
}

fn read_ledger(ledger_root: &Path, now_ms: i64, statuses: &mut [PoolStatus]) -> Res<()> {
    let path = ledger_root.join("usage/pools.jsonl");
    let mut contents = String::new();
    match File::open(path) {
        Ok(mut file) => {
            file.lock_shared().map_err(io)?;
            file.read_to_string(&mut contents).map_err(io)?;
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    for line in contents.lines() {
        let entry: Entry = serde_json::from_str(line).map_err(invalid)?;
        match entry {
            Entry::Charge {
                pool,
                tokens,
                cost_usd,
                ..
            } => {
                let s = statuses.iter_mut().find(|s| s.pool == pool).expect("all pools present");
                s.used_tokens = s
                    .used_tokens
                    .zip(tokens)
                    .and_then(|(a, b)| a.checked_add(b));
                s.cost_usd = s.cost_usd.zip(cost_usd).and_then(|(a, b)| {
                    let sum = a + b;
                    (b.is_finite() && b >= 0.0 && sum.is_finite()).then_some(sum)
                });
            }
            Entry::Exhausted { pool, until_ms, .. } if until_ms > now_ms => {
                let s = statuses.iter_mut().find(|s| s.pool == pool).expect("all pools present");
                s.exhausted_until_ms = Some(
                    s.exhausted_until_ms
                        .map_or(until_ms, |old| old.max(until_ms)),
                );
            }
            Entry::Exhausted { .. } => {}
        }
    }
    Ok(())
}

pub fn check(home: &Path, model: &str) -> Res<()> {
    let Some(pool) = pool_for_model(model) else {
        return Ok(());
    };
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(invalid)?
        .as_millis()
        .min(i64::MAX as u128) as i64;
    let s = status(home, now_ms)?
        .into_iter()
        .find(|s| s.pool == pool)
        .expect("all pools present");
    if s.exhausted_until_ms.is_some() || s.remaining == (Remaining::Known { tokens: 0 }) {
        return Err(Failure::new(
            "pool_exhausted",
            format!("{} pool exhausted", pool.id()),
        ));
    }
    Ok(())
}
