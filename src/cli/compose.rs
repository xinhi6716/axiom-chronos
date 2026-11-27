use crate::{base::Res, orch};
use std::{path::Path, sync::OnceLock};

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::council::sandbox_guard::install_codex_launcher();
        crate::bridge::codex_tool::install_unit_services();
        crate::orch::ext::install_engine(crate::orch::ext::EngineCommands {
            arena: crate::engine::arena::command,
            help: crate::engine::pstack::help_command,
            sharpen: crate::engine::pstack::sharpen_command,
        });
        crate::install_cli_owner_lint();
        orch::packet::install_core_builder(crate::session::decision::build_core_packet);
        crate::orch::ext::install_steer(crate::service::steer::command);
        crate::orch::ext::install_lint(crate::cli_lint);
        crate::orch::ext::install_candidate_reviewer(crate::review::candidate::review);
        orch::brief_gate::install_comment_review(crate::engine::lanes::review_candidate_comments);
        crate::install_cli_candidate_lint();
        crate::orch::ext::install_setup(orch_upper);
        crate::install_cli_schedule_ports();
        crate::install_cli_engine_commands();
        crate::research_program::install_domain();
        crate::install_council_transport();
        crate::install_cli_evidence_gates();
        crate::install_cli_laya_receipt_reader();
        crate::compose_graph();
        crate::compose_routines();
        for installed in [
            crate::seams::install_conflict_oracle(Box::new(
                crate::graph::conflicts::ConfiguredGraphConflictOracle,
            )),
            crate::council::MemberUsage::install_claude_call(),
            crate::seams::install_repo_ops(Box::new(crate::evolve::repo::LayaRepoOps)),
            crate::install_cli_review_store(),
        ] {
            if let Err(error) = installed {
                assert_eq!(error.kind, "seam_already_installed", "{error}");
            }
        }
    });
}

pub fn narrator_prose_passes(text: &str, digest: &str) -> bool {
    crate::cli_narrator_prose_passes(text, digest)
}

pub(crate) fn orch_upper(store: &Path, args: &[String]) -> Option<Res<serde_json::Value>> {
    if let [command, unit, repo] = args {
        if command == "engine-review" {
            let result = (|| {
                let (home, _) = orch::store::storage_context(store)?;
                let bridge = crate::bridge::Bridge::new(crate::bridge::Config::from_home(Some(home)));
                crate::bridge::tools::engine_review(&bridge, store, unit, Path::new(repo))
            })();
            return Some(result);
        }
    }
    super::orch_upper(store, args)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seams::ClaudeRequest;
    use serde_json::{json, Value};
    use std::{fs, time::Duration};

    fn test_python() -> String {
        std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| {
            let names = if cfg!(windows) {
                ["python", "python3"]
            } else {
                ["python3", "python"]
            };
            names
                .into_iter()
                .find(|p| {
                    crate::base::proc::cmd(p)
                        .arg("--version")
                        .output()
                        .is_ok_and(|o| o.status.success())
                })
                .unwrap()
                .into()
        })
    }

    #[test]
    fn council_claude_adapter_invokes_cli_and_preserves_unknown_usage() {
        compose();
        let adapter = crate::seams::claude_call().expect("compose installs ClaudeCall");
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("script.json");
        let log = dir.path().join("log.jsonl");
        fs::write(
            &script,
            json!([{"match":"compose adapter test","reply":{"answer":"ok"}}]).to_string(),
        )
        .unwrap();
        let fake_member = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fakes/fake_member.py")
            .to_string_lossy()
            .into_owned();
        let base_cmd = vec![
            test_python(),
            "-I".into(),
            fake_member,
            format!("--fake-script={}", script.display()),
            format!("--fake-log={}", log.display()),
        ];
        let request = ClaudeRequest {
            command: base_cmd.clone(),
            model: "claude-experimental-x".into(),
            prompt: "compose adapter test".into(),
            cwd: dir.path().to_owned(),
            config_home: dir.path().to_owned(),
            data_home: dir.path().to_owned(),
            schema: json!({"type":"object","required":["answer"]}),
            timeout: Duration::from_secs(15),
        };
        let (answer, usage) = adapter.call(&request).unwrap();
        assert_eq!(answer, json!({"answer":"ok"}));
        assert_eq!(usage.model, "claude-experimental-x");
        assert_eq!(usage.usd, None);
        assert_eq!(usage.input_tokens, Some(7000));
        assert_eq!(usage.output_tokens, Some(500));

        let mut no_usage_cmd = base_cmd;
        no_usage_cmd.push("--fake-scenario=no-usage".into());
        let no_usage_request = ClaudeRequest {
            command: no_usage_cmd,
            ..request
        };
        let (answer2, usage2) = adapter.call(&no_usage_request).unwrap();
        assert_eq!(answer2, json!({"answer":"ok"}));
        assert_eq!(usage2.usd, None);
        assert_eq!(usage2.input_tokens, None);
        assert_eq!(usage2.output_tokens, None);

        let lines: Vec<Value> = fs::read_to_string(&log)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["prompt"], "compose adapter test");
        let argv = lines[0]["argv"].as_array().unwrap();
        assert!(argv.iter().any(|v| v == "--strict-mcp-config"));
        assert!(argv.iter().any(|v| v == "claude-experimental-x"));
    }
}
