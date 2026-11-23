use axiom::engine::policy::*;
#[test]
fn worker_model_setting_is_refused() {
    let d = tempfile::tempdir().unwrap();
    let error = set(d.path(), "models.worker.sol", "owner-model").unwrap_err();
    assert_eq!(error.kind, "invalid_argument");
    assert!(error.message.contains("chosen per unit"));
}
#[test]
fn defaults_when_nothing_set() {
    let d = tempfile::tempdir().unwrap();
    let e = effective_models(None, d.path()).unwrap();
    assert_eq!(e.version, "default:0");
    assert_eq!(e.models.self_check.tier, "sol");
    assert_eq!(e.models.self_check.effort, "xhigh");
    assert_eq!(e.models.reviewer.tier, "astra");
    assert_eq!(e.models.reviewer.effort, "max");
    assert_eq!(
        (
            &*e.models.core.planning,
            &*e.models.core.build,
            &*e.models.core.escalation,
            &*e.models.core.close
        ),
        ("opus", "sonnet", "opus", "opus")
    );
    assert!(e.models.worker.is_empty());
}
#[test]
fn global_used_without_policy_models() {
    let h = tempfile::tempdir().unwrap();
    let d = tempfile::tempdir().unwrap();
    let mut m = Models::default();
    assert_eq!(save_global_models(h.path(), &m).unwrap(), 1);
    m.core.build = "haiku".into();
    assert_eq!(save_global_models(h.path(), &m).unwrap(), 2);
    let e = effective_models(Some(h.path()), d.path()).unwrap();
    assert_eq!(e.version, "global:2");
    assert_eq!(e.models, m);
}
#[test]
fn policy_beats_global() {
    let h = tempfile::tempdir().unwrap();
    let d = tempfile::tempdir().unwrap();
    save_global_models(h.path(), &Models::default()).unwrap();
    set(d.path(), "models.core.build", "haiku").unwrap();
    let e = effective_models(Some(h.path()), d.path()).unwrap();
    assert_eq!(e.version, "policy:1");
    assert_eq!(e.models.core.build, "haiku");
}
#[test]
fn set_accepts_valid_keys() {
    let d = tempfile::tempdir().unwrap();
    for (i, (k, v)) in [
        ("models.self_check", "sol/max"),
        ("models.reviewer", "astra/high"),
        ("models.core.build", "haiku"),
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(set(d.path(), k, v).unwrap().version, i as u64 + 1);
    }
    let m = load(d.path()).unwrap().models.unwrap();
    assert_eq!(m.self_check.effort, "max");
    assert_eq!(m.reviewer.effort, "high");
    assert_eq!(m.core.build, "haiku");
    assert!(m.worker.is_empty());
}
#[test]
fn invalid_values_change_nothing() {
    let d = tempfile::tempdir().unwrap();
    set(d.path(), "pm_qa", "on").unwrap();
    let p = d.path().join("policy.json");
    let before = std::fs::read(&p).unwrap();
    for (k, v) in [
        ("models.self_check", "ultra"),
        ("models.self_check", "sol"),
        ("models.self_check", "foo/high"),
        ("models.self_check", "luna/high"),
        ("models.core.verify", "x"),
        ("models.core.build", ""),
        ("models.worker.luna", "x"),
        ("models.worker.sol", "a b"),
    ] {
        assert_eq!(set(d.path(), k, v).unwrap_err().kind, "invalid_argument");
        assert_eq!(std::fs::read(&p).unwrap(), before);
    }
}
#[test]
fn unknown_models_field_rejected() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("policy.json"), r#"{"models":{"bogus":1}}"#).unwrap();
    assert_eq!(load(d.path()).unwrap_err().kind, "invalid_argument");
}
#[test]
fn old_policy_unchanged() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join("policy.json"), "{}").unwrap();
    assert_eq!(load(d.path()).unwrap(), Policy::default());
    assert_eq!(
        effective_models(None, d.path()).unwrap().version,
        "default:0"
    );
}
mod common;

