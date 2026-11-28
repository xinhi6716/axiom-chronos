use super::{paper::SessionPaper, wiring::production};
use crate::{
    base::Failure,
    desktop::ux::seams::{
        FakePaper, PaperCall, PaperService, Preview, PreviewInput, ShortlistInput, StartInput,
    },
    paper::{
        self, journals::matching, service::PaperStatus, Chooser, JournalChoice, JournalRecord,
        Requirements, Shortlist, Step,
    },
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

const SESSION: &str = "paper-accept";

#[test]
fn curl_research_and_paper_interleaving_is_serialized() {
    use std::{
        ffi::OsStr,
        sync::{mpsc, Barrier},
    };
    let body = crate::desktop::research::curl_test_body();
    let mut research = crate::desktop::research::hold_curl(&body);
    let previous = std::env::var_os("AXIOM_CURL_CMD");
    research.replace(Some(OsStr::new("research-command")));
    let barrier = Barrier::new(2);
    let (entered, observed) = mpsc::channel();
    let (release, wait) = mpsc::channel();
    let (body, start) = (&body, &barrier);
    let (early, while_research, eventual) = std::thread::scope(|scope| {
        let paper = scope.spawn(move || {
            start.wait();
            let mut guard = crate::desktop::research::hold_curl(body);
            guard.replace(Some(OsStr::new("paper-command")));
            entered.send(std::env::var_os("AXIOM_CURL_CMD")).unwrap();
            wait.recv_timeout(Duration::from_secs(5)).unwrap();
        });
        barrier.wait();
        let early = observed.recv_timeout(Duration::from_millis(150));
        let while_research = std::env::var_os("AXIOM_CURL_CMD");
        drop(research);
        let eventual = match &early {
            Ok(value) => value.clone(),
            Err(_) => observed.recv_timeout(Duration::from_secs(5)).unwrap(),
        };
        release.send(()).unwrap();
        paper.join().unwrap();
        (early, while_research, eventual)
    });
    let restore_check = crate::desktop::research::hold_curl(body);
    let restored = std::env::var_os("AXIOM_CURL_CMD");
    drop(restore_check);
    assert!(
        early.is_err(),
        "paper must wait for research's CURL_ENV lock"
    );
    assert_eq!(
        while_research.as_deref(),
        Some(OsStr::new("research-command")),
        "research command must survive the paper mutation attempt"
    );
    assert_eq!(eventual.as_deref(), Some(OsStr::new("paper-command")));
    assert_eq!(
        restored, previous,
        "both guards must restore the original command"
    );
}
struct Rig {
    home: tempfile::TempDir,
    slots: tempfile::TempDir,
    store: PathBuf,
    paper: SessionPaper,
}
impl Rig {
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let slots = tempfile::tempdir().unwrap();
        let goal = crate::goal::open(
            home.path(),
            SESSION,
            "wish",
            Some(home.path().to_str().unwrap()),
        )
        .unwrap();
        let store = crate::orch::store_for_goal(home.path(), &goal).unwrap();
        let paper = SessionPaper::with_data_home(home.path(), home.path());
        Self {
            home,
            slots,
            store,
            paper,
        }
    }
    fn seed(&self) -> Shortlist {
        let list = shortlist();
        let dir = paper::paper_dir(&self.store);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("shortlist.json"),
            serde_json::to_vec(&list).unwrap(),
        )
        .unwrap();
        paper::readiness::record_gate(&self.store, Step::Shortlist, &list.hash, true, None)
            .unwrap();
        list
    }
    fn choose(&self, list: &Shortlist) {
        paper::readiness::record_journal(
            &self.store,
            &JournalChoice {
                journal_id: list.ranked[0].journal.id.clone(),
                shortlist_hash: list.hash.clone(),
                chosen_by: Chooser::Person,
                at: "2025-01-01".into(),
            },
        )
        .unwrap();
    }
    fn pdf(&self, fixture: &str) -> PathBuf {
        let path = paper::readiness::pdf_path(&self.store);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/paper")
                .join(fixture),
            &path,
        )
        .unwrap();
        path
    }
}

