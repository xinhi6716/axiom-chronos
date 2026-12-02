//! When the run labels that read the wall clock next read differently. The engine pushes a wish
//! only when it changes, so a wish that reads the same no longer redraws the window, and these
//! labels need a redraw of their own when the clock alone changes them.
use super::board::{board_lines, BoardLines};
use super::{work, AppState, Lang, Run};
use gpui_kit::SharedString;
use std::time::Duration;

/// Clock-driven changes come at most a day apart (a board age in days, a last-activity line each
/// minute), so two days bound the search.
const HORIZON_MS: i64 = 2 * 86_400_000;
const MS_PER_S: i64 = 1000;

/// How long after `now` (time since the Unix epoch) the labels drawn from `state` read differently
/// with no new data: the open wish's last-activity line, live stage and elapsed time on the Run
/// screen, and the age in a board's "last written" note. `None` when none of them depends on the
/// clock. Only the open wish is drawn with its elapsed time, so only its time waits on the clock.
pub(in crate::desktop) fn next_repaint(state: &AppState, lang: Lang, now: Duration) -> Option<Duration> {
    let now_ms = i64::try_from(now.as_millis()).ok()?;
    // The Run screen formats its line from `ux.now_ms()`, which a fixed demo or test clock holds.
    let open = state.run().filter(|_| state.ux.clock_ms.is_none());
    let line = open.and_then(|run| first_change(now_ms, |at| open_line(state, run, lang, at)));
    // Boards read the wall clock in seconds. Only a board with a "last written" age changes.
    let boards = state.runs.iter().filter_map(|run| {
        let entry = state.board.get(&run.session)?;
        first_change(now_ms, |at| -> BoardLines { board_lines(run, Some(entry), at.div_euclid(MS_PER_S), lang, None) })
    });
    let at = line.into_iter().chain(boards).min()?;
    Some(Duration::from_millis(u64::try_from(at - now_ms).ok()?))
}

/// The open wish's last-activity line and live stage, and its elapsed time, at `at` (ms since the
/// Unix epoch), as the Run screen draws them.
type OpenLine = (Option<(String, Option<(SharedString, SharedString)>)>, Option<SharedString>);
fn open_line(state: &AppState, run: &Run, lang: Lang, at: i64) -> OpenLine {
    let activity = state.ux.activity.get(&run.session).map(|projection| {
        let stage = work::live_stage(run, projection, at, lang).map(|stage| (stage.name, stage.actor));
        (work::heartbeat_text(projection.pulse(at), at, lang), stage)
    });
    (activity, run.elapsed_at(u64::try_from(at.div_euclid(MS_PER_S)).unwrap_or(0)))
}

/// The first millisecond after `now` at which `labels` read differently, within the horizon. Every
/// clock-driven change in them only moves forward (ages grow, a lost signal stays lost, a live stage
/// once gone stays gone), so once they differ from `now`'s they differ at every later time, and a
/// bisection finds the first change.
fn first_change<T: PartialEq>(now: i64, labels: impl Fn(i64) -> T) -> Option<i64> {
    let start = labels(now);
    let (mut same, mut changed) = (now, now.checked_add(HORIZON_MS)?);
    if labels(changed) == start {
        return None;
    }
    while changed - same > 1 {
        let mid = same + (changed - same) / 2;
        if labels(mid) == start {
            same = mid;
        } else {
            changed = mid;
        }
    }
    Some(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::model::{BoardEntry, BoardStatus, BoardText};
    use crate::desktop::ux::activity::Projection;

    const NOW_MS: i64 = 1_800_000_000_000;

    fn state() -> AppState {
        let mut state = crate::desktop::demo::state();
        state.ux = Default::default();
        state.board.clear();
        state.current = Some(0);
        state
    }

    fn after(state: &AppState) -> Option<Duration> {
        next_repaint(state, Lang::En, Duration::from_millis(NOW_MS as u64))
    }

    fn seen(state: &mut AppState, last_seen_ms: i64, last_activity_ms: Option<i64>) {
        let session = state.runs[0].session.clone();
        state.ux.activity.insert(session, Projection { last_seq: 1, last_seen_ms: Some(last_seen_ms), last_activity_ms, ..Default::default() });
    }

    #[test]
    fn nothing_waits_on_the_clock_without_an_open_projection_or_a_board_age() {
        let mut state = state();
        assert_eq!(after(&state), None, "no activity read and no board: nothing reads the clock");
        seen(&mut state, NOW_MS - 1_000, Some(NOW_MS - 1_000));
        state.ux.clock_ms = Some(NOW_MS);
        assert_eq!(after(&state), None, "a fixed clock never moves the Run screen's line");
    }

    #[test]
    fn the_open_line_repaints_at_its_next_second_then_minute_then_lost_signal() {
        let mut state = state();
        // "Last activity: 1 s ago" from 1 000 ms after the activity; 400 ms of it have passed.
        seen(&mut state, NOW_MS - 1_400, Some(NOW_MS - 1_400));
        assert_eq!(after(&state), Some(Duration::from_millis(600)));
        // "2 min ago" turns "3 min ago" when the activity is 180 s old.
        seen(&mut state, NOW_MS - 1_400, Some(NOW_MS - 150_000));
        assert_eq!(after(&state), Some(Duration::from_secs(30)));
        // A signal 100 s old is lost at 120 s, before the activity line's next minute.
        seen(&mut state, NOW_MS - 100_000, Some(NOW_MS - 150_000));
        assert_eq!(after(&state), Some(Duration::from_millis(20_001)));
        // Lost: "No signal for 2 min" turns "3 min" at 180 s.
        seen(&mut state, NOW_MS - 170_000, None);
        assert_eq!(after(&state), Some(Duration::from_secs(10)));
    }

    /// The engine leaves a live run's elapsed time to the screen that draws it: the open run's
    /// redraws when its minute turns, and a run that is not open waits on no clock.
    #[test]
    fn only_the_open_live_run_repaints_when_its_elapsed_minute_turns() {
        let mut state = state();
        for run in &mut state.runs[..2] {
            run.status = crate::desktop::model::RunStatus::Active;
            run.elapsed = None;
            // "1 m" until it is 120 s old.
            run.started_at = Some((NOW_MS / MS_PER_S - 90) as u64);
        }
        assert_eq!(after(&state), Some(Duration::from_secs(30)), "the open run's \"1 m\" turns \"2 m\"");
        state.runs[0].elapsed = Some("4 h 36 m".into());
        assert_eq!(after(&state), None, "a live run that is not open waits on no clock");
    }

    #[test]
    fn a_board_age_repaints_when_its_minute_turns_and_a_settled_board_never() {
        let mut state = state();
        let session = state.runs[1].session.clone();
        let text = BoardText { recent: "Built the parser".into(), next: None, written_unix: NOW_MS / 1000 - 90 };
        state.board.insert(session.clone(), BoardEntry { status: BoardStatus::Writing, text: Some(text) });
        assert_eq!(after(&state), Some(Duration::from_secs(30)), "\"1 min ago\" turns \"2 min ago\"");
        state.board.get_mut(&session).unwrap().status = BoardStatus::Idle;
        assert_eq!(after(&state), None, "a written board with no age on it never reads the clock");
    }
}
