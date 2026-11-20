use axiom::engine::pstack::{self, UnitAttrs};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};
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

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Document {
    OrchBrief,
    OrchMap,
    DeskBriefForm,
    EnginePolicy,
    StoragePolicy,
}

use Document::*;

const DOCUMENT_PARSERS: [(Document, &str, &str); 5] = [
    (OrchBrief, BRIEF_MAP_BOUNDARY, "parse_brief"),
    (OrchMap, BRIEF_MAP_BOUNDARY, "parse_map"),
    (DeskBriefForm, DESK_BRIEF_BOUNDARY, "parse_brief"),
    (EnginePolicy, POLICY_BOUNDARY, "load"),
    (StoragePolicy, STORAGE_POLICY_BOUNDARY, "Policy::load"),
];

fn document_type(path: &str) -> Option<Document> {
    match path {
        "crate::orch::Brief" | "crate::orch::parse::Brief" => Some(OrchBrief),
        "crate::orch::Map" | "crate::orch::parse::Map" => Some(OrchMap),
        "crate::modes::quick::Brief" => Some(DeskBriefForm),
        "crate::engine::policy::Policy" => Some(EnginePolicy),
        "crate::storage::Policy" | "crate::storage::policy::Policy" => Some(StoragePolicy),
        _ => None,
    }
}

fn qualified(prefix: &str, name: &str) -> String {
    match name {
        "crate" | "axiom" => "crate".into(),
        "self" => prefix.to_owned(),
        "super" => prefix.rsplit_once("::").map_or(prefix, |(p, _)| p).into(),
        _ => format!("{prefix}::{name}"),
    }
}

fn import_names(tree: &syn::UseTree, prefix: &str, names: &mut BTreeMap<String, String>) {
    use syn::UseTree;
    match tree {
        UseTree::Path(p) => import_names(&p.tree, &qualified(prefix, &p.ident.to_string()), names),
        UseTree::Group(g) => {
            for item in &g.items {
                import_names(item, prefix, names);
            }
        }
        UseTree::Name(n) => {
            let path = qualified(prefix, &n.ident.to_string());
            let local = path.rsplit("::").next().unwrap();
            names.insert(local.to_owned(), path);
        }
        UseTree::Rename(r) => {
            names.insert(
                r.rename.to_string(),
                qualified(prefix, &r.ident.to_string()),
            );
        }
        UseTree::Glob(_) => {
            for name in ["Brief", "Map", "Policy"] {
                let path = qualified(prefix, name);
                if document_type(&path).is_some() {
                    names.insert(name.into(), path);
                }
            }
        }
    }
}

struct Namespace<'a> {
    module: &'a str,
    imports: BTreeMap<String, String>,
}

impl Namespace<'_> {
    fn resolve(&self, path: &syn::Path) -> String {
        let mut segments = path.segments.iter().map(|s| s.ident.to_string());
        let first = segments.next().unwrap();
        let base = self
            .imports
            .get(&first)
            .cloned()
            .unwrap_or_else(|| qualified(self.module, &first));
        segments.fold(base, |prefix, name| qualified(&prefix, &name))
    }
}

struct DocumentUse<'a> {
    namespace: &'a Namespace<'a>,
    self_type: Option<Document>,
    documents: BTreeSet<Document>,
    paths: BTreeMap<String, String>,
    has_text_input: bool,
    splits_text: bool,
    deserializes: bool,
    desk_scope: bool,
    desk_verify: bool,
}

