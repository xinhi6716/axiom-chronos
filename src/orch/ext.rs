type SteerCommand = fn(&str, &[String]) -> i32;
type LintCommand = fn(&[String]) -> Option<i32>;
static STEER: std::sync::OnceLock<SteerCommand> = std::sync::OnceLock::new();
static LINT: std::sync::OnceLock<LintCommand> = std::sync::OnceLock::new();

pub(crate) fn install_steer(command: SteerCommand) {
    STEER.set(command).expect("steer command already installed");
}

pub(crate) fn install_lint(command: LintCommand) {
    LINT.set(command).expect("lint command already installed");
}

pub fn orch(cmd: &str, args: &[String]) -> Option<i32> {
    match cmd {
        "arena" => Some(crate::engine::arena::command(args)),
        _ => None,
    }
}
pub fn axiom(cmd: &str, args: &[String]) -> Option<i32> {
    match cmd {
        "help" => Some(crate::engine::pstack::help_command(args)),
        "sharpen" => Some(crate::engine::pstack::sharpen_command(args)),
        "attach" | "steer" | "release" => STEER.get().map(|run| run(cmd, args)),
        "lint" => LINT.get().and_then(|run| run(args)),
        _ => None,
    }
}
