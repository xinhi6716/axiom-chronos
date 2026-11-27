//! zh-TW text for the demo's sample data, so a zh-TW demo reads as one language. Only the demo's
//! own sentences change; ids, paths, model names and the shape of the data stay as they are.
use crate::desktop::i18n::Lang;
use crate::desktop::model::AppState;

use gpui_kit::SharedString;

/// The demo's own sentences and their zh-TW text.
const WORDS: &[(&str, &str)] = &[
    ("Build artifacts", "建置產物"),
    ("Page image cache", "頁面影像快取"),
    ("Worker logs", "工作代理紀錄"),
    ("Session transcripts", "工作階段逐字紀錄"),
    ("14 min", "14 分鐘"),
    ("10 findings ruled", "已裁定 10 項發現"),
    ("13 modules", "13 個模組"),
    ("Paths, hashing and shared I/O", "路徑、雜湊與共用輸入輸出"),
    ("Model calls with a cache", "使用快取呼叫模型"),
    ("Page text and page images", "頁面文字與圖片"),
    ("Find and dedupe PDFs", "尋找並去除重複的 PDF"),
    ("Record schema", "紀錄格式"),
    ("Check citations against pages", "對照頁面檢查引用"),
    ("Screen and read papers", "篩選並閱讀論文"),
    ("Compare reader models", "比較閱讀模型"),
    ("Build the dataset", "建立資料集"),
    ("Process features", "處理特徵"),
    ("Analysis protocol", "分析流程"),
    ("Causal models", "因果模型"),
    ("Six candidate recipes", "六組候選方案"),
    ("Usage limit reset; resuming the dispatcher", "用量限制已重設，繼續執行 dispatcher"),
    ("Screening: 1,467 included, 878 excluded, 5,258 pending", "篩選：納入 1,467，排除 878，待處理 5,258"),
    ("VERIFY passed", "VERIFY 通過"),
    ("Review failed: 1 major finding", "審查未通過：1 項重大問題"),
    ("Reader decision still waiting for the benchmark", "閱讀模型的決定仍在等待基準測試"),
    ("Background batch running", "背景批次執行中"),
    ("Progress in reports/progress.json. The batch writes reports/done.flag when it ends. Resume with axiom wish --resume.",
        "進度記錄在 reports/progress.json；批次結束時會寫入 reports/done.flag。用 axiom wish --resume 繼續。"),
    ("Migrate billing exports to the new schema", "將帳務匯出遷移到新的資料格式"),
    ("A production credential is needed", "需要正式環境的憑證"),
    ("The migration test reads the staging database. Provide STAGING_DSN, then resume.", "遷移測試會讀取 staging 資料庫。請提供 STAGING_DSN 後再繼續。"),
    ("Stop hook blocks idle turns", "Stop hook 讓閒置回合無法結束"),
    ("While a goal is active the Stop hook refuses to end the turn, so long waits turn into polling. A waiting status lets the session end.",
        "目標進行中時，Stop hook 不讓回合結束，長時間等待就變成輪詢。改用等待狀態，對話就能結束。"),
    ("Page images beat tiled sheets", "單頁圖片勝過拼貼圖"),
    ("Single pages at 300 dpi, eight per call, cost less than 2x2 tiles because tiles are downscaled and need more tokens per page.",
        "300 dpi 單頁圖片每次送八張，比 2x2 拼貼便宜，因為拼貼會被縮小，每頁需要更多 token。"),
    ("Read every PDF page and keep the original page numbers", "閱讀每一頁 PDF 並保留原始頁碼"),
    ("CRLF breaks doc tests on Linux", "CRLF 讓 Linux 上的文件測試失敗"),
    ("Read documents tolerating CRLF and write them with LF.", "讀取文件時容許 CRLF，寫出時一律用 LF。"),
    ("Fix the failing Linux tests", "修好失敗的 Linux 測試"),
    ("session waiting", "工作階段等待"),
    ("orch turns", "編排回合"),
    ("Not installed (optional)", "未安裝（選用）"),
    ("SQLite 3.46.0 with trigram", "SQLite 3.46.0（含 trigram）"),
    ("Review the reader pipeline", "審查閱讀流程"),
    ("Keep source PDFs local during analysis.", "分析期間原始 PDF 留在本機。"),
    ("Reader worker terminal", "閱讀工作者終端機"),
    ("Publish", "發布"),
    ("Research report", "研究報告"),
    ("Report files only", "僅限報告檔案"),
    ("Verification failed; inspect the causal model report.", "驗證未通過；請查看因果模型報告。"),
    ("Produce a verified research report", "產出經過驗證的研究報告"),
    ("Reader and analysis pipeline", "閱讀與分析流程"),
    ("Keep source papers local", "原始論文留在本機"),
    ("All verification checks pass", "所有驗證檢查都通過"),
    ("Review the day's changes", "檢閱當天的變更"),
];

