use crate::base::{Failure, Res};
use crate::orch::parse::{covers, parse_brief, parse_map, Brief, MatrixRow};
use crate::seams::contracts::{RowKind, TestRow, UnitId, CODEX_INPUT_LIMIT, INPUT_TOO_LARGE};
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) fn parse_matrix(
    raw_rows: Vec<String>,
    scope: &[String],
) -> Result<Vec<MatrixRow>, String> {
    let mut rows: Vec<MatrixRow> = Vec::new();
    for raw in raw_rows {
        let parts: Vec<_> = raw.splitn(5, '|').map(str::trim).collect();
        let target = parts.get(2).and_then(|s| s.split_once("::"));
        if parts.len() != 5
            || parts.iter().any(|s| s.is_empty())
            || target.is_none_or(|(f, c)| f.trim().is_empty() || c.trim().is_empty())
        {
            return Err(format!("has an incomplete TEST_MATRIX row: {raw}"));
        }
        let id = parts[0];
        let mut chars = id.chars();
        if !chars.next().is_some_and(|c| c.is_ascii_alphabetic())
            || !chars.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            return Err(format!("has an invalid TEST_MATRIX id {id}"));
        }
        if rows.iter().any(|r| r.id == id) {
            return Err(format!("has a duplicate TEST_MATRIX id {id}"));
        }
        let kind = parts[1];
        if !["behaviour", "edge", "failure"].contains(&kind) && RowKind::parse(kind).is_none() {
            return Err(format!("has an unknown TEST_MATRIX kind {kind}"));
        }
        let (file, case) = target.unwrap();
        let (file, case) = (file.trim(), case.trim());
        if !covers(scope, file) {
            return Err(format!("has a TEST_MATRIX test outside SCOPE: {file}"));
        }
        rows.push(MatrixRow {
            id: id.into(),
            kind: kind.into(),
            file: file.into(),
            case: case.into(),
            assertion: parts[3].into(),
            command: parts[4].into(),
        });
    }
    Ok(rows)
}
pub fn check_brief(store: &Path, module: &str, text: &str) -> Res<()> {
    let chars = text.chars().count();
    if chars > CODEX_INPUT_LIMIT {
        return Err(Failure::new(
            INPUT_TOO_LARGE,
            format!("brief has {chars} characters (limit {CODEX_INPUT_LIMIT})"),
        ));
    }
    let map_path = store.join("modules.md");
    let map_text = match std::fs::read_to_string(&map_path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Failure::new("io", format!("{}: {e}", map_path.display()))),
    };
    let incomplete =
        |section: &str| Failure::new("brief_incomplete", format!("module {module}: {section}"));
    let map = parse_map(&map_text).map_err(|e| incomplete(&format!("invalid module map: {e}")))?;
    let Some(entry) = map.modules.iter().find(|entry| entry.id == module) else {
        return Ok(());
    };
    if entry.serves.is_empty() && !store.join("astra/plan-final.md").is_file() {
        return Ok(());
    }
    let brief = parse_brief(text).map_err(|e| incomplete(&e))?;
    if brief.contract.is_empty() {
        return Err(incomplete("missing CONTRACT"));
    }
    let before_context = text
        .lines()
        .take_while(|line| field(line, "CONTEXT").is_none())
        .collect::<Vec<_>>();
    let serves = before_context
        .iter()
        .find_map(|line| field(line, "SERVES"))
        .unwrap_or("");
    if !serves
        .split_whitespace()
        .any(|id| entry.serves.iter().any(|item| item == id))
    {
        return Err(incomplete(
            "SERVES must name a plan item owned by the module",
        ));
    }
    if !brief.contract.iter().any(|line| {
        ["fn ", "struct ", "enum ", "type ", "schema ", "trait "]
            .iter()
            .any(|shape| line.contains(shape))
    }) {
        return Err(incomplete("CONTRACT must name a data shape"));
    }
    let context = brief.context.as_deref().unwrap_or("");
    if let Some(block) = super::restore::contract_block(&map_text, module) {
        let digest = crate::seams::sha256_hex(map_text.as_bytes());
        let reference = context.lines().any(|line| {
            line.contains("CONTRACT_BUDGET")
                && line.contains(&digest)
                && line.contains(map_path.to_string_lossy().as_ref())
        });
        for amendment in block.lines().filter_map(|line| field(line, "AMENDMENT")) {
            if !reference
                && !text
                    .lines()
                    .any(|line| field(line.trim(), "AMENDMENT") == Some(amendment))
            {
                return Err(incomplete(&format!("missing AMENDMENT {amendment}")));
            }
        }
    }
    for (key, items) in [
        ("PATHS", &entry.paths),
        ("FILE_MAP", &entry.paths),
        ("INTERFACES", &entry.depends),
    ] {
        if items.is_empty() {
            continue;
        }
        let values = context
            .lines()
            .find_map(|line| field(line.trim(), key))
            .unwrap_or("");
        if let Some(missing) = items
            .iter()
            .find(|item| !values.split_whitespace().any(|word| word == *item))
        {
            return Err(incomplete(&format!("{key} is missing {missing}")));
        }
    }
    if !context
        .lines()
        .any(|line| field(line.trim(), "GRAPH_PACKET").is_some_and(|value| !value.is_empty()))
    {
        return Err(incomplete("missing GRAPH_PACKET"));
    }
    let commands =
        portable_steps(&brief.verify).map_err(|e| incomplete(&format!("VERIFY: {}", e.message)))?;
    if !brief.test_matrix.iter().any(|row| {
        let expected = portable_steps(&row.command).ok();
        expected.is_some_and(|expected| expected.len() == 1 && commands.contains(&expected[0]))
            && commands.iter().any(|step| runs_test(step, &row.file))
    }) {
        return Err(incomplete(
            "VERIFY must run a TEST_MATRIX test file in SCOPE",
        ));
    }
    if before_context
        .iter()
        .any(|line| field(line, "PLAYBOOK") == Some("bug_fix"))
        && !brief.test_matrix.iter().any(|row| row.kind == "repro")
    {
        return Err(incomplete("bug_fix requires a repro TEST_MATRIX row"));
    }
    Ok(())
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(key)?;
    if let Some(rest) = rest.strip_prefix(':') {
        Some(rest.trim())
    } else if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim())
    } else {
        None
    }
}

