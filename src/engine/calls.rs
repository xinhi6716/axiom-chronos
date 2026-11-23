use super::{
    budgets::{self, Role},
    kinds::prompt_head,
};
use crate::{
    base::{self, Failure, Res},
    codex::{AppServer, RunRequest},
    seams::{self, ClaudeRequest},
    usage::price,
};
use serde_json::{json, Value};
use std::{path::Path, time::Duration};
pub struct EngineCall<'a> {
    pub role: Role,
    pub case: &'a str,
    pub pack: String,
    pub cwd: &'a Path,
    pub schema: Value,
    pub timeout_s: u64,
}
fn codex_call(
    codex: &AppServer,
    store: &Path,
    c: &EngineCall,
    family: &str,
    effort: &str,
) -> Res<Value> {
    budgets::check(store, c.role, c.case)?;
    let model = codex.resolve_default_model(family)?;
    let req = RunRequest {
        model: model.clone(),
        effort: Some(effort.into()),
        sandbox: "read-only".into(),
        developer_instructions: None,
        lean: true,
        web_search: false,
        output_schema: Some(c.schema.clone()),
        brief: prompt_head(c.role.name(), c.case) + &c.pack,
        cwd: c.cwd.to_string_lossy().into_owned(),
        timeout_s: c.timeout_s,
        keep_plugins: vec![],
    };
    let report = codex.run(&req)?;
    let u = &report["usage"];
    let input = u["inputTokens"].as_u64();
    let cached = u["cachedInputTokens"].as_u64();
    let output = u["outputTokens"].as_u64();
    let uncached = input.zip(cached).and_then(|(input, cached)| input.checked_sub(cached));
    let usd = price::codex_report_usd(&model, &report);
    let unpriced = if usd.is_some() { Some(0) } else {
        input.zip(output).and_then(|(input, output)| input.checked_add(output))
    };
    budgets::record_receipt(
        store,
        c.role,
        &json!({"model":model,"usd":usd,"input_tokens":input,"cached_input_tokens":cached,
            "uncached_input_tokens":uncached,"output_tokens":output,"unpriced_tokens":unpriced,
            "usage_unknown":input.is_none() || output.is_none() || uncached.is_none()}),
        c.case,
    )?;
    if report["status"] != "completed" {
        return Err(Failure::new(
            report["error"]["kind"].as_str().unwrap_or("codex_call"),
            report["error"]["message"]
                .as_str()
                .unwrap_or("Codex call failed"),
        ));
    }
    Ok(report["structured_output"].clone())
}
pub fn astra_max(codex: &AppServer, store: &Path, c: &EngineCall) -> Res<Value> {
    codex_call(codex, store, c, "astra", "max")
}
pub fn codex_low(codex: &AppServer, store: &Path, c: &EngineCall) -> Res<Value> {
    codex_call(codex, store, c, "sol", "low")
}
fn claude_quick_with(
    store: &Path,
    c: &EngineCall,
    model: &str,
    claude: &dyn seams::ClaudeCall,
) -> Res<Value> {
    budgets::check(store, c.role, c.case)?;
    let request = ClaudeRequest {
        command: base::resolve_command("AXIOM_CLAUDE_CMD", "claude")?,
        model: model.into(),
        prompt: prompt_head(c.role.name(), c.case) + &c.pack,
        cwd: c.cwd.to_owned(),
        config_home: base::axiom_home()?,
        data_home: crate::orch::store::storage_context(store)?.0,
        schema: c.schema.clone(),
        timeout: Duration::from_secs(c.timeout_s),
    };
    let (answer, usage) = claude.call(&request)?;
    if let (Some(input), Some(output)) = (usage.input_tokens, usage.output_tokens) {
        budgets::record(store, c.role, &usage.model, usage.usd, input, output, c.case)?;
    } else {
        if usage.usd.is_some_and(|v| !v.is_finite() || v < 0.0) {
            return Err(Failure::new("invalid_argument", "invalid spend"));
        }
        let receipt = serde_json::json!({
            "model": usage.model,
            "usd": usage.usd,
            "usage_unknown": true,
            "input_tokens": usage.input_tokens,
            "cached_input_tokens": null,
            "uncached_input_tokens": null,
            "output_tokens": usage.output_tokens,
            "unpriced_tokens": null,
        });
        budgets::record_receipt(store, c.role, &receipt, c.case)?;
    }
    Ok(answer)
}
pub fn claude_quick(store: &Path, c: &EngineCall, model: &str) -> Res<Value> {
    claude_quick_with(store, c, model, seams::claude_call()?)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        base::events,
        engine::{kinds, policy},
        seams::{CallUsage, ClaudeCall},
    };
    use serde_json::json;
    fn python() -> String {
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
    fn fake(name: &str, script: &Path, log: &Path) -> Vec<String> {
        vec![
            python(),
            "-I".into(),
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fakes")
                .join(format!("{name}.py"))
                .to_string_lossy()
                .into_owned(),
            format!("--fake-script={}", script.display()),
            format!("--fake-log={}", log.display()),
        ]
    }
    fn lines(log: &Path) -> Vec<Value> {
        std::fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }
    #[test]
    fn codex_checks_budget_and_starts_fresh_read_only_threads() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let script = p.join("script.json");
        let log = p.join("log.jsonl");
        std::fs::write(
            &script,
            json!([{"match":"AXIOM-ENGINE verifier test","reply":{"answer":"ok"}}]).to_string(),
        )
        .unwrap();
        let mut command = fake("fake_codex", &script, &log);
        command.push("--fake-models=gpt-6.2-astra,gpt-6.2-sol".into());
        let server = AppServer::new(command).with_slots_home(p.join("slots"));
        let c = EngineCall {
            role: Role::Verifier,
            case: "test",
            pack: "evidence".into(),
            cwd: p,
            schema: json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}}),
            timeout_s: 10,
        };
        policy::set(p, "budget.verifier", "0").unwrap();
        assert_eq!(astra_max(&server, p, &c).unwrap(), json!({"answer":"ok"}));
        assert_eq!(codex_call(&server, p, &c, "sol", "low").unwrap(), json!({"answer":"ok"}));
        let log = lines(&log);
        let starts: Vec<_> = log
            .iter()
            .filter(|x| x["method"] == "thread/start")
            .collect();
        let turns: Vec<_> = log.iter().filter(|x| x["method"] == "turn/start").collect();
        assert_eq!(starts.len(), 2);
        assert_eq!(turns.len(), 2);
        assert_ne!(
            turns[0]["params"]["threadId"],
            turns[1]["params"]["threadId"]
        );
        assert_eq!(starts[0]["params"]["sandbox"], "read-only");
        assert_eq!(starts[1]["params"]["sandbox"], "read-only");
        assert_eq!(turns[0]["params"]["effort"], "max");
        assert_eq!(turns[1]["params"]["effort"], "low");
        assert_eq!(
            turns[0]["params"]["input"][0]["text"],
            "AXIOM-ENGINE verifier test\nevidence"
        );
        let spends: Vec<_> = events::read_events(p, 0)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kinds::ROLE_SPEND)
            .collect();
        assert_eq!(spends.len(), 2);
        assert_eq!(spends[0].data["model"], crate::base::models::ASTRA);
        assert_eq!(spends[1].data["model"], crate::base::models::SOL);
        assert!(spends[1].data["usd"].as_f64().is_some_and(|usd| {
            (usd - (400.0 * 2.0 + 800.0 * 0.10 + 40.0 * 10.0) / 1_000_000.0).abs() < 1e-12
        }), "a measured Sol call must have its exact USD charge");
    }
    #[test]
    fn astra_spend_distinguishes_independent_requests_from_aggregate_usage() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let script = root.join("usage.json");
        let half = json!({"inputTokens":150000,"cachedInputTokens":25000,"outputTokens":400});
        let total = json!({"inputTokens":300000,"cachedInputTokens":50000,"outputTokens":800});
        let cases = [
            ("split", vec![json!({"total":half,"last":half}), json!({"total":total,"last":half})], Some(2.052)),
            ("single", vec![json!({"total":total,"last":total})], Some(4.088)),
            ("aggregate", vec![json!({"total":total})], None),
        ];
        std::fs::write(&script, json!(cases.iter().map(|(name, updates, _)| json!({
            "match": format!("verifier {name}\n"), "reply": {"answer":"ok"}, "usage_updates": updates,
        })).collect::<Vec<_>>()).to_string()).unwrap();
        let mut command = fake("fake_codex", &script, &root.join("requests.jsonl"));
        command.push("--fake-models=gpt-6.2-astra".into());
        let server = AppServer::new(command).with_slots_home(root.join("slots"));
        for (name, _, _) in &cases {
            let call = EngineCall {
                role: Role::Verifier, case: name, pack: "evidence".into(), cwd: root,
                schema: json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}}),
                timeout_s: 10,
            };
            assert_eq!(astra_max(&server, root, &call).unwrap(), json!({"answer":"ok"}));
        }
        let rows = events::read_events(root, 0).unwrap().into_iter()
            .filter(|event| event.kind == kinds::ROLE_SPEND).collect::<Vec<_>>();
        assert_eq!(rows.len(), cases.len());
        for (row, (name, _, expected)) in rows.iter().zip(cases) {
            assert_eq!(row.data["input_tokens"], 300000);
            assert_eq!(row.data["output_tokens"], 800);
            let observed = row.data["usd"].as_f64();
            assert!(match (observed, expected) {
                (Some(actual), Some(expected)) => (actual - expected).abs() < 1e-12,
                (None, None) => true,
                _ => false,
            }, "{name} must use the independently observed request tier: {observed:?}");
        }
    }
    #[test]
    fn claude_checks_budget_and_records_unpriced_usage() {
        use std::sync::{Arc, Mutex};
        struct Fake(Arc<Mutex<Vec<ClaudeRequest>>>);
        impl ClaudeCall for Fake {
            fn call(&self, request: &ClaudeRequest) -> Res<(Value, CallUsage)> {
                self.0.lock().unwrap().push(request.clone());
                Ok((
                    json!({"answer":"ok"}),
                    CallUsage {
                        model: request.model.clone(),
                        usd: None,
                        input_tokens: Some(7000),
                        output_tokens: None,
                    },
                ))
            }
        }
        let requests = Arc::new(Mutex::new(Vec::new()));
        let fake = Fake(requests.clone());
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let previous = std::env::var_os("AXIOM_CLAUDE_CMD");
        std::env::set_var("AXIOM_CLAUDE_CMD", r#"["fake-claude"]"#);
        let c = EngineCall {
            role: Role::Reviewer,
            case: "test",
            pack: "evidence".into(),
            cwd: p,
            schema: json!({"type":"object","required":["answer"]}),
            timeout_s: 10,
        };
        policy::set(p, "budget.reviewer", "0").unwrap();
        let result = claude_quick_with(p, &c, "claude-experimental-x", &fake);
        match previous {
            Some(v) => std::env::set_var("AXIOM_CLAUDE_CMD", v),
            None => std::env::remove_var("AXIOM_CLAUDE_CMD"),
        };
        assert_eq!(result.unwrap(), json!({"answer":"ok"}));
        let requests = requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].command, ["fake-claude"]);
        assert_eq!(requests[0].prompt, "AXIOM-ENGINE reviewer test\nevidence");
        assert_eq!(requests[0].schema, c.schema);
        assert_eq!(requests[0].cwd, c.cwd);
        assert_eq!(requests[0].timeout, Duration::from_secs(10));
        let rows: Vec<_> = events::read_events(p, 0)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == kinds::ROLE_SPEND)
            .collect();
        assert_eq!(rows.len(), 1);
        assert!(rows[0].data["usd"].is_null());
        assert_eq!(rows[0].data["input_tokens"], 7000);
        assert_eq!(rows[0].data["output_tokens"], Value::Null);
        assert_eq!(
            rows[0].data["usage_unknown"], true,
            "a partially observed Claude receipt must mark usage unknown and preserve the observed input"
        );
    }
}