fn zh(text: &str) -> Option<&'static str> {
    WORDS.iter().find(|(en, _)| *en == text).map(|(_, zh)| *zh)
}

/// The demo sentence in `lang`; a sentence the demo does not own comes back unchanged.
pub fn word(lang: Lang, text: &'static str) -> &'static str {
    if lang == Lang::ZhTw { zh(text).unwrap_or(text) } else { text }
}

/// A demo sentence, or a demo sentence and an id after ": ", in zh-TW.
fn rewrite(text: &mut SharedString) {
    let found = zh(text).map(str::to_owned).or_else(|| {
        let (head, id) = text.split_once(": ")?;
        zh(head).map(|head| format!("{head}: {id}"))
    });
    if let Some(found) = found { *text = found.into(); }
}

fn rewrite_string(text: &mut String) {
    let mut shared: SharedString = text.clone().into();
    rewrite(&mut shared);
    *text = shared.to_string();
}

/// Rewrites the demo's own sentences in `state` into `lang`, and rebuilds the demo's fakes so
/// their cards speak it too.
pub fn localize(state: &mut AppState, lang: Lang) {
    if lang != Lang::ZhTw {
        return;
    }
    for run in &mut state.runs {
        rewrite(&mut run.wish);
        run.stages.iter_mut().filter_map(|s| s.note.as_mut()).for_each(rewrite);
        run.modules.iter_mut().for_each(|m| rewrite(&mut m.purpose));
        run.units.iter_mut().for_each(|u| rewrite(&mut u.title));
        run.needs.iter_mut().for_each(|n| { rewrite(&mut n.title); rewrite(&mut n.note); });
        run.log.iter_mut().for_each(|l| rewrite(&mut l.text));
    }
    for m in &mut state.memory {
        rewrite(&mut m.title);
        rewrite(&mut m.body);
        rewrite(&mut m.wish);
        m.graph.iter_mut().flat_map(|g| g.neighbours.iter_mut()).filter(|n| n.kind != "file").for_each(|n| rewrite_string(&mut n.label));
    }
    state.checks.iter_mut().for_each(|c| rewrite(&mut c.detail));
    state.ux.seams = crate::desktop::ux::Seams::for_runs(&state.runs, lang);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn cjk(text: &str) -> bool {
        text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    }

    fn shown(state: &AppState) -> Vec<String> {
        let mut out = Vec::new();
        for run in &state.runs {
            out.push(run.wish.to_string());
            out.extend(run.stages.iter().filter_map(|s| s.note.as_ref().map(|n| n.to_string())));
            out.extend(run.modules.iter().map(|m| m.purpose.to_string()));
            out.extend(run.units.iter().map(|u| u.title.to_string()));
            out.extend(run.needs.iter().flat_map(|n| [n.title.to_string(), n.note.to_string()]));
            out.extend(run.log.iter().map(|l| l.text.to_string()));
        }
        for m in &state.memory {
            out.extend([m.title.to_string(), m.body.to_string(), m.wish.to_string()]);
            out.extend(m.graph.iter().flat_map(|g| g.neighbours.iter().filter(|n| n.kind != "file").map(|n| n.label.clone())));
        }
        let version = |d: &str| d.split(' ').next().is_some_and(|w| w.contains('-') || w.starts_with(|c: char| c.is_ascii_digit() || c == '~'));
        out.extend(state.checks.iter().filter(|c| c.detail.contains(' ') && !version(&c.detail)).map(|c| c.detail.to_string()));
        if let Some(approvals) = &state.ux.seams.approvals {
            out.extend(approvals.pending().into_iter().flat_map(|c| [c.action, c.target, c.scope]));
        }
        if let Some(routines) = &state.ux.seams.routines {
            out.extend(routines.list().expect("the demo's routines").into_iter().map(|r| r.name.to_string()));
        }
        out
    }

    #[test]
    fn a_zh_tw_demo_reads_as_one_language() {
        let mut state = crate::desktop::demo::state();
        localize(&mut state, Lang::ZhTw);
        let english: Vec<String> = shown(&state).into_iter().filter(|t| !t.is_empty() && !cjk(t)).collect();
        assert!(english.is_empty(), "the zh-TW demo still shows English sentences: {english:?}");
        assert_eq!(word(Lang::ZhTw, "Publish"), "發布");
    }

    #[test]
    fn an_english_demo_keeps_its_data_as_it_is() {
        let before = crate::desktop::demo::state();
        let mut after = crate::desktop::demo::state();
        localize(&mut after, Lang::En);
        assert_eq!(shown(&after), shown(&before));
        assert_eq!(word(Lang::En, "Publish"), "Publish");
        assert_eq!(word(Lang::ZhTw, "not a demo sentence"), "not a demo sentence");
    }
}