impl DocumentUse<'_> {
    fn path_value(&self, expr: &syn::Expr) -> Option<String> {
        use syn::Expr;
        match expr {
            Expr::Lit(lit) => match &lit.lit {
                syn::Lit::Str(s) => Some(s.value().replace('\\', "/")),
                _ => None,
            },
            Expr::Reference(r) => self.path_value(&r.expr),
            Expr::Path(p) => {
                let name = p.path.get_ident()?.to_string();
                Some(self.paths.get(&name).cloned().unwrap_or(name))
            }
            Expr::MethodCall(m) if m.method == "join" => {
                let suffix = self.path_value(m.args.first()?)?;
                Some(match self.path_value(&m.receiver) {
                    Some(dir) => format!("{dir}/{suffix}"),
                    None => suffix,
                })
            }
            Expr::Call(c) => {
                let Expr::Path(p) = c.func.as_ref() else {
                    return None;
                };
                if self.namespace.resolve(&p.path) == "crate::storage::dir" {
                    return Some("storage".into());
                }
                let mut names = p.path.segments.iter().rev().map(|s| &s.ident);
                match (names.next(), names.next()) {
                    (Some(f), Some(ty))
                        if (f == "new" && ty == "Path") || (f == "from" && ty == "PathBuf") =>
                    {
                        self.path_value(c.args.first()?)
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }
}

impl<'ast> Visit<'ast> for DocumentUse<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        if let Some(last) = path.segments.last() {
            if last.arguments.is_empty() {
                let doc = if path.is_ident("Self") {
                    self.self_type
                } else {
                    document_type(&self.namespace.resolve(path))
                };
                self.documents.extend(doc);
            }
            match last.ident.to_string().as_str() {
                "read_to_string" | "from_utf8" | "from_utf8_lossy" => self.has_text_input = true,
                "from_slice" | "from_str" | "from_reader" | "deserialize" => {
                    self.deserializes = true;
                }
                _ => {}
            }
        }
        visit::visit_path(self, path);
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        if let (syn::Pat::Ident(name), Some(init)) = (&local.pat, &local.init) {
            let var = name.ident.to_string();
            if let Some(path) = self.path_value(&init.expr) {
                self.paths.insert(var, path);
            } else {
                self.paths.remove(&var);
            }
        }
        visit::visit_local(self, local);
    }

    fn visit_expr_call(&mut self, call: &'ast syn::ExprCall) {
        if let syn::Expr::Path(p) = call.func.as_ref() {
            let name = &p.path.segments.last().unwrap().ident;
            if name == "read" || name == "read_to_string" || name == "open" {
                if let Some(path) = call.args.first().and_then(|arg| self.path_value(arg)) {
                    let mut parts = path.rsplit('/');
                    let doc = match (parts.next(), parts.next()) {
                        (Some("policy.json"), Some("storage")) => Some(StoragePolicy),
                        (Some("policy.json"), Some("store")) => Some(EnginePolicy),
                        _ => None,
                    };
                    self.documents.extend(doc);
                }
            }
        }
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
        let method = call.method.to_string();
        if method == "strip_prefix" {
            match call
                .args
                .first()
                .and_then(|arg| self.path_value(arg))
                .as_deref()
            {
                Some("SCOPE ") => self.desk_scope = true,
                Some("VERIFY ") => self.desk_verify = true,
                _ => {}
            }
        }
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

struct ParserSites<'a> {
    namespace: Namespace<'a>,
    found: Vec<(Document, String)>,
}

impl ParserSites<'_> {
    fn inspect(
        &mut self,
        scope: &str,
        self_type: Option<Document>,
        attrs: &[syn::Attribute],
        sig: &syn::Signature,
        body: &syn::Block,
    ) {
        if test_only(attrs) {
            return;
        }
        let mut usage = DocumentUse {
            namespace: &self.namespace,
            self_type,
            documents: BTreeSet::new(),
            paths: BTreeMap::new(),
            splits_text: false,
            deserializes: false,
            desk_scope: false,
            desk_verify: false,
            has_text_input: sig.inputs.iter().any(|arg| {
                let syn::FnArg::Typed(arg) = arg else { return false };
                let ty = match arg.ty.as_ref() {
                    syn::Type::Reference(borrow) => borrow.elem.as_ref(),
                    ty => ty,
                };
                matches!(ty, syn::Type::Path(ty) if ty.path.is_ident("str") || ty.path.is_ident("String"))
            }),
        };
        usage.visit_return_type(&sig.output);
        usage.visit_block(body);
        if usage.desk_scope && usage.desk_verify {
            usage.documents.insert(DeskBriefForm);
        }
        let decodes_text = usage.has_text_input && usage.splits_text;
        for document in usage.documents {
            let decodes = match document {
                OrchBrief | OrchMap | DeskBriefForm => decodes_text || usage.deserializes,
                EnginePolicy | StoragePolicy => usage.deserializes,
            };
            if decodes {
                self.found.push((document, format!("{scope}{}", sig.ident)));
            }
        }
    }
}

fn module_parsers(module: &str, scope: &str, items: &[syn::Item]) -> Vec<(Document, String)> {
    let mut imports = BTreeMap::new();
    for item in items {
        if let syn::Item::Use(u) = item {
            if !test_only(&u.attrs) {
                import_names(&u.tree, module, &mut imports);
            }
        }
    }
    let mut sites = ParserSites {
        namespace: Namespace { module, imports },
        found: Vec::new(),
    };
    for item in items {
        match item {
            syn::Item::Fn(f) => sites.inspect(scope, None, &f.attrs, &f.sig, &f.block),
            syn::Item::Impl(i) if !test_only(&i.attrs) => {
                let (mut owner, self_type) = match i.self_ty.as_ref() {
                    syn::Type::Path(p) => (
                        p.path
                            .segments
                            .iter()
                            .map(|s| s.ident.to_string())
                            .collect::<Vec<_>>()
                            .join("::"),
                        document_type(&sites.namespace.resolve(&p.path)),
                    ),
                    _ => ("<impl>".into(), None),
                };
                if let Some((_, trait_path, _)) = &i.trait_ {
                    owner = format!("<{owner} as {}>", sites.namespace.resolve(trait_path));
                }
                let prefix = format!("{scope}{owner}::");
                for member in &i.items {
                    if let syn::ImplItem::Fn(f) = member {
                        sites.inspect(&prefix, self_type, &f.attrs, &f.sig, &f.block);
                    }
                }
            }
            syn::Item::Mod(m) if !test_only(&m.attrs) => {
                if let Some((_, children)) = &m.content {
                    sites.found.extend(module_parsers(
                        &format!("{module}::{}", m.ident),
                        &format!("{scope}{}::", m.ident),
                        children,
                    ));
                }
            }
            _ => {}
        }
    }
    sites.found
}

#[derive(Debug)]
struct ParserSite {
    document: Document,
    file: String,
    parser: String,
}

fn parser_sites(root: &Path) -> Vec<ParserSite> {
    let mut sites = Vec::new();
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
                    let relative = file
                        .strip_prefix("src/")
                        .unwrap()
                        .strip_suffix(".rs")
                        .unwrap();
                    let module = relative
                        .strip_suffix("/mod")
                        .unwrap_or(relative)
                        .replace('/', "::");
                    for (document, parser) in
                        module_parsers(&format!("crate::{module}"), "", &syntax.items)
                    {
                        sites.push(ParserSite {
                            document,
                            file: file.clone(),
                            parser,
                        });
                    }
                }
            }
        }
    }
    sites
}

