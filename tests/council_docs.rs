mod common;
use std::{fs, path::Path};
#[test]
fn release_and_council_documentation_match_the_contract() {
    if crate::isolated_home(concat!(module_path!(), "::", "release_and_council_documentation_match_the_contract")) { return; }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert_eq!(env!("CARGO_PKG_VERSION"), "3.0.0-beta.1");
    for path in [
        "engine/.claude-plugin/plugin.json",
        ".claude-plugin/marketplace.json",
    ] {
        assert!(fs::read_to_string(root.join(path))
            .unwrap()
            .contains("3.0.0-beta.1"));
    }
    for path in [
        "README.md",
        "README.zh-TW.md",
        "engine/research/COUNCIL.md",
        "docs/releases/2.0.1.md",
    ] {
        let text = fs::read_to_string(root.join(path)).unwrap();
        assert!(
            text.contains("AXIOM_COUNCIL_ROUNDS"),
            "{path}: round setting"
        );
    }
    let release = fs::read_to_string(root.join("docs/releases/2.0.1.md")).unwrap();
    for text in ["繁體中文", "## Install", "## Known limits"] {
        assert!(release.contains(text), "{text}");
    }
    assert!(fs::read_to_string(root.join("CHANGELOG.md"))
        .unwrap()
        .contains("## 2.0.1"));
}

fn doc_sentences(text: &str) -> Vec<&str> {
    let mut sentences = Vec::new();
    let mut start = 0;
    for (at, ch) in text.char_indices() {
        let end = at + ch.len_utf8();
        let rest = &text[end..];
        let boundary = matches!(ch, '。' | '！' | '？')
            || (matches!(ch, '.' | '!' | '?')
                && rest.chars().next().map_or(true, char::is_whitespace))
            || (ch == '\n'
                && (rest.starts_with('\n')
                    || rest.starts_with("\r\n")
                    || rest.starts_with("- ")
                    || rest.starts_with('|')));
        if boundary {
            sentences.push(&text[start..end]);
            start = end;
        }
    }
    sentences.push(&text[start..]);
    sentences
}

fn mentions(text: &str, phrase: &str) -> bool {
    text.match_indices(phrase).any(|(at, _)| {
        !phrase.is_ascii()
            || (!text[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_ascii_alphanumeric())
                && !text[at + phrase.len()..]
                    .chars()
                    .next()
                    .is_some_and(|ch| ch.is_ascii_alphanumeric()))
    })
}

