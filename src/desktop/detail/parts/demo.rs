use super::*;

impl Detail {
    /// Demo only: puts the panel into a named state so it can be captured. Words join with `+`.
    pub(super) fn apply_scene(&mut self, scene: &str, cx: &mut Context<Self>) {
        let words: Vec<&str> = scene.split('+').collect();
        let has = |word: &str| words.contains(&word);
        self.narrow = has("narrow");
        self.hold_reads = has("loading");
        for (word, tab) in [("report", DocTab::Report), ("verify", DocTab::Verify), ("review", DocTab::Review)] {
            if has(word) {
                self.tab = tab;
            }
        }
        let links = has("links");
        let files = links || has("files") || has("cut") || has("missing") || has("unreadable") || has("loading");
        let dir = std::env::temp_dir().join("chronos-detail-scene");
        if files {
            let _ = std::fs::create_dir_all(&dir);
        }
        self.state.update(cx, |app, _| {
            if has("waiting") {
                app.current = Some(1);
            }
            if has("blocked") {
                app.current = Some(2);
            }
            let unit_id = [("unit", "pdftext"), ("unreviewed", "d10_scorer"), ("pending", "causal_fix"), ("failed", "causal")]
                .iter()
                .find(|(word, _)| has(word))
                .map(|(_, id)| *id);
            let selection = app.current.and_then(|c| app.runs.get(c)).and_then(|run| {
                if has("lost") {
                    Some(Selection::Unit(9999))
                } else if has("module") {
                    run.modules.iter().position(|m| m.id == "read").map(Selection::Module)
                } else {
                    unit_id.and_then(|id| run.units.iter().position(|u| u.id == id)).map(Selection::Unit)
                }
            });
            if let Some(selection) = selection {
                app.selection = selection;
            }
            let selected = app.selection.clone();
            let Some(run) = app.current.and_then(|c| app.runs.get_mut(c)) else {
                return;
            };
            if has("interjection") {
                run.needs.push(Need {
                    kind: NeedKind::Interjection,
                    title: "Your message is waiting for the next step".into(),
                    note: "順便把 tests/test_pdftext.py 的頁序也驗一下".into(),
                });
            }
            if has("warning") {
                run.warnings.push("units.tsv could not be read; showing the last good copy.".into());
            }
            if has("long") {
                let long = "very_long_token_without_any_spaces_".repeat(12);
                run.decisions.push(long.clone().into());
                run.log.push(LogLine {
                    time: "09:52:00".into(),
                    source: long.clone().into(),
                    text: long.clone().into(),
                    level: LogLevel::Error,
                });
                run.needs.push(Need { kind: NeedKind::Blocked, title: long.clone().into(), note: long.clone().into() });
                for unit in &mut run.units {
                    unit.title = format!("{} {}", unit.title, "一個非常長的單元標題，用來檢查窄版面時是否正常換行與截斷。".repeat(3)).into();
                }
                for module in &mut run.modules {
                    module.purpose = format!("{} {}", module.purpose, "很長的用途說明。".repeat(12)).into();
                }
                if let Some(unit) = run.units.iter_mut().find(|u| u.id == "pdftext") {
                    let lines = format!("{long}\n$ {}\nFAILED tests/test_pdftext.py::test_tile - AssertionError: {}\n", "x".repeat(600), "錯誤訊息".repeat(90));
                    unit.files.verify = Some(TextSource::Inline(lines.repeat(4).into()));
                    let table = format!("# Very long heading {long}\n\nParagraph {long}\n\n```\n{long}\n```\n\n| a | b |\n|---|---|\n| {long} | {long} |\n");
                    unit.files.report = Some(TextSource::Inline(table.into()));
                }
            }
            if !files {
                return;
            }
            let write = |name: &str, body: &str| {
                let path = dir.join(name);
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(&path, body);
                TextSource::Path(path)
            };
            if links {
                run.cwd = Some(dir.clone());
                for name in SCENE_CITED {
                    write(name, "# cited by the scene\n");
                }
            }
            let Selection::Unit(i) = selected else {
                return;
            };
            let Some(unit) = run.units.get_mut(i) else {
                return;
            };
            if has("files") || has("loading") || links {
                unit.files.brief = Some(write("brief.md", SCENE_BRIEF));
                unit.files.report = Some(write("report.md", SCENE_REPORT));
                unit.files.verify = Some(write("verify.log", SCENE_VERIFY));
                unit.files.review = Some(write("review.json", SCENE_REVIEW));
            }
            if has("cut") {
                let body = "2026-11-09 09:41:45 INFO  read_batch  screening 1,467 included, 878 excluded, 5,258 pending 測試資料\n".repeat(36_000);
                unit.files.report = Some(write("huge-report.md", &body));
                unit.files.verify = Some(write("huge-verify.log", &body));
            }
            if has("missing") {
                unit.files.brief = Some(TextSource::Path(dir.join("no-such-file.md")));
                unit.files.report = Some(TextSource::Path(dir.join("no-such-file.md")));
            }
            if has("unreadable") {
                unit.files.report = Some(TextSource::Path(dir.clone()));
            }
        });
    }
}

