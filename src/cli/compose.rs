use std::sync::OnceLock;

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::orch::ext::install_steer(crate::service::steer::command);
        crate::orch::ext::install_lint(lint);
        crate::orch::ext::install_engine(crate::orch::ext::EngineCommands {
            arena: crate::engine::arena::command,
            help: crate::engine::pstack::help_command,
            sharpen: crate::engine::pstack::sharpen_command,
        });
    });
}

fn lint(args: &[String]) -> Option<i32> {
    if args.iter().any(|arg| arg == "--prose") {
        Some(crate::prose::command(args))
    } else if args.iter().any(|arg| arg == "--code") {
        Some(crate::slop::command(args))
    } else {
        None
    }
}