fn runs_test(step: &[String], file: &str) -> bool {
    let file = Path::new(file);
    let program = Path::new(&step[0]).file_stem().and_then(|p| p.to_str());
    if program == Some("cargo") {
        return step.get(1).is_some_and(|s| s == "test")
            && step.windows(2).any(|pair| {
                pair[0] == "--test"
                    && file
                        .file_stem()
                        .is_some_and(|name| name == pair[1].as_str())
            });
    }
    if step
        .iter()
        .any(|arg| ["-c", "-e", "--eval", "--command"].contains(&arg.as_str()))
    {
        return false;
    }
    step.iter()
        .skip(1)
        .any(|argument| Path::new(argument) == file)
}

pub(super) fn portable_steps(command: &str) -> Res<Vec<Vec<String>>> {
    let shared = super::validation::parse_portable(command)?;
    if !shared.steps.is_empty() {
        return Ok(shared.steps);
    }
    let fail = |why: &str| Failure::new("accept_shell", format!("{why}: {command}"));
    let mut steps = Vec::new();
    let mut words = Vec::new();
    let mut word = String::new();
    let mut has_word = false;
    let mut quoted = false;
    let mut chars = command.chars().peekable();
    let flush = |words: &mut Vec<String>, word: &mut String, has_word: &mut bool| {
        if std::mem::take(has_word) {
            words.push(std::mem::take(word));
        }
    };
    let push_step = |steps: &mut Vec<Vec<String>>, words: &mut Vec<String>| -> Res<()> {
        let Some(program) = words.first() else {
            return Err(fail("empty command segment"));
        };
        let name = Path::new(program)
            .file_stem()
            .and_then(|p| p.to_str())
            .unwrap_or(program);
        if program.is_empty()
            || program.contains('=')
            || ["set", "export", "cd"]
                .iter()
                .any(|b| name.eq_ignore_ascii_case(b))
        {
            return Err(fail("use the wish environment and a plain executable"));
        }
        steps.push(std::mem::take(words));
        Ok(())
    };
    while let Some(c) = chars.next() {
        match c {
            '"' => {
                quoted = !quoted;
                has_word = true;
            }
            '\n' | '\r' | '\0' | '$' | '`' => {
                return Err(fail("shell expansion or control character"))
            }
            '%' if chars
                .clone()
                .take_while(|x| *x != '%')
                .all(|x| x.is_ascii_alphanumeric() || x == '_')
                && chars.clone().any(|x| x == '%') =>
            {
                return Err(fail("shell expansion"))
            }
            '&' if !quoted && chars.next_if_eq(&'&').is_some() => {
                flush(&mut words, &mut word, &mut has_word);
                push_step(&mut steps, &mut words)?;
            }
            '|' | '&' | '<' | '>' | ';' | '(' | ')' | '\'' if !quoted => {
                return Err(fail("shell syntax is not portable"))
            }
            c if !quoted && c.is_whitespace() => flush(&mut words, &mut word, &mut has_word),
            c => {
                word.push(c);
                has_word = true;
            }
        }
    }
    if quoted {
        return Err(fail("unclosed double quote"));
    }
    flush(&mut words, &mut word, &mut has_word);
    push_step(&mut steps, &mut words)?;
    Ok(steps)
}
pub fn pre_review_lint(store: &Path, unit: &str, repo: &Path) -> Res<Vec<Value>> {
    let _ = (store, unit, repo);
    Ok(vec![])
}

pub fn matrix_rows(brief: &Brief) -> Vec<TestRow> {
    brief
        .test_matrix
        .iter()
        .map(|row| TestRow {
            id: row.id.clone(),
            kind: RowKind::parse(&row.kind).unwrap_or(RowKind::New),
            class: row.kind.clone(),
            file: row.file.clone(),
            case: row.case.clone(),
            assertion: row.assertion.clone(),
            command: row.command.clone(),
        })
        .collect()
}

pub fn scratch_dir(store: &Path, unit: &UnitId) -> Res<PathBuf> {
    Ok(store.join("scratch").join(unit.as_str()))
}
