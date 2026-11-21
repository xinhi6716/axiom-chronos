use crate::base::{Failure, Res};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub fn path(home: &Path) -> PathBuf {
    home.join("research").join("history.jsonl")
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderSpend {
    pub priced_usd: Option<f64>,
    pub priced_tokens: Option<u64>,
    pub unpriced_tokens: Option<u64>,
    pub has_unpriced: bool,
}

impl Default for ProviderSpend {
    fn default() -> Self {
        Self { priced_usd: None, priced_tokens: Some(0), unpriced_tokens: Some(0), has_unpriced: false }
    }
}

impl ProviderSpend {
    pub(super) fn record(&mut self, usd: Option<f64>, tokens: Option<u64>) -> Res<()> {
        let counter = if let Some(usd) = usd {
            let subtotal = self.priced_usd.unwrap_or_default() + usd;
            if usd < 0.0 || !subtotal.is_finite() {
                return Err(Failure::new("invalid_argument", "invalid spend"));
            }
            self.priced_usd = Some(subtotal);
            &mut self.priced_tokens
        } else {
            self.has_unpriced = true;
            &mut self.unpriced_tokens
        };
        *counter = counter.and_then(|prev| prev.checked_add(tokens?));
        Ok(())
    }
}

impl Serialize for ProviderSpend {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serde_json::json!({"usd":if self.has_unpriced {None} else {self.priced_usd},
            "priced_usd":self.priced_usd, "has_priced":self.priced_usd.is_some(), "priced_tokens":self.priced_tokens,
            "unpriced_tokens":self.unpriced_tokens,
            "price":if self.has_unpriced || self.priced_usd.is_none() {"unknown"} else {"priced"}}).serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for ProviderSpend {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Saved {
            usd: Option<f64>,
            priced_usd: Option<f64>,
            has_priced: Option<bool>,
            price: Option<String>,
            priced_tokens: Option<u64>,
            unpriced_tokens: Option<u64>,
        }
        let value = Saved::deserialize(deserializer)?;
        let has_unpriced = value.price.as_deref() == Some("unknown")
            || value.unpriced_tokens != Some(0) || (value.priced_usd.is_none() && value.usd.is_none());
        let priced_usd = value.priced_usd.or(value.usd).filter(|usd|
            value.has_priced.unwrap_or(!has_unpriced || *usd != 0.0 || value.priced_tokens.is_some_and(|n| n > 0)));
        Ok(Self {
            priced_usd,
            priced_tokens: value.priced_tokens,
            unpriced_tokens: value.unpriced_tokens,
            has_unpriced,
        })
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RunSummary {
    pub run_id: String,
    pub program_type: String,
    pub models: Vec<String>,
    pub per_provider: BTreeMap<String, ProviderSpend>,
    pub completed: bool,
    pub at: String,
}

fn io_failure(path: &Path, error: std::io::Error) -> Failure {
    Failure::new("io", format!("{}: {error}", path.display()))
}

pub fn append(home: &Path, summary: &RunSummary) -> Res<()> {
    append_record(home, summary, None)
}

pub(super) fn append_once(home: &Path, store: &Path, summary: &RunSummary) -> Res<()> {
    let resolved = store.canonicalize().map_err(|e| io_failure(store, e))?;
    let id = crate::seams::sha256_hex(resolved.as_os_str().as_encoded_bytes());
    append_record(home, summary, Some(&id))
}

fn append_record(home: &Path, summary: &RunSummary, store_id: Option<&str>) -> Res<()> {
    let path = path(home);
    let dir = home.join("research");
    let mut record = serde_json::to_value(summary).map_err(|e| Failure::new("json", e.to_string()))?;
    if let Some(id) = store_id {
        record["store_id"] = id.into();
    }
    let mut line = serde_json::to_vec(&record).map_err(|e| Failure::new("json", e.to_string()))?;
    line.push(b'\n');
    fs::create_dir_all(&dir).map_err(|e| io_failure(&dir, e))?;
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(&path)
        .map_err(|e| io_failure(&path, e))?;
    file.lock().map_err(|e| io_failure(&path, e))?;
    let result = (|| -> std::io::Result<()> {
        if let Some(id) = store_id {
            file.rewind()?;
            let mut reader = BufReader::new(&file);
            let mut previous = Vec::new();
            while reader.read_until(b'\n', &mut previous)? != 0 {
                if serde_json::from_slice::<serde_json::Value>(&previous).is_ok_and(|row| {
                    row["store_id"].as_str() == Some(id)
                        && row["run_id"] == summary.run_id
                        && row["program_type"] == summary.program_type
                        && row["completed"] == summary.completed
                }) {
                    return file.sync_data();
                }
                previous.clear();
            }
        }
        if file.metadata()?.len() > 0 {
            file.seek(SeekFrom::End(-1))?;
            let mut byte = [0];
            file.read_exact(&mut byte)?;
            if byte != [b'\n'] {
                file.write_all(b"\n")?;
            }
        }
        file.write_all(&line)?;
        file.sync_data()
    })().map_err(|e| io_failure(&path, e));
    let unlock = file.unlock().map_err(|e| io_failure(&path, e));
    result.and(unlock)
}

pub fn read(home: &Path) -> Res<Vec<RunSummary>> {
    let path = path(home);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(io_failure(&path, e)),
    };
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut records = Vec::new();
    loop {
        line.clear();
        if reader
            .read_until(b'\n', &mut line)
            .map_err(|e| io_failure(&path, e))?
            == 0
        {
            break;
        }
        if let Ok(record) = serde_json::from_slice(&line) {
            records.push(record);
        }
    }
    Ok(records)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderAvg {
    pub priced_usd: Option<f64>,
    pub unpriced_tokens: Option<u128>,
    pub has_unpriced: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Estimate {
    pub program_type: String,
    pub models: Vec<String>,
    pub samples: usize,
    pub per_provider: BTreeMap<String, ProviderAvg>,
    pub priced_usd: Option<f64>,
}

pub fn estimate(home: &Path, program_type: &str, models: &[String]) -> Res<Estimate> {
    let mut models = models.to_vec();
    models.sort();
    let mut result = Estimate {
        program_type: program_type.to_owned(),
        models,
        samples: 0,
        per_provider: BTreeMap::new(),
        priced_usd: None,
    };
    for run in read(home)? {
        let mut run_models = run.models;
        run_models.sort();
        if run.program_type != program_type || run_models != result.models {
            continue;
        }
        result.samples += 1;
        for (provider, spend) in run.per_provider {
            let avg = result.per_provider.entry(provider).or_insert(ProviderAvg {
                priced_usd: None, unpriced_tokens: Some(0), has_unpriced: false,
            });
            if let Some(usd) = spend.priced_usd {
                let total = avg.priced_usd.unwrap_or_default() + usd;
                if !total.is_finite() { return Err(Failure::new("invalid_argument", "history price overflow")); }
                avg.priced_usd = Some(total);
            }
            avg.unpriced_tokens = avg.unpriced_tokens.and_then(|sum| sum.checked_add(u128::from(spend.unpriced_tokens?)));
            avg.has_unpriced |= spend.has_unpriced;
        }
    }
    if result.samples > 0 {
        for avg in result.per_provider.values_mut() {
            avg.priced_usd = avg.priced_usd.map(|sum| sum / result.samples as f64);
            avg.unpriced_tokens = avg.unpriced_tokens.map(|sum| sum / result.samples as u128);
        }
        result.priced_usd = result.per_provider.values().filter_map(|avg| avg.priced_usd).reduce(|a, b| a + b);
        if result.priced_usd.is_some_and(|usd| !usd.is_finite()) {
            return Err(Failure::new("invalid_argument", "estimate price overflow"));
        }
    }
    Ok(result)
}

impl Estimate {
    pub fn line(&self) -> String {
        if self.samples == 0 {
            return format!(
                "no history for {} with {}: no estimate",
                self.program_type,
                self.models.join(", ")
            );
        }
        let providers = self
            .per_provider
            .iter()
            .map(|(provider, avg)| {
                let unknown = || match avg.unpriced_tokens {
                    Some(count) => format!("unknown ({count} tokens unpriced)"),
                    None => "unknown (token count unavailable)".into(),
                };
                match (avg.priced_usd, avg.has_unpriced) {
                    (Some(usd), true) => format!("{provider} ${usd:.2} + {}", unknown()),
                    (Some(usd), false) => format!("{provider} ${usd:.2}"),
                    (None, _) => format!("{provider} {}", unknown()),
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let total = self.priced_usd.map_or_else(|| "no priced estimate".into(), |usd| format!("priced total ${usd:.2}"));
        format!("estimate from {} past runs: {providers}; {total}", self.samples)
    }
}
