use super::tally::{add_count, add_measurement, known_total};
use crate::base::{Failure, Res};
use crate::usage::price::{self, CodexUsage};
use serde::{de::IgnoredAny, ser::SerializeMap, Deserialize, Serialize};
use serde_json::{Deserializer, Map, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub fn path(home: &Path) -> PathBuf {
    home.join("usage").join("extensions.jsonl")
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[serde(rename_all = "snake_case")]
pub enum Tier {
    #[default]
    Normal,
    Extreme,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Counter {
    InputTokens,
    CachedInputTokens,
    OutputTokens,
    GpuSeconds,
    ComputeUnits,
}

impl Counter {
    const ALL: [Self; 5] = [
        Self::InputTokens,
        Self::CachedInputTokens,
        Self::OutputTokens,
        Self::GpuSeconds,
        Self::ComputeUnits,
    ];

    fn field(self) -> &'static str {
        match self {
            Self::InputTokens => "input_tokens",
            Self::CachedInputTokens => "cached_input_tokens",
            Self::OutputTokens => "output_tokens",
            Self::GpuSeconds => "gpu_seconds",
            Self::ComputeUnits => "compute_units",
        }
    }

    fn is_token_count(self) -> bool {
        matches!(
            self,
            Self::InputTokens | Self::CachedInputTokens | Self::OutputTokens
        )
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct ExtRecord {
    #[serde(default)]
    pub ts_ms: i64,
    #[serde(default)]
    pub module: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub turn: Option<String>,
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub tier: Tier,
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub cached_input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub gpu_seconds: f64,
    #[serde(default)]
    pub compute_units: f64,
    #[serde(default)]
    pub usd: Option<f64>,
    /// Counters persisted as null. Their corresponding numeric fields carry no measurement.
    #[serde(skip)]
    pub unknown_counters: BTreeSet<Counter>,
}

fn io_failure(path: &Path, error: std::io::Error) -> Failure {
    Failure::new("io", format!("{}: {error}", path.display()))
}

fn append_line(file: &mut File, line: &[u8]) -> std::io::Result<()> {
    if file.metadata()?.len() != 0 {
        file.seek(SeekFrom::End(-1))?;
        let mut last = [0];
        file.read_exact(&mut last)?;
        if last[0] != b'\n' {
            file.write_all(b"\n")?;
        }
    }
    file.write_all(line)
}

pub fn append(home: &Path, record: &ExtRecord) -> Res<()> {
    let path = path(home);
    let dir = home.join("usage");
    let json_failure = |error: serde_json::Error| Failure::new("json", error.to_string());
    let mut row = serde_json::to_value(record).map_err(json_failure)?;
    for counter in &record.unknown_counters {
        row[counter.field()] = Value::Null;
    }
    let mut line = serde_json::to_vec(&row).map_err(json_failure)?;
    line.push(b'\n');
    fs::create_dir_all(&dir).map_err(|error| io_failure(&dir, error))?;
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&path)
        .map_err(|error| io_failure(&path, error))?;
    file.lock().map_err(|error| io_failure(&path, error))?;
    let write_result = append_line(&mut file, &line).map_err(|error| io_failure(&path, error));
    let unlock_result = file.unlock().map_err(|error| io_failure(&path, error));
    write_result.and(unlock_result)
}

fn trim_json_start(input: &[u8]) -> &[u8] {
    let first = input
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'));
    first.map_or(&[], |index| &input[index..])
}

fn record_fields(line: &[u8]) -> serde_json::Result<Map<String, Value>> {
    let invalid = || serde::de::Error::custom("invalid extension receipt object");
    let mut input = trim_json_start(line)
        .strip_prefix(b"{")
        .ok_or_else(invalid)?;
    let mut fields = Map::new();
    loop {
        let mut keys = Deserializer::from_slice(input).into_iter::<String>();
        let key = keys.next().ok_or_else(invalid)??;
        input = trim_json_start(&input[keys.byte_offset()..]);
        input = trim_json_start(input.strip_prefix(b":").ok_or_else(invalid)?);

        let meter = key == "usd" || Counter::ALL.iter().any(|counter| counter.field() == key);
        let mut values = Deserializer::from_slice(input).into_iter::<Value>();
        let (value, consumed) = match values.next().ok_or_else(invalid)? {
            Ok(value) => (value, values.byte_offset()),
            Err(_) if meter && matches!(input.first(), Some(b'-' | b'0'..=b'9')) => {
                // IgnoredAny validates JSON number syntax without converting it to f64.
                let mut number = Deserializer::from_slice(input).into_iter::<IgnoredAny>();
                number.next().ok_or_else(invalid)??;
                (Value::Null, number.byte_offset())
            }
            Err(error) => return Err(error),
        };
        let value = if meter && fields.contains_key(&key) {
            Value::Null
        } else {
            value
        };
        fields.insert(key, value);

        match trim_json_start(&input[consumed..]) {
            [b'}', rest @ ..] if trim_json_start(rest).is_empty() => return Ok(fields),
            [b',', rest @ ..] => input = rest,
            _ => return Err(invalid()),
        }
    }
}

fn decode_record(line: &[u8]) -> serde_json::Result<ExtRecord> {
    let mut fields = record_fields(line)?;
    let mut unknown_counters = BTreeSet::new();
    let has_turn = fields.get("turn").is_some_and(Value::is_string);
    for counter in Counter::ALL {
        let field = counter.field();
        let unknown = match fields.get(field) {
            Some(value) if counter.is_token_count() => !value.is_u64(),
            Some(value) => !value.is_number(),
            None => has_turn && counter.is_token_count(),
        };
        if unknown {
            fields.remove(field);
            unknown_counters.insert(counter);
        }
    }
    if fields.get("usd").is_some_and(|value| !value.is_number()) {
        fields.remove("usd");
    }
    let mut record: ExtRecord = serde_json::from_value(Value::Object(fields))?;
    record.unknown_counters = unknown_counters;
    Ok(record)
}

pub fn read(home: &Path) -> Res<(Vec<ExtRecord>, usize)> {
    let path = path(home);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(error) => return Err(io_failure(&path, error)),
    };
    let mut reader = BufReader::new(file);
    let mut records = Vec::new();
    let mut skipped = 0;
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader
            .read_until(b'\n', &mut line)
            .map_err(|error| io_failure(&path, error))?
            == 0
        {
            break;
        }
        match decode_record(&line) {
            Ok(record) => records.push(record),
            Err(_) => skipped += 1,
        }
    }
    Ok((records, skipped))
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Totals {
    pub records: u64,
    pub input_tokens: u64,
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
    pub gpu_seconds: f64,
    pub compute_units: f64,
    pub priced_usd: f64,
    pub unpriced_records: u64,
    unknown: BTreeSet<&'static str>,
}

impl Serialize for Totals {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row = serializer.serialize_map(None)?;
        row.serialize_entry("records", &self.records)?;
        for (field, value) in [
            ("input_tokens", self.input_tokens),
            ("cached_input_tokens", self.cached_input_tokens),
            ("output_tokens", self.output_tokens),
        ] {
            row.serialize_entry(field, &known_total(&self.unknown, field, value))?;
        }
        for (field, value) in [
            ("gpu_seconds", self.gpu_seconds),
            ("compute_units", self.compute_units),
        ] {
            row.serialize_entry(field, &known_total(&self.unknown, field, value))?;
        }
        let subtotal = known_total(&self.unknown, "priced_usd", self.priced_usd);
        let all_priced = self.unpriced_records == 0;
        row.serialize_entry("usd", &subtotal.filter(|_| all_priced))?;
        row.serialize_entry(
            "priced_usd",
            &subtotal.filter(|_| all_priced || self.records > self.unpriced_records),
        )?;
        row.serialize_entry("unpriced_records", &self.unpriced_records)?;
        if !self.unknown.is_empty() {
            row.serialize_entry("unknown", &self.unknown)?;
        }
        row.end()
    }
}

impl Totals {
    pub fn gpu_hours(&self) -> f64 {
        self.gpu_seconds / 3600.0
    }

    fn add(&mut self, record: &ExtRecord) {
        self.records += 1;
        self.unknown
            .extend(record.unknown_counters.iter().map(|counter| counter.field()));
        for (field, total, value) in [
            ("input_tokens", &mut self.input_tokens, record.input_tokens),
            (
                "cached_input_tokens",
                &mut self.cached_input_tokens,
                record.cached_input_tokens,
            ),
            (
                "output_tokens",
                &mut self.output_tokens,
                record.output_tokens,
            ),
        ] {
            add_count(total, value, field, &mut self.unknown);
        }
        add_measurement(
            &mut self.gpu_seconds,
            record.gpu_seconds,
            "gpu_seconds",
            &mut self.unknown,
        );
        add_measurement(
            &mut self.compute_units,
            record.compute_units,
            "compute_units",
            &mut self.unknown,
        );
        match record.usd {
            Some(usd) => add_measurement(
                &mut self.priced_usd,
                usd,
                "priced_usd",
                &mut self.unknown,
            ),
            None => self.unpriced_records += 1,
        }
    }
}

pub fn total(records: &[ExtRecord]) -> Totals {
    let mut totals = Totals::default();
    for record in records {
        totals.add(record);
    }
    totals
}

pub fn by_module(records: &[ExtRecord]) -> BTreeMap<String, Totals> {
    let mut groups = BTreeMap::<String, Totals>::new();
    for record in records {
        if let Some(module) = &record.module {
            groups.entry(module.clone()).or_default().add(record);
        }
    }
    groups
}

pub fn by_project(records: &[ExtRecord]) -> BTreeMap<String, Totals> {
    let mut groups = BTreeMap::<String, Totals>::new();
    for record in records {
        if let Some(project) = &record.project {
            groups.entry(project.clone()).or_default().add(record);
        }
    }
    groups
}

pub fn by_tier(records: &[ExtRecord]) -> BTreeMap<Tier, Totals> {
    let mut groups = BTreeMap::<Tier, Totals>::new();
    for record in records.iter().filter(|record| record.provider == "codex") {
        groups.entry(record.tier).or_default().add(record);
    }
    groups
}

pub fn codex_usd(model: &str, tier: Tier, usage: &CodexUsage) -> Option<f64> {
    match tier {
        Tier::Normal => price::codex_usd(model, usage),
        Tier::Extreme => None,
    }
}
