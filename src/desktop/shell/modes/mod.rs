mod adapter;
mod routine;
pub use routine::RoutinePage;
mod chat;
mod plaza;
mod quick;
pub use chat::ChatPage;
pub use plaza::PlazaPage;
pub use quick::QuickTaskPage;

use crate::desktop::{
    components::{
        panel::{Panel, PanelState},
        Button, ButtonVariant, Notification, NotificationKind, TextArea, TextAreaEvent,
        TextAreaState, Tokened as _, Tokens, VirtualList, VirtualListHandle,
    },
    data::Feed,
    i18n::{translate, Lang, Table},
    model::AppState,
    theme::{self, Step, TypeSize},
    ux::seams::{ModeEngine, Speaker},
};
use gpui_kit::{
    base::{TestSupportExt as _, TestTextExt as _},
    component::{h_flex, v_flex},
    *,
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
const T: Table = &[
    ("Load earlier", "載入較早對話"),
    ("Back", "返回"),
    ("Mode service unavailable", "模式服務無法使用"),
    ("Send", "送出"),
    ("Make it a quick task", "轉為快速任務"),
    ("Make it a wish", "轉為願望"),
    ("Start", "開始"),
    ("Review", "審查"),
    ("Queued", "佇列中"),
    ("Building", "建置中"),
    ("Verifying", "驗證中"),
    ("Reviewing", "審查中"),
    ("Done", "完成"),
    ("Failed", "失敗"),
    ("Round", "輪流發言"),
    ("Debate", "辯論"),
    ("Vote", "表決"),
    ("Pin", "釘選"),
    ("You", "你"),
    ("Chat", "對話"),
    ("Quick task", "快速任務"),
    ("Plaza", "廣場討論"),
];
fn tr(lang: Lang, key: &'static str) -> &'static str {
    translate(lang, T, key)
}
fn service(state: &Entity<AppState>, cx: &App) -> Option<Arc<dyn ModeEngine>> {
    state.read(cx).ux.seams.modes.clone()
}
fn marked(id: &'static str, text: String) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .child(text.clone().test_text(text))
}
fn name(s: Speaker) -> &'static str {
    match s {
        Speaker::You => "You",
        Speaker::Core => "Core",
        Speaker::Astra => "Astra",
        Speaker::Fable => "Fable",
        Speaker::Argon => "Argon",
    }
}
fn display_name(s: Speaker, lang: Lang) -> &'static str {
    if s == Speaker::You {
        tr(lang, "You")
    } else {
        name(s)
    }
}
fn glyph(s: Speaker) -> &'static str {
    match s {
        Speaker::You => "•",
        Speaker::Core => "⧖",
        Speaker::Astra => "✦",
        Speaker::Fable => "♃",
        Speaker::Argon => "∥",
    }
}
pub(super) fn seat_label(s: Speaker) -> String {
    format!("{} {}", glyph(s), name(s))
}
fn unique(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    format!("{}-{}", prefix, NEXT.fetch_add(1, Ordering::Relaxed))
}
/// Components-based page chrome shared by the mode pages.
pub(super) fn back_button(state: Entity<AppState>, lang: Lang, t: &Tokens) -> impl IntoElement {
    let label = tr(lang, "Back");
    Button::new("page-back", label, t)
        .variant(ButtonVariant::Secondary)
        .accessibility_label(label)
        .on_click(move |_, _, cx| state.update(cx, |s, cx| s.close_page(cx)))
        .test_text(label)
}
/// A page shown when the mode service is not wired; it still names its page root.
pub(super) fn unavailable_page(
    state: Entity<AppState>,
    lang: Lang,
    id: &'static str,
    cx: &App,
) -> AnyElement {
    let t = cx.tokens();
    let d = theme::density(cx);
    let text = tr(lang, "Mode service unavailable");
    v_flex()
        .id(id)
        .test_support()
        .size_full()
        .p(theme::space(d, Step::Xl))
        .gap(theme::space(d, Step::Md))
        .text_color(t.text)
        .child(back_button(state, lang, &t))
        .child(text.test_text(text))
        .into_any_element()
}
/// Keeps an injected render failure visible until the panel's retry is clicked
/// (the same rule as doctor/storage.rs), so the retry action cannot vanish under the pointer.
#[derive(Default)]
pub(super) struct PanelGuard {
    panic_pending: bool,
}
impl PanelGuard {
    pub(super) fn state(&mut self, panel: &str, state: PanelState, cx: &App) -> PanelState {
        let active = crate::desktop::data::faults::active(panel, cx)
            == Some(crate::desktop::data::faults::Fault::Panic);
        if active {
            self.panic_pending = true;
        }
        if self.panic_pending && !active {
            PanelState::Failed {
                reason: "Panel rendering failed".into(),
            }
        } else {
            state
        }
    }
    pub(super) fn retried(&mut self) {
        self.panic_pending = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn every_speaker_glyph_is_monochrome_text() {
        let speakers = [
            Speaker::You,
            Speaker::Core,
            Speaker::Astra,
            Speaker::Fable,
            Speaker::Argon,
        ];
        theme::tests::assert_monochrome(&speakers.map(glyph));
    }

    #[test]
    fn mode_copy_is_bilingual_and_unique() {
        let mut keys = std::collections::HashSet::new();
        for (en, zh) in T {
            assert!(keys.insert(*en));
            assert_ne!(en, zh);
            assert!(!zh.is_empty());
        }
        for key in [
            "Back",
            "Mode service unavailable",
            "Send",
            "Make it a quick task",
            "Make it a wish",
            "Start",
            "Review",
            "Queued",
            "Building",
            "Verifying",
            "Reviewing",
            "Done",
            "Failed",
            "Round",
            "Debate",
            "Vote",
            "Pin",
            "You",
            "Chat",
            "Quick task",
            "Plaza",
        ] {
            assert!(keys.contains(key), "{key}");
        }
    }
}

fn list_handle(count: usize, cx: &App) -> VirtualListHandle {
    VirtualListHandle::uniform(count, f32::from(theme::row_height(theme::density(cx))) * 2.)
}
fn error_notice(error: Option<String>, id: &'static str, t: &Tokens) -> Option<AnyElement> {
    error.map(|text| {
        div()
            .id(id)
            .test_support()
            .child(
                Notification::new(
                    SharedString::from(format!("notice:{id}")),
                    text.clone(),
                    NotificationKind::Error,
                    t,
                )
                .test_text(text),
            )
            .into_any_element()
    })
}
