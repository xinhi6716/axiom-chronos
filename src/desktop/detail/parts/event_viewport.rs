use super::*;

struct EventViewport {
    list: ListState,
}

impl EventViewport {
    fn new() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, components::tokens::LOG_OVERSCAN),
        }
    }

    fn sync(&mut self, _: &SharedString, _: usize, _: Pixels) {
        // not_implemented
    }
}

fn event_at(_: &[LogLine], _: usize) -> Option<&LogLine> {
    None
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
        viewport.sync(&"wish".into(), rows.len(), components::LOG_HEIGHT);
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
        viewport.sync(&wish, 30, components::LOG_HEIGHT);
        let offset_in_item = theme::space(theme::Density::Comfortable, Step::Sm);
        viewport.list.scroll_to(ListOffset { item_ix: 12, offset_in_item });
        viewport.sync(&wish, 33, components::LOG_HEIGHT);
        assert_eq!(
            viewport.list.logical_scroll_top(),
            ListOffset { item_ix: 15, offset_in_item },
            "newer events must not displace the reader's current row"
        );
        viewport.sync(&"other".into(), 33, components::LOG_HEIGHT);
        assert_eq!(
            viewport.list.logical_scroll_top(),
            ListOffset::default(),
            "another wish must start at its Overview"
        );
        viewport.sync(&"other".into(), 0, components::LOG_HEIGHT);
        assert_eq!(viewport.list.item_count(), 1, "an empty log still has an Overview");
    }
}