#[test]
fn paper_progress_attributes_one_pass_status_transition() {
    use crate::desktop::data::{Cursor, Delta, Source};
    use crate::desktop::paper::section_source;
    use crate::desktop::perf::tests::{assert_attributed, PerfLog};
    use std::sync::Arc;

    let log = PerfLog::new();
    let rig = Rig::new();
    let reader = SessionPaper::with_data_home(rig.home.path(), rig.home.path());
    let mut progress = section_source(Arc::new(reader), SESSION, "paper.progress.passes");
    let path = rig.store.join("research/paper/passes/1-astra/pass-record.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut pass = serde_json::json!({
        "pass": "astra_draft", "member": "astra", "model": null,
        "provider": "fixture", "status": "missing", "evidence_hash": "fixture",
        "input_hash": "fixture", "output_hash": null, "usd": null, "tokens": 0,
        "raw_path": "draft.md", "change_log": [], "validation": [],
        "at": "2026-01-01T00:00:00.000Z"
    });
    fs::write(&path, pass.to_string()).unwrap();
    let (baseline, cursor) = progress.poll(Cursor(0)).unwrap();
    assert!(matches!(baseline, Delta::Replace(view) if view.passes.len() == 1));
    assert!(log.records().is_empty(), "the initial state is a baseline");
    pass["status"] = serde_json::json!("ok");
    fs::write(&path, pass.to_string()).unwrap();
    for _ in 0..2 {
        assert_eq!(rig.paper.status(SESSION).unwrap().passes[0].status, "Ok");
    }
    log.draw_after_receipt();
    assert!(!log.records().iter().any(|r| r["t"] == "event" || r["t"] == "pixel"),
        "a status reader outside the progress feed must not record an event or pixel");
    let (changed, cursor) = progress.poll(cursor).unwrap();
    assert!(matches!(changed, Delta::Replace(view) if view.passes[0].status == "Ok"));
    assert!(matches!(progress.poll(cursor).unwrap().0, Delta::Unchanged));
    assert_attributed(&log, "paper.progress", 1);
}

#[test]
fn paper_test_rig_reads_preferences_from_its_own_data_home() {
    let rig = Rig::new();
    let models = paper::models::PassModels {
        astra_draft: "temp-fixture-model".into(),
        ..Default::default()
    };
    paper::models::save(rig.home.path(), &models).unwrap();

    assert_eq!(
        rig.paper.models(SESSION).unwrap().astra_draft,
        models.astra_draft,
        "the paper service must read preferences from the rig's own temporary directory"
    );
}

#[test]
fn desktop_pass_model_defaults_are_the_paper_engine_defaults() {
    let engine = paper::models::PassModels::default();
    assert_eq!(engine.gemini_revise, crate::usage::pools::HYDROGEN_XHIGH);
    assert_eq!(
        crate::desktop::ux::seams::PassModels::default(),
        engine.into(),
        "the desktop seam must offer the same per-pass models the paper engine runs by default"
    );
}

fn requirements() -> Requirements {
    serde_json::from_str(include_str!(
        "../../../../tests/fixtures/paper/journals/requirements.json"
    ))
    .unwrap()
}
fn shortlist() -> Shortlist {
    let journals: Vec<JournalRecord> = serde_json::from_str(include_str!(
        "../../../../tests/fixtures/paper/journals/journals.json"
    ))
    .unwrap();
    let list = matching::rank(&requirements(), &journals, &[], "2025-01-01T00:00:00Z");
    assert!(!list.ranked.is_empty());
    list
}
fn empty_status() -> PaperStatus {
    PaperStatus {
        steps: vec![],
        evidence: None,
        requirements: None,
        shortlist: None,
        choice: None,
        estimate: None,
        passes: vec![],
        ready: None,
        pdf: None,
        running: false,
        last_error: None,
    }
}

#[test]
fn fake_accepts_engine_and_display_status() {
    let fake = FakePaper::new();
    let view: crate::desktop::ux::seams::PaperView = empty_status().into();
    fake.set_status("engine", empty_status());
    fake.set_status("display", view.clone());
    assert_eq!(fake.status("engine").unwrap(), view);
    assert_eq!(fake.status("display").unwrap(), view);
}

