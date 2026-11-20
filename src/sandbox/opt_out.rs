use super::unavailable;
use crate::base::{events, Res};
use serde_json::json;
use std::{ffi::OsStr, fs, io, path::Path};

fn configured(home: &Path) -> io::Result<bool> {
    let text = match fs::read_to_string(home.join("config.toml")) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    let mut lines = text
        .lines()
        .map(|line| {
            line.split_once('#')
                .map_or(line, |(content, _)| content)
                .trim()
        })
        .filter(|line| !line.is_empty());
    let table = lines.next();
    let setting = lines.next().and_then(|line| line.split_once('='));
    match (table, setting, lines.next()) {
        (Some("[sandbox]"), Some((key, value)), None) if key.trim() == "allow_unsandboxed" => {
            match value.trim() {
                "true" => Ok(true),
                "false" => Ok(false),
                _ => Err(io::Error::other("allow_unsandboxed must be a boolean")),
            }
        }
        (None, None, None) => Ok(false),
        _ => Err(io::Error::other(
            "expected the [sandbox] allow_unsandboxed setting",
        )),
    }
}

pub(super) fn record(home: &Path, program: &OsStr, reason: &str) -> Res<()> {
    if !configured(home).map_err(|err| unavailable(format!("{reason}; config.toml: {err}")))? {
        return Err(unavailable(reason));
    }
    events::append_event(
        &home.join("sandbox"),
        "sandbox_opted_out",
        None,
        None,
        json!({
            "sandbox": "opted_out",
            "reason": reason,
            "program": program.to_string_lossy(),
        }),
    )
    .map_err(|err| unavailable(format!("{reason}; could not record opt-out: {err}")))?;
    eprintln!(
        "sandbox: opted_out for {} ({reason})",
        program.to_string_lossy()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::base::events::read_events;

    #[test]
    fn explicit_opt_out_records_each_attempt() {
        let home = tempfile::tempdir().unwrap();
        let program = OsStr::new("fake-cli");
        let reason = "test: no OS sandbox";
        let failure = record(home.path(), program, reason).unwrap_err();
        assert_eq!(failure.kind, "sandbox_unavailable");
        fs::write(
            home.path().join("config.toml"),
            "# test config\n[model]\nname = \"role#name\"\n\n[sandbox]\nallow_unsandboxed = true # owner opt-out\n\n[store]\nkeep = 2\n",
        )
        .unwrap();
        let result = record(home.path(), program, reason);
        assert!(
            result.is_ok(),
            "explicit opt-out records evidence before launch: {:?}",
            result.err()
        );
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
        assert!(
            record(home.path(), program, reason).is_ok(),
            "valid owner setting authorizes opt-out"
        );
        for config in [
            "[sandbox]\nallow_unsandboxed=false",
            "[sandbox]\nallow_unsandboxed=\"true\"",
            "[sandbox]\nallow_unsandboxed=true\nallow_unsandboxed=false",
            "[different]\nallow_unsandboxed=true",
            "example = '''\n[sandbox]\nallow_unsandboxed=true\n'''",
            "[different]\nexample = \"\"\"\n[sandbox]\nallow_unsandboxed=true\n\"\"\"",
            "[sandbox]\nallow_unsandboxed=true\n[\"sandbox\"]\nallow_unsandboxed=false",
        ] {
            fs::write(&path, config).unwrap();
            let err = record(home.path(), program, reason).unwrap_err();
            assert_eq!(err.kind, "sandbox_unavailable", "refuse ambiguous opt-out");
        }
        assert_eq!(
            read_events(&home.path().join("sandbox"), 0).unwrap().len(),
            1
        );
    }

    #[test]
    fn refuses_when_opt_out_evidence_cannot_be_written() {
        let home = tempfile::tempdir().unwrap();
        fs::write(
            home.path().join("config.toml"),
            "[sandbox]\nallow_unsandboxed=true",
        )
        .unwrap();
        fs::write(home.path().join("sandbox"), "not an evidence directory").unwrap();
        let error = record(home.path(), OsStr::new("fake-cli"), "unavailable").unwrap_err();
        assert!(
            error.message.contains("could not record opt-out"),
            "an evidence failure refuses launch: {error}"
        );
    }
}
