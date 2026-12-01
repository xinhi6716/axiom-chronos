use crate::base::{self, Failure, Res};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, io::ErrorKind, path::Path};

const HEADER: &str = "ts\tphase\tdecision\twhy\tevidence\tresult\n";

#[derive(Deserialize)]
struct Row<'a> {
    phase: &'a str,
    decision: &'a str,
    #[serde(alias = "reason")]
    why: &'a str,
    evidence: &'a str,
    result: &'a str,
    session: Option<&'a str>,
    repo: Option<&'a Path>,
    #[serde(default, borrow)]
    principles: Vec<Citation<'a>>,
}

#[derive(Deserialize)]
struct Citation<'a> {
    id: &'a str,
    decision_changed: &'a str,
}

#[derive(Deserialize)]
#[serde(tag = "action", content = "content", rename_all = "snake_case")]
enum PlanningAction {
    Plan(String),
    Map(String),
    NewTask,
}


fn id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn io(e: std::io::Error) -> Failure {
    Failure::new("io", e.to_string())
}

fn validate_citations(store: &Path, row: &Row<'_>) -> Res<()> {
    if row.principles.is_empty() {
        return Ok(());
    }
    let cwd = std::env::current_dir().map_err(io)?;
    let root = row.repo.unwrap_or(&cwd).join("third_party/pstack");
    for citation in &row.principles {
        let name = citation.id;
        let leaf = format!("skills/{name}/SKILL.md");
        let unknown = || Failure::new("unknown_principle", format!("unknown Pstack principle {name}"));
        if !id(name) || !name.starts_with("principle-") {
            return Err(unknown());
        }
        let path = root.join(&leaf).canonicalize().map_err(|_| unknown())?;
        if !path.starts_with(root.canonicalize().map_err(io)?) {
            return Err(unknown());
        }
        if citation.decision_changed.trim().is_empty() {
            return Err(Failure::new("invalid_argument", format!("name the decision changed by {name}")));
        }
        let missing = || Failure::new("principle_not_in_session_packet", format!("principle {name} leaf and digest must appear in the deciding session's packet"));
        let session = row.session.filter(|s| id(s)).ok_or_else(missing)?;
        let packet: crate::seams::contracts::PacketManifest = serde_json::from_slice(&fs::read(store.join("packets").join(format!("{session}.json"))).map_err(|_| missing())?)
            .map_err(|_| missing())?;
        let digest = crate::seams::sha256_hex(&fs::read(path).map_err(io)?);
        if packet.version != 1 || packet.session != session || !packet.leaves.iter().any(|entry| entry.path == leaf && entry.sha256 == digest) {
            return Err(missing());
        }
    }
    Ok(())
}

pub fn decide(store: &Path, row: &Value) -> Res<()> {
    if row.get("answer").is_some() {
        return super::with_lock(store, false, || record_supervised(store, row));
    }
    decide_row(store, row, Dedupe::None).map(|_| ())
}

pub fn decide_once(store: &Path, row: &Value) -> Res<bool> {
    decide_row(store, row, Dedupe::Key)
}

/// Writes the row unless the newest row of its phase already says the same, so a phase's last
/// row always carries its latest decision, reason and evidence.
pub fn decide_changed(store: &Path, row: &Value) -> Res<bool> {
    decide_row(store, row, Dedupe::Latest)
}

fn decide_row(store: &Path, row: &Value, dedupe: Dedupe) -> Res<bool> {
    let row: Row<'_> = Row::deserialize(row)
        .map_err(|e| Failure::new("invalid_argument", format!("invalid decision row: {e}")))?;
    for (name, value) in [("phase", row.phase), ("decision", row.decision), ("why", row.why), ("evidence", row.evidence), ("result", row.result)] {
        if value.trim().is_empty() {
            return Err(Failure::new("invalid_argument", format!("missing decision {name}")));
        }
    }
    validate_citations(store, &row)?;
    let mut why = row.why.to_owned();
    for citation in &row.principles {
        why.push_str(&format!("; {}: {}", citation.id, citation.decision_changed));
    }
    super::with_lock(store, false, || {
        let ts = base::iso_ms(base::clock::now_ms(Some(store))?);
        write_row(store, &ts, [row.phase, row.decision, &why, row.evidence, row.result], dedupe)
    })
}

