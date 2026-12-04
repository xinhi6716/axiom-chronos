#[path = "../tools/pstack/guard.rs"]
mod guard;

include!("fixtures/pstack_drift/resume.rs");
include!("fixtures/pstack_drift/release_split.rs");

use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
};

const VERSION: &str = "0.15.48";
const ROW: &str = "XC-02";
const FULL_DEVIATION_ROW: &str = "PL-072";
const PARTIAL_DEVIATION_ROW: &str = "PK-11";
const SKILL: &str = "# Demo\nEnforce this rule.";
const README: &str = "# Fixture package\nA small package.";
const LICENSE: &str = "Fixture MIT notice\n";
const NAMED_TEST: &str = "tests/fixture_gate.rs::enforces_demo";
const BASE_FILES: &[(&str, &str)] = &[
    ("skills/demo/SKILL.md", SKILL),
    ("README.md", README),
    ("LICENSE", LICENSE),
    ("plugin.json", r#"{"name":"fixture","version":"0.15.48"}"#),
    (
        ".cursor-plugin/plugin.json",
        r#"{"name":"fixture","version":"0.15.48"}"#,
    ),
];

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn put(root: &Path, path: &str, text: &str) {
    let target = root.join(path);
    fs::create_dir_all(target.parent().unwrap()).unwrap();
    fs::write(&target, text).unwrap_or_else(|e| panic!("{}: {e}", target.display()));
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for item in fs::read_dir(from).unwrap() {
        let item = item.unwrap();
        if item.file_type().unwrap().is_dir() {
            copy_tree(&item.path(), &to.join(item.file_name()));
        } else {
            fs::copy(item.path(), to.join(item.file_name())).unwrap();
        }
    }
}

fn sha(text: &str) -> String {
    sha_bytes(text.as_bytes())
}

fn sha_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn file_hash(text: &str) -> String {
    sha(&text.replace("\r\n", "\n"))
}

fn unit_hash(text: &str) -> String {
    let lf = text.replace("\r\n", "\n");
    let lines: Vec<_> = lf.lines().map(str::trim_end).collect();
    sha(&lines.join("\n"))
}

fn quoted(text: &str) -> String {
    format!(
        "\"{}\"",
        text.replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
    )
}

fn strings(items: &[String]) -> String {
    format!(
        "[{}]",
        items
            .iter()
            .map(|s| quoted(s))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn tree(name: &str, files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let seed = tmp
        .path()
        .join("tests/fixtures/pstack_drift/trees")
        .join(name);
    fs::create_dir_all(&seed).unwrap();
    for (path, text) in files {
        put(&seed, path, text);
    }
    let root = tmp.path().join("work/tree");
    copy_tree(&seed, &root);
    (tmp, root)
}

fn units(root: &Path) -> BTreeMap<String, String> {
    let result = guard::enumerate(root);
    assert!(
        result.is_ok(),
        "enumerate {}: {:?}",
        root.display(),
        result.as_ref().err()
    );
    let mut seen = BTreeMap::new();
    for unit in result.unwrap() {
        assert!(
            !unit.id.contains('\\'),
            "unit paths must use /: {}",
            unit.id
        );
        assert_eq!(unit.text_hash.len(), 64, "{} needs a SHA-256", unit.id);
        assert!(
            unit.text_hash.bytes().all(|c| c.is_ascii_hexdigit()),
            "{}: invalid hash",
            unit.id
        );
        assert!(
            seen.insert(unit.id.clone(), unit.text_hash).is_none(),
            "duplicate unit {}",
            unit.id
        );
    }
    seen
}

fn expect_units(name: &str, files: &[(&str, &str)], expected: &[&str]) -> BTreeMap<String, String> {
    let (_tmp, root) = tree(name, files);
    let actual = units(&root);
    let wanted: BTreeSet<_> = expected.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        actual.keys().cloned().collect::<BTreeSet<_>>(),
        wanted,
        "{name}: exact unit set"
    );
    actual
}

#[derive(Clone)]
struct TestRef {
    function: String,
    first: String,
    platforms: Option<Vec<String>>,
}

#[derive(Clone)]
struct Entry {
    id: String,
    module: String,
    today: String,
    state: String,
    adds_change: bool,
    code: Vec<String>,
    tests: Vec<TestRef>,
    deviation: Option<(String, Vec<String>, String)>,
}

impl Entry {
    fn baseline() -> Self {
        Self {
            id: ROW.into(),
            module: "pstack-drift-guard".into(),
            today: "absent".into(),
            state: "mechanism".into(),
            adds_change: true,
            code: vec!["src/fixture_gate.rs::enforce_pstack".into()],
            tests: vec![TestRef {
                function: NAMED_TEST.into(),
                first: "beta1-red".into(),
                platforms: None,
            }],
            deviation: None,
        }
    }

    fn toml(&self) -> String {
        let mut out = format!(
            "\n[[entry]]\nid = {}\nmodule = {}\ntoday = {}\nstate = {}\nadds_change = {}\ncode = {}\ntests = [\n",
            quoted(&self.id), quoted(&self.module), quoted(&self.today), quoted(&self.state),
            self.adds_change, strings(&self.code),
        );
        for test in &self.tests {
            out.push_str(&format!(
                "  {{ fn = {}, first = {}",
                quoted(&test.function),
                quoted(&test.first)
            ));
            if let Some(platforms) = &test.platforms {
                out.push_str(&format!(", platforms = {}", strings(platforms)));
            }
            out.push_str(" },\n");
        }
        out.push_str("]\n");
        if let Some((reason, evidence, ruling)) = &self.deviation {
            out.push_str(&format!(
                "deviation = {{ reason = {}, evidence = {}, ruling = {} }}\n",
                quoted(reason),
                strings(evidence),
                quoted(ruling)
            ));
        }
        out
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    repo: PathBuf,
    root: PathBuf,
    maps: PathBuf,
    crosswalk: BTreeMap<String, (Vec<String>, String)>,
    entry: Entry,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let seed = tmp
            .path()
            .join("tests/fixtures/pstack_drift/trees/mapped/repo");
        let vendored = seed.join("third_party/pstack");
        for (path, text) in BASE_FILES {
            put(&vendored, path, text);
        }
        put(&seed, "src/fixture_gate.rs", "pub fn enforce_pstack() {}\n");
        put(
            &seed,
            "tests/fixture_gate.rs",
            "#[test]\nfn enforces_demo() { assert!(true); }\n",
        );
        put(&seed, "tests/pstack_skills.rs", "#[test]\nfn loads_demo_skill() { let skill = \"engine/pstack/skills/demo/SKILL.md\"; assert!(std::path::Path::new(skill).is_file()); }\n");
        put(
            &seed,
            "tools/test_fixture_gate.py",
            "def test_enforces_demo():\n    assert True\n",
        );
        put(&seed, "engine/pstack/skills/demo/SKILL.md", SKILL);
        put(&seed, "licenses/pstack-MIT.txt", LICENSE);
        put(
            &seed,
            "docs/fixture-evidence.md",
            "A deliberate difference, verified by a fixture.\n",
        );
        put(&seed, "docs/release-readiness-3.0.0.md", &format!(
            "# Release readiness\n\n## Fail-first evidence\n\n| Test | Tree | Result | Assertion |\n| --- | --- | --- | --- |\n| `{NAMED_TEST}` | beta.1 + orch-stubs + pstack-stubs | FAIL | assertion `demo_is_enforced` failed |\n\n## Pstack adoption\n\n{ROW}: mechanism, no deviation.\n"
        ));
        let repo = tmp.path().join("work/repo");
        copy_tree(&seed, &repo);
        let root = repo.join("third_party/pstack");
        let maps = repo.join("engine/pstack-map");
        let mut crosswalk = BTreeMap::new();
        for (id, hash) in [
            ("skill:demo", unit_hash(SKILL)),
            ("package:README.md", unit_hash(README)),
            ("package:LICENSE", file_hash(LICENSE)),
            ("package:plugin.json", file_hash(BASE_FILES[3].1)),
            (
                "package:.cursor-plugin/plugin.json",
                file_hash(BASE_FILES[4].1),
            ),
        ] {
            crosswalk.insert(id.into(), (vec![ROW.into()], hash));
        }
        let fixture = Self {
            _tmp: tmp,
            repo,
            root,
            maps,
            crosswalk,
            entry: Entry::baseline(),
        };
        fixture.refresh_source();
        fixture.save_map();
        fixture.save_potato_index("");
        fixture
    }

    fn set_row_id(&mut self, id: &str) {
        for (rows, _) in self.crosswalk.values_mut() {
            for row in rows.iter_mut().filter(|row| **row == self.entry.id) {
                *row = id.into();
            }
        }
        self.entry.id = id.into();
    }

    fn save_map(&self) {
        let mut text = format!(
            "pstack_version = \"{VERSION}\"\nrulings = [\"R13\", \"R14\", \"PB-51\", \"PB-52\"]\n\n[units]\n"
        );
        for (id, (rows, hash)) in &self.crosswalk {
            text.push_str(&format!(
                "{} = {{ rows = {}, sha256 = {} }}\n",
                quoted(id),
                strings(rows),
                quoted(hash)
            ));
        }
        text.push_str(&self.entry.toml());
        put(&self.maps, "pstack-drift-guard.toml", &text);
    }

    fn refresh_source(&self) {
        fn collect(root: &Path, dir: &Path, files: &mut BTreeMap<String, String>) {
            for item in fs::read_dir(dir).unwrap() {
                let item = item.unwrap();
                if item.file_type().unwrap().is_dir() {
                    collect(root, &item.path(), files);
                } else {
                    let relative = item
                        .path()
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    if relative != "SOURCE.json" {
                        files.insert(relative, sha_bytes(&fs::read(item.path()).unwrap()));
                    }
                }
            }
        }
        let mut files = BTreeMap::new();
        collect(&self.root, &self.root, &mut files);
        let files = files
            .iter()
            .map(|(path, hash)| format!("{}:{}", quoted(path), quoted(hash)))
            .collect::<Vec<_>>()
            .join(",");
        put(&self.root, "SOURCE.json", &format!(
            "{{\"upstream\":\"fixture://pstack\",\"version\":\"{VERSION}\",\"fetched\":\"2026-11-16\",\"files\":{{{files}}},\"adaptations\":[]}}"
        ));
    }

    fn check(&self) -> Vec<String> {
        guard::check_tree(&self.root, &self.maps, &self.repo)
    }

    fn clean(&self) {
        assert_clean(&self.check(), "valid mapped fixture");
    }

    fn release(&self) -> Vec<String> {
        guard::check_release(&self.root, &self.maps, &self.repo)
    }

    fn evidence(&self, platforms: &[&str]) -> PathBuf {
        let path = self.repo.join("evidence.jsonl");
        let git = |args: &[&str]| {
            let out = axiom::base::proc::cmd("git")
                .arg("-C")
                .arg(&self.repo)
                .args([
                    "-c",
                    "user.name=Pstack fixture",
                    "-c",
                    "user.email=fixture@invalid.example",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.autocrlf=false",
                    "-c",
                    "core.hooksPath=.git/no-hooks",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "fixture git {args:?}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        if !self.repo.join(".git").exists() {
            git(&["init", "--quiet"]);
            put(&self.repo, ".git/info/exclude", "evidence.jsonl\n");
        }
        git(&["add", "."]);
        git(&[
            "commit",
            "--quiet",
            "--allow-empty",
            "-m",
            "fixture release tree",
        ]);
        let commit = git(&["rev-parse", "HEAD"]);
        let lines = platforms
            .iter()
            .map(|platform| {
                format!(
                    "{{\"platform\":{},\"test\":{},\"status\":\"green\",\"commit\":{},\"exit_code\":0,\"skipped\":0}}\n",
                    quoted(platform),
                    quoted(&self.entry.tests[0].function), quoted(&commit)
                )
            })
            .collect::<String>();
        fs::write(&path, lines).unwrap();
        path
    }
}

fn assert_clean(findings: &[String], context: &str) {
    assert!(findings.is_empty(), "{context}:\n{}", findings.join("\n"));
}

fn finding(findings: &[String], terms: &[&str]) {
    assert!(
        findings
            .iter()
            .any(|message| terms.iter().all(|term| message.contains(term))),
        "expected one finding naming {terms:?}; got:\n{}",
        findings.join("\n")
    );
}

static RELEASE_ENV: Mutex<()> = Mutex::new(());

struct EvidenceEnv {
    _lock: MutexGuard<'static, ()>,
    old: Option<OsString>,
}

impl EvidenceEnv {
    fn set(path: &Path) -> Self {
        let lock = RELEASE_ENV.lock().unwrap_or_else(|e| e.into_inner());
        let old = env::var_os("AXIOM_PSTACK_EVIDENCE");
        env::set_var("AXIOM_PSTACK_EVIDENCE", path);
        Self { _lock: lock, old }
    }
}

impl Drop for EvidenceEnv {
    fn drop(&mut self) {
        match &self.old {
            Some(value) => env::set_var("AXIOM_PSTACK_EVIDENCE", value),
            None => env::remove_var("AXIOM_PSTACK_EVIDENCE"),
        }
    }
}

#[test]
fn fixture_extra_heading_fails_names_unit() {
    let fixture = Fixture::new();
    fixture.clean();
    put(
        &fixture.root,
        "skills/demo/SKILL.md",
        &format!("{SKILL}\n\n## New guard heading\nA new rule."),
    );
    fixture.refresh_source();
    finding(&fixture.check(), &["skill:demo#new-guard-heading"]);
}

#[test]
fn fixture_removed_unit_fails_as_stale() {
    let fixture = Fixture::new();
    fixture.clean();
    fs::remove_file(fixture.root.join("skills/demo/SKILL.md")).unwrap();
    fixture.refresh_source();
    finding(&fixture.check(), &["skill:demo", "stale"]);
}

#[test]
fn fixture_rule_lead() {
    let got = expect_units(
        "lead",
        &[
            ("docs/guide/start.md", "# Start\nLead.\n\n## Next\nRule."),
            (
                "skills/poteto-mode/SKILL.md",
                "# Poteto\nLead.\n\n## Work\nRule.",
            ),
            ("README.md", "# Package\nLead.\n\n## Install\nRule."),
        ],
        &[
            "guide:start",
            "guide:start#next",
            "skill:poteto-mode",
            "skill:poteto-mode#work",
            "package:README.md",
            "package:README.md#install",
        ],
    );
    assert_eq!(got["guide:start"], unit_hash("# Start\nLead."));
    assert_eq!(got["package:README.md"], unit_hash("# Package\nLead."));
    let normalised = expect_units(
        "lead-crlf",
        &[
            (
                "docs/guide/start.md",
                "# Start  \r\nLead.\t\r\n\r\n## Next\r\nRule.",
            ),
            (
                "README.md",
                "# Package\t\r\nLead.  \r\n\r\n## Install\r\nRule.",
            ),
        ],
        &[
            "guide:start",
            "guide:start#next",
            "package:README.md",
            "package:README.md#install",
        ],
    );
    for id in [
        "guide:start",
        "guide:start#next",
        "package:README.md",
        "package:README.md#install",
    ] {
        assert_eq!(
            normalised[id], got[id],
            "{id}: LF and trailing blanks are normalised"
        );
    }
}

#[test]
fn fixture_rule_numbered_item() {
    let got = expect_units(
        "numbered",
        &[(
            "skills/poteto-mode/playbooks/plan.md",
            "# Plan\nLead.\n\n1. First action.\n   Continue it.\n- A plain bullet belongs to step one.\n\n7. Seventh action.",
        )],
        &["playbook:plan", "playbook:plan#1", "playbook:plan#7"],
    );
    assert_eq!(
        got["playbook:plan#1"],
        unit_hash("1. First action.\n   Continue it.\n- A plain bullet belongs to step one.")
    );
    assert_eq!(got["playbook:plan#7"], unit_hash("7. Seventh action."));
}

#[test]
fn fixture_rule_bold_label() {
    expect_units("bold", &[("skills/poteto-mode/playbooks/plan.md",
        "# Plan\nLead.\n\n- **One two three four five six:** Do it.\n\n**Another important guard:** Keep evidence.")],
        &["playbook:plan", "playbook:plan#one-two-three-four-five", "playbook:plan#another-important-guard"]);
}

#[test]
fn fixture_rule_label_only_block() {
    expect_units("label-only", &[
        ("skills/poteto-mode/playbooks/plan.md", "# Plan\nLead.\n\n**Steps:**\n\n1. Act.\n\n**Checks:**\n\n**Actual rule:** Check it."),
        ("docs/guide/check.md", "# Check\nLead.\n\n## Rules\n**List:**\n\n- ordinary bullet\n\n**Wrapper:**\n\n**Real rule:** Keep it."),
    ], &[
        "playbook:plan", "playbook:plan#1", "playbook:plan#actual-rule",
        "guide:check", "guide:check#rules", "guide:check#rules.real-rule",
    ]);
}

#[test]
fn fixture_rule_note() {
    let got = expect_units("notes", &[("skills/poteto-mode/playbooks/plan.md",
        "# Plan\nLead.\n\n1. Act.\n\nFirst later paragraph.\n\n**Gate:** Check it.\n\nSecond later paragraph.")],
        &["playbook:plan", "playbook:plan#1", "playbook:plan#note-1", "playbook:plan#gate", "playbook:plan#note-2"]);
    assert_eq!(
        got["playbook:plan#note-1"],
        unit_hash("First later paragraph.")
    );
    assert_eq!(
        got["playbook:plan#note-2"],
        unit_hash("Second later paragraph.")
    );
}

#[test]
fn fixture_rule_fence() {
    let got = expect_units("fences", &[("skills/poteto-mode/playbooks/plan.md",
        "# Plan\nLead.\n\n```text\n1. Not a step.\n**Not a label:**\nNot a note.\n```\n\n```rust\nlet gate = true;\n```")],
        &["playbook:plan", "playbook:plan#code-1", "playbook:plan#code-2"]);
    assert_eq!(
        got["playbook:plan#code-1"],
        unit_hash("```text\n1. Not a step.\n**Not a label:**\nNot a note.\n```")
    );
}

#[test]
fn fixture_rule_late_heading() {
    expect_units("late-heading", &[("skills/poteto-mode/playbooks/plan.md",
        "# Plan\nLead.\n\n#### Plain explanation\nThis belongs to the heading.\n\n#### Steps wrapper\n1. Act.\n\n#### Bold wrapper\n**Gate:** Check it.")],
        &["playbook:plan", "playbook:plan#plain-explanation", "playbook:plan#1", "playbook:plan#gate"]);
}

#[test]
fn fixture_rule_h2_sub_unit() {
    expect_units("h2-sub-unit", &[("docs/guide/work.md",
        "# Work\nLead.\n\n## Safe work\n- **The first five words count sixth:** Act.\n\n**Proof:** Save it.\n\nPlain paragraph.\n\n1. Not a playbook step.")],
        &["guide:work", "guide:work#safe-work", "guide:work#safe-work.the-first-five-words-count", "guide:work#safe-work.proof"]);
}

#[test]
fn fixture_rule_readme_h3() {
    expect_units(
        "readme-h3",
        &[
            (
                "README.md",
                "# Package\nLead.\n\n## Usage\nRead.\n\n### Fast start\nAct.",
            ),
            (
                "docs/harness/adapter.md",
                "# Adapter\nLead.\n\n## Tools\nRead.\n\n### Agent fields\nAct.",
            ),
        ],
        &[
            "package:README.md",
            "package:README.md#usage",
            "package:README.md#usage.fast-start",
            "package:docs/harness/adapter.md",
            "package:docs/harness/adapter.md#tools",
            "package:docs/harness/adapter.md#tools.agent-fields",
        ],
    );
}

#[test]
fn fixture_rule_principle_h2() {
    expect_units("principle", &[("skills/principle-prove-it-works/SKILL.md",
        "---\nname: ignored-frontmatter\ndescription: ignored\n---\n# Prove it\nRule.\n\n## Keep the proof\nEvidence.")],
        &["principle:prove-it-works", "principle:prove-it-works#keep-the-proof"]);
}

#[test]
fn fixture_rule_reference_child() {
    expect_units(
        "reference-child",
        &[
            ("skills/demo/SKILL.md", SKILL),
            ("skills/demo/references/rule.md", "Reference."),
            ("skills/demo/references/bundle/item.txt", "Nested."),
            ("skills/demo/scripts/run.py", "print('fixture')\n"),
            ("skills/demo/scripts/helpers/util.py", "pass\n"),
        ],
        &[
            "skill:demo",
            "skill:demo/references/rule.md",
            "skill:demo/references/bundle",
            "skill:demo/references/bundle/item.txt",
            "skill:demo/scripts/run.py",
            "skill:demo/scripts/helpers",
            "skill:demo/scripts/helpers/util.py",
        ],
    );
}

#[test]
fn fixture_rule_file_unit() {
    let bytes = "first  \r\nsecond\r\n";
    let got = expect_units(
        "file-unit",
        &[
            (".gitignore", "target/\n"),
            ("assets/logo.bin", bytes),
            ("skills/demo/SKILL.md", SKILL),
            ("skills/demo/examples/sample.txt", bytes),
            ("agents/helper.md", "Agent rule."),
        ],
        &[
            "package:.gitignore",
            "package:assets/logo.bin",
            "skill:demo",
            "skill:demo/examples/sample.txt",
            "agent:helper",
        ],
    );
    assert_eq!(
        got["package:assets/logo.bin"],
        file_hash(bytes),
        "file hashes retain trailing spaces and final LF"
    );
    assert_eq!(got["skill:demo/examples/sample.txt"], file_hash(bytes));
    let (_tmp, root) = tree("binary-file", &[]);
    fs::write(root.join("image.png"), [0xff, 0x00, b'\r', b'\n', 0x80]).unwrap();
    let binary = units(&root);
    assert_eq!(binary.len(), 1, "non-UTF-8 files are still file units");
    assert_eq!(
        binary["package:image.png"],
        sha_bytes(&[0xff, 0x00, b'\n', 0x80])
    );
}

#[test]
fn fixture_rule_reference_section_h2_h3() {
    expect_units(
        "reference-section",
        &[
            (
                "skills/demo/references/rule.md",
                "# Reference\n\n## Scope\nRule.\n\n### Detail\nMore.",
            ),
            (
                "automations/demo/README.md",
                "# Pack\n\n## Setup\nRule.\n\n### Detail\nMore.",
            ),
            (
                "automations/demo/skills/triage/SKILL.md",
                "# Triage\n\n## Classify\nRule.\n\n### Bug\nMore.",
            ),
        ],
        &[
            "skill:demo/references/rule.md",
            "skill:demo/references/rule.md#scope",
            "skill:demo/references/rule.md#detail",
            "automation:demo",
            "automation:demo/README.md",
            "automation:demo/README.md#setup",
            "automation:demo/README.md#detail",
            "automation:demo/triage",
            "automation:demo/triage#classify",
            "automation:demo/triage#bug",
        ],
    );
}

#[test]
fn fixture_rule_heading_inside_fence() {
    expect_units("fenced-heading", &[
        ("skills/demo/references/template.md", "# Template\n\n```markdown\n## Skeleton phase\n### Skeleton detail\n```"),
        ("skills/poteto-mode/playbooks/plan.md", "# Plan\nLead.\n\n```markdown\n## Fenced phase\n1. Not a step.\n**Not a block:**\n```"),
    ], &[
        "skill:demo/references/template.md", "skill:demo/references/template.md#skeleton-phase", "skill:demo/references/template.md#skeleton-detail",
        "playbook:plan", "playbook:plan#code-1", "playbook:plan#fenced-phase",
    ]);
}

#[test]
fn fixture_rule_playbook_title_heading() {
    let got = expect_units(
        "playbook-title",
        &[(
            "skills/poteto-mode/playbooks/plan.md",
            "## Tiny plan  \r\n\r\n**Opening rule:** Act first.  \r\n\r\n1. Next action.\r\n",
        )],
        &[
            "playbook:plan",
            "playbook:plan#tiny-plan",
            "playbook:plan#1",
        ],
    );
    assert_eq!(
        got["playbook:plan"],
        unit_hash("## Tiny plan\n\n**Opening rule:** Act first."),
        "lead covers the title and first paragraph, not step 1"
    );
}

#[test]
fn fixture_rule_directory_unit() {
    let got = expect_units(
        "directory",
        &[
            ("skills/statechart/scripts/run.ts", "run\r\n"),
            ("skills/statechart/scripts/backends/a.ts", "backend\n"),
            (
                "skills/statechart/scripts/test/corpus/report.md",
                "## Result\nReport.",
            ),
            ("skills/poteto-mode/scripts/watch-pr/main.ts", "watch\n"),
            (
                "skills/poteto-mode/scripts/watch-pr/tests/check.ts",
                "test\n",
            ),
            ("skills/demo/references/example/a.txt", "ordinary"),
        ],
        &[
            "skill:statechart/scripts/**",
            "skill:statechart/scripts/run.ts",
            "skill:statechart/scripts/backends",
            "skill:statechart/scripts/test",
            "skill:statechart/scripts/test/corpus/report.md#result",
            "skill:poteto-mode/scripts/watch-pr",
            "skill:poteto-mode/scripts/watch-pr/**",
            "skill:demo/references/example",
            "skill:demo/references/example/a.txt",
        ],
    );
    let expected = sha(&format!(
        "backends/a.ts {}\nrun.ts {}\ntest/corpus/report.md {}",
        file_hash("backend\n"),
        file_hash("run\r\n"),
        file_hash("## Result\nReport.")
    ));
    assert_eq!(
        got["skill:statechart/scripts/**"], expected,
        "directory hash uses sorted relative/path sha256 lines"
    );
    assert_eq!(
        got["skill:poteto-mode/scripts/watch-pr/**"],
        sha(&format!(
            "main.ts {}\ntests/check.ts {}",
            file_hash("watch\n"),
            file_hash("test\n")
        ))
    );
}

#[test]
fn fixture_rule_slug_and_duplicates() {
    expect_units("slugs", &[("skills/demo/references/rule.md",
        "## `Keep_it` **safe** [Here](https://invalid.example/hidden-target)\nRule.\n\n## Keepit safe Here\nRepeated.\n\n### More_words *now*\nDetail.")],
        &["skill:demo/references/rule.md", "skill:demo/references/rule.md#keepit-safe-here", "skill:demo/references/rule.md#morewords-now"]);
}

#[test]
fn fixture_markdown_only_entry_is_refused() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.entry.code = vec!["engine/pstack/skills/demo/SKILL.md".into()];
    fixture.save_map();
    finding(&fixture.check(), &[ROW]);
    fixture.entry.state = "skill".into();
    fixture.save_map();
    finding(&fixture.check(), &[ROW]);
    fixture.entry.tests[0].function = "tests/pstack_skills.rs::loads_demo_skill".into();
    fixture.save_map();
    fixture.clean();
    put(&fixture.repo, "tests/pstack_skills.rs", "#[test]\nfn loads_demo_skill() { let skill = \"engine/pstack/skills/unrelated/SKILL.md\"; assert!(std::path::Path::new(skill).is_file()); }\n");
    finding(&fixture.check(), &[ROW]);
}

#[test]
fn fixture_missing_test_function_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.entry.tests[0].function = "tests/fixture_gate.rs::missing_guard_test".into();
    fixture.save_map();
    finding(&fixture.check(), &["missing_guard_test"]);
    fixture.entry.tests[0].function = "tools/test_fixture_gate.py::test_enforces_demo".into();
    fixture.save_map();
    fixture.clean();
    fixture.entry.tests[0].function = "tools/test_fixture_gate.py::test_missing_guard_test".into();
    fixture.save_map();
    finding(&fixture.check(), &["test_missing_guard_test"]);
}

#[test]
fn fixture_missing_code_path_or_symbol_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    for code in [
        "src/absent_gate.rs",
        "src/fixture_gate.rs::missing_gate_symbol",
    ] {
        fixture.entry.code = vec![code.into()];
        fixture.save_map();
        finding(&fixture.check(), &[ROW, code.split("::").last().unwrap()]);
    }
    fixture.entry.code.clear();
    fixture.save_map();
    finding(&fixture.check(), &[ROW]);
    fixture.entry = Entry::baseline();
    fixture.entry.tests.clear();
    fixture.save_map();
    finding(&fixture.check(), &[ROW]);
}

#[test]
fn fixture_deviation_without_evidence_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.set_row_id(FULL_DEVIATION_ROW);
    fixture.entry.state = "deviation".into();
    fixture.entry.code.clear();
    fixture.entry.tests.clear();
    let evidence = vec!["docs/fixture-evidence.md".into()];
    fixture.entry.deviation = Some((
        "Deliberate fixture difference".into(),
        evidence.clone(),
        "R13".into(),
    ));
    fixture.save_map();
    fixture.clean();
    for (reason, paths) in [
        ("", evidence.clone()),
        ("   ", evidence),
        ("Deliberate fixture difference", vec![]),
        (
            "Deliberate fixture difference",
            vec!["docs/absent-evidence.md".into()],
        ),
    ] {
        fixture.entry.deviation = Some((reason.into(), paths, "R13".into()));
        fixture.save_map();
        finding(&fixture.check(), &[FULL_DEVIATION_ROW, "deviation"]);
    }
    fixture.entry = Entry::baseline();
    fixture.entry.id = FULL_DEVIATION_ROW.into();
    fixture.set_row_id(PARTIAL_DEVIATION_ROW);
    fixture.entry.deviation = Some(("Partial difference".into(), vec![], "R13".into()));
    fixture.save_map();
    finding(&fixture.check(), &[PARTIAL_DEVIATION_ROW, "deviation"]);
}

