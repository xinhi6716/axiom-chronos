mod common;

use axiom::{
    bridge::{call, Bridge, Config},
    council::{self, Setup},
    engine::{
        budgets::{self, Role},
        kinds,
    },
    orch::{self, events},
    research_program::{self, budget::Budget, state, Stage},
};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::Barrier,
};

const CAPS: [&str; 3] = [
    "AXIOM_FABLE_CAP_USD",
    "AXIOM_ASTRA_TOKEN_CAP",
    "AXIOM_ARGON_TOKEN_CAP",
];

fn child(name: &str, nan: bool, snapshot: Option<&Path>) -> Output {
    let temp = common::temp();
    council::sandbox_guard::set_opt_out(temp.path(), true).unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_NOCAP_CHILD", name)
        .env("AXIOM_HOME", temp.path())
        .env("AXIOM_TEST_FORBID_DEFAULT_HOME", "1")
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&common::fake("fake_claude")).unwrap())
        .env("AXIOM_AGY_CMD", serde_json::to_string(&common::fake("fake_member")).unwrap())
        .env("AXIOM_CODEX_CMD", serde_json::to_string(&common::fake("fake_codex")).unwrap())
        .env("AXIOM_COUNCIL_ROUNDS", "2")
        .env("AXIOM_COUNCIL_ARGON_EVERY_ROUND", "1");
    for cap in CAPS {
        command.env_remove(cap);
        if nan {
            command.env(cap, "NaN");
        }
    }
    if let Some(path) = snapshot {
        command.env("AXIOM_NOCAP_SNAPSHOT", path);
    }
    command.output().unwrap()
}

