mod common;

use axiom::engine::policy::{effective_models, save_global_models};
use serde_json::{json, Value};
use std::{fs, path::Path};

fn write_models(home: &Path, models: Value) {
    fs::create_dir_all(home.join("settings")).unwrap();
    fs::write(
        home.join("settings/models.json"),
        json!({"version": 1, "models": models}).to_string(),
    )
    .unwrap();
}

#[test]
fn panel_role_lists_validate_and_write_idempotently() {
    let temp = common::temp();
    let home = temp.path();
    let store = home.join("store");
    write_models(home, json!({
        "defaults": 2,
        "arena_runners": ["opus", "gpt-6.2-sol", "auto"],
        "architect_runners": ["opus", "gpt-6.2-astra"],
        "cross_judge_pool": ["gpt-6.2-astra", "inherit-parent"],
        "adversaries": ["opus", "gpt-6.2-astra"]
    }));
    let loaded = effective_models(Some(home), &store);
    assert!(loaded.is_ok(), "models.json must accept distinct panel lists and aliases");
    let models = loaded.unwrap().models;
    let version = save_global_models(home, &models).unwrap();
    assert_eq!(save_global_models(home, &models).unwrap(), version);
    let saved: Value = serde_json::from_slice(&fs::read(home.join("settings/models.json")).unwrap()).unwrap();
    assert_eq!(saved["models"]["arena_runners"], json!(["opus", "gpt-6.2-sol", "auto"]));
    assert_eq!(saved["models"]["architect_runners"], json!(["opus", "gpt-6.2-astra"]));
}

#[test]
fn role_defaults_have_model_effort_and_fast_off() {
    let store = common::temp();
    let models = effective_models(None, store.path()).unwrap().models;
    let serialized = serde_json::to_value(&models).unwrap();
    assert_eq!(serialized["defaults"], 3, "new defaults must be marked as version 3 (Pstack 0.15.48)");
    for role in [
        "core", "council_astra", "council_fable", "council_argon", "dispatcher",
        "engineer", "docs_writer", "reviewer",
    ] {
        let selection = &serialized[role];
        let model_key = if role == "core" { "planning" } else { "model" };
        assert!(selection[model_key].as_str().is_some(), "{role} lacks a model");
        assert!(selection["effort"].as_str().is_some(), "{role} lacks effort");
        assert_eq!(selection["fast"], false, "fast must be off by default for {role}");
    }
}

#[test]
fn persisted_planned_reflect_keys_load_but_are_never_shown_or_saved() {
    for change_live_setting in [false, true] {
        let temp = common::temp();
        let home = temp.path();
        write_models(home, json!({
            "defaults": 2,
            "reflect_tooling": {"model": "gpt-unpriced-test", "effort": "high", "fast": false},
            "reflect_judgment": {"model": "opus", "effort": "high", "fast": false}
        }));
        let mut models = effective_models(Some(home), &home.join("store"))
            .expect("a beta models.json carrying planned reflect keys must still load")
            .models;
        let shown = serde_json::to_value(&models).unwrap();
        for key in ["reflect_tooling", "reflect_judgment"] {
            assert!(shown.get(key).is_none(), "planned key {key} must not be shown");
        }
        if change_live_setting {
            models.arena_runners.reverse();
        }
        let version = save_global_models(home, &models).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(home.join("settings/models.json")).unwrap()).unwrap();
        for key in ["reflect_tooling", "reflect_judgment"] {
            assert!(saved["models"].get(key).is_none(), "planned key {key} must not be saved back");
        }
        assert_eq!(save_global_models(home, &models).unwrap(), version);
    }
}

#[test]
fn selectable_model_without_price_refused() {
    let home = common::temp();
    write_models(home.path(), json!({
        "council_astra": {"model": "gpt-unpriced-test", "effort": "high", "fast": false}
    }));
    let result = effective_models(Some(home.path()), &home.path().join("store"));
    assert!(matches!(result, Err(e) if e.message.contains("council_astra") && e.message.contains("price")),
        "unpriced seats must be refused with a role-specific price error");
}

