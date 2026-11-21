#![cfg(test)]

use super as status;
use crate::desktop::i18n::Lang;

use crate::{
    desktop::data::{feed::FeedCore, Source},
    orch::store::{wish_of_store, wish_store},
};
use serde_json::{json, Value};
use std::{collections::HashSet, path::PathBuf};

const WISH: &str = "w-1794742052141-5b5cb8";
const OTHER_WISH: &str = "w-1794742052142-abcdef";
const RUNNING: [&str; 3] = ["unit-status-feed", "module-run", "reviewing-status"];
const STUCK: [&str; 3] = [
    "publish-status-report",
    "review-required",
    "open-fresh-review",
];
const SUMMARY: &str = "Status fixture summary: awaiting independent review.";

fn status_fixture() -> Value {
    let generated = u64::try_from(crate::base::clock::wall_ms()).unwrap().saturating_sub(1_000);
    json!({
        "version": 1,
        "wish": WISH,
        "generated_ms": generated,
        "running": [{
            "unit": RUNNING[0], "module": RUNNING[1], "stage": RUNNING[2],
            "since_ms": generated.saturating_sub(20_000)
        }],
        "stuck": [{
            "what": STUCK[0], "why": STUCK[1], "action": STUCK[2],
            "since_ms": generated.saturating_sub(10_000)
        }],
        "remaining": {"units": 17, "modules": 3},
        "eta": {"low_min": 5, "high_min": 9},
        "alerts": [],
        "summary": SUMMARY
    })
}


struct StatusFixture {
    _home: tempfile::TempDir,
    store: PathBuf,
}
impl StatusFixture {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let store = wish_store(home.path(), "run-tests", Some(WISH)).unwrap();
        std::fs::create_dir_all(&store).unwrap();
        let other = wish_store(home.path(), "run-tests", Some(OTHER_WISH)).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        let mut decoy = status_fixture();
        decoy["summary"] = json!("WRONG-STORE-STATUS");
        for dir in [store.parent().unwrap(), other.as_path()] {
            std::fs::write(dir.join("status.json"), decoy.to_string()).unwrap();
        }
        assert_eq!(wish_of_store(&store), WISH);
        Self { _home: home, store }
    }
    fn write(&self, value: &Value) {
        std::fs::write(self.store.join("status.json"), value.to_string()).unwrap();
    }
    fn source(&self) -> status::StatusSource {
        status::StatusSource::new(self.store.clone())
    }
}

fn poll(source: status::StatusSource, feed: &FeedCore<Value>) -> status::StatusSource {
    let generation = feed.begin_poll();
    let cursor = feed.cursor();
    let (source, result) = std::thread::spawn(move || {
        let mut source = source;
        let result = source.poll(cursor);
        (source, result)
    })
    .join()
    .expect("status source worker must not panic");
    assert!(feed.apply(generation, result, 1_000_000, None));
    source
}

#[test]
fn status_fixture_renders_running_stuck_eta() {
    let f = StatusFixture::new();
    for lang in [Lang::En, Lang::ZhTw] {
        f.write(&status_fixture());
        let feed = FeedCore::new(false, None);
        let source = poll(f.source(), &feed);
        let text = status::panel_text(&feed.snapshot(), lang);
        assert!(
            text.running
                .iter()
                .any(|line| RUNNING.iter().all(|s| line.contains(s))),
            "{lang:?}: the panel must show the running unit, module and stage"
        );
        let stuck = text.stuck.join("\n");
        for marker in STUCK {
            assert!(
                stuck.contains(marker),
                "{lang:?}: stuck panel omitted {marker}"
            );
        }
        for count in ["17", "3"] {
            assert!(
                text.remaining.contains(count),
                "{lang:?}: remaining omitted {count}"
            );
        }
        let eta = text
            .eta
            .as_deref()
            .expect("eta 5–9 must have a visible band");
        let band = regex::Regex::new(r"5\s*[-–—]\s*9\s*(?:min\b|分鐘)").unwrap();
        assert!(band.is_match(eta), "{lang:?}: expected a 5–9 minute band, got {eta:?}");
        assert!(text.summary.contains(SUMMARY), "{lang:?}: missing summary");
        assert!(text.unavailable.is_none());

        let mut no_eta = status_fixture();
        no_eta["eta"] = Value::Null;
        f.write(&no_eta);
        let _source = poll(source, &feed);
        let text = status::panel_text(&feed.snapshot(), lang);
        assert!(
            text.eta.is_none(),
            "{lang:?}: eta:null must omit the eta line"
        );
        assert!(
            text.summary.contains(SUMMARY),
            "null eta must not hide valid status"
        );
        assert!(text.unavailable.is_none(), "null eta is valid status");
    }
}

