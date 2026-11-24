//! Sample data for `chronos --demo`, so every screen can be seen without a live wish.
use super::model::*;
use super::i18n::Lang;
use gpui_kit::*;
#[path = "demo/zh_tw.rs"]
mod zh_tw;
pub use zh_tw::{localize, word};

/// Translate only the fixed sentences written by the demo, never arbitrary summaries.
pub fn board_sentence(text: &str, lang: Lang) -> Option<&'static str> {
    let pair = match text {
        "工作進度已更新。" | "Work progress has been updated." => ("Work progress has been updated.", "工作進度已更新。"),
        "Continue with the next step." | "繼續下一步。" => ("Continue with the next step.", "繼續下一步。"),
        _ => return None,
    };
    Some(if lang == Lang::En { pair.0 } else { pair.1 })
}

fn inline(text: &str) -> Option<TextSource> {
    Some(TextSource::Inline(SharedString::from(text.to_owned())))
}

fn stage(name: &'static str, phase: Phase, note: Option<&'static str>) -> Stage {
    Stage {
        name: name.into(),
        phase,
        note: note.map(Into::into),
    }
}

fn line(time: &'static str, source: &'static str, text: &'static str, level: LogLevel) -> LogLine {
    LogLine {
        time: time.into(),
        source: source.into(),
        text: text.into(),
        level,
    }
}

const BRIEF: &str = "GOAL    Render every page of a paper to an image for the reader.\n\nSCOPE   tools/pdftext.py\n        tests/test_pdftext.py\n\nVERIFY  python -m pytest tests/test_pdftext.py -q\n\nCONTEXT Render at 300 dpi. Text stays on disk for citation checks and is never sent to the model.";
const REPORT: &str = "Rendered pages through the cache and added layout tests.\n\n18 tests passed. No files outside SCOPE changed.";
const VERIFY: &str = "$ python -m pytest tests/test_pdftext.py -q\n..................                                       [100%]\n18 passed in 2.41s";
const REVIEW: &str = "Verdict: pass\n\nminor  tests/test_pdftext.py:88  The 2x2 tile case asserts size but not page order.";
const CONTRACT: &str = "render_page(pdf_path, sha256, pdf_page, cache_root, dpi) -> Path\n\nReturns a cached PNG. The same inputs give the same file. A page that cannot be rendered returns None and logs an issue.";

