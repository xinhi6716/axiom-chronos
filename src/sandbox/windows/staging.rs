use super::{access, wait_for_job, Policy};
use crate::base::Failure;
use std::{
    ffi::OsStr,
    fs::{self, File, TryLockError},
    io::{self, Read},
    os::windows::{
        ffi::OsStrExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    Foundation::ERROR_FILE_NOT_FOUND,
    Globalization::{CompareStringOrdinal, CSTR_EQUAL},
    Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    System::JobObjects::{OpenJobObjectW, TerminateJobObject},
};

const JOB_OBJECT_QUERY: u32 = 0x0004;
const JOB_OBJECT_TERMINATE: u32 = 0x0008;

pub(super) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

pub(super) fn plain(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid(format!(
            "sandbox rejects a reparse point: {}",
            path.display()
        )));
    }
    Ok(metadata)
}

pub(super) fn directory(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = plain(path)?;
    if !metadata.is_dir() {
        return Err(invalid(format!(
            "expected a sandbox directory: {}",
            path.display()
        )));
    }
    Ok(metadata)
}

struct InputBudget {
    limit: u64,
    remaining: u64,
}

impl InputBudget {
    fn new(home: &Path) -> io::Result<Self> {
        let limit = super::super::opt_out::input_limit(home)
            .map_err(|err| invalid(format!("config.toml: {err}")))?;
        Ok(Self {
            limit,
            remaining: limit,
        })
    }

    fn exceeded(&self) -> io::Error {
        io::Error::other(Failure::new(
            "sandbox_input_limit_exceeded",
            format!(
                "Windows sandbox inputs exceed [sandbox] max_input_bytes ({})",
                self.limit
            ),
        ))
    }

    fn count(&mut self, bytes: u64) -> io::Result<()> {
        self.remaining = self
            .remaining
            .checked_sub(bytes)
            .ok_or_else(|| self.exceeded())?;
        Ok(())
    }

    fn copy(&mut self, source: &Path, destination: &Path) -> io::Result<()> {
        let mut input = File::open(source)?;
        if input.metadata()?.len() > self.remaining {
            return Err(self.exceeded());
        }
        let mut output = File::options()
            .write(true)
            .create_new(true)
            .open(destination)?;
        let copied = io::copy(&mut (&mut input).take(self.remaining), &mut output)?;
        if input.read(&mut [0])? != 0 {
            return Err(self.exceeded());
        }
        self.count(copied)
    }
}

pub(super) fn validate_fallback_inputs(home: &Path, policy: &Policy, runtime: Option<&Path>) -> io::Result<()> {
    let mut budget = InputBudget::new(home)?;
    let mut paths = roots(&policy.read)?;
    paths.extend(runtime.map(Path::to_path_buf));
    while let Some(path) = paths.pop() {
        let metadata = plain(&path)?;
        if metadata.is_dir() {
            for entry in path.read_dir()? {
                paths.push(entry?.path());
            }
        } else if metadata.is_file() {
            budget.count(metadata.len())?;
        } else {
            return Err(invalid(
                "sandbox can only copy regular files and directories",
            ));
        }
    }
    Ok(())
}

pub(super) fn copy_tree(
    source: &Path,
    destination: &Path,
    mut copy_file: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let mut directories = vec![(source.to_owned(), destination.to_owned())];
    while let Some((source, destination)) = directories.pop() {
        for entry in source.read_dir()? {
            let entry = entry?;
            let path = entry.path();
            let target = destination.join(entry.file_name());
            let metadata = plain(&path)?;
            if metadata.is_dir() {
                make_directory(&target)?;
                directories.push((path, target));
            } else if metadata.is_file() {
                copy_file(&path, &target)?;
            } else {
                return Err(invalid(
                    "sandbox can only copy regular files and directories",
                ));
            }
        }
    }
    Ok(())
}

pub(super) fn make_directory(path: &Path) -> io::Result<()> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => directory(path).map(|_| ()),
        Err(err) => Err(err),
    }
}

