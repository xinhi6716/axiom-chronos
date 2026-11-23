use super::*;

pub fn remove_entry(home: &Path, path: &Path, reason: &str, now_ms: i64) -> AuditRecord {
    remove_one(home, path, None, reason, now_ms, false, None)
}
pub fn remove_scratch(
    home: &Path,
    path: &Path,
    owner: &Owner,
    reason: &str,
    cancelled: bool,
) -> AuditRecord {
    remove_one(home, path, Some(owner), reason, now(), cancelled, None)
}

pub(in crate::storage) fn remove_leased_scratch(
    home: &Path,
    path: &Path,
    owner: &Owner,
    ledger: &Ledger,
    lease: &mut Option<i64>,
) -> AuditRecord {
    remove_one(home, path, Some(owner), "unit_ended", now(), false, Some((ledger, lease)))
}

fn remove_one(
    home: &Path,
    path: &Path,
    owner: Option<&Owner>,
    reason: &str,
    now_ms: i64,
    cancelled: bool,
    active: Option<(&Ledger, &mut Option<i64>)>,
) -> AuditRecord {
    let result = (|| -> Res<AuditRecord> {
        let opened;
        let (ledger, lease) = match active {
            Some((ledger, lease)) => (ledger, Some(lease)),
            None => {
                opened = Ledger::open(home)?;
                (&opened, None)
            }
        };
        if !cancelled && no_links(path) {
            let normalized = ledger::normalize(path);
            if let Some(claim) = claims(ledger)?.into_iter().find(|claim| {
                claim.item.action == Action::Delete
                    && same(&claim.item.path, &normalized)
                    && owner.is_none_or(|o| claim.item.class == Class::Scratch && claim.item.owner == *o)
            }) {
                if let Some((rec, _)) = recover(ledger, &claim, now_ms) {
                    return Ok(rec);
                }
            }
        }
        let entry = ledger.entries()?.into_iter().find(|e| {
            same(&e.path, path) || (no_links(path) && same(&e.path, &ledger::normalize(path)))
        });
        let Some(e) = entry else {
            return Ok(AuditRecord {
                ts: base::now_iso(),
                path: path.to_string_lossy().into_owned(),
                class: Class::Scratch,
                size_bytes: None,
                action: Action::Delete,
                reason: reason.into(),
                outcome: if cancelled {
                    "cancelled".into()
                } else {
                    "skipped: entry is not present".into()
                },
                project: owner.map(|o| o.project.clone()).unwrap_or_default(),
                wish: owner.and_then(|o| o.wish.clone()),
            });
        };
        let mut item = planned(&e, e.path.clone(), Action::Delete, reason, e.size_bytes);
        if let Some(o) = owner {
            item.owner = o.clone();
            item.class = Class::Scratch;
        }
        Ok(perform(home, ledger, &item, now_ms, &|| cancelled, lease, || {}).0)
    })();
    let mut rec = result.unwrap_or_else(|e| AuditRecord {
        ts: base::now_iso(),
        path: path.to_string_lossy().into_owned(),
        class: Class::Scratch,
        size_bytes: None,
        action: Action::Delete,
        reason: reason.into(),
        outcome: format!("failed: {e}"),
        project: owner.map(|o| o.project.clone()).unwrap_or_default(),
        wish: owner.and_then(|o| o.wish.clone()),
    });
    if let Err(e) = audit(home, &rec) {
        rec.outcome = format!("failed: audit: {e}");
    }
    rec
}
