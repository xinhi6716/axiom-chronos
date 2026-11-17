use axiom::engine::pstack::{self, UnitAttrs};

fn attrs(risk: &[&str], scope: &[&str]) -> UnitAttrs {
    UnitAttrs {
        risk: risk.iter().map(|s| (*s).into()).collect(),
        area: None,
        scope: scope.iter().map(|s| (*s).into()).collect(),
        mode: "change".into(),
        role: "worker".into(),
        unattended: false,
    }
}

fn selected(unit: &UnitAttrs, id: &str) -> bool {
    pstack::select(unit)
        .iter()
        .any(|entry| entry.skill == id && pstack::skill(id).is_ok_and(|text| text == entry.text))
}

#[test]
fn select_parser_unit_returns_boundary_discipline() {
    assert!(
        selected(&attrs(&["parser"], &[]), "boundary-discipline"),
        "parser risk selects boundary-discipline"
    );
    assert!(!selected(&attrs(&[], &[]), "boundary-discipline"));
}

#[test]
fn select_parser_unit_returns_type_system_discipline() {
    assert!(
        selected(&attrs(&["parser"], &[]), "type-system-discipline"),
        "parser risk selects type-system-discipline"
    );
}

#[test]
fn select_refactor_unit_returns_minimize_reader_load() {
    let mut unit = attrs(&[], &[]);
    unit.area = Some("refactoring".into());
    assert!(
        selected(&unit, "minimize-reader-load"),
        "refactoring selects minimize-reader-load"
    );
}

#[test]
fn select_state_machine_unit_returns_model_the_domain() {
    let unit = attrs(&["state_machine"], &[]);
    assert!(
        selected(&unit, "model-the-domain"),
        "state machine selects model-the-domain"
    );
    assert!(selected(&unit, "statechart"));
}

#[test]
fn select_ts_scope_returns_typescript_rules() {
    for path in ["web/**/*.ts", "web\\view.tsx"] {
        assert!(
            selected(&attrs(&[], &[path]), "typescript-best-practices"),
            "TypeScript scope selects its rules: {path}"
        );
    }
    assert!(!selected(
        &attrs(&[], &["web/src.rs", "file.tss"]),
        "typescript-best-practices"
    ));
}

#[test]
fn every_principle_installs_and_loads() {
    let ids = pstack::principle_ids();
    assert_eq!(ids.len(), 24, "all 24 upstream principle IDs are listed");
    let temp = tempfile::tempdir().unwrap();
    let dir = axiom::engine::install(temp.path(), "pstack-test", axiom::engine::FILES).unwrap();
    for id in ids {
        let text = std::fs::read_to_string(dir.join("pstack/principles").join(format!("{id}.md")))
            .unwrap();
        assert_eq!(
            pstack::skill(&id).ok(),
            Some(text),
            "installed principle loads: {id}"
        );
    }
}

#[test]
fn principle_names_resolve_without_substring_matches() {
    assert_eq!(pstack::resolve_principles("Apply PROVE IT WORKS, not not-model-the-domain. Use `principle-boundary-discipline`, then prove-it-works again."), ["prove-it-works", "boundary-discipline"], "steering resolves distinct named principles, in mention order");
}
