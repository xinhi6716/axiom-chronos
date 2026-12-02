use super::{spawn_in, spawn_required_in, Confinement, Guard, LaunchCommand, Policy, SandboxChild};
use crate::base::{proc, Failure, Res};
use std::{
    env,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
};

mod native;
mod stage;
#[cfg(windows)]
mod codex_tls;
#[cfg(test)]
mod tests;
use native::Native;
use stage::Stage;

#[derive(Clone, Copy)]
pub(crate) enum Provider {
    Codex,
    Claude,
    Agy,
}

impl Provider {
    fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Agy => "agy",
        }
    }

    fn env(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &["OPENAI_API_KEY", "CODEX_API_KEY"],
            Self::Claude => &[
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_AUTH_TOKEN",
                "CLAUDE_CODE_OAUTH_TOKEN",
            ],
            Self::Agy => &[
                "GOOGLE_API_KEY",
                "GEMINI_API_KEY",
                "GOOGLE_CLOUD_PROJECT",
                "GOOGLE_CLOUD_LOCATION",
            ],
        }
    }
}

pub(crate) struct Child {
    pub(crate) process: SandboxChild,
    pub(crate) cwd: PathBuf,
    pub(crate) guard: Guard,
    pub(crate) fixture_log: Option<proc::FixtureLog>,
    _stage: Stage,
}

impl proc::ManagedChild for Child {
    fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.process.try_wait()
    }
    fn stop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

impl Child {
    pub(crate) fn app(mut self) -> proc::ManagedLaunch {
        proc::ManagedLaunch {
            stdin: Box::new(self.process.stdin.take().unwrap()),
            stdout: Box::new(self.process.stdout.take().unwrap()),
            stderr: Box::new(self.process.stderr.take().unwrap()),
            cwd: self.cwd.clone(),
            native_read_scope: cfg!(windows) && self.guard.opted_out_reason().is_none(),
            fixture_log: self.fixture_log.take(),
            child: Box::new(self),
        }
    }
}

pub(super) fn launch_error(err: io::Error) -> Failure {
    Failure::new("provider_launch", err.to_string())
}

fn credential_error(err: io::Error) -> Failure {
    Failure::new(
        "provider_credentials",
        format!("could not stage provider credentials ({:?})", err.kind()),
    )
}

pub(super) fn isolated_test() -> bool {
    cfg!(test) || env::var_os("AXIOM_TEST_FORBID_DEFAULT_HOME").is_some_and(|x| x == "1")
}

fn copy_optional(stage: &mut Stage, source: &Path, target: &Path) -> Res<()> {
    let metadata = match fs::symlink_metadata(source) {
        Ok(metadata) if metadata.is_file() => metadata,
        Ok(_) => {
            return Err(Failure::new(
                "provider_credentials",
                "provider credential is not a regular file",
            ))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(credential_error(err)),
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(Failure::new(
                "provider_credentials",
                "provider credential is a reparse point",
            ));
        }
    }
    let _ = metadata;
    let mut options = File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let file = options.open(source).map_err(credential_error)?;
    if !file.metadata().map_err(credential_error)?.is_file() {
        return Err(Failure::new(
            "provider_credentials",
            "provider credential changed during staging",
        ));
    }
    stage.copy(file, target).map_err(|err| {
        if err.kind == "sandbox_input_limit_exceeded" {
            err
        } else {
            Failure::new(
                "provider_credentials",
                "could not stage provider credentials",
            )
        }
    })
}

fn credentials(
    provider: Provider,
    stage: &mut Stage,
    scope_home: &Path,
    runtime: &Path,
    fixture: bool,
) -> Res<()> {
    let isolated = isolated_test() || fixture;
    let user = if isolated {
        Some(scope_home.to_owned())
    } else {
        env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    };
    let Some(user) = user else { return Ok(()) };
    let config = |key: &str, default: &str| {
        (!isolated)
            .then(|| env::var_os(key).filter(|s| !s.is_empty()))
            .flatten()
            .map(PathBuf::from)
            .unwrap_or_else(|| user.join(default))
    };
    let sets: Vec<(PathBuf, PathBuf, &[&str])> = match provider {
        Provider::Codex => vec![(
            config("CODEX_HOME", ".codex"),
            runtime.join("home/.codex"),
            &["auth.json", "config.toml"],
        )],
        Provider::Claude => vec![
            (
                config("CLAUDE_CONFIG_DIR", ".claude"),
                runtime.join("home/.claude"),
                &[".credentials.json", "settings.json"],
            ),
            (user.clone(), runtime.join("home"), &[".claude.json"]),
        ],
        Provider::Agy => vec![
            (
                user.join(".gemini"),
                runtime.join("home/.gemini"),
                &["oauth_creds.json", "settings.json", "google_accounts.json"],
            ),
            (
                user.join(".config/google/antigravity"),
                runtime.join("home/.config/google/antigravity"),
                &["auth.json", "config.json", "settings.json"],
            ),
        ],
    };
    for (source, target, files) in sets {
        fs::create_dir_all(&target).map_err(credential_error)?;
        for file in files {
            copy_optional(stage, &source.join(file), &target.join(file))?;
        }
    }
    Ok(())
}