fn record_supervised(store: &Path, row: &Value) -> Res<()> {
    let invalid = |message| Failure::new("invalid_decision", message);
    let ticket = row["id"].as_str().filter(|id| !id.trim().is_empty())
        .ok_or_else(|| invalid("supervisor answer requires a ticket ID"))?;
    if row["role"] != "core" || !row["unit"].is_null() {
        return Err(invalid("only wish-level core answers have a decision log application"));
    }
    let field = |name: &str| {
        row["answer"][name].as_str().filter(|text| !text.trim().is_empty())
            .ok_or_else(|| Failure::new("invalid_decision", format!("missing answer {name}")))
    };
    let decision = field("decision")?;
    let why = field("reason")?;
    let events = super::events::read_events(store, 0)?;
    let find = |kind, status| {
        events.iter().find(|event| {
            event.kind == kind && event.unit.is_none() && event.data["id"] == ticket
                && event.data["role"] == "core" && event.data["status"] == status
        })
    };
    let claim = find("supervisor_decision", json!("STARTED"))
        .ok_or_else(|| invalid("no matching supervisor claim"))?;
    let result = find("supervisor_decision", json!("RESULT"))
        .filter(|event| event.seq > claim.seq && event.data["detail"]["row"] == *row)
        .ok_or_else(|| invalid("no matching persisted supervisor result"))?;
    let resolved = events.iter().find(|event| {
        event.kind == "decision_resolved" && event.data["id"] == ticket
    });
    if resolved.is_some_and(|event| event.data["result_seq"] != result.seq) {
        return Err(invalid("ticket was resolved by a different decision"));
    }
    let answer = &row["answer"];
    let action = (answer.get("action").is_some() || answer.get("content").is_some()).then(|| {
        PlanningAction::deserialize(answer)
            .map_err(|error| Failure::new("invalid_decision", error.to_string()))
    }).transpose()?;
    let phase = match &action {
        Some(PlanningAction::Plan(_)) => "plan",
        Some(PlanningAction::Map(_)) => "map",
        Some(PlanningAction::NewTask) | None => "core",
    };
    if let (None, Some(action)) = (resolved, action) {
        apply_planning(store, row, action)?;
    }
    let evidence = format!("events.jsonl#{}", result.seq);
    write_row(store, &result.ts, [phase, decision, why, &evidence, "recorded"], Dedupe::Exact)?;
    if resolved.is_none() {
        super::events::append_event(store, "decision_resolved", None, None,
            json!({"id":ticket,"role":"core","result_seq":result.seq}))?;
    }
    Ok(())
}

fn apply_planning(store: &Path, row: &Value, action: PlanningAction) -> Res<()> {
    let plan_path = store.join("astra/plan-final.md");
    let (path, text) = match action {
        PlanningAction::NewTask => return Ok(()),
        PlanningAction::Plan(text) => (plan_path, text),
        PlanningAction::Map(text) => {
            let repo = row["repo"].as_str().map(Path::new).filter(|p| p.is_dir())
                .ok_or_else(|| Failure::new("invalid_decision", "typed map requires its supervised repo"))?;
            let plan = fs::read_to_string(plan_path).map_err(io)?;
            let problems = super::lint_map(&text, Some(&plan), Some(repo));
            if let Some(problem) = problems.first() {
                return Err(Failure::new("invalid_map", problem.message.clone()));
            }
            let map = super::parse_map(&text).map_err(|why| Failure::new("invalid_map", why))?;
            if !matches!(map.modules.as_slice(), [module]
                if matches!(module.paths.as_slice(), [path] if !path.ends_with('/')))
            {
                let active = crate::seams::arena_record::active(store, base::arena::MAP_SUBJECT)?;
                base::arena::require_map(active.as_ref())?;
            }
            (store.join("modules.md"), text)
        }
    };
    if text.trim().is_empty() {
        return Err(Failure::new("invalid_decision", "planning content must not be empty"));
    }
    match fs::read(&path) {
        Ok(previous) if previous == text.as_bytes() => Ok(()),
        Ok(_) => Err(Failure::new("conflict", "planning artifact already exists")),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(io)?;
            }
            base::atomic_write(&path, text.as_bytes()).map_err(io)
        }
        Err(error) => Err(io(error)),
    }
}

#[derive(Clone, Copy)]
enum Dedupe {
    None,
    Exact,
    Key,
    Latest,
}

fn write_row(
    store: &Path,
    ts: &str,
    fields: [&str; 5],
    dedupe: Dedupe,
) -> Res<bool> {
    let path = store.join("decisions.tsv");
    let mut log = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == ErrorKind::NotFound => String::new(),
        Err(err) => return Err(io(err)),
    };
    if log.is_empty() {
        log.push_str(HEADER);
    } else if !log.ends_with('\n') {
        return Err(Failure::new("invalid_decision_log", "incomplete decisions.tsv row"));
    }
    let mut line = ts.to_owned();
    for value in fields {
        line.push('\t');
        line.push_str(&super::store::clean(value));
    }
    let duplicate = match dedupe {
        Dedupe::None => false,
        Dedupe::Exact => log.lines().any(|existing| existing == line),
        Dedupe::Key => {
            let key = [fields[0], fields[1], fields[3]].map(super::store::clean);
            log.lines().skip(1).any(|existing| {
                let mut row = existing.split('\t');
                row.nth(1) == Some(key[0].as_str())
                    && row.next() == Some(key[1].as_str())
                    && row.nth(1) == Some(key[2].as_str())
            })
        }
        Dedupe::Latest => {
            let phase = super::store::clean(fields[0]);
            let newest = log
                .lines()
                .skip(1)
                .filter(|existing| existing.split('\t').nth(1) == Some(phase.as_str()))
                .last();
            newest.is_some_and(|newest| {
                let said = fields[1..4].iter().map(|field| super::store::clean(field));
                newest.split('\t').skip(2).take(3).eq(said)
            })
        }
    };
    if duplicate {
        return Ok(false);
    }
    log.push_str(&line);
    log.push('\n');
    base::atomic_write(&path, log.as_bytes()).map_err(io)?;
    Ok(true)
}
