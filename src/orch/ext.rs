type SteerCommand = fn(&str, &[String]) -> i32;
static STEER: std::sync::OnceLock<SteerCommand> = std::sync::OnceLock::new();

pub(crate) fn install_steer(command: SteerCommand) {
    STEER.set(command).expect("steer command already installed");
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
        "lint" if args.iter().any(|arg| arg == "--prose") => Some(crate::prose::command(args)),
        "lint" if args.iter().any(|arg| arg == "--code") => Some(crate::slop::command(args)),
        _ => None,
    }
}
