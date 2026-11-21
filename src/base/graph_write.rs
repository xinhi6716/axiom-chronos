use serde::{Deserialize, Serialize};
use serde_json::Value;

pub struct Record {
    pub project: String,
    pub project_dir: String,
    pub unit: String,
    pub title: String,
    pub summary: String,
    pub body: String,
    pub symbols: Vec<String>,
    pub files: Vec<String>,
    pub wish: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NodeSpec {
    pub key: String,
    pub kind: String,
    pub label: String,
    pub summary: String,
    pub attrs: Value,
    pub entry_id: Option<i64>,
    pub state: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TypedWrite {
    pub nodes: Vec<NodeSpec>,
    pub links: Vec<LinkSpec>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LinkSpec {
    pub from: Option<String>,
    pub kind: String,
    pub to: String,
}