fn env_for(command: &mut Command, provider: Provider, runtime: &Path, native: &Native) {
    command.env_clear();
    for key in provider.env() {
        if let Some(value) = env::var_os(key).filter(|_| !isolated_test() && !native.fixture) {
            command.env(key, value);
        }
    }
    for key in ["HOME", "USERPROFILE"] {
        command.env(key, runtime.join("home"));
    }
    for key in ["TEMP", "TMP", "TMPDIR"] {
        command.env(key, runtime.join("tmp"));
    }
    command.env("LOCALAPPDATA", runtime.join("local"));
    command.env("APPDATA", runtime.join("roaming"));
    command.env("XDG_CONFIG_HOME", runtime.join("home/.config"));
    command.env("XDG_CACHE_HOME", runtime.join("cache"));
    command.env("XDG_DATA_HOME", runtime.join("data"));
    match provider {
        Provider::Codex => {
            command.env("CODEX_HOME", runtime.join("home/.codex"));
        }
        Provider::Claude => {
            command.env("CLAUDE_CONFIG_DIR", runtime.join("home/.claude"));
        }
        Provider::Agy => {}
    }
    command.env("PATH", native.program.parent().unwrap());
    command.env("NO_COLOR", "1");
    if native.fixture {
        for key in [
            "FAKE_CODEX_MODELS",
            "FAKE_CODEX_CODEGRAPH",
            "FAKE_CODEX_ACCOUNT_UPDATE",
        ] {
            if let Some(value) = env::var_os(key) {
                command.env(key, value);
            }
        }
        command.env("PYTHONNOUSERSITE", "1");
        command.env("AXIOM_FAKE_CONFINED", "1");
    }
}

fn stage_blob(stage: &mut Stage, repo: &Path, id: &str, dest: &Path) -> Res<()> {
    let mut git = proc::cmd("git")
        .current_dir(repo)
        .args(["cat-file", "blob", id])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(launch_error)?;
    let result = stage.copy(git.stdout.take().unwrap(), dest);
    if result.is_err() {
        let _ = git.kill();
    }
    let status = git.wait().map_err(launch_error)?;
    result?;
    if !status.success() {
        return Err(Failure::new(
            "provider_inputs",
            "cannot stage a verified tree blob",
        ));
    }
    Ok(())
}

pub(crate) type Inspect = dyn Fn(&Command, &Policy) -> Res<()>;

