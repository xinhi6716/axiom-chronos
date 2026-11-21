use super::*;
use std::prelude::v1::test;

#[test]
fn switching_projects_keeps_indexing_preferences() {
    use std::time::Duration;

    let temp = Temp::new();
    let home = temp.0.join("home");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/research");
    let first = temp.0.join("first");
    copy_tree(&fixtures.join("rawonly"), &first);
    let second = temp.0.join("second");
    copy_tree(&fixtures.join("rawonly"), &second);
    let manifest = second.join("research-manifest.json");
    let json = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(&manifest, json.replace("\"rawonly\"", "\"second\"")).unwrap();
    let timeout = Duration::from_secs(30);
    let (result, observed) = mpsc::channel();
    let (exited, exit) = mpsc::channel();
    let app_home = home.clone();
    let app = std::thread::spawn(move || {
        gpui_kit::platform::headless().run(move |cx| {
            let wb = cx.new(|cx| {
                Workbench::new(
                    ResearchSeams {
                        research_home: Some(app_home),
                        ..Default::default()
                    },
                    None,
                    Arc::new(crate::seams::SystemClock),
                    cx,
                )
            });
            let (release, resume) = mpsc::channel();
            let mut switch = Some((second, release));
            let (ready, opened) = mpsc::channel();
            let mut ready = Some(ready);
            wb.update(cx, |wb, cx| {
                cx.observe_self(move |wb, cx| {
                    if matches!(wb.load, LoadState::Indexing { .. }) {
                        if let Some((second, release)) = switch.take() {
                            wb.set_tab(Tab::Evidence, cx);
                            wb.set_view(Tab::Dataset, |view| view.offset = 42, cx);
                            wb.set_tab(Tab::Dataset, cx);
                            wb.open_paths(second, None, cx);
                            release.send(()).unwrap();
                        }
                    }
                    if matches!(wb.load, LoadState::Ready) {
                        if let Some(ready) = ready.take() {
                            let id = wb.located.as_ref().map(|located| located.id.clone());
                            ready.send((id, wb.tab)).unwrap();
                        }
                    }
                })
                .detach();
                wb.map_adapter.before_index(move || {
                    resume.recv_timeout(timeout).unwrap();
                });
                wb.open_paths(first, None, cx);
            });
            cx.spawn(async move |cx| {
                let actual = cx
                    .background_executor()
                    .spawn(async move { opened.recv_timeout(timeout) })
                    .await;
                drop(wb);
                let _ = cx.update(|cx| cx.quit());
                let _ = result.send(actual);
            })
            .detach();
        });
        let _ = exited.send(());
    });
    let (id, tab) = observed
        .recv_timeout(timeout)
        .expect("the headless Workbench must complete")
        .expect("the second project must be ready after the barrier");
    exit.recv_timeout(timeout).expect("the headless Workbench must quit");
    app.join().unwrap();
    assert_eq!(id.as_deref(), Some("second"));
    assert_eq!(tab, Tab::Map);
    let (reply, loaded) = mpsc::channel();
    assert!(session_queue(&home).send(SessionCommand::Load(reply)).is_ok());
    let saved = loaded.recv_timeout(timeout).unwrap();
    assert_eq!(
        saved.views.get("rawonly").map(|view| view.tab.as_str()),
        Some("dataset"),
        "switching projects during indexing must save the first project's latest tab"
    );
    assert_eq!(saved.views["rawonly"].tabs["dataset"].offset, 42);
    assert!(!saved.views.contains_key("second"));
}

#[test]
fn restored_view_text_localizes_and_omits_default_parts() {
    use crate::desktop::ux::seams::research::{Filter, FilterOp as Op, TabView};

    let mut view = TabView::default();
    for lang in [Lang::En, Lang::ZhTw] {
        assert_eq!(view_state_text(&view, lang), None);
    }
    view.filters = vec![
        Filter {
            column: "device".into(),
            op: Op::Eq("RRAM".into()),
        },
        Filter {
            column: "kind".into(),
            op: Op::In(vec!["a".into(), "b".into()]),
        },
    ];
    assert_eq!(
        view_state_text(&view, Lang::En).as_deref(),
        Some("Restored view: 2 filter(s): device = RRAM, kind = a, b")
    );
    assert_eq!(
        view_state_text(&view, Lang::ZhTw).as_deref(),
        Some("已還原檢視：2 個篩選條件：device = RRAM, kind = a, b")
    );
    view.offset = 42;
    assert_eq!(
        view_state_text(&view, Lang::En).as_deref(),
        Some("Restored view: 2 filter(s): device = RRAM, kind = a, b ; starting at item 43")
    );
    assert_eq!(
        view_state_text(&view, Lang::ZhTw).as_deref(),
        Some("已還原檢視：2 個篩選條件：device = RRAM, kind = a, b；從第 43 項開始")
    );
    view.filters.clear();
    assert_eq!(
        view_state_text(&view, Lang::En).as_deref(),
        Some("Restored view: starting at item 43")
    );
    assert_eq!(
        view_state_text(&view, Lang::ZhTw).as_deref(),
        Some("已還原檢視：從第 43 項開始")
    );
}

