use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct ModelUsage {
    pub model: String,
    pub calls: u64,
    pub input: Option<u64>,
    pub cached_input: Option<u64>,
    pub output: Option<u64>,
    pub reasoning: Option<u64>,
    pub usd: Option<f64>,
    pub unknown: Vec<&'static str>,
}
