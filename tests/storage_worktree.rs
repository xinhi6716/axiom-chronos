use axiom::{
    base,
    orch::{events, store},
    storage::{
        ledger::normalize,
        retention::{self, Mode},
        usage,
        worktree::{self, Removal, State},
        Class, EntryState, Ledger, Owner, Policy,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::AtomicBool,
    time::{SystemTime, UNIX_EPOCH},
};
use tempfile::TempDir;

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .current_dir(dir)
        .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}
struct Fixture {
    _tmp: TempDir,
    home: PathBuf,
    repo: PathBuf,
    owner: Owner,
}
impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let repo = tmp.path().join("repo");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "-b", "main"]);
        fs::write(
            repo.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            repo.join(".gitignore"),
            "/target/\n/tests/desktop-smoke/target/\n",
        )
        .unwrap();
        git(&repo, &["add", "."]);
        git(&repo, &["commit", "-m", "initial"]);
        Self {
            _tmp: tmp,
            home,
            repo,
            owner: Owner {
                project: "project".into(),
                wish: Some("w-1234567890123-abcdef".into()),
            },
        }
    }
    fn worktree(&self, name: &str) -> PathBuf {
        let p = self._tmp.path().join(name);
        git(
            &self.repo,
            &["worktree", "add", "-b", name, p.to_str().unwrap()],
        );
        p
    }
    fn register(&self, p: &Path) {
        worktree::register_engine(&self.home, p, &self.owner)
            .unwrap()
            .unwrap();
    }
    fn merge(&self, p: &Path, branch: &str) {
        fs::write(p.join(format!("{branch}.txt")), "change").unwrap();
        git(p, &["add", "."]);
        git(p, &["commit", "-m", "work"]);
        git(&self.repo, &["merge", "--no-ff", branch, "-m", "merge"]);
    }
}
#[test]
fn worktree_targets_are_distinct_caches_without_double_counting() {
    let f = Fixture::new();
    let p = f.worktree("caches");
    f.register(&p);
    let ledger = Ledger::open(&f.home).unwrap();
    let baseline = ledger.measure(&p, 1).unwrap().unwrap();
    let root = p.join("target");
    let nested = p.join("tests/desktop-smoke/target");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&nested).unwrap();
    fs::write(root.join("artifact"), b"12345").unwrap();
    fs::write(nested.join("artifact"), b"1234567").unwrap();
    f.register(&p);
    f.register(&p);
    for target in [&root, &nested] {
        let entry = ledger.get(target).unwrap().unwrap();
        assert_eq!(entry.class, Class::BuildCache);
        assert_eq!(entry.owner, f.owner);
        assert_eq!(
            entry.meta["worktree"],
            normalize(&p).to_string_lossy().as_ref()
        );
    }
    assert_eq!(ledger.entries().unwrap().len(), 3);
    assert_eq!(ledger.get(&p).unwrap().unwrap().size_bytes, None);
    assert_eq!(ledger.measure(&p, 2).unwrap(), Some(baseline));
    assert_eq!(ledger.measure(&root, 2).unwrap(), Some(5));
    assert_eq!(ledger.measure(&nested, 2).unwrap(), Some(7));
    let usage = usage::summarize(&ledger, &f.home, &|_| false).unwrap();
    assert_eq!(usage.total.bytes, baseline + 12);
    assert_eq!(usage.by_class[&Class::BuildCache].bytes, 12);
}

#[test]
fn scan_and_adopt_discover_late_caches_idempotently() {
    let f = Fixture::new();
    let p = f.worktree("late_scan");
    let q = f.worktree("late_adopt");
    f.register(&p);
    f.register(&q);
    let nested = p.join("tests/desktop-smoke/target");
    fs::create_dir_all(&nested).unwrap();
    let rows = worktree::scan(&f.home, 123).unwrap();
    assert!(rows
        .iter()
        .find(|w| w.path == normalize(&p))
        .unwrap()
        .build_caches
        .contains(&normalize(&nested)));
    let ledger = Ledger::open(&f.home).unwrap();
    let first = serde_json::to_value(ledger.entries().unwrap()).unwrap();
    worktree::scan(&f.home, 123).unwrap();
    assert_eq!(
        first,
        serde_json::to_value(ledger.entries().unwrap()).unwrap()
    );
    let other = q.join("tests/desktop-smoke/target");
    fs::create_dir_all(&other).unwrap();
    let adopted = worktree::adopt(&f.home, &f.repo).unwrap();
    assert!(adopted
        .iter()
        .find(|w| w.path == normalize(&q))
        .unwrap()
        .build_caches
        .contains(&normalize(&other)));
    let entry = ledger.get(&other).unwrap().unwrap();
    assert_eq!(entry.owner, f.owner);
    assert_eq!(
        entry.meta["worktree"],
        normalize(&q).to_string_lossy().as_ref()
    );
    let first = serde_json::to_value(ledger.entries().unwrap()).unwrap();
    worktree::adopt(&f.home, &f.repo).unwrap();
    assert_eq!(
        first,
        serde_json::to_value(ledger.entries().unwrap()).unwrap()
    );
}

