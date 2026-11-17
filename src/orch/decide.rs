use crate::base::{self, Failure, Res};
use serde::Deserialize;
use serde_json::Value;
use std::{fs, io::Write, path::Path};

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
struct Packet {
    leaves: Vec<Leaf>,
}

#[derive(Deserialize)]
struct Leaf {
    path: String,
    sha256: String,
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
        let packet: Packet = serde_json::from_slice(&fs::read(store.join("packets").join(format!("{session}.json"))).map_err(|_| missing())?)
            .map_err(|_| missing())?;
        let digest = crate::seams::sha256_hex(&fs::read(path).map_err(io)?);
        if !packet.leaves.iter().any(|entry| entry.path == leaf && entry.sha256 == digest) {
            return Err(missing());
        }
    }
    Ok(())
}

pub fn decide(store: &Path, row: &Value) -> Res<()> {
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
        let mut file = fs::OpenOptions::new().create(true).append(true).open(store.join("decisions.tsv")).map_err(io)?;
        let mut text = String::new();
        if file.metadata().map_err(io)?.len() == 0 {
            text.push_str(HEADER);
        }
        let ts = base::now_iso();
        text.push_str(&ts);
        for value in [row.phase, row.decision, &why, row.evidence, row.result] {
            text.push('\t');
            text.push_str(&super::store::clean(value));
        }
        text.push('\n');
        file.write_all(text.as_bytes()).map_err(io)
    })
}
