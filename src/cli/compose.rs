use crate::{
    base::{events, Res},
    orch,
    usage::review_stats::{self, FirstPassInput, FixInput, ReviewInput, StoreSource},
};
use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::orch::ext::install_steer(crate::service::steer::command);
        crate::orch::ext::install_lint(lint);
        crate::seams::install_claude_call(Box::new(CouncilClaudeCall))
            .expect("compose ClaudeCall");
        crate::seams::install_repo_ops(Box::new(crate::evolve::repo::LayaRepoOps))
            .expect("compose RepoOps");
        review_stats::install_store_source(Box::new(OrchReviewStoreSource))
            .expect("compose review_stats StoreSource");
    });
}

struct CouncilClaudeCall;

impl crate::seams::ClaudeCall for CouncilClaudeCall {
    fn call(
        &self,
        request: &crate::seams::ClaudeRequest,
    ) -> Res<(serde_json::Value, crate::seams::CallUsage)> {
        let (value, usage) = crate::council::claude_call(
            &Ok(request.command.clone()),
            &request.model,
            request.prompt.clone(),
            &request.cwd,
            &request.schema,
            request.timeout,
        )?;
        let observed =
            usage.usd.is_some() || usage.input_tokens > 0 || usage.output_tokens > 0;
        Ok((
            value,
            crate::seams::CallUsage {
                model: usage.model,
                usd: usage.usd,
                input_tokens: observed.then_some(usage.input_tokens),
                output_tokens: observed.then_some(usage.output_tokens),
            },
        ))
    }
}

struct OrchReviewStoreSource;

impl StoreSource for OrchReviewStoreSource {
    fn wish_stores(&self, root: &Path) -> Vec<PathBuf> {
        orch::wish_stores(root)
    }

    fn load_first_pass(&self, store: &Path) -> Res<FirstPassInput> {
        if !store.is_dir() {
            return Ok(FirstPassInput {
                events: vec![],
                units: vec![],
                routing: HashMap::new(),
                self_check_fixes: HashSet::new(),
            });
        }
        let units: Vec<_> = if store.join("units.tsv").exists() {
            orch::read_units(store)?
                .into_iter()
                .map(|u| (u.id, u.state))
                .collect()
        } else {
            vec![]
        };
        let events = events::read_events(store, 0)?;
        let routing = orch::receipts::read_routing(store)?
            .into_iter()
            .map(|r| {
                (
                    r.unit,
                    (
                        r.model_used.unwrap_or(r.model_assigned),
                        r.effort.unwrap_or_default(),
                        r.risk.unwrap_or_default(),
                    ),
                )
            })
            .collect();
        let self_check_fixes = review_stats::self_check_fixes(store, &units, &events);
        Ok(FirstPassInput {
            events,
            units,
            routing,
            self_check_fixes,
        })
    }

    fn load_reviews(&self, store: &Path) -> Res<ReviewInput> {
        if !store.is_dir() {
            return Ok(ReviewInput {
                events: vec![],
                fixes: vec![],
            });
        }
        let events = events::read_events(store, 0)?;
        let mut fixes = Vec::new();
        if events.iter().any(|event| event.kind == "review_recorded")
            && store.join("units.tsv").exists()
        {
            for unit in orch::read_units(store)? {
                let evidence = orch::evidence(store, &unit.id)?;
                let Some(brief) = fs::read_to_string(&unit.brief)
                    .ok()
                    .and_then(|s| orch::parse_brief(&s).ok())
                else {
                    continue;
                };
                fixes.push(FixInput {
                    unit: unit.id,
                    scope: brief.scope,
                    timestamps_ms: evidence
                        .iter()
                        .filter(|e| e.kind == orch::FIXES_KIND)
                        .filter_map(|e| orch::receipts::parse_timestamp(&e.ts))
                        .collect(),
                });
            }
        }
        Ok(ReviewInput { events, fixes })
    }
}

fn lint(args: &[String]) -> Option<i32> {
    if args.iter().any(|arg| arg == "--prose") {
        Some(crate::prose::command(args))
    } else if args.iter().any(|arg| arg == "--code") {
        Some(crate::slop::command(args))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::seams::ClaudeRequest;
    use serde_json::{json, Value};
    use std::time::Duration;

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