#[test]
fn engine_role_spend_preserves_unknown_codex_tokens() {
    use axiom::engine::{budgets::Role, calls};
    use serde_json::{json, Value};

    for (usage, input) in [("none", Value::Null), ("input-only", json!(0))] {
        let d = tempfile::tempdir().unwrap();
        let store = d.path();
        let server = axiom::codex::AppServer::new(common::fake_codex(&[
            &format!("--fake-usage={usage}"),
        ]))
        .with_slots_home(store.join("slots"));
        let call = calls::EngineCall {
            role: Role::Verifier,
            case: "usage",
            pack: "evidence".into(),
            cwd: store,
            schema: json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}}),
            timeout_s: 10,
        };
        assert_eq!(calls::codex_low(&server, store, &call).unwrap(), json!({"answer":"ok"}));
        let events = axiom::orch::events::read_events(store, 0).unwrap();
        let spent: Vec<_> = events.iter().filter(|e| e.kind == "role_spend").collect();
        assert_eq!(spent.len(), 1);
        for (field, expected) in [("input_tokens", input), ("output_tokens", Value::Null), ("usd", Value::Null)] {
            assert_eq!(spent[0].data.get(field), Some(&expected),
                "{usage}: engine Codex {field} must preserve the reported value or null");
        }
    }
}
#[test]
fn default_worker_refuses_legacy_only_catalog() {
    use axiom::codex::routing::snapshot_path;
    let d = common::temp();
    std::fs::write(
        d.path().join("units.tsv"),
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t\n",
    ).unwrap();
    let brief = axiom::orch::parse::parse_brief(
        "GOAL test\nSCOPE src/a\nVERIFY test\nRISK trivial\n",
    ).unwrap();
    let result = axiom::orch::brief_gate::for_attempt(
        &server(d.path(), "gpt-6.1-sol"), d.path(), "u", "a", "terra", &brief, None,
        || axiom::engine::policy::effective_models(None, d.path()).map(|settings| settings.version),
    );
    assert_eq!(
        result.as_ref().err().map(|e| e.kind.as_str()),
        Some("model_not_found"),
        "a legacy-only catalog must not supply the default worker model: {result:?}"
    );
    assert!(!snapshot_path(d.path(), "u").exists());
}

#[test]
fn paper_default_uses_current_astra() {
    assert_eq!(
        axiom::paper::models::PassModels::default().astra_draft,
        "gpt-6.2-astra",
        "paper Astra default ID"
    );
}

