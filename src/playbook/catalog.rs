use super::{parse, source, Playbook, PLAYBOOKS};
use crate::base::{Failure, Res};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

const CATALOG: &str = include_str!("../../engine/playbooks.toml");

#[derive(Debug)]
pub struct Step {
    pub id: &'static str,
    pub gate: &'static str,
    pub text: &'static str,
}

#[derive(Debug)]
pub struct Entry {
    pub playbook: Playbook,
    pub source: &'static str,
    pub mode: &'static str,
    pub steps: Vec<Step>,
    pub answer_schema: Option<&'static str>,
    pub reply: Option<&'static str>,
    pub(crate) fields: Vec<&'static str>,
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_playbook_catalog", message)
}

type Table = BTreeMap<&'static str, &'static str>;

fn string(raw: &str) -> Option<&str> {
    let inner = raw.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.is_empty() && !inner.contains(['"', '\\'])).then_some(inner)
}

fn list(table: &Table, key: &str) -> Res<Vec<&'static str>> {
    let raw = table
        .get(key)
        .ok_or_else(|| invalid(format!("missing {key}")))?;
    let body = raw
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .ok_or_else(|| invalid(format!("{key} must be a string array")))?;
    if body.trim().is_empty() {
        return Ok(vec![]);
    }
    body.split(',')
        .map(|item| string(item.trim()).ok_or_else(|| invalid(format!("bad {key} item: {item}"))))
        .collect()
}

fn numbered(line: &str) -> bool {
    line.split_once(". ")
        .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn todos(p: Playbook, doc: &str) -> Vec<&str> {
    doc.lines()
        .filter(|l| match p {
            Playbook::Babysit => l.starts_with("- "),
            Playbook::OpeningAPr => {
                !l.trim().is_empty() && !l.starts_with('#') && !l.starts_with("Invoked ")
            }
            Playbook::FigureItOut => l.starts_with("Open a todolist") || l.starts_with("## Phase "),
            _ => numbered(l),
        })
        .collect()
}

fn load_catalog(catalog: &'static str) -> Res<Catalog> {
    let mut tables = Vec::<Table>::new();
    for line in catalog
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        if line == "[[playbook]]" {
            tables.push(Table::new());
        } else {
            let (key, value) = line.split_once('=').ok_or_else(|| invalid(line))?;
            let key = key.trim();
            let table = tables.last_mut().ok_or_else(|| invalid(line))?;
            if !matches!(
                key,
                "id" | "mode" | "source" | "steps" | "answer_schema" | "reply" | "reply_sha256"
            ) || table.insert(key, value.trim()).is_some()
            {
                return Err(invalid(line));
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut loaded = Catalog { entries: Vec::new(), broken: Vec::new() };
    for table in tables {
        let id = table.get("id").and_then(|v| string(v)).ok_or_else(|| invalid("missing id"))?;
        let playbook = parse(id).ok_or_else(|| invalid(format!("unknown ID {id}")))?;
        if !seen.insert(id) {
            return Err(invalid(format!("duplicate ID {id}")));
        }
        match load_entry(&table, id, playbook) {
            Ok(entry) => loaded.entries.push(entry),
            Err(failure) => loaded.broken.push((playbook, failure)),
        }
    }
    if seen.len() != PLAYBOOKS.len() {
        return Err(invalid("catalog must cover every playbook"));
    }
    Ok(loaded)
}

fn load_entry(table: &Table, id: &'static str, playbook: Playbook) -> Res<Entry> {
    let value = |key| table.get(key).and_then(|v| string(v));
    let mode = value("mode")
        .filter(|m| matches!(*m, "answer" | "change" | "review"))
        .ok_or_else(|| invalid(format!("invalid mode for {id}")))?;
    let answer_schema = value("answer_schema");
    if (mode == "answer") != matches!(answer_schema, Some("investigation" | "forensics")) {
        return Err(invalid(format!("answer schema mismatch for {id}")));
    }
    let (source, doc) = source(playbook);
    let relative = source
        .strip_prefix("third_party/pstack/skills/poteto-mode/playbooks/")
        .or_else(|| source.strip_prefix("third_party/pstack/skills/"));
    if relative != value("source") {
        return Err(invalid(format!(
            "{id}: source does not match the vendored path"
        )));
    }
    let text = todos(playbook, doc);
    let specs = list(table, "steps")?;
    if text.is_empty() || text.len() != specs.len() {
        return Err(invalid(format!(
            "{id}: {} configured steps for {} vendored steps",
            specs.len(),
            text.len()
        )));
    }
    let mut step_ids = BTreeSet::new();
    let mut steps = Vec::new();
    for (spec, text) in specs.into_iter().zip(text) {
        let (step, gate) = spec
            .split_once(':')
            .ok_or_else(|| invalid(format!("{id}: {spec}")))?;
        if step.is_empty() || gate.is_empty() || !step_ids.insert(step) {
            return Err(invalid(format!("{id}: {spec}")));
        }
        steps.push(Step {
            id: step,
            gate,
            text,
        });
    }
    let reply = doc.lines().find_map(|l| l.strip_prefix("**Reply:** "));
    let reply_sha256 = reply.map(|l| format!("{:x}", Sha256::digest(l.as_bytes())));
    if reply_sha256.as_deref() != value("reply_sha256") {
        return Err(invalid(format!(
            "{id}: update the reply fields against the changed upstream Reply line"
        )));
    }
    let fields = list(table, "reply")?;
    if reply.is_some() == fields.is_empty()
        || fields.iter().collect::<BTreeSet<_>>().len() != fields.len()
    {
        return Err(invalid(format!("invalid Reply fields for {id}")));
    }
    Ok(Entry {
        playbook,
        source,
        mode,
        steps,
        answer_schema,
        reply,
        fields,
    })
}

pub(super) struct Catalog {
    entries: Vec<Entry>,
    broken: Vec<(Playbook, Failure)>,
}

fn loaded() -> Res<&'static Catalog> {
    #[cfg(test)]
    if let Some(result) = tests::installed() {
        return result;
    }
    static CACHE: OnceLock<Res<Catalog>> = OnceLock::new();
    CACHE
        .get_or_init(|| load_catalog(CATALOG))
        .as_ref()
        .map_err(Clone::clone)
}

/// Every playbook whose vendored text parses. A playbook that does not parse is left out here
/// and fails explicitly through its own entry.
pub fn catalog() -> Res<&'static [Entry]> {
    loaded().map(|catalog| catalog.entries.as_slice())
}

pub(super) fn entry(playbook: Playbook) -> Res<&'static Entry> {
    let catalog = loaded()?;
    if let Some((_, failure)) = catalog.broken.iter().find(|(p, _)| *p == playbook) {
        return Err(failure.clone());
    }
    catalog
        .entries
        .iter()
        .find(|e| e.playbook == playbook)
        .ok_or_else(|| invalid(super::id(playbook)))
}