fn publish_file(source: &Path, target: &Path) -> io::Result<()> {
    if let Some(parent) = target.parent() {
        directory(parent)?;
    }
    match plain(target) {
        Ok(metadata) if !metadata.is_file() => return Err(invalid("output target is not a file")),
        Ok(_) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let temporary = target.with_file_name(access::package_name()?);
    let mut input = File::open(source)?;
    let mut output = File::options()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let copied = io::copy(&mut input, &mut output).and_then(|_| output.sync_all());
    drop(output);
    let published = copied.and_then(|_| fs::rename(&temporary, target));
    if published.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    published
}

fn remove_stage(path: &Path, name: &[u16]) -> io::Result<()> {
    access::delete_profile(name)?;
    fs::remove_dir_all(path)
}

fn recover(stages: &Path) -> io::Result<()> {
    for entry in stages.read_dir()? {
        let entry = entry?;
        let filename = entry.file_name();
        let Some(name) = filename
            .to_str()
            .and_then(|name| access::profile_name(name).ok())
        else {
            continue;
        };
        let path = entry.path();
        directory(&path)?;
        let lock = path.join("lease");
        match plain(&lock) {
            Ok(metadata) if metadata.is_file() => {
                let lease = File::options().read(true).write(true).open(lock)?;
                match lease.try_lock() {
                    Ok(()) => {}
                    Err(TryLockError::WouldBlock) => continue,
                    Err(TryLockError::Error(err)) => return Err(err),
                }
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err(invalid("invalid sandbox staging lease")),
            Err(err) => return Err(err),
        }
        let job =
            unsafe { OpenJobObjectW(JOB_OBJECT_QUERY | JOB_OBJECT_TERMINATE, 0, name.as_ptr()) };
        if job.is_null() {
            let err = io::Error::last_os_error();
            if err.raw_os_error() != Some(ERROR_FILE_NOT_FOUND as i32) {
                return Err(err);
            }
        } else {
            let job = unsafe { OwnedHandle::from_raw_handle(job) };
            super::check(unsafe { TerminateJobObject(job.as_raw_handle(), 1) })?;
            wait_for_job(&job)?;
        }
        remove_stage(&path, &name)?;
    }
    Ok(())
}

fn root_lock(parent: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join("windows-staging.lock"))?;
    file.lock()?;
    Ok(file)
}

fn roots(paths: &[PathBuf]) -> io::Result<Vec<PathBuf>> {
    paths.iter().map(std::path::absolute).collect()
}

fn location(path: &Path) -> io::Result<PathBuf> {
    match path.canonicalize() {
        Ok(path) => Ok(path),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let parent = path
                .parent()
                .ok_or_else(|| invalid("sandbox path has no parent"))?;
            let name = path
                .file_name()
                .ok_or_else(|| invalid("sandbox path has no filename"))?;
            Ok(location(parent)?.join(name))
        }
        Err(err) => Err(err),
    }
}

fn overlap(a: &Path, b: &Path) -> bool {
    fn under(path: &Path, root: &Path) -> bool {
        let mut components = path.components();
        root.components().all(|expected| {
            components.next().is_some_and(|actual| {
                let lhs: Vec<_> = actual.as_os_str().encode_wide().collect();
                let rhs: Vec<_> = expected.as_os_str().encode_wide().collect();
                unsafe {
                    CompareStringOrdinal(
                        lhs.as_ptr(),
                        lhs.len() as i32,
                        rhs.as_ptr(),
                        rhs.len() as i32,
                        1,
                    ) == CSTR_EQUAL
                }
            })
        })
    }
    under(a, b) || under(b, a)
}

fn validate_roots(
    read: &[PathBuf],
    provider_roots: &[PathBuf],
    write: &[PathBuf],
    managed: &[&Path],
) -> io::Result<()> {
    let inputs: Vec<_> = read
        .iter()
        .chain(provider_roots)
        .map(fs::canonicalize)
        .collect::<io::Result<_>>()?;
    let mut outputs = Vec::new();
    for output in write {
        let parent = output
            .parent()
            .ok_or_else(|| invalid("expected a write root below a directory"))?;
        directory(parent)?;
        let output = location(output)?;
        if inputs
            .iter()
            .chain(&outputs)
            .any(|other| overlap(&output, other))
        {
            return Err(invalid("sandbox input and output scopes overlap"));
        }
        outputs.push(output);
    }
    for area in managed {
        let area = location(area)?;
        if inputs.iter().chain(&outputs).any(|root| overlap(root, &area)) {
            return Err(invalid("sandbox input or output overlaps a managed sandbox area"));
        }
    }
    Ok(())
}

pub(super) struct Staging {
    path: PathBuf,
    lease: Option<File>,
    name: Vec<u16>,
    profile: Option<access::Sid>,
    reads: Vec<(PathBuf, PathBuf)>,
    writes: Vec<(PathBuf, PathBuf)>,
    runtime: Option<(PathBuf, PathBuf)>,
    provider_runtime: Vec<(PathBuf, PathBuf)>,
}

