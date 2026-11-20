type Command = fn(&[String]) -> i32;

pub(crate) struct EngineCommands {
    pub arena: Command,
    pub help: Command,
    pub sharpen: Command,
}

static ENGINE: std::sync::OnceLock<EngineCommands> = std::sync::OnceLock::new();

pub(crate) fn install_engine(commands: EngineCommands) {
    assert!(ENGINE.set(commands).is_ok(), "engine commands already installed");
}

pub fn orch(cmd: &str, args: &[String]) -> Option<i32> {
    match cmd {
        "arena" => Some((ENGINE.get()?.arena)(args)),
        _ => None,
    }
}
pub fn axiom(cmd: &str, args: &[String]) -> Option<i32> {
    match cmd {
        "help" => Some((ENGINE.get()?.help)(args)),
        "sharpen" => Some((ENGINE.get()?.sharpen)(args)),
        "attach" | "steer" | "release" => Some(crate::service::steer::command(cmd, args)),
        "lint" if args.iter().any(|arg| arg == "--prose") => Some(crate::prose::command(args)),
        "lint" if args.iter().any(|arg| arg == "--code") => Some(crate::slop::command(args)),
        _ => None,
    }
}
