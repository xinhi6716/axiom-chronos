use std::io::Write;

#[cfg(feature = "app")]
pub(crate) use crate::service::diagnostics::{checks, Check};
#[cfg(not(feature = "app"))]
use crate::service::diagnostics::checks;

pub fn doctor(out: &mut dyn Write) -> i32 {
    let checks = checks();
    let failed = checks.iter().any(|c| !c.ok && c.required);
    for c in checks {
        let mark = if c.ok {
            "ok "
        } else if c.required {
            "ERR"
        } else {
            "warn"
        };
        let _ = writeln!(out, "{mark:4} {:12} {}", c.label, c.detail);
    }
    i32::from(failed)
}