#[test]
fn fake_scripts_status_shortlist_failures_and_calls() {
    let fake = FakePaper::new();
    let list = shortlist();
    let req: crate::desktop::ux::seams::Requirements = requirements().into();
    fake.set_status(SESSION, empty_status());
    fake.set_shortlist(SESSION, list.clone());
    assert!(!fake.status(SESSION).unwrap().running);
    fake.request_shortlist(
        SESSION,
        ShortlistInput {
            requirements: req.clone(),
            jcr: Some("jcr.csv".into()),
        },
    )
    .unwrap();
    assert_eq!(
        fake.status(SESSION).unwrap().shortlist,
        crate::desktop::ux::seams::ShortlistView::from(list).rows
    );
    fake.fail("cancel", Failure::new("scripted", "failure"));
    assert_eq!(fake.cancel(SESSION).unwrap_err().kind, "scripted");
    fake.clear_failure("cancel");
    fake.cancel(SESSION).unwrap();
    assert_eq!(
        fake.calls(),
        vec![
            PaperCall::Status(SESSION.into()),
            PaperCall::RequestShortlist(SESSION.into(), req, Some("jcr.csv".into())),
            PaperCall::Status(SESSION.into()),
            PaperCall::Cancel(SESSION.into()),
            PaperCall::Cancel(SESSION.into())
        ]
    );
}
#[test]
fn status_empty_and_unknown_session() {
    let r = Rig::new();
    let status = r.paper.status(SESSION).unwrap();
    assert!(!status.running);
    assert!(status.shortlist.is_empty());
    assert_eq!(
        r.paper.status("missing-session").unwrap_err().kind,
        "not_found"
    );
}
#[test]
fn choice_rejects_stale_or_unknown_without_writing() {
    let r = Rig::new();
    let list = r.seed();
    let path = paper::readiness::journal_path(&r.store);
    assert_eq!(
        r.paper
            .choose_journal(SESSION, &list.ranked[0].journal.id, "stale")
            .unwrap_err()
            .kind,
        "stale_shortlist"
    );
    assert!(!path.exists());
    assert!(r
        .paper
        .choose_journal(SESSION, "not-a-journal", &list.hash)
        .is_err());
    assert!(!path.exists());
}
#[test]
fn start_rechecks_choice_and_estimate() {
    let r = Rig::new();
    let list = r.seed();
    assert_eq!(
        r.paper
            .start(
                SESSION,
                StartInput {
                    estimate_digest: "wrong".into()
                }
            )
            .unwrap_err()
            .kind,
        "no_journal"
    );
    r.choose(&list);
    assert_eq!(
        r.paper
            .start(
                SESSION,
                StartInput {
                    estimate_digest: "wrong".into()
                }
            )
            .unwrap_err()
            .kind,
        "estimate_changed"
    );
}
#[test]
fn models_round_trip_and_changed_model_rejects_old_estimate() {
    let r = Rig::new();
    let paper = SessionPaper::with_data_home(r.home.path(), r.home.path());
    let list = r.seed();
    r.choose(&list);
    let mut models = paper.models(SESSION).unwrap();
    let old = paper.estimate(SESSION).unwrap();
    assert!(paper.estimate_is_fresh(SESSION, &old.digest).unwrap());
    models.gemini_revise = "gemini-custom".into();
    paper.set_models(SESSION, models.clone()).unwrap();
    assert!(!paper.estimate_is_fresh(SESSION, &old.digest).unwrap());
    let status = paper.status(SESSION).unwrap();
    assert_eq!(status.journal.unwrap().id, list.ranked[0].journal.id);
    assert_eq!(status.estimate.unwrap().digest, old.digest);
    assert_eq!(paper.models(SESSION).unwrap(), models);
    let saved: paper::models::PassModels = serde_json::from_slice(
        &fs::read(r.home.path().join("settings/paper-models.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        crate::desktop::ux::seams::PassModels::from(saved.clone()),
        models
    );
    let updated = paper.estimate(SESSION).unwrap();
    assert_ne!(old.digest, updated.digest);
    assert_eq!(
        paper
            .start(
                SESSION,
                StartInput {
                    estimate_digest: old.digest.clone()
                }
            )
            .unwrap_err()
            .kind,
        "estimate_changed"
    );
    models.gemini_revise = "invalid model".into();
    assert_eq!(
        paper.set_models(SESSION, models).unwrap_err().kind,
        "invalid_model"
    );
    assert_eq!(paper.models(SESSION).unwrap(), saved.into());
}

#[test]
fn second_write_is_busy() {
    let body = crate::desktop::research::curl_test_body();
    let mut curl = crate::desktop::research::hold_curl(&body);
    struct Cleanup {
        release: PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::write(&self.release, b"release");
        }
    }
    let r = Rig::new();
    let ready = r.home.path().join("curl-ready");
    let release = r.home.path().join("curl-release");
    let _cleanup = Cleanup {
        release: release.clone(),
    };
    #[cfg(unix)]
    let argv = {
        let script = r.home.path().join("curl.sh");
        fs::write(
            &script,
            "touch \"$1\"\nwhile [ ! -f \"$2\" ]; do sleep 0.05; done\nexit 1\n",
        )
        .unwrap();
        vec![
            "/bin/sh".to_owned(),
            script.to_string_lossy().into_owned(),
            ready.to_string_lossy().into_owned(),
            release.to_string_lossy().into_owned(),
        ]
    };
    #[cfg(windows)]
    let argv = {
        let Some(shell) = crate::base::on_path("powershell.exe") else {
            eprintln!("skipping busy test: powershell.exe unavailable for blocking transport");
            return;
        };
        let script = r.home.path().join("curl.ps1");
        fs::write(
            &script,
            format!(
                "Set-Content -LiteralPath '{}' -Value ready\nwhile (!(Test-Path -LiteralPath '{}')) {{ Start-Sleep -Milliseconds 50 }}\nexit 1\n",
                ready.to_string_lossy().replace('\'', "''"),
                release.to_string_lossy().replace('\'', "''"),
            ),
        )
        .unwrap();
        vec![
            shell,
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-File".into(),
            script.to_string_lossy().into_owned(),
        ]
    };
    #[cfg(not(any(unix, windows)))]
    {
        eprintln!("skipping busy test: no supported blocking transport");
        return;
    }
    #[cfg(any(unix, windows))]
    {
        curl.replace(Some(std::ffi::OsStr::new(
            &serde_json::to_string(&argv).unwrap(),
        )));
        r.paper
            .request_shortlist(
                SESSION,
                ShortlistInput {
                    requirements: requirements().into(),
                    jcr: None,
                },
            )
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while !ready.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(ready.exists(), "shortlist did not reach blocking transport");
        assert_eq!(
            r.paper
                .request_shortlist(
                    SESSION,
                    ShortlistInput {
                        requirements: requirements().into(),
                        jcr: None
                    }
                )
                .unwrap_err()
                .kind,
            "busy"
        );
        fs::write(&release, b"release").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while r.paper.status(SESSION).unwrap().running && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !r.paper.status(SESSION).unwrap().running,
            "worker did not stop"
        );
    }
}
#[test]
fn preview_missing_pdf() {
    let r = Rig::new();
    assert_eq!(
        r.paper
            .preview(
                SESSION,
                PreviewInput {
                    page: 1,
                    width_px: 600
                }
            )
            .unwrap_err()
            .kind,
        "no_pdf"
    );
}
#[test]
fn preview_sample_and_bad_page() {
    let r = Rig::new();
    let pdf = r.pdf("pdf/sample.pdf");
    let result = r
        .paper
        .preview(
            SESSION,
            PreviewInput {
                page: 1,
                width_px: 600,
            },
        )
        .unwrap();
    #[cfg(windows)]
    match result {
        Preview::Ready(image) => {
            assert!(image.png.starts_with(b"\x89PNG\r\n\x1a\n"));
            assert_eq!(image.page, 1);
            assert_eq!(image.pages, 1);
            assert!(image.width_px.abs_diff(600) <= 1);
        }
        other => panic!("expected rendered page: {other:?}"),
    }
    #[cfg(not(windows))]
    match result {
        Preview::Unavailable {
            reason,
            pdf: actual,
        } => {
            assert!(!reason.is_empty());
            assert_eq!(actual, pdf);
        }
        other => panic!("expected unavailable: {other:?}"),
    }
    #[cfg(windows)]
    let _ = pdf;
    assert_eq!(
        r.paper
            .preview(
                SESSION,
                PreviewInput {
                    page: 2,
                    width_px: 600
                }
            )
            .unwrap_err()
            .kind,
        "bad_page"
    );
}
#[test]
fn preview_corrupt_pdf_is_unavailable() {
    let r = Rig::new();
    let pdf = r.pdf("render/garbage.pdf");
    match r
        .paper
        .preview(
            SESSION,
            PreviewInput {
                page: 1,
                width_px: 600,
            },
        )
        .unwrap()
    {
        Preview::Unavailable {
            reason,
            pdf: actual,
        } => {
            assert!(!reason.is_empty());
            assert_eq!(actual, pdf);
        }
        Preview::Ready(image) => panic!("corrupt PDF rendered: {} bytes", image.png.len()),
    }
}
static OPEN_ENV: Mutex<()> = Mutex::new(());
const OPENER_CHILD: &str = "desktop::ux::real::paper_accept::configured_opener_child";
struct RestoreEnv(Option<std::ffi::OsString>);
impl Drop for RestoreEnv {
    fn drop(&mut self) {
        match self.0.take() {
            Some(v) => std::env::set_var("AXIOM_OPEN_CMD", v),
            None => std::env::remove_var("AXIOM_OPEN_CMD"),
        }
    }
}

