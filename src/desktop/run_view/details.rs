//! The overview board, live activity, notices, details panel and Run header.
use super::*;

const ONE_LINE_CHARS: usize = 400;
const TOOLTIP_CHARS: usize = 600;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, IconName, Sizable as _, WindowExt as _};
use gpui_kit::component::ElementExt as _;
use gpui_kit::base::TestSupportExt as _;

impl RunView {
    pub(super) fn with_overview(&self, content: AnyElement, run: &Run, selection: &Selection, driver: &mut motion::Driver, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let app = self.state.read(cx);
        let lang = *cx.global::<Lang>();
        let runs = board::board_runs(app, &settings::Store::current(cx).ux, lang);
        let strip = board::strip_decisions(app, &runs, lang, &board::shown(cx));
        let d = theme::density(cx);
        let padding = f32::from(theme::space(d, Step::Sm));
        let height = self.overview_height.get();
        let layout_height = layout_height(height, app.ux.seams.interjections.is_some(), padding);
        let layout = board_layout(layout_height, runs.len(), strip.len(), padding)
            .filter(|_| *selection == Selection::None);
        let measured_height = self.overview_height.clone();
        let board = layout.map(|layout| {
            let levels: std::collections::HashMap<SharedString, f32> = runs.iter()
                .map(|&i| { let key = app.runs[i].session.clone(); let value = self.glows.value(&key, driver); (key, value) }).collect();
            let lift = |key: &SharedString| levels.get(key).copied().unwrap_or(0.0);
            let weak = cx.weak_entity();
            let hover = std::rc::Rc::new(move |key: SharedString, inside: bool, cx: &mut App| {
                let _ = weak.update(cx, |this, cx| {
                    let reduce = this.state.read(cx).reduce_motion;
                    this.hovered = if inside { Some(key.clone()) } else if this.hovered.as_ref() == Some(&key) { None } else { this.hovered.clone() };
                    this.glows.set(&key, if inside { 1.0 } else { 0.0 }, motion::now(cx), reduce);
                    cx.notify();
                });
            });
            let board = match layout.mode {
                BoardMode::Strip => board::board_strip(&strip, cx),
                BoardMode::Card => board::board_with_hover(app, true, Some(layout.visible), &lift, hover, cx),
            };
            (layout, board)
        });
        let now = app.ux.now_ms();
        let projection = app.ux.activity.get(&run.session);
        let mut live_cards = Vec::new();
        let action_state = self.state.clone();
        let on_action: std::rc::Rc<dyn Fn(crate::desktop::ux::events::NoticeAction, &mut Window, &mut App)> = std::rc::Rc::new(move |action, _, cx| {
            action_state.update(cx, |s, cx| {
                use crate::desktop::ux::events::NoticeAction;
                match action {
                    NoticeAction::Resume => s.resume_current(None, cx),
                    NoticeAction::OpenCouncil => {
                        let selection = s.run().and_then(|r| r.modules.iter().position(|m| {
                            let id = m.id.to_ascii_lowercase();
                            id.contains("council") || id.contains("planning")
                        })).map_or(Selection::None, Selection::Module);
                        s.select(selection, cx);
                    }
                    NoticeAction::OpenUnit(id) => {
                        let selection = s.run().and_then(|r| r.units.iter().position(|u| u.id.as_ref() == id)).map_or(Selection::None, Selection::Unit);
                        s.select(selection, cx);
                    }
                }
            });
        });
        if let Some(notices) = app.ux.notices.get(&run.session) {
            live_cards.extend(notices.iter().rev().take(activity::TIMELINE_WINDOW).rev().map(|n| notices::notice_card(n, lang, &t, d, on_action.clone())));
        }
        if let Some(p) = projection {
            if !run.units.iter().any(|u| u.state == UnitState::Running) && p.running_units.is_empty() {
                if let Some(a) = p.claude_side() { live_cards.push(activity::claude_card(a, now, lang, &t, d)); }
            }
            let sessions = app.ux.seams.sessions.as_ref().map(|s| s.sessions()).unwrap_or_default();
            let workers = work::workers(run, p, app.ux.council.get(&run.session));
            if !workers.is_empty() {
                let rows = workers.into_iter().map(|w| {
                    let session = work::worker_session(&run.session, w.unit.as_deref(), &sessions).map(|s| SharedString::from(s.to_owned()));
                    (w, session)
                }).collect();
                let watch_state = self.state.clone();
                let watch = std::rc::Rc::new(move |id, _: &mut Window, cx: &mut App| {
                    watch_state.update(cx, |s, cx| s.open_page(crate::desktop::ux::Page::Session(id), cx));
                });
                live_cards.push(activity::who_running(rows, lang, &t, d, watch));
            }
        }
        let snap = self.overview_snap.clone();
        let shown = snap.begin();
        let room = (height - columns::CONTENT_MIN_HEIGHT).max(0.0);
        let region = snap.clone();
        v_flex()
            .size_full()
            .on_prepaint(move |bounds, window, _| {
                let height = f32::from(bounds.size.height);
                if measured_height.replace(height) != height { window.request_animation_frame(); }
            })
            .child(v_flex().id("run-overview").test_support().flex_initial().min_h_0().w_full().overflow_y_scrollbar()
                .when_some(shown.filter(|_| room > 0.0), |this, shown| this.max_h(px(shown)))
                .on_prepaint(move |bounds, window, _| region.region(f32::from(bounds.origin.y), room, window))
                .when_some(board, |this, (layout, board)| this.child(div().id("overview-board").flex_none().w_full().max_h(px(layout.max_height)).min_h(px(layout.min_height)).when(layout.mode == BoardMode::Card, |this| this.p(theme::space(d, Step::Sm))).child(board).on_prepaint(snap.marker())))
                .when(!live_cards.is_empty(), |this| this.child(div().id("run-live-cards").flex_none().w_full()
                    .child(v_flex().w_full().p(theme::space(d, Step::Sm)).gap(theme::space(d, Step::Sm))
                        .children(live_cards.into_iter().enumerate().map(|(i, card)| div().id(("run-live-card", i)).test_support().w_full().child(card).on_prepaint(snap.marker())))))))
            .child(div().id("run-graph-area").test_support().flex_1().min_h(px(columns::CONTENT_MIN_HEIGHT)).w_full().overflow_hidden().child(content))
            .into_any_element()
    }