pub fn sample_run() -> Run {
    let modules: [(&str, &str, &[usize], &[(&str, UnitState, u32)]); 13] = [
        ("core", "Paths, hashing and shared I/O", &[], &[("core", UnitState::Verified, 1), ("core_retry", UnitState::Verified, 2)]),
        ("llm", "Model calls with a cache", &[0], &[("llm", UnitState::Verified, 1)]),
        ("pdftext", "Page text and page images", &[0], &[("pdftext", UnitState::Verified, 1), ("pdftext_tiles", UnitState::Verified, 1)]),
        ("inventory", "Find and dedupe PDFs", &[0, 2], &[("inventory", UnitState::Verified, 1)]),
        ("schema", "Record schema", &[0], &[("schema", UnitState::Verified, 1)]),
        ("validate", "Check citations against pages", &[2, 4], &[("validate_tm", UnitState::Verified, 1)]),
        ("read", "Screen and read papers", &[1, 2, 4], &[("read_allpages", UnitState::Verified, 2), ("read_batch", UnitState::Running, 1)]),
        ("benchmark", "Compare reader models", &[6], &[("benchmark_img", UnitState::Verified, 1), ("bench_ref_fix", UnitState::Running, 2), ("d10_scorer", UnitState::Built, 1)]),
        ("dataset", "Build the dataset", &[5, 6], &[("d12_dataset", UnitState::Verified, 1), ("d12_splits", UnitState::Built, 1)]),
        ("features", "Process features", &[8], &[("features_tm", UnitState::Verified, 1), ("d03_fix", UnitState::Verified, 2)]),
        ("protocol", "Analysis protocol", &[8], &[("protocol_fix", UnitState::Built, 2)]),
        ("causal", "Causal models", &[9, 10], &[("causal", UnitState::Failed, 2), ("causal_fix", UnitState::Pending, 0)]),
        ("candidates", "Six candidate recipes", &[11], &[("candidates_tm", UnitState::Pending, 0)]),
    ];
    let codex = crate::usage::price::CodexUsage { input: 22_106_711, cached_input: 10_462_720, output: 195_816 };
    let codex_usd = crate::usage::price::codex_usd("gpt-6.1-terra", &codex).unwrap();
    let mut run = Run {
        session: "2584a4de-1b34-4066-9ea5-837eb58ea565".into(),
        project: "sample-lab".into(),
        cwd: Some("/demo/sample-lab".into()),
        wish: "全面盤點範例文獻庫的 PDF，建立可追溯的資料集，並提出六組可驗證的方案".into(),
        status: RunStatus::Active,
        hosted: true,
        started: "Nov 3, 05:15".into(),
        started_at: Some(1_793_654_100),
        stages: vec![
            stage("Astra", Phase::Done, Some("14 min")),
            stage("Critic", Phase::Done, Some("10 findings ruled")),
            stage("Architect", Phase::Done, Some("13 modules")),
            stage("Build", Phase::Running, None),
            stage("Full test", Phase::Waiting, None),
            stage("Memory", Phase::Waiting, None),
            stage("Report", Phase::Waiting, None),
        ],
        goals: vec![
            GoalItem { id: "G1".into(), title: "盤點並精讀 PDF，保留原文頁碼".into(), modules: vec![0, 1, 2, 3, 6] },
            GoalItem { id: "G2".into(), title: "建立標示缺值與品質的資料集".into(), modules: vec![4, 5, 8] },
            GoalItem { id: "G3".into(), title: "比較讀取模型，採用較佳者".into(), modules: vec![7] },
            GoalItem { id: "G4".into(), title: "以因果模型分析製程與性能".into(), modules: vec![9, 10, 11] },
            GoalItem { id: "G5".into(), title: "提出六組可實驗驗證的方案".into(), modules: vec![12] },
        ],
        modules: vec![],
        units: vec![],
        usage: Usage {
            total_usd: Some(116.12 + codex_usd),
            models: vec![
                ModelCost { model: "claude-sonnet-5-5".into(), usd: Some(91.85), input: Some(184_310), cached: Some(226_026_522), cache_write: Some(3_412_880), output: Some(802_372), total: Some(230_426_084) },
                ModelCost { model: "claude-opus-5-5".into(), usd: Some(23.82), input: Some(41_206), cached: Some(36_001_210), cache_write: Some(1_104_530), output: Some(128_398), total: Some(37_275_344) },
                ModelCost { model: "claude-haiku-5-5".into(), usd: Some(0.45), input: Some(9_840), cached: Some(633_994), cache_write: Some(48_220), output: Some(26_655), total: Some(718_709) },
                ModelCost { model: "gpt-6.1-terra".into(), usd: Some(codex_usd), input: Some(11_643_991), cached: Some(10_462_720), cache_write: None, output: Some(195_816), total: Some(22_302_527) },
                ModelCost { model: "gpt-unknown".into(), usd: None, input: Some(4200), cached: Some(1200), cache_write: None, output: Some(600), total: Some(6000) },
            ],
            roles: vec![
                RoleCost { role: "chronos:dispatcher".into(), usd: Some(78.41), input: 150_000, cached: 198_312_906, output: 612_044 },
                RoleCost { role: "main".into(), usd: Some(23.82), input: 41_206, cached: 36_001_210, output: 128_398 },
                RoleCost { role: "chronos:reviewer".into(), usd: Some(13.44), input: 34_310, cached: 27_713_616, output: 190_328 },
                RoleCost { role: "chronos:memory-keeper".into(), usd: Some(0.45), input: 9_840, cached: 633_994, output: 26_655 },
                RoleCost { role: "codex terra".into(), usd: None, input: 11_643_991, cached: 10_462_720, output: 195_816 },
            ],
            contexts: vec![
                AgentContext { agent: "chronos:dispatcher".into(), peak_tokens: 965_312 },
                AgentContext { agent: "main".into(), peak_tokens: 181_204 },
                AgentContext { agent: "chronos:reviewer".into(), peak_tokens: 44_120 },
            ],
        },
        needs: vec![],
        log: vec![
            line("09:41:45", "core", "Usage limit reset; resuming the dispatcher", LogLevel::Info),
            line("09:41:52", "read_batch", "Screening: 1,467 included, 878 excluded, 5,258 pending", LogLevel::Info),
            line("09:48:03", "bench_ref_fix", "VERIFY passed", LogLevel::Ok),
            line("09:49:17", "causal", "Review failed: 1 major finding", LogLevel::Error),
            line("09:51:37", "dispatcher", "Reader decision still waiting for the benchmark", LogLevel::Warn),
        ],
        decisions: vec![
            "LUNA 需比低檔 TERRA 高 5 個百分點才採用，比較前先凍結門檻".into(),
            "初篩一律使用低檔 TERRA，LUNA 只參加精讀比較".into(),
            "基準答案由實作者對照原文寫出，標記為尚未人工複核".into(),
        ],
        report: None,
        elapsed: Some("4 h 36 m".into()),
        warnings: vec![],
        notes: vec![],
    };
    for (m, (id, purpose, depends, units)) in modules.iter().enumerate() {
        let mut indices = vec![];
        for (uid, state, attempts) in units.iter() {
            indices.push(run.units.len());
            run.units.push(Unit {
                id: (*uid).into(),
                title: format!("{}: {}", purpose, uid).into(),
                module: m,
                state: *state,
                raw_state: state.label().to_lowercase().into(),
                attempts: *attempts,
                files: UnitFiles {
                    brief: inline(BRIEF),
                    report: (*attempts > 0).then(|| inline(REPORT)).flatten(),
                    verify: (*attempts > 0).then(|| inline(VERIFY)).flatten(),
                    review: (*state == UnitState::Verified || *state == UnitState::Failed)
                        .then(|| inline(REVIEW))
                        .flatten(),
                },
            });
        }
        run.modules.push(Module {
            id: (*id).into(),
            purpose: (*purpose).into(),
            depends: depends.to_vec(),
            units: indices,
            contract: inline(CONTRACT),
        });
    }
    run
}