#[test]
fn fixture_deviation_without_approved_ruling_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.set_row_id(FULL_DEVIATION_ROW);
    fixture.entry.state = "deviation".into();
    fixture.entry.code.clear();
    fixture.entry.tests.clear();
    fixture.entry.deviation = Some((
        "Deliberate fixture difference".into(),
        vec!["docs/fixture-evidence.md".into()],
        "R999".into(),
    ));
    fixture.save_map();
    finding(&fixture.check(), &[FULL_DEVIATION_ROW, "R999"]);
    fixture.entry.deviation.as_mut().unwrap().2 = "R13".into();
    fixture.save_map();
    fixture.clean();
}

#[test]
fn fixture_version_mismatch_plugin_json_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    let changed = r#"{"name":"fixture","version":"0.0.0"}"#;
    put(&fixture.root, "plugin.json", changed);
    fixture.crosswalk.get_mut("package:plugin.json").unwrap().1 = file_hash(changed);
    fixture.save_map();
    fixture.refresh_source();
    finding(&fixture.check(), &["plugin.json"]);
    put(&fixture.root, "plugin.json", BASE_FILES[3].1);
    fixture.crosswalk.get_mut("package:plugin.json").unwrap().1 = file_hash(BASE_FILES[3].1);
    fixture.save_map();
    fixture.refresh_source();
    fixture.clean();
    let path = fixture.maps.join("pstack-drift-guard.toml");
    let map = fs::read_to_string(&path)
        .unwrap()
        .replace("pstack_version = \"0.15.48\"", "pstack_version = \"0.0.0\"");
    fs::write(path, map).unwrap();
    finding(&fixture.check(), &["pstack-drift-guard.toml"]);
    fixture.save_map();
    let source = fixture.root.join("SOURCE.json");
    let text = fs::read_to_string(&source)
        .unwrap()
        .replace("\"version\":\"0.15.48\"", "\"version\":\"0.0.0\"");
    fs::write(source, text).unwrap();
    finding(&fixture.check(), &["SOURCE.json"]);
}

