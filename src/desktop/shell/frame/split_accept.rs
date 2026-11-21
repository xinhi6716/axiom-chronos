use super::{AppState, Launch, Shell};
use crate::desktop::targets::{CaptureState, Target, Unregistered};
use gpui_kit::{Context, Entity, Window};

#[test]
fn shell_frame_stays_within_source_budget() {
    let paths = [
        ("shell.rs", include_str!("../../shell.rs")),
        ("shell/background.rs", include_str!("../background.rs")),
        ("shell/logic.rs", include_str!("../logic.rs")),
        ("shell/pages.rs", include_str!("../pages.rs")),
        ("shell/frame/split_accept.rs", include_str!("split_accept.rs")),
    ];
    for (path, source) in paths {
        let lines = source.lines().count();
        assert!(lines <= 800, "{path} has {lines} lines, exceeding 800");
    }
}

#[test]
fn shell_entry_points_keep_their_signatures() {
    let _: fn(Entity<AppState>, bool, &mut Window, &mut Context<Shell>) -> Shell = Shell::new;
    let _: fn(Shell, Launch) -> Shell = Shell::with_launch;
    let _: fn(
        &mut Shell,
        &Target,
        CaptureState,
        &mut Window,
        &mut Context<Shell>,
    ) -> Result<(), Unregistered> = Shell::open_target;
}