#[test]
fn docs_describe_no_council_caps() {
    if crate::isolated_home(concat!(module_path!(), "::", "docs_describe_no_council_caps")) { return; }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let removed_caps = [
        "AXIOM_FABLE_CAP_USD",
        "AXIOM_ASTRA_TOKEN_CAP",
        "AXIOM_ARGON_TOKEN_CAP",
        "--fable-cap",
        "--astra-cap",
        "--argon-cap",
    ];
    let facts: &[(&str, &[&str])] = &[
        (
            "per-member accounting",
            &[
                "each member",
                "every member",
                "per-member",
                "每位成員",
                "每個成員",
                "各成員",
                "逐成員",
            ],
        ),
        (
            "member metering",
            &["metered", "metering", "計量", "用量紀錄", "記錄用量"],
        ),
        ("model", &["model", "模型"]),
        ("input tokens", &["input", "輸入"]),
        (
            "cached input",
            &["cached", "已快取", "快取命中", "快取輸入"],
        ),
        (
            "uncached input",
            &["uncached", "未快取", "非快取", "未命中快取"],
        ),
        ("output tokens", &["output", "輸出"]),
        ("USD cost", &["usd", "美元"]),
        ("unknown cost", &["unknown", "未知"]),
        (
            "no member cap cutoff",
            &[
                "never cut by a cap",
                "never cut off by a cap",
                "no caps",
                "no cap",
                "uncapped",
                "not capped",
                "不因上限",
                "不會因上限",
                "不受上限",
                "不設上限",
            ],
        ),
        (
            "authorised evidence",
            &[
                "authorised evidence",
                "authorized evidence",
                "授權證據",
                "已授權的證據",
                "獲授權的證據",
            ],
        ),
        (
            "read-only evidence",
            &[
                "evidence read-only",
                "evidence in place, read-only",
                "read-only evidence",
                "唯讀方式讀取",
                "唯讀存取",
                "唯讀讀取",
                "唯讀取用",
                "證據（唯讀）",
            ],
        ),
        (
            "member work-directory isolation",
            &[
                "never another member's work dir",
                "never read another member's work",
                "never reads another member's work",
                "not another member's work dir",
                "不得讀取其他成員",
                "不讀取其他成員",
                "不會讀取其他成員",
                "不得讀取別的成員",
            ],
        ),
        (
            "work directory boundary",
            &["work dir", "work directory", "work directories", "工作目錄"],
        ),
        (
            "Astra read-only evidence",
            &[
                "astra reads evidence read-only",
                "astra also reads evidence read-only",
                "astra reads authorised evidence read-only",
                "astra reads authorized evidence read-only",
                "astra 也以唯讀",
                "astra 亦以唯讀",
                "astra 同樣以唯讀",
                "astra 也唯讀",
            ],
        ),
    ];
    let mut violations = Vec::new();
    for path in [
        "README.md",
        "README.zh-TW.md",
        "engine/research/COUNCIL.md",
        "docs/releases/2.0.1.md",
    ] {
        let text =
            fs::read_to_string(root.join(path)).unwrap_or_else(|error| panic!("{path}: {error}"));
        for sentence in doc_sentences(&text) {
            let sentence = sentence.split_whitespace().collect::<Vec<_>>().join(" ");
            for cap in removed_caps {
                if sentence.contains(cap) && !sentence.contains("removed in 3.0.0; never enforced")
                {
                    violations.push(format!(
                        "{path}: {cap} is not in a removal sentence: {}",
                        sentence.trim()
                    ));
                }
            }
        }
        if !text.contains("AXIOM_COUNCIL_ROUNDS") {
            violations.push(format!("{path}: missing AXIOM_COUNCIL_ROUNDS"));
        }
        let lower = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_lowercase();
        for (fact, alternatives) in facts {
            if !alternatives.iter().any(|phrase| mentions(&lower, phrase)) {
                violations.push(format!("{path}: missing {fact}"));
            }
        }
    }
    assert!(violations.is_empty(), "council documentation must describe the uncapped metering and evidence contract: {}", violations.join("\n"));
}

#[test]
fn council_doc_states_robust_contract() {
    if crate::isolated_home(concat!(module_path!(), "::", "council_doc_states_robust_contract")) { return; }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let text = fs::read_to_string(root.join("engine/research/COUNCIL.md")).unwrap();
    for phrase in [
        "one repair ask in the same turn",
        ".raw.txt",
        ".repair.raw.txt",
        "degraded_members",
        "emitted once as a `member_degraded` event",
        "council-events.jsonl",
        "Anonymisation rewrites only attribution",
    ] {
        assert!(text.contains(phrase), "{phrase}");
    }
}


fn isolated_home(full_name: &str) -> bool {
    let name = full_name.split_once("::").unwrap().1;
    if std::env::var("AXIOM_RED_HOME_CHILD").as_deref() == Ok(name) {
        return false;
    }
    let home = tempfile::tempdir().unwrap();
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("AXIOM_RED_HOME_CHILD", name)
        .env("AXIOM_CLAUDE_CMD", serde_json::to_string(&crate::common::fake("fake_claude")).unwrap())
        .env("AXIOM_AGY_CMD", serde_json::to_string(&crate::common::fake("fake_member")).unwrap())
        .env("AXIOM_CODEX_CMD", serde_json::to_string(&crate::common::fake("fake_codex")).unwrap())
        .env("FAKE_CLAUDE_RECORD", home.path().join("fake-session.json"))
        .env("AXIOM_HOME", home.path())
        .env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA")
        .output().unwrap();
    assert!(output.status.success(), "isolated test {name} failed:\n{}{}",
        String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    true
}
