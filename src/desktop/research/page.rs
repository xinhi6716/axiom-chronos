use super::{
    load_text, marked, primary_action, tab_label, tr, view_state_text, LoadState, ManifestSource,
    PrimaryAction, ResearchPage, Tab,
};
use crate::desktop::{
    components::{Button, TextField},
    i18n::Lang,
    theme::{self, Density, Step, Tokened as _},
};
use gpui_kit::{
    base::{TestSupportExt as _, TestTextExt as _},
    prelude::FluentBuilder as _,
    *,
};

impl ResearchPage {
    fn render_content(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = *cx.global::<Lang>();
        let colors = cx.tokens();
        let wb = self.wb.read(cx);
        let ready_map = if matches!(wb.load, LoadState::Ready) {
            wb.blocker.as_ref()
        } else {
            None
        };
        let blocked = ready_map.and_then(|(en, zh)| match lang {
            Lang::En => en.clone(),
            Lang::ZhTw => zh.clone(),
        });
        let primary = primary_action(&wb.load, ready_map.is_some(), blocked.is_some());
        let blocker = if ready_map.is_some() {
            blocked.unwrap_or_else(|| tr(lang, "Nothing is blocking this research").into())
        } else if matches!(
            wb.load,
            LoadState::Opening | LoadState::Indexing { .. } | LoadState::Ready
        ) {
            tr(lang, "Reading the research...").into()
        } else {
            load_text(&wb.load, lang)
        };
        let title = wb
            .located
            .as_ref()
            .map(|l| l.title.clone())
            .unwrap_or_else(|| tr(lang, "Research").into());
        let info = wb.located.as_ref().map(|l| {
            let source = match &l.source {
                ManifestSource::File => tr(lang, "Manifest file").to_string(),
                ManifestSource::Adapter { name } => format!("{}: {name}", tr(lang, "Adapter")),
            };
            format!("{} · {}", l.version, source)
        });
        let load = load_text(&wb.load, lang);
        let current = wb.tab;
        let ready = matches!(wb.load, LoadState::Ready);
        let no_research = matches!(wb.load, LoadState::NoResearch);
        let view_state = view_state_text(&wb.tab_view(current), lang);
        let recent = wb.prefs.recent.clone();
        let notice = wb.visible_notice(lang);
        let panel: AnyElement = match current {
            Tab::Map => self.map.clone().into_any_element(),
            Tab::Sources => self.sources.clone().into_any_element(),
            Tab::Evidence => self.evidence.clone().into_any_element(),
            Tab::Dataset => self.dataset.clone().into_any_element(),
            Tab::Exports => self.exports.clone().into_any_element(),
        };
        let mut rail = div()
            .flex()
            .gap(theme::space(Density::default(), Step::Sm))
            .border_b_1()
            .border_color(colors.orbit);
        for tab in [
            Tab::Map,
            Tab::Sources,
            Tab::Evidence,
            Tab::Dataset,
            Tab::Exports,
        ] {
            let id = format!("research-tab-{}", tab.key());
            let handle = self.wb.clone();
            rail = rail.child(
                div()
                    .id(SharedString::from(format!(
                        "action:research.{}.open",
                        tab.key()
                    )))
                    .test_support()
                    .child(
                        div()
                            .id(SharedString::from(id))
                            .test_support()
                            .cursor_pointer()
                            .p(theme::space(Density::default(), Step::Sm))
                            .text_color(if current == tab {
                                colors.gold
                            } else {
                                colors.text
                            })
                            .when(current == tab, |d| d.border_b_2().border_color(colors.gold))
                            .child(tr(lang, tab_label(tab)).test_text(tr(lang, tab_label(tab))))
                            .on_click(move |_, _, cx| {
                                handle.update(cx, |wb, cx| wb.set_tab(tab, cx))
                            }),
                    ),
            );
        }
        let mut list = div().flex().flex_col();
        let isolated = crate::desktop::targets::place::installed(cx).is_some();
        for (i, r) in recent.into_iter().enumerate() {
            let title = if isolated {
                r.root.file_name().unwrap_or_default().to_string_lossy().into_owned()
            } else {
                r.root.display().to_string()
            };
            let handle = self.wb.clone();
            list = list.child(
                div()
                    .id(SharedString::from(format!("research-recent-{i}")))
                    .test_support()
                    .cursor_pointer()
                    .child(title.clone().test_text(title))
                    .on_click(move |_, _, cx| handle.update(cx, |wb, cx| wb.open(r.clone(), cx))),
            );
        }
        div()
            .flex()
            .flex_col()
            .id("research-page")
            .test_support()
            .size_full()
            .overflow_y_scroll()
            .p(theme::space(Density::default(), Step::Xl))
            .gap(theme::space(Density::default(), Step::Md))
            .text_color(colors.text)
            .child(
                div()
                    .id("action:research.back")
                    .test_support()
                    .flex()
                    .items_start()
                    .child(
                        Button::new("research-back", tr(lang, "Back"), &colors).on_click({
                            let state = self.state.clone();
                            move |_, _, cx| state.update(cx, |s, cx| s.close_page(cx))
                        }),
                    ),
            )
            .child(title)
            .children(info)
            .when(!no_research && ready_map.is_none(), |page| {
                page.child(marked("research-blocker", blocker.clone()))
            })
            .when(!no_research, |page| page.child(
                div().flex().flex_wrap().items_center()
                    .gap(theme::space(Density::default(), Step::Sm))
                    .when(ready_map.is_some(), |row| {
                        row.child(div().text_color(colors.gold).font_weight(FontWeight::MEDIUM)
                            .child(marked("research-blocker", blocker)))
                    })
                    .when(primary != PrimaryAction::Open, |row| {
                        row.child(
                            Button::new("research-primary", tr(lang, primary.label()), &colors).on_click(
                                cx.listener(move |this, _, window, cx| match primary {
                                    PrimaryAction::Retry => this.wb.update(cx, |wb, cx| wb.refresh(cx)),
                                    PrimaryAction::Blocker => {
                                        this.wb.update(cx, |wb, cx| wb.set_tab(Tab::Map, cx))
                                    }
                                    PrimaryAction::Freeze => {
                                        this.wb.update(cx, |wb, cx| wb.set_tab(Tab::Exports, cx))
                                    }
                                    PrimaryAction::Open => {
                                        this.path.read(cx).focus_handle(cx).focus(window, cx)
                                    }
                                }),
                            ),
                        )
                    }),
            ).child(marked("research-load", load)))
            .children(notice.map(|text| marked("research-notice", text)))
            .child(rail)
            .children(if ready {
                view_state.map(|text| marked("research-view-state", text))
            } else {
                None
            })
            .child(
                div()
                    .id(SharedString::from(format!(
                        "research.{}.panel",
                        current.key()
                    )))
                    .test_support()
                    .w_full()
                    .child(panel),
            )
            .child(tr(lang, "Research folder"))
            .child({
                let path = self.path.clone();
                div()
                    .id("research-open-path")
                    .test_support()
                    .on_click(move |_, window, cx| path.read(cx).focus_handle(cx).focus(window, cx))
                    .child(TextField::new(
                        "research-open-path-field",
                        &self.path,
                        &colors,
                    ))
            })
            .child(tr(lang, "Store folder (optional)"))
            .child({
                let store = self.store.clone();
                div()
                    .id("research-open-store")
                    .test_support()
                    .on_click(move |_, window, cx| {
                        store.read(cx).focus_handle(cx).focus(window, cx)
                    })
                    .child(TextField::new(
                        "research-open-store-field",
                        &self.store,
                        &colors,
                    ))
            })
            .child(
                div().id("action:research.open").test_support().child(
                    Button::new("research-open-button", tr(lang, "Open"), &colors)
                        .on_click(cx.listener(|this, _, window, cx| this.open_form(window, cx))),
                ),
            )
            .child(tr(lang, "Recent"))
            .child(list)
    }
}

impl Render for ResearchPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let feed = self.wb.read(cx).page_feed.clone();
        let mut state = feed.snapshot().state;
        let active = crate::desktop::data::faults::active("research.page", cx)
            == Some(crate::desktop::data::faults::Fault::Panic);
        if active && state == crate::desktop::components::panel::PanelState::Ready {
            self.panic_pending = true;
        }
        if self.panic_pending && !active {
            state = crate::desktop::components::panel::PanelState::Failed {
                reason: "panel rendering failed".into(),
            };
        }
        let handle = cx.entity().clone();
        crate::desktop::components::panel::Panel::new("research.page", &state)
            .retry(cx.listener(|this, _, _, cx| {
                this.panic_pending = false;
                this.wb.read(cx).page_feed.retry();
                cx.notify();
            }))
            .content(move |_, cx| {
                handle.update(cx, |this, cx| this.render_content(cx).into_any_element())
            })
    }
}
