use super::*;

pub(super) struct EventViewport {
    list: ListState,
    session: Option<SharedString>,
    lines: Vec<LogLine>,
    /// A row to scroll whole into view, and whether a layout has measured its new height yet.
    reveal: Option<(usize, bool)>,
}

impl EventViewport {
    pub(super) fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, components::tokens::LOG_OVERSCAN),
            session: None,
            lines: Vec::new(),
            reveal: None,
        }
    }

    pub(super) fn sync(&mut self, session: &SharedString, lines: &[LogLine], row_height: Pixels) {
        let count = lines.len() + 1;
        let previous = self.list.item_count();
        let same_session = self.session.as_ref() == Some(session);
        if same_session && lines.starts_with(&self.lines) {
            if count > previous {
                self.list.splice(1..1, count - previous);
                if let Some((index, _)) = self.reveal.as_mut() {
                    if *index >= 1 {
                        *index += count - previous;
                    }
                }
                if previous == 1 {
                    self.list.clone().with_uniform_item_height(row_height);
                }
                self.lines.extend_from_slice(&lines[self.lines.len()..]);
            }
            return;
        }

        let top = self.list.logical_scroll_top();
        let (anchor, reveal) = if same_session {
            (
                matching_row(&self.lines, lines, top.item_ix),
                self.reveal
                    .and_then(|(index, _)| matching_row(&self.lines, lines, index))
                    .map(|index| (index, false)),
            )
        } else {
            (None, None)
        };

        self.reveal = reveal;
        self.list.reset_with_uniform_height(count, row_height);
        if let Some(item_ix) = anchor {
            self.list.scroll_to(ListOffset { item_ix, offset_in_item: top.offset_in_item });
        }
        self.session = Some(session.clone());
        self.lines.clear();
        self.lines.extend_from_slice(lines);
    }

    /// Brings a row whose height is changing whole into view once a layout has measured it.
    pub(super) fn reveal_when_measured(&mut self, index: usize) {
        self.reveal = Some((index, false));
    }

    /// Runs once per render, before the list is built with the same `padding`. A row taller than
    /// the room inside the padding opens at its top, so its summary and toggle stay in view.
    pub(super) fn settle_reveal(&mut self, padding: Pixels) {
        match self.reveal {
            Some((index, true)) => {
                let room = self.list.viewport_bounds().size.height - padding * 2.;
                if self.list.bounds_for_item(index).is_some_and(|row| row.size.height > room) {
                    self.list.scroll_to(ListOffset { item_ix: index, offset_in_item: Pixels::ZERO });
                } else {
                    self.list.scroll_to_reveal_item(index);
                }
                self.reveal = None;
            }
            Some((index, false)) => self.reveal = Some((index, true)),
            None => {}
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
            .test_support()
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

fn matching_row(previous: &[LogLine], lines: &[LogLine], old_row: usize) -> Option<usize> {
    if old_row == 0 {
        return Some(0);
    }
    let old_index = previous.len().checked_sub(old_row)?;
    let event = previous.get(old_index)?;
    let first_possible_drop = previous.len().saturating_sub(lines.len());
    let dropped = (first_possible_drop..previous.len())
        .find(|&dropped| lines.starts_with(&previous[dropped..]));
    if let Some(dropped) = dropped {
        return old_index.checked_sub(dropped).map(|index| lines.len() - index);
    }

    let before = old_index.checked_sub(1).and_then(|index| previous.get(index));
    let after = previous.get(old_index + 1);
    lines
        .iter()
        .enumerate()
        .filter(|(_, line)| *line == event)
        .min_by_key(|(index, _)| {
            let neighbor_before = index.checked_sub(1).and_then(|index| lines.get(index));
            let neighbor_after = lines.get(index + 1);
            let mismatches = usize::from(neighbor_before != before)
                + usize::from(neighbor_after != after);
            (mismatches, (lines.len() - index).abs_diff(old_row))
        })
        .map(|(index, _)| lines.len() - index)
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
    fn detail_event_viewport_pending_reveal_follows_its_row_when_events_arrive() {
        let wish = "wish".into();
        let rows: Vec<_> = (0..33).map(|index| row(index.to_string())).collect();
        let mut viewport = EventViewport::new();
        viewport.sync(&wish, &rows[..30], components::LOG_HEIGHT);
        viewport.reveal_when_measured(5);
        viewport.sync(&wish, &rows, components::LOG_HEIGHT);
        assert_eq!(
            viewport.reveal,
            Some((8, false)),
            "a pending reveal must keep its event when newer events are spliced in above it"
        );
    }

    #[test]
    fn detail_event_viewport_pending_reveal_follows_its_row_when_a_full_log_rotates() {
        let wish = "wish".into();
        let rows: Vec<_> = (0..2_003).map(|index| row(index.to_string())).collect();
        let mut viewport = EventViewport::new();
        viewport.sync(&wish, &rows[..2_000], components::LOG_HEIGHT);
        viewport.reveal_when_measured(5);
        let revealed = event_at(&rows[..2_000], 5);

        let rotated = &rows[3..];
        viewport.sync(&wish, rotated, components::LOG_HEIGHT);
        assert_eq!(
            viewport.reveal,
            Some((8, false)),
            "a pending reveal must keep its event, unmeasured, when a full log rotates"
        );
        assert_eq!(event_at(rotated, 8), revealed);

        viewport.sync(&wish, &rows[2_001..], components::LOG_HEIGHT);
        assert_eq!(viewport.reveal, None, "a reveal whose event rotated out must be dropped");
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

    #[test]
    fn detail_event_viewport_keeps_the_same_occurrence_when_a_full_log_rotates() {
        let wish = "wish".into();
        let rows: Vec<_> = (0..2_003)
            .map(|index| {
                let text = match index {
                    0 => 3,
                    1_987..=1_989 => index - 3,
                    _ => index,
                };
                row(text.to_string())
            })
            .collect();
        let mut viewport = EventViewport::new();
        viewport.sync(&wish, &rows[..2_000], components::LOG_HEIGHT);
        let offset_in_item = theme::space(theme::Density::Comfortable, Step::Sm);
        viewport.list.scroll_to(ListOffset { item_ix: 15, offset_in_item });

        viewport.sync(&wish, &rows[3..], components::LOG_HEIGHT);
        assert_eq!(
            viewport.list.logical_scroll_top(),
            ListOffset { item_ix: 18, offset_in_item },
            "FIFO rotation must keep the same duplicate occurrence and its intra-row offset"
        );
    }
}
