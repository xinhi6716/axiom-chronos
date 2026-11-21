use super::{
    manifest::{self, Artifact, Format, Located, Role},
    read::{self, Limits, SourceVersion},
};
use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Read};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap},
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
};

// `read_rows` returns maps, so retain the order of JSON object keys separately.
struct OrderedKeys(Vec<String>);
impl<'de> Deserialize<'de> for OrderedKeys {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = OrderedKeys;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                let mut keys = Vec::new();
                while let Some(k) = map.next_key::<String>()? {
                    map.next_value::<serde::de::IgnoredAny>()?;
                    keys.push(k);
                }
                Ok(OrderedKeys(keys))
            }
        }
        d.deserialize_map(Visitor)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Op {
    Eq(String),
    Contains(String),
    In(Vec<String>),
    Empty,
    NotEmpty,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Filter {
    pub column: String,
    pub op: Op,
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Sort {
    pub column: String,
    pub descending: bool,
}
fn default_limit() -> usize {
    50
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Query {
    pub artifact: String,
    #[serde(default)]
    pub filters: Vec<Filter>,
    #[serde(default)]
    pub sort: Option<Sort>,
    #[serde(default)]
    pub offset: usize,
    #[serde(default = "default_limit")]
    pub limit: usize,
}
impl Default for Query {
    fn default() -> Self {
        Self {
            artifact: String::new(),
            filters: Vec::new(),
            sort: None,
            offset: 0,
            limit: 50,
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct QueryPage {
    pub rows: Vec<u32>,
    pub total: usize,
    pub offset: usize,
    pub generation: u64,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArtifactStatus {
    Ready(SourceVersion),
    Missing,
    Corrupt(String),
    NotTabular,
}
struct TableRow {
    number: u64,
    fields: Vec<String>,
    key: String,
}
struct Table {
    columns: HashMap<String, usize>,
    rows: Vec<TableRow>,
    keys: HashMap<String, u32>,
}
#[derive(Clone)]
struct Entry {
    status: ArtifactStatus,
    version: Option<SourceVersion>,
    table: Option<Arc<Table>>,
}
pub struct RowRef<'a> {
    artifact: &'a str,
    table: &'a Table,
    row: &'a TableRow,
}
impl RowRef<'_> {
    pub fn get(&self, canonical: &str) -> &str {
        self.table
            .columns
            .get(canonical)
            .and_then(|&i| self.row.fields.get(i))
            .map(String::as_str)
            .unwrap_or("")
    }
    pub fn number(&self) -> u64 {
        self.row.number
    }
    pub fn key(&self) -> &str {
        &self.row.key
    }
    pub fn record_id(&self) -> String {
        manifest::record_id(self.artifact, self.key())
    }
}
pub struct Index {
    located: Arc<Located>,
    limits: Limits,
    generation: u64,
    entries: HashMap<String, Entry>,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RefreshReport {
    pub reparsed: Vec<String>,
    pub reused: Vec<String>,
}
fn failure_entry(e: Failure, version: Option<SourceVersion>) -> Entry {
    Entry {
        status: if e.kind == "missing_artifact" {
            ArtifactStatus::Missing
        } else {
            ArtifactStatus::Corrupt(e.message)
        },
        version,
        table: None,
    }
}
fn key(role: &Role, table: &Table, fields: &[String], number: u64) -> String {
    let get = |name: &str| {
        table
            .columns
            .get(name)
            .and_then(|&i| fields.get(i))
            .map(String::as_str)
            .unwrap_or("")
    };
    match role {
        Role::Inventory => get("path").into(),
        Role::Screening => get("sha256").into(),
        Role::Evidence => get("evidence_id").into(),
        Role::Measurements | Role::RawMeasurements => get("row_id").into(),
        Role::Aliases => format!("{}|{}", get("category"), get("alias")),
        _ => number.to_string(),
    }
}
fn push_row(table: &mut Table, role: &Role, number: u64, fields: Vec<String>) -> Res<()> {
    let k = key(role, table, &fields, number);
    let index = u32::try_from(table.rows.len())
        .map_err(|_| Failure::new("oversized_record", "too many rows"))?;
    if table.keys.contains_key(&k)
        && matches!(
            role,
            Role::Inventory | Role::Evidence | Role::Measurements | Role::RawMeasurements
        )
    {
        return Err(Failure::new(
            "corrupt_artifact",
            format!("duplicate key: {k}"),
        ));
    }
    table.keys.entry(k.clone()).or_insert(index);
    table.rows.push(TableRow {
        number,
        fields,
        key: k,
    });
    Ok(())
}
fn parse(l: &Located, a: &Artifact, lim: &Limits, version: SourceVersion) -> Entry {
    let result = (|| -> Res<Table> {
        if lim.max_page_rows == 0 {
            return Err(Failure::new(
                "invalid_argument",
                "max_page_rows must be positive",
            ));
        }
        let path = l.artifact_path(a)?;
        let file = std::fs::File::open(&path).map_err(|e| Failure::new("io", e.to_string()))?;
        let mut table = Table {
            columns: HashMap::new(),
            rows: Vec::new(),
            keys: HashMap::new(),
        };
        if a.format == Format::Csv {
            let mut csv = read::CsvReader::new(BufReader::new(file), lim.clone());
            let header = csv.next_record()?.unwrap_or_default();
            // Reproduce the map construction and ordered remapping in read_rows once,
            // including duplicate headers and mappings that overwrite or chain.
            let mut mapping: BTreeMap<String, usize> = header
                .into_iter()
                .enumerate()
                .map(|(i, name)| (name, i))
                .collect();
            for (canonical, actual) in &a.columns {
                if let Some(i) = mapping.remove(actual) {
                    mapping.insert(canonical.clone(), i);
                }
            }
            let mut positions = Vec::with_capacity(mapping.len());
            for (name, position) in mapping {
                table.columns.insert(name, positions.len());
                positions.push(position);
            }
            let identity = positions.iter().enumerate().all(|(i, &p)| i == p);
            let mut number = 0;
            while let Some(mut record) = csv.next_record()? {
                number += 1;
                let fields = if identity {
                    record.truncate(positions.len());
                    record.resize_with(positions.len(), String::new);
                    record
                } else {
                    positions
                        .iter()
                        .map(|&i| record.get_mut(i).map(std::mem::take).unwrap_or_default())
                        .collect()
                };
                push_row(&mut table, &a.role, number, fields)?;
            }
            if table.rows.is_empty() {
                table.columns.clear();
            }
        } else {
            let mut reader = BufReader::new(file);
            let mut line = Vec::new();
            let mut number = 0u64;
            loop {
                line.clear();
                let count = (&mut reader)
                    .take(lim.max_record_bytes as u64 + 1)
                    .read_until(b'\n', &mut line)
                    .map_err(|e| Failure::new("io", e.to_string()))?;
                if count == 0 {
                    break;
                }
                number += 1;
                if count > lim.max_record_bytes {
                    return Err(Failure::new(
                        "oversized_record",
                        format!("JSONL line {number}"),
                    ));
                }
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                let mut fields: serde_json::Map<String, serde_json::Value> =
                    serde_json::from_slice(&line).map_err(|e| {
                        Failure::new("corrupt_artifact", format!("JSONL line {number}: {e}"))
                    })?;
                for (canonical, actual) in &a.columns {
                    if let Some(v) = fields.remove(actual) {
                        fields.insert(canonical.clone(), v);
                    }
                }
                let keys: OrderedKeys = serde_json::from_slice(&line)
                    .map_err(|e| Failure::new("corrupt_artifact", e.to_string()))?;
                for name in keys.0 {
                    let canonical = a
                        .columns
                        .iter()
                        .find_map(|(c, actual)| (actual == &name).then_some(c))
                        .unwrap_or(&name);
                    if fields.contains_key(canonical) && !table.columns.contains_key(canonical) {
                        table.columns.insert(canonical.clone(), table.columns.len());
                    }
                }
                for name in fields.keys() {
                    if !table.columns.contains_key(name) {
                        table.columns.insert(name.clone(), table.columns.len());
                    }
                }
                let mut values = vec![String::new(); table.columns.len()];
                for (name, value) in fields {
                    values[table.columns[&name]] = match value {
                        serde_json::Value::String(s) => s,
                        serde_json::Value::Null => String::new(),
                        value => value.to_string(),
                    };
                }
                push_row(&mut table, &a.role, number, values)?;
            }
        }
        let current = read::version(&path)?;
        if current.bytes != version.bytes || current.modified_ns != version.modified_ns {
            return Err(Failure::new(
                "stale_cursor",
                "source changed during indexing",
            ));
        }
        Ok(table)
    })();
    match result {
        Ok(table) => Entry {
            status: ArtifactStatus::Ready(version.clone()),
            version: Some(version),
            table: Some(Arc::new(table)),
        },
        Err(e) => failure_entry(e, Some(version)),
    }
}

fn inspect(l: &Located, a: &Artifact) -> Res<SourceVersion> {
    let path = l.artifact_path(a)?;
    let mut v = read::version(&path)?;
    v.sha256 = Some(read::hash_file(&path)?);
    Ok(v)
}
fn parsed(l: &Located, a: &Artifact, lim: &Limits, version: SourceVersion) -> Entry {
    if a.sha256
        .as_ref()
        .is_some_and(|pin| !pin.eq_ignore_ascii_case(version.sha256.as_deref().unwrap_or("")))
    {
        return failure_entry(
            Failure::new("corrupt_artifact", format!("sha256 mismatch: {}", a.id)),
            Some(version),
        );
    }
    parse(l, a, lim, version)
}
impl Index {
    pub fn build(l: Arc<Located>, lim: Limits, progress: &dyn Fn(usize, usize)) -> Res<Self> {
        let total = l.manifest.artifacts.len();
        let mut entries = HashMap::new();
        progress(0, total);
        for (n, a) in l.manifest.artifacts.iter().enumerate() {
            let entry = if matches!(a.format, Format::Json | Format::Text) {
                Entry {
                    status: ArtifactStatus::NotTabular,
                    version: None,
                    table: None,
                }
            } else {
                match inspect(&l, a) {
                    Ok(v) => parsed(&l, a, &lim, v),
                    Err(e) => failure_entry(e, None),
                }
            };
            entries.insert(a.id.clone(), entry);
            progress(n + 1, total);
        }
        Ok(Self {
            located: l,
            limits: lim,
            generation: 1,
            entries,
        })
    }
    pub fn refresh(&self) -> Res<(Self, RefreshReport)> {
        let mut entries = HashMap::new();
        let mut report = RefreshReport::default();
        let mut changed = false;
        for a in &self.located.manifest.artifacts {
            let old = &self.entries[&a.id];
            let entry = if matches!(old.status, ArtifactStatus::NotTabular) {
                old.clone()
            } else {
                let path = self.located.artifact_path(a);
                let v = path.and_then(|p| read::version(&p).map(|v| (p, v)));
                match v {
                    Err(e) => {
                        let new = failure_entry(e, None);
                        if new.status != old.status {
                            changed = true;
                        }
                        new
                    }
                    Ok((path, mut v)) => {
                        let same_meta = old
                            .version
                            .as_ref()
                            .is_some_and(|x| x.bytes == v.bytes && x.modified_ns == v.modified_ns);
                        if same_meta && matches!(old.status, ArtifactStatus::Ready(_)) {
                            report.reused.push(a.id.clone());
                            old.clone()
                        } else {
                            match read::hash_file(&path) {
                                Err(e) => {
                                    let new = failure_entry(e, Some(v));
                                    if new.status != old.status {
                                        changed = true;
                                    }
                                    new
                                }
                                Ok(hash) => {
                                    v.sha256 = Some(hash);
                                    let same_hash =
                                        old.version.as_ref().and_then(|x| x.sha256.as_ref())
                                            == v.sha256.as_ref();
                                    if same_hash && matches!(old.status, ArtifactStatus::Ready(_)) {
                                        report.reused.push(a.id.clone());
                                        Entry {
                                            status: ArtifactStatus::Ready(v.clone()),
                                            version: Some(v),
                                            table: old.table.clone(),
                                        }
                                    } else if same_hash
                                        && same_meta
                                        && matches!(old.status, ArtifactStatus::Corrupt(_))
                                    {
                                        let new = parsed(&self.located, a, &self.limits, v);
                                        if new.status != old.status {
                                            changed = true;
                                        }
                                        new
                                    } else {
                                        report.reparsed.push(a.id.clone());
                                        changed = true;
                                        parsed(&self.located, a, &self.limits, v)
                                    }
                                }
                            }
                        }
                    }
                }
            };
            entries.insert(a.id.clone(), entry);
        }
        Ok((
            Self {
                located: self.located.clone(),
                limits: self.limits.clone(),
                generation: self.generation + u64::from(changed),
                entries,
            },
            report,
        ))
    }
    pub fn located(&self) -> &Arc<Located> {
        &self.located
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn status(&self, id: &str) -> ArtifactStatus {
        self.entries
            .get(id)
            .map(|e| e.status.clone())
            .unwrap_or(ArtifactStatus::Missing)
    }
    pub fn len(&self, id: &str) -> usize {
        self.entries
            .get(id)
            .and_then(|e| e.table.as_ref())
            .map_or(0, |t| t.rows.len())
    }
    pub fn row(&self, id: &str, i: u32) -> Option<RowRef<'_>> {
        let (id, e) = self.entries.get_key_value(id)?;
        let table = e.table.as_deref()?;
        Some(RowRef {
            artifact: id,
            table,
            row: table.rows.get(i as usize)?,
        })
    }
    pub fn find(&self, id: &str, key: &str) -> Option<u32> {
        self.entries.get(id)?.table.as_ref()?.keys.get(key).copied()
    }
    pub fn query(&self, q: &Query) -> Res<QueryPage> {
        let entry = self.entries.get(&q.artifact).ok_or_else(|| {
            Failure::new(
                "missing_artifact",
                format!("artifact {} missing", q.artifact),
            )
        })?;
        let table = entry
            .table
            .as_ref()
            .ok_or_else(|| Failure::new("unavailable", format!("{:?}", entry.status)))?;
        let filters: Vec<_> = q
            .filters
            .iter()
            .map(|f| {
                (
                    table.columns.get(&f.column).copied(),
                    &f.op,
                    match &f.op {
                        Op::Contains(s) => Some(s.to_lowercase()),
                        _ => None,
                    },
                )
            })
            .collect();
        fn val(row: &TableRow, col: Option<usize>) -> &str {
            col.and_then(|i| row.fields.get(i))
                .map(String::as_str)
                .unwrap_or("")
        }
        let mut rows: Vec<u32> = table
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                filters.iter().all(|(col, op, needle)| {
                    let v = val(row, *col);
                    match op {
                        Op::Eq(s) => col.is_some() && v == s,
                        Op::In(xs) => col.is_some() && xs.iter().any(|x| v == x),
                        Op::Contains(_) => {
                            col.is_some() && v.to_lowercase().contains(needle.as_deref().unwrap())
                        }
                        Op::Empty => v.trim().is_empty(),
                        Op::NotEmpty => !v.trim().is_empty(),
                    }
                })
            })
            .map(|(i, _)| i as u32)
            .collect();
        if let Some(sort) = &q.sort {
            enum SortKey {
                Number(f64),
                Text(String),
                Empty,
            }
            let col = table.columns.get(&sort.column).copied();
            let mut keyed: Vec<_> = rows
                .into_iter()
                .map(|row| {
                    let value = val(&table.rows[row as usize], col);
                    let key = if value.trim().is_empty() {
                        SortKey::Empty
                    } else if let Ok(n) = value.parse::<f64>() {
                        if n.is_finite() {
                            SortKey::Number(n)
                        } else {
                            SortKey::Text(value.to_lowercase())
                        }
                    } else {
                        SortKey::Text(value.to_lowercase())
                    };
                    (row, key)
                })
                .collect();
            keyed.sort_by(|(_, a), (_, b)| {
                let order = match (a, b) {
                    (SortKey::Empty, SortKey::Empty) => return Ordering::Equal,
                    (SortKey::Empty, _) => return Ordering::Greater,
                    (_, SortKey::Empty) => return Ordering::Less,
                    (SortKey::Number(a), SortKey::Number(b)) => a.total_cmp(b),
                    (SortKey::Text(a), SortKey::Text(b)) => a.cmp(b),
                    (SortKey::Number(_), SortKey::Text(_)) => Ordering::Less,
                    (SortKey::Text(_), SortKey::Number(_)) => Ordering::Greater,
                };
                // Descending reverses the non-empty classes too: text precedes numbers.
                if sort.descending {
                    order.reverse()
                } else {
                    order
                }
            });
            rows = keyed.into_iter().map(|(row, _)| row).collect();
        }
        let total = rows.len();
        let rows = rows
            .into_iter()
            .skip(q.offset)
            .take(q.limit.min(500))
            .collect();
        Ok(QueryPage {
            rows,
            total,
            offset: q.offset,
            generation: self.generation,
        })
    }
    pub fn column_values(&self, id: &str, col: &str, limit: usize) -> Vec<(String, usize)> {
        let Some(table) = self.entries.get(id).and_then(|e| e.table.as_ref()) else {
            return Vec::new();
        };
        let Some(&i) = table.columns.get(col) else {
            return Vec::new();
        };
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for row in &table.rows {
            *counts
                .entry(row.fields.get(i).map(String::as_str).unwrap_or(""))
                .or_default() += 1;
        }
        let mut values: Vec<_> = counts.into_iter().collect();
        values.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        values
            .into_iter()
            .take(limit)
            .map(|(v, n)| (v.to_owned(), n))
            .collect()
    }
}
#[derive(Debug)]
pub enum IndexEvent {
    Progress { done: usize, total: usize },
    Ready { generation: u64 },
    Failed(Failure),
}
enum Request {
    Refresh,
    Stop,
}
pub struct Indexer {
    tx: mpsc::Sender<Request>,
    latest: Arc<Mutex<Option<Arc<Index>>>>,
    thread: Option<JoinHandle<()>>,
}
impl Indexer {
    pub fn start(l: Arc<Located>, lim: Limits, on_event: Box<dyn Fn(IndexEvent) + Send>) -> Self {
        let (tx, rx) = mpsc::channel();
        let latest = Arc::new(Mutex::new(None));
        let shared = latest.clone();
        let thread = thread::spawn(move || {
            let mut current = match Index::build(l, lim, &|done, total| {
                on_event(IndexEvent::Progress { done, total })
            }) {
                Ok(i) => i,
                Err(e) => {
                    on_event(IndexEvent::Failed(e));
                    return;
                }
            };
            *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(current));
            let generation = shared
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_ref()
                .unwrap()
                .generation();
            on_event(IndexEvent::Ready { generation });
            while let Ok(request) = rx.recv() {
                if matches!(request, Request::Stop) {
                    break;
                }
                let mut stop = false;
                while let Ok(r) = rx.try_recv() {
                    if matches!(r, Request::Stop) {
                        stop = true;
                        break;
                    }
                }
                if stop {
                    break;
                }
                let old = shared
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .as_ref()
                    .unwrap()
                    .clone();
                match old.refresh() {
                    Ok((i, _)) => {
                        current = i;
                        let generation = current.generation();
                        *shared.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(current));
                        on_event(IndexEvent::Ready { generation });
                    }
                    Err(e) => on_event(IndexEvent::Failed(e)),
                }
            }
        });
        Self {
            tx,
            latest,
            thread: Some(thread),
        }
    }
    pub fn latest(&self) -> Option<Arc<Index>> {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }
    pub fn refresh(&self) {
        let _ = self.tx.send(Request::Refresh);
    }
    pub fn stop(&mut self) {
        let _ = self.tx.send(Request::Stop);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
impl Drop for Indexer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests;