#[test]
fn fixture_version_mismatch_cursor_manifest_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    let changed = r#"{"name":"fixture","version":"0.0.0"}"#;
    put(&fixture.root, ".cursor-plugin/plugin.json", changed);
    fixture
        .crosswalk
        .get_mut("package:.cursor-plugin/plugin.json")
        .unwrap()
        .1 = file_hash(changed);
    fixture.save_map();
    fixture.refresh_source();
    finding(&fixture.check(), &[".cursor-plugin/plugin.json"]);
}

#[test]
fn fixture_vendored_file_hash_and_license_checked() {
    let fixture = Fixture::new();
    fixture.clean();
    let source = fixture.root.join("SOURCE.json");
    let original = fs::read_to_string(&source).unwrap();
    fs::write(
        &source,
        original.replace(&file_hash(SKILL), &"0".repeat(64)),
    )
    .unwrap();
    finding(&fixture.check(), &["skills/demo/SKILL.md"]);
    fs::write(source, original).unwrap();
    fixture.clean();
    put(
        &fixture.root,
        "skills/demo/SKILL.md",
        &SKILL.replace('\n', "\r\n"),
    );
    finding(&fixture.check(), &["skills/demo/SKILL.md"]);
    put(&fixture.root, "skills/demo/SKILL.md", SKILL);
    fixture.clean();
    put(
        &fixture.repo,
        "licenses/pstack-MIT.txt",
        "A different license\n",
    );
    finding(&fixture.check(), &["LICENSE"]);
}

