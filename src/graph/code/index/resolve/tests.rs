use super::*;
use crate::graph::code::{extract, language_of, symbol_keys};
use serde::Deserialize;
use std::{
    fs,
    path::{Path, PathBuf},
};
#[derive(Deserialize)]
struct Case {
    id: String,
    refs: Vec<ExpectedRef>,
}
#[derive(Deserialize)]
struct ExpectedRef {
    file: String,
    line: u32,
    name: String,
    nth: usize,
    expect: Expect,
}
#[derive(Deserialize)]
struct Expect {
    resolution: String,
    target: Option<String>,
}
#[derive(Default, Debug)]
struct Score {
    expected: usize,
    correct: usize,
    wrong: usize,
}
impl Score {
    fn add(
        &mut self,
        expected: &str,
        target: Option<&str>,
        actual: &str,
        actual_target: Option<&str>,
    ) -> bool {
        if expected == "resolved" {
            self.expected += 1;
        }
        let correct = expected == "resolved" && actual == "resolved" && target == actual_target;
        if correct {
            self.correct += 1;
        }
        if actual == "resolved" && (expected != "resolved" || target != actual_target) {
            self.wrong += 1;
        }
        correct
    }
    fn passes(&self) -> bool {
        self.wrong == 0 && self.expected > 0 && self.correct * 10 >= self.expected * 7
    }
}
fn gather(dir: &Path, root: &Path, out: &mut Vec<(String, PathBuf)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            gather(&path, root, out);
        } else {
            out.push((
                path.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/"),
                path,
            ));
        }
    }
}
#[test]
fn shadowed_and_scoped_imports_are_conservative() {
    let main = extract(Language::Rust, "mod lib; mod inner { use crate::lib::work; fn inside() { work(); } } fn outside() { work(); } fn shadow(work: fn()) { work(); }");
    let lib = extract(Language::Rust, "pub fn work() {}");
    let files = [
        FileInput::new("main.rs", &main),
        FileInput::new("lib.rs", &lib),
    ];
    let result = resolve(&files);
    let calls: Vec<_> = main
        .refs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.name == "work" && r.kind == "call")
        .collect();
    assert_eq!(calls.len(), 3);
    assert_eq!(result.refs[0][calls[0].0].target, Some((1, 0)));
    assert_ne!(result.refs[0][calls[1].0].resolution, "resolved");
    assert_eq!(result.refs[0][calls[2].0].resolution, "unresolved");
}
#[test]
fn shadowed_refs_do_not_escape_their_own_scope() {
    let source = "class A:\n    def compute(self):\n        pass\n    def run(self, compute):\n        compute()\ndef outer():\n    compute = 1\n    def inner(compute):\n        compute()\ndef local():\n    def compute():\n        pass\n    compute()\n";
    let ex = extract(Language::Python, source);
    let result = resolve(&[FileInput::new("main.py", &ex)]);
    let calls: Vec<_> = ex
        .refs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.name == "compute" && r.kind == "call")
        .collect();
    assert_eq!(calls.len(), 3);
    assert!(calls.iter().all(|(_, r)| r.shadowed));
    assert_eq!(result.refs[0][calls[0].0].resolution, "unresolved");
    assert_eq!(result.refs[0][calls[1].0].resolution, "unresolved");
    let target = result.refs[0][calls[2].0].target.unwrap().1;
    assert_eq!(ex.defs[target].qualname, "local.compute");
}
#[test]
fn rust_self_may_be_a_module_path() {
    let ex = extract(Language::Rust, "fn helper() {} struct Owner; impl Owner { fn helper(&self) {} fn run(&self) { self.helper(); self::helper(); } }");
    let result = resolve(&[FileInput::new("main.rs", &ex)]);
    let calls: Vec<_> = ex
        .refs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.name == "helper" && r.kind == "call")
        .collect();
    assert_eq!(calls.len(), 2);
    for (i, _) in calls {
        assert_eq!(result.refs[0][i].resolution, "ambiguous");
        assert_eq!(result.refs[0][i].candidates.len(), 2);
    }
}
#[test]
fn ordinary_import_is_not_an_ecma_reexport() {
    let main = extract(
        Language::TypeScript,
        "import { work } from './api'; work();",
    );
    let api = extract(Language::TypeScript, "import { work } from './lib';");
    let lib = extract(Language::TypeScript, "export function work() {} ");
    let files = [
        FileInput::new("main.ts", &main),
        FileInput::new("api.ts", &api),
        FileInput::new("lib.ts", &lib),
    ];
    let result = resolve(&files);
    let call = main
        .refs
        .iter()
        .position(|r| r.name == "work" && r.kind == "call")
        .unwrap();
    assert_ne!(result.refs[0][call].resolution, "resolved");
}
#[test]
fn require_members_and_ambiguous_exports() {
    let main = extract(
        Language::JavaScript,
        "const lib = require('./lib'); lib.work(); lib.dupe();",
    );
    let lib = extract(
        Language::JavaScript,
        "function work() {}\nfunction dupe() {}\nfunction dupe() {}",
    );
    let files = [
        FileInput::new("main.js", &main),
        FileInput::new("lib.js", &lib),
    ];
    let result = resolve(&files);
    let call = |name: &str| {
        main.refs
            .iter()
            .position(|r| r.name == name && r.kind == "call")
            .unwrap()
    };
    assert_ne!(result.refs[0][call("work")].resolution, "resolved");
    assert_ne!(result.refs[0][call("dupe")].resolution, "resolved");
    let source = "function work() {}\nfunction dupe() {}\nfunction dupe() {}\nmodule.exports = { work, dupe };";
    let files = [
        FileInput::new("main.js", &main),
        FileInput::new("lib.js", &lib).with_source(source),
    ];
    let result = resolve(&files);
    assert_eq!(result.refs[0][call("work")].target, Some((1, 0)));
    assert_ne!(result.refs[0][call("dupe")].resolution, "resolved");
    let source = "function work() {}\nmodule.exports = { other };";
    let files = [
        FileInput::new("main.js", &main),
        FileInput::new("lib.js", &lib).with_source(source),
    ];
    assert_ne!(resolve(&files).refs[0][call("work")].resolution, "resolved");
    let source = "function work() {}\nfunction setup() {\nmodule.exports = { work };\n}";
    let files = [
        FileInput::new("main.js", &main),
        FileInput::new("lib.js", &lib).with_source(source),
    ];
    assert_ne!(resolve(&files).refs[0][call("work")].resolution, "resolved");
}
#[test]
fn receiver_types_and_unknowns() {
    let main = extract(Language::Rust, "struct Worker; impl Worker { fn work(&self) {} fn run(&self) { self.work(); } } fn typed(w: Worker) { w.work(); } fn unknown(w: &dyn Trait) { w.work(); }");
    let files = [FileInput::new("main.rs", &main)];
    let result = resolve(&files);
    let calls: Vec<_> = main
        .refs
        .iter()
        .enumerate()
        .filter(|(_, r)| r.name == "work" && r.kind == "call")
        .collect();
    assert_eq!(calls.len(), 3);
    assert_eq!(result.refs[0][calls[0].0].resolution, "resolved");
    assert_eq!(result.refs[0][calls[1].0].resolution, "resolved");
    assert_ne!(result.refs[0][calls[2].0].resolution, "resolved");
    for (language, source) in [
        (
            Language::Python,
            "class Worker:\n    def work(self):\n        pass\n    def run(self):\n        self.work()\n",
        ),
        (
            Language::JavaScript,
            "class Worker { work() {} run() { this.work(); } }",
        ),
    ] {
        let extraction = extract(language, source);
        let files = [FileInput::new("main", &extraction)];
        let result = resolve(&files);
        let call = extraction
            .refs
            .iter()
            .position(|r| r.name == "work" && r.kind == "call")
            .unwrap();
        assert_eq!(result.refs[0][call].resolution, "resolved", "{language:?}: {extraction:?}");
    }
}
#[test]
fn scoring_negative_controls() {
    let mut wrong = Score::default();
    wrong.add("resolved", Some("a"), "resolved", Some("b"));
    assert_eq!(wrong.wrong, 1);
    assert!(!wrong.passes());
    let mut empty = Score::default();
    empty.add("resolved", Some("a"), "unresolved", None);
    assert!(!empty.passes());
}
#[test]
fn holdout_resolution() {
    let root =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/graph/holdout/resolution");
    let mut scores = Vec::new();
    for lang in ["rust", "python", "ts", "js"] {
        let mut score = Score::default();
        let mut cases: Vec<_> = fs::read_dir(root.join(lang))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_dir())
            .collect();
        cases.sort();
        for dir in cases {
            let case: Case =
                serde_json::from_slice(&fs::read(dir.join("case.json")).unwrap()).unwrap();
            let tree = dir.join("files");
            let mut paths = Vec::new();
            gather(&tree, &tree, &mut paths);
            paths.sort();
            let sources: Vec<_> = paths
                .iter()
                .map(|(_, abs)| fs::read_to_string(abs).unwrap())
                .collect();
            let extracted: Vec<_> = paths
                .iter()
                .zip(&sources)
                .map(|((p, _), source)| extract(language_of(p).unwrap(), source))
                .collect();
            let inputs: Vec<_> = paths
                .iter()
                .zip(&extracted)
                .zip(&sources)
                .map(|(((p, _), e), source)| FileInput::new(p, e).with_source(source))
                .collect();
            let result = resolve(&inputs);
            for expected in case.refs {
                let fi = paths.iter().position(|(p, _)| *p == expected.file).unwrap();
                let mut matching: Vec<_> = extracted[fi]
                    .refs
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| r.span.line == expected.line && r.name == expected.name)
                    .collect();
                matching.sort_by_key(|(_, r)| r.span.col);
                let outcome = matching
                    .get(expected.nth - 1)
                    .map(|(i, _)| &result.refs[fi][*i]);
                let actual = outcome.map_or("missing", |o| o.resolution);
                let target = outcome.and_then(|o| o.target).map(|(f, d)| {
                    symbol_keys(&paths[f].0, &extracted[f].defs)[d]
                        .trim_start_matches("sym:")
                        .to_owned()
                });
                let correct = score.add(
                    &expected.expect.resolution,
                    expected.expect.target.as_deref(),
                    actual,
                    target.as_deref(),
                );
                if (expected.expect.resolution == "resolved" && !correct)
                    || (expected.expect.resolution != "resolved"
                        && actual != expected.expect.resolution)
                {
                    eprintln!(
                        "{} {}:{} {} #{} expected {} {:?}, got {} {:?} ({:?})",
                        case.id,
                        expected.file,
                        expected.line,
                        expected.name,
                        expected.nth,
                        expected.expect.resolution,
                        expected.expect.target,
                        actual,
                        target,
                        outcome.map(|o| &o.reason)
                    );
                }
            }
        }
        eprintln!(
            "{lang}: correct {}/{} wrong {}",
            score.correct, score.expected, score.wrong
        );
        scores.push((lang, score));
    }
    assert!(
        scores.iter().all(|(_, s)| s.passes()),
        "holdout thresholds not met: {scores:?}"
    );
}