/// Shrinks the sample's figures so runs differ. Peaks scale apart from cost: a cheap run can still hold a big context.
fn scale_usage(usage: &mut Usage, cost: f64, context: f64) {
    let tokens = |n: &mut u64| *n = (*n as f64 * cost) as u64;
    usage.total_usd = usage.total_usd.map(|usd| usd * cost);
    for model in &mut usage.models {
        model.usd = model.usd.map(|usd| usd * cost);
        [&mut model.input, &mut model.cached, &mut model.cache_write, &mut model.output].into_iter().flatten().for_each(tokens);
        model.total = match (model.total, model.input, model.cached, model.output) {
            (Some(_), Some(input), Some(cached), Some(output)) => Some(input + cached + model.cache_write.unwrap_or(0) + output),
            _ => None,
        };
    }
    for role in &mut usage.roles {
        role.usd = role.usd.map(|usd| usd * cost);
        [&mut role.input, &mut role.cached, &mut role.output].into_iter().for_each(tokens);
    }
    for agent in &mut usage.contexts {
        agent.peak_tokens = (agent.peak_tokens as f64 * context) as u64;
    }
}

fn finished_run() -> Run {
    let mut run = sample_run();
    run.session = "9f360fac-b268-431e-abd7-9e792c58929e".into();
    run.project = "sample-notes".into();
    run.cwd = Some("/demo/sample-notes".into());
    run.wish = "第二輪：重新評估範例參考庫並全面整理".into();
    run.status = RunStatus::Done;
    run.hosted = false;
    run.started = "Nov 3, 00:42".into();
    run.started_at = Some(1_793_637_720);
    run.modules.truncate(6);
    run.units.retain(|u| u.module < 6);
    let mut next = 0;
    for module in &mut run.modules {
        let count = module.units.len();
        module.units = (next..next + count).collect();
        next += count;
    }
    for unit in &mut run.units {
        unit.state = UnitState::Verified;
    }
    for stage in &mut run.stages {
        stage.phase = Phase::Done;
        stage.note = None;
    }
    run.usage.models.truncate(3);
    run.usage.total_usd = Some(116.12);
    run.usage.roles.truncate(4);
    scale_usage(&mut run.usage, 6.89 / 116.12, 0.22);
    run.goals.truncate(2);
    for goal in &mut run.goals {
        goal.modules.retain(|m| *m < 6);
    }
    run.report = inline("第五輪完成：9 個單元都審過，完整測試通過。");
    run.elapsed = Some("1 h 21 m".into());
    run
}

