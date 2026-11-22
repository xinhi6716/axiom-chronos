use crate::{
    base::{self, Failure, Res},
    desktop::ux::seams::{GhOutcome, GhRunner, OptimizerRunner, Proposal, ProposalLang},
};
use std::{io::Write, path::Path, process::{Command, Stdio}, time::Duration};

const GIT_TIMEOUT_SECONDS: u64 = 6;
const LIST_TIMEOUT_SECONDS: u64 = 15;
const GITHUB_TIMEOUT_SECONDS: u64 = 20;
const OPTIMIZE_TIMEOUT_SECONDS: u64 = 90;

pub(super) const GIT_TIMEOUT: Duration = Duration::from_secs(GIT_TIMEOUT_SECONDS);
pub(super) const LIST_TIMEOUT: Duration = Duration::from_secs(LIST_TIMEOUT_SECONDS);
pub(super) const GITHUB_TIMEOUT: Duration = Duration::from_secs(GITHUB_TIMEOUT_SECONDS);

/// A git command in `folder` that takes no locks and opens no console window.
pub(super) fn git(folder: &Path, args: &[&str]) -> Command {
    let mut git = crate::base::proc::cmd("git");
    git.args(args).current_dir(folder).env("GIT_OPTIONAL_LOCKS", "0").stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        git.creation_flags(CREATE_NO_WINDOW);
    }
    git
}

pub(super) const OPTIMIZE_TIMEOUT: Duration = Duration::from_secs(OPTIMIZE_TIMEOUT_SECONDS);
pub(in crate::desktop) fn claude_args() -> &'static [&'static str] {
    &[
        "-p",
        "--model",
        "claude-sonnet-5-5",
        "--tools",
        "",
        "--strict-mcp-config",
        "--setting-sources",
        "local",
        "--output-format",
        "text",
    ]
}

pub(super) struct ClaudeOptimizer;
impl OptimizerRunner for ClaudeOptimizer {
    fn propose(&self, original: &str, lang: ProposalLang) -> Res<Proposal> {
        let mut command = base::proc::cmd("claude");
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command
            .args(claude_args())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| Failure::new("process", e.to_string()))?;
        let language = if lang == ProposalLang::ZhTw {
            "Traditional Chinese"
        } else {
            "English"
        };
        let input = format!("Improve the wish in {language}. Reply only with a JSON object containing string fields goal, scope, limits, acceptance and an array of strings ambiguities. Do not invent requirements.\nWish:\n{original}");
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| Failure::new("process", "missing stdin"))?;
        std::thread::spawn(move || {
            let _ = stdin.write_all(input.as_bytes());
        });
        let result = base::proc::capture(child, OPTIMIZE_TIMEOUT)?;
        if result.timed_out {
            return Err(Failure::new("timeout", "Optimizer timed out"));
        }
        if result.exit_code != 0 {
            return Err(Failure::new(
                "process",
                String::from_utf8_lossy(&result.stderr).into_owned(),
            ));
        }
        let v: serde_json::Value = serde_json::from_slice(&result.stdout)
            .map_err(|e| Failure::new("bad_format", e.to_string()))?;
        let parse = || -> Option<Proposal> {
            Some(Proposal {
                goal: v.get("goal")?.as_str()?.into(),
                scope: v.get("scope")?.as_str()?.into(),
                limits: v.get("limits")?.as_str()?.into(),
                acceptance: v.get("acceptance")?.as_str()?.into(),
                ambiguities: v
                    .get("ambiguities")?
                    .as_array()?
                    .iter()
                    .map(|x| x.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()?,
            })
        };
        parse().ok_or_else(|| Failure::new("bad_format", "Invalid proposal JSON"))
    }
}

pub(super) struct RealGh;
impl GhRunner for RealGh {
    fn run(&self, args: &[String], timeout: Duration) -> GhOutcome {
        let mut command = base::proc::cmd("gh");
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let child = match command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
        {
            Ok(child) => child,
            Err(_) => return GhOutcome::Missing,
        };
        match base::proc::capture(child, timeout) {
            Ok(result) if result.timed_out => GhOutcome::TimedOut,
            Ok(result) => GhOutcome::Exit {
                code: result.exit_code,
                stdout: String::from_utf8_lossy(&result.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&result.stderr).into_owned(),
            },
            Err(e) => GhOutcome::Exit {
                code: -1,
                stdout: String::new(),
                stderr: e.message,
            },
        }
    }
}