#[test]
fn fixture_changed_unit_text_marks_rows_stale() {
    let mut fixture = Fixture::new();
    fixture
        .crosswalk
        .get_mut("skill:demo")
        .unwrap()
        .0
        .push("PK-10".into());
    fixture.save_map();
    let mut extra = Entry::baseline();
    extra.id = "PK-10".into();
    extra.module = "second-owner".into();
    put(&fixture.maps, "second-owner.toml", &extra.toml());
    fixture.clean();
    put(
        &fixture.root,
        "skills/demo/SKILL.md",
        "# Demo\nA changed rule.",
    );
    fixture.refresh_source();
    finding(&fixture.check(), &["skill:demo", "stale", ROW, "PK-10"]);
}

#[test]
fn fixture_entry_in_wrong_fragment_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.entry.module = "wrong-owner".into();
    fixture.save_map();
    finding(&fixture.check(), &[ROW, "pstack-drift-guard.toml"]);
    fixture.entry = Entry::baseline();
    fixture.save_map();
    fixture.clean();
    let mut duplicate = fixture.entry.clone();
    duplicate.module = "other-owner".into();
    put(&fixture.maps, "other-owner.toml", &duplicate.toml());
    finding(&fixture.check(), &[ROW]);
}

#[test]
fn fixture_unit_without_row_or_unknown_row_fails() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.crosswalk.get_mut("skill:demo").unwrap().0.clear();
    fixture.save_map();
    finding(&fixture.check(), &["skill:demo"]);
    fixture.crosswalk.get_mut("skill:demo").unwrap().0 = vec!["NOT-A-MATRIX-ROW".into()];
    fixture.save_map();
    finding(&fixture.check(), &["NOT-A-MATRIX-ROW"]);
    fixture.crosswalk.get_mut("skill:demo").unwrap().0 = vec![ROW.into(), "PL-005".into()];
    fixture.save_map();
    let evidence = fixture.evidence(&["windows", "linux"]);
    let _env = EvidenceEnv::set(&evidence);
    finding(&fixture.release(), &["PL-005"]);
}