#[test]
fn status_missing_file_shows_not_available() {
    let f = StatusFixture::new();
    for lang in [Lang::En, Lang::ZhTw] {
        for (case, contents) in [
            ("missing", None),
            ("invalid JSON", Some("{invalid status JSON")),
            ("invalid shape", Some("{}")),
            ("unreadable", None),
        ] {
            for warmed in [false, true] {
                let feed = FeedCore::new(false, None);
                let source = if warmed {
                    f.write(&status_fixture());
                    poll(f.source(), &feed)
                } else {
                    f.source()
                };
                let path = f.store.join("status.json");
                if path.is_file() {
                    std::fs::remove_file(&path).unwrap();
                }
                match case {
                    "missing" => {}
                    "invalid JSON" | "invalid shape" => {
                        std::fs::write(&path, contents.unwrap()).unwrap();
                    }
                    _ => {
                        std::fs::create_dir(&path).unwrap();
                    }
                }
                let _source = poll(source, &feed);
                let text = status::panel_text(&feed.snapshot(), lang);
                let unavailable = text.unavailable.as_deref().unwrap_or_default();
                match lang {
                    Lang::En => assert_eq!(
                        unavailable, "status not available",
                        "{case}, warmed={warmed}"
                    ),
                    Lang::ZhTw => assert!(
                        !unavailable.is_empty()
                            && unavailable
                                .chars()
                                .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                        "{case}: status not available needs a zh-TW i18n counterpart"
                    ),
                }
                assert!(
                    text.running.is_empty(),
                    "{case}: no stale/invented running values"
                );
                assert!(
                    text.stuck.is_empty(),
                    "{case}: no stale/invented stuck values"
                );
                assert!(
                    text.remaining.is_empty(),
                    "{case}: unknown remaining is not zero"
                );
                assert!(text.eta.is_none(), "{case}: unknown eta is not zero");
                assert!(text.summary.is_empty(), "{case}: no stale/invented summary");
                for marker in RUNNING.into_iter().chain(STUCK).chain([
                    SUMMARY,
                    "17",
                    "3",
                    "5",
                    "9",
                    "WRONG-STORE-STATUS",
                ]) {
                    assert!(
                        !unavailable.contains(marker),
                        "{case}: error text leaked {marker}"
                    );
                }
                if case == "unreadable" {
                    std::fs::remove_dir(&path).unwrap();
                }
            }
        }
    }
}

#[test]
fn new_alert_raises_notice_once() {
    let f = StatusFixture::new();
    let feed = FeedCore::new(false, None);
    let mut source = f.source();
    let mut seen = HashSet::new();
    let mut notices = Vec::new();
    let a = json!({"kind": "blocked", "at_ms": 990_000, "text": "Review the status report"});
    let b = json!({"kind": "blocked", "at_ms": 999_000, "text": "Review the status report"});
    let mut value = status_fixture();
    let generated = value["generated_ms"].as_u64().unwrap();
    for (poll_index, (alerts, expected)) in [
        (json!([a.clone(), a.clone()]), 2),
        (json!([a.clone()]), 2),
        (json!([a.clone(), a.clone(), b]), 3),
        (json!([]), 3),
        (json!([a]), 3),
    ]
    .into_iter()
    .enumerate()
    {
        value["generated_ms"] = json!(generated + poll_index as u64);
        value["alerts"] = alerts;
        f.write(&value);
        source = poll(source, &feed);
        notices.extend(status::new_alert_notices(&feed.snapshot(), &mut seen));
        assert_eq!(
            notices.len(),
            expected,
            "poll {poll_index}: one in-app notice per new alert, never per snapshot"
        );
    }
    assert_eq!(
        notices,
        ["Review the status report", "Review the status report", "Review the status report"]
    );
}