#[test]
fn nested_cache_survives_dirty_active_and_leased_cleanup() {
    let f = Fixture::new();
    let p = f.worktree("protected");
    let nested = p.join("tests/desktop-smoke/target");
    fs::create_dir_all(&nested).unwrap();
    f.register(&p);
    let policy = Policy::default();
    worktree::scan(&f.home, now()).unwrap();
    retention::pressure_cleanup(&f.home, &policy, now()).unwrap();
    assert!(nested.is_dir());
    fs::write(p.join("dirty"), "x").unwrap();
    assert_eq!(
        worktree::scan(&f.home, now()).unwrap()[0].state,
        State::Dirty
    );
    retention::pressure_cleanup(&f.home, &policy, now()).unwrap();
    assert!(nested.is_dir());
    fs::remove_file(p.join("dirty")).unwrap();
    f.merge(&p, "protected");
    assert_eq!(
        worktree::scan(&f.home, now()).unwrap()[0].state,
        State::Merged
    );
    let plan = retention::plan(&f.home, &policy, Mode::Pressure, now()).unwrap();
    assert!(plan
        .items
        .iter()
        .any(|item| item.path == normalize(&nested)));
    let ledger = Ledger::open(&f.home).unwrap();
    let lease = ledger.lease(&p).unwrap();
    assert!(!retention::plan(&f.home, &policy, Mode::Pressure, now())
        .unwrap()
        .items
        .iter()
        .any(|item| item.path == normalize(&nested)));
    retention::execute(&f.home, &plan, now(), &AtomicBool::new(false)).unwrap();
    assert!(nested.is_dir());
    drop(lease);
}
#[test]
fn merged_worktree_cleanup_requires_confirmation() {
    let f = Fixture::new();
    let p = f.worktree("one");
    fs::create_dir(p.join("target")).unwrap();
    f.register(&p);
    f.merge(&p, "one");
    assert_eq!(
        worktree::scan(&f.home, now()).unwrap()[0].state,
        State::Merged
    );
    let before = Ledger::open(&f.home)
        .unwrap()
        .get(&p)
        .unwrap()
        .unwrap()
        .meta;
    assert!(matches!(
        worktree::remove(&f.home, &p, false, now()).unwrap(),
        Removal::Planned { .. }
    ));
    assert!(p.exists() && p.join("target").exists());
    assert_eq!(
        before,
        Ledger::open(&f.home)
            .unwrap()
            .get(&p)
            .unwrap()
            .unwrap()
            .meta
    );
    let Removal::Removed { records } = worktree::remove(&f.home, &p, true, now()).unwrap() else {
        panic!()
    };
    assert!(!p.exists());
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].reason, "user_confirmed");
    assert!(fs::read_to_string(retention::audit_log(&f.home))
        .unwrap()
        .contains("user_confirmed"));
    assert_eq!(
        Ledger::open(&f.home)
            .unwrap()
            .get(&p)
            .unwrap()
            .unwrap()
            .state,
        EntryState::Deleted
    );
}
#[test]
fn dirty_or_active_worktree_is_preserved() {
    let f = Fixture::new();
    let p = f.worktree("one");
    f.register(&p);
    fs::write(p.join("dirty"), "x").unwrap();
    assert_eq!(
        worktree::remove(&f.home, &p, true, now()).unwrap_err().kind,
        "worktree_busy"
    );
    assert!(p.exists());
    fs::remove_file(p.join("dirty")).unwrap();
    assert_eq!(
        worktree::remove(&f.home, &p, true, now()).unwrap_err().kind,
        "worktree_busy"
    );
    f.merge(&p, "one");
    let ledger = Ledger::open(&f.home).unwrap();
    let _lease = ledger.lease(&p).unwrap();
    assert_eq!(
        worktree::remove(&f.home, &p, true, now()).unwrap_err().kind,
        "worktree_busy"
    );
    assert!(p.exists());
}
#[test]
fn workers_have_distinct_warm_targets() {
    let f = Fixture::new();
    let p = f.worktree("one");
    let q = f.worktree("two");
    let a = worktree::writer_target(&f.home, &p, &f.owner)
        .unwrap()
        .unwrap();
    let b = worktree::writer_target(&f.home, &q, &f.owner)
        .unwrap()
        .unwrap();
    assert_ne!(
        a, b,
        "L21: separate writers must not share a target directory"
    );
    assert_eq!(
        a,
        worktree::writer_target(&f.home, &p, &f.owner)
            .unwrap()
            .unwrap()
    );
    assert!(a.starts_with(normalize(&f.home.join("build-cache"))));
    let other = Fixture::new();
    assert_ne!(
        a,
        worktree::writer_target(&f.home, &other.repo, &f.owner)
            .unwrap()
            .unwrap()
    );
    fs::remove_file(q.join("Cargo.toml")).unwrap();
    assert!(worktree::writer_target(&f.home, &q, &f.owner)
        .unwrap()
        .is_none());
}