#[test]
fn fixture_entry_whose_units_are_gone_fails_as_orphaned() {
    let mut fixture = Fixture::new();
    fixture.clean();
    for (rows, _) in fixture.crosswalk.values_mut() {
        *rows = vec!["PK-10".into()];
    }
    fixture.save_map();
    finding(&fixture.check(), &[ROW, "orphaned entry"]);
}

#[test]
fn fixture_mechanism_needs_beta1_red_test() {
    let mut fixture = Fixture::new();
    fixture.clean();
    for state in ["mechanism", "skill"] {
        for (today, adds_change, accepted) in [
            ("partial", false, false),
            ("absent", false, false),
            ("mechanism", true, false),
            ("mechanism", false, true),
        ] {
            fixture.entry = Entry::baseline();
            fixture.entry.state = state.into();
            fixture.entry.today = today.into();
            fixture.entry.adds_change = adds_change;
            fixture.entry.tests[0].first = "pre-existing".into();
            fixture.save_map();
            if accepted {
                fixture.clean();
            } else {
                finding(&fixture.check(), &[ROW]);
                fixture.entry.tests.push(TestRef {
                    function: NAMED_TEST.into(),
                    first: "beta1-red".into(),
                    platforms: None,
                });
                fixture.save_map();
                fixture.clean();
            }
        }
    }
}

#[test]
fn fixture_windows_platform_scope_requires_matching_evidence() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.entry.tests[0].platforms = Some(vec!["windows".into()]);
    fixture.save_map();
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "explicit Windows scope");
    let valid = fs::read_to_string(&evidence).unwrap();
    fs::write(
        &evidence,
        format!(
            "{}{}",
            valid.replace("windows", "linux"),
            valid.replace(NAMED_TEST, "tests/fixture_gate.rs::unrelated_test")
        ),
    )
    .unwrap();
    finding(&fixture.release(), &["enforces_demo", "windows"]);
    fs::write(&evidence, &valid).unwrap();
    assert_clean(&fixture.release(), "exact Windows record restored");
}

#[test]
fn fixture_planned_entry_fails_release_mode() {
    let mut fixture = Fixture::new();
    fixture.clean();
    fixture.entry.state = "planned".into();
    fixture.save_map();
    fixture.clean();
    let code = fixture.entry.code.clone();
    fixture.entry.code.clear();
    fixture.save_map();
    finding(&fixture.check(), &[ROW]);
    fixture.entry.code = code;
    let tests = fixture.entry.tests.clone();
    fixture.entry.tests.clear();
    fixture.save_map();
    finding(&fixture.check(), &[ROW]);
    fixture.entry.tests = tests;
    fixture.save_map();
    fixture.clean();
    let evidence = fixture.evidence(&["windows", "linux"]);
    let _env = EvidenceEnv::set(&evidence);
    finding(&fixture.release(), &[ROW, "planned"]);
    fixture.entry.state = "mechanism".into();
    fixture.save_map();
    fixture.evidence(&["windows", "linux"]);
    assert_clean(&fixture.release(), "implemented entry with evidence");
    let readiness = fixture.repo.join("docs/release-readiness-3.0.0.md");
    let valid = fs::read_to_string(&readiness).unwrap();
    fs::write(
        &readiness,
        valid.replace(NAMED_TEST, "tests/fixture_gate.rs::different_test"),
    )
    .unwrap();
    finding(&fixture.release(), &["enforces_demo"]);
    fs::write(
        &readiness,
        format!(
            "{}\n`{NAMED_TEST}` failed elsewhere.\n",
            valid.replace(NAMED_TEST, "tests/fixture_gate.rs::different_test")
        ),
    )
    .unwrap();
    finding(&fixture.release(), &["enforces_demo"]);
    fs::write(
        &readiness,
        valid.replace(
            "assertion `demo_is_enforced` failed",
            "error[E0425]: cannot find function",
        ),
    )
    .unwrap();
    finding(&fixture.release(), &["enforces_demo"]);
    fs::write(&readiness, &valid).unwrap();
    fixture.set_row_id(PARTIAL_DEVIATION_ROW);
    fixture.entry.deviation = Some((
        "Deliberate fixture difference".into(),
        vec!["docs/fixture-evidence.md".into()],
        "R13".into(),
    ));
    fixture.save_map();
    fixture.clean();
    finding(&fixture.release(), &[PARTIAL_DEVIATION_ROW]);
    fs::write(
        &readiness,
        format!("{valid}\n{PARTIAL_DEVIATION_ROW}: Deliberate fixture difference; R13.\n"),
    )
    .unwrap();
    fixture.evidence(&["windows", "linux"]);
    assert_clean(
        &fixture.release(),
        "partial deviation listed with its reason and ruling",
    );
    for incomplete in [
        format!("{valid}\n{PARTIAL_DEVIATION_ROW}: R13.\n"),
        format!("{valid}\n{PARTIAL_DEVIATION_ROW}: Deliberate fixture difference.\n"),
        format!("## Other section\n{PARTIAL_DEVIATION_ROW}: Deliberate fixture difference; R13.\n\n{valid}"),
    ] {
        fs::write(&readiness, incomplete).unwrap();
        finding(&fixture.release(), &[PARTIAL_DEVIATION_ROW]);
    }
}

#[test]
fn fixture_real_root_absent_fails_never_skips() {
    let tmp = tempfile::tempdir().unwrap();
    let missing = tmp.path().join("absent-pstack");
    let result = guard::require_root(&missing);
    assert!(
        result.is_err(),
        "missing tree must fail, never silently skip: {}",
        missing.display()
    );
    fs::create_dir(&missing).unwrap();
    assert!(
        guard::require_root(&missing).is_ok(),
        "an existing tree is a usable root"
    );
}

fn frozen_units() -> BTreeSet<String> {
    let path = repo().join("tests/fixtures/pstack_drift/units-0.15.48.txt");
    let text = fs::read_to_string(&path);
    assert!(
        text.is_ok(),
        "required independent Appendix A fixture {}: {:?}",
        path.display(),
        text.as_ref().err()
    );
    let text = text.unwrap();
    let lines: Vec<_> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert_eq!(
        lines.len(),
        809,
        "{} must contain exactly 809 non-empty unit lines",
        path.display()
    );
    assert!(
        lines
            .iter()
            .all(|line| *line == line.trim() && !line.contains('\\')),
        "fixture contains non-unit whitespace or Windows separators"
    );
    let unique: BTreeSet<_> = lines.into_iter().map(str::to_owned).collect();
    assert_eq!(
        unique.len(),
        809,
        "Appendix A fixture must have no duplicate ids"
    );
    unique
}

#[test]
fn fixture_units_fixture_has_809_unique_lines() {
    frozen_units();
}

