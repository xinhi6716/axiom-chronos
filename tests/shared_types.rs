use std::path::Path;

fn norm(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .replace(",)", ")")
        .replace(",}", "}")
        .replace(",>", ">")
        .replace(",]", "]")
}

fn source(path: &str) -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap_or_default()
}

fn missing(path: &str, needles: &[&str]) -> Vec<String> {
    let text = norm(&source(path));
    needles
        .iter()
        .filter(|needle| !text.contains(&norm(needle)))
        .map(|needle| format!("{path} lacks `{needle}`"))
        .collect()
}

fn require(path: &str, needles: &[&str]) {
    let missing = missing(path, needles);
    assert!(missing.is_empty(), "{}", missing.join("\n"));
}

#[test]
fn base_events_defines_event() {
    require("src/base/events.rs", &["pub struct Event"]);
}

#[test]
fn base_mod_declares_events() {
    require("src/base/mod.rs", &["pub mod events;"]);
}

#[test]
fn orch_events_holds_only_reexports() {
    let path = "src/orch/events.rs";
    let text = source(path);
    let offending: Vec<_> = text
        .lines()
        .enumerate()
        .filter(|(_, line)| {
            let line = line.trim();
            !line.is_empty()
                && !line.starts_with("//")
                && !line.starts_with("pub use crate::base::events::")
        })
        .take(5)
        .map(|(line, text)| format!("{path}:{}: {text}", line + 1))
        .collect();
    assert!(
        text.lines().next().is_some() && offending.is_empty(),
        "{path} must have at least one line and only base event reexports; offending lines:\n{}",
        offending.join("\n")
    );
}

fn absent(path: &str, needle: &str) -> Vec<String> {
    if norm(&source(path)).contains(&norm(needle)) {
        vec![format!("{path} still contains `{needle}`")]
    } else {
        Vec::new()
    }
}

#[test]
fn parse_timestamp_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &["fn parse_timestamp(s:&str)->Option<i64>"],
    );
    problems.extend(absent("src/orch/receipts.rs", "fn parse_timestamp("));
    problems.extend(missing(
        "src/orch/receipts.rs",
        &["use crate::base::parse_timestamp"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn wish_of_store_moved_to_base() {
    let mut problems = missing(
        "src/base/mod.rs",
        &["pub fn wish_of_store(store:&Path)->String"],
    );
    problems.extend(absent("src/orch/store.rs", "fn wish_of_store("));
    problems.extend(missing(
        "src/orch/store.rs",
        &["pub use crate::base::wish_of_store"],
    ));
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn progress_events_in_base_events() {
    require("src/base/events.rs", &[
        "pub enum ProgressKind{WorkerStarted, CodexTurn, VerifyStart, VerifyEnd, MatrixStart, MatrixEnd",
        "pub struct Progress{pub kind:ProgressKind, pub unit:String, pub attempt:Option<String>, pub detail:Value",
        "pub fn append_progress(store:&Path, p:&Progress)->Res<Option<Event>>",
        "pub const WORKER_STARTED:&str",
        "pub const CODEX_TURN:&str",
        "pub const VERIFY_START:&str",
        "pub const VERIFY_END:&str",
        "pub const MATRIX_START:&str",
        "pub const MATRIX_END:&str",
    ]);
}

fn rust_files(dir: &Path, files: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read src/base directory") {
        let path = entry.expect("read src/base entry").path();
        if path.is_dir() {
            rust_files(&path, files);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            files.push(path);
        }
    }
}

fn tokens(text: &str) -> Vec<(&str, usize)> {
    let mut tokens = Vec::new();
    let mut chars = text.char_indices().peekable();
    let mut line = 1;
    while let Some((start, ch)) = chars.next() {
        if ch == '\n' {
            line += 1;
        }
        if ch.is_whitespace() {
            continue;
        }
        let mut end = start + ch.len_utf8();
        if ch.is_alphanumeric() || ch == '_' {
            while let Some(&(offset, next)) = chars.peek() {
                if !next.is_alphanumeric() && next != '_' {
                    break;
                }
                end = offset + next.len_utf8();
                chars.next();
            }
        }
        tokens.push((&text[start..end], line));
    }
    tokens
}

fn forbidden_references(text: &str) -> Vec<usize> {
    let tokens = tokens(text);
    let mut hits = Vec::new();
    for i in 0..tokens.len().saturating_sub(3) {
        if tokens[i].0 != "crate" || tokens[i + 1].0 != ":" || tokens[i + 2].0 != ":" {
            continue;
        }
        let (name, line) = tokens[i + 3];
        if name != "{" {
            if name != "base" {
                hits.push(line);
            }
            continue;
        }
        let mut depth = 1;
        let mut member_start = true;
        for &(token, line) in &tokens[i + 4..] {
            match token {
                "{" => depth += 1,
                "}" => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                "," if depth == 1 => member_start = true,
                _ if depth == 1 && member_start => {
                    if token != "base" {
                        hits.push(line);
                    }
                    member_start = false;
                }
                _ => {}
            }
        }
    }
    hits.sort_unstable();
    hits.dedup();
    hits
}

#[test]
fn keeps_base_free_of_other_modules() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src/base"), &mut files);
    files.sort();
    let mut hits = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path).expect("read base Rust source");
        for line in forbidden_references(&text) {
            let relative = path.strip_prefix(root).expect("source within repo");
            hits.push(format!("{}:{line}", relative.display()));
        }
    }
    assert!(
        hits.is_empty(),
        "base references other modules:\n{}",
        hits.join("\n")
    );
}
