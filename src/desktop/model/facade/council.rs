/// Which council members can run on this machine, besides Astra.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Members {
    /// Fable 5.2 runs through `claude`.
    pub fable: bool,
    /// Argon runs through `agy`.
    pub argon: bool,
}

impl Members {
    /// Looks for the commands the way the council does, including the override variables.
    pub fn detect() -> Self {
        Self {
            fable: crate::desktop::model::facade::settings::command_exists("AXIOM_CLAUDE_CMD", "claude"),
            argon: crate::desktop::model::facade::settings::command_exists("AXIOM_AGY_CMD", "agy"),
        }
    }

    /// What to tell the user when a member is missing, or `None` when the full council can run.
    pub fn shortfall(self) -> Option<&'static str> {
        match (self.fable, self.argon) {
            (true, true) => None,
            (true, false) => Some("agy is not installed, so the council will run with fewer members: without Argon."),
            (false, true) => Some("claude is not installed, so the council will run with fewer members: without Fable."),
            (false, false) => Some("agy and claude are not installed, so the council will run with fewer members: Astra alone."),
        }
    }
}
