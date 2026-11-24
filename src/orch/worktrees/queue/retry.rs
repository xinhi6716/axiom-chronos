use super::*;
use sha2::{Digest, Sha256};

const BACKOFF_MS: i64 = 120_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct Retry {
    inputs: String,
    deadline_ms: i64,
}

impl Retry {
    pub(super) fn after_failure(inputs: String, now_ms: i64) -> Self {
        Self { inputs, deadline_ms: now_ms.saturating_add(BACKOFF_MS) }
    }

    pub(super) fn ready(&self, store: &Path, current: &str, row: &Row, now_ms: i64) -> Res<bool> {
        let remaining = self.deadline_ms.saturating_sub(now_ms);
        Ok(row.pre_ref != current || !(1..=BACKOFF_MS).contains(&remaining)
            || Self::inputs(store)? != self.inputs)
    }

    pub(super) fn inputs(store: &Path) -> Res<String> {
        let mut digest = Sha256::new();
        let mut add = |bytes: &[u8]| {
            digest.update(bytes.len().to_be_bytes());
            digest.update(bytes);
        };
        for name in ["evidence/full.jsonl", "evidence/ci.jsonl", "evidence/requirements.jsonl",
            "evidence/proof.jsonl", "evidence/module-red.jsonl", "modules.md"] {
            match crate::storage::archive::read(&store.join(name)) {
                Ok(bytes) => add(&bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => add(&[]),
                Err(error) => return Err(io(error)),
            }
        }
        add(&serde_json::to_vec(&crate::orch::evidence::full_evidence(store)?).map_err(io)?);
        for unit in read_units(store)?.into_iter().filter(|unit| unit.state == "verified") {
            add(&serde_json::to_vec(&unit).map_err(io)?);
            add(&serde_json::to_vec(&crate::orch::evidence(store, &unit.id)?).map_err(io)?);
        }
        Ok(format!("{:x}", digest.finalize()))
    }
}

pub(super) fn close_deferred(store: &Path, row: &Row) -> Res<()> {
    if let Some(id) = row.wait_id.as_deref().filter(|_| row.retry.is_some()) {
        wait_event(store, row, id, "wait_finished")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
