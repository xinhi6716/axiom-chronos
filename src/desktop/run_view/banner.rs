use super::*;
use crate::desktop::ux::seams::ApprovalCard;

const BRIEF_WASH_OPACITY: f32 = 0.08;

pub(super) struct BannerAttention<'a> {
    pub(super) approvals: usize,
    pub(super) other_wishes: usize,
    run: &'a Run,
    requests: Vec<&'a ApprovalCard>,
    checking_approvals: bool,
}

pub(super) fn banner_attention<'a>(
    state: &AppState,
    selected: &'a Run,
    cards: &'a [ApprovalCard],
) -> BannerAttention<'a> {
    let mut others: HashSet<&str> = state
        .runs
        .iter()
        .filter(|run| run.session != selected.session && run_decision(run, Lang::En).is_some())
        .map(|run| run.session.as_ref())
        .collect();
    let mut requests = Vec::new();
    for card in cards.iter().filter(|card| state.ux.approvals.is_pending(card)) {
        if card.session == selected.session.as_ref() {
            requests.push(card);
        } else {
            others.insert(&card.session);
        }
    }
    BannerAttention {
        approvals: requests.len(),
        other_wishes: others.len(),
        run: selected,
        requests,
        checking_approvals: false,
    }
}

pub(super) fn run_decision(run: &Run, lang: Lang) -> Option<String> {
    run_decision_with(run, lang, |title| title.to_string())
}

fn run_decision_with(run: &Run, lang: Lang, show: impl FnOnce(&SharedString) -> String) -> Option<String> {
    if run.status == RunStatus::Done { return None; }
    if let Some(need) = run.needs.iter().find(|need|
        need.kind == NeedKind::Blocked && !need.title.trim().is_empty()
    ) {
        return Some(show(&need.title));
    }
    if run.status == RunStatus::Interrupted {
        return Some(match lang {
            Lang::En => "Resume the interrupted wish",
            Lang::ZhTw => "繼續中斷的願望",
        }.into());
    }
    if run.status == RunStatus::Blocked {
        if let Some(unit) = run.units.iter().find(|unit| unit.state == UnitState::Failed) {
            return Some(match lang {
                Lang::En => format!("Retry or waive {}", unit.id),
                Lang::ZhTw => format!("重試或豁免 {}", unit.id),
            });
        }
    }
    None
}

pub(super) fn wish_decision(state: &AppState, run: &Run, lang: Lang) -> Option<String> {
    wish_decision_with(state, run, lang, &|title| title.to_string())
}

/// [`wish_decision`] with `show` applied to a need title, as the banner applies plain words to it.
pub(super) fn wish_decision_with(state: &AppState, run: &Run, lang: Lang, show: &dyn Fn(&SharedString) -> String) -> Option<String> {
    let book = &state.ux.approvals;
    let mut decisions: Vec<_> = book.cards.as_deref().unwrap_or_default().iter()
        .filter(|card| card.session == run.session.as_ref() && book.is_pending(card))
        .map(|card| approval_decision(card, lang)).collect();
    decisions.extend(run_decision_with(run, lang, show));
    (!decisions.is_empty()).then(|| decisions.join(" · "))
}

fn approval_decision(card: &ApprovalCard, lang: Lang) -> String {
    let action = work::action_target(card, lang);
    match lang {
        Lang::En => format!("Approve or reject {action}"),
        Lang::ZhTw => format!("核准或拒絕{action}"),
    }
}

pub(super) fn attention_from_state<'a>(state: &'a AppState, run: &'a Run) -> BannerAttention<'a> {
    let cards = state.ux.approvals.cards.as_deref();
    banner_attention(state, run, cards.unwrap_or_default())
        .checking(cards.is_none() && state.ux.seams.approvals.is_some())
}

impl BannerAttention<'_> {
    pub(super) fn checking(mut self, checking: bool) -> Self {
        self.checking_approvals = checking;
        self
    }

    pub(super) fn requires_action(&self) -> bool {
        self.approvals > 0 || self.other_wishes > 0 || run_decision(self.run, Lang::En).is_some()
    }

    #[cfg(test)]
    pub(super) fn text(&self, brief: &Brief, lang: Lang) -> String {
        let decision = run_decision(self.run, lang);
        self.text_with_decision(brief, lang, decision.as_deref())
    }

    fn text_with_decision(&self, brief: &Brief, lang: Lang, decision: Option<&str>) -> String {
        let progress = brief.text(lang);
        if !self.requires_action() && !self.checking_approvals {
            return progress;
        }
        // The ordinary brief uses these clauses only when no decision is waiting.
        let progress = match lang {
            Lang::En => [" Nothing needs you", " Nothing is left for you to do.", ""],
            Lang::ZhTw => ["，暫時不需要你動手", "，不需要你動手", "，沒有需要你做的事"],
        }
        .into_iter()
        .filter(|clause| !clause.is_empty())
        .find_map(|clause| progress.split_once(clause).map(|(before, _)| before))
        .unwrap_or(&progress);
        let mut parts = Vec::new();
        if self.approvals > 0 {
            let count = self.approvals;
            parts.push(match lang {
                Lang::En if count == 1 => "1 pending approval".to_owned(),
                Lang::En => format!("{count} pending approvals"),
                Lang::ZhTw => format!("{count} 筆待核准"),
            });
            parts.extend(self.requests.iter().map(|card| work::action_target(card, lang)));
        }
        if let Some(need) = decision.filter(|need| !need.is_empty() && !progress.contains(need)) {
            parts.push(need.to_owned());
        }
        if self.other_wishes > 0 {
            let count = self.other_wishes;
            parts.push(match lang {
                Lang::En if count == 1 => "1 other wish needs you".to_owned(),
                Lang::En => format!("{count} other wishes need you"),
                Lang::ZhTw => format!("另有 {count} 個願望需要你"),
            });
        }
        if self.checking_approvals {
            parts.push(
                match lang {
                    Lang::En => "Checking approvals…",
                    Lang::ZhTw => "正在確認待核准事項…",
                }
                .into(),
            );
        }
        parts.push(progress.to_owned());
        format!("{} · {}", self.run.project, parts.join(" · "))
    }
}