#[test]
fn worker_env_names_the_shared_warm_target_for_every_checkout() {
    let f = Fixture::new();
    let p = f.worktree("one");
    let q = f.worktree("two");
    let a = worktree::worker_env(&f.home, &p, &f.owner).unwrap();
    assert_eq!(a, worktree::worker_env(&f.home, &q, &f.owner).unwrap());
    let shared = worktree::shared_target(&f.home, &p, &f.owner)
        .unwrap()
        .unwrap();
    assert_eq!(a[0].0, "CARGO_TARGET_DIR");
    assert_eq!(Path::new(&a[0].1), shared);
}
#[test]
fn shared_target_survives_one_worktree_removal() {
    let f = Fixture::new();
    let p = f.worktree("one");
    let q = f.worktree("two");
    f.register(&p);
    f.register(&q);
    let cache = worktree::shared_target(&f.home, &p, &f.owner)
        .unwrap()
        .unwrap();
    worktree::shared_target(&f.home, &q, &f.owner).unwrap();
    f.merge(&p, "one");
    worktree::remove(&f.home, &p, true, now()).unwrap();
    assert!(cache.exists());
    let entry = Ledger::open(&f.home).unwrap().get(&cache).unwrap().unwrap();
    assert_eq!(entry.meta["users"].as_array().unwrap().len(), 1);
    assert_eq!(
        entry.meta["users"][0],
        normalize(&q).to_string_lossy().as_ref()
    );
    assert!(
        !retention::plan(&f.home, &Policy::default(), Mode::Pressure, now())
            .unwrap()
            .items
            .iter()
            .any(|i| i.path == cache)
    );
}
#[test]
fn announce_merged_fires_once() {
    let f = Fixture::new();
    let p = f.worktree("one");
    let fresh = f.worktree("fresh");
    f.register(&p);
    f.register(&fresh);
    let wish_store = store::wish_store(&f.home, &f.owner.project, f.owner.wish.as_deref()).unwrap();
    fs::create_dir_all(&wish_store).unwrap();
    assert!(worktree::announce_merged(&f.home, now())
        .unwrap()
        .is_empty());
    f.merge(&p, "one");
    let announced = worktree::announce_merged(&f.home, now()).unwrap();
    assert_eq!(announced.len(), 1);
    assert_eq!(announced[0].path, normalize(&p));
    assert!(worktree::announce_merged(&f.home, now())
        .unwrap()
        .is_empty());
    assert_eq!(
        fs::read_to_string(f.home.join("storage/events.jsonl"))
            .unwrap()
            .lines()
            .count(),
        1
    );
    let entries = events::read_events(&wish_store, 0).unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].kind, worktree::EVENT_CLEANUP_AVAILABLE);
}
#[test]
fn adopt_registers_legacy_worktrees() {
    let f = Fixture::new();
    let p = f.worktree("legacy");
    let rows = worktree::adopt(&f.home, &f.repo).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].state, State::Active);
    let e = Ledger::open(&f.home).unwrap().get(&p).unwrap().unwrap();
    assert_eq!(e.class, Class::Worktree);
    assert_eq!(e.owner.project, base::slug_for_dir(&f.repo));
    assert!(e.meta.get("registered_head").is_none());
    assert!(worktree::register(&f.home, &f.repo, &f.owner)
        .unwrap()
        .is_none());
}
#[test]
fn non_merged_branch_is_not_merged() {
    let f = Fixture::new();
    let p = f.worktree("one");
    f.register(&p);
    fs::write(p.join("change"), "x").unwrap();
    git(&p, &["add", "."]);
    git(&p, &["commit", "-m", "unmerged"]);
    assert_eq!(
        worktree::scan(&f.home, now()).unwrap()[0].state,
        State::Active
    );
}
#[test]
fn abandoned_gone_and_state_metadata() {
    let f = Fixture::new();
    let p = f.worktree("one");
    fs::create_dir(p.join("target")).unwrap();
    f.register(&p);
    let ledger = Ledger::open(&f.home).unwrap();
    ledger.touch(&p, 1).unwrap();
    fs::create_dir_all(f.home.join("goals")).unwrap();
    fs::write(f.home.join("goals/goal.json"), serde_json::json!({"wish":"test", "project":"project", "wish_id":f.owner.wish, "status":"done"}).to_string()).unwrap();
    let t = 10 * 86_400_000;
    assert_eq!(
        worktree::scan(&f.home, t).unwrap()[0].state,
        State::Abandoned
    );
    let entry = ledger.get(&p).unwrap().unwrap();
    assert_eq!(entry.meta["state_since_ms"], t);
    let cache = ledger.get(&p.join("target")).unwrap().unwrap();
    assert_eq!(cache.meta["worktree_state"], "abandoned");
    assert_eq!(cache.meta["state_since_ms"], t);
    worktree::scan(&f.home, t + 1).unwrap();
    assert_eq!(ledger.get(&p).unwrap().unwrap().meta["state_since_ms"], t);
    let head = entry.meta["registered_head"].clone();
    f.register(&p);
    let entry = ledger.get(&p).unwrap().unwrap();
    assert_eq!(entry.meta["registered_head"], head);
    assert_eq!(entry.meta["worktree_state"], "abandoned");
    git(&f.repo, &["worktree", "remove", p.to_str().unwrap()]);
    assert_eq!(
        worktree::scan(&f.home, t + 2).unwrap()[0].state,
        State::Gone
    );
    assert!(matches!(
        worktree::remove(&f.home, &p, true, t + 3).unwrap(),
        Removal::Removed { .. }
    ));
}

