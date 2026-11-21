use super::*;

pub(super) struct EventViewport {
    list: ListState,
    session: Option<SharedString>,
}

impl EventViewport {
    pub(super) fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, components::tokens::LOG_OVERSCAN),
            session: None,
        }
    }

    pub(super) fn sync(&mut self, session: &SharedString, lines: &[LogLine], row_height: Pixels) {
        let count = lines.len() + 1;
        let previous = self.list.item_count();
        if self.session.as_ref() != Some(session) || count < previous {
            self.session = Some(session.clone());
            self.list.reset_with_uniform_height(count, row_height);
        } else if count > previous {
            self.list.splice(1..1, count - previous);
            if previous == 1 {
                self.list.clone().with_uniform_item_height(row_height);
            }
        }
    }

    /// Reapply the scrollbar estimates after GPUI invalidates them on a width change.
    pub(super) fn element(
        &self,
        row_height: Pixels,
        padding: Pixels,
        mut render_row: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> impl IntoElement {
        let state = self.list.clone();
        let previous_width = state.viewport_bounds().size.width;
        let size_hints = canvas(
            move |_, _, _| {
                if state.viewport_bounds().size.width != previous_width {
                    state.with_uniform_item_height(row_height);
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .size(Pixels::ZERO);
        div()
            .id("detail-events-viewport")
            .size_full()
            .relative()
            .child(
                list(self.list.clone(), move |index, window, cx| {
                    div()
                        .w_full()
                        .min_w_0()
                        .px(padding)
                        .child(render_row(index, window, cx))
                        .into_any_element()
                })
                .with_sizing_behavior(ListSizingBehavior::Auto)
                .size_full()
                .py(padding),
            )
            .child(size_hints)
            .vertical_scrollbar(&self.list)
    }
}

pub(super) fn event_at(lines: &[LogLine], list_index: usize) -> Option<&LogLine> {
    lines.get(lines.len().checked_sub(list_index)?)
}

#[cfg(test)]
mod accept {
    use super::*;
    use std::prelude::v1::test;

    fn row(text: String) -> LogLine {
        LogLine {
            time: "10:00".into(),
            source: "chronos".into(),
            text: text.into(),
            level: LogLevel::Info,
        }
    }

    #[test]
    fn detail_event_viewport_exposes_all_sixty_thousand_events_newest_first() {
        let rows: Vec<_> = (0..60_000).map(|index| row(index.to_string())).collect();
        let mut viewport = EventViewport::new();
        viewport.sync(&"wish".into(), &rows, components::LOG_HEIGHT);
        assert_eq!(
            viewport.list.item_count(),
            60_001,
            "Detail's viewport must hold one overview header and all 60,000 events"
        );
        assert_eq!(event_at(&rows, 1).map(|line| line.text.as_ref()), Some("59999"));
        assert_eq!(event_at(&rows, 60_000).map(|line| line.text.as_ref()), Some("0"));
        assert_eq!(event_at(&rows, 0), None);
        assert_eq!(event_at(&rows, 60_001), None);
    }

    #[test]
    fn detail_event_viewport_keeps_anchor_when_events_arrive_and_resets_for_another_wish() {
        let wish = "wish".into();
        let mut viewport = EventViewport::new();
        let rows: Vec<_> = (0..33).map(|index| row(index.to_string())).collect();
        viewport.sync(&wish, &rows[..30], components::LOG_HEIGHT);
        let offset_in_item = theme::space(theme::Density::Comfortable, Step::Sm);
        viewport.list.scroll_to(ListOffset { item_ix: 12, offset_in_item });
        viewport.sync(&wish, &rows, components::LOG_HEIGHT);
        assert_eq!(
            viewport.list.logical_scroll_top(),
            ListOffset { item_ix: 15, offset_in_item },
            "newer events must not displace the reader's current row"
        );
        viewport.sync(&"other".into(), &rows, components::LOG_HEIGHT);
        assert_eq!(
            viewport.list.logical_scroll_top(),
            ListOffset::default(),
            "another wish must start at its Overview"
        );
        viewport.sync(&"other".into(), &[], components::LOG_HEIGHT);
        assert_eq!(viewport.list.item_count(), 1, "an empty log still has an Overview");
    }

    #[test]
    fn detail_event_viewport_keeps_anchor_when_the_retained_log_rotates() {
        let wish = "wish".into();
        let rows: Vec<_> = (0..2_003).map(|index| row(index.to_string())).collect();
        let mut viewport = EventViewport::new();
        viewport.sync(&wish, &rows[..2_000], components::LOG_HEIGHT);
        let offset_in_item = theme::space(theme::Density::Comfortable, Step::Sm);
        viewport.list.scroll_to(ListOffset { item_ix: 15, offset_in_item });
        let anchor = event_at(&rows[..2_000], 15);

        let rotated = &rows[3..];
        viewport.sync(&wish, rotated, components::LOG_HEIGHT);
        let current = viewport.list.logical_scroll_top();
        assert_eq!(
            (event_at(rotated, current.item_ix), current.offset_in_item),
            (anchor, offset_in_item),
            "rotating a full log must keep the same event and its intra-row offset"
        );
        assert_eq!(viewport.list.item_count(), 2_001);
    }
}