#[test]
fn reviewer_same_family_refused() {
    let home = common::temp();
    write_models(home.path(), json!({
        "core": {"planning": "gpt-6.2-sol", "effort": "high", "fast": false},
        "reviewer": {"model": "gpt-6.2-astra", "effort": "high", "fast": false}
    }));
    let result = effective_models(Some(home.path()), &home.path().join("store"));
    assert!(matches!(result, Err(e) if e.message.contains("reviewer") && e.message.contains("family")),
        "reviewer selection must refuse the core family");
}

#[test]
fn core_selection_has_one_authoritative_picker() {
    let home = common::temp();
    let store = home.path().join("store");
    write_models(home.path(), json!({"core": {"model":"sonnet"}}));
    let result = effective_models(Some(home.path()), &store);
    assert!(
        matches!(result, Err(e) if e.message.contains("unknown field") && e.message.contains("model")),
        "the settings reader must refuse core.model"
    );
    write_models(home.path(), json!({"core": {"planning":"sonnet"}}));
    let models = effective_models(Some(home.path()), &store).unwrap().models;
    assert_eq!(models.core.planning, "sonnet");
}

#[test]
fn model_writer_uses_only_the_canonical_picker() {
    let home = common::temp();
    let models = effective_models(None, home.path()).unwrap().models;
    save_global_models(home.path(), &models).unwrap();
    let saved: Value = serde_json::from_slice(
        &fs::read(home.path().join("settings/models.json")).unwrap(),
    ).unwrap();
    let core = &saved["models"]["core"];
    assert!(core.get("model").is_none(), "the settings writer must omit core.model");
    assert_eq!(core["planning"], models.core.planning);
}

#[test]
fn setup_never_writes_claude_rules_or_agents_md() {
    let home = common::temp();
    let model_file = home.path().join("settings/models.json");
    fs::write(home.path().join("AGENTS.md"), "user rules").unwrap();
    fs::write(home.path().join("CLAUDE.md"), "user Claude settings").unwrap();
    let models = effective_models(None, home.path()).unwrap().models;
    save_global_models(home.path(), &models).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(model_file).unwrap()).unwrap();
    assert_eq!(saved["models"]["defaults"], 3, "setup must persist the current defaults marker");
    assert_eq!(fs::read_to_string(home.path().join("AGENTS.md")).unwrap(), "user rules");
    assert_eq!(fs::read_to_string(home.path().join("CLAUDE.md")).unwrap(), "user Claude settings");
    assert!(!home.path().join(".claude").exists());
}

#[test]
fn fable_counts_as_the_claude_vendor_for_the_reviewer_check() {
    let home = common::temp();
    write_models(home.path(), json!({
        "core": {"planning": "opus", "effort": "xhigh", "fast": false},
        "reviewer": {"tier": "astra", "model": "claude-fable-5-2", "effort": "high", "fast": false}
    }));
    let result = effective_models(Some(home.path()), &home.path().join("store"));
    assert!(
        matches!(&result, Err(e) if e.message.contains("reviewer") && e.message.contains("family")),
        "a Fable reviewer next to an Opus core is the same vendor and must be refused: {:?}",
        result.as_ref().err()
    );
}

#[test]
fn claude_roles_default_to_opus_at_xhigh_and_neon_is_the_gemini_seat() {
    let store = common::temp();
    let effective = effective_models(None, store.path()).unwrap();
    let models = serde_json::to_value(&effective.models).unwrap();
    assert_eq!(models["defaults"], 3, "the 0.15.48 routing defaults are marker 3");
    assert_eq!(
        models["judgment_and_prose"],
        json!({"model": "opus", "effort": "xhigh", "fast": false}),
        "code, prose and judgment run on Opus at xhigh"
    );
    let core = &models["core"];
    for stage in ["planning", "build", "escalation", "close"] {
        assert_eq!(core[stage], "opus", "core {stage} runs on Opus");
    }
    assert_eq!(core["effort"], "xhigh", "core Claude stages run at xhigh");
    assert_eq!(
        models["council_argon"],
        json!({"model": "gemini-4-neon-xhigh", "effort": "xhigh", "fast": false}),
        "the Neon seat defaults to gemini-4-neon-xhigh"
    );
    assert_eq!(models["council_astra"]["effort"], "max", "owner rule: council Astra stays at max");
    assert_eq!(models["reviewer"]["effort"], "max", "owner rule: the reviewer stays at max");
}

