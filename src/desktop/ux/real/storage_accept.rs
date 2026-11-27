use super::storage::LedgerStorage;
use crate::{
    desktop::{
        doctor::storage::{group, group_title, item_size_text, GroupBy},
        i18n::Lang,
        ux::seams::{CleanupBytes, CleanupProgress, FakeStorage, StorageItem, StorageService},
    },
    storage::{Class, Ledger, Owner},
};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn owner() -> Owner {
    Owner {
        project: "project".into(),
        wish: Some("wish".into()),
    }
}

fn ledger(home: &Path) -> Ledger {
    Ledger::open(home).unwrap()
}

#[test]
fn round5_production_storage_categories_are_localized() {
    let expected = ["工作樹", "建置快取", "單元儲存區", "暫存檔", "引擎副本", "紀錄", "證據", "研究快取", "下載"];
    assert_eq!(Class::ALL.map(|class| group_title(class.as_str(), GroupBy::Category, Lang::ZhTw)), expected);
}

/// A registered scratch directory that is old enough to be reclaimable.
fn scratch(home: &Path, name: &str) -> PathBuf {
    let path = home.join(name);
    fs::create_dir_all(&path).unwrap();
    fs::write(path.join("data.bin"), vec![7u8; 100]).unwrap();
    let ledger = ledger(home);
    ledger
        .register(&path, Class::Scratch, &owner(), json!({}))
        .unwrap();
    ledger.touch(&path, 1).unwrap();
    path
}

fn id_of(storage: &LedgerStorage, name: &str) -> String {
    storage
        .report()
        .unwrap()
        .items
        .into_iter()
        .find(|i| i.path.ends_with(name))
        .unwrap()
        .id
}

fn wait(storage: &LedgerStorage, job: &str) -> CleanupProgress {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let progress = storage.progress(job).unwrap();
        if progress.finished {
            return progress;
        }
        assert!(Instant::now() < deadline, "cleanup did not finish");
        std::thread::sleep(Duration::from_millis(10));
    }
}

const PREVIEW_SIZES: [(&str, Option<u64>); 5] = [
    ("reported-zero", Some(0)),
    ("unmeasured", None),
    ("large-A", Some(i64::MAX as u64)),
    ("large-B", Some(i64::MAX as u64)),
    ("two-bytes", Some(2)),
];

fn assert_preview_preserves_measurements(storage: &dyn StorageService) -> String {
    let items = storage.report().unwrap().items;
    let ids = |names: &[&str]| names.iter().map(|name| {
        items.iter().find(|item| item.path.ends_with(*name)).unwrap().id.clone()
    }).collect::<Vec<_>>();
    let plan = storage.preview(&ids(&["reported-zero"])).unwrap();
    assert_eq!(plan.bytes, CleanupBytes::Exact(0), "a measured zero is exact");
    let unmeasured = storage.preview(&ids(&["unmeasured"])).unwrap();
    assert_eq!(unmeasured.bytes, CleanupBytes::Incomplete { measured: None }, "preview must distinguish missing estimates from measured zero");
    let mixed = storage.preview(&ids(&["reported-zero", "unmeasured"])).unwrap();
    assert_eq!(mixed.bytes, CleanupBytes::Incomplete { measured: Some(0) }, "a partial estimate retains its measured zero");
    let overflow = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        storage.preview(&ids(&["large-A", "large-B", "two-bytes"]))
    }));
    assert!(overflow.is_ok(), "cleanup preview must report byte overflow without panicking");
    assert_eq!(overflow.unwrap().unwrap().bytes, CleanupBytes::Overflow, "preview must distinguish overflow from an exact total");
    assert_eq!(storage.clean(&unmeasured.id, unmeasured.version, false).unwrap_err().kind, "unconfirmed");
    assert!(storage.clean(&unmeasured.id, unmeasured.version.wrapping_add(1), true).is_err(), "an unknown estimate must still check the plan version");
    storage.clean(&unmeasured.id, unmeasured.version, true).expect("an unknown estimate alone cannot block cleanup")
}

#[test]
fn fake_preview_preserves_exact_incomplete_and_overflow_bytes() {
    let items = PREVIEW_SIZES.into_iter().map(|(name, bytes)| StorageItem {
        id: name.into(), path: name.into(), category: "scratch".into(), project: None,
        wish: None, bytes: bytes.unwrap_or(0), measured: bytes.is_some(), reclaimable: true,
    }).collect();
    let storage = FakeStorage::new(items, None);
    let job = assert_preview_preserves_measurements(&storage);
    storage.step();
    let progress = storage.progress(&job).unwrap();
    assert_eq!(progress.done, vec!["unmeasured"]);
}

