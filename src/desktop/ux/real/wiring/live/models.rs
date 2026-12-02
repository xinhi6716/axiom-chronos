use super::*;

pub(super) fn snapshot_models(snapshot: &Snapshot, runs: &[Run]) -> Vec<RunningModel> {
    let mut counts = std::collections::BTreeMap::<String, u64>::new();
    let active: HashSet<&str> = runs
        .iter()
        .filter(|r| r.status == RunStatus::Active)
        .map(|r| r.session.as_ref())
        .collect();
    for wish in &snapshot.wishes {
        if !active.contains(wish.session.as_str()) {
            continue;
        }
        let Some(log) = wish.runs.iter().max_by_key(|r| r.modified_unix) else {
            continue;
        };
        if log.summary.is_some()
            || snapshot
                .warnings
                .iter()
                .any(|w| w.contains(&log.log.to_string_lossy().to_string()))
        {
            continue;
        }
        let Some(scan) = log.scan.as_ref().filter(|s| s.complete) else {
            continue;
        };
        if let Some(model) = scan.model.as_ref().filter(|m| !m.is_empty()) {
            *counts.entry(model.clone()).or_default() += 1;
        }
        for agent in scan.agents.iter().filter(|a| a.id != "main" && a.open) {
            if let Some(model) = agent.model.as_ref().filter(|m| !m.is_empty()) {
                *counts.entry(model.clone()).or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .map(|(model, count)| RunningModel {
            provider: ModelProvider::Claude,
            model,
            count,
        })
        .collect()
}