#[test]
fn tab_keys_round_trip() {
    for tab in [
        Tab::Map,
        Tab::Sources,
        Tab::Evidence,
        Tab::Dataset,
        Tab::Exports,
    ] {
        assert_eq!(Tab::from_key(tab.key()), Some(tab));
    }
    assert_eq!(Tab::from_key("unknown"), None);
}

#[test]
fn public_tab_and_load_state_are_the_seam_types() {
    use crate::desktop::ux::seams::research;

    let tab: research::Tab = Tab::Sources;
    let state: research::LoadState = LoadState::Indexing { done: 1, total: 2 };
    assert_eq!(tab.key(), "sources");
    assert_eq!(state, research::LoadState::Indexing { done: 1, total: 2 });
}

#[test]
fn production_seams_use_research_paths() {
    let home = std::path::Path::new("test-home");
    let seams = ResearchSeams::production(home);
    assert_eq!(seams.research_home, Some(home.join("research")));
    assert_eq!(seams.orch_home, Some(home.join("orchestrate")));
    assert_eq!(seams.goals_home, Some(home.to_path_buf()));
    assert_eq!(seams.page_cache_bytes, 256 * 1024 * 1024);
    assert!(seams.renderer.is_some());
}

#[test]
fn palette_only_offers_research_when_configured() {
    use crate::desktop::{
        demo,
        i18n::Lang,
        palette::{self, Command, Target},
        ux::prefs::UxPrefs,
    };
    let mut state = demo::state();
    state.ux.research = ResearchSeams::default();
    let find = |s: &crate::desktop::model::AppState, lang| {
        palette::index(s, lang, true, &UxPrefs::default())
            .into_iter()
            .find(|item| matches!(item.target, Target::Command(Command::Page(page)) if page.kind == "research"))
    };
    assert!(find(&state, Lang::En).is_none());
    state.ux.research.research_home = Some("research".into());
    assert_eq!(
        find(&state, Lang::En).unwrap().title.as_ref(),
        "Research workbench"
    );
    assert_eq!(
        find(&state, Lang::ZhTw).unwrap().title.as_ref(),
        "研究查核台"
    );
}

fn copy_tree(src: &std::path::Path, dst: &std::path::Path) {
    std::fs::create_dir_all(dst).unwrap();
    for entry in std::fs::read_dir(src).unwrap() {
        let entry = entry.unwrap();
        let to = dst.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &to);
        } else {
            std::fs::copy(entry.path(), to).unwrap();
        }
    }
}
struct Temp(std::path::PathBuf);
impl Temp {
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "axiom-research-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn background_index_opens_real_fixture_and_reports_bad_manifest() {
    let tmp = Temp::new();
    copy_tree(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/research/rram"),
        &tmp.0,
    );
    let path = tmp.0.join("project/data/measurements.csv");
    let input = std::fs::read_to_string(&path).unwrap();
    let mut lines = input.lines();
    let header = lines.next().unwrap();
    let row = lines.next().unwrap();
    let mut data = format!("{header}\n");
    for i in 0..421 {
        data.push_str(&format!("M{i},{}\n", row.split_once(',').unwrap().1));
    }
    std::fs::write(path, data).unwrap();
    use crate::desktop::ux::seams::research::{OpenEvent, ResearchPort};
    let adapter = adapter::ResearchAdapter::new(ResearchSeams::default(), None);
    let (tx, rx) = std::sync::mpsc::channel();
    adapter.open_observed(tmp.0.join("project"), Some(tmp.0.join("store")), 0, tx);
    let events: Vec<_> = rx.iter().collect();
    adapter.flush();
    let first_progress = events
        .iter()
        .position(|e| matches!(e, OpenEvent::Progress(..)))
        .unwrap();
    assert!(
        first_progress > 1,
        "a dataset preview must arrive between Located and indexing progress"
    );
    assert!(matches!(events[0], OpenEvent::Located(..)));
    let preview = match &events[1] {
        OpenEvent::Preview(preview) => preview,
        _ => panic!("expected preview after Located"),
    };
    assert_eq!(preview.rows.len(), 200);
    let located = locate(
        &tmp.0.join("project"),
        &LocateOptions {
            store: Some(tmp.0.join("store")),
            orch_home: None,
        },
    )
    .unwrap();
    let index = Index::build(Arc::new(located), Limits::default(), &|_, _| {}).unwrap();
    let page = dataset::load_page(
        &index,
        crate::research_workspace::dataset::DataLayer::Extracted,
        &[],
        0,
    )
    .unwrap()
    .0;
    let display = adapter.dataset().unwrap();
    assert_eq!(page.rows.len(), 200);
    assert_eq!(display.rows.len(), 200);
    assert_eq!(display.rows[0].cells[2], page.rows[0].variable);
    let variable = preview
        .columns
        .iter()
        .position(|column| column.key == "variable")
        .unwrap();
    assert_eq!(preview.rows[0].cells[variable], page.rows[0].variable);
    assert!(events.iter().any(|e| matches!(e, OpenEvent::Progress(..))));
    assert!(events.iter().any(|e| matches!(
        e,
        OpenEvent::Ready {
            blocker_en: Some(_),
            ..
        }
    )));
    std::fs::write(tmp.0.join("project/research-manifest.json"), "{").unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    adapter.open_observed(tmp.0.join("project"), None, 0, tx);
    assert!(
        matches!(rx.recv().unwrap(), OpenEvent::Failed(Failure { kind, .. }) if kind == "invalid_manifest")
    );
}

