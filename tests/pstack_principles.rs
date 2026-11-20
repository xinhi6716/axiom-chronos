use axiom::engine::pstack::{self, UnitAttrs};
use std::{fs, path::Path};
use syn::visit::{self, Visit};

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

const BRIEF_MAP_BOUNDARY: &str = "src/orch/parse.rs";
const POLICY_BOUNDARY: &str = "src/engine/policy.rs";
const STORAGE_POLICY_BOUNDARY: &str = "src/storage/policy.rs";
const DESK_BRIEF_BOUNDARY: &str = "src/desktop/ux/real/modes.rs";

#[derive(Default)]
struct DocumentUse {
    brief_or_map: bool,
    policy: bool,
    has_text_input: bool,
    splits_text: bool,
    deserializes: bool,
}

impl<'ast> Visit<'ast> for DocumentUse {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        if let Some(last) = path.segments.last() {
            match last.ident.to_string().as_str() {
                "Brief" => self.brief_or_map = true,
                "Map" if last.arguments.is_empty() => self.brief_or_map = true,
                "Policy" => self.policy = true,
                "read_to_string" | "from_utf8" | "from_utf8_lossy" => self.has_text_input = true,
                "from_slice" | "from_str" | "from_reader" | "deserialize" => {
                    self.deserializes = true;
                }
                _ => {}
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = call.method.to_string();
        self.has_text_input |= method == "lines";
        self.splits_text |= matches!(
            method.as_str(),
            "lines"
                | "split"
                | "split_once"
                | "split_whitespace"
                | "split_inclusive"
                | "strip_prefix"
        );
        visit::visit_expr_method_call(self, call);
    }

    fn visit_lit_str(&mut self, literal: &'ast syn::LitStr) {
        self.policy |= literal.value().rsplit(['/', '\\']).next() == Some("policy.json");
    }
}

fn test_only(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|attr| {
        attr.path().is_ident("test")
            || (attr.path().is_ident("cfg")
                && attr
                    .parse_args::<syn::Ident>()
                    .is_ok_and(|cfg| cfg == "test"))
    })
}

#[derive(Default)]
struct ParserSites {
    brief_or_map: bool,
    policy: bool,
}

impl ParserSites {
    fn inspect(&mut self, attrs: &[syn::Attribute], sig: &syn::Signature, body: &syn::Block) {
        if test_only(attrs) {
            return;
        }
        let mut usage = DocumentUse {
            has_text_input: sig.inputs.iter().any(|arg| {
                let syn::FnArg::Typed(arg) = arg else { return false };
                let ty = match arg.ty.as_ref() {
                    syn::Type::Reference(borrow) => borrow.elem.as_ref(),
                    ty => ty,
                };
                matches!(ty, syn::Type::Path(ty) if ty.path.is_ident("str") || ty.path.is_ident("String"))
            }),
            ..DocumentUse::default()
        };
        usage.visit_return_type(&sig.output);
        usage.visit_block(body);
        let named_parser = sig.ident == "parse_brief" || sig.ident == "parse_map";
        let decodes_text = usage.has_text_input && usage.splits_text;
        self.brief_or_map |=
            (named_parser || usage.brief_or_map) && (decodes_text || usage.deserializes);
        self.policy |= usage.policy && usage.deserializes;
    }
}

impl<'ast> Visit<'ast> for ParserSites {
    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        self.inspect(&item.attrs, &item.sig, &item.block);
    }

    fn visit_impl_item_fn(&mut self, item: &'ast syn::ImplItemFn) {
        self.inspect(&item.attrs, &item.sig, &item.block);
    }

    fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
        if !test_only(&item.attrs) {
            visit::visit_item_mod(self, item);
        }
    }

    fn visit_item_impl(&mut self, item: &'ast syn::ItemImpl) {
        if !test_only(&item.attrs) {
            visit::visit_item_impl(self, item);
        }
    }
}

