use super::Provider;
use crate::base::{self, Failure, Res};
#[cfg(windows)]
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct Native {
    pub(super) program: PathBuf,
    pub(super) args: Vec<String>,
    pub(super) read: Vec<PathBuf>,
    pub(super) fixture: bool,
}

fn absolute(program: &str) -> Res<PathBuf> {
    let path = Path::new(program);
    let resolved = if path.components().count() == 1 && !path.is_absolute() {
        base::on_path(program).map(PathBuf::from)
    } else {
        path.is_file().then(|| path.to_owned())
    };
    resolved
        .and_then(|path| path.canonicalize().ok())
        .map(plain_path)
        .ok_or_else(|| Failure::new("not_installed", "provider executable is not installed"))
}

#[cfg(windows)]
fn plain_path(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    text.strip_prefix(r"\\?\UNC\")
        .map(|part| PathBuf::from(format!(r"\\{part}")))
        .or_else(|| text.strip_prefix(r"\\?\").map(PathBuf::from))
        .unwrap_or(path)
}

#[cfg(not(windows))]
fn plain_path(path: PathBuf) -> PathBuf {
    path
}

fn extension(path: &Path, value: &str) -> bool {
    path.extension()
        .is_some_and(|part| part.eq_ignore_ascii_case(value))
}

#[cfg(windows)]
fn npm(provider: Provider, shim: &Path) -> Res<(PathBuf, Vec<String>, Vec<PathBuf>)> {
    let node_modules = shim.parent().unwrap_or(Path::new("")).join("node_modules");
    let packages: &[&str] = match provider {
        Provider::Codex => &["@openai/codex"],
        Provider::Claude => &["@anthropic-ai/claude-code"],
        Provider::Agy => &["@google/antigravity-cli", "agy"],
    };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    for package in packages {
        let root = node_modules.join(package);
        let Ok(metadata) = fs::read(root.join("package.json")) else {
            continue;
        };
        let parsed: serde_json::Value = serde_json::from_slice(&metadata)
            .map_err(|_| Failure::new("provider_command", "invalid provider package metadata"))?;
        let native_name = format!("{}.exe", provider.name());
        let vendor = if matches!(provider, Provider::Codex) {
            let target = if arch == "arm64" { "aarch64" } else { "x86_64" };
            let triple = format!("{target}-pc-windows-msvc");
            vec![
                root.join(format!(
                    "node_modules/@openai/codex-win32-{arch}/vendor/{triple}"
                )),
                node_modules.join(format!("@openai/codex-win32-{arch}/vendor/{triple}")),
                root.join("vendor").join(triple),
            ]
        } else {
            vec![
                root.join(format!(
                    "node_modules/@anthropic-ai/claude-code-win32-{arch}"
                )),
                node_modules.join(format!("@anthropic-ai/claude-code-win32-{arch}")),
                root.join("bin"),
                root.clone(),
            ]
        };
        for dir in vendor {
            for executable in [
                dir.join(&native_name),
                dir.join("bin").join(&native_name),
                dir.join(provider.name()).join(&native_name),
            ] {
                if executable.is_file() {
                    let program =
                        plain_path(executable.canonicalize().map_err(super::launch_error)?);
                    let runtime = if matches!(provider, Provider::Codex) {
                        vec![dir]
                    } else {
                        vec![program.clone()]
                    };
                    return Ok((program, vec![], runtime));
                }
            }
        }
        let entry = parsed["bin"]
            .as_str()
            .or_else(|| parsed["bin"][provider.name()].as_str())
            .ok_or_else(|| {
                Failure::new("provider_command", "provider has no declared entry point")
            })?;
        let entry = root.join(entry);
        let entry = plain_path(entry.canonicalize().map_err(super::launch_error)?);
        let root = plain_path(root.canonicalize().map_err(super::launch_error)?);
        if !entry.starts_with(&root) {
            return Err(Failure::new(
                "provider_command",
                "provider entry point is outside its package",
            ));
        }
        if extension(&entry, "exe") {
            return Ok((entry, vec![], vec![root]));
        }
        if !extension(&entry, "js") && !extension(&entry, "mjs") && !extension(&entry, "cjs") {
            return Err(Failure::new(
                "provider_command",
                "provider entry point is neither native nor Node.js",
            ));
        }
        let node = shim.with_file_name("node.exe");
        let node = if node.is_file() {
            node
        } else {
            absolute("node.exe")?
        };
        return Ok((
            node.clone(),
            vec![entry.to_string_lossy().into_owned()],
            vec![node, root],
        ));
    }
    Err(Failure::new(
        "provider_command",
        "provider npm shim has no supported native or Node.js package",
    ))
}

impl Native {
    pub(super) fn resolve(provider: Provider, argv: &[String]) -> Res<Self> {
        let (first, rest) = argv
            .split_first()
            .ok_or_else(|| Failure::new("not_installed", "empty provider command"))?;
        let program = absolute(first)?;
        #[cfg(windows)]
        let (program, mut args, mut read) = if extension(&program, "exe") {
            (program.clone(), Vec::new(), vec![program])
        } else if extension(&program, "cmd") || extension(&program, "bat") {
            npm(provider, &program)?
        } else {
            return Err(Failure::new(
                "provider_command",
                "Windows providers require a native executable or supported npm package",
            ));
        };
        #[cfg(not(windows))]
        let (program, mut args, mut read) = {
            let _ = provider;
            if extension(&program, "js") || extension(&program, "mjs") || extension(&program, "cjs")
            {
                let node = absolute("node")?;
                let root = program
                    .ancestors()
                    .skip(1)
                    .find(|dir| dir.join("package.json").is_file())
                    .ok_or_else(|| {
                        Failure::new("provider_command", "Node.js provider has no package root")
                    })?;
                (
                    node.clone(),
                    vec![program.to_string_lossy().into_owned()],
                    vec![node, root.to_owned()],
                )
            } else {
                (program.clone(), Vec::new(), vec![program])
            }
        };
        let fixture = program
            .file_stem()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("python"));
        if fixture {
            if let Some(bin) = program.parent() {
                #[cfg(windows)]
                {
                    read = vec![bin.to_owned()];
                }
                #[cfg(not(windows))]
                if let Ok(install) = bin.join("..").canonicalize() {
                    for dir in ["lib", "lib64"] {
                        let path = install.join(dir);
                        if path.is_dir() && !path.starts_with("/usr") {
                            read.push(path);
                        }
                    }
                }
            }
        }
        args.extend_from_slice(rest);
        Ok(Self {
            program,
            args,
            read,
            fixture,
        })
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn npm_native_binary_is_preferred_and_node_is_used_for_a_script() {
        let temp = tempfile::tempdir().unwrap();
        let shim = temp.path().join("codex.cmd");
        fs::write(&shim, "exit /b 99").unwrap();
        let root = temp.path().join("node_modules/@openai/codex");
        fs::create_dir_all(root.join("bin")).unwrap();
        let entry = root.join("bin/codex.js");
        fs::write(&entry, "").unwrap();
        fs::write(
            root.join("package.json"),
            r#"{"bin":{"codex":"bin/codex.js"}}"#,
        )
        .unwrap();
        let node = temp.path().join("node.exe");
        fs::write(&node, "").unwrap();
        let node = plain_path(node.canonicalize().unwrap());
        let argv = [shim.to_string_lossy().into_owned()];
        let native = Native::resolve(Provider::Codex, &argv).unwrap();
        assert_eq!(native.program, node);
        assert_eq!(
            native.args,
            [plain_path(entry.canonicalize().unwrap()).to_string_lossy()]
        );

        let arch = if cfg!(target_arch = "aarch64") {
            "aarch64"
        } else {
            "x86_64"
        };
        let vendor = root.join(format!("vendor/{arch}-pc-windows-msvc/bin"));
        fs::create_dir_all(&vendor).unwrap();
        let executable = vendor.join("codex.exe");
        fs::write(&executable, "").unwrap();
        let executable = plain_path(executable.canonicalize().unwrap());
        let native = Native::resolve(Provider::Codex, &argv).unwrap();
        assert_eq!(native.program, executable);
        assert!(native.args.is_empty());
    }
}