#[test]
fn fixture_map_parser_subset() {
    let valid = r#"
# A hash inside a string is not a comment.
pstack_version = "0.15.48"
rulings = ["R13", "R14"] # outside comment
[units]
"skill:demo#scope" = { rows = ["XC-02", "PK-10"], sha256 = "abc#def" }
[[entry]]
id = "XC-02"
module = "pstack-drift-guard"
today = "partial"
state = "mechanism"
adds_change = true
code = ["src/demo.rs::guard", "src/other.rs"]
tests = [
  { fn = "tests/demo.rs::first", first = "beta1-red", platforms = ["windows", "linux"] }, # first
  { fn = "tools/test_demo.py::test_second", first = "pre-existing" },
]
deviation = { reason = "Keep \"quoted\" text # literally", evidence = ["docs/proof.md"], ruling = "R13" }
[[entry]]
id = "PK-10"
module = "pstack-drift-guard"
state = "planned"
code = []
tests = []
"#;
    let parsed = guard::parse_map(valid);
    assert!(
        parsed.is_ok(),
        "supported TOML subset: {:?}",
        parsed.as_ref().err()
    );
    for broken in [
        "pstack_version = \"unterminated",
        "rulings = [\"R13\"",
        "[units\n",
        "[[entry]\n",
        "[units]\n\"skill:demo\" = { rows = [\"XC-02\"]",
        "[[entry]]\ntests = [\n { fn = \"tests/demo.rs::first\", first = \"beta1-red\" },\n",
    ] {
        assert!(
            guard::parse_map(broken).is_err(),
            "unterminated input must return Err: {broken:?}"
        );
    }
    let fixture = Fixture::new();
    fixture.clean();
    let map = fixture.maps.join("pstack-drift-guard.toml");
    let text = fs::read_to_string(&map).unwrap();
    fs::write(
        &map,
        text.replace(
            NAMED_TEST,
            "tests/fixture_gate.rs::parser_must_keep_this_name",
        ),
    )
    .unwrap();
    finding(&fixture.check(), &["parser_must_keep_this_name"]);
}

fn real_root(repo: &Path) -> PathBuf {
    let root = repo.join("third_party/pstack");
    guard::require_root(&root).unwrap_or_else(|error| panic!("{error}"));
    root
}

fn real_tree_check(repo: &Path) {
    let root = real_root(repo);
    assert_clean(
        &guard::check_tree(&root, &repo.join("engine/pstack-map"), repo),
        "real vendored tree",
    );
}

#[test]
#[ignore]
fn real_tree_every_unit_has_entry() {
    real_tree_check(&repo());
}

#[test]
#[ignore]
fn real_tree_enumeration_matches_fixture() {
    let root = real_root(&repo());
    let expected = frozen_units();
    let actual: BTreeSet<_> = units(&root).into_keys().collect();
    let missing: Vec<_> = expected.difference(&actual).collect();
    let extra: Vec<_> = actual.difference(&expected).collect();
    assert!(
        missing.is_empty() && extra.is_empty(),
        "enumeration differs from Appendix A\nmissing ({}): {missing:#?}\nextra ({}): {extra:#?}",
        missing.len(),
        extra.len()
    );
}

#[test]
#[ignore]
fn real_tree_deviation_entries_have_reason_and_evidence() {
    real_tree_check(&repo());
}

#[test]
#[ignore]
fn real_tree_versions_and_hashes_match() {
    real_tree_check(&repo());
}

#[test]
#[ignore]
fn real_tree_unit_hashes_current() {
    real_tree_check(&repo());
}

#[test]
#[ignore]
fn real_tree_emit_unit_hashes() {
    let root = real_root(&repo());
    let destination = env::var_os("AXIOM_PSTACK_EMIT").map(PathBuf::from);
    check_unit_hash_emission(&root, destination.as_deref());
}

fn check_unit_hash_emission(root: &Path, destination: Option<&Path>) {
    let text = guard::emit_hashes(root);
    let expected = units(root);
    let mut emitted = BTreeMap::new();
    for line in text.lines() {
        let (id, hash) = line
            .split_once('\t')
            .expect("emit_hashes line must be unit<TAB>sha256");
        assert!(!hash.contains('\t'), "extra column in {line:?}");
        assert!(
            emitted.insert(id.to_owned(), hash.to_owned()).is_none(),
            "duplicate emitted id {id}"
        );
    }
    assert!(!expected.is_empty(), "real tree must have units");
    assert_eq!(
        emitted, expected,
        "emit_hashes must include exactly the current units and their hashes"
    );
    if let Some(destination) = destination {
        fs::write(destination, text).expect("write AXIOM_PSTACK_EMIT output");
    }
}

fn real_release_check(repo: &Path) {
    let root = real_root(repo);
    let _lock = RELEASE_ENV.lock().unwrap_or_else(|e| e.into_inner());
    assert_clean(
        &guard::check_release(&root, &repo.join("engine/pstack-map"), repo),
        "release checks 9 through 12",
    );
}

#[test]
#[ignore]
fn release_every_unit_has_mechanism_or_deviation() {
    real_release_check(&repo());
}

#[test]
#[ignore]
fn release_named_tests_ran_green_on_each_platform() {
    real_release_check(&repo());
}

#[test]
#[ignore]
fn release_fail_first_evidence_listed() {
    real_release_check(&repo());
}

#[test]
#[ignore]
fn release_pstack_adoption_lists_deviations() {
    real_release_check(&repo());
}

#[test]
fn fixture_upstream_equal_older_numeric_and_invalid() {
    for upstream in ["0.15.48", "0.15.9"] {
        assert!(
            guard::upstream_check(VERSION, &format!("{{\"version\":\"{upstream}\"}}")).is_ok(),
            "upstream equal or older must pass: {upstream}"
        );
    }
    for payload in ["{}", "[]", "not json", "{\"version\":\"0.15.bad\"}"] {
        assert!(
            guard::upstream_check(VERSION, payload).is_err(),
            "invalid upstream must fail: {payload}"
        );
    }
    assert!(
        guard::upstream_check("bad", "{\"version\":\"0.15.48\"}").is_err(),
        "invalid local version must fail"
    );
}

#[test]
fn fixture_upstream_newer_fails_with_message() {
    assert_eq!(
        guard::upstream_check(VERSION, "{\"version\":\"0.15.100\"}").unwrap_err(),
        "Pstack 0.15.100 released: re-vendor and re-map",
        "newer upstream must name remediation"
    );
}

fn pin_config(pin: &str) -> serde_json::Map<String, serde_json::Value> {
    let text = format!("pstack_version = \"{VERSION}\"\nrulings = [\"R13\", \"AM-2026-12-01-235\"]\n{pin}\n");
    guard::parse_map(&text).unwrap().metadata
}

#[test]
fn fixture_upstream_newer_is_pinned_only_by_a_named_ruling() {
    let upstream = "{\"version\":\"0.15.49\"}";
    let pinned = "upstream_pin = { version = \"0.15.49\", ruling = \"AM-2026-12-01-235\" }";
    assert_eq!(
        guard::upstream_status(&pin_config(pinned), upstream),
        Ok("Pstack 0.15.48 pinned behind upstream 0.15.49 by ruling AM-2026-12-01-235".to_owned()),
        "a newer upstream pinned by a ruling the config names reports the pin"
    );
    for (pin, why) in [
        ("", "no pin"),
        ("upstream_pin = { version = \"0.15.49\", ruling = \"\" }", "a pin without a ruling"),
        ("upstream_pin = { version = \"0.15.49\", ruling = \"AM-2026-12-01-999\" }", "a ruling the config does not name"),
        ("upstream_pin = { version = \"0.15.49\" }", "a pin missing its ruling"),
    ] {
        assert_eq!(
            guard::upstream_status(&pin_config(pin), upstream),
            Err("Pstack 0.15.49 released: re-vendor and re-map".to_owned()),
            "{why} must stay red"
        );
    }
    assert_eq!(
        guard::upstream_status(&pin_config(pinned), "{\"version\":\"0.15.50\"}"),
        Err("Pstack 0.15.50 released: re-vendor and re-map".to_owned()),
        "a pin covers only the upstream version it names"
    );
    assert!(
        guard::upstream_status(&pin_config("upstream_pin = { version = \"0.15.48\", ruling = \"AM-2026-12-01-235\" }"), "{\"version\":\"0.15.48\"}")
            .is_err_and(|e| e.contains("stale upstream_pin")),
        "a pin that no longer points ahead of the vendored version must be removed"
    );
}

#[test]
fn real_drift_guard_reports_the_ruled_pin_for_upstream_0_15_51() {
    let text = fs::read_to_string(repo().join("engine/pstack-map/pstack-drift-guard.toml")).unwrap();
    let map = guard::parse_map(&text).unwrap();
    assert_eq!(
        guard::upstream_status(&map.metadata, "{\"version\":\"0.15.51\"}"),
        Ok("Pstack 0.15.48 pinned behind upstream 0.15.51 by ruling AM-2026-12-05-338".to_owned()),
        "3.0 stays on 0.15.48 behind upstream 0.15.51 by AM-2026-12-05-338"
    );
}

