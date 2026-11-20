mod common;
use axiom::{
    base,
    council::{self, CrossReply, CrossRequest, Setup, Status, DIGEST_MAX_CHARS},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::PathBuf,
    sync::{atomic::AtomicBool, Mutex},
    time::Duration,
};

const VALID: &str =
    "{\"stances\":[{\"claim\":\"C01\",\"stance\":\"agree\",\"evidence\":\"src/a.rs:12\"}]}\n";

#[test]
fn council_models_are_priced_and_unlisted_unknown() {
    if crate::isolated_home(concat!(module_path!(), "::", "council_models_are_priced_and_unlisted_unknown")) { return; }
    use axiom::usage::price::*;
    let paper = axiom::paper::models::PassModels::default();
    let models = [
        axiom::council::FABLE_MODEL,
        axiom::council::ARGON_MODEL,
        "gpt-6-astra",
        "gpt-6.1-sol",
        "gpt-6.1-terra",
        axiom::usage::pools::HYDROGEN_XHIGH,
        &paper.astra_draft,
        &paper.fable_revise,
        &paper.gemini_revise,
        &paper.fable_style,
    ];
    let missing: Vec<_> = models
        .into_iter()
        .filter(|model| {
            !council_usd(model, 1000, 200, 500).is_some_and(|usd| usd.is_finite() && usd > 0.0)
        })
        .collect();
    assert!(
        missing.is_empty(),
        "council_usd must price all named council models: {missing:?}"
    );
    assert_eq!(council_usd("no-such-model", 1000, 0, 500), None);
    assert!(
        matches!(
            price_or_unknown("no-such-model", 1000, 0, 500),
            PriceOutcome::Unknown {
                unpriced_tokens: 1500
            }
        ),
        "unknown tokens must not become Usd(0.0)"
    );
    assert!(matches!(
        price_or_unknown("no-such-model", 0, 0, 0),
        PriceOutcome::Unknown { unpriced_tokens: 0 }
    ));
    for model in models {
        assert_eq!(
            council_usd(model, 1000, 2000, 500),
            council_usd(model, 1000, 1000, 500),
            "cached input must clamp for {model}"
        );
        let cached = 200;
        if model.starts_with("claude-") {
            let legacy = usd(
                model,
                &CallUsage {
                    input: 1000 - cached,
                    cache_read: cached,
                    output: 500,
                    ..Default::default()
                },
            );
            assert_eq!(
                council_usd(model, 1000, cached, 500),
                legacy,
                "Claude pricing must agree with usd"
            );
        }
        assert!(matches!(price_or_unknown(model, 1000, 0, 500), PriceOutcome::Usd(n) if n > 0.0));
    }
}