#[test]
fn goal_scope_takes_over_system_entry_only() {
    let f = Fixture::new();
    let p = f.worktree("takeover");
    let ledger = Ledger::open(&f.home).unwrap();
    let system = Owner {
        project: "_chronos".into(),
        wish: None,
    };
    let before = ledger
        .register(
            &p,
            Class::Worktree,
            &system,
            serde_json::json!({"keep": true}),
        )
        .unwrap();
    let after = ledger.take_over(
        &p,
        Class::Worktree,
        &f.owner,
        serde_json::json!({"goal": true}),
    );
    assert!(
        after.is_ok(),
        "L14: the first goal registration must take over _chronos: {after:?}"
    );
    let after = after.unwrap();
    assert_eq!(after.owner, f.owner);
    assert_eq!(after.id, before.id);
    assert_eq!(after.meta, serde_json::json!({"keep": true, "goal": true}));
    let foreign = Owner {
        project: "other".into(),
        ..f.owner.clone()
    };
    assert_eq!(
        ledger
            .take_over(&p, Class::Worktree, &foreign, serde_json::json!({}))
            .unwrap_err()
            .kind,
        "ownership_conflict"
    );
    let other = f.worktree("other");
    ledger
        .register(&other, Class::Scratch, &system, serde_json::json!({}))
        .unwrap();
    assert_eq!(
        ledger
            .take_over(&other, Class::Worktree, &f.owner, serde_json::json!({}))
            .unwrap_err()
            .kind,
        "ownership_conflict"
    );
}

