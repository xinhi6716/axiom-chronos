use crate::base::{self, Failure, Res};

/// Lib tests must explicitly supply member commands before resolving any executable.
pub(crate) fn resolve(variable: &str, binary: &str) -> Res<Vec<String>> {
    if cfg!(test) && std::env::var_os(variable).is_none() {
        return Err(Failure::new("test_member_command", format!("lib test requires {variable}; refusing to resolve {binary}")));
    }
    base::resolve_command(variable, binary)
}

/// Member lib tests own their home and fake overrides independently of the invoking shell.
#[cfg(test)]
pub(super) fn isolated_home(full_name: &str) -> bool {
    let name = full_name.split_once("::").unwrap().1;
    if std::env::var("AXIOM_LIB_HOME_CHILD").as_deref() == Ok(name) { return false; }
    let home = tempfile::tempdir().unwrap();
    crate::council::sandbox_guard::set_opt_out(home.path(), true).unwrap();
    let mut command = base::proc::cmd(std::env::current_exe().unwrap());
    command.args(["--exact", name, "--nocapture"])
        .env("AXIOM_LIB_HOME_CHILD", name).env("AXIOM_HOME", home.path()).env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA");
    let python = std::env::var("AXIOM_TEST_PYTHON").unwrap_or_else(|_| if cfg!(windows) { "python" } else { "python3" }.into());
    for (variable, fake) in [("AXIOM_CLAUDE_CMD", "fake_claude"), ("AXIOM_AGY_CMD", "fake_member"), ("AXIOM_CODEX_CMD", "fake_codex")] {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fakes").join(format!("{fake}.py"));
        command.env(variable, serde_json::to_string(&[python.as_str(), "-I", &script.to_string_lossy()]).unwrap());
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "isolated lib test {name}:\n{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusal_assertions_are_named() {
        let source = include_str!("commands.rs").rsplit_once("fn unset_member_overrides_refuse_real_binaries()").unwrap().1;
        assert!(source.contains(&["lib test must refuse to resolve", " {binary} without {variable}"].concat()),
            "refusal child must carry the named refusal assertion");
        assert!(source.contains(&["unset_member_overrides_refuse_real_binaries", ": "].concat()),
            "refusal parent must prefix the child output with its test name");
    }

    #[test]
    fn unset_member_overrides_refuse_real_binaries() {
        let variables = [("AXIOM_CLAUDE_CMD", "claude"), ("AXIOM_AGY_CMD", "agy"), ("AXIOM_CODEX_CMD", "codex")];
        if std::env::var_os("AXIOM_COMMAND_REFUSAL_CHILD").is_some() {
            for (variable, binary) in variables {
                assert!(std::env::var_os(variable).is_none());
                let result = resolve(variable, binary);
                assert!(result.is_err(), "lib test must refuse to resolve {binary} without {variable}");
                let error = result.unwrap_err();
                assert_eq!(error.kind, "test_member_command");
                assert!(error.message.contains(variable));
            }
            return;
        }
        let home = tempfile::tempdir().unwrap();
        let mut command = base::proc::cmd(std::env::current_exe().unwrap());
        command.args(["--exact", "council::commands::tests::unset_member_overrides_refuse_real_binaries", "--nocapture"])
            .env("AXIOM_COMMAND_REFUSAL_CHILD", "1").env("AXIOM_HOME", home.path()).env_remove("AXIOM_DATA_HOME").env_remove("CLAUDE_PLUGIN_DATA");
        for (variable, _) in variables { command.env_remove(variable); }
        let output = command.output().unwrap();
        assert!(output.status.success(), "unset_member_overrides_refuse_real_binaries: {}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    }
}