#[test]
fn session_queue_restores_tab_filters_and_offset_after_reopen() {
    use crate::desktop::ux::seams::research::FilterOp as Op;
    let temp = Temp::new();
    let queue = session_queue(&temp.0);
    let filter = Filter {
        column: "device".into(),
        op: Op::Eq("RRAM".into()),
    };
    let mut prefs = SessionPrefs::default();
    prefs.views.entry("study".into()).or_default().tab = Tab::Dataset.key().into();
    update_view(&mut prefs, "study", Tab::Dataset, |v| {
        v.filters = vec![filter.clone()];
        v.offset = 42;
    });
    queue.send(SessionCommand::Save(prefs)).unwrap();
    let reopened = session_queue(&temp.0);
    let (tx, rx) = std::sync::mpsc::channel();
    reopened.send(SessionCommand::Load(tx)).unwrap();
    let saved = rx.recv().unwrap();
    assert_eq!(restore_tab(&saved, "study"), Tab::Dataset);
    let view = &saved.views["study"].tabs["dataset"];
    assert_eq!(view.filters, vec![filter]);
    assert_eq!(view.offset, 42);
}

#[test]
fn primary_action_tracks_open_failure_blocker_and_ready() {
    assert_eq!(
        primary_action(&LoadState::NoResearch, false, false),
        PrimaryAction::Open
    );
    assert_eq!(
        primary_action(&LoadState::Opening, true, false),
        PrimaryAction::Open
    );
    assert_eq!(
        primary_action(&LoadState::Indexing { done: 1, total: 2 }, true, false),
        PrimaryAction::Open
    );
    assert_eq!(
        primary_action(&LoadState::Ready, false, false),
        PrimaryAction::Open
    );
    assert_eq!(
        primary_action(
            &LoadState::Failed {
                kind: "bad".into(),
                message: "broken".into()
            },
            true,
            true
        ),
        PrimaryAction::Retry
    );
    assert_eq!(
        primary_action(&LoadState::Ready, true, true),
        PrimaryAction::Blocker
    );
    assert_eq!(
        primary_action(&LoadState::Ready, true, false),
        PrimaryAction::Freeze
    );
}

#[test]
fn open_form_rejects_blank_root_and_uses_optional_store() {
    assert!(form_ref("  ", "store").is_none());
    let reference = form_ref(" project ", "  store  ").unwrap();
    assert_eq!(reference.root, std::path::PathBuf::from("project"));
    assert_eq!(reference.store, Some(std::path::PathBuf::from("store")));
    assert_eq!(form_ref("project", "  ").unwrap().store, None);
}

#[test]
fn load_line_reports_empty_and_index_progress_in_both_languages() {
    assert_eq!(
        load_text(&LoadState::NoResearch, Lang::En),
        "No research open"
    );
    assert_eq!(
        load_text(&LoadState::NoResearch, Lang::ZhTw),
        "尚未開啟研究"
    );
    assert_eq!(
        load_text(&LoadState::Indexing { done: 2, total: 5 }, Lang::En),
        "Indexing 2/5"
    );
    assert_eq!(
        load_text(
            &LoadState::Failed {
                kind: "index".into(),
                message: "indexer stopped".into()
            },
            Lang::ZhTw
        ),
        "失敗: index — 索引器已停止"
    );
}
