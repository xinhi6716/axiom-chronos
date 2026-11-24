use crate::engine::{self, pstack};
use serde_json::{json, Value};

pub(super) fn load(
    agent: &str,
    mode: Option<&str>,
    unattended: bool,
) -> Result<Option<String>, String> {
    let role = match agent {
        "chronos:dispatcher" | "chronos:architect" | "chronos:astra" => "coordinator",
        "chronos:reviewer" | "chronos:pm-qa" | "chronos:critic" => "verifier",
        "chronos:memory-keeper" | "chronos:narrator" => "gardener",
        _ => return Ok(None),
    };
    let dispatch = engine::FILES
        .iter()
        .find(|(path, _)| *path == "DISPATCH.md")
        .map(|(_, text)| *text)
        .ok_or("The dispatch contract is not installed.")?;
    let mut contract = format!("<chronos-contract>\n{dispatch}");
    let skill = pstack::skill("poteto-mode").map_err(|e| e.message)?;
    let role_text = pstack::role(role).map_err(|e| e.message)?;
    if skill.trim().is_empty() || role_text.trim().is_empty() {
        return Err("The selected Pstack contract is empty.".into());
    }
    contract.push('\n');
    contract.push_str(&skill);
    contract.push('\n');
    contract.push_str(&role_text);
    contract.push('\n');
    contract.push_str(&pstack::worker_rules().map_err(|e| e.message)?);
    let attrs = pstack::UnitAttrs {
        risk: Vec::new(),
        area: None,
        scope: Vec::new(),
        mode: mode.unwrap_or_default().into(),
        role: agent.trim_start_matches("chronos:").into(),
        unattended,
    };
    for selected in pstack::select(&attrs) {
        if selected.skill != "poteto-mode" {
            contract.push('\n');
            contract.push_str(&selected.text);
        }
    }
    Ok(Some(contract + "\n</chronos-contract>"))
}

pub(super) fn prepend(mut input: Value, block: String) -> Option<Value> {
    let prompt = input
        .get("prompt")?
        .as_str()
        .filter(|prompt| !prompt.trim().is_empty())?;
    input["prompt"] = json!(format!("{block}\n\n{prompt}"));
    Some(input)
}
