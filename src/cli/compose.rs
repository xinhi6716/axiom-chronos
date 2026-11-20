use std::sync::OnceLock;

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| {
        crate::orch::ext::install_engine(crate::orch::ext::EngineCommands {
            arena: crate::engine::arena::command,
            help: crate::engine::pstack::help_command,
            sharpen: crate::engine::pstack::sharpen_command,
        });
    });
}
