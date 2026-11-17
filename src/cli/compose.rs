use std::sync::OnceLock;

pub fn compose() {
    static COMPOSED: OnceLock<()> = OnceLock::new();
    COMPOSED.get_or_init(|| { let _ = crate::council::Setup::install_claude_adapter(); });
}
