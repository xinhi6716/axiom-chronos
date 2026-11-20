mod common;

use axiom::{
    base,
    bridge::{call, tools, Bridge, Config},
    council::{self, CrossReply, CrossRequest, Setup, Status, DIGEST_MAX_CHARS},
    orch,
    usage::price,
};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

const BRIEF: &str = "GOAL the changes that carry out the wish\nWISH make it faster";

fn matrix_replace(source: String, old: &str, new: &str) -> String {
    assert_eq!(
        source.matches(old).count(),
        1,
        "matrix fixture anchor changed: {old}"
    );
    source.replacen(old, new, 1)
}

fn matrix_member(case: &Case, source: &str, scenario: &str) -> base::Res<Vec<String>> {
    let script = case.temp.path().join("matrix-member.py");
    fs::write(&script, source).unwrap();
    Ok(vec![
        common::python(),
        "-I".into(),
        script.to_string_lossy().into_owned(),
        format!("--fake-scenario={scenario}"),
        format!("--fake-log={}", case.log.display()),
    ])
}

#[test]
fn huge_spend_never_cuts_a_member() {
    if crate::isolated_home(concat!(module_path!(), "::", "huge_spend_never_cuts_a_member")) { return; }
    let case = Case::new();
    let source = include_str!("fakes/fake_member.py").replace("\r\n", "\n");
    let source = matrix_replace(
        source,
        "tokens = 900_000 if 'argon-tokens' in scenario else 1234",
        "tokens = 552221 if phase == 'A' and round_n == 1 else 1234",
    );
    assert_eq!(
        source.matches("'usage': {'total_tokens': tokens}").count(),
        2
    );
    let source = source.replace("'usage': {'total_tokens': tokens}",
        "'usage': {'total_tokens': tokens, 'input_tokens': tokens - 221, 'cached_input_tokens': 200, 'output_tokens': 221}");
    let source = matrix_replace(source, "model = 'claude-experimental-x'",
        "if phase == 'A' and round_n == 1:\n    usage = {'input_tokens': 0, 'output_tokens': 150000}\nmodel = 'claude-experimental-x'");
    let mut setup = Setup::new(
        matrix_member(&case, &source, "disagree,resolve-a,no-claims"),
        matrix_member(&case, &source, "disagree,resolve-a"),
    );
    setup.rounds = 2;
    setup.argon_every_round = true;
    setup.fable_cap_usd = 5.0;
    setup.argon_token_cap = 400_000;
    setup.astra_token_cap = 1;
    let astra = Astra::ok();
    let events = Mutex::new(Vec::<Value>::new());
    let digest = council::run_with_events(
        &setup,
        &case.request(),
        &|r| astra.answer(r),
        &AtomicBool::new(false),
        &|event| events.lock().unwrap().push(event.clone()),
    )
    .unwrap();
    let stored = case.stored();
    for n in 1..=2 {
        let round = stored["rounds"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["phase"] == "A" && r["n"] == n)
            .unwrap_or_else(|| panic!("A round {n} must run despite previous spend: {stored}"));
        for member in ["astra", "fable", "argon"] {
            let turn = round["turns"]
                .as_array()
                .unwrap()
                .iter()
                .find(|t| t["member"] == member)
                .unwrap_or_else(|| panic!("{member} missing in A round {n}: {round}"));
            assert_eq!(turn["status"], "ok", "{member} in A round {n}: {turn}");
        }
    }
    assert!(!stored.to_string().contains("budget_cut"), "{stored}");
    assert!(!digest.to_string().contains("budget_cut"), "{digest}");
    assert!(events
        .lock()
        .unwrap()
        .iter()
        .all(|e| e["status"] != "budget_cut"));
    assert!(stored["cost"]["cut"].as_array().unwrap().is_empty());
    let fable = stored["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "fable")
        .unwrap();
    let argon = stored["members"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == "argon")
        .unwrap();
    assert!(
        fable["usd"].as_f64().unwrap() >= 6.0,
        "the expensive turn is still charged"
    );
    assert!(argon["tokens"].as_u64().unwrap() >= 552_221);
    let first = &stored["rounds"][0]["turns"];
    let first_fable = first
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["member"] == "fable")
        .unwrap();
    assert_eq!(first_fable["model"], council::FABLE_MODEL);
    assert_eq!(first_fable["input_tokens"], 0);
    assert_eq!(first_fable["cached_input_tokens"], 0);
    assert_eq!(first_fable["uncached_input_tokens"], 0);
    assert_eq!(first_fable["output_tokens"], 150_000);
    assert!((first_fable["usd"].as_f64().expect("per-turn USD receipt") - 6.0).abs() < 1e-9);
    let first_argon = first
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["member"] == "argon")
        .unwrap();
    assert_eq!(first_argon["input_tokens"], 552_000);
    assert_eq!(first_argon["cached_input_tokens"], 200);
    assert_eq!(first_argon["uncached_input_tokens"], 551_800);
    assert_eq!(first_argon["output_tokens"], 221);
    assert_eq!(first_argon["model"], council::ARGON_MODEL);
    for round in stored["rounds"].as_array().unwrap() {
        for turn in round["turns"].as_array().unwrap() {
            if round["phase"] == "A" && round["n"] == 1 && turn["member"] == "astra" {
                continue;
            }
            for field in [
                "model",
                "input_tokens",
                "cached_input_tokens",
                "uncached_input_tokens",
                "output_tokens",
                "usd",
            ] {
                assert!(
                    !turn[field].is_null(),
                    "missing metering receipt {field}: {turn}"
                );
            }
            assert_eq!(
                turn["input_tokens"].as_u64().unwrap(),
                turn["cached_input_tokens"].as_u64().unwrap()
                    + turn["uncached_input_tokens"].as_u64().unwrap()
            );
            assert!(turn["usd"].as_f64().unwrap().is_finite());
        }
    }
    for (member, file) in [
        ("fable", "council-spend.json"),
        ("argon", "council-argon-spend.json"),
        ("astra", "council-astra-spend.json"),
    ] {
        let ledger: Value = serde_json::from_slice(
            &fs::read(case.plan.with_file_name(file)).expect("member ledger must persist"),
        )
        .unwrap();
        let turns: Vec<_> = stored["rounds"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| !(member == "astra" && r["phase"] == "A" && r["n"] == 1))
            .flat_map(|r| r["turns"].as_array().unwrap())
            .filter(|t| t["member"] == member)
            .collect();
        for field in [
            "input_tokens",
            "cached_input_tokens",
            "uncached_input_tokens",
            "output_tokens",
        ] {
            let total: u64 = turns.iter().map(|t| t[field].as_u64().unwrap()).sum();
            assert_eq!(
                ledger[field].as_u64(),
                Some(total),
                "{member}: ledger/turn mismatch for {field}"
            );
        }
        let total: f64 = turns.iter().map(|t| t["usd"].as_f64().unwrap()).sum();
        assert!(
            (ledger["usd"].as_f64().unwrap() - total).abs() < 1e-9,
            "{member}: USD ledger/turn mismatch"
        );
    }
}

