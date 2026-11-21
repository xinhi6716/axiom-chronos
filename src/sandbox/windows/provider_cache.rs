use super::{
    access,
    staging::{copy_tree, directory, invalid, make_directory, plain},
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io,
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;

pub(super) fn prepare(
    parent: &Path,
    roots: &[PathBuf],
    capability: &[access::Sid],
) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let sources: Vec<_> = roots
        .iter()
        .map(|source| {
            let source = std::path::absolute(source)?;
            let original = plain(&source)?;
            let hash = digest(&source)?;
            Ok((source, original, hash))
        })
        .collect::<io::Result<_>>()?;
    directory(parent)?;
    let cache = parent.join("provider-binaries");
    make_directory(&cache)?;
    let lock = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(parent.join("provider-binaries.lock"))?;
    lock.lock()?;
    let pending = cache.join("pending");
    match directory(&pending) {
        Ok(_) => fs::remove_dir_all(&pending)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    sources
        .into_iter()
        .map(|(source, original, hash)| {
            let name = source
                .file_name()
                .ok_or_else(|| invalid("provider runtime needs a filename"))?;
            let entry = cache.join(&hash);
            let target = entry.join(name);
            match directory(&entry) {
                Ok(_) => {
                    let metadata = plain(&target)?;
                    if metadata.is_dir() != original.is_dir()
                        || (metadata.is_file() && metadata.len() != original.len())
                    {
                        return Err(invalid("invalid provider cache entry"));
                    }
                }
                Err(err) if err.kind() == io::ErrorKind::NotFound => {
                    access::create_provider_cache_directory(&pending, capability)?;
                    let copy = pending.join(name);
                    let publish = (|| {
                        if original.is_dir() {
                            fs::create_dir(&copy)?;
                            copy_tree(&source, &copy, copy_file)?;
                        } else {
                            copy_file(&source, &copy)?;
                        }
                        if digest(&copy)? != hash {
                            return Err(invalid("provider runtime changed while being cached"));
                        }
                        fs::rename(&pending, &entry)
                    })();
                    if publish.is_err() {
                        let _ = fs::remove_dir_all(&pending);
                    }
                    publish?;
                }
                Err(err) => return Err(err),
            }
            Ok((source, target))
        })
        .collect()
}

fn regular_file(path: &Path) -> io::Result<File> {
    let file = File::options()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid(
            "provider runtime must contain regular files and directories",
        ));
    }
    Ok(file)
}

fn copy_file(source: &Path, target: &Path) -> io::Result<()> {
    let mut source = regular_file(source)?;
    let mut target = File::options().create_new(true).write(true).open(target)?;
    io::copy(&mut source, &mut target)?;
    target.sync_all()
}

fn digest(path: &Path) -> io::Result<String> {
    fn add(path: &Path, hash: &mut Sha256) -> io::Result<()> {
        let metadata = plain(path)?;
        let name: Vec<_> = path
            .file_name()
            .ok_or_else(|| invalid("provider runtime needs a filename"))?
            .encode_wide()
            .collect();
        hash.update((name.len() as u64).to_le_bytes());
        for unit in name {
            hash.update(unit.to_le_bytes());
        }
        if metadata.is_dir() {
            hash.update(b"d");
            let mut children: Vec<_> = path.read_dir()?.collect::<io::Result<_>>()?;
            children.sort_unstable_by_key(|entry| entry.file_name());
            hash.update((children.len() as u64).to_le_bytes());
            for child in children {
                add(&child.path(), hash)?;
            }
        } else {
            hash.update(b"f");
            hash.update(metadata.len().to_le_bytes());
            if io::copy(&mut regular_file(path)?, hash)? != metadata.len() {
                return Err(invalid("provider runtime changed while being hashed"));
            }
        }
        Ok(())
    }
    let mut hash = Sha256::new();
    add(path, &mut hash)?;
    Ok(format!("{:x}", hash.finalize()))
}
