use super::unavailable;
use crate::base::Res;
use std::path::Path;

pub(super) fn record(_home: &Path, _program: &std::ffi::OsStr, reason: &str) -> Res<()> {
    Err(unavailable(reason))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::events::read_events;
    use std::{ffi::OsStr, fs};

    #[test]
    fn explicit_opt_out_records_each_attempt() {
        let home = tempfile::tempdir().unwrap();
        let program = OsStr::new("fake-cli");
        let reason = "test: no OS sandbox";
        let failure = record(home.path(), program, reason).unwrap_err();
        assert_eq!(failure.kind, "sandbox_unavailable");
        fs::write(
            home.path().join("config.toml"),
            "# test config\n[sandbox]\nallow_unsandboxed = true # owner opt-out\n",
        ).unwrap();
        let result = record(home.path(), program, reason);
        assert!(result.is_ok(), "explicit opt-out records evidence before launch: {:?}", result.err());
        record(home.path(), program, reason).unwrap();
        let evidence = read_events(&home.path().join("sandbox"), 0).unwrap();
        assert_eq!(evidence.len(), 2);
        for event in evidence {
            assert_eq!(event.kind, "sandbox_opted_out");
            assert_eq!(event.data["sandbox"], "opted_out");
            assert_eq!(event.data["reason"], reason);
            assert_eq!(event.data["program"], "fake-cli");
        }
    }

    #[test]
    fn opt_out_requires_unambiguous_config() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("config.toml");
        let program = OsStr::new("fake-cli");
        let reason = "test unavailable";
        let true_setting = "[sandbox]\nallow_unsandboxed=true";
        fs::write(&path, true_setting).unwrap();
        assert!(record(home.path(), program, reason).is_ok(), "valid owner setting authorizes opt-out");
        for config in [
            "[sandbox]\nallow_unsandboxed=false",
            "[sandbox]\nallow_unsandboxed=\"true\"",
            "[sandbox]\nallow_unsandboxed=true\nallow_unsandboxed=false",
            "[different]\nallow_unsandboxed=true",
            "example = '''\n[sandbox]\nallow_unsandboxed=true\n'''",
        ] {
            fs::write(&path, config).unwrap();
            let err = record(home.path(), program, reason).unwrap_err();
            assert_eq!(err.kind, "sandbox_unavailable", "refuse ambiguous opt-out");
        }
        assert_eq!(read_events(&home.path().join("sandbox"), 0).unwrap().len(), 1);
    }

    #[test]
    fn refuses_when_opt_out_evidence_cannot_be_written() {
        let home = tempfile::tempdir().unwrap();
        fs::write(home.path().join("config.toml"), "[sandbox]\nallow_unsandboxed=true").unwrap();
        fs::write(home.path().join("sandbox"), "not an evidence directory").unwrap();
        let error = record(home.path(), OsStr::new("fake-cli"), "unavailable").unwrap_err();
        assert!(error.message.contains("could not record opt-out"), "an evidence failure refuses launch: {error}");
    }
}