#[test]
fn worktree_not_created_by_engine_never_removed() {
    let f = Fixture::new();
    let p = f.worktree("manual");
    f.merge(&p, "manual");
    worktree::adopt(&f.home, &f.repo).unwrap();
    let entry = Ledger::open(&f.home).unwrap().get(&p).unwrap();
    assert!(
        entry.is_some_and(|e| e.path == normalize(&p) && e.class == Class::Worktree && e.meta["engine_created"] != true),
        "PL-129: adoption must register the manual worktree in the ledger"
    );
    let result = worktree::remove(&f.home, &p, true, now());
    assert!(
        matches!(&result, Err(e) if e.kind == "not_engine_worktree"),
        "PL-129: confirmed removal must return not_engine_worktree: {result:?}"
    );
    assert!(p.is_dir(), "PL-129: the manual worktree directory must survive");
}

fn code_of(src: &str) -> String {
    src.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" ::", "::")
        .replace(":: ", "::")
        .replace("{ ", "{")
        .replace(" }", "}")
}

fn expand(prefix: &str, tree: &str, out: &mut Vec<String>) {
    let (mut depth, mut start) = (0, 0);
    let mut parts = Vec::new();
    for (i, c) in tree.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&tree[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&tree[start..]);
    for part in parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
        if let (Some(open), Some(close)) = (part.find('{'), part.rfind('}')) {
            expand(
                &format!("{prefix}{}", &part[..open]),
                &part[open + 1..close],
                out,
            );
        } else if part == "self" {
            out.push(prefix.trim_end_matches("::").to_owned());
        } else {
            out.push(format!(
                "{prefix}{}",
                part.split(" as ").next().unwrap_or(part)
            ));
        }
    }
}

fn use_items(code: &str) -> Vec<(usize, usize)> {
    let mut items = Vec::new();
    for (at, _) in code.match_indices("use ") {
        let boundary = at == 0 || code[..at].ends_with([' ', '}', ';']);
        if let (true, Some(end)) = (boundary, code[at..].find(';')) {
            items.push((at, at + end + 1));
        }
    }
    items
}

fn use_paths(src: &str) -> Vec<String> {
    let code = code_of(src);
    let mut out = Vec::new();
    for (start, end) in use_items(&code) {
        expand("", code[start + 4..end - 1].trim(), &mut out);
    }
    out
}

fn upward(path: &str) -> bool {
    let mut parts = path.split("::");
    parts.next() == Some("crate") && matches!(parts.next(), Some("orch" | "goal"))
}

fn upward_refs(src: &str) -> Vec<String> {
    let code = code_of(src);
    let mut found: Vec<String> = use_paths(src).into_iter().filter(|p| upward(p)).collect();
    let mut rest = String::new();
    let mut last = 0;
    for (start, end) in use_items(&code) {
        rest.push_str(&code[last..start]);
        last = end;
    }
    rest.push_str(&code[last..]);
    for (at, _) in rest.match_indices("crate::") {
        let path: String = rest[at..]
            .chars()
            .take_while(|c| c.is_alphanumeric() || matches!(c, '_' | ':'))
            .collect();
        if upward(&path) {
            found.push(path);
        }
    }
    found
}

#[test]
fn worktree_storage_uses_only_lower_layer_imports() {
    let reflowed =
        "use crate::base::{\n    self,\n    events,\n    goal::Goal,\n    Failure,\n};\n";
    let paths = use_paths(reflowed);
    assert!(
        paths.contains(&"crate::base::events".to_owned())
            && paths.contains(&"crate::base::goal::Goal".to_owned())
            && paths.contains(&"crate::base".to_owned()),
        "use paths must expand a reflowed brace group: {paths:?}"
    );
    assert!(upward_refs(reflowed).is_empty());
    assert_eq!(
        upward_refs("use crate::{base, orch::store};"),
        ["crate::orch::store"],
        "an upward import inside a brace group must be found"
    );
    assert_eq!(
        upward_refs("use crate::{ /* rationale */ orch::events };"),
        ["crate::orch::events"],
        "a block comment must not hide a grouped upward import"
    );
    assert_eq!(
        upward_refs("fn f() {\n    let _ = crate::orch::events::emit;\n}\n"),
        ["crate::orch::events::emit"],
        "an upward path outside a use item must be found"
    );
    assert!(
        upward_refs("// crate::orch::store is forbidden\nfn f() {}\n").is_empty(),
        "comments are not imports"
    );
    let src = include_str!("../src/storage/worktree.rs");
    let up: Vec<_> = [src, include_str!("../src/storage/worktree/removal.rs")]
        .into_iter()
        .flat_map(upward_refs)
        .collect();
    assert!(
        up.is_empty(),
        "R2-3 rows 2-3: worktree uses lower-layer sinks for Goal and events: {up:?}"
    );
    let used = use_paths(src);
    assert!(
        used.contains(&"crate::base::events".to_owned())
            && used.contains(&"crate::base::goal::Goal".to_owned()),
        "R2-3 rows 2-3: Goal and events come from base: {used:?}"
    );
}

