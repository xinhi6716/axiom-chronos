use super::*;
use crate::desktop::ux::seams::ApprovalCard;

const BRIEF_WASH_OPACITY: f32 = 0.08;

pub(super) struct BannerAttention {
    pub(super) approvals: usize,
    pub(super) other_wishes: usize,
    project: SharedString,
    own_need: Option<String>,
    checking_approvals: bool,
}

pub(super) fn banner_attention(
    state: &AppState,
    selected: &Run,
    cards: &[ApprovalCard],
) -> BannerAttention {
    let mut others: HashSet<&str> = state
        .runs
        .iter()
        .filter(|run| run.session != selected.session && needs_you(run))
        .map(|run| run.session.as_ref())
        .collect();
    let mut approvals = 0;
    for card in cards {
        let resolved = state
            .ux
            .approvals
            .keys
            .get(&(card.action_id.clone(), card.version))
            .is_some_and(|key| state.ux.approvals.receipts.contains_key(key));
        if !resolved {
            if card.session == selected.session.as_ref() {
                approvals += 1;
            } else {
                others.insert(&card.session);
            }
        }
    }
    let own_need = needs_you(selected).then(|| {
        selected
            .needs
            .iter()
            .find(|need| need.kind != NeedKind::Interjection)
            .or_else(|| selected.needs.first())
            .map_or_else(String::new, |need| clipped_title(&need.title))
    });
    BannerAttention {
        approvals,
        other_wishes: others.len(),
        own_need,
        project: selected.project.clone(),
        checking_approvals: false,
    }
}

impl BannerAttention {
    pub(super) fn checking(mut self, checking: bool) -> Self {
        self.checking_approvals = checking;
        self
    }

    pub(super) fn requires_action(&self) -> bool {
        self.approvals > 0 || self.other_wishes > 0 || self.own_need.is_some()
    }

    pub(super) fn text(&self, brief: &Brief, lang: Lang) -> String {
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
        }
        if let Some(need) = &self.own_need {
            if !need.is_empty() && !progress.contains(need) {
                parts.push(need.clone());
            } else if need.is_empty() && matches!(brief.tone, Tone::Working | Tone::Waiting) {
                parts.push(
                    match lang {
                        Lang::En => "Needs your attention",
                        Lang::ZhTw => "需要你處理",
                    }
                    .into(),
                );
            }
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
        format!("{} · {}", self.project, parts.join(" · "))
    }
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
        let mut brief = brief_of(run);
        let mut full_brief = brief.clone();
        let original = if run.status == RunStatus::Blocked && !brief.args.is_empty() {
            run.needs
                .iter()
                .find(|n| n.kind != NeedKind::Interjection)
                .and_then(|need| {
                    let plain = work::plain(cx, &need.title);
                    full_brief.args[0] = plain.shown.to_string();
                    let (arg, original) = blocked_brief_title(plain);
                    brief.args[0] = arg;
                    original
                })
        } else {
            None
        };
        let tone = if attention.requires_action() {
            Tone::NeedsYou
        } else {
            brief.tone
        };
        let (icon, color) = match tone {
            Tone::Working => (IconName::LoaderCircle, t.run),
            Tone::Waiting => (IconName::Pause, t.review),
            Tone::NeedsYou => (IconName::CircleAlert, t.fail),
            Tone::Finished => (IconName::CircleCheck, t.ok),
            Tone::Unsettled => (IconName::TriangleAlert, t.review),
        };
        let lang = *cx.global::<Lang>();
        let text = attention.text(&brief, lang);
        let full_text = attention.text(&full_brief, lang);
        let tip = original.map_or_else(
            || full_text.clone(),
            |original| format!("{full_text}\n{original}"),
        );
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
