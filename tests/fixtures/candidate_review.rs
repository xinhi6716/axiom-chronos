use crate::{common, proof_fixture};
use std::{fs, path::Path};

pub fn registry(repo: &Path) {
    fs::write(repo.join("engine/registry/gates.json"),
        r#"{"version":1,"includes":["tests/desktop-smoke/release-gates.json"],"entries":[],"ci_suites":["git diff --check"]}"#).unwrap();
}

pub fn full_passes(store: &Path, repo: &Path, branch: &str, commit: &str) {
    use axiom::orch;

    let brief = store.join("a.brief");
    fs::write(&brief, "GOAL candidate\nSCOPE note.txt\nVERIFY echo ok\n").unwrap();
    fs::write(store.join("units.tsv"), format!("id\ttrack\tstate\tbranch\tpr\tsha\tbrief\na\tm\tverified\t{branch}\t\t{commit}\t{}\n", brief.display())).unwrap();
    orch::append_evidence(store, "a", &orch::Evidence {
        kind: "run".into(),
        command: "gpt-6.2-sol".into(),
        exit_code: 0,
        commit: String::new(),
        ts: axiom::base::now_iso(),
    }).unwrap();
    assert_eq!(orch::record_verify(store, "a", repo).unwrap().exit_code, 0);
    proof_fixture::proof_for_verify(store, "a", commit);
    assert_eq!(orch::record_accept(store, "m", repo).unwrap().exit_code, 0);
    orch::record_review(store, &["a".into()], "claude-review", true, repo).unwrap();
    proof_fixture::full_passes(store, repo, axiom::base::now_iso);
}

pub fn reviewer(home: &Path, response: &str) -> String {
    let script = home.join("candidate-review.py");
    let response = serde_json::to_string(response).unwrap();
    fs::write(&script, format!(r#"
import json, os, pathlib, re, sys
assert os.environ['AXIOM_FAKE_CONFINED'] == '1'
prompt = sys.stdin.read()
tree = re.search(r'^Candidate tree: ([a-f0-9]+)$', prompt, re.M)[1]
assert pathlib.Path('note.txt').read_text().strip() == 'note'
mode = {response}
if mode == 'missing':
    sys.exit(0)
if mode == 'stale':
    tree = '0' * len(tree)
answer = {{'tree':tree,'verdict':'pass','findings':[]}}
if mode == 'fail':
    answer['verdict'] = 'fail'
    answer['findings'] = [{{'severity':'major','location':'note.txt','check':'candidate regression','evidence':'fixture finding','fix':'correct the candidate'}}]
print(json.dumps({{'type':'result','subtype':'success','is_error':False,'structured_output':answer}}))
"#)).unwrap();
    serde_json::json!([common::python(), "-I", script]).to_string()
}