#[test]
fn watch_status_accepts_running_without_unit_or_module() {
    let f = StatusFixture::new();
    for (id, module, unit) in [
        ("dispatch", None, None),
        ("plan", Some("plan-status"), None),
        ("review", None, Some("unit-status")),
    ] {
        crate::base::events::append_event(
            &f.store,
            "wait_started",
            module,
            unit,
            json!({"id": id, "attempt": id, "site": "dispatcher"}),
        )
        .expect("append a real Watch wait");
    }
    let path = crate::orch::watch::write_status(&f.store).expect("Watch writes status");
    let written: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let running = written["running"].as_array().unwrap();
    assert_eq!(running.len(), 3, "the fixture must publish all three live waits");
    assert!(
        running.iter().any(|r| r["unit"].is_null() && r["module"].is_null()),
        "the fixture must cover Watch's unattributed waits"
    );

    let feed = FeedCore::new(false, None);
    poll(f.source(), &feed);
    let snapshot = feed.snapshot();
    for (lang, prefix) in [(Lang::En, "Running: "), (Lang::ZhTw, "執行中：")] {
        let text = status::panel_text(&snapshot, lang);
        assert!(
            text.unavailable.is_none(),
            "{lang:?}: real Watch status with an unattributed wait must remain available"
        );
        for wait in ["dispatcher", "plan-status · dispatcher", "unit-status · dispatcher"] {
            assert!(
                text.running.contains(&format!("{prefix}{wait}")),
                "{lang:?}: running lines must preserve known wait fields: {wait}"
            );
        }
        assert_eq!(text.running.len(), 3);
    }
}

#[test]
fn stale_status_file_is_unavailable_until_watch_refreshes_it() {
    let f = StatusFixture::new();
    let feed = FeedCore::new(false, None);
    f.write(&status_fixture());
    let mut source = poll(f.source(), &feed);
    assert!(
        status::panel_text(&feed.snapshot(), Lang::En).unavailable.is_none(),
        "a current status file must warm the real source"
    );

    let mut invalid = status_fixture();
    invalid["running"] = json!([]);
    invalid["stuck"] = json!([]);
    invalid["alerts"] = json!([{
        "kind": "blocked", "at_ms": 1, "text": "obsoleted Watch alert"
    }]);
    let mut seen = HashSet::new();
    for (case, generated) in [("expired", 1), ("future", u64::MAX)] {
        invalid["generated_ms"] = json!(generated);
        f.write(&invalid);
        source = poll(source, &feed);
        let snapshot = feed.snapshot();
        let text = status::panel_text(&snapshot, Lang::En);
        assert_eq!(
            text.unavailable.as_deref(), Some("status not available"),
            "{case}: a readable but out-of-date status file must be unavailable"
        );
        assert!(text.running.is_empty() && text.stuck.is_empty());
        assert!(text.remaining.is_empty() && text.eta.is_none() && text.summary.is_empty());
        assert!(
            status::new_alert_notices(&snapshot, &mut seen).is_empty(),
            "{case}: invalid status must not emit a notification"
        );
    }

    f.write(&status_fixture());
    poll(source, &feed);
    let text = status::panel_text(&feed.snapshot(), Lang::En);
    assert_eq!(text.summary, SUMMARY, "the next valid write restores the status");
}