fn misplaced_sites(sites: &[ParserSite]) -> Vec<(String, &'static str)> {
    let mut violations = Vec::new();
    for (document, file, parser) in DOCUMENT_PARSERS {
        for site in sites.iter().filter(|s| s.document == document) {
            if site.file != file || site.parser != parser {
                eprintln!(
                    "{document:?} decoded by {}::{}, expected {file}::{parser}",
                    site.file, site.parser
                );
                violations.push((site.file.clone(), file));
            }
        }
    }
    violations.sort();
    violations
}

fn misplaced_parsers(root: &Path) -> Vec<(String, &'static str)> {
    misplaced_sites(&parser_sites(root))
}

#[test]
fn policy_json_parsed_only_in_policy_rs() {
    let sites = parser_sites(Path::new(env!("CARGO_MANIFEST_DIR")));
    let violations = misplaced_sites(&sites);
    assert!(
        violations.is_empty(),
        "PR-02 found document parsers outside their boundaries (source, required boundary): {violations:#?}"
    );
    for (document, file, parser) in DOCUMENT_PARSERS {
        assert_eq!(
            sites.iter().filter(|s| s.document == document).count(),
            1,
            "PR-02 requires one {document:?} parser at {file}::{parser}"
        );
    }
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
        let root = root.join("store");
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
        use crate::{engine::policy::Policy, orch::Brief};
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
            use crate::orch::Map;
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
    write_source(
        root,
        "src/form_copy.rs",
        r#"fn decode_form(text: &str) -> (Vec<&str>, Vec<&str>) {
            let scope = text.lines().filter_map(|l| l.strip_prefix("SCOPE ")).collect();
            let verify = text.lines().filter_map(|l| l.strip_prefix("VERIFY ")).collect();
            (scope, verify)
        }"#,
    );
    assert_eq!(
        misplaced_parsers(root),
        [
            (DESK_BRIEF_BOUNDARY.to_owned(), DESK_BRIEF_BOUNDARY),
            ("src/form_copy.rs".to_owned(), DESK_BRIEF_BOUNDARY),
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
            fn read_plugin(config_dir: &Path) -> serde_json::Value {
                let path = config_dir.join("policy.json");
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
