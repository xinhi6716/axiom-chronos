use super::staging::Staging;
use std::{
    collections::BTreeMap,
    env,
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
};

pub(super) struct NativeCommand {
    pub(super) program: Vec<u16>,
    pub(super) args: Vec<u16>,
    pub(super) cwd: Vec<u16>,
    pub(super) env: Vec<u16>,
}

impl NativeCommand {
    pub(super) fn prepare(command: &Command, staging: Option<&Staging>) -> io::Result<Self> {
        let path = executable(command.get_program())?;
        let cwd = match command.get_current_dir() {
            Some(path) => std::path::absolute(path)?,
            None => env::current_dir()?,
        };
        let remap = |value: &OsStr| {
            let Some(stage) = staging else { return value.to_owned() };
            if let Some(path) = stage.map(value) {
                return path.into_os_string();
            }
            if let Some((key, arg)) = value.to_str().and_then(|arg| arg.split_once('='))
                .filter(|(key, _)| key.starts_with("--") && key.len() < 64)
            {
                if let Some(path) = stage.map(OsStr::new(arg)) {
                    let mut combined = OsString::from(format!("{key}="));
                    combined.push(path);
                    return combined;
                }
            }
            value.to_owned()
        };
        let program_path = remap(path.as_os_str());
        let program = terminated(&program_path)?;
        let cwd = terminated(&remap(cwd.as_os_str()))?;
        let mut args = Vec::new();
        for argument in std::iter::once(path.as_os_str()).chain(command.get_args()) {
            if !args.is_empty() {
                args.push(b' ' as u16);
            }
            quote(&mut args, &remap(argument))?;
        }
        args.push(0);
        let mut vars = BTreeMap::new();
        for key in ["SystemRoot", "SystemDrive", "LOCALAPPDATA", "TEMP", "TMP"] {
            if let Some(value) = env::var_os(key) {
                vars.insert(key.to_ascii_uppercase(), (OsString::from(key), value));
            }
        }
        for (key, value) in command.get_envs() {
            let lookup = key.to_string_lossy().to_uppercase();
            if key.is_empty() || lookup.contains('=') {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "invalid environment key",
                ));
            }
            match value {
                Some(value) => {
                    vars.insert(lookup, (key.to_owned(), remap(value)));
                }
                None => {
                    vars.remove(&lookup);
                }
            }
        }
        let mut env = Vec::new();
        for (_, (key, value)) in vars {
            env.extend(plain(&key)?);
            env.push(b'=' as u16);
            env.extend(terminated(&value)?);
        }
        if env.is_empty() {
            env.push(0);
        }
        env.push(0);
        Ok(Self {
            program,
            args,
            cwd,
            env,
        })
    }
}

fn executable(program: &OsStr) -> io::Result<PathBuf> {
    let path = Path::new(program);
    let located;
    let path = if path.components().count() == 1 {
        located = crate::base::on_path(&program.to_string_lossy()).ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "sandbox executable is not on PATH")
        })?;
        Path::new(&located)
    } else {
        path
    };
    if !path
        .extension()
        .is_some_and(|part| part.eq_ignore_ascii_case("exe"))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Windows sandbox requires an .exe",
        ));
    }
    fs::metadata(path)?;
    std::path::absolute(path)
}

fn plain(value: &OsStr) -> io::Result<Vec<u16>> {
    let wide: Vec<_> = value.encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "embedded NUL"));
    }
    Ok(wide)
}

fn terminated(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut wide = plain(value)?;
    wide.push(0);
    Ok(wide)
}

fn quote(output: &mut Vec<u16>, arg: &OsStr) -> io::Result<()> {
    const QUOTE: u16 = b'"' as u16;
    const SLASH: u16 = b'\\' as u16;
    let units = plain(arg)?;
    if !units.is_empty() && !units.iter().any(|&ch| matches!(ch, 9 | 32 | QUOTE)) {
        output.extend(units);
        return Ok(());
    }
    let mut slashes = 0;
    output.push(QUOTE);
    for ch in units {
        if ch == SLASH {
            slashes += 1;
            continue;
        }
        let count = if ch == QUOTE {
            slashes * 2 + 1
        } else {
            slashes
        };
        output.extend(std::iter::repeat_n(SLASH, count));
        output.push(ch);
        slashes = 0;
    }
    output.extend(std::iter::repeat_n(SLASH, slashes * 2));
    output.push(QUOTE);
    Ok(())
}