#[test]
fn ledger_preview_preserves_exact_incomplete_and_overflow_bytes() {
    let home = tempfile::tempdir().unwrap();
    let ledger = ledger(home.path());
    let db = rusqlite::Connection::open(crate::storage::dir(home.path()).join("ledger.sqlite3")).unwrap();
    let mut missing = None;
    for (name, bytes) in PREVIEW_SIZES {
        let path = scratch(home.path(), name);
        let entry = ledger.entries().unwrap().into_iter().find(|entry| entry.path.ends_with(name)).unwrap();
        if let Some(bytes) = bytes {
            db.execute("UPDATE ledger_entries SET size_bytes=?1, measured_ms=5 WHERE id=?2", rusqlite::params![i64::try_from(bytes).unwrap(), entry.id]).unwrap();
        } else {
            missing = Some(path);
        }
    }
    drop(db);
    let storage = LedgerStorage::new(home.path());
    let job = assert_preview_preserves_measurements(&storage);
    let progress = wait(&storage, &job);
    assert_eq!(progress.done.len(), 1);
    assert!(!missing.unwrap().exists());
}

#[test]
fn unknown_size_is_unknown_and_excluded_from_totals() {
    let home = tempfile::tempdir().unwrap();
    let path = scratch(home.path(), "unmeasured");
    let storage = LedgerStorage::new(home.path());
    let item = storage.report().unwrap().items.remove(0);
    assert!(!item.measured);
    assert_eq!(item.bytes, 0);
    assert!(item.reclaimable);
    assert_eq!(item_size_text(&item, Lang::En), "unknown");
    assert_eq!(item_size_text(&item, Lang::ZhTw), "未知");
    assert_eq!(group(&[item], GroupBy::Category)[0].1, 0);

    // Negative control: once measured, the size is real and counted.
    ledger(home.path())
        .measure(&path, 5)
        .unwrap();
    let item = storage.report().unwrap().items.remove(0);
    assert!(item.measured);
    assert_eq!(item.bytes, 100);
    assert_eq!(group(&[item], GroupBy::Category)[0].1, 100);
}

#[test]
fn clean_requires_confirmation_and_a_fresh_plan() {
    let home = tempfile::tempdir().unwrap();
    let first = scratch(home.path(), "first");
    let storage = LedgerStorage::new(home.path());
    let id = id_of(&storage, "first");

    let plan = storage.preview(std::slice::from_ref(&id)).unwrap();
    assert_eq!(plan.items.len(), 1);
    assert_eq!(
        storage
            .clean(&plan.id, plan.version, false)
            .unwrap_err()
            .kind,
        "unconfirmed"
    );
    assert_eq!(
        storage
            .clean("missing", plan.version, true)
            .unwrap_err()
            .kind,
        "stale"
    );
    assert_eq!(
        storage
            .clean(&plan.id, plan.version.wrapping_add(1), true)
            .unwrap_err()
            .kind,
        "stale"
    );
    // The ledger changes after the preview, so the plan is stale and nothing is deleted.
    scratch(home.path(), "second");
    assert_eq!(
        storage
            .clean(&plan.id, plan.version, true)
            .unwrap_err()
            .kind,
        "stale"
    );
    assert!(first.exists());

    // Negative control: a fresh plan over the current ledger runs and deletes.
    let plan = storage.preview(&[id.clone()]).unwrap();
    let job = storage.clean(&plan.id, plan.version, true).unwrap();
    let progress = wait(&storage, &job);
    assert_eq!(progress.done, vec![id]);
    assert!(progress.failed.is_empty());
    assert_eq!(progress.remaining, 0);
    assert!(!first.exists());
}

