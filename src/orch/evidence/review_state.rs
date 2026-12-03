use super::{base, carried_by, review_passes, Evidence, Path, CARRIED_MARK};

pub fn derive_state(rows: &[Evidence], needs_accept: bool) -> String {
    derive_state_with_reviews(rows, needs_accept, |_, _| false)
}

/// Derives state using the retained verdict events for historical review retries.
pub(crate) fn derive_unit_state(store: &Path, unit: &str, rows: &[Evidence], needs_accept: bool) -> String {
    let mut completed = None;
    derive_state_with_reviews(rows, needs_accept, |older, newer| {
        let verdicts = completed.get_or_insert_with(|| {
            let events = crate::orch::events::read_events(store, 0).unwrap_or_default();
            let mut by_id = std::collections::HashMap::new();
            for event in events.into_iter().filter(|e| e.kind == "review_recorded" && e.unit.as_deref() == Some(unit)) {
                if let Some(id) = event.data["review_id"].as_str() {
                    by_id.insert(id.to_owned(), event.data);
                }
            }
            rows.iter().enumerate().filter(|(_, row)| row.kind == "review").enumerate()
                .filter_map(|(ordinal, (index, row))| {
                    let event = by_id.get(&crate::orch::review_id(unit, ordinal + 1))?;
                    if event["reviewer"] != reviewer_command(row) || event["tree"] != row.commit
                        || event["pass"] != (row.exit_code == 0) {
                        return None;
                    }
                    Some((index, event["findings"].as_array()?.is_empty()))
                })
                .collect::<std::collections::HashMap<_, _>>()
        });
        verdicts.get(&older) == Some(&true) && verdicts.contains_key(&newer)
    })
}

pub(super) fn reviewer_command(row: &Evidence) -> &str {
    row.command.split_once(CARRIED_MARK).map_or(row.command.as_str(), |(command, _)| command)
}

fn derive_state_with_reviews(
    rows: &[Evidence], needs_accept: bool, mut supersedes: impl FnMut(usize, usize) -> bool,
) -> String {
    let Some(i) = rows.iter().rposition(|r| r.kind == "run") else {
        return "pending".into();
    };
    let run = &rows[i];
    let rest = &rows[i + 1..];
    if run.exit_code != 0 || rest.iter().any(|r| r.kind == "scope" && r.exit_code != 0) {
        return "failed".into();
    }
    let Some(v) = rest.iter().rposition(|r| r.kind == "verify") else {
        return "built".into();
    };
    if rest[v].exit_code != 0 {
        return "failed".into();
    }
    let mut checks = vec![v];
    if needs_accept {
        let Some(a) = rest[v + 1..].iter().rposition(|r| r.kind == "accept") else {
            return "built".into();
        };
        let a = v + 1 + a;
        if rest[a].exit_code != 0 {
            return "accept-failed".into();
        }
        checks.push(a);
    }

    let reviews: Vec<_> = rest
        .iter()
        .enumerate()
        .filter(|&(n, r)| {
            r.kind == "review" && checks.iter().all(|&c| n > c || rest[c].commit == r.commit)
        })
        .map(|(n, r)| (n, r))
        .collect();
    let Some(&(_, last)) = reviews.last() else {
        return "built".into();
    };
    let current: Vec<_> = reviews
        .iter()
        .filter(|(_, r)| r.commit == last.commit)
        .collect();
    if current.iter().any(|(n, review)| {
        !review_passes(rest, *n) && (review.commit.is_empty() || !current.iter().any(|(later, retry)| {
            later > n && reviewer_command(retry) == reviewer_command(review)
                && supersedes(i + 1 + n, i + 1 + later)
        }))
    }) {
        return "review-failed".into();
    }
    let expected = if carried_by(last).is_some() {
        *checks.iter().max().unwrap()
    } else {
        v
    };
    if last.commit.is_empty() || last.commit != rest[expected].commit {
        return "built".into();
    }
    if current.iter().any(|(_, r)| {
        let command = reviewer_command(r);
        !command.starts_with("engine-astra:")
            && base::family_of(command) == base::family_of(&run.command)
    }) {
        return "built".into();
    }
    for required in rest[v + 1..]
        .iter()
        .filter(|r| r.kind == "require" && r.commit == rest[v].commit)
    {
        if !current.iter().any(|(n, r)| {
            r.commit == required.commit
                && if required.command == "engine-astra:" {
                    r.command.starts_with("engine-astra:")
                } else {
                    reviewer_command(r) == required.command
                }
                && review_passes(rest, *n)
        }) {
            return "built".into();
        }
    }
    "verified".into()
}