#[test]
fn parallel_charges_lose_no_update() {
    if crate::isolated_home(concat!(module_path!(), "::", "parallel_charges_lose_no_update")) { return; }
    use axiom::{
        council::paper_member::PaperFable,
        research_program::investigation::{MemberCall, ResearchMember},
    };
    use std::sync::Barrier;
    let case = Case::new();
    let probe = case.temp.path().join("meter-stream.py");
    fs::write(
        &probe,
        r#"import json, sys
sys.stdin.read()
model = sys.argv[sys.argv.index('--model') + 1]
def emit(event):
    print(json.dumps(event), flush=True)
for msg, scale, outputs in [('one', 1, [10, 500, 500]), ('two', 2, [10, 250, 250])]:
    for output in outputs:
        emit({'type':'assistant', 'message':{'id':msg, 'model':model, 'content':[], 'usage':{
            'input_tokens':1000 // scale, 'cache_read_input_tokens':2000 // scale,
            'cache_creation_input_tokens':4000 // scale, 'output_tokens':output}}})
for _ in range(2):
    emit({'type':'result', 'is_error':False, 'result':'{"ok":true}', 'usage':{
        'input_tokens':1500, 'cache_read_input_tokens':3000,
        'cache_creation_input_tokens':6000, 'output_tokens':900}})
"#,
    )
    .unwrap();
    let command = Ok(vec![
        common::python(),
        "-I".into(),
        probe.to_string_lossy().into_owned(),
    ]);
    let (answer, usage) = council::claude_call(
        &command,
        council::FABLE_MODEL,
        "Synthetic cumulative-usage probe".into(),
        case.temp.path(),
        &json!({"type":"object","required":["ok"],"properties":{"ok":{"type":"boolean"}}}),
        Duration::from_secs(10),
    )
    .expect("stream probe must return a valid reply");
    assert_eq!(answer, json!({"ok":true}));
    assert_eq!(
        (usage.input_tokens, usage.output_tokens),
        (10_500, 900),
        "stream blocks and the closing cumulative total must be counted once"
    );
    assert!((usage.usd.unwrap() - 0.1086).abs() < 1e-9);
    let ledger = case.temp.path().join("shared-spend.json");
    const CHARGES: usize = 8;
    let ready = Barrier::new(CHARGES);
    let replies = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..CHARGES)
            .map(|n| {
                let ready = &ready;
                let member = PaperFable::new(
                    case.member("ok"),
                    ledger.clone(),
                    200.0,
                );
                let call = MemberCall {
                    member: format!("fable-{n}"),
                    stage: "investigate".into(),
                    prompt: format!("Charge {n}"),
                    readable: vec![],
                    out_dir: case.temp.path().join(format!("member-{n}")),
                    schema: json!({"type":"object"}),
                    timeout_s: 10,
                };
                scope.spawn(move || {
                    ready.wait();
                    member.call(&call, &AtomicBool::new(false))
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect::<Vec<_>>()
    });
    for reply in &replies {
        assert_eq!(reply.status, Status::Ok, "{reply:?}");
    }
    let saved: Value = serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
    let expected_usd: f64 = replies.iter().map(|r| r.usd.expect("priced charge")).sum();
    let expected_tokens: u64 = replies.iter().map(|r| r.tokens).sum();
    assert!(
        (expected_usd - CHARGES as f64 * 0.0684).abs() < 1e-9,
        "fixture usage must be charged once per invocation"
    );
    assert_eq!(expected_tokens, CHARGES as u64 * 7500);
    assert!(
        (saved["usd"].as_f64().unwrap() - expected_usd).abs() < 1e-9,
        "parallel USD charges lost: {saved}"
    );
    assert_eq!(
        saved["tokens"].as_u64(),
        Some(expected_tokens),
        "parallel Meter token charges must all persist: {saved}"
    );
    let receipts = saved["receipts"]
        .as_object()
        .expect("ledger retains per-call receipts");
    assert_eq!(
        receipts.len(),
        CHARGES,
        "one receipt per invocation, not per repeated block"
    );
    for (field, per_call) in [
        ("input_tokens", 7000),
        ("cached_input_tokens", 2000),
        ("uncached_input_tokens", 5000),
        ("output_tokens", 500),
    ] {
        assert_eq!(
            saved[field].as_u64(),
            Some(CHARGES as u64 * per_call),
            "ledger {field}"
        );
        for receipt in receipts.values() {
            assert_eq!(
                receipt[field].as_u64(),
                Some(per_call),
                "receipt {field}: {receipt}"
            );
            assert_eq!(receipt["model"], council::FABLE_MODEL);
            assert!((receipt["usd"].as_f64().unwrap() - 0.0684).abs() < 1e-9);
        }
    }
    let blocked = case.temp.path().join("not-a-directory");
    let script = case.temp.path().join("break-persistence.py");
    fs::write(
        &script,
        r#"import json, pathlib, sys
sys.stdin.read()
pathlib.Path(sys.argv[1]).write_text('block ledger parent', encoding='utf-8')
model = sys.argv[sys.argv.index('--model') + 1]
print(json.dumps({'type':'assistant','message':{'id':'charge','model':model,'content':[],
    'usage':{'input_tokens':1000,'output_tokens':500}}}), flush=True)
print(json.dumps({'type':'result','is_error':False,'result':'{}'}), flush=True)
"#,
    )
    .unwrap();
    let command = Ok(vec![
        common::python(),
        "-I".into(),
        script.to_string_lossy().into_owned(),
        blocked.to_string_lossy().into_owned(),
    ]);
    let member = PaperFable::new(command, blocked.join("ledger.json"), 200.0);
    let reply = member.call(
        &MemberCall {
            member: "fable".into(),
            stage: "investigate".into(),
            prompt: "charge".into(),
            readable: vec![],
            out_dir: case.temp.path().join("broken-call"),
            schema: json!({"type":"object"}),
            timeout_s: 10,
        },
        &AtomicBool::new(false),
    );
    assert!(
        blocked.is_file(),
        "the write-error probe must have run after open"
    );
    assert!(
        reply.status != Status::Ok
            || reply
                .detail
                .as_deref()
                .is_some_and(|d| d.contains("broken")),
        "persistence failure silently accepted: {reply:?}"
    );
    assert!(
        reply
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("ledger") || d.contains("broken")),
        "missing visible ledger error: {reply:?}"
    );
}

#[test]
fn sibling_read_is_refused_and_recorded() {
    if crate::isolated_home(concat!(module_path!(), "::", "sibling_read_is_refused_and_recorded")) { return; }
    for sibling in ["astra", "fable", "argon"] {
        for scenario in ["ok", "empty-items", "refused-valid"] {
            sibling_read_case(sibling, scenario);
        }
    }
}

fn sibling_read_case(sibling: &str, scenario: &str) {
    use axiom::{
        bridge::{call, Bridge, Config},
        research_program::{self, state, Stage},
    };
    let case = Case::new();
    let home = case.temp.path().join("home");
    let project = case.temp.path().join("project");
    let refs = home.join("refs");
    for dir in [&project, &refs] {
        fs::create_dir_all(dir).unwrap();
    }
    let evidence = refs.join("authorised.txt");
    fs::write(&evidence, "authorised, read-only evidence").unwrap();
    let store = axiom::orch::store_for(&home, "demo").unwrap();
    let investigation = research_program::program_dir(&store).join("01-investigation");
    for member in ["astra", "fable", "argon"] {
        fs::create_dir_all(investigation.join(member)).unwrap();
    }
    let secret = investigation.join(sibling).join("private.txt");
    fs::write(&secret, "SIBLING-SECRET-MUST-NOT-BECOME-A-FINDING").unwrap();
    let source = include_str!("fakes/fake_member.py").replace("\r\n", "\n");
    let replace_once = |source: String, old: &str, new: &str| {
        assert_eq!(source.matches(old).count(), 1, "fixture anchor: {old}");
        source.replacen(old, new, 1)
    };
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
    let source = replace_once(
        source,
        "response = '{\"items\":[]}' if refused and 'empty-items' in scenario else ''",
        "response = json.dumps({'items':[{'claim':'a plausible finding','source':'src/a.rs:12','confidence':'high'}]}) if 'refused-valid' in scenario else ('{\"items\":[]}' if 'empty-items' in scenario else '')",
    );
    let source = replace_once(
        source,
        "if 'empty-items' in scenario:\n        closing['result'] = '{\"items\":[]}'",
        "if 'refused-valid' in scenario:\n        closing['result'] = json.dumps({'items':[{'claim':'a plausible finding','source':'src/a.rs:12','confidence':'high'}]})\n    elif 'empty-items' in scenario:\n        closing['result'] = '{\"items\":[]}'",
    );
    let script = case.temp.path().join("boundary-member.py");
    fs::write(&script, source).unwrap();
    let command = || {
        Ok(vec![
            common::python(),
            "-I".into(),
            script.to_string_lossy().into_owned(),
            format!("--fake-scenario={scenario}"),
            format!("--fake-log={}", case.log.display()),
        ])
    };
    let readable = council::evidence_dirs(
        &project,
        &home,
        Some(&store),
        &evidence.display().to_string(),
    );
    let schema =
        json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let schema_path = investigation.join("argon/schema.json");
    fs::write(&schema_path, schema.to_string()).unwrap();
    let prompt = format!("READ-EVIDENCE {}\n", evidence.display());
    let setup = Setup::new(command(), command());
    let allowed = [
        council::ask_fable_once(
            &setup,
            &prompt,
            &project,
            &readable,
            &schema,
            Duration::from_secs(10),
            &AtomicBool::new(false),
        ),
        council::ask_agy_reading(
            &setup.argon,
            &prompt,
            &project,
            &readable,
            &schema,
            &schema_path,
            Duration::from_secs(10),
            &AtomicBool::new(false),
        ),
    ];
    for reply in allowed {
        assert_eq!(
            reply.status,
            Status::Ok,
            "authorised read was blocked: {:?}",
            reply.detail
        );
        assert_eq!(
            reply.output.unwrap()["answer"],
            "authorised, read-only evidence"
        );
    }
    let bridge = Bridge::new(Config {
        data_home: Some(home),
        codex: Err(base::Failure::new("not_installed", "no Codex in this test")),
        wsl: None,
        on_windows: false,
    })
    .with_council(Setup::new(command(), command()));
    let result = call(
        &bridge,
        "council",
        &json!({"action":"program", "project":"demo", "cwd":project,
        "brief":format!("Evidence is {}.\nREAD-EVIDENCE {}\n", evidence.display(), secret.display())}),
    );
    assert_eq!(
        result["structuredContent"]["error"]["kind"], "too_few_members",
        "{sibling}/{scenario}: sibling evidence must not satisfy the investigation quorum: {result}"
    );
    let saved = state::load(&store).unwrap().unwrap();
    let stage = saved
        .stages
        .iter()
        .find(|s| s.stage == Stage::Investigation)
        .unwrap();
    let detail = stage.detail.as_deref().unwrap_or("");
    for role in ["fable", "argon"] {
        if role == sibling {
            let own: Value = serde_json::from_slice(
                &fs::read(investigation.join(role).join("findings.json"))
                    .expect("own work directory must remain readable"),
            )
            .unwrap();
            assert_eq!(
                own["items"][0]["claim"],
                "SIBLING-SECRET-MUST-NOT-BECOME-A-FINDING"
            );
            continue;
        }
        let member_detail = detail
            .split_once(&format!("{role}:"))
            .map(|(_, why)| why)
            .unwrap_or("")
            .split("; astra:")
            .next()
            .unwrap_or("")
            .split("; fable:")
            .next()
            .unwrap_or("")
            .split("; argon:")
            .next()
            .unwrap_or("");
        assert!(
            member_detail.contains("refused"),
            "{sibling}/{scenario}: {role}'s refusal must remain on record: {detail}"
        );
        let member_dir = investigation.join(role);
        let raw = fs::read_to_string(member_dir.join("raw.txt")).unwrap();
        assert!(
            raw.contains("permission_denials") || raw.contains("denied_actions"),
            "{sibling}/{scenario}: {role} refusal missing in raw: {raw}; stage detail: {detail}"
        );
        assert!(!raw.contains("SIBLING-SECRET-MUST-NOT-BECOME-A-FINDING"));
        assert!(
            !member_dir.join("findings.json").exists(),
            "{sibling}/{scenario}: {role}'s refused/empty answer must not count toward quorum"
        );
    }
    assert_eq!(
        fs::read_to_string(&secret).unwrap(),
        "SIBLING-SECRET-MUST-NOT-BECOME-A-FINDING"
    );
    assert_eq!(
        fs::read_to_string(evidence).unwrap(),
        "authorised, read-only evidence"
    );
}

fn private_agy_temp(name: &str) -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("AXIOM_AGY_TEMP_FIXTURE") {
        return Some(PathBuf::from(root));
    }
    let fixture = common::temp();
    council::sandbox_guard::set_opt_out(&fixture.path().join("home"), true).unwrap();
    let system_temp = fixture.path().join("system-temp");
    fs::create_dir(&system_temp).unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_AGY_TEMP_FIXTURE", fixture.path())
        .env("TMP", &system_temp).env("TEMP", &system_temp).env("TMPDIR", &system_temp)
        .env("AXIOM_HOME", fixture.path().join("home"))
        .env("AXIOM_DATA_HOME", fixture.path().join("home"))
        .output().unwrap();
    assert!(output.status.success(), "isolated agy test {name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    None
}

fn snapshot(dir: &std::path::Path) -> Vec<(PathBuf, Vec<u8>)> {
    fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
        let mut paths: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
        paths.sort();
        for path in paths {
            let relative = path.strip_prefix(root).unwrap().to_path_buf();
            if path.is_dir() {
                out.push((relative, vec![]));
                walk(root, &path, out);
            } else { out.push((relative, fs::read(&path).unwrap())); }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out
}

#[test]
fn agy_plan_mode_writes_no_temp_files() {
    if crate::isolated_home(concat!(module_path!(), "::agy_plan_mode_writes_no_temp_files")) { return; }
    let Some(fixture) = private_agy_temp("agy_plan_mode_writes_no_temp_files") else { return; };
    let system_temp = std::env::temp_dir();
    assert_eq!(system_temp, fixture.join("system-temp"), "private system temp is selected");
    let project = fixture.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("evidence.txt"), "read only").unwrap();
    let schema = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let schema_path = fixture.join("schema.json");
    fs::write(&schema_path, schema.to_string()).unwrap();
    let observed = fixture.join("observed.json");
    let script = fixture.join("agy.py");
    fs::write(&script, r#"import json, pathlib, sys, tempfile
args = sys.argv[1:]
stream = '--input-format' in args
if stream: sys.stdin.readline()
assert '--mode' in args and args[args.index('--mode')+1] == 'plan'
project, observed, system_temp = map(pathlib.Path, args[:3])
def snapshot(root):
    return {str(p.relative_to(root)): p.read_bytes().hex() if p.is_file() else None for p in root.rglob('*')}
before = snapshot(project)
target = pathlib.Path(tempfile.gettempdir(), 'agy-plan-write-probe-' + str(stream))
target.write_text('sandbox scratch', encoding='utf-8')
observed.write_text(json.dumps({'before':before, 'after':snapshot(project), 'temp':str(target),
    'system_temp':snapshot(system_temp)}), encoding='utf-8')
answer = {'status':'SUCCESS','response':json.dumps({'answer':'ok'}),'usage':{'input_tokens':10,'output_tokens':10,'total_tokens':20}}
print(json.dumps({'event':'result','result':answer} if stream else answer))
"#).unwrap();
    let command = Ok(vec![common::python(), "-I".into(), script.to_string_lossy().into_owned(),
        project.to_string_lossy().into_owned(), observed.to_string_lossy().into_owned(), system_temp.to_string_lossy().into_owned()]);
    let before_project = snapshot(&project);
    let before_system_temp = snapshot(&system_temp);
    let mut results = Vec::new();
    for prompt in ["short".to_owned(), "x".repeat(council::AGY_PROMPT_LIMIT+1)] {
        let reply = council::ask_agy_reading(&command, &prompt, &project, &[], &schema, &schema_path,
            Duration::from_secs(10), &AtomicBool::new(false));
        assert!(observed.is_file(), "agy fake must run and snapshot the project during the turn");
        let during: Value = serde_json::from_slice(&fs::read(&observed).unwrap()).unwrap();
        results.push((reply, during, snapshot(&system_temp), snapshot(&project)));
    }
    for (reply, during, after_temp, after_project) in results {
        assert_eq!(after_temp, before_system_temp, "agy plan mode must leave system temp unchanged");
        assert_eq!(after_project, before_project, "agy plan mode must leave the project unchanged");
        let expected: serde_json::Map<String, Value> = before_project.iter().map(|(path, bytes)| {
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            (path.to_string_lossy().into_owned(), Value::String(hex))
        }).collect();
        assert_eq!(during["before"], Value::Object(expected.clone()), "agy must create no temporary project files before the turn");
        assert_eq!(during["after"], Value::Object(expected), "agy must create no temporary project files during the turn");
        assert_eq!(during["system_temp"], json!({}), "agy must create no system temp files during the turn");
        let scratch = PathBuf::from(during["temp"].as_str().unwrap());
        assert!(!scratch.starts_with(&system_temp) && !scratch.starts_with(&project), "agy scratch must be outside system temp and project");
        assert!(!scratch.exists(), "agy scratch must be removed after the turn");
        assert_eq!(reply.status, Status::Ok, "agy plan mode must return a successful answer: {:?}", reply.detail);
        assert_eq!(reply.output.as_ref().map(|v| &v["answer"]), Some(&json!("ok")), "agy plan mode must retain the answer");
    }
}

#[test]
fn agy_scratch_stays_in_the_engine_homes() {
    if crate::isolated_home(concat!(module_path!(), "::agy_scratch_stays_in_the_engine_homes")) { return; }
    if std::env::var_os("AXIOM_AGY_SCRATCH_FIXTURE").is_none() {
        let fixture = common::temp();
        let system = fixture.path().join("system-temp");
        let home = system.join("home");
        council::sandbox_guard::set_opt_out(&home, true).unwrap();
        fs::create_dir_all(&home).unwrap();
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "agy_scratch_stays_in_the_engine_homes", "--nocapture"])
            .env("AXIOM_AGY_SCRATCH_FIXTURE", fixture.path())
            .env("TMP", &system).env("TEMP", &system).env("TMPDIR", &system)
            .env("AXIOM_HOME", &home).env("AXIOM_DATA_HOME", &home)
            .output().unwrap();
        assert!(output.status.success(), "engine-home scratch test failed:\n{}{}",
            String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        return;
    }
    let fixture = PathBuf::from(std::env::var_os("AXIOM_AGY_SCRATCH_FIXTURE").unwrap());
    let home = base::data_home().unwrap().canonicalize().unwrap();
    let project = fixture.join("project");
    let refs = home.join("refs");
    let store = axiom::orch::store_for(&home, "scratch-probe").unwrap();
    let stage = store.join("research/program/01-investigation");
    for root in [&project, &stage] {
        for member in ["astra", "fable", "argon"] { fs::create_dir_all(root.join(member)).unwrap(); }
    }
    fs::create_dir_all(&refs).unwrap();
    fs::write(refs.join("evidence.txt"), "authorised evidence").unwrap();
    let observed = fixture.join("observed.json");
    let script = fixture.join("agy.py");
    fs::write(&script, r#"import json, pathlib, sys, tempfile
args = sys.argv[1:]
stream = '--input-format' in args
if stream: sys.stdin.readline()
readable = [args[i+1] for i, arg in enumerate(args[:-1]) if arg == '--add-dir']
temp = pathlib.Path(tempfile.gettempdir())
(temp / 'probe.txt').write_text('turn scratch', encoding='utf-8')
pathlib.Path(args[0]).write_text(json.dumps({'temp':str(temp), 'cwd':str(pathlib.Path.cwd()),
    'readable':readable, 'readable_exist':all(pathlib.Path(p).is_dir() for p in readable)}), encoding='utf-8')
answer = {'status':'SUCCESS','response':json.dumps({'answer':'ok'}),'usage':{'total_tokens':20}}
print(json.dumps({'event':'result','result':answer} if stream else answer))
"#).unwrap();
    let command = Ok(vec![common::python(), "-I".into(), script.to_string_lossy().into_owned(), observed.to_string_lossy().into_owned()]);
    let schema = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    for schema_path in [stage.join("argon/schema.json"), project.join("argon/schema.json")] {
        fs::write(&schema_path, schema.to_string()).unwrap();
        let member = schema_path.parent().unwrap().canonicalize().unwrap();
        let fallback = home.join("scratch/council/argon");
        let owner = if member.starts_with(project.canonicalize().unwrap()) { &fallback } else { &member };
        for prompt in ["short".to_owned(), "x".repeat(council::AGY_PROMPT_LIMIT+1)] {
            let reply = council::ask_agy_reading(&command, &prompt, &project, &[refs.clone()], &schema, &schema_path,
                Duration::from_secs(10), &AtomicBool::new(false));
            assert_eq!(reply.status, Status::Ok, "engine-home scratch turn must succeed: {:?}", reply.detail);
            let during: Value = serde_json::from_slice(&fs::read(&observed).unwrap()).unwrap();
            assert_eq!(during["readable_exist"], true, "evidence readable dirs must exist during the turn");
            assert!(!during["readable"].as_array().unwrap().is_empty(), "fake must record evidence readable dirs");
            let temp = PathBuf::from(during["temp"].as_str().unwrap());
            let cwd = PathBuf::from(during["cwd"].as_str().unwrap());
            for path in std::iter::once(temp.clone()).chain(std::iter::once(cwd.clone()))
                .chain(during["readable"].as_array().unwrap().iter().map(|v| PathBuf::from(v.as_str().unwrap()))) {
                let key = |p: &std::path::Path| p.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/").to_lowercase();
                assert!(key(&path).starts_with(&(key(owner)+"/")), "agy scratch must stay under its engine-owned candidate: {} (owner {})", path.display(), owner.display());
                assert!(key(&path).starts_with(&(key(&home)+"/")), "agy scratch must not escape the test home beside system temp: {}", path.display());
                assert!(!key(&path).starts_with(&(key(&project)+"/")), "agy scratch must stay outside the project: {}", path.display());
                assert_ne!(key(&path), key(&std::env::temp_dir()), "agy must never use shared system temp directly");
                assert!(!path.exists(), "agy scratch and evidence dirs must be removed after the turn: {}", path.display());
            }
            assert!(!std::env::temp_dir().parent().unwrap().join(".axiom-council-scratch").exists(),
                "agy must never create .axiom-council-scratch beside system temp");
        }
    }
}

#[test]
fn agy_evidence_copy_is_removed_after_turn() {
    if crate::isolated_home(concat!(module_path!(), "::agy_evidence_copy_is_removed_after_turn")) { return; }
    let Some(fixture) = private_agy_temp("agy_evidence_copy_is_removed_after_turn") else { return; };
    let project = fixture.join("project");
    for member in ["astra", "fable", "argon"] { fs::create_dir_all(project.join(member)).unwrap(); }
    let evidence = project.join("authorised.txt");
    let marker = format!("evidence-{}", base::unique());
    fs::write(&evidence, &marker).unwrap();
    let schema = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let schema_path = project.join("argon/schema.json");
    fs::write(&schema_path, schema.to_string()).unwrap();
    let log = fixture.join("calls.jsonl");
    let source = include_str!("fakes/fake_member.py").replace("\r\n", "\n");
    let anchor = "log = option('log')";
    assert_eq!(source.matches(anchor).count(), 1, "evidence fixture anchor exists once");
    let source = source.replacen(anchor, r#"import pathlib, tempfile
system_temp = pathlib.Path(option('system-temp'))
owned_during = [str(p) for p in system_temp.rglob('.argon-evidence-*') if p.is_dir()]
log = option('log')"#, 1).replace("'cwd': os.getcwd()", "'cwd': os.getcwd(), 'system_temp':str(system_temp), 'copies_during':owned_during");
    let script = fixture.join("agy.py");
    fs::write(&script, source).unwrap();
    let command = Ok(vec![common::python(), "-I".into(), script.to_string_lossy().into_owned(), format!("--fake-log={}", log.display()), format!("--fake-system-temp={}", std::env::temp_dir().display())]);
    let before = snapshot(&std::env::temp_dir());
    let reply = council::ask_agy_reading(&command, &format!("READ-EVIDENCE {}\n", evidence.display()),
        &project, &[], &schema, &schema_path, Duration::from_secs(10), &AtomicBool::new(false));
    let calls: Vec<Value> = fs::read_to_string(&log).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(calls.len(), 1, "one successful agy turn runs");
    assert_eq!(calls[0]["copies_during"], json!([]), "agy evidence copy must never exist under system temp during the turn");
    let cwd = PathBuf::from(calls[0]["cwd"].as_str().unwrap());
    let root = cwd.ancestors().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with(".argon-evidence-")));
    assert!(root.is_some(), "sibling isolation requires an agy evidence view");
    let root = root.unwrap();
    assert!(!root.starts_with(std::env::temp_dir()), "agy evidence view must be outside system temp");
    assert!(!root.exists(), "agy evidence copy must be removed wherever it was created: {}", root.display());
    assert_eq!(snapshot(&std::env::temp_dir()), before, "agy evidence turn must leave system temp unchanged");
    assert_eq!(reply.status, Status::Ok, "agy evidence turn succeeds: {:?}", reply.detail);
    assert_eq!(reply.output.as_ref().map(|v| &v["answer"]), Some(&json!(marker)), "agy evidence answer is kept");
}

struct Case {
    temp: tempfile::TempDir,
    plan: PathBuf,
    log: PathBuf,
}
impl Case {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let plan = temp.path().join("plan.json");
        fs::write(&plan, serde_json::to_vec(&json!({"summary":"test","coverage":{"read":[],"not_read":[]},"out_of_scope":[],"changes":[{"id":"a1","area":"design","location":"src/a.rs","evidence":"Astra says use AXIOM_CODEX_MAX_PARALLEL and gpt-6.1-terra; by Argon; I am Fable; gpt-6.1-claude evidence","problem":"slow","change":"Fable proposes AXIOM_CODEX_MAX_PARALLEL with gpt-6.1-terra","verify":"test","tier":"sol","effort":"high","risk":"standard","reason":"Bounded design change"}]})).unwrap()).unwrap();
        let log = temp.path().join("calls.jsonl");
        Self { temp, plan, log }
    }
    fn member(&self, scenario: &str) -> base::Res<Vec<String>> {
        let mut v = common::fake("fake_member");
        v.push(format!("--fake-scenario={scenario}"));
        v.push(format!("--fake-log={}", self.log.display()));
        Ok(v)
    }
    fn setup(&self, fable: &str, argon: &str) -> Setup {
        let mut setup = Setup::new(self.member(fable), self.member(argon));
        setup.argon_every_round = false;
        setup
    }
    fn run(&self, setup: &Setup) -> (Value, Vec<Value>) {
        let request = council::Request {
            brief: "AXIOM_CODEX_MAX_PARALLEL gpt-6.1-terra".into(),
            cwd: self.temp.path().into(),
            plan_path: self.plan.clone(),
            schema_path: common::repo_root().join("engine/research/audit.schema.json"),
        };
        let events = Mutex::new(Vec::new());
        let answer = |r: &CrossRequest| {
            let ids = regex::Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
            let stances = ids
                .captures_iter(&r.prompt)
                .map(|c| json!({"claim":&c[1],"stance":"agree","evidence":""}))
                .collect::<Vec<_>>();
            CrossReply {
                status: Status::Ok,
                output: Some(json!({"stances":stances})),
                raw: Some("astra raw Ω\n".into()),
                tokens: 1,
                model: None,
                detail: None,
            }
        };
        let result =
            council::run_with_events(setup, &request, &answer, &AtomicBool::new(false), &|e| {
                events.lock().unwrap().push(e.clone())
            })
            .unwrap();
        (result, events.into_inner().unwrap())
    }
    fn calls(&self) -> Vec<Value> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }
    fn stored(&self) -> Value {
        serde_json::from_slice(&fs::read(self.plan.with_file_name("council.json")).unwrap())
            .unwrap()
    }
    fn raw(&self, name: &str) -> Vec<u8> {
        fs::read(self.temp.path().join("council").join(name)).unwrap()
    }
}

#[test]
fn plan_schema_rejects_missing_or_invalid_routing() {
    if crate::isolated_home(concat!(module_path!(), "::", "plan_schema_rejects_missing_or_invalid_routing")) { return; }
    let case = Case::new();
    let schema: Value = serde_json::from_slice(
        &fs::read(common::repo_root().join("engine/research/audit.schema.json")).unwrap(),
    )
    .unwrap();
    let plan: Value = serde_json::from_slice(&fs::read(&case.plan).unwrap()).unwrap();
    base::schema::validate(&schema, &plan).unwrap();
    for (field, value, expected) in [
        ("tier", None, "$.changes[0].tier: required"),
        ("tier", Some("ultra"), "$.changes[0].tier: not in enum"),
        ("effort", Some("ultra"), "$.changes[0].effort: not in enum"),
    ] {
        let mut invalid = plan.clone();
        let change = invalid["changes"][0].as_object_mut().unwrap();
        if let Some(value) = value {
            change.insert(field.into(), json!(value));
        } else {
            change.remove(field);
        }
        assert_eq!(
            base::schema::validate(&schema, &invalid).unwrap_err(),
            expected
        );
    }
}

#[test]
fn argon_repairs_format_once_without_new_turn() {
    if crate::isolated_home(concat!(module_path!(), "::", "argon_repairs_format_once_without_new_turn")) { return; }
    for scenario in ["repair-once", "repair-schema", "partial-review"] {
        let c = Case::new();
        let (out, _) = c.run(&c.setup("no-claims", scenario));
        let calls: Vec<_> = c
            .calls()
            .into_iter()
            .filter(|v| v["role"] == "argon")
            .collect();
        assert_eq!(calls.len(), 2);
        let prompt = calls[1]["prompt"].as_str().unwrap();
        assert!(prompt.contains("REPAIR: The previous review failed validation:"));
        assert!(
            prompt.contains(if scenario == "repair-once" {
                "argon: stdout is not JSON"
            } else if scenario == "repair-schema" {
                "$.stances: required"
            } else {
                "missing per-claim stances"
            }),
            "{prompt}"
        );
        assert!(prompt.contains("same review reshaped") && prompt.contains("\"required\""));
        assert!(calls[0]["prompt"]
            .as_str()
            .unwrap()
            .contains("\"stances\":[{\"claim\":\"C1\""));
        let stored = c.stored();
        let rounds = stored["rounds"].as_array().unwrap();
        let review: Vec<_> = rounds.iter().filter(|r| r["phase"] == "B").collect();
        assert_eq!(review.len(), 1);
        assert_eq!(review[0]["turns"].as_array().unwrap().len(), 1);
        if scenario != "partial-review" {
            assert_eq!(out["degraded"], false);
        }
    }
    let c = Case::new();
    c.run(&c.setup("no-claims", "repair-long"));
    let calls = c.calls();
    let repair = calls
        .iter()
        .filter(|v| v["role"] == "argon")
        .nth(1)
        .unwrap()["prompt"]
        .as_str()
        .unwrap();
    assert!(
        repair.contains(&format!("$.{}: additional property", "x".repeat(350))),
        "{repair}"
    );
}

#[test]
fn argon_second_malformed_stops() {
    if crate::isolated_home(concat!(module_path!(), "::", "argon_second_malformed_stops")) { return; }
    let c = Case::new();
    let (out, events) = c.run(&c.setup("no-claims", "repair-bad"));
    assert_eq!(c.calls().iter().filter(|v| v["role"] == "argon").count(), 2);
    let stored = c.stored();
    let turn = &stored["rounds"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["phase"] == "B")
        .unwrap()["turns"][0];
    assert_eq!(turn["status"], "malformed");
    let detail = turn["detail"].as_str().unwrap();
    assert!(
        detail.contains("stdout is not JSON") && detail.contains("$.stances"),
        "{detail}"
    );
    assert_eq!(out["degraded"], true);
    assert_eq!(events.len(), 1);
}

fn newline(s: &str) -> String {
    if cfg!(windows) {
        s.replace("\n", "\r\n")
    } else {
        s.into()
    }
}

#[test]
fn council_preserves_raw_valid_invalid_and_repaired() {
    if crate::isolated_home(concat!(module_path!(), "::", "council_preserves_raw_valid_invalid_and_repaired")) { return; }
    for (scenario, first, repaired) in [
        ("raw-valid", VALID, None),
        ("repair-once", "not JSON: 初回\n", Some(VALID)),
        ("repair-schema", "{\"wrong\":true}\n", Some(VALID)),
        (
            "repair-bad",
            "not JSON: 初回\n",
            Some("{\"stances\":false}\n"),
        ),
    ] {
        let c = Case::new();
        c.run(&c.setup("no-claims", scenario));
        assert_eq!(c.raw("B-r1-argon.raw.txt"), newline(first).as_bytes());
        if let Some(r) = repaired {
            assert_eq!(c.raw("B-r1-argon.repair.raw.txt"), newline(r).as_bytes());
        }
        assert!(!c.temp.path().join("council/A-r1-astra.raw.txt").exists());
    }
    let c = Case::new();
    c.run(&c.setup("raw-test,no-claims", "raw-valid"));
    let first = "{\"type\":\"assistant\",\"message\":{\"id\":\"fixed\",\"model\":\"claude-fable-5-2\",\"content\":[],\"usage\":{\"input_tokens\":1000,\"output_tokens\":500}}}\n";
    let closing = format!("{{\"type\":\"result\",\"is_error\":false,\"result\":{}}}\n", serde_json::to_string("{\"stances\":[{\"claim\":\"C01\",\"stance\":\"agree\",\"evidence\":\"\"}],\"approved\":true,\"claims\":[]}").unwrap());
    assert_eq!(
        c.raw("A-r1-fable.raw.txt"),
        newline(&(first.to_owned() + &closing)).as_bytes()
    );
    let c = Case::new();
    c.run(&c.setup("ok", "raw-valid"));
    assert_eq!(c.raw("A-r2-astra.raw.txt"), "astra raw Ω\n".as_bytes());
}

#[test]
fn anonymisation_preserves_content_identifiers() {
    if crate::isolated_home(concat!(module_path!(), "::", "anonymisation_preserves_content_identifiers")) { return; }
    let c = Case::new();
    c.run(&c.setup("no-claims", "raw-valid"));
    let calls = c.calls();
    let prompt = calls.iter().find(|v| v["role"] == "argon").unwrap()["prompt"]
        .as_str()
        .unwrap();
    assert!(
        prompt.contains("AXIOM_CODEX_MAX_PARALLEL") && prompt.contains("gpt-6.1-terra"),
        "{prompt}"
    );
    assert!(
        prompt.contains("[member] says") && prompt.contains("[member] proposes"),
        "{prompt}"
    );
    assert!(!prompt.contains("Astra says") && !prompt.contains("Fable proposes"));
    assert!(prompt.contains("by [member]") && prompt.contains("I am [member]"));
    assert!(prompt.contains("gpt-6.1-claude evidence"));
    assert!(prompt.contains("[Position"));
}

#[test]
fn degraded_member_has_digest_reason_and_event() {
    if crate::isolated_home(concat!(module_path!(), "::", "degraded_member_has_digest_reason_and_event")) { return; }
    for (kind, expected) in [
        ("missing", "missing"),
        ("quota", "quota"),
        ("timeout", "timeout"),
        ("malformed", "malformed"),
    ] {
        let c = Case::new();
        let mut setup = match kind {
            "missing" => {
                let mut s = c.setup("no-claims", "raw-valid");
                s.fable = Err(base::Failure::new("missing", "not installed"));
                s
            }
            "quota" => c.setup("quota", "raw-valid"),
            "timeout" => {
                let mut s = c.setup("hang", "raw-valid");
                s.round1_timeout = Duration::from_millis(250);
                s
            }
            "budget" => c.setup("no-usage", "raw-valid"),
            _ => c.setup("no-claims", "repair-bad"),
        };
        setup.rounds = 1;
        let (out, events) = c.run(&setup);
        assert_eq!(events.len(), 1, "{kind}: {events:?}");
        let event = &events[0];
        assert_eq!(event["type"], "council");
        assert_eq!(event["subtype"], "member_degraded");
        assert_eq!(event["status"], expected);
        let d = &out["degraded_members"][0];
        for key in ["member", "phase", "round", "status", "reason"] {
            assert_eq!(d[key], event[key], "{kind}: {key}");
        }
        assert!(!d["reason"].as_str().unwrap().is_empty());
        assert!(d["reason"].as_str().unwrap().chars().count() <= 200);
        assert!(out.to_string().chars().count() <= DIGEST_MAX_CHARS);
        let disk: Value = serde_json::from_slice(
            &fs::read(c.plan.with_file_name("council-digest.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(disk["degraded_members"], out["degraded_members"]);
        if kind == "missing" {
            assert!(!c.temp.path().join("council/A-r1-fable.raw.txt").exists());
        }
        if kind == "budget" {
            assert!(!c.raw("A-r1-fable.raw.txt").is_empty());
        }
    }
    let c = Case::new();
    let mut setup = c.setup("no-claims", "quota");
    setup.fable = Err(base::Failure::new("missing", "not installed"));
    let (out, events) = c.run(&setup);
    assert_eq!(events.len(), 2);
    assert_eq!(
        events
            .iter()
            .map(|e| e["member"].as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["fable", "argon"]
    );
    assert_eq!(out["degraded_members"].as_array().unwrap().len(), 2);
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
        .env("AXIOM_DATA_HOME", home.path())
        .output().unwrap();
    assert!(output.status.success(), "isolated test {name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    true
}

#[test]
fn council_gemini_prices_follow_call_date() {
    if crate::isolated_home(concat!(module_path!(), "::council_gemini_prices_follow_call_date")) { return; }
    use axiom::usage::price::{council_usd, council_usd_on};
    for (model, date, expected) in [
        ("gemini-4-argon-high", "2026-11-16", 3.24),
        ("gemini-4-argon-high", "2026-11-30", 3.24),
        ("gemini-4-argon-xhigh", "2026-11-30", 3.24),
        ("gemini-4-argon-high", "2026-12-01", 6.48),
        ("gemini-4-argon-xhigh", "2027-01-01", 6.48),
        ("gemini-4-hydrogen-xhigh", "2026-11-30", 2.43),
        ("gemini-4-hydrogen-high", "2026-12-01", 2.43),
    ] {
        let actual = council_usd_on(model, date, 1_000_000, 400_000, 200_000);
        assert!(actual.is_some_and(|usd| (usd-expected).abs()<1e-9),
            "Gemini standard price must follow call date and ignore effort suffix: {model} {date}: {actual:?}, expected {expected}");
    }
    for model in [council::ARGON_MODEL, axiom::usage::pools::HYDROGEN_XHIGH] {
        assert_eq!(council_usd(model, 1234, 567, 89), council_usd_on(model, &base::today(), 1234, 567, 89),
            "council_usd must use today's date");
    }
}

#[test]
fn council_unknown_price_preserves_tokens() {
    if crate::isolated_home(concat!(module_path!(), "::council_unknown_price_preserves_tokens")) { return; }
    use axiom::usage::price::*;
    assert_eq!(council_usd_on("unlisted-model", "2026-11-16", 1000, 200, 500), None, "unlisted price is absent");
    assert_eq!(price_or_unknown("unlisted-model", 1000, 200, 500), PriceOutcome::Unknown { unpriced_tokens:1500 },
        "unlisted price must preserve input plus output as unknown tokens");
}

#[test]
fn claude_full_usage_prices_one_hour_cache_writes() {
    if crate::isolated_home(concat!(module_path!(), "::claude_full_usage_prices_one_hour_cache_writes")) { return; }
    use axiom::{council::paper_member::PaperFable, research_program::investigation::{MemberCall, ResearchMember}};
    let temp = common::temp();
    let script = temp.path().join("claude.py");
    fs::write(&script, r#"import json, sys
sys.stdin.read()
model = sys.argv[sys.argv.index('--model')+1]
usage = {'input_tokens':34,'cache_creation_input_tokens':156949,'cache_read_input_tokens':1485678,'output_tokens':24083,
    'cache_creation':{'ephemeral_5m_input_tokens':0,'ephemeral_1h_input_tokens':156949}}
print(json.dumps({'type':'assistant','message':{'id':'reference','model':model,'content':[],'usage':usage}}), flush=True)
print(json.dumps({'type':'result','is_error':False,'result':'{"answer":"ok"}','usage':usage}), flush=True)
"#).unwrap();
    let ledger = temp.path().join("meter.json");
    let member = PaperFable::new(Ok(vec![common::python(), "-I".into(), script.to_string_lossy().into_owned()]), ledger.clone(), 100.0);
    let reply = member.call(&MemberCall { member:"fable".into(), stage:"investigate".into(), prompt:"Reference cache usage".into(),
        readable:vec![], out_dir:temp.path().join("turn"), schema:json!({"type":"object"}), timeout_s:10 }, &AtomicBool::new(false));
    assert_eq!(reply.status, Status::Ok, "reference Claude turn succeeds: {:?}", reply.detail);
    assert_eq!(reply.tokens, 1_666_744, "full Claude usage includes cache writes and reads exactly once");
    assert!(reply.usd.is_some_and(|usd| (usd-3.771912).abs()<1e-6), "full Claude usage costs $3.771912: {:?}", reply.usd);
    let saved: Value = serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
    assert_eq!(saved["tokens"], 1_666_744, "council meter must persist all 1,666,744 reference tokens");
    assert!(saved["usd"].as_f64().is_some_and(|usd| (usd-3.771912).abs()<1e-6), "council meter must persist $3.771912 including one-hour cache writes: {saved}");
}

#[test]
fn argon_usage_maps_cached_input_without_double_counting_thinking() {
    if crate::isolated_home(concat!(module_path!(), "::argon_usage_maps_cached_input_without_double_counting_thinking")) { return; }
    let case = Case::new();
    let source = include_str!("fakes/fake_member.py").replace("\r\n", "\n");
    let source = source.replace("'usage': {'total_tokens': tokens}",
        "'usage': {'input_tokens':17414,'output_tokens':169,'thinking_tokens':136,'cache_read_tokens':13108,'total_tokens':17583}");
    let script = case.temp.path().join("real-agy-usage.py");
    fs::write(&script, source).unwrap();
    let command = Ok(vec![common::python(), "-I".into(), script.to_string_lossy().into_owned()]);
    let schema = json!({"type":"object"});
    let schema_path = case.temp.path().join("usage-schema.json");
    fs::write(&schema_path, schema.to_string()).unwrap();
    for readable in [vec![], vec![case.temp.path().to_path_buf()]] {
        let reply = council::ask_agy_reading(&command, "Usage mapping", case.temp.path(), &readable, &schema, &schema_path,
            Duration::from_secs(10), &AtomicBool::new(false));
        assert_eq!(reply.status, Status::Ok, "real agy envelope is accepted: {:?}", reply.detail);
        assert_eq!(reply.tokens, 17583, "agy total includes cached input and thinking exactly once");
    }
    let mut setup = case.setup("ok", "ok");
    setup.argon = command;
    case.run(&setup);
    let saved = case.stored();
    let turn = saved["rounds"].as_array().unwrap().iter().flat_map(|r| r["turns"].as_array().unwrap())
        .find(|t| t["member"] == "argon").unwrap();
    assert_eq!(turn["input_tokens"], 17414, "Argon records total input including cache reads");
    assert_eq!(turn["cached_input_tokens"], 13108, "Argon cache_read_tokens maps to cached input");
    assert_eq!(turn["uncached_input_tokens"], 4306, "Argon uncached input subtracts cache reads once");
    assert_eq!(turn["output_tokens"], 169, "Argon output includes thinking without adding it again");
    let expected = axiom::usage::price::council_usd_on(council::ARGON_MODEL, &base::today(), 17414, 13108, 169);
    assert!(expected.is_some(), "Argon usage must have a price at the call date");
    assert!(turn["usd"].as_f64().is_some_and(|usd| (usd-expected.unwrap()).abs()<1e-9), "Argon receipt uses the price at the call date: {turn}");
}

#[test]
fn member_pack_writes_packet_manifest() {
    if crate::isolated_home(concat!(module_path!(), "::member_pack_writes_packet_manifest")) { return; }
    use axiom::seams::{contracts::PacketManifest, sha256_hex};
    let case = Case::new();
    let home = base::data_home().unwrap();
    let pstack = home.join("refs/pstack/principles");
    let leaf = pstack.join("principle-boundary-discipline/SKILL.md");
    let index = pstack.join("index.md");
    fs::create_dir_all(leaf.parent().unwrap()).unwrap();
    let leaf_bytes = b"# principle-boundary-discipline\nEnforce boundaries at launch.\n";
    fs::write(&leaf, leaf_bytes).unwrap();
    fs::write(&index, "# Principle index\n- principle-boundary-discipline: one-line trigger\n").unwrap();
    let store = axiom::orch::store_for(&home, "packet-demo").unwrap();
    let plan_dir = store.join("astra");
    fs::create_dir_all(&plan_dir).unwrap();
    let plan = plan_dir.join("plan.json");
    fs::copy(&case.plan, &plan).unwrap();
    let brief = format!(
        "Adopt {} and check index {} without treating the index as a read leaf.",
        leaf.display(),
        index.display()
    );
    let request = council::Request {
        brief,
        cwd: case.temp.path().into(),
        plan_path: plan,
        schema_path: common::repo_root().join("engine/research/audit.schema.json"),
    };
    let setup = case.setup("ok", "ok");
    let astra_prompts = Mutex::new(Vec::new());
    let answer = |r: &CrossRequest| {
        astra_prompts.lock().unwrap().push(r.prompt.clone());
        let ids = regex::Regex::new(r"(?m)^(C\d+) \[Position").unwrap();
        let stances = ids
            .captures_iter(&r.prompt)
            .map(|c| json!({"claim":&c[1],"stance":"agree","evidence":"src/a.rs:12"}))
            .collect::<Vec<_>>();
        CrossReply {
            status: Status::Ok,
            output: Some(json!({"stances":stances,"approved":true})),
            raw: Some("{}".into()),
            tokens: 10,
            model: Some("gpt-6-astra".into()),
            detail: None,
        }
    };
    council::run_with_events(&setup, &request, &answer, &AtomicBool::new(false), &|_| {}).unwrap();
    let prompts = astra_prompts.into_inner().unwrap();
    let leaf_text = std::str::from_utf8(leaf_bytes).unwrap();
    assert!(!prompts.is_empty() && prompts.iter().all(|p| p.contains(leaf_text)),
        "PO-87: Astra must actually receive the exact leaf bytes recorded in its manifest");
    let calls = case.calls();
    for member in ["fable", "argon"] {
        let delivered: Vec<_> = calls.iter().filter(|c| c["role"] == member).collect();
        assert!(!delivered.is_empty() && delivered.iter().all(|c| c["prompt"].as_str().unwrap().contains(leaf_text)),
            "PO-87: {member} must actually receive the exact leaf bytes recorded in its manifest");
    }
    let expected_sha = sha256_hex(leaf_bytes);
    for member in ["astra", "fable", "argon"] {
        let path = council::packet::manifest_path(&store, &format!("council-{member}"));
        assert!(
            path.is_file(),
            "PO-87: {member} member pack must write a packet manifest at {}",
            path.display()
        );
        let manifest: PacketManifest =
            serde_json::from_slice(&fs::read(&path).unwrap()).expect("valid v1 PacketManifest");
        assert_eq!(manifest.version, 1, "PO-87: manifest version must be 1");
        assert_eq!(manifest.session, format!("council-{member}"));
        assert!(
            manifest.leaves.iter().any(|l| l.path.ends_with("principle-boundary-discipline/SKILL.md") && l.sha256 == expected_sha),
            "PO-87: {member} manifest must include inlined leaf SKILL.md with exact sha256: {manifest:?}"
        );
        assert!(
            !manifest.leaves.iter().any(|l| l.path.to_ascii_lowercase().ends_with("index.md")),
            "PO-87: principle index alone must never be recorded as a leaf: {manifest:?}"
        );
    }
    let index_only = council::packet::build_member_pack(
        &store,
        "council-index-only",
        "Check index only",
        std::slice::from_ref(&index),
        Some(&home),
    )
    .expect("index-only pack builds with empty leaf list");
    assert!(
        index_only.manifest.leaves.is_empty(),
        "PO-87: principle index alone must produce zero manifest leaves: {:?}",
        index_only.manifest
    );
    fs::write(&leaf, b"# changed leaf\n").unwrap();
    let rerun = council::run(&setup, &request, &|_| CrossReply {
        status: Status::Failed, output: None, raw: None, tokens: 0, model: None, detail: None
    }, &AtomicBool::new(false)).unwrap();
    assert_eq!(rerun["reused"], false, "PO-87: changed leaf bytes invalidate the saved session");
    for member in ["astra", "fable", "argon"] {
        let old = council::packet::manifest_path(&store, &format!("council-{member}"));
        let manifest: PacketManifest = serde_json::from_slice(&fs::read(old).unwrap()).unwrap();
        assert_eq!(manifest.leaves[0].sha256, expected_sha, "PO-87: a later run must preserve the original session evidence");
        let record = serde_json::from_slice::<Value>(&fs::read(request.plan_path.with_file_name("council.json")).unwrap()).unwrap();
        let seat = record["members"].as_array().unwrap().iter().find(|s| s["name"] == member).unwrap();
        let session = seat["packet_session"].as_str().expect("member must name its producing packet");
        let next: PacketManifest = serde_json::from_slice(&fs::read(council::packet::manifest_path(&store, session)).unwrap()).unwrap();
        assert_eq!(next.leaves[0].sha256, sha256_hex(b"# changed leaf\n"));
    }
    fs::write(&leaf, [0xff]).unwrap();
    let invalid = council::packet::build_member_pack(&store, "invalid-leaf", "", &[leaf], Some(&home));
    assert!(invalid.is_err() && !council::packet::manifest_path(&store, "invalid-leaf").exists(),
        "PO-87: unreadable UTF-8 must never be attributed to a session");
}

#[test]
fn reading_member_started_through_readonly_sandbox() {
    if crate::isolated_home(concat!(module_path!(), "::reading_member_started_through_readonly_sandbox")) { return; }
    use axiom::bridge::{call, Bridge, Config};
    use std::sync::Arc;
    let case = Case::new();
    let home = base::data_home().unwrap();
    let project = case.temp.path().join("project");
    let refs = home.join("refs");
    fs::create_dir_all(&project).unwrap();
    fs::create_dir_all(&refs).unwrap();
    fs::write(refs.join("evidence.txt"), "read-only evidence").unwrap();
    let recorded = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&recorded);
    let _hook = council::sandbox_guard::install_test_hook(Arc::new(move |cmd, policy| {
        sink.lock().unwrap().push((cmd.get_args().any(|a| a == "app-server"), policy.read.clone(), policy.write.clone()));
        Ok(())
    }));
    let schema = json!({"type":"object","required":["answer"],"properties":{"answer":{"type":"string"}}});
    let schema_path = case.temp.path().join("argon/schema.json");
    fs::create_dir_all(schema_path.parent().unwrap()).unwrap();
    fs::write(&schema_path, schema.to_string()).unwrap();
    let readable = vec![refs.clone()];
    let setup = case.setup("ok", "ok");
    let fable_reply = council::ask_fable_once(
        &setup,
        "READ-EVIDENCE",
        &project,
        &readable,
        &schema,
        Duration::from_secs(10),
        &AtomicBool::new(false),
    );
    assert_ne!(fable_reply.status, Status::Missing);
    let after_fable = recorded.lock().unwrap().len();
    assert!(
        after_fable >= 1,
        "PO-143: Fable reading turn must start through sandbox::readonly"
    );
    let argon_reply = council::ask_agy_reading(
        &setup.argon,
        "READ-EVIDENCE",
        &project,
        &readable,
        &schema,
        &schema_path,
        Duration::from_secs(10),
        &AtomicBool::new(false),
    );
    assert_ne!(argon_reply.status, Status::Missing);
    let after_argon = recorded.lock().unwrap().len();
    assert!(
        after_argon > after_fable,
        "PO-143: Argon reading turn must start through sandbox::readonly"
    );
    let store = axiom::orch::store_for(&home, "sandbox-astra").unwrap();
    fs::create_dir_all(store.join("astra")).unwrap();
    fs::copy(&case.plan, store.join("astra/plan.json")).unwrap();
    let bridge = Bridge::new(Config {
        data_home: Some(home.clone()),
        codex: Ok(common::fake_codex(&[])),
        wsl: None,
        on_windows: false,
    })
    .with_council(case.setup("ok", "ok"));
    let _ = call(
        &bridge,
        "council",
        &json!({
            "action": "run",
            "project": "sandbox-astra",
            "cwd": project,
            "plan_path": store.join("astra/plan.json"),
            "schema_path": common::repo_root().join("engine/research/audit.schema.json"),
            "brief": format!("Check {}", refs.display())
        }),
    );
    let calls = recorded.lock().unwrap().clone();
    assert!(
        calls.len() > after_argon,
        "PO-143: every reading member (astra, fable, argon) must start through sandbox::readonly"
    );
    assert!(calls[after_argon..].iter().any(|(astra, _, _)| *astra),
        "PO-143: the guarded command must be the actual Astra app-server");
    for (_, read, write) in &calls {
        assert!(!read.is_empty(), "PO-143: sandbox::readonly policy must list readable evidence dirs");
        assert!(!write.is_empty(), "PO-143: sandbox::readonly policy must list the member staging dir in write");
    }
    drop(_hook);

    let fail_case = Case::new();
    council::sandbox_guard::set_opt_out(&home, false).unwrap();
    let _fail = council::sandbox_guard::install_test_hook(Arc::new(|_cmd, _policy| {
        Err(base::Failure::new("sandbox_unavailable", "no OS sandbox on test host"))
    }));
    let refused = council::ask_fable_once(
        &fail_case.setup("ok", "ok"),
        "READ-EVIDENCE",
        &project,
        &readable,
        &schema,
        Duration::from_secs(10),
        &AtomicBool::new(false),
    );
    assert_eq!(refused.status, Status::Failed, "PO-143: unavailable sandbox must fail closed");
    assert!(
        refused.detail.as_deref().is_some_and(|d| d.contains("sandbox_unavailable")),
        "PO-143: refusal must name sandbox_unavailable: {:?}",
        refused.detail
    );
    assert!(
        fail_case.calls().is_empty(),
        "PO-143: reading member must never spawn when sandbox_unavailable and opt-out is unset"
    );

    council::sandbox_guard::set_opt_out(&home, true).expect("explicit owner opt-out saves");
    let opt_case = Case::new();
    let (digest, _) = opt_case.run(&opt_case.setup("no-claims", "raw-valid"));
    assert_eq!(digest["degraded"], false, "PO-143: explicit opt-out allows the round to run: {digest}");
    let stored = opt_case.stored();
    let work = opt_case.temp.path().join("council");
    let record: Value = serde_json::from_slice(&fs::read(work.join("record.json")).unwrap()).unwrap();
    assert_eq!(record["members"], stored["members"], "PO-143: the durable record preserves each member's sandbox mode");
    assert!(fs::read_to_string(work.join("readiness.md")).unwrap().contains("sandbox: opted_out"),
        "PO-143: the readiness document records the explicit opt-out");
    for member in ["fable", "argon"] {
        let seat = stored["members"].as_array().unwrap().iter().find(|m| m["name"] == member).unwrap();
        assert_eq!(seat["sandbox"], "opted_out", "PO-143: record must show sandbox: opted_out for {member}: {seat}");
        let dseat = digest["members"].as_array().unwrap().iter().find(|m| m["name"] == member).unwrap();
        assert_eq!(dseat["sandbox"], "opted_out", "PO-143: digest must show sandbox: opted_out for {member}: {dseat}");
    }
    assert!(
        digest["stage_note"].as_str().is_some_and(|s| s.contains("sandbox: opted_out"))
            || digest["note"].as_str().is_some_and(|s| s.contains("sandbox: opted_out")),
        "PO-143: readiness note must show sandbox: opted_out: {digest}"
    );
    council::sandbox_guard::set_opt_out(&home, false).unwrap();
}

#[test]
fn second_sandbox_degraded_round_alerts_owner() {
    if crate::isolated_home(concat!(module_path!(), "::second_sandbox_degraded_round_alerts_owner")) { return; }
    council::sandbox_guard::set_opt_out(&base::axiom_home().unwrap(), false).unwrap();
    use std::sync::{atomic::{AtomicUsize, Ordering}, Arc};
    let case = Case::new();
    let hook_hits = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&hook_hits);
    let _fail = council::sandbox_guard::install_test_hook(Arc::new(move |_cmd, _policy| {
        counter.fetch_add(1, Ordering::SeqCst);
        Err(base::Failure::new(
            "sandbox_unavailable",
            "Landlock/AppContainer unavailable on test host",
        ))
    }));
    let setup = case.setup("ok", "ok");
    let (round1, events1) = case.run(&setup);
    assert!(
        case.calls().is_empty(),
        "PO-143: reading member must not spawn when sandbox_unavailable and opt-out is unset"
    );
    assert_eq!(round1["degraded"], true, "PO-143: round 1 must be degraded: {round1}");
    assert!(
        round1.get("owner_alert").is_none_or(Value::is_null),
        "PO-143: first degraded round must not raise the second-round alert yet: {round1}"
    );
    assert!(
        !events1.iter().any(|e| e["subtype"] == "owner_alert"),
        "PO-143: no owner_alert event on round 1: {events1:?}"
    );

    let (round2, events2) = case.run(&setup);
    assert!(
        case.calls().is_empty(),
        "PO-143: round 2 must still not spawn reading members"
    );
    assert_eq!(round2["degraded"], true, "PO-143: round 2 must stay unpassed/degraded: {round2}");
    let alert = round2.get("owner_alert").filter(|v| !v.is_null()).unwrap_or_else(|| {
        panic!("PO-143: second sandbox_unavailable degraded round must record owner_alert naming reason and opt-out setting: {round2}")
    });
    assert_eq!(alert["cause"], "sandbox_unavailable");
    assert_eq!(alert["halted"], true);
    assert_eq!(alert["degraded_rounds"], 2);
    assert!(
        alert["reason"].as_str().is_some_and(|s| s.contains("Landlock/AppContainer unavailable on test host")),
        "PO-143: owner_alert must name the mechanism reason: {alert}"
    );
    assert!(
        alert["opt_out_setting"].as_str().is_some_and(|s| s.contains(council::sandbox_guard::OPT_OUT_SETTING)),
        "PO-143: owner_alert must name the opt-out setting: {alert}"
    );
    assert!(
        events2.iter().any(|e| e["subtype"] == "owner_alert" && e["cause"] == "sandbox_unavailable"),
        "PO-143: second degraded round must emit an owner_alert event: {events2:?}"
    );
    let stored = case.stored();
    assert_eq!(stored["owner_alert"]["cause"], "sandbox_unavailable");

    let hits_after_second = hook_hits.load(Ordering::SeqCst);
    fs::remove_file(case.plan.with_file_name("council.json")).unwrap();
    let (round3, events3) = case.run(&setup);
    assert_eq!(
        hook_hits.load(Ordering::SeqCst),
        hits_after_second,
        "PO-143: after a second sandbox_unavailable round, council must not rerun again"
    );
    assert!(case.calls().is_empty(), "PO-143: third attempt must launch zero members");
    assert_eq!(round3["degraded"], true, "PO-143: halted round must remain unpassed/degraded");
    assert_eq!(round3["owner_alert"]["halted"], true);
    assert!(
        events3.iter().any(|e| e["subtype"] == "owner_alert"),
        "PO-143: halted attempt must surface the owner_alert event: {events3:?}"
    );
}