fn waiting_run() -> Run {
    let mut run = sample_run();
    run.session = "3d5d3623-0540-44a4-b7c3-58f280e1e433".into();
    run.project = "rram-batch".into();
    run.wish = "把剩下的精讀改成背景批次".into();
    run.status = RunStatus::Waiting;
    run.hosted = false;
    run.started = "Nov 4, 12:50".into();
    run.started_at = Some(1_793_767_800);
    scale_usage(&mut run.usage, 0.33, 0.4);
    run.warnings = vec!["快取在長時間等待後過期，重寫了 6 次（約 2,100 萬 token）。等待長批次時請讓它在背景執行，這次對話先結束。".into()];
    for unit in &mut run.units {
        if unit.state == UnitState::Running {
            unit.state = UnitState::Built;
        }
    }
    run.needs = vec![Need {
        kind: NeedKind::Waiting,
        title: "Background batch running".into(),
        note: "Progress in reports/progress.json. The batch writes reports/done.flag when it ends. Resume with axiom wish --resume.".into(),
    }];
    run
}

fn blocked_run() -> Run {
    let mut run = sample_run();
    run.session = "525c10d8-3031-4f4b-8dd8-6ee3dd2bda5a".into();
    run.project = "billing".into();
    run.wish = "Migrate billing exports to the new schema".into();
    run.status = RunStatus::Blocked;
    run.hosted = false;
    run.started = "Nov 2, 19:33".into();
    run.started_at = Some(1_793_619_180);
    run.usage.total_usd = None;
    run.usage.models.iter_mut().for_each(|model| model.usd = None);
    run.usage.roles.iter_mut().for_each(|role| role.usd = None);
    run.usage.contexts.truncate(2);
    run.needs = vec![Need {
        kind: NeedKind::Blocked,
        title: "A production credential is needed".into(),
        note: "The migration test reads the staging database. Provide STAGING_DSN, then resume.".into(),
    }];
    run
}

fn empty_run() -> Run {
    let mut run = finished_run();
    run.session = "demo-empty".into();
    run.project = "new-project".into();
    run.cwd = None;
    run.units.clear();
    run.modules.clear();
    run.goals.clear();
    run.usage = Usage::default();
    run
}

pub fn evolve_preview() -> EvolvePreview {
    EvolvePreview {
        issues: vec![EvolveIssue { id: "demo.issue".into(), title: "Repeated work".into(), count: 3, cost_usd: Some(1.25) }],
        more_issues: 0, estimate_usd: Some(2.0), estimate_samples: 2, gaps: vec![],
        repo: Some(if cfg!(windows) { std::path::PathBuf::from(r"\\demo\chronos") } else { std::path::PathBuf::from("/demo/chronos") }),
        text: "Repeated work: 3".into(),
    }
}

pub fn evolve_runs() -> Vec<PastEvolve> {
    [Verdict::Improved, Verdict::Unknown].into_iter().enumerate().map(|(i, verdict)| PastEvolve {
        id: format!("demo-{}", i + 1).into(), started_ms: 1_700_000_000_000 - i as i64,
        repo: evolve_preview().repo.unwrap().to_string_lossy().into_owned().into(),
        branch: "evolve/demo".into(), state: "ended".into(), verdict,
    }).collect()
}

pub fn state() -> AppState {
    state_at(unix_now())
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs().min(i64::MAX as u64) as i64).unwrap_or(0)
}