impl Staging {
    pub(super) fn new(
        home: &Path,
        policy: &Policy,
        runtime: Option<&Path>,
        provider_roots: &[PathBuf],
        cache_capability: &[access::Sid],
    ) -> io::Result<Self> {
        let mut budget = InputBudget::new(home)?;
        let read = roots(&policy.read)?;
        let write = roots(&policy.write)?;
        let parent = std::path::absolute(home)?.join("sandbox");
        let stages = parent.join("windows-staging");
        validate_roots(
            &read,
            provider_roots,
            &write,
            &[&stages, &parent.join("provider-binaries")],
        )?;
        fs::create_dir_all(&parent)?;
        let name = access::package_name()?;
        let identity = access::profile_name(&name)?;
        let path = stages.join(&name);
        let mut staging = {
            let _lock = root_lock(&parent)?;
            make_directory(&stages)?;
            recover(&stages)?;
            fs::create_dir(&path)?;
            let lease = File::options()
                .read(true)
                .write(true)
                .create_new(true)
                .open(path.join("lease"))
                .and_then(|file| {
                    file.lock()?;
                    Ok(file)
                });
            match lease {
                Ok(lease) => Self {
                    path,
                    name: identity,
                    lease: Some(lease),
                    profile: None,
                    reads: Vec::new(),
                    writes: Vec::new(),
                    runtime: None,
                    provider_runtime: Vec::new(),
                },
                Err(err) => {
                    let _ = fs::remove_dir_all(path);
                    return Err(err);
                }
            }
        };
        let profile = access::create_profile(&staging.name)?;
        access::protect_profile(&profile, &staging.name)?;
        if let Some(runtime) = runtime {
            let destination = staging.path.join("runtime");
            access::create_directory(&destination, &profile, true)?;
            copy_tree(runtime, &destination, |source, target| budget.copy(source, target))?;
            // GetTempPathW builds the AppContainer temp path under the
            // provider's relocated LOCALAPPDATA, which starts empty.
            let temp = destination.join("local/Packages").join(name.to_ascii_lowercase()).join("AC/Temp");
            fs::create_dir_all(temp)?;
            staging.runtime = Some((runtime.to_owned(), destination));
        }
        for (index, input) in read.into_iter().enumerate() {
            let destination = staging.path.join(format!("input-{index}"));
            access::create_directory(&destination, &profile, false)?;
            let metadata = plain(&input)?;
            if metadata.is_dir() {
                copy_tree(&input, &destination, |source, target| {
                    budget.copy(source, target)
                })?;
                staging.reads.push((input, destination));
            } else if metadata.is_file() {
                let destination = destination.join(
                    input
                        .file_name()
                        .ok_or_else(|| invalid("input filename missing"))?,
                );
                budget.copy(&input, &destination)?;
                staging.reads.push((input, destination));
            } else {
                return Err(invalid(
                    "sandbox can only copy regular files and directories",
                ));
            }
        }
        for (index, output) in write.into_iter().enumerate() {
            let destination = staging.path.join(format!("output-{index}"));
            access::create_directory(&destination, &profile, true)?;
            staging.writes.push((output, destination));
        }
        staging.provider_runtime = super::provider_cache::prepare(&parent, provider_roots, cache_capability)?;
        staging.profile = Some(profile);
        Ok(staging)
    }

    pub(super) fn profile(&self) -> access::SidRef {
        self.profile
            .as_ref()
            .expect("prepared staging profile")
            .raw()
    }

    pub(super) fn name(&self) -> &[u16] {
        &self.name
    }

    pub(super) fn map(&self, path: &OsStr) -> Option<PathBuf> {
        let path = Path::new(path);
        if !path.is_absolute() {
            return None;
        }
        let path = std::path::absolute(path).ok()?;
        self.reads
            .iter()
            .chain(&self.writes)
            .chain(self.runtime.iter())
            .chain(&self.provider_runtime)
            .filter_map(|(original, staged)| {
                let relative = path.strip_prefix(original).ok()?;
                Some((
                    original.as_os_str().len(),
                    if relative.as_os_str().is_empty() {
                        staged.to_owned()
                    } else {
                        staged.join(relative)
                    },
                ))
            })
            .max_by_key(|(length, _)| *length)
            .map(|(_, path)| path)
    }

    pub(super) fn finish(&mut self, publish: bool) -> io::Result<()> {
        let result = if publish {
            self.writes.iter().try_for_each(|(target, staged)| {
                directory(staged)?;
                make_directory(target)?;
                copy_tree(staged, target, publish_file)
            })
        } else {
            Ok(())
        };
        result.and(self.cleanup())
    }

    fn cleanup(&mut self) -> io::Result<()> {
        if self.lease.is_some() {
            let stages = self.path.parent().expect("staging directory has a parent");
            let _lock = root_lock(stages.parent().expect("staging root has a parent"))?;
            self.lease.take();
            remove_stage(&self.path, &self.name)?;
        }
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if let Err(err) = self.cleanup() {
            eprintln!(
                "sandbox: could not clean staging {} ({err})",
                self.path.display()
            );
        }
    }
}
