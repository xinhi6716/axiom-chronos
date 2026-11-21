use crate::{
    base::{schema, Failure, Res},
    seams::{contracts::PacketManifest, sha256_hex},
};
use serde_json::Value;
use std::{fs, path::{Component, Path}};

pub struct PacketContext<'a> {
    pub store: &'a Path,
    pub session: &'a str,
    pub vendored_root: &'a Path,
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("malformed", message.into())
}

fn nonblank_fields(shape: &Value, value: &Value, path: &str) -> Res<()> {
    if shape["minLength"].as_u64() == Some(1) && value.as_str().is_none_or(|s| s.trim().is_empty()) {
        return Err(invalid(format!("{path}: expected nonblank text")));
    }
    if let Some(fields) = value.as_object() {
        for (name, value) in fields {
            nonblank_fields(&shape["properties"][name], value, &format!("{path}.{name}"))?;
        }
    } else if let Some(items) = value.as_array() {
        for (index, value) in items.iter().enumerate() {
            nonblank_fields(&shape["items"], value, &format!("{path}[{index}]"))?;
        }
    }
    Ok(())
}

fn valid_segment(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

fn evidence_citation(text: &str) -> bool {
    text == "no record"
        || text.strip_prefix("commit:").is_some_and(|s| {
            (7..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_hexdigit())
        })
        || text.strip_prefix("PR #").is_some_and(|s| s.parse::<u64>().is_ok_and(|n| n > 0))
        || text.strip_prefix("memory:").is_some_and(valid_segment)
}

pub(super) fn in_tree_file(root: &Path, relative: &Path) -> Option<std::path::PathBuf> {
    if relative.components().any(|p| !matches!(p, Component::Normal(_))) {
        return None;
    }
    let root = root.canonicalize().ok()?;
    let path = root.join(relative).canonicalize().ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

pub(super) fn synthesis_pack(
    store: &Path, vendored_root: &Path, sources: &[String], session: &str, prompt: &str,
) -> Res<String> {
    let mut paths = Vec::new();
    for source in sources {
        let Ok(relative) = Path::new(source).strip_prefix("third_party/pstack/skills") else { continue; };
        let Some(id) = relative.parent().and_then(Path::to_str).and_then(|p| p.strip_prefix("principle-")) else { continue; };
        if relative.file_name().is_some_and(|name| name == "SKILL.md") && valid_segment(id) {
            let leaf = Path::new("skills").join(relative);
            let path = in_tree_file(vendored_root, &leaf)
                .ok_or_else(|| invalid(format!("principles: declared leaf unavailable: {source}")))?;
            paths.push(path);
        }
    }
    crate::council::packet::build_member_pack(store, session, prompt, &paths, Some(vendored_root))
        .map(|pack| pack.prompt)
}

fn packet_manifest(context: &PacketContext<'_>) -> Res<PacketManifest> {
    if !valid_segment(context.session) {
        return Err(invalid("principles: invalid producing session"));
    }
    let relative = Path::new("packets").join(format!("{}.json", context.session));
    let path = in_tree_file(context.store, &relative).ok_or_else(|| invalid("principles: session packet missing"))?;
    let bytes = fs::read(path).map_err(|e| invalid(format!("principles: cannot read session packet: {e}")))?;
    let manifest: PacketManifest = serde_json::from_slice(&bytes)
        .map_err(|e| invalid(format!("principles: invalid session packet: {e}")))?;
    if manifest.version != 1 || manifest.session != context.session {
        return Err(invalid("principles: wrong packet version or session"));
    }
    Ok(manifest)
}

fn validate_citations(plan: &Value, packet: Option<PacketContext<'_>>) -> Res<()> {
    let mut citations = plan["changes"].as_array().into_iter().flatten()
        .flat_map(|change| change["principles"].as_array().into_iter().flatten()).peekable();
    if citations.peek().is_none() {
        return Ok(());
    }
    let context = packet.ok_or_else(|| invalid("principles: trusted producing session required"))?;
    let manifest = packet_manifest(&context)?;
    for citation in citations {
        let id = citation["id"].as_str().unwrap_or_default();
        if !valid_segment(id) {
            return Err(invalid("principles: invalid principle id"));
        }
        let id = id.strip_prefix("principle-").unwrap_or(id);
        let relative = format!("skills/principle-{id}/SKILL.md");
        let path = in_tree_file(context.vendored_root, Path::new(&relative))
            .ok_or_else(|| invalid(format!("principles: unknown principle {id}")))?;
        let mut leaves = manifest.leaves.iter().filter(|leaf| leaf.path == relative);
        let leaf = leaves.next().ok_or_else(|| invalid(format!("principles: {id} not in session packet")))?;
        if leaves.next().is_some() {
            return Err(invalid(format!("principles: duplicate leaf for {id}")));
        }
        let bytes = fs::read(path).map_err(|e| invalid(format!("principles: cannot read {id}: {e}")))?;
        if leaf.sha256 != sha256_hex(&bytes) {
            return Err(invalid(format!("principles: leaf hash for {id} did not match")));
        }
    }
    Ok(())
}

fn audit_schema() -> Res<Value> {
    serde_json::from_str(include_str!("../../engine/research/audit.schema.json"))
        .map_err(|e| invalid(e.to_string()))
}

pub(super) fn new_audit_schema() -> Res<Value> {
    let mut shape = audit_schema()?;
    shape["required"].as_array_mut().unwrap().push("schema_version".into());
    Ok(shape)
}

pub fn validate_audit(plan: &Value, project: &Path, packet: Option<PacketContext<'_>>) -> Res<()> {
    let shape = audit_schema()?;
    schema::validate(&shape, plan).map_err(invalid)?;
    nonblank_fields(&shape, plan, "$")?;
    if plan.get("schema_version").is_some() {
        schema::validate(&shape["then"], plan).map_err(invalid)?;
    }
    if let Some(choices) = plan["open_choices"].as_array() {
        let choice_shape = &shape["properties"]["open_choices"]["items"]["then"];
        for (index, choice) in choices.iter().enumerate() {
            if choice["settle_by"] == "experiment" {
                schema::validate(choice_shape, choice)
                    .map_err(|e| invalid(format!("open_choices[{index}]: {e}")))?;
            }
        }
    }
    if plan["playbook"] == "refactoring" && plan.get("target_shape").is_none() {
        return Err(invalid("target_shape: required for refactoring"));
    }
    let mut previous_mantra = None;
    for (index, change) in plan["changes"].as_array().into_iter().flatten().enumerate() {
        let field = |name: &str, detail: &str| invalid(format!("changes[{index}].{name}: {detail}"));
        if plan.get("schema_version").is_some() && !evidence_citation(change["evidence"].as_str().unwrap_or_default()) {
            return Err(field("evidence", "use commit:<hash>, PR #<number>, memory:<id>, or no record"));
        }
        for item in change["raw_material"].as_array().into_iter().flatten() {
            let path = Path::new(item.as_str().unwrap_or_default());
            if in_tree_file(project, path).is_none() {
                return Err(field("raw_material", "must name a file within the project"));
            }
        }
        if plan["playbook"] == "perf-issue" || change.get("mantra").is_some() {
            let mantra = change["mantra"].as_u64().ok_or_else(|| field("mantra", "required for perf-issue"))?;
            if previous_mantra.is_some_and(|earlier| mantra < earlier) {
                return Err(field("mantra order", "try cheaper mantras first"));
            }
            previous_mantra = Some(mantra);
        }
    }
    validate_citations(plan, packet)
}