#[test]
fn production_defaults_have_no_legacy_codex_ids() {
    use syn::visit::{self, Visit};

    struct Legacy<'a> {
        pattern: &'a regex::Regex,
        ids: Vec<String>,
    }

    impl<'ast> Visit<'ast> for Legacy<'_> {
        fn visit_item_mod(&mut self, item: &'ast syn::ItemMod) {
            let test_only = item.attrs.iter().any(|attr| {
                attr.path().is_ident("cfg")
                    && attr.parse_args::<syn::Path>().is_ok_and(|path| path.is_ident("test"))
            });
            if !test_only {
                visit::visit_item_mod(self, item);
            }
        }

        fn visit_lit_str(&mut self, literal: &'ast syn::LitStr) {
            let value = literal.value();
            if self.pattern.is_match(&value) {
                self.ids.push(value);
            }
        }

        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            self.scan_tokens(mac.tokens.clone());
        }
    }

    impl Legacy<'_> {
        fn scan_tokens(&mut self, tokens: proc_macro2::TokenStream) {
            use proc_macro2::TokenTree;
            for token in tokens {
                match token {
                    TokenTree::Group(group) => self.scan_tokens(group.stream()),
                    TokenTree::Literal(literal) => {
                        if let Ok(value) = syn::parse_str::<syn::LitStr>(&literal.to_string()) {
                            self.visit_lit_str(&value);
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    let src = common::repo_root().join("src");
    let mut directories = vec![src.clone()];
    let pattern = regex::Regex::new(r"(?i)\bgpt-6(?:\.[01])?-(?:sol|astra|terra|luna)\b").unwrap();
    let mut stale = Vec::new();
    while let Some(dir) = directories.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let relative = path.strip_prefix(&src).unwrap();
            if relative.starts_with("council") || relative.starts_with("desktop")
                || relative == std::path::Path::new("base").join("price.rs")
            {
                continue;
            }
            if path.is_dir() {
                directories.push(path);
            } else if path.extension().is_some_and(|ext| ext == "rs")
                && !path.file_stem().unwrap().to_string_lossy().ends_with("_tests")
            {
                let text = std::fs::read_to_string(&path).unwrap();
                if pattern.is_match(&text) {
                    let mut scanner = Legacy { pattern: &pattern, ids: Vec::new() };
                    scanner.visit_file(&syn::parse_file(&text).unwrap());
                    for id in scanner.ids {
                        stale.push(format!("{}: {id}", relative.display()));
                    }
                }
            }
        }
    }
    stale.sort();
    assert!(stale.is_empty(), "legacy Codex IDs in production defaults: {stale:?}");
}

fn server(d: &std::path::Path, catalog: &str) -> axiom::codex::rpc::AppServer {
    let w = d.join("wrapper.py");
    std::fs::write(&w, "import os,runpy,sys\nos.environ['FAKE_CODEX_MODELS']=sys.argv[1]\nsys.argv=sys.argv[2:]\nrunpy.run_path(sys.argv[0],run_name='__main__')\n").unwrap();
    axiom::codex::rpc::AppServer::new(vec![
        common::python(),
        w.to_string_lossy().into_owned(),
        catalog.into(),
        common::repo_root()
            .join("tests/fakes/fake_codex.py")
            .to_string_lossy()
            .into_owned(),
    ])
}
fn attempt(
    s: &axiom::codex::rpc::AppServer,
    d: &std::path::Path,
    id: &str,
) -> axiom::codex::routing::RoutingSnapshot {
    if !d.join("units.tsv").exists() {
        std::fs::write(
            d.join("units.tsv"),
            "id\ttrack\tstate\tbranch\tpr\tsha\tbrief\nu\tm\tpending\t\t\t\t\n",
        )
        .unwrap();
    }
    let b = axiom::orch::parse::parse_brief(
        "GOAL test\nSCOPE src/a\nVERIFY test\nTIER sol\nEFFORT high\n",
    )
    .unwrap();
    axiom::orch::brief_gate::for_attempt(s, d, "u", id, "terra", &b, None, || {
        effective_models(None, d).map(|settings| settings.version)
    }).unwrap()
}
#[test]
fn legacy_worker_override_ignored() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Policy::default();
    let mut models = Models::default();
    models.worker.insert("sol".into(), "custom-id".into());
    p.models = Some(models);
    p.version = 1;
    save(d.path(), &p).unwrap();
    let s = server(d.path(), "gpt-6.2-sol");
    let r = attempt(&s, d.path(), "a");
    assert_eq!(r.model, "gpt-6.2-sol");
    assert_eq!(r.settings_version.as_deref(), Some("policy:1"));
}
#[test]
fn started_attempt_keeps_snapshot() {
    let d = tempfile::tempdir().unwrap();
    set(d.path(), "models.core.build", "first").unwrap();
    let s = server(d.path(), "gpt-6.2-sol");
    let a = attempt(&s, d.path(), "a");
    set(d.path(), "models.core.build", "second").unwrap();
    assert_eq!(attempt(&s, d.path(), "a"), a);
    let b = attempt(&s, d.path(), "b");
    assert_eq!(b.model, "gpt-6.2-sol");
    assert_eq!(b.settings_version.as_deref(), Some("policy:2"));
}
#[test]
fn worker_none_removes() {
    let d = tempfile::tempdir().unwrap();
    let mut p = Policy::default();
    let mut models = Models::default();
    models.worker.insert("sol".into(), "custom".into());
    p.models = Some(models);
    save(d.path(), &p).unwrap();
    set(d.path(), "models.worker.sol", "none").unwrap();
    assert!(load(d.path()).unwrap().models.unwrap().worker.is_empty());
    assert_eq!(
        attempt(&server(d.path(), "gpt-6.2-sol"), d.path(), "b").model,
        "gpt-6.2-sol"
    );
}
#[test]
fn global_write_atomic() {
    let h = tempfile::tempdir().unwrap();
    let mut m = Models::default();
    save_global_models(h.path(), &m).unwrap();
    let p = h.path().join("settings/models.json");
    let before = std::fs::read(&p).unwrap();
    m.self_check.tier = "luna".into();
    assert_eq!(
        save_global_models(h.path(), &m).unwrap_err().kind,
        "invalid_argument"
    );
    assert_eq!(std::fs::read(&p).unwrap(), before);
    assert_eq!(std::fs::read_dir(p.parent().unwrap()).unwrap().count(), 1);
}
