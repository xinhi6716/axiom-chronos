use crate::{
    base::{events, Failure, Res},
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
        crate::council::sandbox_guard::install_codex_launcher();
        crate::bridge::codex_tool::install_unit_services();
        crate::orch::ext::install_engine(crate::orch::ext::EngineCommands {
            arena: crate::engine::arena::command,
            help: crate::engine::pstack::help_command,
            sharpen: crate::engine::pstack::sharpen_command,
        });
        crate::seams::install_reframe(crate::engine::pstack_reframe::command)
            .expect("reframe seam installed once during composition");
        crate::session::run::install_owner_lint(|text| {
            crate::prose::lint(text, crate::prose::Profile::Owner)
                .into_iter()
                .map(|hit| (hit.rule, hit.line, hit.excerpt))
                .collect()
        });
        orch::packet::install_core_builder(crate::session::decision::build_core_packet);
        crate::orch::ext::install_steer(crate::service::steer::command);
        crate::orch::ext::install_lint(lint);
        crate::orch::ext::install_candidate_reviewer(crate::review::candidate::review);
        orch::brief_gate::install_comment_review(crate::engine::lanes::review_candidate_comments);
        orch::brief_gate::install_candidate_lint(|repo, base, head, layers, paths| {
            Ok(crate::slop::lint_candidate(repo, base, head, layers, paths)?
                .into_iter()
                .map(|v| {
                    let worker_text = v.for_worker();
                    let mut row = serde_json::json!({
                        "kind": "slop",
                        "path": v.file,
                        "line": v.line,
                        "rule": v.rule_id,
                        "rule_id": v.rule_id,
                        "location": format!("{}:{}", v.file, v.line),
                        "why": v.why,
                        "how": v.how,
                        "message": worker_text,
                        "for_worker": worker_text,
                    });
                    if v.kind == crate::slop::ViolationKind::Comment {
                        row["lane"] = serde_json::json!(crate::engine::lanes::Lane::CommentSicko.role());
                    }
                    row
                })
                .collect())
        });
        crate::orch::ext::install_setup(orch_upper);
        crate::install_cli_schedule_ports();
        crate::research_program::install_domain();
        crate::install_council_transport();
        crate::prose::install_command_factory(|program| crate::base::proc::cmd(program));
        crate::install_cli_evidence_gates();
        crate::laya::install_receipt_reader(|path| crate::storage::archive::read(path));
        crate::compose_graph();
        crate::compose_routines();
        for installed in [
            crate::seams::install_conflict_oracle(Box::new(
                crate::graph::conflicts::ConfiguredGraphConflictOracle,
            )),
            crate::council::MemberUsage::install_claude_call(),
            crate::seams::install_repo_ops(Box::new(crate::evolve::repo::LayaRepoOps)),
            review_stats::install_store_source(Box::new(OrchReviewStoreSource)),
        ] {
            if let Err(error) = installed {
                assert_eq!(error.kind, "seam_already_installed", "{error}");
            }
        }
    });
}

pub fn narrator_prose_passes(text: &str, digest: &str) -> bool {
    crate::prose::against_digest(text, digest).is_empty()
}

struct OrchReviewStoreSource;

fn complete_records(read: std::io::Result<Vec<u8>>) -> Res<Vec<u8>> {
    let mut bytes = match read {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Failure::new("io", e.to_string())),
    };
    let end = bytes.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    bytes.truncate(end);
    Ok(bytes)
}

fn table_lines<'a>(
    bytes: &'a [u8],
    header: &str,
    header_error: &str,
) -> Res<impl Iterator<Item = &'a str>> {
    let mut lines = std::str::from_utf8(bytes)
        .map_err(|e| Failure::new("io", e.to_string()))?
        .lines();
    if lines.next().is_some_and(|line| line != header) {
        return Err(Failure::new("invalid_argument", header_error));
    }
    Ok(lines.filter(|line| !line.is_empty()))
}

fn review_units(store: &Path) -> Res<Vec<(String, String, PathBuf)>> {
    let mut bytes = complete_records(fs::read(store.join("units.tsv")))?;
    bytes.retain(|&b| b != b'\r');
    let lines = table_lines(
        &bytes,
        "id\ttrack\tstate\tbranch\tpr\tsha\tbrief",
        "units.tsv has an invalid header",
    )?;
    lines
        .map(|line| {
            let fields: Vec<_> = line.split('\t').collect();
            let [id, _, state, _, _, _, brief] = fields.as_slice() else {
                return Err(Failure::new("invalid_argument", "units.tsv has a malformed row"));
            };
            Ok(((*id).into(), (*state).into(), PathBuf::from(brief)))
        })
        .collect()
}

fn fix_timestamps(store: &Path, unit: &str) -> Res<Vec<i64>> {
    crate::base::require_slug("unit", unit)?;
    let path = store.join("reports").join(format!("{unit}.evidence.tsv"));
    let bytes = complete_records(crate::storage::archive::read(&path))?;
    let lines = table_lines(
        &bytes,
        "kind\tcommand\texit_code\tcommit\tts",
        "invalid evidence header",
    )?;
    let mut timestamps = Vec::new();
    for line in lines {
        let fields: Vec<_> = line.split('\t').collect();
        let [kind, _, exit, _, ts] = fields.as_slice() else {
            return Err(Failure::new("invalid_argument", "malformed evidence row"));
        };
        exit.parse::<i32>()
            .map_err(|_| Failure::new("invalid_argument", "invalid evidence exit code"))?;
        if *kind == orch::FIXES_KIND {
            timestamps.extend(orch::receipts::parse_timestamp(ts));
        }
    }
    Ok(timestamps)
}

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
        let units: Vec<_> = review_units(store)?
            .into_iter()
            .map(|(id, state, _)| (id, state))
            .collect();
        let events = events::read_events(store, 0)?;
        let bytes = complete_records(fs::read(store.join("receipts/routing.jsonl")))?;
        let mut routing = HashMap::new();
        for line in bytes.split(|&b| b == b'\n').filter(|line| !line.is_empty()) {
            let r: orch::receipts::RoutingReceipt = serde_json::from_slice(line).map_err(|e| {
                Failure::new("invalid_argument", format!("invalid routing receipt: {e}"))
            })?;
            routing.insert(
                r.unit,
                (
                    r.model_used.unwrap_or(r.model_assigned),
                    r.effort.unwrap_or_default(),
                    r.risk.unwrap_or_default(),
                ),
            );
        }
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
        if events.iter().any(|event| event.kind == "review_recorded") {
            for (unit, _, brief) in review_units(store)? {
                let timestamps_ms = fix_timestamps(store, &unit)?;
                let Some(brief) = fs::read_to_string(brief)
                    .ok()
                    .and_then(|s| orch::parse_brief(&s).ok())
                else {
                    continue;
                };
                fixes.push(FixInput {
                    unit,
                    scope: brief.scope,
                    timestamps_ms,
                });
            }
        }
        Ok(ReviewInput { events, fixes })
    }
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