fn misplaced_parsers(root: &Path) -> Vec<(String, &'static str)> {
    let mut violations = Vec::new();
    let mut stack = vec![root.join("src")];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let file = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                let text = fs::read_to_string(&path).unwrap();
                let syntax = syn::parse_file(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
                if !test_only(&syntax.attrs) {
                    let mut sites = ParserSites::default();
                    sites.visit_file(&syntax);
                    if sites.brief_or_map && file != BRIEF_MAP_BOUNDARY {
                        violations.push((file.clone(), BRIEF_MAP_BOUNDARY));
                    }
                    if sites.policy && file != POLICY_BOUNDARY {
                        violations.push((file, POLICY_BOUNDARY));
                    }
                }
            }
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
    "use crate::orch::Brief; fn decode(text: &str) -> Brief { Brief { goal: text.lines().collect() } }";
const MAP_DECODER: &str = "use crate::orch::Map; fn decode_map(text: &str) -> Map { text.lines().filter_map(|line| line.split_once('=')).collect() }";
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
        "use crate::engine::policy::Policy; fn unpack(raw: &[u8]) -> Result<Policy, Error> { serde_json::from_slice(raw) }",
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
        include_str!("../src/orch/parse.rs"),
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
        fn do_command(args: &[String]) -> i32 {
            let scope = args.iter().flat_map(|arg| arg.split(',')).map(str::to_owned).collect();
            submit(Brief { scope });
            0
        }
        #[cfg(test)] mod cases {
            fn parse_map(text: &str) -> Map { text.lines().collect() }
        }
    "#,
    );
    let violations = misplaced_parsers(root);
    assert!(
        violations.is_empty(),
        "forwarding a document or building a brief from CLI options must pass PR-02: {violations:?}"
    );
}

#[test]
fn boundary_scan_rejects_second_storage_policy_parser() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let other_impl = r#"
        impl Mirror {
            fn load(home: &Path) -> serde_json::Value {
                let path = home.join("storage").join("policy.json");
                serde_json::from_reader(File::open(path).unwrap()).unwrap()
            }
        }
    "#;
    write_source(
        root,
        STORAGE_POLICY_BOUNDARY,
        &format!("{}\n{other_impl}", include_str!("../src/storage/policy.rs")),
    );
    write_source(
        root,
        POLICY_BOUNDARY,
        r#"fn load(home: &Path) -> serde_json::Value {
            let bytes = fs::read(home.join("storage/policy.json")).unwrap();
            serde_json::from_slice(&bytes).unwrap()
        }"#,
    );
    assert_eq!(
        misplaced_parsers(root),
        [
            (POLICY_BOUNDARY.to_owned(), STORAGE_POLICY_BOUNDARY),
            (STORAGE_POLICY_BOUNDARY.to_owned(), STORAGE_POLICY_BOUNDARY),
        ],
        "only storage::Policy::load may decode storage/policy.json, including inside either policy file"
    );
}

#[test]
fn boundary_scan_rejects_second_desk_brief_parser() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let copied_parser = r#"
        use crate::modes::quick::Brief as Form;
        fn parse_brief(text: &str) -> Form {
            Form { goal: text.lines().collect(), ..Default::default() }
        }
    "#;
    write_source(
        root,
        DESK_BRIEF_BOUNDARY,
        &format!(
            "{}\nmod duplicate {{ {copied_parser} }}",
            include_str!("../src/desktop/ux/real/modes.rs")
        ),
    );
    write_source(root, BRIEF_MAP_BOUNDARY, copied_parser);
    assert_eq!(
        misplaced_parsers(root),
        [
            (DESK_BRIEF_BOUNDARY.to_owned(), DESK_BRIEF_BOUNDARY),
            (BRIEF_MAP_BOUNDARY.to_owned(), DESK_BRIEF_BOUNDARY),
        ],
        "only the desktop parse_brief may decode a Quick form, including inside either brief file"
    );
}

#[test]
fn boundary_scan_ignores_unrelated_policy_documents() {
    let temp = tempfile::tempdir().unwrap();
    write_source(
        temp.path(),
        "src/unrelated.rs",
        r#"
            use crate::sandbox::Policy;
            fn read_sandbox(home: &Path) -> Policy {
                serde_json::from_slice(&fs::read(home.join("sandbox/policy.json")).unwrap()).unwrap()
            }
            fn read_theme(home: &Path) -> serde_json::Value {
                let path = home.join("theme").join("policy.json");
                serde_json::from_reader(File::open(path).unwrap()).unwrap()
            }
        "#,
    );
    let violations = misplaced_parsers(temp.path());
    assert!(
        violations.is_empty(),
        "unrelated documents with the same filename or type name have their own identity: {violations:?}"
    );
}
