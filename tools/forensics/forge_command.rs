use crate::base::{self, Failure, Res};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek},
    process::Stdio,
    time::{Duration, Instant},
};

fn io_error(err: io::Error) -> Failure {
    Failure::new("forge_command", err.to_string())
}

fn spool() -> io::Result<File> {
    let path = std::env::temp_dir().join(format!("axiom-gh-{}", base::unique()));
    let mut opts = OpenOptions::new();
    opts.create_new(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_DELETE_ON_CLOSE;
        opts.custom_flags(FILE_FLAG_DELETE_ON_CLOSE);
    }
    let file = opts.open(&path)?;
    #[cfg(not(windows))]
    std::fs::remove_file(&path)?;
    Ok(file)
}

fn contents(mut file: File) -> io::Result<String> {
    file.rewind()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    })
}

pub(crate) fn output(
    program: &str,
    args: &[&str],
    timeout: Duration,
) -> Res<(i32, String, String)> {
    let deadline = Instant::now() + timeout;
    let stdout = spool().map_err(io_error)?;
    let stderr = spool().map_err(io_error)?;
    let mut cmd = base::proc::cmd(program);
    cmd.args(args)
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_HOST", "github.com")
        .stdin(Stdio::null())
        .stdout(stdout.try_clone().map_err(io_error)?)
        .stderr(stderr.try_clone().map_err(io_error)?);
    let mut child = base::proc::spawn_group(&mut cmd).map_err(io_error)?;
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code().unwrap_or(-1),
            Ok(None) if Instant::now() < deadline => {
                std::thread::sleep(
                    deadline
                        .saturating_duration_since(Instant::now())
                        .min(Duration::from_millis(10)),
                );
            }
            result => {
                base::proc::terminate_tree(&mut child)?;
                let _ = child.wait();
                return Err(match result {
                    Err(err) => io_error(err),
                    _ => Failure::new("forge_command", "forge subprocess deadline elapsed"),
                });
            }
        }
    };
    Ok((
        code,
        contents(stdout).map_err(io_error)?,
        contents(stderr).map_err(io_error)?,
    ))
}
