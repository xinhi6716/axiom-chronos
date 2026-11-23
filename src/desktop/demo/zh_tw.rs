//! zh-TW text for the demo's sample data, so a zh-TW demo reads as one language. Only the demo's
//! own sentences change; ids, paths, model names and the shape of the data stay as they are.
use crate::desktop::i18n::Lang;
use crate::desktop::model::AppState;

/// The demo sentence in `lang`; a sentence the demo does not own comes back unchanged.
pub fn word(_lang: Lang, text: &'static str) -> &'static str {
    text
}

/// Rewrites the demo's own sentences in `state` into `lang`.
pub fn localize(_state: &mut AppState, _lang: Lang) {}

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
            out.extend(m.graph.iter().flat_map(|g| g.neighbours.iter().filter(|n| n.kind == "entry").map(|n| n.label.clone())));
        }
        let version = |d: &str| d.split(' ').next().is_some_and(|w| w.contains('-') || w.starts_with(|c: char| c.is_ascii_digit() || c == '~'));
        out.extend(state.checks.iter().filter(|c| c.detail.contains(' ') && !version(&c.detail)).map(|c| c.detail.to_string()));
        if let Some(approvals) = &state.ux.seams.approvals {
            out.extend(approvals.pending().into_iter().flat_map(|c| [c.action, c.target, c.scope]));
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
