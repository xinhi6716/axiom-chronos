use super::unavailable;
use crate::base::{events, Res};
use serde_json::json;
use std::{ffi::OsStr, fs, io, path::Path};

#[derive(Default)]
struct SandboxConfig {
    allow_unsandboxed: Option<bool>,
    max_input_bytes: Option<u64>,
}

fn configured(home: &Path) -> io::Result<SandboxConfig> {
    let text = match fs::read_to_string(home.join("config.toml")) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(SandboxConfig::default()),
        Err(err) => return Err(err),
    };
    let mut table = Vec::new();
    let mut found_table = false;
    let mut config = SandboxConfig::default();
    for statement in statements(&text)? {
        if let Some(header) = statement.strip_prefix('[') {
            let (header, array) = match header.strip_prefix('[') {
                Some(header) => (header.strip_suffix("]]"), true),
                None => (header.strip_suffix(']'), false),
            };
            let (key, rest) = key_path(header.ok_or_else(invalid_config)?)?;
            if !rest.is_empty() {
                return Err(invalid_config());
            }
            if key.first().is_some_and(|name| name == "sandbox") {
                if key.len() == 1 {
                    if array || found_table {
                        return Err(invalid_config());
                    }
                    found_table = true;
                } else if key[1] == "allow_unsandboxed"
                    || key[1] == "max_input_bytes"
                {
                    return Err(invalid_config());
                }
            }
            table = key;
        } else {
            let (key, rest) = key_path(statement)?;
            let value = rest.strip_prefix('=').ok_or_else(invalid_config)?.trim();
            if value.is_empty() || (table.is_empty() && key[0] == "sandbox") {
                return Err(invalid_config());
            }
            if table != ["sandbox"] {
                continue;
            }
            match key[0].as_str() {
                "allow_unsandboxed" => {
                    if config.allow_unsandboxed.is_some() || key.len() != 1 {
                        return Err(invalid_config());
                    }
                    config.allow_unsandboxed = Some(match value {
                        "true" => true,
                        "false" => false,
                        _ => return Err(io::Error::other("allow_unsandboxed must be a boolean")),
                    });
                }
                "max_input_bytes" => {
                    if config.max_input_bytes.is_some() || key.len() != 1 {
                        return Err(invalid_config());
                    }
                    config.max_input_bytes = Some(value.parse::<u64>().map_err(|_| {
                        io::Error::new(
                            io::ErrorKind::InvalidData,
                            "max_input_bytes must be a nonnegative decimal integer",
                        )
                    })?);
                }
                _ => {}
            }
        }
    }
    Ok(config)
}

pub(super) fn input_limit(home: &Path) -> io::Result<u64> {
    const DEFAULT_MAX_INPUT_BYTES: u64 = 256 * 1024 * 1024;
    Ok(configured(home)?
        .max_input_bytes
        .unwrap_or(DEFAULT_MAX_INPUT_BYTES))
}

pub(super) fn enabled(home: &Path) -> io::Result<bool> {
    Ok(configured(home)?.allow_unsandboxed == Some(true))
}

fn invalid_config() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "malformed or ambiguous sandbox configuration",
    )
}

fn key_path(mut text: &str) -> io::Result<(Vec<String>, &str)> {
    let mut keys = Vec::new();
    loop {
        text = text.trim_start();
        let end = match text.as_bytes().first() {
            Some(b'\'' | b'"') => string_end(text.as_bytes(), 0, false)?,
            _ => text
                .find(|ch: char| !ch.is_ascii_alphanumeric() && ch != '_' && ch != '-')
                .unwrap_or(text.len()),
        };
        if end == 0 {
            return Err(invalid_config());
        }
        let (key, tail) = text.split_at(end);
        let value = if let Some(literal) = key.strip_prefix('\'') {
            literal
                .strip_suffix('\'')
                .ok_or_else(invalid_config)?
                .to_owned()
        } else if key.starts_with('"') {
            serde_json::from_str(key).map_err(io::Error::other)?
        } else {
            key.to_owned()
        };
        keys.push(value);
        match tail.trim_start().strip_prefix('.') {
            Some(next) => text = next,
            None => return Ok((keys, tail.trim_start())),
        }
    }
}

fn string_end(bytes: &[u8], start: usize, allow_multiline: bool) -> io::Result<usize> {
    let quote = bytes[start];
    let multiline = allow_multiline && bytes.get(start..start + 3) == Some(&[quote; 3]);
    let mut at = start + if multiline { 3 } else { 1 };
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\\' if quote == b'"' => at += 2,
            b'\n' | b'\r' if !multiline => return Err(invalid_config()),
            byte if byte == quote && !multiline => return Ok(at + 1),
            byte if byte == quote && bytes.get(at..at + 3) == Some(&[quote; 3]) => {
                let end = at
                    + bytes[at..]
                        .iter()
                        .take_while(|&&byte| byte == quote)
                        .count();
                return if end - at <= 5 {
                    Ok(end)
                } else {
                    Err(invalid_config())
                };
            }
            _ => at += 1,
        }
    }
    Err(invalid_config())
}

fn statements(text: &str) -> io::Result<Vec<&str>> {
    let bytes = text.as_bytes();
    let mut brackets = Vec::new();
    let mut statements = Vec::new();
    let (mut start, mut at) = (0, 0);
    while let Some(&byte) = bytes.get(at) {
        match byte {
            b'\'' | b'"' => {
                at = string_end(bytes, at, true)?;
                continue;
            }
            b'[' => brackets.push(b']'),
            b'{' => brackets.push(b'}'),
            b']' | b'}' if brackets.pop() != Some(byte) => return Err(invalid_config()),
            b'\n' | b'#' if brackets.is_empty() => {
                let statement = text[start..at].trim();
                if !statement.is_empty() {
                    statements.push(statement);
                }
                if byte == b'#' {
                    at += bytes[at..]
                        .iter()
                        .position(|&byte| byte == b'\n')
                        .unwrap_or(bytes.len() - at);
                }
                start = (at + 1).min(bytes.len());
            }
            b'#' => {
                at += bytes[at..]
                    .iter()
                    .position(|&byte| byte == b'\n')
                    .unwrap_or(bytes.len() - at);
            }
            _ => {}
        }
        at += 1;
    }
    if !brackets.is_empty() {
        return Err(invalid_config());
    }
    let last = text[start..].trim();
    if !last.is_empty() {
        statements.push(last);
    }
    Ok(statements)
}

pub(super) fn record(home: &Path, program: &OsStr, reason: &str) -> Res<()> {
    let config =
        configured(home).map_err(|err| unavailable(format!("{reason}; config.toml: {err}")))?;
    if config.allow_unsandboxed != Some(true) {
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
