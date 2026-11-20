use axiom::engine::pstack::{self, UnitAttrs};
use std::{fs, path::Path};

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

fn production_sources(root: &Path) -> Vec<(String, String)> {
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

const BRIEF_MAP_BOUNDARY: &str = "src/orch/parse.rs";
const POLICY_BOUNDARY: &str = "src/engine/policy.rs";

fn misplaced_parsers(root: &Path) -> Vec<(String, &'static str)> {
    let mut violations = Vec::new();
    for (file, text) in production_sources(root) {
        if file != BRIEF_MAP_BOUNDARY
            && text
                .lines()
                .any(|line| line.contains("fn parse_brief(") || line.contains("fn parse_map("))
        {
            violations.push((file.clone(), BRIEF_MAP_BOUNDARY));
        }
        if file != POLICY_BOUNDARY
            && text.lines().any(|line| {
                line.contains("policy.json")
                    && [
                        "fs::read",
                        "read_to_string",
                        "from_slice",
                        "from_str",
                        "File::open",
                    ]
                    .iter()
                    .any(|reader| line.contains(reader))
            })
        {
            violations.push((file, POLICY_BOUNDARY));
        }
    }
    violations.sort();
    violations
}

#[test]
fn policy_json_parsed_only_in_policy_rs() {
    let violations = misplaced_parsers(Path::new(env!("CARGO_MANIFEST_DIR")));
    assert!(
        violations.is_empty(),
        "PR-02 found document parsers outside their boundaries (source, required boundary): {violations:#?}"
    );
}

fn write_source(root: &Path, path: &str, source: &str) {
    let path = root.join(path);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, source).unwrap();
}

const BRIEF_DECODER: &str =
    "fn decode(text: &str) -> Brief { Brief { goal: text.lines().collect() } }";
const MAP_DECODER: &str = "fn decode_map(text: &str) -> Map { text.lines().filter_map(|line| line.split_once('=')).collect() }";
const POLICY_DECODER: &str = r#"
    fn load(root: &Path) -> serde_json::Result<serde_json::Value> {
        let path = root.join("policy.json");
        let file = File::open(path).unwrap();
        serde_json::from_reader(file)
    }
"#;

#[test]
fn boundary_scan_detects_renamed_and_multiline_decoders() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_source(root, "src/extra_brief.rs", BRIEF_DECODER);
    write_source(
        root,
        "src/extra_map.rs",
        &format!("#[cfg(test)] mod tests {{}}\n{MAP_DECODER}"),
    );
    write_source(root, "src/extra_policy.rs", POLICY_DECODER);
    write_source(
        root,
        "src/typed_policy.rs",
        "fn unpack(raw: &[u8]) -> Result<Policy, Error> { serde_json::from_slice(raw) }",
    );
    assert_eq!(
        misplaced_parsers(root),
        [
            ("src/extra_brief.rs".to_owned(), BRIEF_MAP_BOUNDARY),
            ("src/extra_map.rs".to_owned(), BRIEF_MAP_BOUNDARY),
            ("src/extra_policy.rs".to_owned(), POLICY_BOUNDARY),
            ("src/typed_policy.rs".to_owned(), POLICY_BOUNDARY),
        ],
        "PR-02 must find renamed brief/map decoders and policy deserialization across statements"
    );
}

#[test]
fn boundary_scan_accepts_consolidated_parsers_and_callers() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_source(
        root,
        BRIEF_MAP_BOUNDARY,
        &format!("{BRIEF_DECODER}\n{MAP_DECODER}"),
    );
    write_source(root, POLICY_BOUNDARY, POLICY_DECODER);
    write_source(
        root,
        "src/caller.rs",
        r#"
        fn parse_brief(text: &str) -> Brief { orch::parse_brief(text) }
        fn load(root: &Path) -> Result<Policy, Error> { engine::policy::load(root) }
        fn save(root: &Path) { fs::write(root.join("policy.json"), "{}").unwrap(); }
        fn unrelated(text: &str) -> serde_json::Result<Value> { serde_json::from_str(text) }
        #[cfg(test)] mod cases {
            fn parse_map(text: &str) -> Map { text.lines().collect() }
        }
    "#,
    );
    let violations = misplaced_parsers(root);
    assert!(
        violations.is_empty(),
        "delegating callers, policy writes and test-only parsers may remain after consolidation: {violations:?}"
    );
}