fn brief_text(run: &Run, attention: &BannerAttention, cx: &App) -> (String, String, Tone) {
    let mut brief = brief_of(run);
    let mut full_brief = brief.clone();
    let original = if run.status == RunStatus::Blocked && !brief.args.is_empty() {
        run.needs.iter().find(|n| n.kind != NeedKind::Interjection).and_then(|need| {
            let plain = work::plain(cx, &need.title);
            full_brief.args[0] = plain.shown.to_string();
            let (arg, original) = blocked_brief_title(plain);
            brief.args[0] = arg;
            original
        })
    } else {
        None
    };
    let tone = if attention.requires_action() { Tone::NeedsYou } else { brief.tone };
    let lang = *cx.global::<Lang>();
    let mut decision_original = None;
    let full_decision = run_decision_with(run, lang, |title| {
        let plain = work::plain(cx, title);
        decision_original = plain.original;
        plain.shown.to_string()
    });
    let decision = full_decision.as_deref().map(clipped_title);
    let text = attention.text_with_decision(&brief, lang, decision.as_deref());
    let mut tip = attention.text_with_decision(&full_brief, lang, full_decision.as_deref());
    for original in original.iter().chain(decision_original.iter().filter(|title| Some(*title) != original.as_ref())) {
        tip.push('\n');
        tip.push_str(original);
    }
    (text, tip, tone)
}

pub(in crate::desktop) fn summary_line(state: &AppState, cx: &App) -> Option<String> {
    let run = state.run()?;
    Some(brief_text(run, &attention_from_state(state, run), cx).0)
}

impl RunView {
    /// The top line: what is happening, whether anything is needed, and what follows.
    pub(super) fn brief(
        &self,
        run: &Run,
        attention: &BannerAttention,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let t = cx.tokens();
        let (text, tip, tone) = brief_text(run, attention, cx);
        let (icon, color) = match tone {
            Tone::Working => (IconName::LoaderCircle, t.run),
            Tone::Waiting => (IconName::Pause, t.review),
            Tone::NeedsYou => (IconName::CircleAlert, t.fail),
            Tone::Finished => (IconName::CircleCheck, t.ok),
            Tone::Unsettled => (IconName::TriangleAlert, t.review),
        };
        let lang = *cx.global::<Lang>();
        h_flex()
            .id("run-brief")
            .flex_none()
            .w_full()
            .items_center()
            .gap(theme::space(theme::density(cx), Step::Sm))
            .px(theme::space(theme::density(cx), Step::Xl))
            .when(attention.approvals == 0, |bar| {
                bar.py(theme::space(theme::density(cx), Step::Sm))
            })
            .when(attention.approvals > 0, |bar| bar.h_full())
            .bg(color.opacity(BRIEF_WASH_OPACITY))
            .border_b_1()
            .border_color(t.border)
            .child(run_icon(icon, Step::Lg, color, &t))
            .child(
                div()
                    .id("run-brief-text")
                    .min_w_0()
                    .max_w(theme::READ_WIDTH)
                    .truncate()
                    .text_size(theme::font(theme::density(cx), TypeSize::Body))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.text)
                    .tooltip(tooltip(tip))
                    .child(text.clone().test_text(text)),
            )
            .when(attention.approvals > 0, |bar| {
                let label = match lang {
                    Lang::En => "Review approvals",
                    Lang::ZhTw => "查看待核准事項",
                };
                bar.child(
                    Button::new("run-review-approvals", label, &t)
                        .variant(ButtonVariant::Ghost)
                        .on_click(cx.listener(|this, _, _, cx| {
                            if settings::Store::current(cx).mode != settings::WindowMode::Full {
                                settings::set_mode(settings::WindowMode::Full, cx);
                            }
                            this.active_column = 2;
                            this.state
                                .update(cx, |state, cx| state.select(Selection::None, cx));
                            cx.notify();
                        })),
                )
            })
    }
}