#[test]
fn neon_allows_xhigh_but_other_gemini_and_max_stay_refused() {
    let home = common::temp();
    let store = home.path().join("store");
    write_models(home.path(), json!({
        "council_argon": {"model": "gemini-4-neon-xhigh", "effort": "xhigh", "fast": false}
    }));
    let neon = effective_models(Some(home.path()), &store);
    assert!(neon.is_ok(), "Neon at xhigh is the council and arena seat: {:?}", neon.as_ref().err());
    for (model, effort) in [("gemini-4-neon-xhigh", "max"), ("gemini-4-hydrogen", "xhigh")] {
        write_models(home.path(), json!({
            "council_argon": {"model": model, "effort": effort, "fast": false}
        }));
        let refused = effective_models(Some(home.path()), &store);
        assert!(
            matches!(&refused, Err(e) if e.message.contains("council_argon") && e.message.contains("Gemini")),
            "{model} at {effort} must stay refused: {:?}",
            refused.as_ref().map(|m| m.version.clone())
        );
    }
}

#[test]
fn defaults_two_settings_load_and_migrate_to_the_new_routing() {
    let home = common::temp();
    let store = home.path().join("store");
    write_models(home.path(), json!({
        "defaults": 2,
        "core": {"planning": "opus", "build": "sonnet", "escalation": "opus", "close": "opus", "effort": "high", "fast": false},
        "judgment_and_prose": {"model": "opus", "effort": "high", "fast": false},
        "council_argon": {"model": "gemini-4-neon-high", "effort": "high", "fast": false},
        "council_fable": {"model": "claude-fable-5-2", "effort": "medium", "fast": false},
        "architect_runners": ["opus", "gpt-6.2-astra"],
        "budget": "unlimited",
        "reflect_tooling": {"model": "opus", "effort": "high", "fast": false}
    }));
    let loaded = effective_models(Some(home.path()), &store);
    assert!(loaded.is_ok(), "an existing defaults-2 models.json must still load: {:?}", loaded.as_ref().err());
    let loaded = loaded.unwrap();
    let models = serde_json::to_value(&loaded.models).unwrap();
    assert_eq!(models["defaults"], 3, "loading migrates the marker");
    assert_eq!(models["judgment_and_prose"]["effort"], "xhigh", "an untouched old default moves to the new one");
    assert_eq!(models["core"]["build"], "opus", "the old Sonnet build default moves to Opus");
    assert_eq!(models["core"]["effort"], "xhigh");
    assert_eq!(models["council_argon"]["model"], "gemini-4-neon-xhigh", "a saved neon-high seat moves to neon-xhigh");
    assert_eq!(models["council_fable"]["effort"], "medium", "a value the user chose is kept");
    assert_eq!(models["budget"], "unlimited", "the user-selectable budget above xhigh stays (PB-12 ruling AM-2026-11-25-193)");
    assert!(
        loaded.notices.iter().any(|notice| notice.contains("judgment_and_prose"))
            && loaded.notices.iter().any(|notice| notice.contains("council_argon")),
        "every migrated role is named in a notice: {:?}",
        loaded.notices
    );
    save_global_models(home.path(), &loaded.models).unwrap();
    let saved: Value = serde_json::from_slice(&fs::read(home.path().join("settings/models.json")).unwrap()).unwrap();
    assert_eq!(saved["models"]["defaults"], 3, "saving writes the migrated marker");
}

#[test]
fn explicit_build_choice_on_a_defaults_two_store_policy_survives_load() {
    let temp = common::temp();
    let store = temp.path().join("store");
    fs::create_dir_all(&store).unwrap();
    fs::write(
        store.join("policy.json"),
        json!({"models": {"defaults": 2, "core": {"planning": "opus", "build": "sonnet",
            "escalation": "opus", "close": "opus", "effort": "high", "fast": false}}})
        .to_string(),
    )
    .unwrap();
    axiom::engine::policy::set(&store, "models.core.build", "sonnet").unwrap();
    let effective = effective_models(None, &store).unwrap();
    assert_eq!(effective.models.core.build, "sonnet", "an explicit post-upgrade choice is kept");
    assert_eq!(effective.models.core.effort, "xhigh", "untouched old defaults still move");
    let saved: Value = serde_json::from_slice(&fs::read(store.join("policy.json")).unwrap()).unwrap();
    assert_eq!(saved["models"]["defaults"], 3, "set persists the migrated marker");
}
