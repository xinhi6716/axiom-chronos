use std::collections::BTreeMap;

pub(super) fn readiness_note(fields: &BTreeMap<String, String>) -> Result<&str, &'static str> {
    let field = |name: &str| fields.get(name).map_or("", String::as_str);
    if !matches!(
        field("owner"),
        "ab-run" | "arch-3-1" | "comment-purge" | "evolve-loop" | "formal-template"
            | "modes-live" | "race-dispatch" | "why-sources" | "workspace-split" | "worktrees-fu"
    ) {
        return Err("deferred_3_1 requires an approved 3.1 owner");
    }
    if !field("ruling").split(',').map(str::trim).all(|ruling| {
        matches!(
            ruling,
            "AM-2026-11-27-202" | "AM-2026-11-27-208" | "AM-2026-11-27-210" | "AM-2026-11-27-211"
        )
    }) {
        return Err("deferred_3_1 requires an approved PB-51 ruling");
    }
    if fields.contains_key("runner") {
        return Err("deferred_3_1 entry must not specify runner");
    }
    let note = field("readiness").trim();
    if note.is_empty() {
        return Err("deferred_3_1 requires a non-empty readiness note");
    }
    Ok(note)
}
