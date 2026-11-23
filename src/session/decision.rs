use crate::{
    base::{self, Failure, Res},
    engine::pstack::{self, UnitAttrs},
    hook::context::DEFAULT_HANDOFF_TOKENS,
    orch::{
        hooks::SupervisorCtl,
        packet::{packet_for_session_at, wish_record},
    },
};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Signal {
    MalformedCall,
    ValidCall,
    McpTimeout,
    Context(u64),
    Recorded,
    Exited,
}

pub trait CoreSession {
    fn next(&mut self) -> Res<Signal>;
    fn close(self) -> Res<()>;
}

fn match_vendored_line_endings(id: &str, text: &mut String) {
    static SOURCE: std::sync::OnceLock<serde_json::Value> = std::sync::OnceLock::new();
    let source = SOURCE.get_or_init(|| {
        serde_json::from_str(include_str!("../../third_party/pstack/SOURCE.json"))
            .expect("valid vendored Pstack source manifest")
    });
    let path = format!("skills/{id}/SKILL.md");
    let Some(expected) = source["files"][&path].as_str() else {
        return;
    };
    if base::sha256_hex(text.as_bytes()) == expected {
        return;
    }
    let alternate = if text.contains("\r\n") {
        text.replace("\r\n", "\n")
    } else {
        text.replace('\n', "\r\n")
    };
    if base::sha256_hex(alternate.as_bytes()) == expected {
        *text = alternate;
    }
}

