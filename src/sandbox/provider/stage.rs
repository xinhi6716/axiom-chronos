use super::super::opt_out;
use crate::base::{self, Failure, Res};
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io::{self, Read},
    path::{Path, PathBuf},
};

pub(super) struct Stage {
    pub(super) path: PathBuf,
    lease: Option<File>,
    remaining: u64,
}

#[cfg(windows)]
use super::super::platform::create_private_directory as private_directory;

#[cfg(unix)]
fn private_directory(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

fn directory(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if info.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("reparse point in provider staging"));
        }
    }
    if !info.is_dir() {
        return Err(io::Error::other("invalid provider staging directory"));
    }
    Ok(())
}

fn lock(parent: &Path) -> io::Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join("lock"))?;
    file.lock()?;
    Ok(file)
}

fn recover(parent: &Path) -> io::Result<()> {
    for entry in fs::read_dir(parent)? {
        let path = entry?.path();
        if !path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("launch-"))
        {
            continue;
        }
        directory(&path)?;
        let lease = match OpenOptions::new()
            .read(true)
            .write(true)
            .open(path.join("lease"))
        {
            Ok(lease) => Some(lease),
            Err(err) if err.kind() == io::ErrorKind::NotFound => None,
            Err(err) => return Err(err),
        };
        if let Some(lease) = lease {
            match lease.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(err)) => return Err(err),
            }
        }
        fs::remove_dir_all(path)?;
    }
    Ok(())
}

impl Stage {
    pub(super) fn create(home: &Path) -> Res<Self> {
        let limit = opt_out::input_limit(home).map_err(super::launch_error)?;
        let parent = std::path::absolute(home)
            .map_err(super::launch_error)?
            .join("sandbox/provider-staging");
        let create = || {
            fs::create_dir_all(parent.parent().unwrap())?;
            match private_directory(&parent) {
                Ok(()) => {}
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => directory(&parent)?,
                Err(err) => return Err(err),
            }
            let _lock = lock(&parent)?;
            recover(&parent)?;
            let path = parent.join(format!("launch-{}", base::unique()));
            private_directory(&path)?;
            let lease = File::options()
                .read(true)
                .write(true)
                .create_new(true)
                .open(path.join("lease"))
                .and_then(|lease| {
                    lease.lock()?;
                    Ok(lease)
                });
            match lease {
                Ok(lease) => Ok(Self {
                    path,
                    lease: Some(lease),
                    remaining: limit,
                }),
                Err(err) => {
                    let _ = fs::remove_dir_all(path);
                    Err(err)
                }
            }
        };
        create().map_err(super::launch_error)
    }

    pub(super) fn copy(&mut self, source: impl Read, destination: &Path) -> Res<()> {
        fs::create_dir_all(destination.parent().unwrap()).map_err(super::launch_error)?;
        let mut output = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(destination)
            .map_err(super::launch_error)?;
        let mut source = source.take(self.remaining.saturating_add(1));
        let bytes = io::copy(&mut source, &mut output).map_err(super::launch_error)?;
        self.remaining = self.remaining.checked_sub(bytes).ok_or_else(|| {
            Failure::new(
                "sandbox_input_limit_exceeded",
                "provider inputs exceed [sandbox] max_input_bytes",
            )
        })?;
        Ok(())
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let Some(parent) = self.path.parent() else {
            return;
        };
        if let Ok(_lock) = lock(parent) {
            self.lease.take();
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