const SCENE_BRIEF: &str = "GOAL\nModule m01-core passes its ACCEPT test: Shared infrastructure that every later module uses.\n\nSCOPE\n`hf6_study/hf6/core/` (`__init__.py`, `paths.py`, `legacy.py`), `hf6_study/data/manifest.json`\n(all paths relative to E:/codex/ML_RRAM; create parents as needed)\n\nVERIFY\npython -m pytest -q E:/codex/ML_RRAM/hf6_study/hf6/core\n\nCONTEXT\nLegacy sources to import read-only through `legacy.py`: tools/C31/V7/sealed_preflight.py, tools/C31/V7/guard.py.\n\nStudy-wide decisions:\n\n1. **Own directory, own repo.** The whole study lives in `ML_RRAM/hf6_study/`.\n2. **Python layout.** Package `hf6` at `hf6_study/hf6/`, one subpackage per module.\n";
const SCENE_REPORT: &str = "# 結果\n\n把頁面算圖改走快取，並補上版面測試。\n\n- 改動 `src/pdftext/render.py:42` 的 `render_page`，快取鍵加上 dpi\n- 新增 tests/test_pdftext.py::test_tile 與 tests/test_cache.py:17\n- 18 tests passed\n- SCOPE 之外沒有改動；C:/Windows/win.ini 與 ../outside/notes.md 不在專案內，不會變成連結\n\n```text\nrender_page(pdf, sha, page, cache, dpi=300)\n```\n\n詳見 [說明](https://example.com/notes)。\n";
const SCENE_VERIFY: &str = "$ python -m pytest tests/test_pdftext.py -q\r\n..................\t[100%]\r\n\u{1b}[32m18 passed\u{1b}[0m in 2.41s\r\n  File \"src/pdftext/render.py\", line 42, in render_page\r\nprogress 10%\rprogress 100%\n";
/// Files the scene's documents cite, created in its folder so the links lead somewhere.
const SCENE_CITED: [&str; 5] = [
    "src/pdftext/render.py",
    "tests/test_pdftext.py",
    "tests/test_cache.py",
    "tests/bridge_tools.rs",
    "tests/adoption_doc.rs",
];
const SCENE_REVIEW: &str = "{\"unit\":\"bridge-no-gemini\",\"verdict\":\"pass\",\"findings\":[{\"check\":\"untested\",\"severity\":\"minor\",\"location\":\"tests/bridge_tools.rs\",\"evidence\":\"bridge_status description not asserted\",\"fix\":\"assert description\"},{\"severity\":\"minor\",\"file\":\"tests/adoption_doc.rs\",\"text\":\"14/167 label not tied to figure\"}]}";

#[cfg(test)]
mod accept {
    use super::SCENE_BRIEF;
    use std::path::{Component, Path};
    use std::prelude::v1::test;

    #[test]
    fn detail_demo_brief_uses_workspace_relative_paths() {
        let verify_target = SCENE_BRIEF
            .lines()
            .find_map(|line| line.strip_prefix("python -m pytest -q "));
        let has_rooted_path = SCENE_BRIEF.split_whitespace().any(|word| {
            let path = Path::new(word.trim_matches(['`', '(', ')', ',', ';']));
            matches!(path.components().next(), Some(Component::Prefix(_) | Component::RootDir))
        });
        assert_eq!(
            (verify_target, has_rooted_path),
            (Some("hf6_study/hf6/core"), false),
            "the Detail demo brief must use workspace-relative paths in scope and verification"
        );
    }
}