#[test]
fn finished_worktree_target_reclaimed_unless_kept() {
    let f = Fixture::new();
    let p = f.worktree("done");
    f.register(&p);
    let cache = worktree::writer_target(&f.home, &p, &f.owner)
        .unwrap()
        .unwrap();
    let artifact = cache.join("artifact");
    fs::write(&artifact, "compiled").unwrap();
    f.merge(&p, "done");
    let ledger = Ledger::open(&f.home).unwrap();
    ledger
        .set_meta(&cache, serde_json::json!({"keep":true}))
        .unwrap();
    worktree::scan(&f.home, now()).unwrap();
    let plan = retention::plan(&f.home, &Policy::default(), Mode::Pressure, now()).unwrap();
    assert!(
        !plan.items.iter().any(|i| i.path == cache),
        "PL-133: a kept writer target must not enter a pressure plan"
    );
    let result = worktree::cleanup(&f.home, &[p.clone()], now()).unwrap();
    assert_eq!(fs::read_to_string(&artifact).unwrap(), "compiled");
    assert!(result
        .held_back
        .iter()
        .any(|(path, why)| path == &cache && why.contains("keep")));
    let q = f.worktree("next");
    f.register(&q);
    let other = worktree::writer_target(&f.home, &q, &f.owner)
        .unwrap()
        .unwrap();
    fs::write(other.join("artifact"), "compiled").unwrap();
    f.merge(&q, "next");
    let result = worktree::cleanup(&f.home, &[q], now()).unwrap();
    assert!(result.pruned.contains(&other) && !other.exists());
}

#[test]
fn nested_keep_blocks_containing_worktree_removal() {
    let f = Fixture::new();
    let p = f.worktree("nested");
    let cache = p.join("target");
    fs::create_dir(&cache).unwrap();
    fs::write(cache.join("artifact"), "keep").unwrap();
    f.register(&p);
    f.merge(&p, "nested");
    Ledger::open(&f.home)
        .unwrap()
        .set_meta(&cache, serde_json::json!({"keep":true}))
        .unwrap();
    let result = worktree::remove(&f.home, &p, true, now());
    assert!(
        result.is_err() && cache.join("artifact").exists(),
        "keep wins even when git would recursively remove a nested target"
    );
}

#[test]
fn cleanup_report_shows_space_reclaimed_and_held_back_reasons() {
    let f = Fixture::new();
    let p = f.worktree("prune");
    let q = f.worktree("dirty");
    let r = f.worktree("unconfirmed");
    for path in [&p, &q, &r] {
        f.register(path);
    }
    f.merge(&p, "prune");
    f.merge(&r, "unconfirmed");
    fs::write(q.join("pending"), "keep").unwrap();
    let result = worktree::cleanup(&f.home, &[p.clone(), q.clone()], now());
    assert!(
        result.is_ok(),
        "PL-154: cleanup must produce a measured report for the confirmed set: {result:?}"
    );
    let report = result.unwrap();
    assert!(!report.space.is_empty());
    for s in report.space {
        assert!(!s.volume.is_empty());
        assert_eq!(
            s.reclaimed_bytes,
            s.after_bytes.saturating_sub(s.before_bytes)
        );
    }
    assert_eq!(report.pruned, [normalize(&p)]);
    assert!(!p.exists() && q.exists() && r.exists());
    assert!(report
        .held_back
        .iter()
        .any(|(path, why)| *path == normalize(&q) && why.contains("dirty")));
    assert!(report
        .held_back
        .iter()
        .any(|(path, why)| *path == normalize(&r) && why.contains("confirm")));
    let log = fs::read_to_string(retention::audit_log(&f.home)).unwrap();
    assert!(log
        .lines()
        .map(|l| serde_json::from_str::<retention::AuditRecord>(l).unwrap())
        .any(|r| r.class == Class::Worktree
            && r.outcome == "done"
            && Path::new(&r.path) == normalize(&p)));
}
