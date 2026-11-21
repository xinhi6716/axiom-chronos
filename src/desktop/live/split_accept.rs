use super::*;
use crate::base::Res;
use crate::desktop;
use crate::desktop::model::{AppState, Usage};
use crate::desktop::ux::real::wiring::live::pools_refresh::with_app;
use gpui_kit::AppContext;
use gpui_kit::{App, Entity};
use std::fs;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

fn rust_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files.extend(rust_files(&path));
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
    files.sort();
    files
}

#[test]
fn exactly_one_service_background() {
    use syn::visit::Visit;

    #[derive(Default)]
    struct Definitions(usize);

    impl<'ast> Visit<'ast> for Definitions {
        fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
            if item.ident == "ServiceBackground" {
                self.0 += 1;
            }
            syn::visit::visit_item_struct(self, item);
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    let definitions: Vec<_> = rust_files(&root)
        .into_iter()
        .flat_map(|file| {
            let source = fs::read_to_string(&file).unwrap();
            let parsed = syn::parse_file(&source).unwrap_or_else(|err| {
                panic!("{}: {err}", file.display());
            });
            let mut definitions = Definitions::default();
            definitions.visit_file(&parsed);
            std::iter::repeat_n(file, definitions.0)
        })
        .collect();
    assert_eq!(
        definitions,
        [root.join("ux/real/background.rs")],
        "only the production wiring adapter defines ServiceBackground"
    );
}

#[test]
fn split_files_fit_the_source_budget() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/desktop");
    let mut files = vec![root.join("live.rs"), root.join("ornament.rs")];
    for dir in ["live", "ornament", "ux/real/wiring"] {
        let path = root.join(dir);
        if path.is_dir() {
            files.extend(rust_files(&path));
        }
    }
    let oversized: Vec<_> = files
        .iter()
        .filter_map(|path| {
            let lines = fs::read_to_string(path).unwrap().lines().count();
            (lines > 800).then_some((path, lines))
        })
        .collect();
    assert!(
        oversized.is_empty(),
        "desktop split exceeds 800 lines: {oversized:?}"
    );
}

#[test]
fn public_live_entry_points_resolve() {
    let _: fn(Entity<AppState>, PathBuf, &mut App) = connect;
    let _: fn(Entity<AppState>, PathBuf, Option<PathBuf>, &mut App) = desktop::connect_service;
    let _: fn(&Path, &mut AppState) -> Res<()> = smoke_read;
}

#[test]
fn connect_service_uses_the_installed_background() {
    const PROBE_HOME: &str = "AXIOM_SPLIT_ACCEPT_PROBE_HOME";
    if let Some(home) = std::env::var_os(PROBE_HOME) {
        background_connection_probe(PathBuf::from(home));
        return;
    }

    let home = tempfile::tempdir().unwrap();
    let cli = home.path().join("doctor_cli.py");
    fs::write(
        &cli,
        r#"from pathlib import Path
import sys

tool, *args = sys.argv[1:]
record = Path(__file__).parent
if tool == "claude" and args == ["plugin", "list", "--json"]:
    (record / "claude-plugins").touch()
    print("[]")
elif args == ["--version"]:
    (record / f"{tool}-version").touch()
    print({"claude": "2.1.281 (Claude Code)", "codex": "codex-cli 0.128.0"}.get(tool, "test"))
else:
    sys.exit(2)
"#,
    )
    .unwrap();
    let python = std::env::var("AXIOM_TEST_PYTHON")
        .unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
    let fake_cli = |tool: &str| {
        serde_json::json!([python, "-I", cli, tool]).to_string()
    };
    let test = format!("{}::connect_service_uses_the_installed_background", module_path!())
        .split_once("::")
        .unwrap()
        .1
        .to_owned();
    let output = crate::base::proc::cmd(std::env::current_exe().unwrap())
        .args(["--exact", &test, "--nocapture"])
        .env(PROBE_HOME, home.path())
        .env("AXIOM_HOME", home.path())
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env("CLAUDE_CONFIG_DIR", home.path().join("claude"))
        .env("AXIOM_CLAUDE_CMD", fake_cli("claude"))
        .env("AXIOM_CODEX_CMD", fake_cli("codex"))
        .env("AXIOM_AGY_CMD", fake_cli("agy"))
        .env("AXIOM_PWSH_CMD", fake_cli("pwsh"))
        .env("AXIOM_WSL_CMD", fake_cli("wsl"))
        .env_remove("AXIOM_DATA_HOME")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "the isolated connect_service test must pass: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    assert!(
        ["claude-version", "claude-plugins", "codex-version"]
            .iter()
            .all(|name| home.path().join(name).is_file()),
        "real connect_service diagnostics must call the per-test fake CLIs",
    );
}