pub fn reply_fields(p: Playbook) -> Res<Vec<&'static str>> {
    entry(p).map(|e| e.fields.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playbook::{check_reply, check_step, effective_mode};
    use std::cell::RefCell;
    use std::panic::{catch_unwind, AssertUnwindSafe};

    thread_local! {
        static INSTALLED: RefCell<Option<Res<&'static Catalog>>> = const { RefCell::new(None) };
    }

    pub(super) fn installed() -> Option<Res<&'static Catalog>> {
        INSTALLED.with(|slot| slot.borrow().clone())
    }

    fn corrupted() -> Res<&'static Catalog> {
        let text: &'static str = Box::leak(
            CATALOG
                .replacen("reply_sha256 = \"", "reply_sha256 = \"00\"\nreply_sha256 = \"", 1)
                .into_boxed_str(),
        );
        load_catalog(text).map(|catalog| &*Box::leak(Box::new(catalog)))
    }

    const BABYSIT_BULLETS: &str = "### Babysit\r\n\r\n**You own the merge frontier.**\r\n\r\n- Declare the mode.\r\n- Use `gh` by default.\r\n- Never rebase.\r\n- Order: conflicts, threads, CI.\r\n- Triage Bugbot skeptically.\r\n- Owner approval is a wait.\r\n";
    const OPENING_PARAGRAPHS: &str = "### Opening a PR\r\n\r\nInvoked at the end of every other playbook.\r\n\r\nWork from a git worktree off trunk.\r\n\r\nTitle: `type(scope): subject`.\r\n\r\nStack follow-ups by base branch.\r\n";

    #[test]
    fn babysit_bullets_and_opening_a_pr_paragraphs_are_steps() {
        assert_eq!(
            todos(Playbook::Babysit, BABYSIT_BULLETS),
            [
                "- Declare the mode.",
                "- Use `gh` by default.",
                "- Never rebase.",
                "- Order: conflicts, threads, CI.",
                "- Triage Bugbot skeptically.",
                "- Owner approval is a wait.",
            ],
            "Babysit's 0.15.48 steps are its bullets"
        );
        assert_eq!(
            todos(Playbook::OpeningAPr, OPENING_PARAGRAPHS),
            [
                "Work from a git worktree off trunk.",
                "Title: `type(scope): subject`.",
                "Stack follow-ups by base branch.",
            ],
            "Opening a PR's 0.15.48 steps are its paragraphs after the lead line"
        );
    }

    #[test]
    fn one_unparseable_playbook_leaves_the_others_in_the_catalog() {
        let text: &'static str = Box::leak(
            CATALOG
                .replacen(
                    "steps = [\"reproduce:red\"",
                    "steps = [\"extra:journal\", \"reproduce:red\"",
                    1,
                )
                .into_boxed_str(),
        );
        assert_ne!(text, CATALOG, "the fixture must damage bug-fix");
        let loaded = load_catalog(text);
        assert!(
            loaded.is_ok(),
            "one playbook's step mismatch must not fail the whole catalog: {:?}",
            loaded.as_ref().err()
        );
        let loaded = loaded.unwrap();
        assert!(
            loaded.entries.iter().all(|entry| entry.playbook != Playbook::BugFix),
            "the damaged playbook is not served"
        );
        assert_eq!(loaded.entries.len() + 1, PLAYBOOKS.len(), "every other playbook is served");
        assert!(
            loaded.broken.iter().any(|(playbook, failure)| *playbook == Playbook::BugFix
                && failure.kind == "invalid_playbook_catalog"
                && failure.message.contains("bug-fix")),
            "the damaged playbook fails explicitly and names itself"
        );
    }

    #[test]
    fn goal_close_propagates_a_broken_entry_and_skips_only_unknown_ids() {
        let text: &'static str = Box::leak(
            CATALOG
                .replacen("steps = [\"reproduce:red\"", "steps = [\"extra:journal\", \"reproduce:red\"", 1)
                .into_boxed_str(),
        );
        let broken = load_catalog(text).map(|catalog| &*Box::leak(Box::new(catalog)));
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(home.path().join("goals")).unwrap();
        let goal = |playbook: &str| {
            serde_json::json!({"wish":"fix the counter","cwd":home.path(),"status":"active","amendments":[],
                "project":"repo","wish_id":"w-0000000000001-00000a","playbook":playbook,"playbook_steps":1})
                .to_string()
        };
        std::fs::write(home.path().join("goals/broken.json"), goal("bug-fix")).unwrap();
        std::fs::write(home.path().join("goals/removed.json"), goal("orchestrate")).unwrap();
        INSTALLED.with(|slot| *slot.borrow_mut() = Some(broken));
        let refused = crate::goal::set_status(home.path(), "broken", "done", None);
        let removed = crate::goal::set_status(home.path(), "removed", "done", None);
        INSTALLED.with(|slot| *slot.borrow_mut() = None);
        assert_eq!(
            refused.err().map(|e| e.kind).as_deref(),
            Some("invalid_playbook_catalog"),
            "a known playbook whose entry is broken fails the close explicitly instead of skipping the gate"
        );
        assert_eq!(crate::goal::load(home.path(), "broken").unwrap().unwrap().status, "active");
        assert!(removed.is_ok(), "an unknown playbook id closes as before: {removed:?}");
    }

    #[test]
    fn corrupt_catalog_is_an_explicit_failure_for_reply_fields_and_mode() {
        let store = tempfile::tempdir().unwrap();
        std::fs::write(store.path().join("goal.json"), r#"{"playbook":"babysit"}"#).unwrap();
        let bad = corrupted();
        assert!(bad.is_err(), "the fixture must be a failing catalog");
        INSTALLED.with(|slot| *slot.borrow_mut() = Some(bad));
        let fields = crate::playbook::try_reply_fields(Playbook::AuthoringASkill);
        let mode = effective_mode(Playbook::BugFix, "change", "fix the counter");
        let reply = check_reply(store.path());
        let step = check_step(store.path(), "dispatch");
        let bare = catch_unwind(AssertUnwindSafe(|| {
            crate::playbook::reply_fields(Playbook::AuthoringASkill)
        }));
        INSTALLED.with(|slot| *slot.borrow_mut() = None);
        assert_eq!(
            fields.err().map(|e| e.kind).as_deref(),
            Some("invalid_playbook_catalog"),
            "reply fields propagate a catalog failure instead of an empty contract"
        );
        assert_eq!(
            mode.err().map(|e| e.kind).as_deref(),
            Some("invalid_playbook_catalog"),
            "effective mode propagates a catalog failure instead of answer"
        );
        assert!(
            bare.is_err(),
            "the infallible reply_fields must not return an empty list for a bad catalog"
        );
        for gate in [reply, step] {
            assert_eq!(gate.as_ref().err().map(|e| e.kind.as_str()), Some("invalid_playbook_catalog"),
                "a damaged catalog reaches the caller even on a playbook with no reply fields: {gate:?}");
        }
    }
}