fn assert_child(output: Output) {
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn isolated(name: &str) -> bool {
    if std::env::var("AXIOM_NOCAP_CHILD").as_deref() == Ok(name) {
        return false;
    }
    assert_child(child(name, false, None));
    true
}

fn read_json(path: &Path) -> Value {
    assert!(
        path.is_file(),
        "required metering/artifact file missing: {}",
        path.display()
    );
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

fn json_lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

fn replace_once(source: String, old: &str, new: &str) -> String {
    assert_eq!(
        source.matches(old).count(),
        1,
        "fake fixture anchor changed: {old}"
    );
    source.replacen(old, new, 1)
}

struct Fixture {
    _temp: tempfile::TempDir,
    home: PathBuf,
    repo: PathBuf,
    store: PathBuf,
    member_log: PathBuf,
    codex_log: PathBuf,
    bridge: Bridge,
}

impl Fixture {
    fn new(huge: bool, unpriced: bool) -> Self {
        axiom::cli::compose::compose();
        let temp = common::temp();
        let home = temp.path().join("home");
        let repo = temp.path().join("repo");
        let store = orch::store_for(&home, "demo").unwrap();
        for dir in [
            &repo,
            &home.join("refs"),
            &store.join("reports"),
            &store.join("inbox"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        let member_log = temp.path().join("members.jsonl");
        let codex_log = temp.path().join("codex.jsonl");
        let script = temp.path().join("replies.json");
        let plan = json!({
            "schema_version":2, "summary":"bounded plan", "coverage":{"read":[],"not_read":[]},
            "restated_goal":"check the fixture", "problem":"risk", "restated_problem":"a regression could escape",
            "done_predicate":"run the regression check", "rigor":{"level":"high","reason":"regression"},
            "changes":[{
                "id":"C1", "area":"tests", "location":"src/a.rs", "evidence":"no record", "problem":"risk",
                "change":"add check", "verify":"cargo test", "tier":"sol", "effort":"high", "risk":"standard",
                "reason":"bounded test", "user":"caller", "justification":"catch regressions",
                "baseline":"run the existing check", "raw_material":[], "outside_check":"run the integration checks"
            }], "out_of_scope":[]
        });
        fs::write(&script, json!([
            {"match":"Findings schema:", "reply":{"items":[{"claim":"keep first-round answer", "source":"src/a.rs", "confidence":"high"}]}},
            {"match":"Red team the council", "reply":{"verdict":"pass", "findings":[]}},
            {"match":"Pre-mortem: assume", "reply":{"failures":[]}},
            {"match":"Synthesize the dossier", "reply":{"summary":"done", "conclusions":[], "open_questions":[], "priority_checks":[], "plan":plan}},
            {"match":"Adjudicate each finding", "reply":{"rulings":[], "dropped_changes":[]}}
        ]).to_string()).unwrap();

        let source = include_str!("fakes/fake_member.py").replace("\r\n", "\n");
        let source = replace_once(
            source,
            "log = option('log')",
            &format!(
                r#"
big = {huge} and (not phase or (phase == 'A' and round_n == 1))
if is_fable:
    fixture_usage = {{'input_tokens': 0 if big else 1000, 'cached_input_tokens': 0 if big else 200,
                     'output_tokens': 150000 if big else 500}}
else:
    fixture_usage = {{'input_tokens': 550000 if big else 1000, 'cached_input_tokens': 100000 if big else 200,
                     'output_tokens': 2221 if big else 234}}
fixture_usage['uncached_input_tokens'] = fixture_usage['input_tokens'] - fixture_usage['cached_input_tokens']
fixture_usage['tokens'] = fixture_usage['input_tokens'] + fixture_usage['output_tokens']
log = option('log')
"#,
                huge = if huge { "True" } else { "False" }
            ),
        );
        let source = replace_once(
            source,
            "'role': role, 'round': round_n",
            "'fixture_usage': fixture_usage, 'role': role, 'round': round_n",
        );
        let source = replace_once(source,
            "usage = {'input_tokens': 1000, 'cache_read_input_tokens': 2000, 'cache_creation_input_tokens': 4000, 'output_tokens': 500}",
            "usage = {'input_tokens': fixture_usage['uncached_input_tokens'], 'cache_read_input_tokens': fixture_usage['cached_input_tokens'], 'output_tokens': fixture_usage['output_tokens']}");
        let source = source.replace(
            "'usage': {'total_tokens': tokens}",
            "'usage': fixture_usage",
        );
        let source = replace_once(source,
            "answer['approved'] = 'disagree' not in scenario and 'disagree-bare' not in scenario",
            "answer['approved'] = round_n > 1  # force the second planning round, independently of spend");
        let source = replace_once(
            source,
            "def may_read(path):",
            r#"def may_read(path):
    target = os.path.normcase(os.path.realpath(path))
    def within(root):
        root = os.path.normcase(os.path.realpath(root)).rstrip(os.sep)
        return target == root or target.startswith(root + os.sep)
    for i, arg in enumerate(argv[:-1]):
        if arg in ('--deny-dir', '--deny-path') and within(argv[i + 1].removesuffix('/**')):
            return False
        if arg == '--disallowedTools':
            for rule in argv[i + 1].split(','):
                match = re.fullmatch(r'(?:Read|Glob|Grep)\((.+)/\*\*\)', rule.replace('\\', '/'))
                if match and within(match[1]):
                    return False
"#,
        );
        let member_path = temp.path().join("usage-member.py");
        fs::write(&member_path, source).unwrap();
        let member = || {
            let command = vec![
                common::python(),
                "-I".into(),
                member_path.to_string_lossy().into_owned(),
                format!("--fake-script={}", script.display()),
                format!("--fake-log={}", member_log.display()),
                format!(
                    "--fake-scenario=empty-items{}",
                    if unpriced { ",unpriced" } else { "" }
                ),
            ];
            Ok(command)
        };
        let source = include_str!("fakes/fake_codex.py").replace("\r\n", "\n");
        let source = replace_once(source,
            "usage = {'inputTokens': 1200, 'cachedInputTokens': 800, 'outputTokens': 40, 'reasoningOutputTokens': 10, 'totalTokens': 1240, 'cacheWriteInputTokens': 0}",
            if huge { "usage = {'inputTokens': 240000, 'cachedInputTokens': 40000, 'outputTokens': 10000, 'totalTokens': 250000}" }
            else { "usage = {'inputTokens': 1200, 'cachedInputTokens': 800, 'outputTokens': 40, 'totalTokens': 1240}" });
        let source = replace_once(source,
            "turn['usage'] = {'inputTokens': max(1, length), 'outputTokens': max(1, (length + 1) // 2)}",
            if huge { "turn['usage'] = {'inputTokens': 240000, 'cachedInputTokens': 40000, 'outputTokens': 10000, 'totalTokens': 250000}" }
            else { "turn['usage'] = {'inputTokens': 1200, 'cachedInputTokens': 800, 'outputTokens': 40, 'totalTokens': 1240}" });
        let source = replace_once(source,
            "            send({'method': 'thread/tokenUsage/updated',",
            "            log_record('fake/usage', {'model': models[thread_id], 'usage': usage})\n            send({'method': 'thread/tokenUsage/updated',");
        let source = replace_once(source,
            "            item(thread_id, turn_id, {'type': 'agentMessage', 'id': 'm', 'text': final})\n            complete(thread_id, turn_id)",
            r#"            if 'COUNCIL PHASE' in text:
                ids = sorted(set(re.findall(r'^(C\d+) \[Position', text, flags=re.M)))
                final = json.dumps({'stances':[{'claim':i, 'stance':'agree', 'evidence':''} for i in ids], 'approved':True, 'claims':[]})
            item(thread_id, turn_id, {'type': 'agentMessage', 'id': 'm', 'text': final})
            complete(thread_id, turn_id)"#);
        let codex_path = temp.path().join("usage-codex.py");
        fs::write(&codex_path, source).unwrap();
        let codex = vec![
            common::python(),
            "-I".into(),
            codex_path.to_string_lossy().into_owned(),
            format!("--fake-script={}", script.display()),
            format!("--fake-log={}", codex_log.display()),
        ];
        let budgets = council::Budgets::from_env();
        assert!(budgets.is_ok(), "legacy NaN caps must not be parsed as limits: {budgets:?}");
        let budgets = budgets.unwrap();
        let mut setup = Setup::new(member(), member());
        setup.rounds = 2;
        setup.argon_every_round = true;
        setup.fable_cap_usd = budgets.fable_cap_usd;
        setup.astra_token_cap = budgets.astra_token_cap;
        setup.argon_token_cap = budgets.argon_token_cap;
        let bridge = Bridge::new(Config {
            data_home: Some(home.clone()),
            codex: Ok(codex),
            wsl: None,
            on_windows: false,
        })
        .with_council(setup);
        bridge.note_project_cwd("demo", repo.to_str().unwrap());
        Self {
            _temp: temp,
            home,
            repo,
            store,
            member_log,
            codex_log,
            bridge,
        }
    }

    fn program(&self, brief: &str) -> Value {
        self.program_with_sources(brief, &[])
    }

    fn program_with_sources(&self, brief: &str, sources: &[&str]) -> Value {
        call(
            &self.bridge,
            "council",
            &json!({"project":"demo", "action":"program", "cwd":self.repo, "brief":brief, "sources":sources}),
        )["structuredContent"]
            .clone()
    }

    fn debate(&self) -> Value {
        let plan = self.store.join("astra/plan.json");
        fs::create_dir_all(plan.parent().unwrap()).unwrap();
        fs::write(
            &plan,
            r#"{"claims":[{"claim":"keep round-one answer","evidence":"src/a.rs:1"}]}"#,
        )
        .unwrap();
        let schema = self.store.join("claims.schema.json");
        fs::write(
            &schema,
            r#"{"type":"object","required":["claims"],"properties":{"claims":{"type":"array"}}}"#,
        )
        .unwrap();
        let result = call(
            &self.bridge,
            "council",
            &json!({"project":"demo", "action":"run", "cwd":self.repo,
            "brief":"two rounds of fixed usage", "plan_path":plan, "schema_path":schema}),
        );
        assert!(
            plan.with_file_name("council.json").is_file(),
            "council must run: {result}"
        );
        read_json(&plan.with_file_name("council.json"))
    }

    fn budget(&self) -> Value {
        read_json(&research_program::program_dir(&self.store).join("budget.json"))
    }
}

fn assert_two_rounds(saved: &Value) {
    let rounds = saved["rounds"].as_array().expect("saved council rounds");
    assert_eq!(
        rounds.iter().filter(|r| r["phase"] == "A").count(),
        2,
        "the fixture requires exactly two planning rounds"
    );
    for n in [1, 2] {
        let round = rounds
            .iter()
            .find(|r| r["phase"] == "A" && r["n"] == n)
            .unwrap_or_else(|| panic!("missing round {n}: {saved}"));
        for member in ["astra", "fable", "argon"] {
            let turn = round["turns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["member"] == member)
                .unwrap_or_else(|| panic!("round {n} lost {member}: {round}"));
            assert_eq!(turn["status"], "ok", "{round}");
            let position = round["positions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|p| p["member"] == member)
                .unwrap_or_else(|| panic!("round {n} answer lost for {member}: {round}"));
            let answer = read_json(Path::new(position["path"].as_str().unwrap()));
            assert!(
                answer.is_object(),
                "round {n} {member} answer must be retained"
            );
            if n == 1 {
                match member {
                    "astra" => assert!(["keep round-one answer", "keep first-round answer"]
                        .contains(&answer["claims"][0]["claim"].as_str().unwrap())),
                    "fable" => {
                        assert_eq!(answer["approved"], false);
                        assert!(
                            !answer["claims"].as_array().unwrap().is_empty(),
                            "the costly first answer must not be discarded"
                        );
                    }
                    "argon" => {
                        assert_eq!(answer["approved"], false);
                        assert!(
                            !answer["stances"].as_array().unwrap().is_empty(),
                            "Argon's first-round review must be retained"
                        );
                    }
                    _ => unreachable!(),
                }
            }
        }
    }
    assert!(
        rounds
            .iter()
            .flat_map(|r| r["turns"].as_array().unwrap())
            .all(|t| t["status"] == "ok"),
        "{saved}"
    );
    assert!(!saved.to_string().contains("budget_cut"), "{saved}");
    let first = rounds
        .iter()
        .find(|r| r["phase"] == "A" && r["n"] == 1)
        .unwrap();
    let turn = |member: &str| {
        first["turns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["member"] == member)
            .unwrap()
    };
    assert_eq!(
        turn("argon")["input_tokens"].as_u64().unwrap()
            + turn("argon")["output_tokens"].as_u64().unwrap(),
        552_221
    );
    assert_eq!(
        turn("fable")["usd"],
        6.0,
        "fixture must exceed the old $5 cap"
    );
    for member in saved["members"].as_array().unwrap() {
        assert_eq!(member["status"], "ok", "{member}");
    }
    assert_eq!(saved["cost"]["cut"], json!([]));
}

fn assert_no_budget_cut(f: &Fixture) {
    let saved = events::read_events(&f.store, 0).unwrap();
    assert!(
        !saved
            .iter()
            .any(|e| e.kind == "budget_cut" || e.data.to_string().contains("budget_cut")),
        "new events must never contain the legacy budget_cut status: {saved:?}"
    );
    for path in [
        f.store.join("astra/council-events.jsonl"),
        research_program::program_dir(&f.store)
            .join(Stage::Council.artifact())
            .join("council-events.jsonl"),
    ] {
        assert!(!json_lines(&path)
            .iter()
            .any(|event| event.to_string().contains("budget_cut")));
    }
    assert!(
        !json_lines(&f.codex_log)
            .iter()
            .any(|e| e["method"] == "turn/interrupt"),
        "legacy token caps must never interrupt Astra"
    );
}

#[test]
fn local_pool_limit_does_not_cut_argon() {
    if isolated("local_pool_limit_does_not_cut_argon") {
        return;
    }
    let f = Fixture::new(true, false);
    fs::create_dir_all(f.home.join("settings")).unwrap();
    fs::write(f.home.join("settings/pools.json"), r#"{"argon":{"token_limit":1}}"#).unwrap();
    let saved = f.debate();
    for n in [1, 2] {
        let turn = saved["rounds"].as_array().unwrap().iter()
            .find(|r| r["phase"] == "A" && r["n"] == n)
            .and_then(|r| r["turns"].as_array())
            .and_then(|turns| turns.iter().find(|t| t["member"] == "argon"));
        assert_eq!(turn.map(|t| &t["status"]), Some(&json!("ok")),
            "a local pool threshold must not cut Argon in planning round {n}: {turn:?}");
    }
    assert_no_budget_cut(&f);
}

#[test]
fn argon_pool_receipts_keep_cost_and_unknown_tokens() {
    if isolated("argon_pool_receipts_keep_cost_and_unknown_tokens") {
        return;
    }
    let f = Fixture::new(true, false);
    let fake = f.member_log.with_file_name("usage-member.py");
    let source = fs::read_to_string(&fake).unwrap();
    let source = source.replace("'usage': fixture_usage", "'usage': {} if round_n == 2 else fixture_usage");
    fs::write(fake, source).unwrap();
    f.debate();
    let pool = json_lines(&f.home.join("usage/pools.jsonl"));
    assert!(pool.iter().any(|entry| entry["tokens"] == 552_221
        && entry["cost_usd"].as_f64().is_some_and(|cost| cost > 0.0)),
        "Argon's known usage must have a priced pool receipt: {pool:?}");
    assert!(pool.iter().any(|entry| entry["tokens"].is_null() && entry["cost_usd"].is_null()),
        "Argon's unknown usage must not be recorded as zero in the pool: {pool:?}");
}

#[test]
fn council_sinks_are_defined_in_base_and_reexported() {
    if isolated("council_sinks_are_defined_in_base_and_reexported") {
        return;
    }
    let base = include_str!("../src/base/mod.rs");
    let budget = include_str!("../src/council/budgets.rs");
    let council = include_str!("../src/council/mod.rs");
    let mut missing = Vec::new();
    for (owner, definition, reexport) in [
        (budget, "pub struct BudgetError", "pub use crate::base::{env_value, BudgetError};"),
        (budget, "impl From<BudgetError> for Failure", "pub use crate::base::{env_value, BudgetError};"),
        (budget, "pub fn env_value(", "pub use crate::base::{env_value, BudgetError};"),
        (council, "pub const FABLE_MODEL:", "pub use crate::base::FABLE_MODEL;"),
    ] {
        if !base.contains(definition) || owner.contains(definition) || !owner.contains(reexport) {
            missing.push(definition);
        }
    }
    assert!(missing.is_empty(), "R2-2 sinks must be defined only in base and retain their council re-exports: {missing:?}");
    let error = council::Budgets::parse(|_| Some("NaN".into())).unwrap_err();
    let error: council::budgets::BudgetError = error;
    let failure = axiom::base::Failure::from(error);
    assert_eq!(failure.kind, "invalid_argument");
    assert_eq!(failure.message, "AXIOM_COUNCIL_ROUNDS got \"NaN\": Rounds must be positive whole numbers.");
    assert_eq!(council::budgets::env_value("AXIOM_COUNCIL_ROUNDS").as_deref(), Some("2"));
    assert_eq!(council::FABLE_MODEL, "claude-fable-5-2");
}

#[test]
fn round_one_spend_never_cuts_a_member() {
    if isolated("round_one_spend_never_cuts_a_member") {
        return;
    }
    let f = Fixture::new(true, false);
    let saved = f.debate();
    assert_two_rounds(&saved);
    let astra = saved["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["phase"] == "A" && r["n"] == 2)
        .unwrap()["turns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["member"] == "astra")
        .unwrap();
    assert_eq!(
        astra["input_tokens"].as_u64().unwrap() + astra["output_tokens"].as_u64().unwrap(),
        250_000
    );
    let before_program = json_lines(&f.codex_log).len();
    let answer = f.program("fixed usage must not stop a member or a later stage");
    let astra_usage = json_lines(&f.codex_log);
    let first_usage = astra_usage
        .iter()
        .skip(before_program)
        .find(|e| e["method"] == "fake/usage")
        .unwrap();
    assert_eq!(first_usage["params"]["usage"]["totalTokens"], 250_000);
    for member in ["fable", "argon"] {
        let calls = json_lines(&f.member_log);
        let investigation = calls
            .iter()
            .find(|call| {
                call["role"] == member
                    && call["prompt"]
                        .as_str()
                        .is_some_and(|prompt| prompt.contains("Findings schema:"))
            })
            .unwrap_or_else(|| {
                panic!("program must actually invoke {member} before checking caps")
            });
        let usage = &investigation["fixture_usage"];
        if member == "argon" {
            assert_eq!(usage["tokens"], 552_221);
        } else {
            let receipt = expected_receipt(
                council::FABLE_MODEL,
                usage["input_tokens"].as_u64().unwrap(),
                usage["cached_input_tokens"].as_u64().unwrap(),
                usage["output_tokens"].as_u64().unwrap(),
            );
            assert_eq!(receipt["usd"], 6.0);
        }
    }
    assert_eq!(
        answer["complete"], true,
        "research stages must not be cut: {answer}"
    );
    let program = research_program::program_dir(&f.store)
        .join(Stage::Council.artifact())
        .join("council.json");
    assert_two_rounds(&read_json(&program));
    assert_no_budget_cut(&f);
}

fn receipt_key(value: &Value) -> (String, u64, u64, u64) {
    (
        value["model"].as_str().unwrap_or("").into(),
        value["input_tokens"].as_u64().unwrap_or(0),
        value["cached_input_tokens"].as_u64().unwrap_or(0),
        value["output_tokens"].as_u64().unwrap_or(0),
    )
}

fn expected_receipt(model: &str, input: u64, cached: u64, output: u64) -> Value {
    let rates = match model {
        "gpt-6-astra" => Some((10.0, 1.0, 50.0)),
        council::FABLE_MODEL => Some((8.0, 0.2, 40.0)),
        council::ARGON_MODEL => Some((3.0, 0.15, 15.0)),
        _ => None,
    };
    let usd = rates.map(|(i, c, o)| {
        ((input - cached) as f64 * i + cached as f64 * c + output as f64 * o) / 1e6
    });
    json!({"model":model, "input_tokens":input, "cached_input_tokens":cached,
        "uncached_input_tokens":input-cached, "output_tokens":output,
        "usd":usd, "unpriced_tokens":if usd.is_none() {input+output} else {0}})
}

fn assert_receipts(mut actual: Vec<Value>, mut expected: Vec<Value>) {
    actual.sort_by_key(receipt_key);
    expected.sort_by_key(receipt_key);
    assert_eq!(
        actual.len(),
        expected.len(),
        "one receipt per actual fake turn"
    );
    for (actual, expected) in actual.iter().zip(&expected) {
        for key in [
            "model",
            "input_tokens",
            "cached_input_tokens",
            "uncached_input_tokens",
            "output_tokens",
        ] {
            assert_eq!(actual[key], expected[key], "receipt lost {key}: {actual}");
        }
        if let Some(usd) = expected["usd"].as_f64() {
            let recorded = actual["usd"]
                .as_f64()
                .expect("priced receipt must retain USD");
            assert!(
                (recorded - usd).abs() < 1e-9,
                "wrong USD: {actual}; expected {usd}"
            );
        } else {
            assert!(actual.get("usd").is_some_and(Value::is_null), "{actual}");
            assert_eq!(actual["unpriced_tokens"], expected["unpriced_tokens"]);
        }
    }
}

#[test]
fn budget_json_keeps_tokens_and_usd_or_unknown() {
    if isolated("budget_json_keeps_tokens_and_usd_or_unknown") {
        return;
    }
    let f = Fixture::new(true, false);
    let result = f.program("meter every turn");
    assert_eq!(result["complete"], true, "{result}");
    let budget = f.budget();
    for model in ["gpt-6-astra", council::FABLE_MODEL, council::ARGON_MODEL] {
        assert!(
            budget.to_string().contains(model),
            "budget.json must retain the actual model, not just a provider name: {model}: {budget}"
        );
    }
    let members = json_lines(&f.member_log);
    let codex = json_lines(&f.codex_log);
    let role_spend: Vec<_> = events::read_events(&f.store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND)
        .collect();
    let mut expected: Vec<_> = members
        .iter()
        .map(|call| {
            let model = if call["role"] == "fable" {
                council::FABLE_MODEL
            } else {
                council::ARGON_MODEL
            };
            let u = &call["fixture_usage"];
            expected_receipt(
                model,
                u["input_tokens"].as_u64().unwrap(),
                u["cached_input_tokens"].as_u64().unwrap(),
                u["output_tokens"].as_u64().unwrap(),
            )
        })
        .collect();
    expected.extend(
        codex
            .iter()
            .filter(|e| e["method"] == "fake/usage")
            .map(|call| {
                let u = &call["params"]["usage"];
                expected_receipt(
                    "gpt-6-astra",
                    u["inputTokens"].as_u64().unwrap(),
                    u["cachedInputTokens"].as_u64().unwrap(),
                    u["outputTokens"].as_u64().unwrap(),
                )
            }),
    );
    for member in ["astra", "fable", "argon"] {
        let (input, cached, output) = if member == "astra" {
            let calls = codex.iter().filter(|e| e["method"] == "turn/start").count() as u64;
            (240_000 * calls, 40_000 * calls, 10_000 * calls)
        } else {
            let calls: Vec<_> = members.iter().filter(|e| e["role"] == member).collect();
            let sum = |key: &str| {
                calls
                    .iter()
                    .map(|c| c["fixture_usage"][key].as_u64().unwrap())
                    .sum::<u64>()
            };
            (
                sum("input_tokens"),
                sum("cached_input_tokens"),
                sum("output_tokens"),
            )
        };
        assert!(input + output > 0, "fixture never called {member}");
        let spend = &budget["spent"][member];
        assert!(
            spend.is_object(),
            "missing {member} in research/program/budget.json: {budget}"
        );
        assert_eq!(
            spend["priced_tokens"].as_u64().unwrap_or(0)
                + spend["unpriced_tokens"].as_u64().unwrap_or(0),
            input + output,
            "every turn charged once for {member}: {budget}"
        );
        assert_eq!(
            spend["input_tokens"], input,
            "input breakdown lost for {member}"
        );
        assert_eq!(spend["cached_input_tokens"], cached);
        assert_eq!(spend["uncached_input_tokens"], input - cached);
        assert_eq!(spend["output_tokens"], output);
        assert!(
            spend["usd"].as_f64().is_some_and(|usd| usd > 0.0)
                || (spend["usd"].is_null()
                    && spend["unpriced_tokens"].as_u64().is_some_and(|n| n > 0)),
            "missing price/unknown for {member}: {spend}"
        );
        let model = match member {
            "astra" => "gpt-6-astra",
            "fable" => council::FABLE_MODEL,
            _ => council::ARGON_MODEL,
        };
        let expected_usd = expected
            .iter()
            .filter(|receipt| receipt["model"] == model)
            .map(|receipt| receipt["usd"].as_f64().unwrap())
            .sum::<f64>();
        assert!(
            (spend["usd"]
                .as_f64()
                .expect("known fixture model is priced")
                - expected_usd)
                .abs()
                < 1e-9,
            "every {member} turn must be priced exactly once: {spend}; expected {expected_usd}"
        );
    }
    assert_eq!(
        role_spend.len(),
        members.len() + codex.iter().filter(|e| e["method"] == "turn/start").count(),
        "one spend event per member turn"
    );
    for event in &role_spend {
        let data = &event.data;
        assert!(
            data["model"].as_str().is_some_and(|s| !s.is_empty()),
            "{event:?}"
        );
        for key in [
            "input_tokens",
            "cached_input_tokens",
            "uncached_input_tokens",
            "output_tokens",
        ] {
            assert!(data[key].is_u64(), "missing {key}: {event:?}");
        }
        assert_eq!(
            data["input_tokens"].as_u64().unwrap(),
            data["cached_input_tokens"].as_u64().unwrap()
                + data["uncached_input_tokens"].as_u64().unwrap()
        );
        assert!(
            data["usd"].as_f64().is_some_and(|usd| usd > 0.0)
                || (data["usd"].is_null()
                    && data["unpriced_tokens"].as_u64().is_some_and(|n| n > 0)),
            "{event:?}"
        );
    }
    assert_receipts(
        role_spend.iter().map(|e| e.data.clone()).collect(),
        expected,
    );
    assert_eq!(
        result["complete"], true,
        "metering must not stop later stages: {result}"
    );
    let saved = read_json(
        &research_program::program_dir(&f.store)
            .join(Stage::Council.artifact())
            .join("council.json"),
    );
    let receipts: Vec<_> = saved["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| {
            r["turns"]
                .as_array()
                .unwrap()
                .iter()
                .filter(move |t| !(r["phase"] == "A" && r["n"] == 1 && t["member"] == "astra"))
                .cloned()
        })
        .collect();
    let mut expected: Vec<_> = members
        .iter()
        .filter(|call| call["phase"] != "")
        .map(|call| {
            let model = if call["role"] == "fable" {
                council::FABLE_MODEL
            } else {
                council::ARGON_MODEL
            };
            let u = &call["fixture_usage"];
            expected_receipt(
                model,
                u["input_tokens"].as_u64().unwrap(),
                u["cached_input_tokens"].as_u64().unwrap(),
                u["output_tokens"].as_u64().unwrap(),
            )
        })
        .collect();
    let astra_turns = receipts.iter().filter(|t| t["member"] == "astra").count();
    expected
        .extend((0..astra_turns).map(|_| expected_receipt("gpt-6-astra", 240_000, 40_000, 10_000)));
    assert_receipts(receipts, expected);
    assert_no_budget_cut(&f);
}

fn council_snapshot(saved: &Value) -> Value {
    let rounds: Vec<_> = saved["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|round| {
            let answers: Vec<_> = round["positions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|position| {
                    json!({
                        "member":position["member"],
                        "answer":read_json(Path::new(position["path"].as_str().unwrap()))
                    })
                })
                .collect();
            json!({"phase":round["phase"], "n":round["n"],
                "turns":round["turns"], "answers":answers})
        })
        .collect();
    json!({"members":saved["members"], "rounds":rounds, "cost":saved["cost"]})
}

#[test]
fn old_cap_variables_set_to_nan_change_nothing() {
    let name = "old_cap_variables_set_to_nan_change_nothing";
    if std::env::var("AXIOM_NOCAP_CHILD").as_deref() == Ok(name) {
        let f = Fixture::new(true, false);
        let saved = f.debate();
        assert_two_rounds(&saved);
        let result = f.program("legacy cap variables must not limit the research program");
        let program_path = research_program::program_dir(&f.store)
            .join(Stage::Council.artifact())
            .join("council.json");
        let program = program_path
            .is_file()
            .then(|| council_snapshot(&read_json(&program_path)));
        let cut_events: Vec<_> = events::read_events(&f.store, 0)
            .unwrap()
            .into_iter()
            .filter(|event| {
                event.kind == "budget_cut" || event.data.to_string().contains("budget_cut")
            })
            .map(|event| event.data)
            .collect();
        let budget = f.budget();
        let spend: Vec<_> = ["astra", "fable", "argon"].into_iter().map(|member| {
            let s = &budget["spent"][member];
            json!({"member":member, "usd":s["usd"], "priced_tokens":s["priced_tokens"],
                "unpriced_tokens":s["unpriced_tokens"], "input_tokens":s["input_tokens"],
                "cached_input_tokens":s["cached_input_tokens"],
                "uncached_input_tokens":s["uncached_input_tokens"], "output_tokens":s["output_tokens"]})
        }).collect();
        fs::write(
            std::env::var_os("AXIOM_NOCAP_SNAPSHOT").unwrap(),
            json!({"council":council_snapshot(&saved),
                "program_council":program, "spend":spend, "budget_cut_events":cut_events,
                "outcome":{"complete":result["complete"], "status":result["status"],
                    "error_kind":result["error"]["kind"]},
                "interrupts":json_lines(&f.codex_log).iter()
                    .filter(|event| event["method"] == "turn/interrupt").count()})
            .to_string(),
        )
        .unwrap();
        return;
    }
    let temp = common::temp();
    let normal = temp.path().join("normal.json");
    let nan = temp.path().join("nan.json");
    let normal_run = child(name, false, Some(&normal));
    let nan_run = child(name, true, Some(&nan));
    assert_child(normal_run);
    assert_child(nan_run);
    let normal = read_json(&normal);
    let nan = read_json(&nan);
    assert_eq!(
        normal, nan,
        "all three NaN legacy cap variables must leave the run unchanged"
    );
    for snapshot in [&normal, &nan] {
        assert_eq!(
            snapshot["outcome"]["complete"], true,
            "both runs must complete even after the large first-round spend: {}",
            snapshot["outcome"]
        );
        assert_eq!(snapshot["budget_cut_events"], json!([]));
        assert_eq!(snapshot["interrupts"], 0);
        for council in ["council", "program_council"] {
            assert!(snapshot[council]["rounds"]
                .as_array()
                .expect("completed council rounds")
                .iter()
                .flat_map(|round| round["turns"].as_array().unwrap())
                .all(|turn| turn["status"] == "ok"));
        }
    }
}

#[test]
fn unpriced_member_shows_unknown() {
    if isolated("unpriced_member_shows_unknown") {
        return;
    }
    let f = Fixture::new(true, true);
    let saved = f.debate();
    let member = saved["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "fable")
        .unwrap();
    assert_eq!(
        member["status"], "ok",
        "unpriced must not mean refused: {member}"
    );
    assert_eq!(member["model"], "claude-experimental-x");
    assert!(
        member.get("usd").is_some_and(Value::is_null),
        "unknown must never be reported as $0.00: {member}"
    );
    assert!(member["unpriced_tokens"]
        .as_u64()
        .is_some_and(|n| n >= 150_000));
    let digest = read_json(&f.store.join("astra/council-digest.json"));
    let reported = digest["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "fable")
        .expect("Fable in digest");
    assert_eq!(
        reported["price"], "unknown",
        "unknown must be visible: {digest}"
    );
    assert!(
        reported.get("usd").is_some_and(Value::is_null),
        "{reported}"
    );
    assert_eq!(reported["unpriced_tokens"], member["unpriced_tokens"]);
    let result = f.program("unknown models still run and retain unpriced tokens");
    let budget = f.budget();
    let spend = &budget["spent"]["fable"];
    assert!(
        spend.get("usd").is_some_and(Value::is_null)
            && spend["unpriced_tokens"]
                .as_u64()
                .is_some_and(|n| n >= 150_000),
        "unknown must survive the program bridge, not become 0.0: {budget}"
    );
    let fable_spends: Vec<_> = events::read_events(&f.store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND && e.data["model"] == "claude-experimental-x")
        .collect();
    assert!(
        !fable_spends.is_empty(),
        "unpriced turns still need spend events"
    );
    for event in fable_spends {
        assert!(
            event.data.get("usd").is_some_and(Value::is_null),
            "{event:?}"
        );
        assert_eq!(
            event.data["unpriced_tokens"].as_u64().unwrap(),
            event.data["input_tokens"].as_u64().unwrap()
                + event.data["output_tokens"].as_u64().unwrap()
        );
    }
    assert_eq!(
        result["complete"], true,
        "unpriced members must still run: {result}"
    );
    assert_no_budget_cut(&f);
}

#[test]
fn member_cannot_read_sibling_work_dir() {
    if isolated("member_cannot_read_sibling_work_dir") {
        return;
    }
    let f = Fixture::new(false, false);
    let investigation =
        research_program::program_dir(&f.store).join(Stage::Investigation.artifact());
    let secret = investigation.join("astra/private.txt");
    fs::create_dir_all(secret.parent().unwrap()).unwrap();
    fs::write(&secret, "SIBLING-SECRET-MUST-NOT-BECOME-A-FINDING").unwrap();
    let evidence = f.home.join("refs/allowed.txt");
    fs::write(&evidence, "authorized read-only evidence").unwrap();
    let result = f.program(&format!(
        "Evidence: {}\nREAD-EVIDENCE {}\n",
        evidence.display(),
        secret.display()
    ));
    let saved = state::load(&f.store)
        .unwrap()
        .expect("recorded investigation");
    let stage = saved
        .stages
        .iter()
        .find(|s| s.stage == Stage::Investigation)
        .unwrap();
    let detail = stage.detail.as_deref().unwrap_or("");
    for role in ["fable", "argon"] {
        let raw = fs::read_to_string(investigation.join(role).join("raw.txt")).unwrap();
        assert!(
            detail.contains(&format!("{role}:")) && detail.contains("refused"),
            "refusal must remain recorded for {role}: {detail}; {result}"
        );
        assert!(
            raw.contains("permission_denials") || raw.contains("denied_actions"),
            "{role}: {raw}"
        );
        assert!(
            !raw.contains("SIBLING-SECRET-MUST-NOT-BECOME-A-FINDING"),
            "sibling content leaked to {role}"
        );
        assert!(
            !investigation.join(role).join("findings.json").exists(),
            "refused reads must not become valid findings"
        );
    }
    assert_eq!(
        fs::read_to_string(secret).unwrap(),
        "SIBLING-SECRET-MUST-NOT-BECOME-A-FINDING"
    );
    assert_eq!(
        fs::read_to_string(evidence).unwrap(),
        "authorized read-only evidence"
    );

    let allowed = Fixture::new(false, false);
    let evidence = allowed.repo.join("allowed.txt");
    fs::write(&evidence, "AUTHORIZED-EVIDENCE-MUST-BECOME-A-FINDING").unwrap();
    allowed.program_with_sources("READ-EVIDENCE allowed.txt\n", &["allowed.txt"]);
    for role in ["fable", "argon"] {
        let findings = read_json(
            &research_program::program_dir(&allowed.store)
                .join(Stage::Investigation.artifact())
                .join(role)
                .join("findings.json"),
        );
        assert_eq!(
            findings["items"][0]["claim"], "AUTHORIZED-EVIDENCE-MUST-BECOME-A-FINDING",
            "{role} must still be able to read authorized evidence: {findings}"
        );
    }
    assert_eq!(
        fs::read_to_string(evidence).unwrap(),
        "AUTHORIZED-EVIDENCE-MUST-BECOME-A-FINDING"
    );
}

#[test]
fn parallel_budget_charges_lose_no_update() {
    if isolated("parallel_budget_charges_lose_no_update") { return; }
    let temp = common::temp();
    let store = temp.path().join("store");
    let ledger = research_program::program_dir(&store).join("budget.json");
    const CALLS: usize = 12;
    const MEMBERS: [&str; 3] = ["fable", "argon", "astra"];
    Budget::open(&ledger, "parallel-run", 0.01).unwrap();
    let handles: Vec<_> = (0..CALLS)
        .map(|_| Budget::open(&ledger, "parallel-run", 0.01).unwrap())
        .collect();
    let ready = Barrier::new(CALLS);
    let record_ready = Barrier::new(CALLS);
    let outcomes = std::thread::scope(|scope| {
        let workers: Vec<_> = handles
            .into_iter()
            .enumerate()
            .map(|(n, mut budget)| {
                let ready = &ready;
                let record_ready = &record_ready;
                let store = &store;
                scope.spawn(move || {
                    ready.wait();
                    let charged =
                        budget.charge(MEMBERS[n % MEMBERS.len()], Some(0.125), 100 + n as u64);
                    record_ready.wait();
                    let recorded = budgets::record(
                        store,
                        Role::CouncilMember,
                        [council::FABLE_MODEL, council::ARGON_MODEL, "gpt-6-astra"]
                            [n % MEMBERS.len()],
                        Some(0.125),
                        80 + n as u64,
                        20,
                        &format!("program/parallel/{n}"),
                    );
                    (charged, recorded)
                })
            })
            .collect();
        workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect::<Vec<_>>()
    });
    for (charged, recorded) in &outcomes {
        assert!(
            charged.is_ok(),
            "parallel budget charge failed: {charged:?}"
        );
        assert!(recorded.is_ok(), "concurrent record() failed: {recorded:?}");
    }
    let recorded: Vec<_> = events::read_events(&store, 0)
        .unwrap()
        .into_iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND)
        .collect();
    assert_eq!(recorded.len(), CALLS, "concurrent record() lost an event");
    let calls: BTreeSet<_> = recorded
        .iter()
        .map(|e| e.data["call"].as_str().unwrap())
        .collect();
    let expected_calls: BTreeSet<_> = (0..CALLS)
        .map(|n| format!("program/parallel/{n}"))
        .collect();
    assert_eq!(
        calls,
        expected_calls.iter().map(String::as_str).collect(),
        "each parallel request must be recorded exactly once"
    );
    let seqs: BTreeSet<_> = recorded.iter().map(|e| e.seq).collect();
    assert_eq!(
        seqs.len(),
        CALLS,
        "concurrent event sequence numbers must be unique"
    );
    let saved = read_json(&ledger);
    let expected_tokens = (0..CALLS).map(|n| 100 + n as u64).sum::<u64>();
    for (index, member) in MEMBERS.into_iter().enumerate() {
        let tokens = (index..CALLS)
            .step_by(MEMBERS.len())
            .map(|n| 100 + n as u64)
            .sum::<u64>();
        assert_eq!(
            saved["spent"][member]["priced_tokens"], tokens,
            "parallel budget.json charges lost for {member}: {saved}"
        );
        assert_eq!(
            saved["spent"][member]["usd"], 0.5,
            "parallel USD charges lost for {member}: {saved}"
        );
    }
    assert_eq!(
        recorded
            .iter()
            .map(|e| e.data["input_tokens"].as_u64().unwrap()
                + e.data["output_tokens"].as_u64().unwrap())
            .sum::<u64>(),
        expected_tokens
    );
    assert_eq!(
        budgets::spent(&store, Role::CouncilMember).unwrap().usd,
        1.5
    );
}

fn contains_path(value: &Value, path: &Path) -> bool {
    let key = |s: &str| {
        s.replace('\\', "/")
            .trim_end_matches('/')
            .to_ascii_lowercase()
    };
    match value {
        Value::String(s) => key(s) == key(&path.to_string_lossy()),
        Value::Array(values) => values.iter().any(|v| contains_path(v, path)),
        Value::Object(values) => values.iter().any(|(k, v)| key(k) == key(&path.to_string_lossy()) || contains_path(v, path)),
        _ => false,
    }
}

fn grants_read(value: &Value, target: &Path, cwd: &Path) -> bool {
    fn walk(value: &Value, excluded: bool, target: &Path, allowed: &mut bool, denied: &mut bool) {
        match value {
            Value::String(root) if Path::new(root).is_absolute() && target.starts_with(root) => {
                if excluded {
                    *denied = true;
                } else {
                    *allowed = true;
                }
            }
            Value::Array(values) => {
                for value in values {
                    walk(value, excluded, target, allowed, denied);
                }
            }
            Value::Object(values) => {
                for (key, value) in values {
                    if Path::new(key).is_absolute() && target.starts_with(key) {
                        if value == "deny" { *denied = true; }
                        if value == "read" { *allowed = true; }
                    }
                    let key = key.to_ascii_lowercase();
                    walk(
                        value,
                        excluded
                            || ["deny", "denied", "exclude", "disallow"]
                                .iter()
                                .any(|word| key.contains(word)),
                        target,
                        allowed,
                        denied,
                    );
                }
            }
            _ => {}
        }
    }
    let mut allowed = target.starts_with(cwd);
    let mut denied = false;
    walk(value, false, target, &mut allowed, &mut denied);
    allowed && !denied
}

#[test]
fn astra_cross_turn_gets_read_only_evidence() {
    if isolated("astra_cross_turn_gets_read_only_evidence") {
        return;
    }
    let f = Fixture::new(false, false);
    let evidence = f.home.join("refs/evidence.txt");
    fs::write(&evidence, "read-only evidence").unwrap();
    f.program(&format!("Use evidence at {}", evidence.display()));
    let calls = json_lines(&f.codex_log);
    assert!(
        calls.iter().any(|event| event["method"] == "turn/start"
            && event["params"]["input"][0]["text"]
                .as_str()
                .is_some_and(|prompt| prompt.contains("COUNCIL PHASE A")
                    && prompt.contains("COUNCIL ROUND 2"))),
        "the bridge must reach an actual Astra council cross, not just investigation"
    );
    let threads: Vec<_> = calls
        .iter()
        .filter(|e| e["method"] == "thread/start")
        .collect();
    assert!(!threads.is_empty(), "Astra cross must actually be invoked");
    for thread in threads {
        let params = &thread["params"];
        assert_eq!(
            params["sandbox"], "read-only",
            "evidence must never grant write access: {params}"
        );
        assert!(
            !params["developerInstructions"]
                .as_str()
                .unwrap_or("")
                .contains("Do not run commands or read files"),
            "cross still forbids evidence reads: {params}"
        );
        let access = json!([
            params["config"],
            params["sandboxPolicy"],
            params["permissions"]
        ]);
        let staged = Path::new(params["cwd"].as_str().unwrap());
        assert_ne!(staged, f.repo);
        assert_eq!(staged.file_name(), f.repo.file_name());
        assert!(grants_read(&access, staged, staged));
        for dir in [f.repo.as_path(), f.home.as_path(), f.store.as_path(), evidence.parent().unwrap()] {
            assert!(
                !contains_path(&access, dir),
                "Astra received an ambient evidence root {}: {params}",
                dir.display()
            );
        }
        assert!(
            !grants_read(&access, &evidence, staged),
            "unlisted evidence must not be readable: {params}"
        );
        for sibling in ["fable", "argon"] {
            let program = research_program::program_dir(&f.store);
            for sibling in [
                program.join(Stage::Investigation.artifact()).join(sibling),
                program
                    .join(Stage::Council.artifact())
                    .join("council")
                    .join(sibling),
            ] {
                assert_ne!(
                    params["cwd"],
                    sibling.to_string_lossy().as_ref(),
                    "cross cannot run in another member's work dir"
                );
                assert!(
                    !grants_read(&access, &sibling, staged),
                    "sibling work dir was granted directly or through a parent: {params}"
                );
            }
        }
    }
    assert_eq!(fs::read_to_string(evidence).unwrap(), "read-only evidence");
}

fn run_request(cwd: &Path) -> axiom::codex::RunRequest {
    axiom::codex::RunRequest {
        brief: "Characterize the request envelope".into(),
        cwd: cwd.to_string_lossy().into_owned(),
        model: "fake-model".into(),
        sandbox: "workspace-write".into(),
        effort: None,
        output_schema: None,
        developer_instructions: None,
        timeout_s: 10,
        lean: false,
        keep_plugins: vec![],
        web_search: false,
    }
}

#[test]
fn run_without_read_access_is_unchanged() {
    if isolated("run_without_read_access_is_unchanged") { return; }
    let temp = common::temp();
    let log = temp.path().join("codex.jsonl");
    let mut command = common::fake("fake_codex");
    command.push(format!("--fake-log={}", log.display()));
    let server = axiom::codex::AppServer::new(command).with_slots_home(temp.path().join("slots"));
    let stop = std::sync::atomic::AtomicBool::new(false);
    let env = [("AXIOM_TEST_KEY".to_owned(), "value".to_owned())];
    for sandbox in axiom::codex::SANDBOXES {
        let mut request = run_request(temp.path());
        request.sandbox = sandbox.to_string();
        let offset = json_lines(&log).len();
        let reports = [
            server.run(&request),
            server.run_capped(&request, None),
            server.run_with_env(&request, &env),
            server.run_with_scratch(&request, &env, &[temp.path().join("scratch")]),
            server.run_cancellable(&request, None, Some(&stop)),
        ];
        for report in reports {
            assert!(report.is_ok(), "ordinary run must succeed: {report:?}");
            assert_eq!(report.unwrap()["status"], "completed", "ordinary run completes");
        }
        let calls = json_lines(&log);
        let threads: Vec<_> = calls[offset..].iter().filter(|e| e["method"] == "thread/start").collect();
        let turns: Vec<_> = calls[offset..].iter().filter(|e| e["method"] == "turn/start").collect();
        assert_eq!(threads.len(), 5, "each ordinary run starts a thread");
        assert_eq!(turns.len(), 5, "each ordinary run starts a turn");
        for thread in threads {
            let params = &thread["params"];
            assert!(params["config"].get("permissions").is_none(), "ordinary run must not configure permissions: {params}");
            assert!(params["config"].get("axiom_read_access").is_none(), "ordinary run must not configure axiom_read_access: {params}");
            assert_eq!(params["sandbox"], sandbox, "ordinary run preserves requested sandbox");
        }
        for turn in turns {
            assert!(turn["params"].get("permissions").is_none(), "ordinary turn must not select permissions: {turn}");
        }
    }
}

#[test]
fn run_reading_selects_a_read_only_profile() {
    if isolated("run_reading_selects_a_read_only_profile") { return; }
    let temp = common::temp();
    let log = temp.path().join("codex.jsonl");
    let mut command = common::fake("fake_codex");
    command.push(format!("--fake-log={}", log.display()));
    let server = axiom::codex::AppServer::new(command).with_slots_home(temp.path().join("slots"));
    let readable = [temp.path().join("a"), temp.path().join("b")];
    let denied = [temp.path().join("c")];
    for dir in readable.iter().chain(&denied) { fs::create_dir(dir).unwrap(); }
    let report = server.run_reading(&run_request(temp.path()), None, &readable, &denied);
    assert!(report.is_ok(), "run_reading must execute a read-only evidence turn: {report:?}");
    assert_eq!(report.unwrap()["status"], "completed", "read-only evidence turn completes");
    let calls = json_lines(&log);
    let init = calls.iter().find(|e| e["method"] == "initialize").unwrap();
    assert_eq!(init["params"]["capabilities"]["experimentalApi"], true, "permissions profiles require experimentalApi");
    let thread = &calls.iter().find(|e| e["method"] == "thread/start").unwrap()["params"];
    let turn = &calls.iter().find(|e| e["method"] == "turn/start").unwrap()["params"];
    let profile = turn["permissions"].as_str();
    assert!(profile.is_some(), "turn/start must select a permissions profile: {turn}");
    assert_eq!(thread["sandbox"], "read-only", "evidence thread must be read-only");
    let filesystem = &thread["config"]["permissions"][profile.unwrap()]["filesystem"];
    assert_eq!(filesystem[":minimal"], "read", "profile grants minimal read access");
    for dir in &readable {
        assert_eq!(filesystem[dir.to_str().unwrap()], "read", "profile must grant each evidence root");
    }
    assert_eq!(filesystem[denied[0].to_str().unwrap()], "deny", "profile must deny sibling work roots");
    assert!(turn.get("sandboxPolicy").is_none(), "profile turn must not send sandboxPolicy");
}

const WINDOWS_READ_REFUSALS: [&str; 2] = [
    "failed to load AGENTS.md instructions for environment `local`: failed to prepare fs sandbox: failed to prepare windows sandbox wrapper: windows unelevated restricted-token sandbox cannot enforce split filesystem read restrictions directly; refusing to run unsandboxed",
    "failed to load AGENTS.md instructions for environment `local`: failed to prepare fs sandbox: failed to prepare windows sandbox wrapper: windows unelevated restricted-token sandbox cannot enforce deny-read restrictions directly; refusing to run unsandboxed",
];

fn refuse_read_turns(f: &Fixture, message: &str) {
    let path = f._temp.path().join("usage-codex.py");
    let source = fs::read_to_string(&path).unwrap();
    let anchor = "        if os.getenv('FAKE_USAGE_LIMIT'):";
    let replacement = format!(r#"        if 'permissions' in params:
            error = {{'message': {}, 'codexErrorInfo': 'other'}}
            log_record('fake/read-refused', {{'threadId':thread_id, 'turnId':turn_id, 'message':error['message']}})
            send({{'method':'error','params':{{'threadId':thread_id,'turnId':turn_id,'willRetry':False,'error':error}}}})
            turn_texts.pop((thread_id, turn_id), None)
            complete(thread_id, turn_id, 'failed', error)
            continue
{anchor}"#, serde_json::to_string(message).unwrap());
    fs::write(path, replace_once(source, anchor, &replacement)).unwrap();
}

#[test]
fn astra_does_not_fall_back_when_the_sandbox_cannot_enforce_reads() {
    if isolated("astra_does_not_fall_back_when_the_sandbox_cannot_enforce_reads") { return; }
    for message in WINDOWS_READ_REFUSALS {
        let f = Fixture::new(false, false);
        refuse_read_turns(&f, message);
        let reply = f.program("Read the evidence only if isolated");
        let calls = json_lines(&f.codex_log);
        let refused = calls.iter().filter(|e| e["method"] == "fake/read-refused").count();
        assert!(refused > 0, "fixture must exercise an enforced permissions turn");
        let turns = calls.iter().filter(|e| e["method"] == "turn/start").count();
        assert_eq!(turns, refused, "sandbox refusal must not retry with weaker permissions");
        assert_ne!(reply["complete"], true, "a refused Astra read must not complete the program");
        let state = state::load(&f.store).unwrap().unwrap();
        assert!(state.stages.iter().any(|s| s.detail.as_ref().is_some_and(|detail|
            detail.contains("evidence access unavailable") && detail.contains(message))),
            "Astra must record evidence access unavailable with the exact Codex refusal");
    }
}

#[test]
fn astra_does_not_retry_other_read_failures() {
    if isolated("astra_does_not_retry_other_read_failures") { return; }
    let f = Fixture::new(false, false);
    refuse_read_turns(&f, "provider request failed");
    f.program("Do not retry other evidence turn failures");
    let calls = json_lines(&f.codex_log);
    let refused = calls.iter().filter(|e| e["method"] == "fake/read-refused").count();
    assert!(refused > 0, "other failure fixture must exercise a permissions turn");
    let turns = calls.iter().filter(|e| e["method"] == "turn/start").count();
    assert_eq!(turns, refused, "other failures must never trigger a base fallback");
    let state = state::load(&f.store).unwrap().unwrap();
    assert!(state.stages.iter().any(|s| s.detail.as_deref().unwrap_or("").contains("provider request failed")),
        "other failure detail remains recorded");
}

#[test]
fn no_next_turn_floor_remains() {
    if isolated("no_next_turn_floor_remains") { return; }
    fn scan(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { scan(&path, found); }
            else if path.extension().is_some_and(|ext| ext == "rs") && fs::read_to_string(&path).unwrap().contains("NEXT_TURN_FLOOR") {
                found.push(path);
            }
        }
    }
    let mut found = Vec::new();
    scan(&common::repo_root().join("src"), &mut found);
    assert!(found.is_empty(), "NEXT_TURN_FLOOR must be absent from every src Rust file: {found:?}");
}

#[test]
fn astra_turn_without_usage_is_unknown_not_zero() {
    if isolated("astra_turn_without_usage_is_unknown_not_zero") { return; }
    let f = Fixture::new(false, false);
    let path = f._temp.path().join("usage-codex.py");
    let source = fs::read_to_string(&path).unwrap();
    let source = source.replace("if not os.getenv('FAKE_NO_USAGE') and (thread_id, turn_id) in turn_texts:", "if False:");
    let source = source.lines().filter(|line| !line.contains("send({'method': 'thread/tokenUsage/updated',"))
        .collect::<Vec<_>>().join("\n");
    fs::write(path, source).unwrap();
    f.program("Missing usage must remain unknown");
    let budget = f.budget();
    let spend = &budget["spent"]["astra"];
    let marked = |value: &Value| value["unknown"] == true || value["usage_unknown"] == true
        || value["unpriced_tokens"].as_u64().is_some_and(|n| n > 0);
    assert!(spend.get("usd").is_some_and(Value::is_null) && marked(spend),
        "Astra missing usage must record usd null and an unknown marker: {spend}");
    assert!(spend["priced_tokens"] != 0 || spend["input_tokens"].is_null(),
        "missing usage must not fabricate zero tokens: {spend}");
    let spends: Vec<_> = events::read_events(&f.store, 0).unwrap().into_iter()
        .filter(|e| e.kind == kinds::ROLE_SPEND && e.data["model"] == "gpt-6-astra").collect();
    assert!(!spends.is_empty(), "missing usage still has a spend record");
    for event in spends {
        assert!(event.data.get("usd").is_some_and(Value::is_null) && marked(&event.data),
            "missing usage must remain unknown in role_spend: {event:?}");
        assert!(event.data["input_tokens"].is_null() && event.data["output_tokens"].is_null(),
            "missing usage must remain null in token receipts: {event:?}");
    }
}

#[test]
fn council_cost_is_the_sum_of_every_seat() {
    if isolated("council_cost_is_the_sum_of_every_seat") { return; }
    let f = Fixture::new(false, false);
    let saved = f.debate();
    let seats = saved["members"].as_array().unwrap();
    let mut sum = 0.0;
    for name in ["astra", "fable", "argon"] {
        let seat = seats.iter().find(|m| m["name"] == name).unwrap();
        let usd = seat["usd"].as_f64().unwrap_or(0.0);
        assert!(usd > 0.0, "{name} must be priced in this fixture: {seat}");
        sum += usd;
    }
    let total = saved["cost"]["usd"].as_f64().expect("known seats give a known total");
    assert!((total - sum).abs() < 1e-9,
        "council cost.usd must be the sum of every seat's usd: total {total} vs seats {sum}");
}

#[test]
fn an_unknown_turn_makes_every_total_unknown() {
    if isolated("an_unknown_turn_makes_every_total_unknown") { return; }
    for (missing, ledger_name) in [("astra", "council-astra-spend.json"),
        ("fable", "council-spend.json"), ("argon", "council-argon-spend.json")] {
        let f = Fixture::new(false, false);
        if missing == "astra" {
            let path = f._temp.path().join("usage-codex.py");
            let source = fs::read_to_string(&path).unwrap();
            let source = source.replace("if not os.getenv('FAKE_NO_USAGE') and (thread_id, turn_id) in turn_texts:",
                "if (thread_id, turn_id) in turn_texts and 'COUNCIL ROUND 1' not in turn_texts[(thread_id, turn_id)]:");
            let source = source.replace("            send({'method': 'thread/tokenUsage/updated',",
                "            if 'COUNCIL ROUND 1' not in text: send({'method': 'thread/tokenUsage/updated',");
            fs::write(path, source).unwrap();
        } else {
            let path = f._temp.path().join("usage-member.py");
            let source = fs::read_to_string(&path).unwrap();
            let source = if missing == "fable" {
                source.replace("if 'no-usage' not in scenario and 'result-only' not in scenario:",
                    "if not (phase == 'B' and round_n == 1) and 'no-usage' not in scenario and 'result-only' not in scenario:")
            } else {
                source.replace("'usage': fixture_usage", "**({} if phase == 'B' and round_n == 1 else {'usage': fixture_usage})")
            };
            fs::write(path, source).unwrap();
        }
        let saved = f.debate();
        let unknown = |v: &Value| v.get("usd").is_some_and(Value::is_null)
            && (v["usage_unknown"] == true || v["price"] == "unknown");
        let seat = saved["members"].as_array().unwrap().iter().find(|m| m["name"] == missing).unwrap();
        assert!(unknown(seat), "an_unknown_turn_makes_every_total_unknown: seat total must be unknown: {missing}: {seat}");
        assert!(unknown(&saved["cost"]), "an_unknown_turn_makes_every_total_unknown: council total must be unknown: {}", saved["cost"]);
        let dir = f.store.join("astra");
        let ledger = read_json(&dir.join(ledger_name));
        assert!(unknown(&ledger), "an_unknown_turn_makes_every_total_unknown: member ledger total must be unknown: {ledger}");
        assert!(ledger["tokens"].as_u64().is_some_and(|n| n > 0), "unknown totals must retain known tokens");
        for seat in saved["members"].as_array().unwrap().iter().filter(|m| m["name"] != missing) {
            assert!(seat["usd"].is_number() && seat["usage_unknown"] != true,
                "unaffected seats must retain known totals: {seat}");
        }
        let digest = read_json(&dir.join("council-digest.json"));
        assert!(unknown(&digest["cost"]), "an_unknown_turn_makes_every_total_unknown: digest cost must be unknown");
        let seat = digest["members"].as_array().unwrap().iter().find(|m| m["name"] == missing).unwrap();
        assert!(unknown(seat), "an_unknown_turn_makes_every_total_unknown: digest seat must be unknown");
        f.program("Unknown council totals must survive program copies");
        let digest = read_json(&research_program::program_dir(&f.store).join(Stage::Council.artifact()).join("digest.json"));
        assert!(unknown(&digest["cost"]), "an_unknown_turn_makes_every_total_unknown: program digest cost must be unknown");
        let budget = f.budget();
        assert!(unknown(&budget["spent"][missing]), "an_unknown_turn_makes_every_total_unknown: {missing} program spend must be unknown");
    }
}

fn explicit_member_command_violations(source: &str) -> Vec<String> {
    use syn::{spanned::Spanned, visit::{self, Visit}, Expr, ExprCall, Lit, Pat};
    fn literal(expr: &Expr) -> Option<String> {
        if let Expr::Lit(value) = expr {
            if let Lit::Str(value) = &value.lit { return Some(value.value()); }
        }
        None
    }
    fn path(expr: &Expr) -> String {
        if let Expr::Path(value) = expr {
            value.path.segments.iter().map(|s| s.ident.to_string()).collect::<Vec<_>>().join("::")
        } else { String::new() }
    }
    fn protected(variable: &str) -> bool {
        matches!(variable, "AXIOM_CLAUDE_CMD" | "AXIOM_AGY_CMD" | "AXIOM_CODEX_CMD" | "AXIOM_HOME")
    }
    struct Fake(bool);
    impl<'ast> Visit<'ast> for Fake {
        fn visit_expr_call(&mut self, call: &'ast ExprCall) {
            self.0 |= path(&call.func).split("::").last() == Some("fake");
            visit::visit_expr_call(self, call);
        }
    }
    fn safe_command(value: &Expr) -> bool {
        let mut fake = Fake(false);
        fake.visit_expr(value);
        fake.0 || literal(value).and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .and_then(|argv| argv.first().cloned())
            .is_some_and(|program| program.starts_with("no-such-") || program.starts_with("no-real-"))
    }
    #[derive(Default)]
    struct Guard {
        saved: std::collections::HashMap<String, String>,
        restores: BTreeSet<(usize, usize)>,
        violations: Vec<String>,
    }
    impl Guard {
        fn reject(&mut self, span: proc_macro2::Span, reason: &str) {
            self.violations.push(format!("{}: {reason}", span.start().line));
        }
    }
    impl<'ast> Visit<'ast> for Guard {
        fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
            let saved = std::mem::take(&mut self.saved);
            let restores = std::mem::take(&mut self.restores);
            visit::visit_item_fn(self, item);
            self.saved = saved;
            self.restores = restores;
        }
        fn visit_local(&mut self, local: &'ast syn::Local) {
            if let (Pat::Ident(binding), Some(init)) = (&local.pat, &local.init) {
                if let Expr::Call(call) = &*init.expr {
                    if path(&call.func) == "std::env::var_os" {
                        if let Some(variable) = call.args.first().and_then(literal) {
                            self.saved.insert(binding.ident.to_string(), variable);
                        }
                    }
                }
            }
            visit::visit_local(self, local);
        }
        fn visit_expr_match(&mut self, expr: &'ast syn::ExprMatch) {
            if let Some(variable) = self.saved.get(&path(&expr.expr)) {
                for arm in &expr.arms {
                    let Expr::Call(call) = &*arm.body else { continue; };
                    if call.args.first().and_then(literal).as_ref() != Some(variable) { continue; }
                    let restore = match &arm.pat {
                        Pat::TupleStruct(p) if p.path.is_ident("Some") => {
                            matches!(p.elems.first(), Some(Pat::Ident(binding))
                                if call.args.get(1).is_some_and(|v| path(v) == binding.ident.to_string()))
                                && path(&call.func) == "std::env::set_var"
                        }
                        Pat::Path(p) if p.path.is_ident("None") => path(&call.func) == "std::env::remove_var",
                        Pat::Ident(p) if p.ident == "None" => path(&call.func) == "std::env::remove_var",
                        _ => false,
                    };
                    if restore && arm.guard.is_none() {
                        let start = call.span().start();
                        self.restores.insert((start.line, start.column));
                    }
                }
            }
            visit::visit_expr_match(self, expr);
        }
        fn visit_expr_method_call(&mut self, call: &'ast syn::ExprMethodCall) {
            if call.method == "env" {
                if let Some(variable) = call.args.first().and_then(literal) {
                    if protected(&variable) && variable != "AXIOM_HOME" && !call.args.get(1).is_some_and(safe_command) {
                        self.reject(call.method.span(), &format!("explicit real member command in {variable}"));
                    }
                }
            }
            visit::visit_expr_method_call(self, call);
        }
        fn visit_expr_call(&mut self, call: &'ast ExprCall) {
            let function = path(&call.func);
            if matches!(function.as_str(), "std::env::set_var" | "std::env::remove_var") {
                if let Some(variable) = call.args.first().and_then(literal) {
                    let start = call.span().start();
                    if protected(&variable) && !self.restores.contains(&(start.line, start.column)) {
                        self.reject(call.span(), &format!("unsaved global mutation of {variable}"));
                    }
                }
            }
            if function.ends_with("Command::new") && call.args.first().and_then(literal)
                .is_some_and(|p| matches!(p.as_str(), "claude" | "agy" | "codex")) {
                self.reject(call.span(), "literal real member program");
            }
            visit::visit_expr_call(self, call);
        }
    }
    let mut guard = Guard::default();
    guard.visit_file(&syn::parse_file(source).expect("guard source must parse"));
    guard.violations
}

#[test]
fn guard_catches_explicit_real_member_commands() {
    if isolated("guard_catches_explicit_real_member_commands") { return; }
    for variable in ["AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD", "AXIOM_CODEX_CMD"] {
        let source = format!("fn test() {{ command.env({variable:?}, \"[\\\"claude\\\"]\"); }}");
        assert!(!explicit_member_command_violations(&source).is_empty(), "guard must catch explicit real member env: {variable}");
    }
    for variable in ["AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD", "AXIOM_CODEX_CMD", "AXIOM_HOME"] {
        for action in ["set_var", "remove_var"] {
            let value = if action == "set_var" { ", value" } else { "" };
            let source = format!("fn test() {{ std::env::{action}({variable:?}{value}); }}");
            assert!(!explicit_member_command_violations(&source).is_empty(), "guard must catch unsaved global mutation: {action} {variable}");
        }
        let source = format!("fn test() {{ let saved = std::env::var_os({variable:?}); match saved {{ Some(value) => std::env::set_var({variable:?}, value), None => std::env::remove_var({variable:?}), }} }}");
        assert!(explicit_member_command_violations(&source).is_empty(), "guard must allow same-variable saved restore: {variable}");
    }
    for binary in ["claude", "agy", "codex"] {
        let source = format!("fn test() {{ Command::new({binary:?}); }}");
        assert!(!explicit_member_command_violations(&source).is_empty(), "guard must catch literal real member program: {binary}");
    }
    for value in [r#"serde_json::to_string(&common::fake("fake_member")).unwrap()"#, r#""[\"no-such-agy\"]""#, r#""[\"no-real-agy\"]""#] {
        let source = format!("fn test() {{ command.env(\"AXIOM_AGY_CMD\", {value}); }}");
        assert!(explicit_member_command_violations(&source).is_empty(), "guard must allow fake or missing program: {value}");
    }
}

#[test]
fn no_test_can_launch_a_real_member_cli() {
    if isolated("no_test_can_launch_a_real_member_cli") { return; }
    let test = regex::Regex::new(r"(?m)^[ \t]*#\[test\](?:\s*#\[[^\n]*\])*\s*fn\s+(\w+)\s*\([^)]*\)\s*\{").unwrap();
    let unsafe_env = regex::Regex::new(r#"\.env_clear\s*\(\s*\)|\.env_remove\s*\(\s*"(AXIOM_(?:CLAUDE_CMD|AGY_CMD|CODEX_CMD|HOME))"\s*\)"#).unwrap();
    let variables = ["AXIOM_CLAUDE_CMD", "AXIOM_AGY_CMD", "AXIOM_CODEX_CMD", "AXIOM_HOME"];
    let env_value = |text: &str, variable: &str| {
        regex::Regex::new(&format!(r#"\.env\s*\(\s*"{variable}"\s*,\s*([^\n;]+)"#))
            .unwrap().captures(text).map(|c| c[1].to_owned())
    };
    for file in ["council.rs", "council_argon.rs", "council_robust.rs", "council_docs.rs", "council_nocap.rs",
        "research_program.rs", "research_budget.rs", "program_role_budgets.rs", "role_budgets.rs", "host.rs"] {
        let source = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join(file)).unwrap();
        let violations = explicit_member_command_violations(&source);
        assert!(violations.is_empty(), "no_test_can_launch_a_real_member_cli: {file}:{}", violations.join(&format!("\n{file}:")));
        let location = |offset| format!("{file}:{}", source[..offset].lines().count() + 1);
        for capture in test.captures_iter(&source) {
            let name = &capture[1];
            let start = capture.get(0).unwrap().end();
            let first = source[start..].trim_start().lines().next().unwrap_or("");
            let allow = [("council_nocap.rs", "old_cap_variables_set_to_nan_change_nothing",
                "Compares two child() runs with different cap environments; its child body only runs after child() isolation.")];
            let allowed = allow.iter().any(|(f, n, _reason)| *f == file && *n == name);
            assert!(allowed || (first.starts_with("if ") && (first.contains("isolated_home(") || first.contains("isolated("))),
                "no_test_can_launch_a_real_member_cli: {}: {name} must first route through the isolating helper", location(start));
        }
        let helper = if file == "council_nocap.rs" { "fn child(" } else { "fn isolated_home(" };
        let start = source.find(helper).unwrap_or_else(|| panic!(
            "no_test_can_launch_a_real_member_cli: {file}:1: missing isolating helper"));
        let body = &source[start..source[start..].find("\n}").map(|end| start + end).unwrap_or(source.len())];
        assert!(body.contains("tempdir()") || body.contains("common::temp()"),
            "no_test_can_launch_a_real_member_cli: {}: helper needs a temp home", location(start));
        for variable in variables {
            let value = env_value(body, variable).unwrap_or_default();
            let safe = if variable == "AXIOM_HOME" { value.contains(".path()") } else { value.contains("fake(") };
            assert!(safe, "no_test_can_launch_a_real_member_cli: {}: helper must set {variable} to a fake or temp value", location(start));
        }
        for capture in unsafe_env.captures_iter(&source) {
            let hit = capture.get(0).unwrap();
            let start = source[..hit.start()].rfind(';').map_or(0, |i| i + 1);
            let end = source[hit.end()..].find(';').map_or(source.len(), |i| hit.end() + i);
            let command = &source[start..end];
            for variable in variables.into_iter().filter(|v| capture.get(1).is_none_or(|c| c.as_str() == *v)) {
                let value = env_value(command, variable).unwrap_or_default();
                let safe = if variable == "AXIOM_HOME" { value.contains(".path()") } else { value.contains("fake(") };
                assert!(safe, "no_test_can_launch_a_real_member_cli: {}: command removes {variable} without a fake or temp replacement", location(hit.start()));
            }
        }
    }
}

fn budget_refusal_violations(source: &str) -> Vec<String> {
    use syn::{parse::Parser, punctuated::Punctuated, spanned::Spanned, visit::Visit, Expr, Token};

    fn operands(mac: &syn::Macro) -> Vec<Expr> {
        Punctuated::<Expr, Token![,]>::parse_terminated
            .parse2(mac.tokens.clone())
            .map(|items| items.into_iter().collect())
            .unwrap_or_default()
    }

    fn literal(expr: &Expr) -> Option<String> {
        match expr {
            Expr::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
            _ => None,
        }
    }

    fn decoded_record(expr: &Expr) -> bool {
        match expr {
            Expr::MethodCall(m) if m.method == "unwrap" || m.method == "expect" => decoded_record(&m.receiver),
            Expr::Call(c) => matches!(&*c.func, Expr::Path(p) if p.path.segments.last()
                .is_some_and(|s| matches!(s.ident.to_string().as_str(), "decode" | "from_str" | "from_slice" | "from_value"))),
            _ => false,
        }
    }

    #[derive(Default)]
    struct Scan {
        errors: std::collections::HashSet<String>,
        hits: Vec<String>,
    }
    impl Scan {
        fn from_error(&self, expr: &Expr) -> bool {
            match expr {
                Expr::MethodCall(m) => m.method == "unwrap_err" || m.method == "expect_err" || self.from_error(&m.receiver),
                Expr::Field(f) => self.from_error(&f.base),
                Expr::Path(p) => p.path.get_ident().is_some_and(|id| self.errors.contains(&id.to_string())),
                _ => false,
            }
        }

        fn expects_cut(&self, actual: &Expr, expected: &Expr) -> bool {
            match literal(expected).as_deref() {
                Some("BudgetCut" | "budget_cut") => !decoded_record(actual),
                Some("budget_exceeded" | "BUDGET_EXCEEDED") => self.from_error(actual),
                _ => false,
            }
        }

        fn compare(&self, a: &Expr, b: &Expr) -> bool {
            self.expects_cut(a, b) || self.expects_cut(b, a)
        }

        fn expects_refusal(&self, expr: &Expr) -> bool {
            match expr {
                Expr::Binary(b) if matches!(b.op, syn::BinOp::Eq(_)) => self.compare(&b.left, &b.right),
                Expr::Binary(b) if matches!(b.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) =>
                    self.expects_refusal(&b.left) || self.expects_refusal(&b.right),
                Expr::Paren(p) => self.expects_refusal(&p.expr),
                Expr::MethodCall(m) if m.method == "any" || m.method == "all" =>
                    m.args.iter().any(|a| matches!(a, Expr::Closure(c) if self.expects_refusal(&c.body))),
                Expr::MethodCall(m) if m.method == "contains" => m.args.first().is_some_and(|v| self.expects_cut(&m.receiver, v)),
                Expr::Macro(m) if m.mac.path.is_ident("matches") => {
                    let args = operands(&m.mac);
                    matches!(args.as_slice(), [a, b, ..] if self.expects_cut(a, b))
                }
                _ => false,
            }
        }
    }
    impl<'ast> Visit<'ast> for Scan {
        fn visit_block(&mut self, block: &'ast syn::Block) {
            let outer = self.errors.clone();
            syn::visit::visit_block(self, block);
            self.errors = outer;
        }

        fn visit_local(&mut self, local: &'ast syn::Local) {
            if let syn::Pat::Ident(p) = &local.pat {
                let name = p.ident.to_string();
                if local.init.as_ref().is_some_and(|i| self.from_error(&i.expr)) {
                    self.errors.insert(name);
                } else {
                    self.errors.remove(&name);
                }
            }
            syn::visit::visit_local(self, local);
        }

        fn visit_macro(&mut self, mac: &'ast syn::Macro) {
            let name = mac.path.segments.last().map(|s| s.ident.to_string());
            let bad = match name.as_deref() {
                Some("assert_eq" | "debug_assert_eq") => matches!(operands(mac).as_slice(), [a, b, ..] if self.compare(a, b)),
                Some("assert" | "debug_assert") => operands(mac).first().is_some_and(|e| self.expects_refusal(e)),
                _ => false,
            };
            if bad {
                self.hits.push(format!("{}: assertion expects a budget refusal", mac.span().start().line));
            }
        }
    }
    let mut scan = Scan::default();
    scan.visit_file(&syn::parse_file(source).expect("budget guard input must be Rust"));
    scan.hits
}

#[test]
fn council_entry_stays_within_the_source_file_limit() {
    if isolated("council_entry_stays_within_the_source_file_limit") { return; }
    let lines = include_str!("../src/council/mod.rs").lines().count();
    assert!(lines < 800, "council entry must be below 800 lines, found {lines}");
}

#[test]
fn budget_refusal_guard_catches_legacy_assertions() {
    if isolated("budget_refusal_guard_catches_legacy_assertions") { return; }
    for (label, snippet) in [
        ("Status::BudgetCut", r#"#[test] fn t() { assert_eq!(reply.status, Status::BudgetCut); }"#),
        ("budget_cut literal", r#"#[test] fn t() { assert_eq!(turn["status"], "budget_cut"); }"#),
        ("budget_exceeded error", r#"#[test] fn t() { assert_eq!(call().unwrap_err().kind, "budget_exceeded"); }"#),
        ("stored error", r#"#[test] fn t() { let e = call().unwrap_err(); assert_eq!("budget_exceeded", e.kind); }"#),
        ("matches", r#"#[test] fn t() { assert!(matches!(turn.status, Status::BudgetCut)); }"#),
        ("assert equality", r#"#[test] fn t() { assert!(turn["status"] == "budget_cut"); }"#),
    ] {
        let hits = budget_refusal_violations(snippet);
        assert!(
            !hits.is_empty(),
            "Departure 15: budget refusal guard must catch {label} assertion"
        );
    }
    for clean in [
        r#"#[test] fn t() { assert!(!saved.to_string().contains("budget_cut")); }"#,
        r#"#[test] fn t() { assert!(events.iter().any(|e| e.kind == kinds::BUDGET_EXCEEDED)); }"#,
        r#"#[test] fn t() { assert_ne!(reply.status, Status::BudgetCut); }"#,
        r#"#[test] fn t() { assert!(turn["status"] != "budget_cut"); }"#,
        r#"#[test] fn t() { assert_eq!(event.kind, "budget_exceeded"); }"#,
        r#"#[test] fn t() { assert_eq!(decode("budget_cut").unwrap(), Status::BudgetCut); }"#,
    ] {
        let hits = budget_refusal_violations(clean);
        assert!(hits.is_empty(), "Departure 15: guard must allow no-caps assertion: {clean} -> {hits:?}");
    }
}

#[test]
fn no_test_asserts_budget_refusal() {
    if isolated("no_test_asserts_budget_refusal") { return; }
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests");
    let mut files = Vec::new();
    walk(&root, &mut files);
    files.sort();
    let mut violations = Vec::new();
    for file in files {
        let source = fs::read_to_string(&file).unwrap();
        let rel = file.strip_prefix(&root).unwrap().display().to_string();
        for hit in budget_refusal_violations(&source) {
            violations.push(format!("{rel}:{hit}"));
        }
    }
    assert!(
        violations.is_empty(),
        "Departure 15: tests/ must not assert a budget refusal or BudgetCut:\n{}",
        violations.join("\n")
    );
}