fn decision_attrs(store: &Path, goal: &base::goal::Goal) -> Res<UnitAttrs> {
    let mut attrs = UnitAttrs {
        risk: Vec::new(),
        area: goal
            .other
            .get("playbook")
            .and_then(|v| v.as_str())
            .map(str::to_owned),
        scope: Vec::new(),
        mode: goal.mode.clone().unwrap_or_else(|| "decision".into()),
        role: "core".into(),
        unattended: true,
    };
    let queue = match std::fs::read_to_string(store.join("adjudication.pending")) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(attrs),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    match queue
        .lines()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .and_then(|s| s.split_once(' '))
    {
        Some(("fix_rounds", unit))
            if store
                .join("units.tsv")
                .try_exists()
                .map_err(|e| Failure::new("io", e.to_string()))? =>
        {
            match crate::orch::unit_brief(store, unit.trim()) {
                Ok(brief) => {
                    attrs.risk.extend(brief.risk);
                    attrs.scope = brief.scope;
                }
                Err(e) if matches!(e.kind.as_str(), "no_brief" | "not_found") => {}
                Err(e) => return Err(e),
            }
        }
        Some(("stuck", module)) => {
            attrs.area = Some(module.trim().into());
            match crate::base::read_view::read_to_string(store.join("modules.md")) {
                Ok(text) => {
                    let map = crate::orch::parse_map(&text)
                        .map_err(|e| Failure::new("invalid_map", e))?;
                    if let Some(row) = map.modules.into_iter().find(|m| m.id == module.trim()) {
                        attrs.scope = row.paths;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(Failure::new("io", e.to_string())),
            }
        }
        _ => {}
    }
    Ok(attrs)
}

pub fn prepare_packet(
    store: &Path,
    repo: &Path,
    id: &str,
    select: impl Fn(&UnitAttrs) -> Vec<pstack::Selected>,
    skill: impl Fn(&str) -> Res<String>,
) -> Res<String> {
    render_packet(store, repo, Some(id), select, skill)
}

pub(crate) fn build_core_packet(store: &Path, repo: Option<&Path>, id: Option<&str>) -> Res<String> {
    let (_, goal) = wish_record(store)?;
    match repo.or_else(|| goal.cwd.as_deref().map(Path::new)) {
        Some(repo) => render_packet(store, repo, id, pstack::select, pstack::skill),
        None => crate::orch::packet::packet(store),
    }
}

fn render_packet(
    store: &Path,
    repo: &Path,
    id: Option<&str>,
    select: impl Fn(&UnitAttrs) -> Vec<pstack::Selected>,
    skill: impl Fn(&str) -> Res<String>,
) -> Res<String> {
    let (_, goal) = wish_record(store)?;
    let mut extras = super::recall::collect(store, repo, &goal.wish)?;
    if goal.other.get("playbook").and_then(|v| v.as_str()) == Some("figure-it-out") {
        extras.design = match (skill("poteto-mode"), skill("figure-it-out")) {
            (Ok(poteto), Ok(figure)) => {
                let section = poteto
                    .lines()
                    .skip_while(|l| l.trim_end() != "## Principles")
                    .skip(1)
                    .take_while(|l| !l.starts_with("## "))
                    .collect::<Vec<_>>()
                    .join("\n");
                let headings = figure
                    .lines()
                    .filter(|l| l.starts_with("## Phase "))
                    .collect::<Vec<_>>()
                    .join("\n");
                if section.trim().is_empty() || headings.is_empty() {
                    return Err(Failure::new(
                        "invalid_skill",
                        "missing Principles or FigureItOut phases",
                    ));
                }
                let section = format!("## Principles\n{}\n", section.trim_end());
                Some(format!(
                    "principles_read: {}\n{section}{headings}\n",
                    base::sha256_hex(section.as_bytes())
                ))
            }
            (Err(e), _) | (_, Err(e)) if e.kind == "unknown_skill" => {
                Some("DESIGN: skills unavailable (poteto-mode, figure-it-out)\n".into())
            }
            (Err(e), _) | (_, Err(e)) => return Err(e),
        };
    }
    let mut selected = select(&decision_attrs(store, &goal)?);
    let principles = pstack::principle_ids();
    for item in &mut selected {
        if principles.contains(&item.skill) {
            item.skill = format!("principle-{}", item.skill);
        }
        match_vendored_line_endings(&item.skill, &mut item.text);
    }
    selected.sort_by_key(|item| {
        if item.skill.starts_with("principle-") {
            0
        } else if item.skill == "show-me-your-work" {
            1
        } else {
            2
        }
    });
    let mut steer = std::collections::BTreeMap::new();
    for e in crate::orch::events::read_events(store, 0)?
        .into_iter()
        .filter(|e| e.kind == "interjection_applied")
    {
        for name in e.data["principles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str())
        {
            let leaf = format!(
                "principle-{}",
                name.strip_prefix("principle-").unwrap_or(name)
            );
            if !steer.contains_key(&leaf) {
                let mut text = skill(&leaf)?;
                match_vendored_line_endings(&leaf, &mut text);
                steer.insert(leaf, text);
            }
        }
    }
    let leaves = steer
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .chain(selected.iter().map(|s| (s.skill.as_str(), s.text.as_str())))
        .collect::<Vec<_>>();
    match id {
        Some(id) => packet_for_session_at(store, id, Some(repo), &extras, &leaves),
        None => crate::orch::packet::packet_preview(store, repo, &extras, &leaves),
    }
}

pub fn run_pending<S: CoreSession>(
    ctl: &dyn SupervisorCtl,
    store: &Path,
    repo: &Path,
    mut pending: impl FnMut() -> Res<bool>,
    mut open: impl FnMut(&str, &str) -> Res<S>,
) -> Res<()> {
    ctl.start(store, repo)?;
    while pending()? {
        let id = base::unique();
        let packet = prepare_packet(store, repo, &id, pstack::select, pstack::skill)?;
        let mut session = open(&id, &packet)?;
        let mut malformed = false;
        let outcome = loop {
            match session.next() {
                Ok(Signal::Recorded) => break Ok(true),
                Ok(Signal::McpTimeout) => break Ok(false),
                Ok(Signal::Context(tokens)) if tokens > DEFAULT_HANDOFF_TOKENS => break Ok(false),
                Ok(Signal::MalformedCall) if malformed => break Ok(false),
                Ok(Signal::MalformedCall) => malformed = true,
                Ok(Signal::ValidCall) => malformed = false,
                Ok(Signal::Context(_)) => (),
                Ok(Signal::Exited) => {
                    break Err(Failure::new(
                        "decision_interrupted",
                        "core exited before recording its decision",
                    ))
                }
                Err(error) => break Err(error),
            }
        };
        let closed = session.close();
        if outcome? {
            return closed;
        }
        closed?;
    }
    Ok(())
}