#[test]
fn in_use_data_is_never_deleted() {
    let home = tempfile::tempdir().unwrap();
    let busy = scratch(home.path(), "busy");
    let free = scratch(home.path(), "free");
    let storage = LedgerStorage::new(home.path());
    let ids = vec![id_of(&storage, "busy"), id_of(&storage, "free")];
    let plan = storage.preview(&ids).unwrap();
    assert_eq!(plan.items.len(), 2);

    let ledger = ledger(home.path());
    let lease = ledger.lease(&busy).unwrap();
    let job = storage.clean(&plan.id, plan.version, true).unwrap();
    let progress = wait(&storage, &job);
    assert!(busy.join("data.bin").exists());
    assert!(!free.exists());
    assert_eq!(progress.done.len(), 1);
    assert!(progress.done[0].ends_with("free"));
    assert_eq!(progress.failed.len(), 1);
    assert!(progress.failed[0].0.ends_with("busy"));
    assert_eq!(progress.failed[0].1, "protected");
    let records: Vec<crate::storage::retention::AuditRecord> =
        fs::read_to_string(crate::storage::retention::audit_log(home.path()))
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
    assert_eq!(records.len(), 2);
    assert!(records
        .iter()
        .any(|r| r.path.ends_with("busy") && r.outcome == "skipped: in use"));
    assert!(records
        .iter()
        .any(|r| r.path.ends_with("free") && r.outcome == "done"));
    drop(lease);

    // A leased entry is also left out of a new preview.
    let lease = ledger.lease(&busy).unwrap();
    assert!(storage
        .preview(&[id_of(&storage, "busy")])
        .unwrap()
        .items
        .is_empty());
    drop(lease);
}

#[test]
fn changing_an_existing_ledger_entry_makes_the_plan_stale() {
    let home = tempfile::tempdir().unwrap();
    let path = scratch(home.path(), "first");
    let storage = LedgerStorage::new(home.path());
    let id = id_of(&storage, "first");
    let plan = storage.preview(&[id]).unwrap();
    ledger(home.path()).touch(&path, 2).unwrap();
    assert_eq!(
        storage
            .clean(&plan.id, plan.version, true)
            .unwrap_err()
            .kind,
        "stale"
    );
    assert!(path.exists());
}

#[test]
fn finished_progress_ignores_later_audit_records_for_the_same_path() {
    let home = tempfile::tempdir().unwrap();
    let path = scratch(home.path(), "first");
    let storage = LedgerStorage::new(home.path());
    let id = id_of(&storage, "first");
    let plan = storage.preview(&[id.clone()]).unwrap();
    let job = storage.clean(&plan.id, plan.version, true).unwrap();
    let completed = wait(&storage, &job);
    assert_eq!(completed.done, vec![id]);
    crate::storage::retention::remove_entry(home.path(), &path, "later operation", 3);
    assert_eq!(storage.progress(&job).unwrap(), completed);
}

#[test]
fn space_comes_from_the_disk_probe() {
    let home = tempfile::tempdir().unwrap();
    let storage = LedgerStorage::new(home.path());
    let space = storage.space().unwrap();
    assert!(space.free_bytes > 0);
    assert!(storage.report().unwrap().space.is_some());
    assert!(storage.progress("none").is_err());
}

fn assert_render_read_panics(f: impl FnOnce()) {
    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = crate::desktop::components::panel::RenderGuard::new("test.panel");
        f();
    }))
    .expect_err("a render must not read storage");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied());
    assert!(message.is_some_and(|message| message.contains("io during render test.panel")));
}

#[test]
fn report_rejects_reads_during_render() {
    let home = tempfile::tempdir().unwrap();
    let storage = LedgerStorage::new(home.path());
    assert!(storage.report().is_ok());
    assert_render_read_panics(|| {
        let _ = storage.report();
    });
}

#[test]
fn preview_rejects_reads_during_render() {
    let home = tempfile::tempdir().unwrap();
    let storage = LedgerStorage::new(home.path());
    assert!(storage.preview(&[]).is_ok());
    assert_render_read_panics(|| {
        let _ = storage.preview(&[]);
    });
}

#[test]
fn space_rejects_reads_during_render() {
    let home = tempfile::tempdir().unwrap();
    let storage = LedgerStorage::new(home.path());
    assert!(storage.space().is_some());
    assert_render_read_panics(|| {
        let _ = storage.space();
    });
}

#[test]
fn progress_rejects_reads_during_render() {
    let home = tempfile::tempdir().unwrap();
    let storage = LedgerStorage::new(home.path());
    let plan = storage.preview(&[]).unwrap();
    let job = storage.clean(&plan.id, plan.version, true).unwrap();
    assert!(storage.progress(&job).is_ok());

    let panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = crate::desktop::components::panel::RenderGuard::new("test.panel");
        storage.progress(&job).unwrap();
    }))
    .expect_err("a render must not read the audit log");
    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .or_else(|| panic.downcast_ref::<&str>().copied());
    assert_eq!(message, Some("io during render test.panel"));
    assert!(storage.progress(&job).is_ok());
}
