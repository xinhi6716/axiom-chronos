use super::budgets::Role;
use crate::base::{self, Failure, Res};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::Path};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    pub adjudicator: AdjudicatorPolicy,
    pub pm_qa: bool,
    pub reviewer: ReviewerMode,
    pub dual_core: bool,
    pub dual_core_all: bool,
    pub budgets: BTreeMap<Role, f64>,
    #[serde(default)]
    pub models: Option<Models>,
    #[serde(default)]
    pub version: u64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AdjudicatorPolicy {
    pub enabled: bool,
    #[serde(rename = "max_adjudications", skip_serializing)]
    _legacy_count: Option<u32>,
    #[serde(rename = "max_usd", skip_serializing)]
    _legacy_usd: Option<f64>,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewerMode {
    Claude,
    AstraMax,
    Both,
}
impl Default for AdjudicatorPolicy {
    fn default() -> Self {
        Self {
            enabled: true,
            _legacy_count: None,
            _legacy_usd: None,
        }
    }
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            adjudicator: AdjudicatorPolicy::default(),
            pm_qa: false,
            reviewer: ReviewerMode::Claude,
            dual_core: true,
            dual_core_all: false,
            budgets: BTreeMap::new(),
            models: None,
            version: 0,
        }
    }
}
fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_argument", message)
}
fn validate(p: &Policy) -> Res<()> {
    if p.budgets.values().any(|v| !v.is_finite() || *v < 0.0) {
        return Err(invalid("amount must be finite and nonnegative"));
    }
    if let Some(models) = &p.models {
        models.validate()?;
    }
    Ok(())
}
pub fn load(store: &Path) -> Res<Policy> {
    let bytes = match std::fs::read(store.join("policy.json")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => b"{}".to_vec(),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let mut p: Policy = serde_json::from_slice(&bytes).map_err(|e| invalid(format!("policy.json: {e}")))?;
    let fields: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
    if fields.get("dual_core").is_some() && fields.get("dual_core_all").is_none() {
        p.dual_core_all = p.dual_core;
    }
    if fields.get("reviewer").is_none()
        && crate::orch::brief_gate::routed_store(store)?
    {
        p.reviewer = ReviewerMode::AstraMax;
    }
    validate(&p)?;
    Ok(p)
}
pub fn save(store: &Path, p: &Policy) -> Res<()> {
    validate(p)?;
    std::fs::create_dir_all(store).map_err(|e| Failure::new("io", e.to_string()))?;
    let bytes = serde_json::to_vec_pretty(p).map_err(|e| invalid(e.to_string()))?;
    base::atomic_write(&store.join("policy.json"), &bytes)
        .map_err(|e| Failure::new("io", e.to_string()))
}
pub fn set(store: &Path, key: &str, value: &str) -> Res<Policy> {
    let mut p = load(store)?;
    let boolean = || match value {
        "on" => Ok(true),
        "off" => Ok(false),
        _ => Err(invalid("expected on or off")),
    };
    let amount = || value.parse::<f64>().map_err(|_| invalid("invalid amount"));
    match key {
        "adjudicator" => p.adjudicator.enabled = boolean()?,
        "pm_qa" => p.pm_qa = boolean()?,
        "dual_core" => {
            p.dual_core = boolean()?;
            p.dual_core_all = p.dual_core;
        }
        "reviewer" => {
            p.reviewer = match value {
                "claude" => ReviewerMode::Claude,
                "astra-max" => ReviewerMode::AstraMax,
                "both" => ReviewerMode::Both,
                _ => return Err(invalid("unknown reviewer")),
            }
        }
        _ if key.starts_with("models.") => {
            let models = p.models.get_or_insert_with(Models::default);
            migrate(models);
            match key {
                "models.self_check" | "models.reviewer" => {
                    let (tier, effort) = value
                        .split_once('/')
                        .ok_or_else(|| invalid("expected tier/effort"))?;
                    let stage = if key == "models.self_check" {
                        &mut models.self_check
                    } else {
                        &mut models.reviewer
                    };
                    stage.tier = tier.into();
                    stage.effort = effort.into();
                    validate_stage(stage)?;
                }
                "models.core.planning"
                | "models.core.build"
                | "models.core.escalation"
                | "models.core.close" => {
                    if !token(value) {
                        return Err(invalid("expected a single token"));
                    }
                    match key {
                        "models.core.planning" => &mut models.core.planning,
                        "models.core.build" => &mut models.core.build,
                        "models.core.escalation" => &mut models.core.escalation,
                        _ => &mut models.core.close,
                    }
                    .clone_from(&value.to_string());
                }
                _ if key.starts_with("models.worker.") => {
                    let tier = &key[14..];
                    validate_tier(tier)?;
                    if value == "none" {
                        models.worker.remove(tier);
                    } else {
                        return Err(invalid("worker models are chosen per unit and an owner-named model goes in codex_run model"));
                    }
                }
                _ => return Err(invalid("unknown policy key")),
            }
            p.version = p
                .version
                .checked_add(1)
                .ok_or_else(|| invalid("version overflow"))?;
        }
        _ if key.starts_with("budget.") => {
            let role = key[7..].parse::<Role>()?;
            if value == "none" {
                p.budgets.remove(&role);
            } else {
                p.budgets.insert(role, amount()?);
            }
        }
        _ => return Err(invalid("unknown policy key")),
    }
    save(store, &p)?;
    Ok(p)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn defaults_set_and_roundtrip() {
        let d = tempfile::tempdir().unwrap();
        assert_eq!(load(d.path()).unwrap(), Policy::default());
        for (k, v) in [
            ("adjudicator", "on"),
            ("pm_qa", "on"),
            ("reviewer", "astra-max"),
            ("dual_core", "on"),
            ("budget.co_core", "1.2"),
        ] {
            set(d.path(), k, v).unwrap();
        }
        let p = load(d.path()).unwrap();
        assert!(p.adjudicator.enabled && p.pm_qa && p.dual_core);
        assert_eq!(p.reviewer, ReviewerMode::AstraMax);
        assert_eq!(p.budgets[&Role::CoCore], 1.2);
        set(d.path(), "budget.co_core", "none").unwrap();
        assert!(load(d.path()).unwrap().budgets.is_empty());
    }
    #[test]
    fn invalid_policy_is_rejected() {
        let d = tempfile::tempdir().unwrap();
        for text in [
            r#"{"bad":1}"#,
            r#"{"budgets":{"bogus":1}}"#,
            r#"{"reviewer":"unknown"}"#,
            r#"{"adjudicator":{"extra":1}}"#,
            r#"{"budgets":{"core":-1}}"#,
        ] {
            std::fs::write(d.path().join("policy.json"), text).unwrap();
            assert_eq!(load(d.path()).unwrap_err().kind, "invalid_argument");
        }
        std::fs::remove_file(d.path().join("policy.json")).unwrap();
        for value in ["-1", "NaN", "inf"] {
            assert_eq!(
                set(d.path(), "budget.core", value).unwrap_err().kind,
                "invalid_argument"
            );
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CodexStage {
    pub tier: String,
    pub effort: String,
    pub model: String,
    pub fast: bool,
}
impl Default for CodexStage {
    fn default() -> Self {
        Self {
            tier: "astra".into(),
            effort: "max".into(),
            model: "gpt-6.2-astra".into(),
            fast: false,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CoreModels {
    pub planning: String,
    pub build: String,
    pub escalation: String,
    pub close: String,
    pub effort: String,
    pub fast: bool,
}
impl Default for CoreModels {
    fn default() -> Self {
        Self {
            planning: "opus".into(),
            build: "opus".into(),
            escalation: "opus".into(),
            close: "opus".into(),
            effort: "xhigh".into(),
            fast: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleModel {
    pub model: String,
    pub effort: String,
    #[serde(default)]
    pub fast: bool,
}
impl RoleModel {
    fn new(model: &str, effort: &str) -> Self {
        Self { model: model.into(), effort: effort.into(), fast: false }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Budget {
    Unlimited,
    #[default]
    Large,
    Medium,
    Small,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Models {
    pub worker: BTreeMap<String, String>,
    pub self_check: CodexStage,
    pub reviewer: CodexStage,
    pub core: CoreModels,
    #[serde(default = "legacy_defaults")]
    pub defaults: u32,
    pub budget: Budget,
    pub council_astra: RoleModel,
    pub council_fable: RoleModel,
    pub council_argon: RoleModel,
    pub dispatcher: RoleModel,
    pub engineer: RoleModel,
    pub docs_writer: RoleModel,
    #[serde(skip_serializing)]
    reflect_tooling: PlannedSetting,
    #[serde(skip_serializing)]
    reflect_judgment: PlannedSetting,
    pub judgment_and_prose: RoleModel,
    pub arena_runners: Vec<String>,
    pub architect_runners: Vec<String>,
    pub cross_judge_pool: Vec<String>,
    pub adversaries: Vec<String>,
}
fn legacy_defaults() -> u32 { 1 }

/// The routing defaults marker of Pstack 0.15.48 (#1249, #1283, #1284).
const DEFAULTS: u32 = 3;
const NEON_SEAT: &str = "gemini-4-neon-xhigh";

/// A persisted key reserved for a planned (3.1) role: accepted on load, never shown or routed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum PlannedSetting {
    #[default]
    Absent,
    Present,
}

impl<'de> Deserialize<'de> for PlannedSetting {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        serde::de::IgnoredAny::deserialize(input).map(|_| Self::Present)
    }
}

impl Default for Models {
    fn default() -> Self {
        let panel = vec!["opus".into(), "gpt-6.2-astra".into()];
        Self {
            worker: BTreeMap::new(),
            self_check: CodexStage {
                tier: "sol".into(),
                effort: "xhigh".into(),
                model: "gpt-6.2-sol".into(),
                fast: false,
            },
            reviewer: CodexStage::default(),
            core: CoreModels::default(),
            defaults: DEFAULTS,
            budget: Budget::Large,
            council_astra: RoleModel::new("gpt-6.2-astra", "max"),
            council_fable: RoleModel::new(base::FABLE_MODEL, "high"),
            council_argon: RoleModel::new(NEON_SEAT, "xhigh"),
            dispatcher: RoleModel::new("gpt-6.2-sol", "high"),
            engineer: RoleModel::new("auto", "high"),
            docs_writer: RoleModel::new("gemini-4-hydrogen", "high"),
            reflect_tooling: PlannedSetting::Absent,
            reflect_judgment: PlannedSetting::Absent,
            judgment_and_prose: RoleModel::new("opus", "xhigh"),
            arena_runners: panel.clone(),
            architect_runners: panel.clone(),
            cross_judge_pool: panel.clone(),
            adversaries: panel,
        }
    }
}
fn token(s: &str) -> bool {
    !s.is_empty() && !s.chars().any(char::is_whitespace)
}
fn validate_tier(s: &str) -> Res<()> {
    match crate::codex::routing::parse_tier(s) {
        Ok(crate::codex::routing::Tier::Luna) => Err(invalid("luna is not allowed")),
        Ok(_) => Ok(()),
        Err(e) => Err(invalid(e)),
    }
}
fn validate_stage(s: &CodexStage) -> Res<()> {
    validate_tier(&s.tier)?;
    crate::codex::routing::parse_effort(&s.effort).map_err(invalid)?;
    Ok(())
}

pub fn model_switch(model: &str) -> Option<&str> {
    (!matches!(model, "auto" | "inherit-parent")).then_some(model)
}

fn priced(model: &str) -> bool {
    static TARIFF: std::sync::OnceLock<Option<serde_json::Value>> = std::sync::OnceLock::new();
    let tariff = TARIFF.get_or_init(|| serde_json::from_str(include_str!("../../tools/ab/tariff.json")).ok());
    matches!(model, "opus" | "sonnet" | "haiku")
        || base::price::council_usd_on(model, "2026-11-21", 1, 0, 1).is_some()
        || tariff.as_ref().and_then(|v| v["models"].get(model)).is_some()
}

/// The vendor for every cross-vendor and second-opinion check; Fable counts as Claude.
fn model_family(model: &str) -> &'static str {
    match base::family_of(model) {
        base::Family::Anthropic => "anthropic",
        base::Family::OpenAi => "openai",
        base::Family::Google => "google",
        base::Family::Unknown => "unknown",
    }
}

fn neon(model: &str) -> bool {
    model.starts_with("gemini-4-neon")
}

fn validate_model(role: &str, model: &str, effort: Option<&str>, fast: bool) -> Res<()> {
    if !token(model) {
        return Err(invalid(format!("{role}: expected a model slug or alias")));
    }
    let cap = model_family(model) == "google";
    if cap && effort.is_some_and(|effort| effort == "max" || (effort == "xhigh" && !neon(model))) {
        return Err(invalid(format!("{role}: Gemini effort cannot exceed xhigh on Neon or high elsewhere")));
    }
    if model.ends_with("-fast") || (fast && (cap || model.starts_with("claude-fable"))) {
        return Err(invalid(format!("{role}: use the fast field on a supported model")));
    }
    if model_switch(model).is_some() && !priced(model) {
        return Err(invalid(format!("{role}: no price for model {model}")));
    }
    if let Some(effort) = effort {
        crate::codex::routing::parse_effort(effort).map_err(|e| invalid(format!("{role}: {e}")))?;
    }
    Ok(())
}

impl Models {
    fn roles(&self) -> [(&str, &str, &str, bool); 10] {
        fn entry<'a>(key: &'a str, role: &'a RoleModel) -> (&'a str, &'a str, &'a str, bool) {
            (key, &role.model, &role.effort, role.fast)
        }
        [
            ("core", &self.core.planning, &self.core.effort, self.core.fast),
            ("reviewer", &self.reviewer.model, &self.reviewer.effort, self.reviewer.fast),
            ("self_check", &self.self_check.model, &self.self_check.effort, self.self_check.fast),
            entry("council_astra", &self.council_astra),
            entry("council_fable", &self.council_fable),
            entry("council_argon", &self.council_argon),
            entry("dispatcher", &self.dispatcher),
            entry("engineer", &self.engineer),
            entry("docs_writer", &self.docs_writer),
            entry("judgment_and_prose", &self.judgment_and_prose),
        ]
    }

    fn panels(&self) -> [(&str, &[String]); 4] {
        [
            ("arena_runners", &self.arena_runners),
            ("architect_runners", &self.architect_runners),
            ("cross_judge_pool", &self.cross_judge_pool),
            ("adversaries", &self.adversaries),
        ]
    }

    pub fn validate(&self) -> Res<()> {
        validate_stage(&self.self_check)?;
        validate_stage(&self.reviewer)?;
        for tier in self.worker.keys() {
            validate_tier(tier)?;
        }
        if [
            &self.core.planning,
            &self.core.build,
            &self.core.escalation,
            &self.core.close,
        ]
        .iter()
        .any(|v| v.is_empty())
        {
            return Err(invalid("invalid core model"));
        }
        for (role, model, effort, fast) in self.roles() {
            validate_model(role, model, Some(effort), fast)?;
        }
        for (role, panel) in self.panels() {
            for model in panel {
                validate_model(role, model, None, false)?;
            }
        }
        if model_switch(&self.core.planning).is_some()
            && model_switch(&self.reviewer.model).is_some()
            && model_family(&self.core.planning) == model_family(&self.reviewer.model)
        {
            return Err(invalid("reviewer must be from a different family than core"));
        }
        Ok(())
    }

    pub fn validate_available(&self, detected: &[String]) -> Res<()> {
        self.validate()?;
        let available = |role: &str, model: &str| {
            if model_switch(model).is_some() && !detected.iter().any(|entry| entry == model) {
                return Err(invalid(format!("{role}: {model} is unavailable; available: {}", detected.join(", "))));
            }
            Ok(())
        };
        for (role, model, _, _) in self.roles() {
            available(role, model)?;
        }
        for (role, models) in self.panels() {
            for model in models {
                available(role, model)?;
            }
        }
        Ok(())
    }

    pub fn apply_budget(&mut self, budget: Budget) {
        const EFFORT: [&str; 5] = ["max", "xhigh", "high", "medium", "low"];
        let adjust = |effort: &mut String, baseline: &str, model: &str| {
            let start = EFFORT.iter().position(|candidate| *candidate == baseline).unwrap_or(2);
            let target = match budget {
                Budget::Unlimited => start.saturating_sub(1),
                Budget::Large => start,
                Budget::Medium => (start + 1).min(4),
                Budget::Small => (start + 2).min(4),
            };
            let target = match (model_family(model), neon(model)) {
                ("google", true) => target.max(1),
                ("google", false) => target.max(2),
                _ => target,
            };
            *effort = EFFORT[target].into();
        };
        let baseline = Self::default();
        adjust(&mut self.core.effort, &baseline.core.effort, &self.core.planning);
        adjust(&mut self.reviewer.effort, &baseline.reviewer.effort, &self.reviewer.model);
        adjust(&mut self.self_check.effort, &baseline.self_check.effort, &self.self_check.model);
        for (role, default) in [
            (&mut self.council_astra, baseline.council_astra),
            (&mut self.council_fable, baseline.council_fable),
            (&mut self.council_argon, baseline.council_argon),
            (&mut self.dispatcher, baseline.dispatcher),
            (&mut self.engineer, baseline.engineer),
            (&mut self.docs_writer, baseline.docs_writer),
            (&mut self.judgment_and_prose, baseline.judgment_and_prose),
        ] {
            adjust(&mut role.effort, &default.effort, &role.model);
        }
        self.budget = budget;
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct GlobalModels {
    version: u64,
    models: Models,
}
fn read_global(home: &Path) -> Res<Option<GlobalModels>> {
    let bytes = match std::fs::read(home.join("settings/models.json")) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let global: GlobalModels =
        serde_json::from_slice(&bytes).map_err(|e| invalid(e.to_string()))?;
    global.models.validate()?;
    Ok(Some(global))
}
/// Moves settings written under an older defaults marker onto the 0.15.48 routing. Only values
/// that still equal the old defaults move; every move is named in a notice.
fn migrate(models: &mut Models) -> Vec<String> {
    let mut notices = Vec::new();
    if models.defaults >= DEFAULTS {
        return notices;
    }
    let current = Models::default();
    let mut moved = |role: &str, from: &str, to: &str| notices.push(format!("{role}: {from} -> {to} (Pstack 0.15.48 defaults)"));
    if models.core.build == "sonnet" {
        moved("core.build", "sonnet", &current.core.build);
        models.core.build = current.core.build.clone();
    }
    if models.core.effort == "high" && models.core.planning == "opus" {
        moved("core.effort", "high", &current.core.effort);
        models.core.effort = current.core.effort.clone();
    }
    if models.judgment_and_prose == RoleModel::new("opus", "high") {
        moved("judgment_and_prose", "opus high", "opus xhigh");
        models.judgment_and_prose = current.judgment_and_prose.clone();
    }
    if models.council_argon == RoleModel::new("gemini-4-neon-high", "high") {
        moved("council_argon", "gemini-4-neon-high high", "gemini-4-neon-xhigh xhigh");
        models.council_argon = current.council_argon.clone();
    }
    models.defaults = DEFAULTS;
    notices
}

pub struct EffectiveModels {
    pub models: Models,
    pub version: String,
    pub notices: Vec<String>,
}
pub fn effective_models(home: Option<&Path>, store: &Path) -> Res<EffectiveModels> {
    let policy = load(store)?;
    if let Some(mut models) = policy.models {
        let notices = migrate(&mut models);
        models.validate()?;
        return Ok(EffectiveModels {
            models,
            version: format!("policy:{}", policy.version),
            notices,
        });
    }
    if let Some(home) = home {
        if let Some(mut global) = read_global(home)? {
            let notices = migrate(&mut global.models);
            global.models.validate()?;
            return Ok(EffectiveModels {
                models: global.models,
                version: format!("global:{}", global.version),
                notices,
            });
        }
    }
    Ok(EffectiveModels {
        models: Models::default(),
        version: "default:0".into(),
        notices: Vec::new(),
    })
}
pub fn save_global_models(home: &Path, models: &Models) -> Res<u64> {
    models.validate()?;
    let rank = base::locks::Rank::Store;
    let _guard = base::locks::file(&home.join("models-settings.lock"), rank, "save models", rank.deadline())?;
    let existing = read_global(home)?;
    let mut models = models.clone();
    models.defaults = DEFAULTS;
    models.reflect_tooling = PlannedSetting::Absent;
    models.reflect_judgment = PlannedSetting::Absent;
    if let Some(global) = &existing {
        if global.models == models {
            return Ok(global.version);
        }
    }
    let version = existing
        .map_or(0, |global| global.version)
        .checked_add(1)
        .ok_or_else(|| invalid("version overflow"))?;
    let path = home.join("settings/models.json");
    let bytes = serde_json::to_vec_pretty(&GlobalModels {
        version,
        models,
    })
    .map_err(|e| invalid(e.to_string()))?;
    std::fs::create_dir_all(path.parent().unwrap())
        .map_err(|e| Failure::new("io", e.to_string()))?;
    base::atomic_write(&path, &bytes).map_err(|e| Failure::new("io", e.to_string()))?;
    Ok(version)
}
