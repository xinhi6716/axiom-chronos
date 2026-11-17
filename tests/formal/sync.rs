//! Covered files, sync commits and re-sync records (SK-36, SK-49). tests/formal/sync.toml
//! holds one record per model; the sync check names each model whose covered files changed
//! after its sync commit, and validate refuses a re-sync record that breaks the outcome-set
//! or edit-scope rules of maintain-formal-verification-skill.

use std::path::Path;

pub const OUTCOMES: [&str; 4] = ["in_sync", "updated", "bug", "blocked"];
pub const VERIFICATION_DIRS: [&str; 2] = ["tests/formal/", "tools/formal/"];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub name: String,
    pub covered: Vec<String>,
    pub sync_commit: String,
    /// The sync commit before this pass, when the pass moved it.
    pub previous_sync: Option<String>,
    /// The commit that carries this re-sync pass.
    pub resync_commit: Option<String>,
    pub outcomes: Vec<String>,
    pub commits_read: Vec<String>,
    /// Property results ("holds" or "breaks") of the run of the check as it was.
    pub as_is: Vec<(String, String)>,
    /// Property results after the update.
    pub rerun: Vec<(String, String)>,
    /// Property results of the broken variant after the update.
    pub broken_rerun: Vec<(String, String)>,
    pub note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Str(String),
    List(Vec<String>),
    Bool(bool),
}

/// One `[[name]]` entry of a TOML file: its keys, and its `[name.sub]` tables in order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Table {
    pub fields: Vec<(String, Value)>,
    pub subtables: Vec<(String, Vec<(String, Value)>)>,
}

impl Table {
    pub fn str(&self, key: &str) -> Option<&str> {
        self.fields.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        })
    }

    pub fn list(&self, key: &str) -> Option<&[String]> {
        self.fields.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
            Value::List(l) => Some(l.as_slice()),
            _ => None,
        })
    }
}

/// The `[[name]]` entries of a TOML file, in the subset the formal records use: string,
/// boolean and string-array values on one line, `[[name]]` and `[name.sub]` headers, comments.
pub fn parse_tables(text: &str, name: &str) -> Result<Vec<Table>, String> {
    let _ = (text, name);
    Err("not_implemented: parse_tables".into())
}

pub fn parse(text: &str) -> Result<Vec<Record>, String> {
    let _ = text;
    Err("not_implemented: parse".into())
}

/// Covered files changed between the record's sync commit and HEAD.
pub fn stale(repo: &Path, record: &Record) -> Result<Vec<String>, String> {
    let _ = (repo, record);
    Err("not_implemented: stale".into())
}

/// Err names every model whose covered files changed after its sync commit.
pub fn check_sync(repo: &Path, records: &[Record]) -> Result<(), String> {
    let _ = (repo, records);
    Err("not_implemented: check_sync".into())
}

pub fn validate(repo: &Path, record: &Record) -> Result<(), Refusal> {
    let _ = (repo, record);
    Err(Refusal { code: "not_implemented", message: "not_implemented: validate".into() })
}
