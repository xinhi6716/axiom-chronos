use serde_json::{Map, Value};

fn approved_owner(id: &str) -> Option<&'static str> {
    Some(match id {
        "PM-19" | "SK-25" | "SK-40" | "SK-51" | "GD-74" | "GD-75" | "GD-76" | "GD-79"
        | "PL-032" | "PL-033" | "PL-139" | "PO-09" | "PO-46" | "PO-47" | "PO-102"
        | "PO-103" | "PO-139" | "PO-146" => "evolve-loop",
        "AU-01" | "AU-02" | "AU-04" | "AU-07" => "modes-live",
        "PL-037" | "PL-062" | "PL-069" | "PL-154" | "PL-159" | "PL-164" | "PR-24"
        | "GD-55" => "worktrees-fu",
        "SK-09" | "GD-26" => "race-dispatch",
        "SK-56" | "PO-80" => "why-sources",
        "PL-034" | "PO-12" | "PO-111" => "ab-run",
        "SK-46" => "formal-template",
        "PO-55" => "workspace-split",
        "PO-59" => "comment-purge",
        _ => return None,
    })
}

pub(super) fn check_deferral(
    id: &str,
    owner: &str,
    row: &Map<String, Value>,
    rulings: &[&str],
    readiness: &str,
) -> Option<String> {
    let ruling = row.get("ruling").and_then(Value::as_str).unwrap_or("");
    if approved_owner(id) != Some(owner)
        || row.get("release").and_then(Value::as_str) != Some("3.1")
        || !matches!(ruling, "PB-51" | "PB-52")
        || !rulings.contains(&ruling)
    {
        return Some(format!(
            "{id}: planned at release without the approved 3.1 owner, release and ruling"
        ));
    }

    let mut records = readiness.lines().filter_map(|line| {
        let row = line.trim().strip_prefix('|')?.strip_suffix('|')?;
        let mut cells = row.split('|').map(|cell| {
            let cell = cell.trim();
            cell.strip_prefix('`')
                .and_then(|cell| cell.strip_suffix('`'))
                .unwrap_or(cell)
        });
        (cells.next() == Some(id)).then_some(cells)
    });
    if records.next().is_some_and(|mut cells| {
        cells.next() == Some(owner)
            && cells.next() == Some("3.1")
            && cells.next() == Some(ruling)
            && cells.next().is_none()
    }) && records.next().is_none()
    {
        None
    } else {
        Some(format!(
            "{id}: release readiness needs one Planned (3.1) row for {owner} and {ruling}"
        ))
    }
}