pub fn state_at(now: i64) -> AppState {
    use crate::usage::quota::{ProviderQuota, Quotas, Window, WindowKind};
    let window = |kind, left: f32| Some(Window { kind, used: 1.0 - left, observed_at: now, resets_at: Some(now + match kind { WindowKind::FiveHour => 10_800, WindowKind::Weekly => 3 * 86_400 }), status: None });
    // ux: begin demo runs
    let runs = vec![sample_run(), waiting_run(), blocked_run(), finished_run(), empty_run()];
    let ux = super::ux::UxState::demo(&runs, now * 1000);
    // ux: end
    let mut state = AppState {
        feeds: Feeds::default(),
        undo: UndoStack::default(),
        codex_slots: Some(15),
        codex_models: [("gpt-6.1-terra", 12), ("gpt-6-astra", 1), ("gpt-6.1-sol", 2)].into_iter()
            .map(|(model, count)| RunningModel { provider: ModelProvider::Codex, model: model.into(), count }).collect(),
        live_models: [(ModelProvider::Claude, "claude-opus-5", 1), (ModelProvider::Claude, "claude-sonnet-5-5", 4),
            (ModelProvider::Claude, "claude-haiku-5", 2), (ModelProvider::Gemini, "gemini-4-argon-high", 1)].into_iter()
            .map(|(provider, model, count)| RunningModel { provider, model: model.into(), count }).collect(),
        quota: Quotas {
            claude: ProviderQuota { present: [false; 2], observed_at: None, five_hour: window(WindowKind::FiveHour, 0.62), weekly: window(WindowKind::Weekly, 0.41) },
            codex: ProviderQuota { present: [false, true], observed_at: Some(now), five_hour: None, weekly: window(WindowKind::Weekly, 0.58) },
        },
        board: Default::default(),
        evolve: EvolveState::default(),
        view: Screen::Run,
        // ux: begin runs
        runs,
        // ux: end
        mesh_graph: Default::default(),
        current: Some(0),
        selection: Selection::None,
        memory: vec![
            MemoryEntry { id: 48, project: "sample-notes".into(), title: "Stop hook blocks idle turns".into(), body: "While a goal is active the Stop hook refuses to end the turn, so long waits turn into polling. A waiting status lets the session end.".into(), stale: false, wish: "把剩下的精讀改成背景批次".into(), confirmed: "Nov 8, 21:40".into(), corrected: false, graph: Some(sample_memory_graph()) },
            MemoryEntry { id: 41, project: "sample-lab".into(), title: "Page images beat tiled sheets".into(), body: "Single pages at 300 dpi, eight per call, cost less than 2x2 tiles because tiles are downscaled and need more tokens per page.".into(), stale: false, wish: "Read every PDF page and keep the original page numbers".into(), confirmed: "Nov 5, 09:12".into(), corrected: true, graph: None },
            MemoryEntry { id: 33, project: "sample-notes".into(), title: "CRLF breaks doc tests on Linux".into(), body: "Read documents tolerating CRLF and write them with LF.".into(), stale: true, wish: "Fix the failing Linux tests".into(), confirmed: "Oct 29, 14:03".into(), corrected: false, graph: None },
        ],
        checks: vec![
            Check { name: "claude".into(), status: CheckStatus::Ok, detail: "2.1.317 (Claude Code)".into() },
            Check { name: "codex".into(), status: CheckStatus::Ok, detail: "codex-cli 0.159.3".into() },
            Check { name: "sqlite fts5".into(), status: CheckStatus::Ok, detail: "SQLite 3.46.0 with trigram".into() },
            Check { name: "state".into(), status: CheckStatus::Ok, detail: "~/.axiom".into() },
            Check { name: "codegraph".into(), status: CheckStatus::Warn, detail: "Not installed (optional)".into() },
        ],
        reduce_motion: false,
        composing: false,
        backend: None,
        service_background: None,
        scene: None,
        errors: vec![],
        next_error: 0,
        renames: Default::default(),
        address: None,
        // ux: begin state
        ux,
        // ux: end
    };
    for kind in [FeedKind::Runs, FeedKind::Memory, FeedKind::Checks, FeedKind::Usage, FeedKind::Quota] {
        state.feeds.get_mut(kind).loaded = true;
    }
    for index in board_runs(&state) {
        let run = &state.runs[index];
        state.board.insert(run.session.clone(), BoardEntry {
            text: Some(BoardText {
                recent: "工作進度已更新。".into(),
                next: (run.status != RunStatus::Blocked).then(|| "Continue with the next step.".into()),
                written_unix: 1_793_700_000,
            }),
            status: BoardStatus::Idle,
        });
    }
    state
}

