use axiom::slop::lint_diff;
use serde_json::json;
use std::time::Instant;

#[path = "fixtures/slop/repo.rs"]
#[allow(dead_code)]
mod repo;

use repo::Repo;

const INV: &str = "engine/slop/s05-inventory.json";
const LISTED_SLEEP: &str = "std::thread::sleep(delay())";

#[test]
fn a_two_thousand_line_diff_takes_under_one_second() {
    let repo = Repo::new();
    repo.write("src/lib.rs", "pub mod a; pub mod b; pub mod z;\n");
    repo.write("src/b.rs", "pub fn run() {}\n");
    repo.write("src/z.rs", &format!("fn previous() {{ {LISTED_SLEEP}; }}\n"));
    repo.write(
        INV,
        &json!([{"file":"src/z.rs","line":1,"snippet":LISTED_SLEEP,"class":"retry_backoff"}])
            .to_string(),
    );
    repo.write(
        "engine/arch/ignored.toml",
        concat!(
            "version = 1\n[[ignore]]\nfile = \"src/a.rs\"\ntest = \"registered\"\n",
            "reason = \"manual\"\nowner = \"release\"\n",
            "resolution = \"manual_runner\"\nrunner = \"release fixture\"\n",
        ),
    );
    let base = repo.commit();
    let source = format!(
        "use crate::b::run;\n#[test]\n#[ignore = \"manual\"]\nfn registered() {{}}\n\
         #[test]\n#[ignore]\nfn unregistered() {{}}\n\
         fn moved() {{ {LISTED_SLEEP}; }}\nfn new_wait() {{ std::thread::sleep(other_delay()); }}\n{}",
        (9..2_000)
            .map(|line| format!("fn symbol_{line}() {{}}\n"))
            .collect::<String>()
    );
    repo.write("src/a.rs", &source);
    repo.write("src/z.rs", "");
    let head = repo.commit();
    let layers = json!([
        {"layer": 0, "name": "lower", "modules": ["a"]},
        {"layer": 1, "name": "higher", "modules": ["b"]},
    ]);
    let start = Instant::now();
    let violations = lint_diff(repo.path(), &base, &head, Some(&layers))
        .expect("valid revision diff must lint");
    let elapsed = start.elapsed();
    eprintln!("2,000-line lint: {elapsed:?}");
    let rules: Vec<_> = violations.iter().map(|v| (v.rule_id.as_str(), v.line)).collect();
    assert_eq!(
        rules,
        [("S02", 1), ("S03", 1), ("S04", 6), ("S05", 9)],
        "timed lint applies layers and reads the ignore and delay registries"
    );
    assert!(
        elapsed.as_secs_f64() < 1.0,
        "2,000-line lint exceeded one second: {:?}",
        elapsed
    );
}