fn background_connection_probe(home: PathBuf) {
    use desktop::ux::{real::wiring, seams::FakeBackground};

    let probe_home = home.clone();
    with_app(move |cx| {
        cx.set_global(desktop::settings::Store::at(None));
        let background = Arc::new(FakeBackground::new(true));
        let mut state = desktop::demo::state();
        state.ux.seams = wiring::production(&home, &home);
        state.ux.seams.background = Some(background.clone());
        let state = cx.new(|_| state);
        connect_service(state.clone(), home.clone(), None, cx);

        let state = state.read(cx);
        state
            .backend
            .as_ref()
            .unwrap()
            .shutdown(Duration::from_secs(5));
        let installed = state.ux.seams.background.as_ref().unwrap();
        let _ = installed.detach(&["connected-wish".into()]);
        assert_eq!(
            background.detached(),
            ["connected-wish"],
            "connect_service preserves the background selected by wiring"
        );
        assert_eq!(
            state
                .backend
                .as_ref()
                .unwrap()
                .quit_service(true)
                .unwrap_err()
                .kind,
            "unsupported",
            "the backend routes quit through the same installed background"
        );
        assert!(desktop::shell::service_backed(state));
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline && !probe_home.join("claude-plugins").is_file() {
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn projected_usage(logs: &[Vec<serde_json::Value>]) -> Option<Usage> {
    let home = tempfile::tempdir().unwrap();
    let write = |path: &str, contents: String| {
        let path = home.path().join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    };
    write(
        "goals/session.json",
        serde_json::json!({
            "wish": "Inspect usage",
            "status": "active",
            "project": "fixture",
            "cwd": home.path(),
        })
        .to_string(),
    );
    for (i, rows) in logs.iter().enumerate() {
        let events = std::iter::once(
            serde_json::json!({"type":"system","subtype":"init","session_id":"session"}),
        )
        .chain(rows.iter().cloned());
        write(
            &format!("logs/20261109-1{i}0000-wish.jsonl"),
            events.map(|row| format!("{row}\n")).collect(),
        );
    }
    let mut state = desktop::demo::state();
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        smoke_read(home.path(), &mut state).unwrap();
        state
            .runs
            .iter()
            .find(|run| run.session.as_ref() == "session")
            .unwrap()
            .usage
            .clone()
    }))
    .ok()
}

#[test]
fn claude_model_total_overflow_stays_unknown() {
    let report = serde_json::json!({"type":"result","modelUsage":{
        "claude-sonnet-5-5":{"inputTokens":u64::MAX,"cacheReadInputTokens":0,"cacheCreationInputTokens":0,"outputTokens":1}
    }});
    let fields = projected_usage(&[vec![report]]).and_then(|usage| {
        usage
            .models
            .first()
            .map(|row| (row.input, row.output, row.total))
    });
    assert_eq!(
        fields,
        Some((Some(u64::MAX), Some(1), None)),
        "an overflowing Claude total leaves the individually reported counts intact"
    );
}

#[test]
fn codex_model_rollup_overflow_stays_unknown() {
    let run = |input: u64, output: u64| {
        vec![
            serde_json::json!({"type":"assistant","message":{"id":"a","model":"claude-sonnet-5-5",
                "content":[{"type":"tool_use","id":"c","name":"mcp__plugin_chronos_bridge__codex_run","input":{}}]}}),
            serde_json::json!({"type":"user","message":{"content":[
                {"type":"tool_result","tool_use_id":"c","content":serde_json::json!({
                    "status":"completed","model":"gpt-6.1-terra",
                    "usage":{"inputTokens":input,"cachedInputTokens":0,"outputTokens":output}
                }).to_string()}
            ]}}),
        ]
    };
    let fields = projected_usage(&[run(u64::MAX, 0), run(1, 1)]).and_then(|usage| {
        usage
            .models
            .iter()
            .find(|row| row.model.as_ref() == "gpt-6.1-terra")
            .map(|row| (row.input, row.cached, row.output, row.total, row.usd))
    });
    assert_eq!(
        fields,
        Some((None, Some(0), Some(1), None, None)),
        "Codex rollups leave overflowing counts and derived cost unknown"
    );
}