pub fn apply_data_scene(state: &mut AppState, scene: &str) -> bool {
    apply_data_scene_at(state, scene, unix_now())
}

pub fn apply_data_scene_at(state: &mut AppState, scene: &str, now: i64) -> bool {
    use std::time::SystemTime;
    match scene {
        "at-rest" => {
            state.codex_slots=Some(0); state.codex_models.clear(); state.live_models.clear();
            for run in &mut state.runs {
            run.status = RunStatus::Done;
            run.needs.clear();
            for unit in &mut run.units { unit.state = UnitState::Verified; unit.raw_state = "verified".into(); }
            }
        },
        "loading" | "feed-error" | "stale" => {
            for kind in [FeedKind::Runs, FeedKind::Memory, FeedKind::Checks, FeedKind::Usage, FeedKind::Quota] {
                let feed = state.feeds.get_mut(kind);
                feed.loaded = scene == "stale";
                feed.error = (scene != "loading").then(|| ("Could not load data".into(), SystemTime::now()));
            }
            if scene == "stale" {
                for provider in [&mut state.quota.claude, &mut state.quota.codex] {
                    provider.observed_at = Some(now - 604_800);
                    for window in [&mut provider.five_hour, &mut provider.weekly].into_iter().flatten() {
                        window.observed_at = now - 604_800;
                    }
                }
            }
            if scene != "stale" { state.runs.clear(); state.memory.clear(); state.checks.clear(); }
            state.codex_slots = None; state.codex_models.clear(); state.live_models.clear();
        }
        "quota-low" | "quota-out" => {
            use crate::usage::quota::{Window, WindowKind};
            let (claude, codex) = if scene == "quota-low" { (0.12, 0.08) } else { (0.0, 0.0) };
            let reset = now + if scene == "quota-out" { 7_200 } else { 10_800 };
            let window = || Window { kind: WindowKind::FiveHour, used: 0.0, observed_at: now, resets_at: Some(reset), status: None };
            for (provider, left) in [(&mut state.quota.claude, claude), (&mut state.quota.codex, codex)] {
                let window = provider.five_hour.get_or_insert_with(window);
                window.used = 1.0 - left;
                window.observed_at = now;
                window.resets_at = Some(reset);
            }
        }
        "quota-unknown" => state.quota = Default::default(),
        "model-glyphs" => {
            state.codex_slots=Some(16);
            state.codex_models.push(RunningModel { provider:ModelProvider::Codex,model:"gpt-6-luna".into(),count:1 });
            state.live_models.push(RunningModel { provider:ModelProvider::Claude,model:"claude-fable-5-2".into(),count:1 });
        },
        "board-writing" => for entry in state.board.values_mut() { entry.status = BoardStatus::Writing; },
        "board-failed" => for entry in state.board.values_mut() { entry.status = BoardStatus::Failed("Summary could not be written".into()); },
        _ => return false,
    }
    true
}

/// Demo only: one step of work, as a live run takes it. The running unit is verified, the next
/// pending one starts, and the busy module gains a unit, so a capture can show values gliding,
/// a state blending and a new row arriving.
pub fn advance(run: &mut Run) {
    let Some(i) = run.units.iter().position(|u| u.state == UnitState::Running) else { return };
    run.units[i].state = UnitState::Verified;
    run.units[i].raw_state = "verified".into();
    if let Some(j) = (0..run.units.len()).find(|&j| run.units[j].state == UnitState::Pending) {
        run.units[j].state = UnitState::Running;
        run.units[j].raw_state = "running".into();
    }
    let module = run.units[i].module;
    let index = run.units.len();
    run.units.push(Unit {
        id: "u-late-findings".into(),
        title: "Fold the late findings into the summary".into(),
        module,
        state: UnitState::Pending,
        raw_state: "pending".into(),
        attempts: 0,
        files: UnitFiles::default(),
    });
    if let Some(m) = run.modules.get_mut(module) {
        m.units.push(index);
    }
}

