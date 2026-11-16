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
        "attach" | "steer" | "release" => Some(crate::service::steer::command(cmd, args)),
        "lint" if args.iter().any(|arg| arg == "--prose") => Some(crate::prose::command(args)),
        "lint" if args.iter().any(|arg| arg == "--code") => Some(crate::slop::command(args)),
        _ => None,
    }
}
