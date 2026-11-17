use serde::{Deserialize, Serialize};
use std::fmt;

/// ```compile_fail
/// use axiom::seams::contracts::{ModuleId, UnitId};
/// fn module_only(id: ModuleId) {}
/// module_only(UnitId::new("unit"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct UnitId(String);

impl UnitId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for UnitId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModuleId(String);

impl ModuleId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ModuleId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TreeSha(String);

impl TreeSha {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TreeSha {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RowKind {
    New,
    Existing,
    Check,
    Pin,
    Repro,
    Command,
}

impl RowKind {
    pub const ALL: [RowKind; 6] = [
        Self::New,
        Self::Existing,
        Self::Check,
        Self::Pin,
        Self::Repro,
        Self::Command,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::New => "new",
            Self::Existing => "existing",
            Self::Check => "check",
            Self::Pin => "pin",
            Self::Repro => "repro",
            Self::Command => "command",
        }
    }

    pub fn parse(s: &str) -> Option<RowKind> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == s)
    }

    pub const fn needs_red(self) -> bool {
        matches!(self, Self::New | Self::Repro | Self::Command)
    }
}

pub struct TestRow {
    pub id: String,
    pub kind: RowKind,
    pub class: String,
    pub file: String,
    pub case: String,
    pub assertion: String,
    pub command: String,
}

pub const CODEX_INPUT_LIMIT: usize = 1_048_576;
pub const INPUT_TOO_LARGE: &str = "input_too_large";

#[derive(Debug)]
pub struct InputTooLarge {
    pub section: String,
    pub chars: usize,
    pub limit: usize,
}

impl fmt::Display for InputTooLarge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "input_too_large: section {} has {} characters, over the limit of {}",
            self.section, self.chars, self.limit
        )
    }
}

impl std::error::Error for InputTooLarge {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BridgeCall {
    pub tool: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Requirement {
    pub unit: UnitId,
    pub id: String,
    pub text: String,
    pub call: BridgeCall,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FixRoute {
    Fix,
    Rebrief { reason: String },
    PremiseCheck { tree: TreeSha },
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PacketLeaf {
    pub path: String,
    pub sha256: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct PacketManifest {
    pub version: u32,
    pub session: String,
    pub leaves: Vec<PacketLeaf>,
}
