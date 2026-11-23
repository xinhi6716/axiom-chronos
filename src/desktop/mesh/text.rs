use super::TitleSource;
use crate::desktop::i18n::{self, Lang, Table, tr};
use crate::desktop::model::{MenuAction, Phase, Run, RunStatus, Stage};
use gpui_kit::{App, SharedString};

pub(super) struct PlainTitle {
    pub(super) shown: SharedString,
    pub(super) original: Option<SharedString>,
}
pub(super) fn plain_title(cx: &App, title: &SharedString) -> PlainTitle {
    let (shown, original) = cx.try_global::<TitleSource>()
        .map_or_else(|| (title.clone(), None), |source| (source.0)(cx, title));
    PlainTitle { shown, original }
}

pub(super) fn stage_role(stage: &str) -> Option<&'static str> {
    match stage { "Astra" => Some("astra"), "Critic" => Some("critic"), "Architect" => Some("architect"), _ => None }
}

pub(super) fn menu_label(action: MenuAction, lang: Lang) -> &'static str {
    let key = match action {
        MenuAction::OpenRun => "Open", MenuAction::Resume => "Resume", MenuAction::OpenFolder => "Open folder",
        MenuAction::CopySessionId => "Copy session id", MenuAction::OpenDetail => "Open details",
        MenuAction::CopyText | MenuAction::CopyMemory => "Copy", MenuAction::CommentOn => "Comment on this item",
        MenuAction::CorrectMemory => "Correct…", MenuAction::DeleteMemory => "Delete…",
    };
    i18n::translate(lang, &[("Open", "開啟"), ("Resume", "接續"), ("Open folder", "開啟資料夾"),
        ("Copy session id", "複製工作階段 ID"), ("Open details", "開啟詳細資料"), ("Copy", "複製"),
        ("Comment on this item", "評論此項目"), ("Correct…", "修正…"), ("Delete…", "刪除…")], key)
}

pub(super) const TABLE: Table = &[
    // p8: begin
    ("Write paper", "撰寫論文"),
    // p8: end
    ("Loading the plan…", "正在載入計畫…"),
    ("Try again", "重試"),
    ("Running: a unit is being worked on now", "執行中：單元目前正在處理。"),
    ("Built: a unit is ready for verification", "已建造：單元等待驗收。"),
    ("Failed: a unit needs attention", "失敗：單元需要處理。"),
    ("Verified: a unit has passed verification", "已驗收：單元通過驗收。"),
    ("Pending: a unit is waiting to start", "待處理：單元等待開始。"),
    ("verified", "已驗收"),
    ("pending", "待處理"),
    ("No wish to show", "還沒有願望"),
    ("Make a wish and its work appears here as a live graph.", "許願之後，這裡會即時畫出工作的進展。"),
    ("Make a wish", "許願"),
    ("Astra is planning…", "Astra 正在規劃…"),
    ("The critic is checking the plan…", "第二審正在檢查計畫…"),
    ("The architect is splitting the work into modules…", "正在把工作切成模組…"),
    ("Getting ready…", "正在準備…"),
    ("Waiting for the background batch…", "正在等待背景批次…"),
    ("Waiting for the usage limit to reset…", "正在等待用量額度恢復…"),
    ("It stopped before a plan was made.", "在做出計畫之前就停止了。"),
    ("Stopped before a plan was made.", "在計畫完成前就停下了。"),
    ("This run ended without a plan.", "這次執行沒有產生計畫就結束了。"),
    ("Modules and units appear here once the plan is ready.", "計畫完成後，模組和單元會出現在這裡。"),
    ("Attempt {a}", "第 {a} 次嘗試"),
    ("Module {a}", "模組 {a}"),
    ("Depends on {a}", "相依於 {a}"),
    ("{a} of {b} verified", "{b} 個裡有 {a} 個已驗收"),
    ("{a} verified units of {b}", "{b} 的 {a} 個已驗收單元"),
    ("{a} pending units of {b}", "{b} 的 {a} 個待處理單元"),
    ("Click to list them in the graph", "點一下在圖上展開"),
    ("Stage: {a}", "階段：{a}"),
    ("Click to return to the overview", "點一下回到總覽"),
    ("and {a} more", "還有 {a} 個"),
    ("Not verified", "尚未驗收"),
    ("All {a} units verified", "{a} 個單元全部驗收"),
    ("{a} of {b} units verified", "{b} 個單元中有 {a} 個已驗收"),
    ("Passed", "通過"),
    ("Not run", "未執行"),
    ("Cost", "成本"),
    ("Time", "用時"),
    ("Open report", "開啟報告"),
    ("Memory", "記憶"),
    ("Zoom out (Ctrl and the wheel)", "縮小（Ctrl 加滾輪）"),
    ("Zoom in (Ctrl and the wheel)", "放大（Ctrl 加滾輪）"),
    ("Back to true size", "回到原始大小"),
    ("Fit", "全覽"),
    ("Frame everything (F)", "把整張圖放進畫面（F）"),
];

pub(super) fn fmt_ab(text: &str, a: impl ToString, b: impl ToString) -> String {
    text.replace("{a}", &a.to_string()).replace("{b}", &b.to_string())
}

pub(super) fn fmt_a(text: &str, a: impl ToString) -> String {
    text.replace("{a}", &a.to_string())
}

fn stage_key(name: &str) -> Option<&'static str> {
    ["Astra", "Critic", "Architect", "Build", "Full test", "Memory", "Report"]
        .into_iter()
        .find(|key| *key == name)
}

pub(super) fn stage_label(cx: &App, name: &SharedString) -> SharedString {
    match stage_key(name) {
        Some(key) => tr(cx, TABLE, key).into(),
        None => name.clone(),
    }
}

pub(super) fn current_stage(run: &Run) -> Option<&Stage> {
    run.stages.iter().find(|s| s.phase == Phase::Running)
}

pub(super) fn planning_line(run: &Run) -> &'static str {
    match run.status {
        RunStatus::Blocked => return "Stopped before a plan was made.",
        RunStatus::Waiting => return "Waiting for the background batch…",
        RunStatus::LimitWait => return "Waiting for the usage limit to reset…",
        RunStatus::Interrupted => return "It stopped before a plan was made.",
        RunStatus::Done => return "This run ended without a plan.",
        RunStatus::Active => {}
    }
    match current_stage(run).map(|s| s.name.as_ref()) {
        Some("Astra") => "Astra is planning…",
        Some("Critic") => "The critic is checking the plan…",
        Some("Architect") => "The architect is splitting the work into modules…",
        _ => "Getting ready…",
    }
}