pub(crate) fn launch(
    provider: Provider,
    argv: &[String],
    args: &[String],
    scope: &proc::ReadScope,
    confinement: Confinement,
    inspect: Option<&Inspect>,
) -> Res<Child> {
    let mut native = Native::resolve(provider, argv)?;
    let mut stage = Stage::create(&scope.home)?;
    let view = stage.path.join("packet");
    let name = scope
        .cwd
        .file_name()
        .unwrap_or_else(|| std::ffi::OsStr::new("workspace"));
    let cwd = view.join(name);
    let runtime = stage.path.join("runtime");
    for path in [
        &cwd,
        &runtime.join("home"),
        &runtime.join("tmp"),
        &runtime.join("local"),
        &runtime.join("roaming"),
        &runtime.join("cache"),
        &runtime.join("data"),
    ] {
        fs::create_dir_all(path).map_err(launch_error)?;
    }
    credentials(provider, &mut stage, &scope.home, &runtime, native.fixture)?;
    for (path, id) in &scope.tree {
        stage_blob(&mut stage, &scope.cwd, id, &cwd.join(path))?;
    }
    let mut read = std::mem::take(&mut native.read);
    #[cfg(windows)]
    let provider_runtime = std::mem::take(&mut read);
    read.push(view);
    let mut args = args.to_vec();
    let files = stage.path.join("inputs");
    fs::create_dir(&files).map_err(launch_error)?;
    let source_cwd = std::path::absolute(&scope.cwd).map_err(launch_error)?;
    for (index, file) in scope.files.iter().enumerate() {
        let absolute = std::path::absolute(file).map_err(launch_error)?;
        let relative = absolute.strip_prefix(&source_cwd).ok().filter(|path| {
            path.components()
                .all(|part| matches!(part, std::path::Component::Normal(_)))
        });
        let staged = if let Some(relative) = relative {
            let real_root = source_cwd.canonicalize().map_err(launch_error)?;
            if !absolute
                .canonicalize()
                .map_err(launch_error)?
                .starts_with(real_root)
            {
                return Err(Failure::new(
                    "provider_inputs",
                    "declared input resolves outside its packet root",
                ));
            }
            let path = cwd.join(relative);
            copy_input(&mut stage, &absolute, &path)?;
            path
        } else {
            prepare_file(&mut stage, &absolute, &files, index)?
        };
        let source = file.to_string_lossy();
        for arg in &mut args {
            if arg == source.as_ref() {
                *arg = staged.to_string_lossy().into_owned();
            }
        }
    }
    if native.fixture {
        for (index, arg) in native.args.iter_mut().enumerate() {
            let (prefix, source) = arg
                .split_once('=')
                .filter(|(key, _)| *key == "--fake-script" || key.starts_with("--fake-input-"))
                .map_or(("", arg.as_str()), |(key, path)| (key, path));
            let source = Path::new(source);
            if source.is_absolute()
                && (source.extension().is_some_and(|ext| ext == "py") || !prefix.is_empty())
            {
                let staged = prepare_file(&mut stage, source, &files, scope.files.len() + index)?;
                *arg = if prefix.is_empty() {
                    staged.to_string_lossy().into_owned()
                } else {
                    format!("{prefix}={}", staged.display())
                };
            }
        }
    }
    read.push(files);
    #[cfg(target_os = "linux")]
    for path in [
        "/etc/hosts",
        "/etc/resolv.conf",
        "/etc/nsswitch.conf",
        "/etc/ssl/certs",
        "/dev/urandom",
    ] {
        let path = PathBuf::from(path);
        if path.exists() {
            read.push(path);
        }
    }
    let mut command = proc::cmd(&native.program);
    command.args(&native.args).args(&args).current_dir(&cwd);
    env_for(&mut command, provider, &runtime, &native);
    #[cfg(windows)]
    if matches!(provider, Provider::Codex) && !native.fixture && !isolated_test() {
        codex_tls::configure(&mut stage, &mut command, &runtime)?;
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    super::linux::bind_parent(&mut command);
    let policy = Policy {
        read,
        write: Vec::new(),
        network: true,
    };
    let probe = inspect.map_or(Ok(()), |inspect| inspect(&command, &policy));
    let command = LaunchCommand {
        command,
        private_runtime: Some(runtime),
        #[cfg(windows)]
        provider_runtime,
    };
    let (process, guard) = match probe {
        Ok(()) => match confinement {
            Confinement::Required => spawn_required_in(command, &policy, &scope.home),
            Confinement::OwnerOptOut => spawn_in(command, &policy, &scope.home),
        },
        Err(err) if native.fixture && err.kind == "sandbox_unavailable" => {
            super::spawn_with_probe(command, &policy, Err(err.message), &scope.home, confinement)
        }
        Err(err) => Err(err),
    }?;
    let cwd = guard.staged_path(&cwd);
    if native.fixture && isolated_test() {
        if let Some(path) = argv
            .iter()
            .find_map(|arg| arg.strip_prefix("--fake-pid="))
            .map(Path::new)
            .filter(|path| path.is_absolute())
        {
            crate::base::atomic_write(path, process.id().to_string().as_bytes())
                .map_err(launch_error)?;
        }
    }
    let fixture_log = (native.fixture && isolated_test())
        .then(|| {
            argv.iter()
                .find_map(|arg| arg.strip_prefix("--fake-log="))
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
                .map(|path| proc::FixtureLog {
                    path,
                    pid: process.id(),
                })
        })
        .flatten();
    Ok(Child {
        process,
        cwd,
        guard,
        fixture_log,
        _stage: stage,
    })
}

fn prepare_file(stage: &mut Stage, path: &Path, root: &Path, index: usize) -> Res<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| Failure::new("provider_inputs", "declared input needs a filename"))?;
    let target = root.join(index.to_string()).join(name);
    copy_input(stage, path, &target)?;
    Ok(target)
}

fn copy_input(stage: &mut Stage, path: &Path, target: &Path) -> Res<()> {
    if !fs::symlink_metadata(path).map_err(launch_error)?.is_file() {
        return Err(Failure::new(
            "provider_inputs",
            "declared provider input must be a regular file",
        ));
    }
    stage.copy(File::open(path).map_err(launch_error)?, target)
}
