use super::*;
use crate::desktop::{
    model::facade::usage::{council_member, CouncilMember},
    ornament::{self, Celestial},
    theme::Tokens,
};

const TABLE: Table = &[
    ("OK", "完成"),
    ("Missing", "缺失"),
    ("Quota", "額度不足"),
    ("Timeout", "逾時"),
    ("Budget cut", "預算截斷"),
    ("Malformed", "格式錯誤"),
    ("Failed", "失敗"),
];
pub(super) fn glyph(pass: u8) -> (&'static str, Celestial) {
    let m = match pass {
        1 => CouncilMember::Astra,
        2 | 4 => CouncilMember::Fable,
        3 => return ("Gemini", Celestial::Gemini),
        _ => return ("", Celestial::Star),
    };
    let (name, glyph, _) = council_member(m);
    (name, glyph)
}
pub(super) fn summary(status: Option<&PaperView>, lang: Lang) -> String {
    let Some(status) = status else {
        return String::new();
    };
    let complete = (1..=4)
        .filter(|number| {
            status
                .passes
                .iter()
                .any(|pass| pass.number == *number && pass.status == "Ok")
        })
        .count();
    let next = (1..=4).find(|&number| {
        !status
            .passes
            .iter()
            .any(|pass| pass.number == number && pass.status == "Ok")
    });
    let Some(number) = next else {
        return match lang {
            Lang::En => "4 of 4 passes complete · Check readiness".into(),
            Lang::ZhTw => "已完成 4 / 4 輪 · 查看就緒檢查".into(),
        };
    };
    let (member, _) = glyph(number);
    let needs_review = status.passes.iter().any(|pass| pass.number == number);
    match (lang, needs_review) {
        (Lang::En, false) => {
            format!("{complete} of 4 passes complete · Next pass {number} · {member}")
        }
        (Lang::En, true) => {
            format!("{complete} of 4 passes complete · Review pass {number} · {member}")
        }
        (Lang::ZhTw, false) => {
            format!("已完成 {complete} / 4 輪 · 接下來第 {number} 輪 · {member}")
        }
        (Lang::ZhTw, true) => format!("已完成 {complete} / 4 輪 · 檢查第 {number} 輪 · {member}"),
    }
}

pub fn render(status: Option<&PaperView>, lang: Lang, t: &Tokens) -> Vec<AnyElement> {
    let Some(s) = status else { return vec![] };
    let mut rows: Vec<_> = (1u8..=4)
        .map(|p| {
            let (name, g) = glyph(p);
            let symbol = match g {
                Celestial::Star => "Star",
                Celestial::Jupiter => "Jupiter",
                Celestial::Gemini => "Gemini",
                _ => "",
            };
            let label = format!("{name} · {symbol}");
            let state = s
                .passes
                .iter()
                .find(|r| r.number == p)
                .map(|r| {
                    i18n::translate(
                        lang,
                        TABLE,
                        match r.status.as_str() {
                            "Ok" => "OK",
                            "Missing" => "Missing",
                            "Quota" => "Quota",
                            "Timeout" => "Timeout",
                            "BudgetCut" => "Budget cut",
                            "Malformed" => "Malformed",
                            _ => "Failed",
                        },
                    )
                    .to_owned()
                })
                .unwrap_or_else(|| "—".into());
            gpui_kit::component::h_flex()
                .id(("paper-pass-slot", p as usize))
                .gap(crate::desktop::theme::space(
                    crate::desktop::theme::Density::default(),
                    crate::desktop::theme::Step::Xs,
                ))
                .child(ornament::celestial(
                    t,
                    g,
                    f32::from(crate::desktop::theme::space(
                        crate::desktop::theme::Density::default(),
                        crate::desktop::theme::Step::Lg,
                    )),
                ))
                .child(
                    div()
                        .id("paper-pass")
                        .test_support()
                        .child(label.clone().test_text(label)),
                )
                .child(state)
                .into_any_element()
        })
        .collect();
    rows.extend(s.review_scores.iter().map(|score| {
        v_flex()
            .w_full()
            .child(marked("paper-review-score", score.title.clone()))
            .children(
                score
                    .findings
                    .iter()
                    .map(|finding| marked("paper-review-finding", finding.clone())),
            )
            .into_any_element()
    }));
    rows
}