    /// The details panel, with its "say something about this" action when a message can reach the run.
    pub(super) fn details_column(&self, run: &Run, selection: &Selection, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let can_say = work::offer(run.status, run.hosted, run.cwd.is_some(), run.report.is_some()).entry
            == work::Entry::Interjection;
        let subject = work::subject_of(run, selection).filter(|_| can_say);
        let state = self.state.clone();
        column(
            v_flex().size_full()
                .child(div().flex_1().min_h_0().w_full().child(self.detail.clone()))
                .when_some(subject, |this, subject| {
                    this.child(
                        h_flex()
                            .flex_none()
                            .w_full()
                            .px(theme::space(theme::density(cx), Step::Lg))
                            .py(theme::space(theme::density(cx), Step::Sm))
                            .border_t_1()
                            .border_color(t.border)
                            .child(
                                Button::new("say-about-this", tr(cx, TEXT, "Say something about this"), &t).variant(ButtonVariant::Ghost).leading_icon(IconName::ArrowUp).tooltip(tr(cx, TEXT, "Opens the message box with this item named at the start.")).on_click(move |_, _, cx| {
                                        let text = work::address_text(&subject, cx);
                                        state.update(cx, |s, cx| s.address_interjection(text, cx));
                                    }),
                            ),
                    )
                }),
        )
    }

    /// Opens a file or folder through the OS, on a background thread, and says so if it is gone.
    pub(super) fn open_path(&self, path: PathBuf, missing: &'static str, window: &Window, cx: &Context<Self>) {
        let message = tr(cx, TEXT, missing);
        cx.spawn_in(window, async move |_, cx| {
            let probe = path.clone();
            let exists = cx.background_spawn(async move { probe.exists() }).await;
            let _ = cx.update(|window, cx| {
                if exists {
                    crate::desktop::targets::place::open_with_system(&path, cx);
                } else {
                    let t = cx.tokens();
                    crate::desktop::components::notify(window, cx, crate::desktop::components::Notification::new("run-missing-path", message, crate::desktop::components::NotificationKind::Warning, &t));
                }
            });
        })
        .detach();
    }

