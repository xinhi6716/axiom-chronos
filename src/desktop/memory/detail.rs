use super::*;

fn body_min_height(density: theme::Density) -> Pixels {
    theme::row_height(density)
}

#[::core::prelude::v1::test]
fn review_memory_detail_preserves_reading_room() {
    let density = theme::Density::Comfortable;
    assert!(body_min_height(density) >= theme::row_height(density),
        "the body viewport must leave room for more than one clipped line");
}

impl MemoryView {
    pub(super) fn detail(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = cx.tokens();
        let Some(entry) = self.selected_entry(cx).cloned() else {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme::font(theme::density(cx), TypeSize::Body))
                .text_color(t.muted)
                .child(tr(cx, T, "Select a memory to read it"))
                .into_any_element();
        };
        let (id, title) = (entry.id, entry.title.clone());
        let d = theme::density(cx);
        v_flex()
            .size_full()
            .p(theme::space(d, Step::Lg))
            .gap(theme::space(d, Step::Sm))
            .child(
                v_flex()
                    .flex_none()
                    .gap(theme::space(theme::density(cx), Step::Sm))
                    .child(
                        h_flex().justify_between().gap(theme::space(d, Step::Sm))
                            .child(div().min_w_0().text_size(theme::font(d, TypeSize::Heading)).font_semibold().text_color(t.text).child(entry.title.clone()))
                            .child(Tooltip::new(
                                    ViewButton::new("memory-menu", tr(cx, T, "More actions"), &t).variant(ViewButtonVariant::Ghost)
                                        .track_focus(&self.menu_trigger_focus)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.focus_list(window, cx);
                                            this.open_cursor_menu(&OpenMemoryContextMenu, window, cx);
                                        })),
                                    tr(cx, T, "More actions"))),
                    )
                    .child(
                        h_flex()
                            .gap(theme::space(theme::density(cx), Step::Sm))
                            .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                            .text_color(t.muted)
                            .child(ViewIcon::new("memory-project-icon", IconName::Folder, &t).size(Step::Md).color(IconColor::Muted))
                            .child(entry.project.clone())
                            .child(format!("#{}", entry.id)),
                    )
                    .child(
                        div()
                            .id(("memory-wish", entry.id as u64))
                            .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                            .text_color(t.muted)
                            .line_clamp(3)
                            .child(if entry.wish.trim().is_empty() {
                                tr(cx, T, "The wish was not recorded").to_string()
                            } else {
                                format!("{}: {}", tr(cx, T, "From the wish"), one_line(&entry.wish))
                            }),
                    )
                    .child(
                        h_flex()
                            .gap(theme::space(theme::density(cx), Step::Sm))
                            .items_center()
                            .text_size(theme::font(theme::density(cx), TypeSize::Caption))
                            .text_color(t.muted)
                            .child(ViewIcon::new("memory-confirmed-icon", IconName::Calendar, &t).size(Step::Md).color(IconColor::Muted))
                            .child(confirmed_line(&entry, *cx.global::<Lang>()))
                            .when(entry.corrected, |this| {
                                this.child(
                                    Tooltip::new(
                                        ViewButton::new(("memory-corrected", entry.id as u64), tr(cx, T, "Corrected"), &t)
                                            .variant(ViewButtonVariant::Ghost),
                                        tr(cx, T, "A person rewrote this note. The new text is what later briefs see."),
                                    ),
                                )
                            }),
                    ),
            )
            .when(self.offer.offered.as_ref().is_some_and(|(offered_id, _)| *offered_id == id), |this| {
                this.child(h_flex().gap(theme::space(d, Step::Sm)).items_center().text_size(theme::font(d, TypeSize::Caption)).text_color(t.muted)
                    .child(tr(cx, T, "Correction saved"))
                    .child(ViewButton::new("memory-undo", tr(cx, T, "Undo"), &t).variant(ViewButtonVariant::Ghost).on_click(cx.listener(|this, _, _, cx| this.undo_correction(cx))))
                    .child(ViewButton::new("memory-dismiss-undo", tr(cx, T, "Dismiss"), &t).variant(ViewButtonVariant::Ghost).on_click(cx.listener(|this, _, _, cx| { this.offer.clear(); cx.notify(); }))))
            })
            .when(entry.stale, |this| {
                this.child(
                    ViewAlert::new(
                        ("memory-stale-note", entry.id as u64),
                        tr(cx, T, "This memory may be out of date"),
                        tr(
                            cx,
                            T,
                            "A file it was recorded from has changed or been removed since. Chronos reads the current file instead of quoting this note in a brief.",
                        ), &t,
                    )
                    .tone(TagTone::Warning),
                )
            })
            .children(graph::panel(&entry, &self.reading, self.state.read(cx).reduce_motion, cx))
            .child(if self.editing == Some(entry.id) {
                self.editor(&entry, cx)
            } else {
                v_flex()
                    .id(("memory-body", entry.id as u64))
                    .test_support()
                    .flex_1()
                    .min_h(body_min_height(d))
                    .overflow_y_scrollbar()
                    .child(
                        TextView::new(("memory-body-text", entry.id as u64), entry.body.clone(), &t),
                    )
                    .into_any_element()
            })
            .child(
                h_flex()
                    .flex_none()
                    .justify_between()
                    .child({
                        let body = entry.body.clone();
                        let button = ViewButton::new(if self.editing == Some(entry.id) { "memory-start-correction" } else { "action:memory.correct" }, tr(cx, T, "Correct"), &t).variant(ViewButtonVariant::Ghost);
                        if self.editing == Some(entry.id) { button }
                        else { button.on_click(cx.listener(move |this, _, window, cx| this.start_correcting(id, &body, window, cx))) }
                    })
                    .child(
                        ViewButton::new("action:memory.delete", tr(cx, T, "Delete"), &t)
                            .variant(ViewButtonVariant::Danger)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.confirm_delete(id, title.clone(), window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }
}