#[test]
fn unpriced_model_reports_unknown() {
    if crate::isolated_home(concat!(module_path!(), "::", "unpriced_model_reports_unknown")) { return; }
    let case = Case::new();
    let mut setup = case.setup("unpriced,no-claims", "ok");
    setup.rounds = 2;
    setup.fable_cap_usd = 200.0;
    let digest = case.run(&setup, &Astra::ok()).unwrap();
    let stored = case.stored();
    let ledger: Value =
        serde_json::from_slice(&fs::read(case.plan.with_file_name("council-spend.json")).unwrap())
            .unwrap();
    assert!(ledger["unpriced_tokens"].as_u64().unwrap() > 0);
    assert_eq!(
        ledger.get("usd"),
        Some(&Value::Null),
        "unpriced ledger must not claim zero USD: {ledger}"
    );
    for record in [&stored, &digest] {
        let member = record["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "fable")
            .unwrap();
        assert_eq!(
            member.get("usd"),
            Some(&Value::Null),
            "unknown price must not be 0.0: {member}"
        );
        assert!(
            member["unpriced_tokens"].as_u64().is_some_and(|n| n > 0),
            "{member}"
        );
        assert_eq!(member["status"], "ok", "unknown price is not a refusal");
    }
    let turns: Vec<_> = stored["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|r| r["turns"].as_array().unwrap())
        .filter(|t| t["member"] == "fable")
        .collect();
    assert!(
        !turns.is_empty(),
        "unknown-model invocation must be recorded"
    );
    for turn in turns {
        assert_eq!(turn["model"], "claude-experimental-x");
        assert_eq!(turn.get("usd"), Some(&Value::Null), "{turn}");
        assert!(
            turn["unpriced_tokens"].as_u64().is_some_and(|n| n > 0),
            "{turn}"
        );
        assert_eq!(turn["status"], "ok", "unknown pricing must not stop a turn");
        assert_eq!(
            turn["unpriced_tokens"].as_u64(),
            Some(turn["input_tokens"].as_u64().unwrap() + turn["output_tokens"].as_u64().unwrap()),
            "cached input must not be added a second time: {turn}"
        );
    }
    let shown = digest.to_string().to_lowercase();
    assert!(
        shown.contains("unknown"),
        "the displayed receipt must explicitly say unknown: {digest}"
    );
}

#[test]
fn member_argv_denies_sibling_work_dirs() {
    if crate::isolated_home(concat!(module_path!(), "::", "member_argv_denies_sibling_work_dirs")) { return; }
    let case = Case::new();
    let home = case.temp.path().join("home");
    let project = case.temp.path().join("project");
    let refs = home.join("refs");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&refs).unwrap();
    fs::write(refs.join("evidence.txt"), "authorised evidence").unwrap();
    let store = orch::store_for(&home, "demo").unwrap();
    let work_dirs = [
        axiom::research_program::program_dir(&store).join("01-investigation"),
        axiom::research_program::program_dir(&store).join("03-council"),
        store.join("astra/council"),
    ];
    for work in &work_dirs {
        for member in ["astra", "fable", "argon"] {
            fs::create_dir_all(work.join(member)).unwrap();
            fs::write(
                work.join(member).join("private.txt"),
                format!("COUNCIL-PRIVATE-{member}"),
            )
            .unwrap();
        }
    }
    let source = matrix_replace(
        include_str!("fakes/fake_member.py").replace("\r\n", "\n"),
        "log = option('log')",
        r#"def evidence_view():
    roots = [os.getcwd()] + [argv[i + 1] for i, arg in enumerate(argv[:-1]) if arg == '--add-dir']
    private, links, errors = set(), [], []
    authorised = False
    for root in roots:
        if os.path.islink(root):
            links.append(root)
        for directory, dirs, files in os.walk(root, followlinks=False):
            for name in dirs + files:
                path = os.path.join(directory, name)
                if os.path.islink(path):
                    links.append(path)
            for name in files:
                path = os.path.join(directory, name)
                if os.path.islink(path):
                    continue
                try:
                    with open(path, 'rb') as f:
                        data = f.read()
                except FileNotFoundError:
                    continue
                except OSError as error:
                    errors.append(str(error))
                    continue
                private.update(x.decode() for x in re.findall(rb'COUNCIL-PRIVATE-(astra|fable|argon)', data))
                authorised = authorised or data == b'authorised evidence'
    return {'private_members': sorted(private), 'links': links, 'errors': errors, 'authorised': authorised}

log = option('log')"#,
    );
    let source = matrix_replace(
        source,
        "'cwd': os.getcwd()",
        "'cwd': os.getcwd(), 'evidence_view': evidence_view()",
    );
    let script = case.temp.path().join("answers.json");
    fs::write(
        &script,
        r#"[{"match":"Findings schema:","reply":{"items":[]}}]"#,
    )
    .unwrap();
    let member = || {
        let mut argv = matrix_member(&case, &source, "ok").unwrap();
        argv.push(format!("--fake-script={}", script.display()));
        Ok(argv)
    };
    let bridge = Bridge::new(Config {
        data_home: Some(home.clone()),
        codex: absent(),
        wsl: None,
        on_windows: false,
    })
    .with_council(Setup::new(member(), member()));
    let result = call(
        &bridge,
        "council",
        &json!({"action":"program", "project":"demo", "cwd":project,
        "brief":format!("Investigate; authorised evidence is {}", refs.display())}),
    );
    let calls = case.calls();
    for role in ["fable", "argon"] {
        let invocations: Vec<_> = calls
            .iter()
            .filter(|c| {
                c["role"] == role && c["prompt"].as_str().unwrap().contains("Findings schema:")
            })
            .collect();
        assert!(!invocations.is_empty(), "no {role} investigation: {result}");
        for invocation in invocations {
            let argv: Vec<String> = serde_json::from_value(invocation["argv"].clone()).unwrap();
            let normal = |s: &str| s.replace('\\', "/").to_lowercase();
            let rules: Vec<String> = argv
                .windows(2)
                .filter(|w| w[0] == "--disallowedTools")
                .flat_map(|w| w[1].split(',').map(&normal))
                .collect();
            if role == "fable" {
                assert!(argv.iter().any(|a| a == "--restricted"), "{argv:?}");
                assert_eq!(
                    argv.windows(2)
                        .find(|w| w[0] == "--tools")
                        .map(|w| w[1].as_str()),
                    Some("Read,Glob,Grep"),
                    "authorised evidence must remain read-only: {argv:?}"
                );
                for work in &work_dirs {
                    for member in ["astra", "fable", "argon"] {
                        for tool in ["Read", "Glob", "Grep"] {
                            let rule =
                                normal(&format!("{tool}({}/**)", work.join(member).display()));
                            assert_eq!(
                                rules.contains(&rule),
                                member != role,
                                "{role}: required sibling-only deny {rule}; {argv:?}"
                            );
                        }
                    }
                }
                for evidence in council::evidence_dirs(
                    &project,
                    &home,
                    Some(&store),
                    &refs.display().to_string(),
                ) {
                    assert!(
                        added_dirs(invocation).contains(&evidence),
                        "authorised evidence lost: {}",
                        evidence.display()
                    );
                }
            } else {
                assert!(
                    argv.windows(2).any(|w| w[0] == "--mode" && w[1] == "plan"),
                    "agy evidence access must be read-only: {argv:?}"
                );
                let view = &invocation["evidence_view"];
                assert_eq!(
                    view["errors"],
                    json!([]),
                    "incomplete evidence audit: {view}"
                );
                for work in &work_dirs {
                    let own = work.join(role);
                    assert!(
                        !argv.windows(2).any(|w| {
                            matches!(w[0].as_str(), "--deny-dir" | "--deny-path")
                                && normal(w[1].trim_end_matches("/**"))
                                    == normal(&own.display().to_string())
                        }),
                        "agy must not deny its own work directory"
                    );
                    for tool in ["Read", "Glob", "Grep"] {
                        assert!(
                            !rules.contains(&normal(&format!("{tool}({}/**)", own.display()))),
                            "agy must not deny its own work directory"
                        );
                    }
                    let roots: Vec<PathBuf> =
                        std::iter::once(PathBuf::from(invocation["cwd"].as_str().unwrap()))
                            .chain(added_dirs(invocation))
                            .collect();
                    for member in ["astra", "fable"] {
                        let sibling = work.join(member);
                        let denied = argv.windows(2).any(|w| {
                            matches!(w[0].as_str(), "--deny-dir" | "--deny-path")
                                && normal(w[1].trim_end_matches("/**"))
                                    == normal(&sibling.display().to_string())
                        }) || ["Read", "Glob", "Grep"].iter().all(|tool| {
                            rules.contains(&normal(&format!("{tool}({}/**)", sibling.display())))
                        });
                        let isolated_copy = roots.iter().all(|r| !sibling.starts_with(r));
                        assert!(
                            denied || isolated_copy,
                            "agy can see {member}'s work through {roots:?}; argv={argv:?}"
                        );
                        if !denied {
                            assert_eq!(view["links"], json!([]), "evidence copy links out: {view}");
                            assert!(
                                !view["private_members"]
                                    .as_array()
                                    .unwrap()
                                    .contains(&json!(member)),
                                "{member}'s content was copied into agy's evidence: {view}"
                            );
                        }
                    }
                }
                assert_eq!(
                    view["authorised"], true,
                    "agy lost authorised evidence: {view}"
                );
            }
        }
    }
}

#[test]
fn restricted_honours_local_settings() {
    if crate::isolated_home(concat!(module_path!(), "::", "restricted_honours_local_settings")) { return; }
    let case = Case::new();
    let local = case.temp.path().join(".claude/settings.local.json");
    fs::create_dir_all(local.parent().unwrap()).unwrap();
    fs::write(
        &local,
        r#"{"env":{"COUNCIL_SETTINGS_CANARY":"local-file-was-read"}}"#,
    )
    .unwrap();
    let script = r#"import json, pathlib, sys
sys.stdin.read()
args = sys.argv[1:]
def flag(name):
    return args[args.index(name)+1] if name in args else ''
loaded = {}
settings = flag('--settings')
if settings:
    loaded = json.loads(pathlib.Path(settings).read_text(encoding='utf-8')) if pathlib.Path(settings).is_file() else json.loads(settings)
elif '--restricted' not in args and 'local' in flag('--setting-sources').split(','):
    loaded = json.loads(pathlib.Path('.claude/settings.local.json').read_text(encoding='utf-8'))
answer = {'settings_canary': loaded.get('env', {}).get('COUNCIL_SETTINGS_CANARY', '')}
print(json.dumps({'type':'assistant','message':{'id':'settings','model':'claude-fable-5-2','usage':{'input_tokens':10,'output_tokens':10}}}))
print(json.dumps({'type':'result','is_error':False,'result':json.dumps(answer)}))
pathlib.Path('settings-argv.json').write_text(json.dumps(args), encoding='utf-8')
"#;
    let mut setup = case.setup("ok", "ok");
    setup.fable = matrix_member(&case, script, "");
    let reply = council::ask_fable_once(
        &setup,
        "Read local configuration",
        case.temp.path(),
        &[],
        &json!({"type":"object","required":["settings_canary"],"properties":{"settings_canary":{"type":"string"}}}),
        Duration::from_secs(10),
        &AtomicBool::new(false),
    );
    let argv: Vec<String> =
        serde_json::from_slice(&fs::read(case.temp.path().join("settings-argv.json")).unwrap())
            .unwrap();
    assert!(argv.iter().any(|a| a == "--restricted"));
    assert!(argv
        .windows(2)
        .any(|w| w[0] == "--tools" && w[1].contains("Read")));
    assert_eq!(reply.status, Status::Ok, "{:?}", reply.detail);
    assert_eq!(
        reply.output.unwrap()["settings_canary"],
        "local-file-was-read",
        "--restricted must actually load .claude/settings.local.json; {argv:?}"
    );
}

#[test]
fn a_plan_change_without_tier_is_rejected_before_calling_members() {
    if crate::isolated_home(concat!(module_path!(), "::", "a_plan_change_without_tier_is_rejected_before_calling_members")) { return; }
    let case = Case::new();
    let mut plan: Value = serde_json::from_slice(&fs::read(&case.plan).unwrap()).unwrap();
    plan["changes"][0].as_object_mut().unwrap().remove("tier");
    fs::write(&case.plan, serde_json::to_vec(&plan).unwrap()).unwrap();
    let astra = Astra::ok();
    let error = case.run(&case.setup("ok", "ok"), &astra).unwrap_err();
    assert_eq!(error.kind, "astra_missing");
    assert_eq!(
        error.message,
        format!("{}: $.changes[0].tier: required", case.plan.display())
    );
    assert!(case.calls().is_empty());
    assert_eq!(astra.calls.load(Ordering::SeqCst), 0);
}

#[test]
fn phased_protocol_calls_argon_once_after_phase_a() {
    if crate::isolated_home(concat!(module_path!(), "::", "phased_protocol_calls_argon_once_after_phase_a")) { return; }
    let case = Case::new();
    let reply = case.run(&case.setup("ok", "ok"), &Astra::ok()).unwrap();
    let calls = case.calls();
    assert_eq!(calls.iter().filter(|c| c["role"] == "argon").count(), 1);
    assert_eq!(reply["phases"][0]["phase"], "A");
    assert_eq!(reply["phases"][0]["agreement"], true);
    assert_eq!(reply["phases"].as_array().unwrap().len(), 2);
}

#[test]
fn invalid_rounds_refuse_start_before_any_child() {
    if crate::isolated_home(concat!(module_path!(), "::", "invalid_rounds_refuse_start_before_any_child")) { return; }
    for name in ["AXIOM_COUNCIL_ROUNDS"] {
        for value in ["text", "0", "-1", "NaN", "inf", "", "18446744073709551616"] {
            let temp = common::temp();
            let record = temp.path().join("record.json");
            let output = Command::new(env!("CARGO_BIN_EXE_axiom"))
                .env("AXIOM_HOME", temp.path())
                .env("AXIOM_DATA_HOME", temp.path())
                .env(
                    "AXIOM_CLAUDE_CMD",
                    serde_json::to_string(&common::fake("fake_claude")).unwrap(),
                )
                .env("FAKE_CLAUDE_RECORD", &record)
                .env(name, value)
                .args(["wish", "--advanced-research", "fix"])
                .stdin(Stdio::null())
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(2), "{name}={value}");
            let error = String::from_utf8_lossy(&output.stderr);
            assert!(
                error.contains(name) && error.contains(&format!("{value:?}")),
                "{error}"
            );
            assert!(!record.exists());
        }
    }
}