    pub(super) fn wish(&self, run: &Run, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let row = h_flex().w_full().max_w(theme::READ_WIDTH).min_w_0().items_start().gap(theme::space(theme::density(cx), Step::Xs)).text_size(theme::font(theme::density(cx), TypeSize::Title)).font_weight(FontWeight::SEMIBOLD);
        if run.wish.trim().is_empty() {
            return row.text_color(t.muted).child(tr(cx, TEXT, "No wish text was recorded"));
        }
        let open = self.wish_open;
        let text: AnyElement = if open {
            let (shown, cut) = beginning(&run.wish, LONG_TEXT_CHARS);
            v_flex()
                .id("wish-full")
                .flex_1()
                .min_w_0()
                .max_h(theme::row_height(theme::density(cx)) - theme::space(theme::density(cx), Step::Sm))
                .gap(theme::space(theme::density(cx), Step::Xs))
                .overflow_y_scrollbar()
                .child(
                    div()
                        .w_full()
                        .whitespace_normal()
                        .text_size(theme::font(theme::density(cx), TypeSize::Body))
                        .line_height(relative(LINE_HEIGHT_RATIO))
                        .font_weight(FontWeight::NORMAL)
                        .child(SharedString::from(shown.to_owned())),
                )
                .when(cut, |this| {
                    this.child(
                        div()
                            .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.muted)
                            .child(tr(cx, TEXT, "The wish is longer than this. Only its beginning is shown.")),
                    )
                })
                .into_any_element()
        } else {
            let (preview, cut) = beginning(&run.wish, TOOLTIP_CHARS);
            let tip = if cut { format!("{preview}…") } else { preview.to_owned() };
            div()
                .id("wish-line")
                .min_w_0()
                .truncate()
                .cursor_pointer()
                .child(one_line(&run.wish, ONE_LINE_CHARS))
                .tooltip(tooltip(tip))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.wish_open = true;
                    cx.notify();
                }))
                .into_any_element()
        };
        row.child(text).child(
            Button::new("wish-toggle", "", &t).variant(ButtonVariant::Ghost).leading_icon(if open { IconName::ChevronUp } else { IconName::ChevronDown }).accessibility_label(tr(cx, TEXT, if open { "Show one line" } else { "Show the whole wish" })).tooltip(tr(cx, TEXT, if open { "Show one line" } else { "Show the whole wish" })).on_click(cx.listener(|this, _, _, cx| {
                    this.wish_open = !this.wish_open;
                    cx.notify();
                })),
        )
    }

    pub(super) fn folder(&self, run: &Run, cx: &Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let name: SharedString = if run.project.is_empty() { UNKNOWN.into() } else { run.project.clone() };
        match run.cwd.clone() {
            Some(path) => Button::new("open-folder", name, &t).variant(ButtonVariant::Ghost).leading_icon(IconName::FolderOpen).tooltip(path.display().to_string()).on_click(cx.listener(move |this, _, window, cx| {
                    this.open_path(path.clone(), "That folder no longer exists", window, cx)
                })).into_any_element(),
            None => h_flex()
                .id("folder-unknown")
                .min_w_0()
                .max_w(crate::desktop::components::LOG_HEIGHT)
                .gap(theme::space(theme::density(cx), Step::Xs))
                .px(theme::space(theme::density(cx), Step::Xs))
                .child(run_icon(IconName::Folder, Step::Md, t.text, &t))
                .child(div().min_w_0().truncate().child(name))
                .tooltip(tooltip(tr(cx, TEXT, "The folder of this wish is not known")))
                .into_any_element(),
        }
    }

    /// `now` is the clock the screen is drawn at, in ms since the Unix epoch.
    pub(super) fn header(&self, run: &Run, now: i64, cx: &Context<Self>) -> impl IntoElement {
        let t = cx.tokens();
        let elapsed = run.elapsed_at(u64::try_from(now / 1000).unwrap_or(0)).map_or_else(|| UNKNOWN.into(), |e| crate::desktop::i18n::elapsed_label(&e, *cx.global::<Lang>()));
        let warnings = usage::warning_texts(run, *cx.global::<Lang>());
        let warning_count = warnings.len();
        h_flex()
            .flex_none()
            .w_full()
            .items_center()
            .gap(theme::space(theme::density(cx), Step::Lg))
            .px(theme::space(theme::density(cx), Step::Lg))
            .py(theme::space(theme::density(cx), Step::Xs))
            .bg(t.surface)
            .border_b_1()
            .border_color(t.border)
            .child(h_flex().flex_none().gap(theme::space(theme::density(cx), Step::Sm))
                .child(Button::new("action:run.make-wish", tr(cx, TEXT, "Make a wish"), &t).variant(ButtonVariant::Secondary)
                    .on_click({ let state = self.state.clone(); move |_, _, cx| state.update(cx, |s, cx| s.set_composing(true, cx)) }))
                .child(Button::new("action:run.open-wishes", tr(cx, TEXT, "Open Wishes"), &t).variant(ButtonVariant::Ghost)
                    .on_click({ let state = self.state.clone(); move |_, _, cx| state.update(cx, |s, cx| s.set_view(Screen::Wishes, cx)) }))
                .when(run.is_live() && !run.modules.is_empty() && assembly::may_play(cx), |this| this.child(
                    crate::desktop::components::IconButton::new("action:run.play-launch", IconName::Play, tr(cx, assembly::T, "Play the launch"), &t)
                        .variant(ButtonVariant::Ghost)
                        .tooltip(tr(cx, assembly::T, "Replays the start of this wish: its modules registering one by one."))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let lang = *cx.global::<Lang>();
                            let state = this.state.read(cx);
                            let Some(run) = state.run() else { return };
                            this.assembly = assembly::Plan::of(run, state.ux.launches.facts(&run.session), lang).map(|plan| assembly::Playing { session: run.session.clone(), plan, since: motion::now(cx) });
                            if this.assembly.is_some() { crate::desktop::data::motion_started("launch"); }
                            cx.notify();
                        })))))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(theme::space(theme::density(cx), Step::Xs))
                    .child(self.wish(run, cx))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(theme::space(theme::density(cx), Step::Sm))
                            .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                            .text_color(t.muted)
                            .child(self.folder(run, cx))
                            .when(!run.started.is_empty(), |this| {
                                let started = SharedString::from(format!("{} {}", tr(cx, TEXT, "Started"), work::started_label(&run.started, *cx.global::<Lang>())));
                                this.child(div().flex_none().child(started.clone()).test_text(started))
                            })
                            .when(!run.hosted, |this| {
                                this.child(
                                    Tag::new("run-view-only", "", &t).custom(t.raised, t.muted, t.border).child(
                                        h_flex()
                                            .gap(theme::space(theme::density(cx), Step::Xs))
                                            .items_center()
                                            .child(run_icon(IconName::Eye, Step::Md, t.text, &t))
                                            .child(tr(cx, TEXT, "Started in terminal: view only")),
                                    ),
                                )
                            })
                            .when(warning_count > 0, |this| {
                                let label = if warning_count == 1 {
                                    tr(cx, TEXT, "1 warning").into()
                                } else {
                                    counted("{n} warnings", warning_count, cx)
                                };
                                let tip = warnings.iter().map(|w| w.as_ref()).collect::<Vec<_>>().join("\n");
                                this.child(
                                    h_flex()
                                        .id("run-warnings")
                                        .flex_none()
                                        .gap(theme::space(theme::density(cx), Step::Xs))
                                        .items_center()
                                        .text_color(t.review)
                                        .child(run_icon(IconName::TriangleAlert, Step::Md, t.text, &t))
                                        .child(label)
                                        .tooltip(tooltip(tip)),
                                )
                            }),
                    ),
            )
            .child(
                h_flex()
                    .flex_none()
                    .items_center()
                    .gap(theme::space(theme::density(cx), Step::Xl))
                    .child(stat("stat-elapsed", "Elapsed", elapsed.clone(), Some(elapsed), cx))
                    .child(stat(
                        "stat-cost",
                        "Cost",
                        cost_text(run.usage.total_usd),
                        Some(cost_tooltip(&run.usage, cx)),
                        cx,
                    ))
                    .child(status_pill(run, cx)),
            )
    }
}