#[cfg(test)]
mod usage_tests {
    use super::*;
    use crate::usage::quota::{freshness, level, Freshness, Level, Quotas, Window, WindowKind};
    use std::prelude::v1::test;

    const NOW: i64 = 2_000_000_000;

    fn windows(quotas: &Quotas) -> impl Iterator<Item = &Window> {
        [&quotas.claude.five_hour, &quotas.claude.weekly, &quotas.codex.five_hour, &quotas.codex.weekly]
            .into_iter().flatten()
    }

    #[test]
    fn wall_clock_wrappers_pass_current_now() {
        use std::time::{SystemTime, UNIX_EPOCH};
        let now = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs() as i64;
        let before = now();
        let mut state = state();
        let after = now();
        assert_eq!(windows(&state.quota).count(), 3);
        for window in windows(&state.quota) {
            assert!((before..=after + 5).contains(&window.observed_at));
            assert_eq!(freshness(window, after + 5), Freshness::Fresh);
        }

        for provider in [&mut state.quota.claude, &mut state.quota.codex] {
            if let Some(window)=provider.five_hour.as_mut() { window.observed_at = before - 604_800; }
        }
        assert!(apply_data_scene(&mut state, "quota-low"));
        let after = now();
        assert_eq!(windows(&state.quota).count(), 4);
        for window in windows(&state.quota) {
            assert!((before..=after + 5).contains(&window.observed_at));
            assert_eq!(freshness(window, after + 5), Freshness::Fresh);
        }

        assert!(apply_data_scene(&mut state, "stale"));
        let after = now();
        assert_eq!(windows(&state.quota).count(), 4);
        for window in windows(&state.quota) {
            assert!((before - 604_800..=after + 5 - 604_800).contains(&window.observed_at));
            assert!(matches!(freshness(window, after + 5), Freshness::Stale { .. }));
        }
    }

    #[test]
    fn demo_quotas_are_fresh_at_construction() {
        let state = state_at(NOW);
        assert_eq!(windows(&state.quota).count(), 3);
        for window in windows(&state.quota) {
            assert_eq!(freshness(window, NOW), Freshness::Fresh);
            let reset = match window.kind { WindowKind::FiveHour => 10_800, WindowKind::Weekly => 3 * 86_400 };
            assert_eq!(window.resets_at, Some(NOW + reset));
        }
        assert_eq!(state.quota.claude.five_hour.as_ref().unwrap().used, 1.0 - 0.62);
        assert_eq!(state.quota.claude.weekly.as_ref().unwrap().used, 1.0 - 0.41);
        assert!(state.quota.codex.five_hour.is_none());
        assert_eq!(state.quota.codex.weekly.as_ref().unwrap().used, 1.0 - 0.58);
        assert_eq!(state.codex_slots,Some(state.codex_models.iter().map(|m|m.count).sum()));
    }

    #[test]
    fn quota_low_scene_is_low_and_fresh() {
        let mut state = state_at(NOW - 604_800);
        assert!(apply_data_scene_at(&mut state, "quota-low", NOW));
        for (provider, left) in [(&state.quota.claude, 0.12), (&state.quota.codex, 0.08)] {
            let window = provider.five_hour.as_ref().unwrap();
            assert_eq!(window.used, 1.0 - left);
            assert_eq!(level(1.0 - window.used), Level::Low);
            assert_eq!(freshness(window, NOW), Freshness::Fresh);
        }
    }

    #[test]
    fn quota_out_scene_is_exhausted_with_future_reset() {
        let mut state = state_at(NOW);
        assert!(apply_data_scene_at(&mut state, "quota-out", NOW));
        for provider in [&state.quota.claude, &state.quota.codex] {
            let window = provider.five_hour.as_ref().unwrap();
            assert_eq!(level(1.0 - window.used), Level::Exhausted);
            assert_eq!(freshness(window, NOW), Freshness::Fresh);
            assert_eq!(window.resets_at, Some(NOW + 7_200));
        }
    }