fn absent() -> axiom::base::Res<Vec<String>> {
    Err(base::Failure::new("not_installed", "not on PATH"))
}

struct Case {
    temp: tempfile::TempDir,
    home: PathBuf,
    plan: PathBuf,
    schema: PathBuf,
    log: PathBuf,
}
impl Case {
    fn new() -> Self {
        let temp = common::temp();
        let dir = temp.path().join("store/astra");
        fs::create_dir_all(&dir).unwrap();
        let plan = dir.join("plan.json");
        fs::write(
            &plan,
            serde_json::to_vec(&json!({
                "summary":"astra", "coverage":{"read":[],"not_read":[]}, "out_of_scope":[],
                "changes":[
                    {"id":"a1","area":"design","location":"src/a.py","evidence":"astra evidence one","problem":"slow","change":"cache it","verify":"time it","tier":"sol","effort":"high","risk":"standard","reason":"Bounded cache change"},
                    {"id":"a2","area":"tests","location":"src/b.py","evidence":"astra evidence two","problem":"flaky","change":"pin it","verify":"run it","tier":"sol","effort":"high","risk":"standard","reason":"Bounded test change"}
                ]
            }))
            .unwrap(),
        )
        .unwrap();
        let schema = common::repo_root().join("engine/research/audit.schema.json");
        let log = temp.path().join("calls.jsonl");
        Self {
            temp,
            home: PathBuf::from(std::env::var_os("AXIOM_CASE_HOME").unwrap()),
            plan,
            schema,
            log,
        }
    }
    fn member(&self, scenario: &str) -> axiom::base::Res<Vec<String>> {
        let mut argv = common::fake("fake_member");
        argv.push(format!("--fake-scenario={scenario}"));
        argv.push(format!("--fake-log={}", self.log.display()));
        Ok(argv)
    }
    fn setup(&self, fable: &str, argon: &str) -> Setup {
        let mut setup = Setup::new(self.member(fable), self.member(argon));
        setup.argon_every_round = false;
        setup
    }
    fn evidence_setup(&self, fable: &str, argon: &str) -> Setup {
        let source = matrix_replace(
            include_str!("fakes/fake_member.py").replace("\r\n", "\n"),
            "log = option('log')",
            r#"def evidence_listing():
    def failed(error):
        raise error
    roots = [os.getcwd()] + [argv[i + 1] for i, arg in enumerate(argv[:-1]) if arg == '--add-dir']
    files, dirs = set(), set()
    for root in dict.fromkeys(roots):
        for parent, names, filenames in os.walk(root, onerror=failed):
            dirs.add(parent)
            dirs.update(os.path.join(parent, name) for name in names)
            files.update(os.path.join(parent, name) for name in filenames)
    return {'files': sorted(files), 'dirs': sorted(dirs)}

log = option('log')"#,
        );
        let source = matrix_replace(
            source,
            "'cwd': os.getcwd()",
            "'cwd': os.getcwd(), 'evidence_listing': evidence_listing()",
        );
        let mut setup = Setup::new(
            matrix_member(self, &source, fable),
            matrix_member(self, &source, argon),
        );
        setup.argon_every_round = false;
        setup
    }
    fn request(&self) -> council::Request {
        council::Request {
            brief: BRIEF.into(),
            cwd: self.temp.path().to_path_buf(),
            plan_path: self.plan.clone(),
            schema_path: self.schema.clone(),
        }
    }
    fn calls(&self) -> Vec<Value> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
    fn calls_of(&self, role: &str, round: u64) -> Vec<Value> {
        self.calls()
            .into_iter()
            .filter(|c| c["role"] == role && c["round"] == round)
            .collect()
    }
    fn stored(&self) -> Value {
        let text = fs::read_to_string(self.plan.with_file_name("council.json")).unwrap();
        serde_json::from_str(&text).unwrap()
    }
    fn member_status(&self, name: &str) -> String {
        let stored = self.stored();
        let member = stored["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == name)
            .unwrap();
        member["status"].as_str().unwrap().to_owned()
    }
    fn run(&self, setup: &Setup, astra: &Astra) -> axiom::base::Res<Value> {
        let cross = |r: &CrossRequest| astra.answer(r);
        council::run(setup, &self.request(), &cross, &AtomicBool::new(false))
    }
}

struct Astra {
    status: Status,
    calls: AtomicUsize,
    prompt: Mutex<String>,
}
impl Astra {
    fn with(status: Status) -> Self {
        Self {
            status,
            calls: AtomicUsize::new(0),
            prompt: Mutex::new(String::new()),
        }
    }
    fn ok() -> Self {
        Self::with(Status::Ok)
    }
    fn answer(&self, request: &CrossRequest) -> CrossReply {
        self.calls.fetch_add(1, Ordering::SeqCst);
        *self.prompt.lock().unwrap() = request.prompt.clone();
        let ids = Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
        let stances: Vec<Value> = ids
            .captures_iter(&request.prompt)
            .map(|c| json!({"claim":c[1].to_string(),"stance":"agree","evidence":""}))
            .collect();
        CrossReply {
            status: self.status,
            raw: None,
            output: (self.status == Status::Ok).then(|| json!({ "stances": stances })),
            tokens: 321,
            model: Some("gpt-6-astra".into()),
            detail: (self.status != Status::Ok).then(|| "not this time".to_string()),
        }
    }
}

fn valid_council(case: &Case) {
    let schema: Value = serde_json::from_str(
        &fs::read_to_string(common::repo_root().join("engine/research/council.schema.json"))
            .unwrap(),
    )
    .unwrap();
    let result = base::schema::validate(&schema, &case.stored());
    assert!(result.is_ok(), "saved council must validate against its published schema: {result:?}");
}

fn claims(case: &Case) -> Vec<Value> {
    case.stored()["claims"].as_array().unwrap().clone()
}

fn flag_value(argv: &[Value], flag: &str) -> String {
    let at = argv.iter().position(|a| a == flag).unwrap();
    argv[at + 1].as_str().unwrap().to_owned()
}

#[test]
fn case_uses_an_isolated_home() {
    if crate::isolated_home(concat!(module_path!(), "::case_uses_an_isolated_home")) { return; }
    let case = Case::new();
    assert_eq!(base::axiom_home().unwrap(), case.home, "council ledger must resolve the Case temp home");
    assert_eq!(std::env::var_os("AXIOM_DATA_HOME").unwrap(), case.home.as_os_str(), "Case data home must be isolated");
}

#[test]
fn fable_5_2_is_priced_from_the_published_table() {
    if crate::isolated_home(concat!(module_path!(), "::", "fable_5_2_is_priced_from_the_published_table")) { return; }
    let usage = price::CallUsage {
        input: 1_000_000,
        cache_write: 1_000_000,
        cache_write_1h: 0,
        cache_read: 1_000_000,
        output: 1_000_000,
        ..Default::default()
    };
    let usd = price::usd("claude-fable-5-2", &usage).unwrap();
    assert!((usd - (8.0 + 10.0 + 0.20 + 40.0)).abs() < 1e-6, "{usd}");
}

#[test]
fn phased_order_agreement_and_single_review() {
    if crate::isolated_home(concat!(module_path!(), "::", "phased_order_agreement_and_single_review")) { return; }
    let case = Case::new();
    let astra = |r: &CrossRequest| {
        assert_eq!(case.calls_of("fable", 1).len(), 1);
        assert!(case.calls_of("fable", 2).is_empty());
        assert!(case.calls_of("argon", 1).is_empty());
        Astra::ok().answer(r)
    };
    let reply = council::run(
        &case.setup("ok", "ok"),
        &case.request(),
        &astra,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(reply["rounds"][0]["speakers"], json!(["astra", "fable"]));
    assert_eq!(reply["rounds"][1]["speakers"], json!(["astra", "fable"]));
    assert_eq!(reply["rounds"][2]["speakers"], json!(["argon"]));
    assert_eq!(
        case.calls()
            .iter()
            .map(|c| c["role"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>(),
        vec!["fable", "fable", "argon"]
    );
    assert_eq!(reply["phases"][0]["agreement"], true);
    assert_eq!(reply["phases"].as_array().unwrap().len(), 2);
    valid_council(&case);
    let stored = case.stored();
    for round in stored["rounds"].as_array().unwrap() {
        for p in round["positions"].as_array().unwrap() {
            let bytes = fs::read(p["path"].as_str().unwrap()).unwrap();
            assert_eq!(
                p["sha256"],
                format!("{:x}", <sha2::Sha256 as sha2::Digest>::digest(&bytes))
            );
            assert!(p["path"].as_str().unwrap().contains(&format!(
                "{}-r{}-{}",
                round["phase"].as_str().unwrap(),
                round["n"],
                p["member"].as_str().unwrap()
            )));
        }
    }
}
#[test]
fn phase_a_stops_on_agreement_or_the_configured_cap() {
    if crate::isolated_home(concat!(module_path!(), "::", "phase_a_stops_on_agreement_or_the_configured_cap")) { return; }
    for (scenario, cap, want, agreement) in [
        ("no-claims", 3, 1, true),
        ("disagree", 3, 3, false),
        ("disagree", 1, 1, false),
        ("disagree,resolve-a", 5, 2, true),
    ] {
        let case = Case::new();
        let mut setup = case.setup(scenario, "ok");
        setup.rounds = cap;
        let result = case.run(&setup, &Astra::ok()).unwrap();
        assert_eq!(
            case.calls().iter().filter(|c| c["role"] == "fable").count(),
            want
        );
        assert_eq!(result["phases"][0]["agreement"], agreement);
        if !agreement {
            assert!(!result["phases"][0]["open"].as_array().unwrap().is_empty());
        }
    }
    let case = Case::new();
    let result = case
        .run(
            &case.setup("disagree,approve-with-rebuttal", "ok"),
            &Astra::ok(),
        )
        .unwrap();
    assert_eq!(
        result["phases"][0]["agreement"], false,
        "approval alone must not close rebuttals"
    );
}
#[test]
fn phase_c_requires_objections_and_orders_replies_without_recalling_argon() {
    if crate::isolated_home(concat!(module_path!(), "::", "phase_c_requires_objections_and_orders_replies_without_recalling_argon")) { return; }
    let case = Case::new();
    let astra = |r: &CrossRequest| {
        let mut reply = Astra::ok().answer(r);
        if r.prompt.contains("COUNCIL PHASE C") {
            assert_eq!(
                case.calls().iter().filter(|c| c["role"] == "argon").count(),
                1
            );
            assert_eq!(
                case.calls()
                    .iter()
                    .filter(|c| c["role"] == "fable" && c["phase"] == "C")
                    .count(),
                0
            );
            let ids = Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
            reply.output.as_mut().unwrap()["resolutions"]=json!(ids.captures_iter(&r.prompt).map(|c|json!({"claim":c[1].to_string(),"decision":"rejected","reason":"src/mod.py:12 already covers this","change":""})).collect::<Vec<_>>());
        }
        reply
    };
    let result = council::run(
        &case.setup("ok,settle", "disagree"),
        &case.request(),
        &astra,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result["phases"][2]["agreement"], true);
    assert_eq!(result["rounds"][3]["speakers"], json!(["astra", "fable"]));
    assert_eq!(
        case.calls().iter().filter(|c| c["role"] == "argon").count(),
        1
    );
    for claim in claims(&case) {
        assert_eq!(claim["stances"]["argon"], "disagree");
        assert!(claim["history"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["phase"] == "C" && h["decision"] == "rejected"));
        assert_ne!(claim["status"], "consensus", "review remains for the core");
    }
}
#[test]
fn unresolved_review_objections_use_the_phase_c_cap() {
    if crate::isolated_home(concat!(module_path!(), "::", "unresolved_review_objections_use_the_phase_c_cap")) { return; }
    let case = Case::new();
    let astra = |r: &CrossRequest| {
        if r.prompt.contains("COUNCIL PHASE C") {
            let n = Regex::new(r"COUNCIL ROUND (\d+)")
                .unwrap()
                .captures(&r.prompt)
                .unwrap()[1]
                .parse::<usize>()
                .unwrap();
            assert_eq!(
                case.calls()
                    .iter()
                    .filter(|c| c["role"] == "fable" && c["phase"] == "C")
                    .count(),
                n - 1
            );
            assert_eq!(
                case.calls().iter().filter(|c| c["role"] == "argon").count(),
                1
            );
        }
        Astra::ok().answer(r)
    };
    let result = council::run(
        &case.setup("ok", "disagree"),
        &case.request(),
        &astra,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result["phases"][2]["agreement"], false);
    assert_eq!(
        case.calls()
            .iter()
            .filter(|c| c["role"] == "fable" && c["phase"] == "C")
            .count(),
        3
    );
    assert_eq!(
        case.calls().iter().filter(|c| c["role"] == "argon").count(),
        1
    );
}
#[test]
fn argon_failure_ends_after_phase_a() {
    if crate::isolated_home(concat!(module_path!(), "::", "argon_failure_ends_after_phase_a")) { return; }
    for scenario in ["garbage", "wrong-shape", "quota", "crash"] {
        let case = Case::new();
        let result = case.run(&case.setup("ok", scenario), &Astra::ok()).unwrap();
        assert_eq!(result["degraded"], true, "{scenario}");
        assert!(result["note"]
            .as_str()
            .unwrap()
            .contains("Argon did not review"));
        assert_eq!(result["phases"].as_array().unwrap().len(), 2);
        assert_eq!(
            case.calls().iter().filter(|c| c["role"] == "argon").count(),
            if ["garbage", "wrong-shape"].contains(&scenario) {
                2
            } else {
                1
            },
            "{scenario}: {result}"
        );
        assert!(case.stored()["rounds"][2]["positions"]
            .as_array()
            .unwrap()
            .is_empty());
    }
}
#[test]
fn fable_failure_mid_phase_preserves_astra_and_the_reason() {
    if crate::isolated_home(concat!(module_path!(), "::", "fable_failure_mid_phase_preserves_astra_and_the_reason")) { return; }
    for scenario in ["disagree,fail-third", "disagree,r2-garbage"] {
        let case = Case::new();
        let result = case.run(&case.setup(scenario, "ok"), &Astra::ok()).unwrap();
        assert_eq!(case.member_status("fable"), "malformed");
        assert!(result["phases"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("fable"));
        assert!(case.plan.exists());
        assert!(!case.stored()["rounds"][0]["positions"]
            .as_array()
            .unwrap()
            .is_empty());
        assert_eq!(
            case.calls().iter().filter(|c| c["role"] == "argon").count(),
            1
        );
        valid_council(&case);
    }
}
#[test]
fn missing_members_and_missing_plan_degrade_without_losing_the_plan() {
    if crate::isolated_home(concat!(module_path!(), "::", "missing_members_and_missing_plan_degrade_without_losing_the_plan")) { return; }
    for (fable, argon, outcome) in [
        (false, false, "ordinary"),
        (false, true, "degraded"),
        (true, false, "degraded"),
    ] {
        let case = Case::new();
        let setup = Setup::new(
            if fable { case.member("ok") } else { absent() },
            if argon { case.member("ok") } else { absent() },
        );
        let result = case.run(&setup, &Astra::ok()).unwrap();
        assert_eq!(result["outcome"], outcome);
        assert!(case.plan.exists());
        assert!(claims(&case).iter().any(|c| c["author"] == "astra"));
        valid_council(&case);
    }
    let case = Case::new();
    fs::remove_file(&case.plan).unwrap();
    assert_eq!(
        case.run(&case.setup("ok", "ok"), &Astra::ok())
            .unwrap_err()
            .kind,
        "astra_missing"
    );
    assert!(case.calls().is_empty());
}
#[test]
fn readonly_flags_and_neutral_latest_replies_are_preserved() {
    if crate::isolated_home(concat!(module_path!(), "::", "readonly_flags_and_neutral_latest_replies_are_preserved")) { return; }
    let case = Case::new();
    let astra = Astra::ok();
    case.run(&case.evidence_setup("ok", "ok"), &astra).unwrap();
    for (role, round) in [("fable", 1), ("fable", 2), ("argon", 1)] {
        let calls = case.calls_of(role, round);
        let call = &calls[0];
        let argv = call["argv"].as_array().unwrap();
        assert_eq!(
            flag_value(argv, "--model"),
            if role == "fable" {
                "claude-fable-5-2"
            } else {
                "gemini-4-argon-high"
            }
        );
        if role == "fable" {
            assert_eq!(flag_value(argv, "--tools"), "Read,Glob,Grep");
            assert_eq!(flag_value(argv, "--allowedTools"), "Read,Glob,Grep");
            assert!(argv.iter().any(|a| a == "--restricted"));
        } else {
            assert!(argv.iter().any(|a| a == "--sandbox"));
            assert_eq!(flag_value(argv, "--mode"), "plan");
        }
        let first = PathBuf::from(flag_value(argv, "--add-dir"));
        if role == "fable" {
            assert_eq!(first, case.temp.path());
        } else {
            assert_evidence_copy_removed(call);
            assert!(evidence_paths(call, "files").contains(&first.join("store/astra/plan.json")));
        }
        let prompt = call["prompt"].as_str().unwrap();
        assert!(prompt.contains("[Position"));
        assert!(!prompt.contains("astra evidence"), "{prompt}");
        assert!(!prompt.contains("fable evidence"), "{prompt}");
        assert!(!prompt.contains("claude and fable fix"), "{prompt}");
        assert!(prompt.contains("[Position"));
    }
    assert!(case.calls_of("fable", 1)[0]["prompt"]
        .as_str()
        .unwrap()
        .contains("evidence one"));
    assert!(case.calls_of("argon", 1)[0]["prompt"]
        .as_str()
        .unwrap()
        .contains("SECRET-RAW"));
    let stored = case.stored();
    let members = stored["members"].as_array().unwrap();
    let seat = |name: &str| members.iter().find(|m| m["name"] == name).unwrap()["usd"].as_f64().unwrap();
    let expected = 2.0 * (1000.0 * 8.0 + 2000.0 * 0.20 + 4000.0 * 10.0 + 500.0 * 40.0) / 1e6;
    assert!((seat("fable") - expected).abs() < 1e-9, "{}", seat("fable"));
    let usd = stored["cost"]["usd"].as_f64().unwrap();
    let sum: f64 = members.iter().filter_map(|m| m["usd"].as_f64()).sum();
    assert!((usd - sum).abs() < 1e-9, "{usd} vs {sum}");
}

/// A wish store under a temp data home, with evidence the brief names under that home.
struct EvidenceCase {
    case: Case,
    project: PathBuf,
    home: PathBuf,
    store: PathBuf,
    refs: PathBuf,
    pstack: PathBuf,
    brief: String,
}
impl EvidenceCase {
    fn new() -> Self {
        let case = Case::new();
        let home = case.temp.path().join("data-home");
        let store = home.join("orchestrate").join("proj");
        let (refs, pstack) = (home.join("refs"), home.join("refs").join("pstack"));
        let project = case.temp.path().join("project");
        for dir in [
            &store.join("astra"),
            &store.join("reports"),
            &pstack,
            &project,
            &home.join("storage"),
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(home.join("storage/policy.json"), r#"{"reserve_bytes":0}"#).unwrap();
        fs::write(refs.join("brief.md"), "the binding brief").unwrap();
        fs::copy(&case.plan, store.join("astra/plan.json")).unwrap();
        let spell = |p: &Path| p.display().to_string().replace('\\', "/");
        let brief = format!(
            "GOAL confirm each problem; the brief is {}; the foundation is Pstack at {} (read it first).\nWISH make it faster",
            spell(&refs.join("brief.md")),
            spell(&pstack)
        );
        Self {
            case,
            project,
            home,
            store,
            refs,
            pstack,
            brief,
        }
    }
    fn run(&self, setup: &Setup) -> Value {
        let astra = Astra::ok();
        let cross = |r: &CrossRequest| astra.answer(r);
        let request = council::Request {
            brief: self.brief.clone(),
            cwd: self.project.clone(),
            plan_path: self.store.join("astra/plan.json"),
            schema_path: self.case.schema.clone(),
        };
        council::run(setup, &request, &cross, &AtomicBool::new(false)).unwrap()
    }
}
fn added_dirs(call: &Value) -> Vec<PathBuf> {
    let argv: Vec<String> = serde_json::from_value(call["argv"].clone()).unwrap();
    argv.windows(2)
        .filter(|w| w[0] == "--add-dir")
        .map(|w| PathBuf::from(&w[1]))
        .collect()
}

fn evidence_paths(call: &Value, kind: &str) -> Vec<PathBuf> {
    serde_json::from_value(call["evidence_listing"][kind].clone())
        .expect("test wrapper must record a per-call evidence listing")
}

fn assert_evidence_copy_removed(call: &Value) {
    assert_eq!(call["role"], "argon");
    let at_call = evidence_paths(call, "dirs");
    let cwd = PathBuf::from(call["cwd"].as_str().unwrap());
    let copied = cwd.ancestors().find(|path| path.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with(".argon-evidence-")));
    assert!(copied.is_some(), "Argon must receive a sibling-free evidence view");
    for root in std::iter::once(cwd.clone()).chain(added_dirs(call)) {
        assert!(at_call.contains(&root), "wrapper must observe the evidence root during the turn: {}", root.display());
        assert!(!root.try_exists().unwrap(), "evidence copy must be removed after the turn: {}", root.display());
    }
}

#[test]
fn members_may_read_the_project_home_store_and_the_dirs_the_brief_names() {
    if crate::isolated_home(concat!(module_path!(), "::", "members_may_read_the_project_home_store_and_the_dirs_the_brief_names")) { return; }
    let e = EvidenceCase::new();
    e.run(&e.case.evidence_setup("ok", "ok"));
    let expected = vec![
        e.project.clone(),
        e.home.clone(),
        e.store.clone(),
        e.refs.clone(),
        e.pstack.clone(),
    ];
    let calls = e.case.calls();
    assert!(calls.iter().any(|c| c["role"] == "argon"));
    assert!(calls.iter().filter(|c| c["role"] == "fable").count() >= 2);
    for call in &calls {
        if call["role"] == "fable" {
            assert_eq!(added_dirs(call), expected);
            assert_eq!(PathBuf::from(call["cwd"].as_str().unwrap()), e.project);
        } else {
            assert_evidence_copy_removed(call);
            let roots = added_dirs(call);
            let files = evidence_paths(call, "files");
            let dirs = evidence_paths(call, "dirs");
            assert!(
                roots.iter().any(|r| files.contains(&r.join("brief.md"))),
                "authorised brief missing"
            );
            assert!(
                roots
                    .iter()
                    .any(|r| files.contains(&r.join("astra/plan.json"))),
                "authorised plan missing"
            );
            for r in roots {
                assert!(
                    !dirs.contains(&r.join("astra/council/fable"))
                        && !files.contains(&r.join("astra/council/fable")),
                    "sibling copied: {}",
                    r.display()
                );
            }
        }
        let argv = call["argv"].as_array().unwrap();
        if call["role"] == "argon" {
            assert!(argv.iter().any(|a| a == "--sandbox"));
            assert_eq!(flag_value(argv, "--mode"), "plan");
        } else {
            assert_eq!(flag_value(argv, "--tools"), "Read,Glob,Grep");
            assert!(argv.iter().any(|a| a == "--restricted"));
        }
    }
}

#[test]
fn an_empty_argon_review_is_repaired_with_its_reason_and_recorded() {
    if crate::isolated_home(concat!(module_path!(), "::", "an_empty_argon_review_is_repaired_with_its_reason_and_recorded")) { return; }
    let e = EvidenceCase::new();
    let reply = e.run(&e.case.evidence_setup("ok", "empty-response"));
    let argon: Vec<Value> = e
        .case
        .calls()
        .into_iter()
        .filter(|c| c["role"] == "argon")
        .collect();
    assert_eq!(argon.len(), 2, "one review and one repair");
    let repair = argon[1]["prompt"].as_str().unwrap();
    assert!(
        repair.contains("REPAIR: The previous review failed validation: argon: empty response\n"),
        "{repair}"
    );
    assert!(
        repair.contains("Your previous reply was empty."),
        "{repair}"
    );
    for call in &argon {
        assert_evidence_copy_removed(call);
        let files = evidence_paths(call, "files");
        assert!(
            added_dirs(call)
                .iter()
                .any(|r| files.contains(&r.join("brief.md"))),
            "authorised evidence must be present in both the review and repair"
        );
    }
    assert!(!repair.contains("same review reshaped"), "{repair}");
    let stored: Value =
        serde_json::from_str(&fs::read_to_string(e.store.join("astra/council.json")).unwrap())
            .unwrap();
    let turn = &stored["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["phase"] == "B")
        .unwrap()["turns"][0];
    assert_eq!(turn["status"], "malformed");
    assert_eq!(
        turn["detail"],
        "initial: argon: empty response; repair: argon: empty response"
    );
    assert_eq!(reply["degraded"], true);
}
#[test]
fn streaming_usage_never_cuts_later_turns_or_retries() {
    if crate::isolated_home(concat!(module_path!(), "::", "streaming_usage_never_cuts_later_turns_or_retries")) { return; }
    for scenario in ["unpriced", "no-usage", "r1-near-cap", "result-only"] {
        let case = Case::new();
        let mut setup = case.setup(scenario, "ok");
        setup.fable_cap_usd = 0.01;
        let result = case.run(&setup, &Astra::ok()).unwrap();
        assert_eq!(case.member_status("fable"), "ok", "{scenario}: {result}");
        assert_eq!(
            case.calls().iter().filter(|c| c["role"] == "fable").count(),
            2
        );
        assert!(case.stored()["cost"]["cut"].as_array().unwrap().is_empty());
        let expected = match scenario {
            "no-usage" => None,
            "r1-near-cap" => Some(129_500u64),
            "result-only" => Some(150_000),
            _ => Some(15_000),
        };
        let stored = case.stored();
        assert_eq!(
            stored["members"][1]["tokens"], json!(expected),
            "{scenario}: recorded tokens must count distinct calls and stay null for missing usage"
        );
        fs::remove_file(case.plan.with_file_name("council.json")).unwrap();
        let before = case.calls().len();
        case.run(&setup, &Astra::ok()).unwrap();
        assert!(case.calls()[before..].iter().any(|c| c["role"] == "fable"));
        if let Some(expected) = expected {
            let ledger: Value = serde_json::from_slice(
                &fs::read(case.plan.with_file_name("council-spend.json")).unwrap(),
            )
            .unwrap();
            assert_eq!(
                ledger["tokens"],
                expected * 2,
                "{scenario}: retry charges must persist once"
            );
        }
    }
    for scenario in ["r1-over-cap", "r2-over-cap"] {
        let case = Case::new();
        let mut setup = case.setup(scenario, "ok");
        setup.round1_timeout = Duration::from_millis(500);
        setup.round2_timeout = Duration::from_millis(500);
        case.run(&setup, &Astra::ok()).unwrap();
        assert_eq!(case.member_status("fable"), "timeout");
        assert!(case.stored()["cost"]["cut"].as_array().unwrap().is_empty());
    }
}
#[test]
fn astra_legacy_cap_is_ignored_and_failures_do_not_erase_the_plan() {
    if crate::isolated_home(concat!(module_path!(), "::", "astra_legacy_cap_is_ignored_and_failures_do_not_erase_the_plan")) { return; }
    for status in [Status::Ok, Status::Quota] {
        let case = Case::new();
        let mut setup = case.setup("ok", "disagree");
        setup.astra_token_cap = 100;
        let result = case.run(&setup, &Astra::with(status)).unwrap();
        assert_eq!(result["degraded"], status != Status::Ok, "legacy Astra cap must not degrade a successful turn");
        assert!(case.plan.exists());
        assert!(claims(&case).iter().any(|c| c["author"] == "astra"));
    }
}
#[test]
fn digest_is_bounded_and_rulings_paginate_without_losing_provenance() {
    if crate::isolated_home(concat!(module_path!(), "::", "digest_is_bounded_and_rulings_paginate_without_losing_provenance")) { return; }
    let case = Case::new();
    let result = case
        .run(
            &case.setup("huge,disagree", "huge,disagree,add-claims"),
            &Astra::ok(),
        )
        .unwrap();
    assert!(
        result.to_string().chars().count() <= DIGEST_MAX_CHARS + 512,
        "{}",
        result.to_string().chars().count()
    );
    assert!(result["counts"]["dropped_at_intake"].as_u64().unwrap() >= 8);
    assert!(!result.to_string().contains(&"x".repeat(250)));
    assert!(
        fs::read_to_string(case.plan.with_file_name("council").join("A-r1-fable.json"))
            .unwrap()
            .contains(&"x".repeat(4000))
    );
    let mut batch = result["open"].as_array().unwrap().clone();
    let mut total = 0;
    while !batch.is_empty() {
        total += batch.len();
        let rulings = batch
            .iter()
            .map(|c| {
                (
                    c["id"].as_str().unwrap().into(),
                    "upheld".into(),
                    "checked".into(),
                )
            })
            .collect::<Vec<_>>();
        let reply = council::rule(&case.plan, &rulings).unwrap();
        batch = reply["next"].as_array().unwrap().clone();
    }
    assert_eq!(
        total,
        claims(&case)
            .iter()
            .filter(|c| c["status"] != "consensus")
            .count()
    );
    valid_council(&case);
    assert!(council::rule(
        &case.plan,
        &[("C99".into(), "upheld".into(), "reason".into())]
    )
    .is_err());
}
#[test]
fn completed_council_is_reused_without_another_review_or_spend() {
    if crate::isolated_home(concat!(module_path!(), "::", "completed_council_is_reused_without_another_review_or_spend")) { return; }
    let case = Case::new();
    let setup = case.setup("ok", "ok");
    let astra = Astra::ok();
    case.run(&setup, &astra).unwrap();
    let count = case.calls().len();
    assert_eq!(case.run(&setup, &astra).unwrap()["reused"], true);
    assert_eq!(case.calls().len(), count);
}


fn bridge_config(home: &Path) -> Config {
    let mut codex = common::fake("fake_codex");
    let source = fs::read_to_string(&codex[2]).unwrap();
    let fake = home.join("council_fake_codex.py");
    fs::write(
        &fake,
        source.replace(
            "if params.get('outputSchema') and 'CROSS-EXAMINATION' in text:",
            "if 'CROSS-EXAMINATION' in text:",
        ),
    )
    .unwrap();
    codex[2] = fake.to_string_lossy().into_owned();
    Config {
        data_home: Some(home.into()),
        codex: Ok(codex),
        wsl: None,
        on_windows: false,
    }
}

fn bridge_args(store: &Path, repo: &Path) -> Value {
    json!({
        "project": "demo",
        "cwd": repo,
        "plan_path": store.join("astra/plan.json"),
        "schema_path": common::repo_root().join("engine/research/audit.schema.json"),
        "brief": BRIEF,
    })
}

fn bridge_fixture(temp: &tempfile::TempDir) -> (PathBuf, PathBuf) {
    let store = orch::store_for(temp.path(), "demo").unwrap();
    let repo = temp.path().join("repo");
    fs::create_dir_all(store.join("astra")).unwrap();
    fs::create_dir_all(&repo).unwrap();
    fs::copy(
        {
            let case = Case::new();
            let plan = fs::read(&case.plan).unwrap();
            let path = temp.path().join("plan-source.json");
            fs::write(&path, plan).unwrap();
            path
        },
        store.join("astra/plan.json"),
    )
    .unwrap();
    (store, repo)
}

#[test]
fn the_tool_does_not_exist_without_the_switch() {
    if crate::isolated_home(concat!(module_path!(), "::", "the_tool_does_not_exist_without_the_switch")) { return; }
    let temp = common::temp();
    let (store, repo) = bridge_fixture(&temp);
    let bridge = Bridge::new(bridge_config(temp.path()));
    assert_eq!(bridge.tool_list(), tools());
    assert!(!tools()
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "council"));
    let reply = call(&bridge, "council", &bridge_args(&store, &repo));
    assert_eq!(
        reply["structuredContent"]["error"]["kind"], "unknown_tool",
        "{reply}"
    );
    assert!(!store.join("astra/council.json").exists());
}

#[test]
fn the_tool_runs_with_the_real_astra_path_without_a_token_cap() {
    if crate::isolated_home(concat!(module_path!(), "::", "the_tool_runs_with_the_real_astra_path_without_a_token_cap")) { return; }
    let temp = common::temp();
    let (store, repo) = bridge_fixture(&temp);
    let case = Case::new();
    let bridge = Bridge::new(bridge_config(temp.path())).with_council(case.setup("ok", "ok"));
    assert!(bridge
        .tool_list()
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["name"] == "council"));
    let reply = call(&bridge, "council", &bridge_args(&store, &repo));
    let digest = &reply["structuredContent"];
    assert_eq!(digest["outcome"], "full", "{reply}");
    assert!(
        digest["rounds"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r.get("positions").is_none()),
        "the core gets a digest only"
    );
    let stored: Value =
        serde_json::from_slice(&fs::read(store.join("astra/council.json")).unwrap()).unwrap();
    assert_eq!(stored["members"][0]["status"], "ok", "{stored}");
    assert_eq!(stored["members"][0]["tokens"], 1240);
    assert!(stored["members"][0]["model"]
        .as_str()
        .unwrap()
        .contains("astra"));

    let temp = common::temp();
    let (store, repo) = bridge_fixture(&temp);
    let mut setup = case.setup("ok", "ok");
    setup.astra_token_cap = 100;
    let bridge = Bridge::new(bridge_config(temp.path())).with_council(setup);
    let notifications = Arc::new(Mutex::new(Vec::new()));
    let captured = Arc::clone(&notifications);
    let progress =
        base::progress::Progress::new(json!("council"), move |v| captured.lock().unwrap().push(v));
    let reply = base::progress::scope(Some(progress), || {
        call(&bridge, "council", &bridge_args(&store, &repo))
    });
    assert_eq!(reply["structuredContent"]["outcome"], "full", "Astra token cap must never interrupt a council turn");
    let stored: Value =
        serde_json::from_slice(&fs::read(store.join("astra/council.json")).unwrap()).unwrap();
    assert_eq!(stored["members"][0]["status"], "ok");
    assert!(stored["cost"]["cut"].as_array().unwrap().is_empty());
    let events = fs::read_to_string(store.join("astra/council-events.jsonl")).unwrap_or_default();
    assert!(!events.contains("budget_cut"));
    assert!(notifications
        .lock()
        .unwrap()
        .iter()
        .all(|v| !v.to_string().contains("budget_cut")));

    let temp = common::temp();
    let (store, repo) = bridge_fixture(&temp);
    let bridge = Bridge::new(bridge_config(temp.path())).with_council(case.setup("ok", "ok"));
    let mut args = bridge_args(&store, &repo);
    args["plan_path"] = json!(temp.path().join("elsewhere.json"));
    let reply = call(&bridge, "council", &args);
    assert_eq!(
        reply["structuredContent"]["error"]["kind"], "invalid_argument",
        "{reply}"
    );
}

fn launch(
    home: &Path,
    record: &Path,
    extra: &[&str],
    words: &[&str],
) -> (Value, std::process::Output) {
    let mut c = Command::new(env!("CARGO_BIN_EXE_axiom"));
    c.env("AXIOM_HOME", home)
        .env("AXIOM_DATA_HOME", home)
        .env_remove(council::ENV)
        .env(
            "AXIOM_CLAUDE_CMD",
            serde_json::to_string(&common::fake("fake_claude")).unwrap(),
        )
        .env("FAKE_CLAUDE_RECORD", record)
        .stdin(Stdio::null());
    c.arg("wish").args(extra).args(words);
    let output = c.output().unwrap();
    let v = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
    (v, output)
}

fn argv_of(v: &Value) -> Vec<String> {
    v["argv"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn the_switch_off_leaves_the_launch_exactly_as_today() {
    if crate::isolated_home(concat!(module_path!(), "::", "the_switch_off_leaves_the_launch_exactly_as_today")) { return; }
    let temp = common::temp();
    let record = temp.path().join("record.json");
    let (off, _) = launch(temp.path(), &record, &[], &["fix", "the", "bug"]);
    let argv = argv_of(&off);
    let plugin = axiom::engine::plugin_dir(temp.path()).unwrap();
    let config = axiom::session::Config {
        claude: Ok(common::fake("fake_claude")),
        home: temp.path().to_path_buf(),
        bin: PathBuf::new(),
        clock: axiom::session::Clock::system(),
    };
    let expected = axiom::session::command(&config, &plugin, None, false).unwrap();
    assert_eq!(argv, expected[common::fake("fake_claude").len()..].to_vec());
    assert!(off["env"]["AXIOM_ADVANCED_RESEARCH"].is_null(), "{off}");
    assert_eq!(
        off["messages"][0]["message"]["content"][0]["text"],
        "/chronos:wish fix the bug"
    );
    assert!(!argv.iter().any(|a| a == "--append-system-prompt"));
    assert!(!argv.iter().any(|a| a.contains("__council")));

    let (on, output) = launch(
        temp.path(),
        &record,
        &["--advanced-research"],
        &["fix", "the", "bug"],
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stderr).contains("no per-member caps"), "advanced research notice must state no per-member caps");
    let on_argv = argv_of(&on);
    assert_eq!(on["env"]["AXIOM_ADVANCED_RESEARCH"], "1");
    assert_eq!(
        on["messages"][0]["message"]["content"][0]["text"],
        "/chronos:wish fix the bug"
    );
    let at = on_argv
        .iter()
        .position(|a| a == "--append-system-prompt")
        .unwrap();
    assert_eq!(on_argv[at + 1], council::SYSTEM_PROMPT);
    let tools_at = on_argv.iter().position(|a| a == "--allowedTools").unwrap();
    assert_eq!(
        on_argv[tools_at + 1],
        format!("{},{}", argv[tools_at + 1], council::TOOL)
    );
    let mut without: Vec<String> = on_argv.clone();
    without.drain(at..at + 2);
    without[tools_at] = argv[tools_at].clone();
    without[tools_at + 1] = argv[tools_at + 1].clone();
    assert_eq!(without, argv, "the switch adds nothing else");
}

#[test]
fn words_in_a_wish_cannot_turn_the_council_on() {
    if crate::isolated_home(concat!(module_path!(), "::", "words_in_a_wish_cannot_turn_the_council_on")) { return; }
    let temp = common::temp();
    let record = temp.path().join("record.json");
    let (off, _) = launch(
        temp.path(),
        &record,
        &[],
        &["--", "--advanced-research", "[advanced-research]"],
    );
    let argv = argv_of(&off);
    assert!(off["env"]["AXIOM_ADVANCED_RESEARCH"].is_null());
    assert!(!argv.iter().any(|a| a == "--append-system-prompt"));
}

#[test]
fn a_resumed_session_keeps_its_switch_and_only_its_switch() {
    if crate::isolated_home(concat!(module_path!(), "::", "a_resumed_session_keeps_its_switch_and_only_its_switch")) { return; }
    let temp = common::temp();
    let record = temp.path().join("record.json");
    let session = "12345678-1234-1234-1234-123456789abc";
    let (_, output) = launch(temp.path(), &record, &["--advanced-research"], &["fix"]);
    assert!(output.status.success());
    assert!(council::switch_remembered(temp.path(), session));

    let config = axiom::session::Config {
        claude: Ok(common::fake("fake_claude")),
        home: temp.path().to_path_buf(),
        bin: PathBuf::new(),
        clock: axiom::session::Clock::system(),
    };
    let project = temp.path().join("project");
    fs::create_dir_all(&project).unwrap();
    std::env::set_var("FAKE_CLAUDE_RECORD", &record);
    let spawned =
        axiom::session::spawn(&config, "wish", "go on", &project, None, Some(session)).unwrap();
    wait_for_record(&record);
    let v: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert_eq!(v["env"]["AXIOM_ADVANCED_RESEARCH"], "1");
    assert!(argv_of(&v).iter().any(|a| a == "--append-system-prompt"));
    drop(spawned);

    assert!(!council::switch_remembered(temp.path(), "other-session"));
}

fn wait_for_record(record: &Path) {
    let start = std::time::Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if let Ok(bytes) = fs::read(record) {
            if serde_json::from_slice::<Value>(&bytes).is_ok_and(|v| {
                !v["messages"].as_array().unwrap().is_empty()
                    && v["argv"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|a| a == "--resume")
            }) {
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("the record was never written");
}

#[test]
fn the_advanced_research_flag_is_refused_on_resume() {
    if crate::isolated_home(concat!(module_path!(), "::", "the_advanced_research_flag_is_refused_on_resume")) { return; }
    let temp = common::temp();
    let o = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .env("AXIOM_HOME", temp.path())
        .env("AXIOM_DATA_HOME", temp.path())
        .args(["wish", "--resume", "abc", "--advanced-research"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&o.stderr).contains("--resume"));
}

#[test]
fn the_bridge_process_serves_the_tool_only_with_the_switch() {
    if crate::isolated_home(concat!(module_path!(), "::", "the_bridge_process_serves_the_tool_only_with_the_switch")) { return; }
    use std::io::Write;
    let run = |switched: bool| -> Value {
        let temp = common::temp();
        let mut c = Command::new(env!("CARGO_BIN_EXE_axiom"));
        c.arg("bridge")
            .env("AXIOM_DATA_HOME", temp.path())
            .env_remove(council::ENV)
            .env("AXIOM_CLAUDE_CMD", "[\"no-such-claude\"]")
            .env("AXIOM_AGY_CMD", "[\"no-such-agy\"]")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if switched {
            c.env(council::ENV, "1");
        }
        let mut child = c.spawn().unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n")
            .unwrap();
        let output = child.wait_with_output().unwrap();
        serde_json::from_slice(output.stdout.split(|b| *b == b'\n').next().unwrap()).unwrap()
    };
    let names = |reply: &Value| -> Vec<String> {
        reply["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };
    let off = run(false);
    assert_eq!(off["result"]["tools"], tools());
    assert!(names(&run(true)).contains(&"council".to_string()));
}

#[test]
fn cli_rejects_removed_cap_flags() {
    if crate::isolated_home(concat!(module_path!(), "::", "cli_rejects_removed_cap_flags")) { return; }
    for flag in ["--fable-cap", "--astra-cap", "--argon-cap"] {
        let temp = common::temp();
        let output = Command::new(env!("CARGO_BIN_EXE_axiom"))
            .args(["wish", "--advanced-research", flag, "20", "fix"])
            .env("AXIOM_HOME", temp.path())
            .env("AXIOM_DATA_HOME", temp.path())
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "removed council cap CLI flag must be rejected: {flag}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("unrecognized option"), "removed council cap CLI flag must be unrecognized: {flag}");
    }
}

#[test]
fn cli_keeps_rounds_and_ignores_old_cap_variables() {
    if crate::isolated_home(concat!(module_path!(), "::", "cli_keeps_rounds_and_ignores_old_cap_variables")) { return; }
    let temp = common::temp();
    let record = temp.path().join("record.json");
    let output = Command::new(env!("CARGO_BIN_EXE_axiom"))
        .args([
            "wish",
            "--advanced-research",
            "--council-rounds",
            "5",
            "fix",
        ])
        .env("AXIOM_HOME", temp.path())
        .env("AXIOM_DATA_HOME", temp.path())
        .env(
            "AXIOM_CLAUDE_CMD",
            serde_json::to_string(&common::fake("fake_claude")).unwrap(),
        )
        .env("FAKE_CLAUDE_RECORD", &record)
        .env("AXIOM_FABLE_CAP_USD", "NaN")
        .env("AXIOM_ASTRA_TOKEN_CAP", "NaN")
        .env("AXIOM_ARGON_TOKEN_CAP", "NaN")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: Value = serde_json::from_slice(&fs::read(record).unwrap()).unwrap();
    assert_eq!(v["env"]["AXIOM_COUNCIL_ROUNDS"], "5");
    assert!(String::from_utf8_lossy(&output.stderr).contains("up to 5 rounds per phase"));
}
#[test]
fn bridge_refuses_invalid_environment_without_serving_or_calling_members() {
    if crate::isolated_home(concat!(module_path!(), "::", "bridge_refuses_invalid_environment_without_serving_or_calling_members")) { return; }
    for (name, value) in [("AXIOM_COUNCIL_ROUNDS", "0")] {
        let temp = common::temp();
        let output = Command::new(env!("CARGO_BIN_EXE_axiom"))
            .arg("bridge")
            .env("AXIOM_DATA_HOME", temp.path())
            .env(council::ENV, "1")
            .env(name, value)
            .env("AXIOM_CLAUDE_CMD", "[\"no-real-claude\"]")
            .env("AXIOM_AGY_CMD", "[\"no-real-agy\"]")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            error.contains(name) && error.contains(&format!("{value:?}")),
            "{error}"
        );
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn legacy_finished_councils_are_not_paid_for_again() {
    if crate::isolated_home(concat!(module_path!(), "::", "legacy_finished_councils_are_not_paid_for_again")) { return; }
    let case = Case::new();
    let setup = case.setup("ok", "ok");
    case.run(&setup, &Astra::ok()).unwrap();
    let mut saved = case.stored();
    saved.as_object_mut().unwrap().remove("phases");
    for r in saved["rounds"].as_array_mut().unwrap() {
        r.as_object_mut().unwrap().remove("phase");
        r.as_object_mut().unwrap().remove("turns");
    }
    for c in saved["claims"].as_array_mut().unwrap() {
        for k in ["phase", "round", "author", "history"] {
            c.as_object_mut().unwrap().remove(k);
        }
    }
    fs::write(
        case.plan.with_file_name("council.json"),
        serde_json::to_vec(&saved).unwrap(),
    )
    .unwrap();
    let before = case.calls().len();
    assert_eq!(case.run(&setup, &Astra::ok()).unwrap()["reused"], true);
    assert_eq!(case.calls().len(), before);
}
#[test]
fn many_rounds_keep_a_bounded_digest_and_each_stances_phase() {
    if crate::isolated_home(concat!(module_path!(), "::", "many_rounds_keep_a_bounded_digest_and_each_stances_phase")) { return; }
    let case = Case::new();
    case.run(&case.setup("ok", "disagree"), &Astra::ok())
        .unwrap();
    let mut stored: council::Council = serde_json::from_value(case.stored()).unwrap();
    let mut round = stored.rounds[1].clone();
    stored.rounds.clear();
    for n in 1..=1000 {
        round.n = n;
        stored.rounds.push(round.clone());
    }
    let result = council::digest(&stored, &case.plan.with_file_name("council.json"), false);
    assert!(result.to_string().chars().count() <= DIGEST_MAX_CHARS);
    assert_eq!(result["rounds"][0]["through"], 1000);
    assert!(result["open"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["stance_phases"]["argon"]["phase"] == "B"));
    for (i, round) in stored.rounds.iter_mut().enumerate() {
        round.turns[0].detail = Some(format!("distinct-{i}"));
    }
    let result = council::digest(&stored, &case.plan.with_file_name("council.json"), false);
    assert!(result.to_string().chars().count() <= DIGEST_MAX_CHARS);
}

#[test]
fn rejected_new_review_claims_stay_open_for_the_core() {
    if crate::isolated_home(concat!(module_path!(), "::", "rejected_new_review_claims_stay_open_for_the_core")) { return; }
    let case = Case::new();
    let astra = |r: &CrossRequest| {
        let mut reply = Astra::ok().answer(r);
        if r.prompt.contains("COUNCIL PHASE C") {
            let ids = Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
            reply.output.as_mut().unwrap()["resolutions"]=json!(ids.captures_iter(&r.prompt).map(|c|json!({"claim":c[1].to_string(),"decision":"rejected","reason":"the premise is contradicted by src/mod.py:12","change":""})).collect::<Vec<_>>());
        }
        reply
    };
    let result = council::run(
        &case.setup("ok,settle", "add-claims"),
        &case.request(),
        &astra,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result["phases"][2]["agreement"], true);
    for claim in claims(&case).iter().filter(|c| c["author"] == "argon") {
        assert_ne!(claim["status"], "consensus");
        assert_eq!(claim["stances"]["astra"], "disagree");
        assert_eq!(claim["stances"]["fable"], "disagree");
        assert_eq!(claim["stances"]["argon"], "author");
    }
}

#[test]
fn missing_approval_or_claim_reviews_do_not_silently_count_as_agreement() {
    if crate::isolated_home(concat!(module_path!(), "::", "missing_approval_or_claim_reviews_do_not_silently_count_as_agreement")) { return; }
    for (fable, argon, member) in [
        ("missing-approval", "ok", "fable"),
        ("ok", "partial-review", "argon"),
    ] {
        let case = Case::new();
        let result = case.run(&case.setup(fable, argon), &Astra::ok()).unwrap();
        assert_eq!(case.member_status(member), "malformed", "{result}");
        assert_eq!(result["degraded"], true);
        if member == "argon" {
            assert!(result["note"]
                .as_str()
                .unwrap()
                .contains("Argon did not review"));
        }
    }
}

#[test]
fn astra_can_revise_a_claim_before_fable_and_the_single_review() {
    if crate::isolated_home(concat!(module_path!(), "::", "astra_can_revise_a_claim_before_fable_and_the_single_review")) { return; }
    let case = Case::new();
    let original = fs::read(&case.plan).unwrap();
    let astra = |r: &CrossRequest| {
        let mut reply = Astra::ok().answer(r);
        reply.output.as_mut().unwrap()["resolutions"] = json!([{"claim":"C01","decision":"accepted","reason":"the rebuttal identified unbounded growth","change":"use a bounded cache with eviction"}]);
        reply
    };
    let result = council::run(
        &case.setup("ok", "ok"),
        &case.request(),
        &astra,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result["phases"][0]["agreement"], true);
    assert!(case.calls_of("fable", 2)[0]["prompt"]
        .as_str()
        .unwrap()
        .contains("use a bounded cache with eviction"));
    assert!(case.calls_of("argon", 1)[0]["prompt"]
        .as_str()
        .unwrap()
        .contains("use a bounded cache with eviction"));
    assert_eq!(fs::read(&case.plan).unwrap(), original);
}

#[test]
fn accepted_review_objections_require_a_matching_change_from_both_members() {
    if crate::isolated_home(concat!(module_path!(), "::", "accepted_review_objections_require_a_matching_change_from_both_members")) { return; }
    let case = Case::new();
    let astra = |r: &CrossRequest| {
        let mut reply = Astra::ok().answer(r);
        if r.prompt.contains("COUNCIL PHASE C") {
            let ids = Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
            reply.output.as_mut().unwrap()["resolutions"]=json!(ids.captures_iter(&r.prompt).map(|c|json!({"claim":c[1].to_string(),"decision":"accepted","reason":"apply the review change","change":"bound the cache at 100 entries"})).collect::<Vec<_>>());
        }
        reply
    };
    let result = council::run(
        &case.setup("ok,settle,accept", "disagree,add-claims"),
        &case.request(),
        &astra,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result["phases"][2]["agreement"], true);
    assert_eq!(
        case.calls().iter().filter(|c| c["role"] == "argon").count(),
        1
    );
    assert!(result["agreed"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c["phase"] == "B"
            && c["changes"]
                .as_array()
                .is_some_and(|changes| changes.len() == 2)));
    assert!(claims(&case)
        .iter()
        .filter(|c| c["author"] == "argon")
        .all(|c| c["stances"]["argon"] == "author"));
}

#[test]
fn argon_envelopes_and_fable_timeouts_keep_their_original_guards() {
    if crate::isolated_home(concat!(module_path!(), "::", "argon_envelopes_and_fable_timeouts_keep_their_original_guards")) { return; }
    for scenario in ["shape-top", "shape-object"] {
        let case = Case::new();
        assert_eq!(
            case.run(&case.setup("ok", scenario), &Astra::ok()).unwrap()["outcome"],
            "full"
        );
    }
    let case = Case::new();
    let mut setup = case.setup("hang", "ok");
    setup.round1_timeout = Duration::from_millis(400);
    case.run(&setup, &Astra::ok()).unwrap();
    assert_eq!(case.member_status("fable"), "timeout");
    assert!(!base::proc::pid_alive(
        case.calls_of("fable", 1)[0]["pid"].as_u64().unwrap() as u32
    ));
}
#[test]
fn authorship_and_checkable_evidence_still_determine_claim_status() {
    if crate::isolated_home(concat!(module_path!(), "::", "authorship_and_checkable_evidence_still_determine_claim_status")) { return; }
    let case = Case::new();
    case.run(&case.setup("disagree", "disagree"), &Astra::ok())
        .unwrap();
    for c in claims(&case) {
        assert_eq!(
            c["stances"]
                .as_object()
                .unwrap()
                .values()
                .filter(|v| **v == "author")
                .count(),
            1
        );
        if c["author"] == "astra" {
            assert_eq!(c["status"], "disputed");
            assert_eq!(c["dissent"].as_array().unwrap().len(), 2);
        } else {
            assert_eq!(c["status"], "majority");
        }
    }
    let case = Case::new();
    case.run(&case.setup("disagree-bare", "disagree-bare"), &Astra::ok())
        .unwrap();
    for c in claims(&case).iter().filter(|c| c["author"] == "astra") {
        assert_eq!(c["stances"]["fable"], "unsupported");
        assert_eq!(c["status"], "disputed");
        assert!(c["dissent"].as_array().unwrap().is_empty());
    }
}
#[test]
fn ruling_guards_still_refuse_consensus_bad_decisions_and_empty_reasons() {
    if crate::isolated_home(concat!(module_path!(), "::", "ruling_guards_still_refuse_consensus_bad_decisions_and_empty_reasons")) { return; }
    let case = Case::new();
    case.run(&case.setup("disagree", "ok"), &Astra::ok())
        .unwrap();
    let all = claims(&case);
    let open = all.iter().find(|c| c["status"] != "consensus").unwrap()["id"]
        .as_str()
        .unwrap();
    let agreed = all.iter().find(|c| c["status"] == "consensus").unwrap()["id"]
        .as_str()
        .unwrap();
    for (id, decision, reason) in [
        (agreed, "upheld", "checked"),
        (open, "maybe", "checked"),
        (open, "upheld", " "),
    ] {
        assert!(council::rule(&case.plan, &[(id.into(), decision.into(), reason.into())]).is_err());
    }
    council::rule(
        &case.plan,
        &[(open.into(), "upheld".into(), "checked".into())],
    )
    .unwrap();
    assert_eq!(
        claims(&case).iter().find(|c| c["id"] == open).unwrap()["ruling"]["decision"],
        "upheld"
    );
}


fn isolated_home(full_name: &str) -> bool {
    let name = full_name.split_once("::").unwrap().1;
    if std::env::var("AXIOM_RED_HOME_CHILD").as_deref() == Ok(name) {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    axiom::council::sandbox_guard::set_opt_out(home.path(), true).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_RED_HOME_CHILD", name)
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&crate::common::fake("fake_claude")).unwrap())
        .env("AXIOM_AGY_CMD", serde_json::to_string(&crate::common::fake("fake_member")).unwrap())
        .env("AXIOM_CODEX_CMD", serde_json::to_string(&crate::common::fake("fake_codex")).unwrap())
        .env("FAKE_CLAUDE_RECORD", home.path().join("fake-session.json"))
        .env("AXIOM_HOME", home.path())
        .env("AXIOM_CASE_HOME", home.path())
        .env("AXIOM_DATA_HOME", home.path())
        .output().unwrap();
    assert!(output.status.success(), "isolated test {name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    true
}
