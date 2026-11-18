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

fn production_sources() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    let mut stack = vec![root.join("src")];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let production = text.split("#[cfg(test)]").next().unwrap().to_owned();
                let rel = path.strip_prefix(root).unwrap().to_str().unwrap();
                found.push((rel.replace(std::path::MAIN_SEPARATOR, "/"), production));
            }
        }
    }
    found
}

#[test]
fn brief_map_and_policy_text_parsed_only_at_their_boundaries() {
    let sources = production_sources();
    let files_with = |matches: &dyn Fn(&str) -> bool| -> Vec<String> {
        let mut files: Vec<_> = sources
            .iter()
            .filter(|(_, text)| text.lines().any(|line| matches(line)))
            .map(|(file, _)| file.clone())
            .collect();
        files.sort();
        files
    };
    assert_eq!(
        files_with(&|line| line.contains("fn parse_brief(") || line.contains("fn parse_map(")),
        ["src/desktop/ux/real/modes.rs", "src/orch/parse.rs"],
        "brief and map text are parsed in src/orch/parse.rs; the desktop form parser is the one separate document"
    );
    assert_eq!(
        files_with(&|line| line.contains("policy.json")
            && ["fs::read", "read_to_string", "from_slice", "from_str", "File::open"]
                .iter()
                .any(|reader| line.contains(reader))),
        ["src/engine/policy.rs", "src/storage/policy.rs"],
        "policy text is read only by the engine policy and the separate storage policy"
    );
}