    #[test]
    fn stale_scene_quotas_are_stale() {
        let mut state = state_at(NOW);
        state.quota.codex.five_hour = state.quota.claude.five_hour.clone();
        assert!(apply_data_scene_at(&mut state, "stale", NOW));
        assert_eq!(windows(&state.quota).count(), 4);
        for window in windows(&state.quota) {
            assert!(matches!(freshness(window, NOW), Freshness::Stale { .. }));
        }
    }

    #[test]
    fn old_window_is_stale_negative_control() {
        let window = Window { kind: WindowKind::FiveHour, used: 0.0, observed_at: NOW - 604_800, resets_at: Some(NOW + 10_800), status: None };
        assert!(matches!(freshness(&window, NOW), Freshness::Stale { .. }));
    }

    #[test]
    fn evolve_demo_has_an_absolute_repo_and_varied_history() {
        let preview = evolve_preview();
        assert!(preview.repo.unwrap().is_absolute());
        assert!(!preview.issues.is_empty());
        let runs = evolve_runs();
        assert!(runs.iter().any(|r| r.verdict == Verdict::Improved));
        assert!(runs.iter().any(|r| r.verdict == Verdict::Unknown));
        assert!(runs.windows(2).all(|r| r[0].started_ms >= r[1].started_ms));
    }

    #[test]
    fn sample_claude_models_have_complete_token_counts() {
        let run = sample_run();
        let models: Vec<_> = run.usage.models.iter().filter(|model| model.model.starts_with("claude-")).collect();
        assert_eq!(models.len(), 3);
        for model in models {
            let input = model.input.unwrap();
            let cache_write = model.cache_write.unwrap();
            assert!(input > 0, "{} has no input tokens", model.model);
            assert!(cache_write > 0, "{} has no cache-write tokens", model.model);
            assert_eq!(model.total, Some(input + model.cached.unwrap() + cache_write + model.output.unwrap()));
        }
    }

    #[test]
    fn sample_prices_codex_and_keeps_an_unpriced_model_and_empty_run() {
        let state = state();
        let run = &state.runs[0];
        let priced = run.usage.models.iter().find(|m| m.model.as_ref() == "gpt-6.1-terra").unwrap();
        let expected = crate::usage::price::codex_usd("gpt-6.1-terra", &crate::usage::price::CodexUsage {
            input: priced.input.unwrap() + priced.cached.unwrap(), cached_input: priced.cached.unwrap(), output: priced.output.unwrap(),
        }).unwrap();
        assert_eq!(priced.usd, Some(expected));
        assert!((run.usage.total_usd.unwrap() - 116.12 - expected).abs() < 1e-9);
        assert_eq!(run.usage.unpriced(), vec![SharedString::from("gpt-unknown")]);
        assert!(state.runs.last().unwrap().units.is_empty());
        for model in state.runs.iter().flat_map(|run| &run.usage.models) {
            assert_eq!(model.total, Some(model.input.unwrap() + model.cached.unwrap() + model.cache_write.unwrap_or(0) + model.output.unwrap()));
        }
    }
}

/// The demo's first memory and the notes it links to in the knowledge graph.
fn sample_memory_graph() -> crate::service::protocol::GraphRef {
    let link = |key: &str, kind: &str, label: &str, edge: &str| crate::service::protocol::Neighbour { key: key.into(), kind: kind.into(), label: label.into(), edge: edge.into(), outgoing: true };
    crate::service::protocol::GraphRef {
        key: "entry:48".into(), kind: "entry".into(), source: None, status: "active".into(), revision: 1,
        neighbours: vec![
            link("file:hooks/stop.rs", "file", "hooks/stop.rs", "about"),
            link("module:session/waiting", "module", "session waiting", "about"),
            link("file:goal/status.rs", "file", "goal/status.rs", "about"),
            link("entry:41", "entry", "Page images beat tiled sheets", "related"),
            link("module:orch/turns", "module", "orch turns", "about"),
        ],
        omitted: 0,
    }
}