#[test]
fn fixture_continuation_paragraphs_and_label_underscores() {
    expect_units("continuation", &[
        ("skills/poteto-mode/playbooks/demo.md", "# Demo\nLead.\n\n1. First.\n\n   Still step one.\n\n   ```text\n   7. Still step one.\n   ```\n\n2. Next.\n\nReal note."),
        ("skills/poteto-mode/SKILL.md", "# Mode\n\n## Subagents\n**Use `subagent_type: poteto-agent` for every task:** Rule."),
    ], &["playbook:demo", "playbook:demo#1", "playbook:demo#2", "playbook:demo#note-1", "skill:poteto-mode", "skill:poteto-mode#subagents", "skill:poteto-mode#subagents.use-subagent-type-poteto-agent"]);
}

#[test]
fn fixture_release_rejects_wrong_commit_and_dirty_tree() {
    let fixture = Fixture::new();
    let evidence = fixture.evidence(&["windows", "linux"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "current release tree");
    let valid = fs::read_to_string(&evidence).unwrap();
    let wrong = valid
        .lines()
        .map(|line| {
            let mut value: serde_json::Value = serde_json::from_str(line).unwrap();
            value["commit"] = serde_json::json!("0000000000000000000000000000000000000000");
            value.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    fs::write(&evidence, wrong).unwrap();
    finding(&fixture.release(), &["enforces_demo", "exact-tree"]);
    fs::write(&evidence, valid).unwrap();
    put(
        &fixture.repo,
        "src/fixture_gate.rs",
        "pub fn enforce_pstack() { let changed = true; }\n",
    );
    finding(&fixture.release(), &["dirty"]);
}

#[test]
fn fixture_release_latest_result_and_no_skips() {
    let fixture = Fixture::new();
    let evidence = fixture.evidence(&["windows"]);
    let _env = EvidenceEnv::set(&evidence);
    assert_clean(&fixture.release(), "current green evidence");
    let valid = fs::read_to_string(&evidence).unwrap();
    let mut failed: serde_json::Value =
        serde_json::from_str(valid.lines().last().unwrap()).unwrap();
    failed["status"] = serde_json::json!("failed");
    failed["exit_code"] = serde_json::json!(1);
    fs::write(&evidence, format!("{valid}{}\n", failed)).unwrap();
    finding(&fixture.release(), &["enforces_demo", "windows"]);
    failed["status"] = serde_json::json!("green");
    failed["exit_code"] = serde_json::json!(0);
    failed["skipped"] = serde_json::json!(1);
    fs::write(&evidence, format!("{valid}{}\n", failed)).unwrap();
    finding(&fixture.release(), &["enforces_demo", "windows"]);
}

#[test]
fn fixture_pm42_requires_sha_linked_rust_ports() {
    let mut fixture = Fixture::new();
    fixture
        .crosswalk
        .get_mut("skill:demo")
        .unwrap()
        .0
        .push("PM-42".into());
    fixture.save_map();
    finding(&fixture.check(), &["PM-42", "cli.test.ts"]);
    let sources = [
        "watch-pr/cli.test.ts",
        "watch-pr/github.test.ts",
        "watch-pr/policy.test.ts",
    ];
    for source in sources {
        let path = format!("skills/poteto-mode/scripts/{source}");
        put(&fixture.root, &path, "upstream test source\n");
    }
    let mut text = fs::read_to_string(fixture.maps.join("pstack-drift-guard.toml")).unwrap();
    for source in sources {
        let path = format!("skills/poteto-mode/scripts/{source}");
        text.push_str(&format!(
            "\n[[rust_port]]\nupstream = {}\nsha256 = {}\nport = {}\nstate = \"ported\"\n",
            quoted(&path),
            quoted(&sha("upstream test source\n")),
            quoted(NAMED_TEST)
        ));
    }
    put(&fixture.maps, "pstack-drift-guard.toml", &text);
    let upstream = "skills/poteto-mode/scripts/watch-pr/cli.test.ts";
    put(&fixture.root, upstream, "changed upstream test\n");
    finding(&fixture.check(), &["stale", upstream]);
}

#[test]
fn fixture_malformed_map_values_fail_closed() {
    let fixture = Fixture::new();
    fixture.clean();
    let path = fixture.maps.join("pstack-drift-guard.toml");
    let valid = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        valid.replace(
            "code = [\"src/fixture_gate.rs::enforce_pstack\"]",
            "code = [\"src/fixture_gate.rs::enforce_pstack\", true]",
        ),
    )
    .unwrap();
    finding(&fixture.check(), &[ROW, "code"]);
    fs::write(
        &path,
        valid.replace("adds_change = true", "adds_change = \"true\""),
    )
    .unwrap();
    finding(&fixture.check(), &[ROW, "adds_change"]);
}

#[test]
fn fixture_external_skills_require_named_row_links() {
    let mut fixture = Fixture::new();
    fixture
        .crosswalk
        .get_mut("skill:demo")
        .unwrap()
        .0
        .push("PK-07".into());
    fixture.save_map();
    finding(&fixture.check(), &["PK-07", "deslop"]);
    let path = fixture.maps.join("pstack-drift-guard.toml");
    let original = fs::read_to_string(&path).unwrap();
    let external = "\n[external]\ndeslop = [\"PM-12\"]\ncontrol-cli = [\"PM-14\"]\ncontrol-ui = [\"PM-14\"]\ncreate-skill = [\"PL-001\"]\nautopilot = [\"PL-024\"]\n";
    fs::write(&path, format!("{original}{external}")).unwrap();
    fixture.clean();
    fs::write(
        &path,
        format!(
            "{original}{}",
            external.replace("[\"PM-12\"]", "[\"NOT-A-ROW\"]")
        ),
    )
    .unwrap();
    finding(&fixture.check(), &["PK-07", "deslop"]);
}

#[test]
fn fixture_duplicate_heading_text_changes_its_hash() {
    let (_tmp, root) = tree(
        "duplicate-heading-hash",
        &[(
            "skills/demo/references/rule.md",
            "## Rule\nFirst.\n\n## Rule\nSecond.",
        )],
    );
    let before = units(&root);
    put(
        &root,
        "skills/demo/references/rule.md",
        "## Rule\nFirst.\n\n## Rule\nChanged.",
    );
    let after = units(&root);
    assert_ne!(
        before["skill:demo/references/rule.md#rule"], after["skill:demo/references/rule.md#rule"],
        "repeated section text must remain guarded"
    );
}

#[test]
fn fixture_machine_fragment_809_crosswalk_and_amendments() {
    let text = fs::read_to_string(repo().join("engine/pstack-map/pstack-drift-guard.toml"));
    assert!(text.is_ok(), "the module must ship its own machine map");
    let map = guard::parse_map(&text.unwrap()).unwrap();
    assert_eq!(
        map.units.keys().cloned().collect::<BTreeSet<_>>(),
        frozen_units(),
        "machine map must cover the frozen Appendix A"
    );
    assert_eq!(map.metadata["pstack_version"], VERSION);
    for (unit, required) in [
        (
            "skill:poteto-mode#subagents.defaults-for-every-task-call",
            vec!["GD-85"],
        ),
        (
            "skill:poteto-mode#subagents.match-the-model-to-the",
            vec!["GD-85"],
        ),
        (
            "skill:setup-pstack#1-detect-available-models",
            vec!["GD-85"],
        ),
        (
            "guide:01-setup#keep-the-cost-in-check",
            vec!["GD-85", "SK-39"],
        ),
        ("skill:swarm#phase-a-frame", vec!["GD-02", "SK-39"]),
        ("skill:swarm#phase-b-fan-out", vec!["PK-06"]),
        ("playbook:bug-fix#2", vec!["SK-48", "SK-12"]),
        ("playbook:perf-issue#2", vec!["SK-48"]),
        ("playbook:hillclimb#1", vec!["SK-48"]),
        ("playbook:refactoring#1", vec!["SK-48"]),
    ] {
        let rows = map.units[unit]["rows"].as_array().unwrap();
        for row in required {
            assert!(rows.iter().any(|v| v == row), "{unit} needs {row}");
        }
    }
    for entry in &map.entries {
        assert_eq!(entry["module"], "pstack-drift-guard");
    }
    assert_eq!(
        map.entries.len(),
        19,
        "own rows plus capture-harness Keep rows"
    );
    assert_eq!(
        map.ports.len(),
        3,
        "PM-42 needs all three upstream watch-pr source hashes (check-plan.test.ts left upstream in 0.15.43)"
    );
    for port in &map.ports {
        assert_eq!(port["sha256"].as_str().unwrap().len(), 64);
    }
}

#[test]
#[ignore]
fn ci_upstream_version_is_current() {
    let text = fs::read_to_string(repo().join("engine/pstack-map/pstack-drift-guard.toml"))
        .expect("required machine map");
    let map = guard::parse_map(&text).expect("valid machine map");
    let payload = env::var("AXIOM_PSTACK_UPSTREAM_JSON").expect("CI must supply the freshly fetched upstream plugin.json as AXIOM_PSTACK_UPSTREAM_JSON; cargo never fetches");
    let result = guard::upstream_status(&map.metadata, &payload);
    assert!(result.is_ok(), "{}", result.unwrap_err());
    println!("{}", result.unwrap());
}

fn real_map(repo: &Path, fragment: &str) -> guard::Mapping {
    let text = fs::read_to_string(repo.join("engine/pstack-map").join(fragment)).unwrap();
    guard::parse_map(&text).unwrap_or_else(|error| panic!("{fragment}: {error}"))
}

fn unit_rows(map: &guard::Mapping, unit: &str) -> Vec<String> {
    map.units
        .get(unit)
        .and_then(|entry| entry["rows"].as_array())
        .unwrap_or_else(|| panic!("map has no unit {unit}"))
        .iter()
        .map(|row| row.as_str().unwrap().to_owned())
        .collect()
}

fn playbook_step(repo: &Path, playbook: &str, step: usize) -> String {
    let text = fs::read_to_string(
        real_root(repo).join(format!("skills/poteto-mode/playbooks/{playbook}.md")),
    )
    .unwrap()
    .replace("\r\n", "\n");
    let numbered = |line: &str| {
        line.split_once(". ")
            .is_some_and(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let mut lines = text.lines().skip_while(|line| !line.starts_with(&format!("{step}. ")));
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("{playbook} has no step {step}"));
    std::iter::once(first)
        .chain(lines.take_while(|line| !numbered(line) && !line.starts_with('#')))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
#[ignore]
fn real_tree_multi_phase_plan_rows_sit_on_the_steps_that_carry_them() {
    let repo = repo();
    let map = real_map(&repo, "pstack-drift-guard.toml");
    for (unit, row, playbook, step, anchor) in [
        ("playbook:multi-phase-plan#3", "PL-051", "multi-phase-plan", 3, "one section per PR"),
        ("playbook:multi-phase-plan#3", "PL-061", "multi-phase-plan", 3, "the files each may touch"),
        ("playbook:multi-phase-plan#4", "PL-055", "multi-phase-plan", 4, "unit, live, and perf boxes"),
        ("playbook:multi-phase-plan#4", "PL-058", "multi-phase-plan", 4, "waits for the operator's review"),
        ("playbook:multi-phase-plan#5", "PL-054", "multi-phase-plan", 5, "Hand back"),
        ("playbook:autopilot-full#2", "PL-062", "autopilot-full", 2, "Fix rounds stay on that base"),
        ("playbook:autopilot-full#4", "PL-064", "autopilot-full", 4, "base already has"),
    ] {
        let text = playbook_step(&repo, playbook, step);
        assert!(text.contains(anchor), "{unit} text must carry {anchor:?}: {text}");
        assert!(
            unit_rows(&map, unit).iter().any(|r| r == row),
            "{row} belongs on {unit}, whose text says {anchor:?}"
        );
    }
    for (step, gone) in [
        (3, &["PL-050", "PL-055", "PL-062"][..]),
        (4, &["PL-051", "PL-054", "PL-064"][..]),
        (5, &["PL-052"][..]),
    ] {
        let unit = format!("playbook:multi-phase-plan#{step}");
        let rows = unit_rows(&map, &unit);
        for row in gone {
            assert!(!rows.iter().any(|r| r == row), "{row} no longer sits on {unit}: {rows:?}");
        }
    }
    for (unit, row) in [
        ("skill:poteto-mode/worker.md", "PL-064"),
        ("skill:poteto-mode#subagents.defaults-for-every-task-call", "PL-050"),
        ("skill:poteto-mode#principles.guard-the-context-window", "PL-050"),
        ("skill:poteto-mode#non-negotiables", "PL-052"),
        ("skill:poteto-mode#writing-the-reply", "PL-052"),
    ] {
        assert!(unit_rows(&map, unit).iter().any(|r| r == row), "{row} is re-linked to {unit}");
    }
    let plan = fs::read_to_string(real_root(&repo).join("skills/poteto-mode/playbooks/multi-phase-plan.md")).unwrap();
    assert!(
        !plan.to_lowercase().contains("appendix") && !plan.contains("Risks"),
        "0.15.48 multi-phase-plan carries no appendices, so PL-066 has no upstream text"
    );
    let briefs = real_map(&repo, "briefs-3-1.toml");
    let pl066 = briefs
        .entries
        .iter()
        .find(|entry| entry["id"] == "PL-066")
        .expect("briefs-3-1.toml keeps PL-066");
    assert_eq!(
        pl066.get("deviation").and_then(|d| d["ruling"].as_str()),
        Some("AM-2026-11-25-193"),
        "PL-066 keeps its risks-section lint as an AM-2026-11-25-193 deviation"
    );
}

#[test]
#[ignore]
fn real_tree_opening_a_pr_title_body_unit_is_linked_to_pr_text() {
    let repo = repo();
    let root = real_root(&repo);
    let map = real_map(&repo, "pstack-drift-guard.toml");
    let text = fs::read_to_string(root.join("skills/poteto-mode/playbooks/opening-a-pr.md"))
        .unwrap()
        .replace("\r\n", "\n");
    let title = text
        .split("\n\n")
        .find(|paragraph| paragraph.starts_with("Title:"))
        .expect("opening-a-pr carries its title and body rules");
    assert_eq!(
        units(&root).get("playbook:opening-a-pr#note-2"),
        Some(&unit_hash(title)),
        "note-2 is the paragraph that starts with \"Title:\""
    );
    let rows = unit_rows(&map, "playbook:opening-a-pr#note-2");
    assert!(
        rows.iter().any(|r| r == "PL-070") && !rows.iter().any(|r| r == "PL-074"),
        "note-2 (title and body rules) is PR text PL-070, not the babysit row PL-074: {rows:?}"
    );
    for (unit, entry) in &map.units {
        if unit.starts_with("playbook:opening-a-pr#")
            && entry["rows"].as_array().unwrap().iter().any(|r| r == "PL-074")
        {
            let hash = entry["sha256"].as_str().unwrap();
            let paragraph = text.split("\n\n").find(|p| unit_hash(p) == hash);
            assert!(
                paragraph.is_some_and(|p| p.contains("babysit")),
                "{unit} carries PL-074 only if its text names babysit"
            );
        }
    }
}

#[test]
#[ignore]
fn real_tree_external_rows_also_have_a_vendored_unit() {
    let map = real_map(&repo(), "pstack-drift-guard.toml");
    let linked: BTreeSet<_> = map
        .units
        .values()
        .flat_map(|entry| entry["rows"].as_array().unwrap().iter())
        .map(|row| row.as_str().unwrap().to_owned())
        .collect();
    let missing: Vec<_> = map
        .external
        .values()
        .flat_map(|rows| rows.as_array().unwrap().iter())
        .map(|row| row.as_str().unwrap().to_owned())
        .filter(|row| !linked.contains(row))
        .collect();
    assert!(missing.is_empty(), "external rows without a vendored unit: {missing:?}");
}

#[test]
#[ignore]
fn real_tree_kept_map_arena_is_a_recorded_am193_deviation() {
    let map = real_map(&repo(), "design-arms.toml");
    let entry = map
        .entries
        .iter()
        .find(|entry| entry["id"] == "PL-156")
        .expect("design-arms.toml keeps PL-156");
    let deviation = entry.get("deviation");
    assert_eq!(
        deviation.and_then(|d| d["ruling"].as_str()),
        Some("AM-2026-11-25-193"),
        "ruling (d) keeps the map arena on architect_runners as a recorded deviation"
    );
    assert!(
        deviation
            .and_then(|d| d["evidence"].as_array())
            .is_some_and(|evidence| evidence.iter().any(|e| e
                == "tests/design_arms.rs::architect_arena_takes_architect_runners_not_arena_runners")),
        "the deviation names the architect_runners test"
    );
}

#[test]
#[ignore]
fn real_tree_bugbot_registry_names_the_vendored_version() {
    let repo = repo();
    let registry = fs::read_to_string(repo.join("engine/registry/bugbot-patterns.toml")).unwrap();
    let source = registry
        .lines()
        .find_map(|line| line.strip_prefix("source = \""))
        .and_then(|value| value.strip_suffix('"'))
        .expect("the registry names its vendored source");
    assert!(real_root(&repo).join(source).is_file(), "{source} is vendored");
    assert!(
        registry.lines().any(|line| line == format!("version = \"{VERSION}\"")),
        "the Bugbot registry is seeded from Pstack {VERSION}"
    );
}