fn wait_for_opener_file(path: &Path) -> bool {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !path.exists() {
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    true
}

#[test]
#[ignore = "run only as the configured fake PDF opener"]
fn configured_opener_child() {
    let args: Vec<_> = std::env::args_os().collect();
    let [_, exact, name, ignored, record_flag, record, pdf_flag, pdf] = args.as_slice() else {
        return;
    };
    if exact != "--exact"
        || name != OPENER_CHILD
        || ignored != "--ignored"
        || record_flag != "--skip"
        || pdf_flag != "--skip"
    {
        return;
    }
    let record = Path::new(record);
    let pdf = Path::new(pdf);
    let pending = record.with_extension("pending");
    let staged = record.with_extension("staged");
    fs::write(&pending, pdf.to_str().unwrap()).unwrap();
    fs::rename(pending, &staged).unwrap();
    assert!(
        wait_for_opener_file(&record.with_extension("publish")),
        "the test did not release the staged opener record"
    );
    fs::rename(staged, record).unwrap();
}

#[test]
fn open_pdf_uses_configured_opener() {
    let _guard = OPEN_ENV.lock().unwrap_or_else(|error| error.into_inner());
    let _restore = RestoreEnv(std::env::var_os("AXIOM_OPEN_CMD"));
    let r = Rig::new();
    let record = r.home.path().join("open-argv.txt");
    let executable = std::env::current_exe().unwrap();
    let argv = [
        executable.to_str().unwrap(),
        "--exact",
        OPENER_CHILD,
        "--ignored",
        "--skip",
        record.to_str().unwrap(),
        "--skip",
    ];
    std::env::set_var("AXIOM_OPEN_CMD", serde_json::to_string(&argv).unwrap());
    assert_eq!(r.paper.open_pdf(SESSION).unwrap_err().kind, "no_pdf");
    let pdf = r.pdf("pdf/sample.pdf");
    r.paper.open_pdf(SESSION).unwrap();

    let staged = wait_for_opener_file(&record.with_extension("staged"));
    let unpublished = !record.exists();
    fs::write(record.with_extension("publish"), []).unwrap();
    assert!(
        staged,
        "the configured opener must stage its argument record"
    );
    assert!(
        unpublished,
        "the opener record must stay unpublished until the staged write is released"
    );
    assert!(
        wait_for_opener_file(&record),
        "the configured opener must publish its argument record"
    );
    assert_eq!(
        fs::read_to_string(record).unwrap(),
        pdf.to_str().unwrap(),
        "the published opener record must contain the complete PDF path"
    );
}
#[test]
fn production_has_paper() {
    let r = Rig::new();
    assert!(production(r.home.path(), r.slots.path()).paper.is_some());
}
#[test]
fn production_sources_do_not_construct_fake_paper() {
    assert!(!include_str!("wiring.rs").contains("FakePaper"));
    assert!(!include_str!("paper.rs").contains("FakePaper"));
}

#[test]
fn estimate_display_mapping_preserves_amount_and_digest() {
    let estimate = paper::SpendEstimate {
        per_member: Default::default(),
        priced_usd: Some(1.25),
        samples: 1,
        unpriced: vec![],
        line: "estimate".into(),
        digest: "digest".into(),
    };
    let row: crate::desktop::ux::seams::EstimateRow = estimate.into();
    assert_eq!(row.digest, "digest");
    assert_eq!(row.usd, Some(1.25));
    assert_eq!(row.line, "estimate");
    assert!(!row.stale);
}

#[test]
fn evidence_question_is_loaded_separately_from_status_hash() {
    use crate::paper::{evidence, EvidenceBundle};
    let home = tempfile::tempdir().unwrap();
    let session = "paper-question";
    let goal = crate::goal::open(
        home.path(),
        session,
        "wish",
        Some(home.path().to_str().unwrap()),
    )
    .unwrap();
    let store = crate::orch::store_for_goal(home.path(), &goal).unwrap();
    let bundle = EvidenceBundle {
        version: 1,
        program: "program".into(),
        question: "Research question?".into(),
        artifacts: vec![],
        claims: vec![],
        evidence: vec![],
        quantities: vec![],
        references: vec![],
        hash: "evidence-hash".into(),
    };
    evidence::save(&store, &bundle).unwrap();
    let service = SessionPaper::with_data_home(home.path(), home.path());
    assert_eq!(
        service.status(session).unwrap().evidence.as_deref(),
        Some("evidence-hash")
    );
    assert_eq!(
        service.evidence_question(session).unwrap().as_deref(),
        Some("Research question?")
    );
}
