use super::{check, Policy};
use serde::{Deserialize, Serialize};
use std::{
    ffi::{c_void, OsString},
    fs::{self, File, TryLockError},
    io::{self, Read},
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, ERROR_SUCCESS, WAIT_ABANDONED, WAIT_OBJECT_0},
    Security::{
        Authorization::{
            ConvertStringSidToSidW, GetSecurityInfo, SetEntriesInAclW, SetSecurityInfo,
            EXPLICIT_ACCESS_W, GRANT_ACCESS, REVOKE_ACCESS, SE_FILE_OBJECT, TRUSTEE_IS_SID,
            TRUSTEE_IS_UNKNOWN,
        },
        DeriveCapabilitySidsFromName, FreeSid, ACL, CONTAINER_INHERIT_ACE,
        DACL_SECURITY_INFORMATION, OBJECT_INHERIT_ACE, SID_AND_ATTRIBUTES,
    },
    Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, DELETE,
        FILE_ATTRIBUTE_REPARSE_POINT, FILE_DELETE_CHILD, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        READ_CONTROL, WRITE_DAC,
    },
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject, INFINITE},
};

#[link(name = "userenv")]
extern "system" {
    fn DeriveAppContainerSidFromAppContainerName(name: *const u16, sid: *mut SidRef) -> i32;
    fn CreateAppContainerProfile(
        name: *const u16,
        display: *const u16,
        description: *const u16,
        capabilities: *const SID_AND_ATTRIBUTES,
        count: u32,
        sid: *mut SidRef,
    ) -> i32;
    fn DeleteAppContainerProfile(name: *const u16) -> i32;
}

#[link(name = "advapi32")]
extern "system" {
    fn SystemFunction036(bytes: *mut u8, len: u32) -> u8;
}

pub(super) type SidRef = *mut c_void;

struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

pub(super) struct Sid {
    ptr: SidRef,
    derived: bool,
}

unsafe impl Send for Sid {}

impl Drop for Sid {
    fn drop(&mut self) {
        unsafe {
            if self.derived {
                FreeSid(self.ptr);
            } else {
                LocalFree(self.ptr);
            }
        }
    }
}

impl Sid {
    pub(super) fn capability(name: &str) -> io::Result<Vec<Self>> {
        let name: Vec<_> = name.encode_utf16().chain([0]).collect();
        let (mut groups, mut capabilities) = (null_mut(), null_mut());
        let (mut group_count, mut capability_count) = (0, 0);
        check(unsafe {
            DeriveCapabilitySidsFromName(
                name.as_ptr(),
                &mut groups,
                &mut group_count,
                &mut capabilities,
                &mut capability_count,
            )
        })?;
        let take_array = |ptr: *mut SidRef, len: u32| {
            let _allocation = Local(ptr.cast());
            if len == 0 {
                return Vec::new();
            }
            unsafe { std::slice::from_raw_parts(ptr, len as usize) }
                .iter()
                .map(|&ptr| Self {
                    ptr,
                    derived: false,
                })
                .collect::<Vec<_>>()
        };
        drop(take_array(groups, group_count));
        let result = take_array(capabilities, capability_count);
        if result.is_empty() {
            return Err(io::Error::other("AppContainer capability has no SID"));
        }
        Ok(result)
    }

    pub(super) fn from_string(value: &str) -> io::Result<Self> {
        let text: Vec<_> = value.encode_utf16().chain([0]).collect();
        let mut ptr = null_mut();
        check(unsafe { ConvertStringSidToSidW(text.as_ptr(), &mut ptr) })?;
        Ok(Self {
            ptr,
            derived: false,
        })
    }

    pub(super) fn raw(&self) -> SidRef {
        self.ptr
    }
}

fn entropy() -> io::Result<[u32; 4]> {
    let mut entropy = [0u32; 4];
    if unsafe { SystemFunction036(entropy.as_mut_ptr().cast(), 16) } == 0 {
        return Err(io::Error::other("could not generate an AppContainer name"));
    }
    Ok(entropy)
}

pub(super) fn restricting_sid() -> io::Result<Sid> {
    Sid::from_string(&restricting_name()?)
}

fn restricting_name() -> io::Result<String> {
    let [a, b, c, d] = entropy()?;
    Ok(format!("S-1-0-{a}-{b}-{c}-{d}"))
}

fn package_name() -> io::Result<String> {
    let [a, b, c, d] = entropy()?;
    Ok(format!("Axiom.Readonly.{a:08x}{b:08x}{c:08x}{d:08x}"))
}

fn profile_name(raw: &str) -> io::Result<Vec<u16>> {
    if !raw
        .strip_prefix("Axiom.Readonly.")
        .is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(io::Error::other("invalid sandbox profile identifier"));
    }
    Ok(raw.encode_utf16().chain([0]).collect())
}

fn create_profile(name: &[u16]) -> io::Result<Sid> {
    let mut ptr = null_mut();
    let label: Vec<_> = "Axiom read-only sandbox"
        .encode_utf16()
        .chain([0])
        .collect();
    let result = unsafe {
        CreateAppContainerProfile(
            name.as_ptr(),
            label.as_ptr(),
            label.as_ptr(),
            std::ptr::null(),
            0,
            &mut ptr,
        )
    };
    if result < 0 {
        return Err(io::Error::other(format!(
            "CreateAppContainerProfile: {result:#x}"
        )));
    }
    Ok(Sid { ptr, derived: true })
}

fn delete_profile(name: &[u16]) -> io::Result<()> {
    let result = unsafe { DeleteAppContainerProfile(name.as_ptr()) };
    match result as u32 {
        0x80070002 | 0x80070490 => Ok(()),
        _ if result >= 0 => Ok(()),
        _ => Err(io::Error::other(format!(
            "DeleteAppContainerProfile: {result:#x}"
        ))),
    }
}

struct AclLock(OwnedHandle);

impl AclLock {
    fn acquire() -> io::Result<Self> {
        let name: Vec<_> = "Local\\AxiomChronosSandboxAcl"
            .encode_utf16()
            .chain([0])
            .collect();
        let native = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        if native.is_null() {
            return Err(io::Error::last_os_error());
        }
        let handle = unsafe { OwnedHandle::from_raw_handle(native) };
        match unsafe { WaitForSingleObject(native, INFINITE) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
            _ => Err(io::Error::last_os_error()),
        }
    }
}

impl Drop for AclLock {
    fn drop(&mut self) {
        unsafe { ReleaseMutex(self.0.as_raw_handle()) };
    }
}

pub(super) struct Grants {
    profile: Sid,
    restricted: Sid,
    name: Vec<u16>,
    files: Vec<Scope>,
    journal: (PathBuf, Option<File>),
}

#[derive(Serialize, Deserialize)]
struct ScopeRecord {
    path: Vec<u16>,
    identity: [u32; 3],
    writable: bool,
}

#[derive(Serialize, Deserialize)]
struct Record {
    profile: String,
    restricted: String,
    scope: Vec<ScopeRecord>,
}

struct Scope {
    file: File,
    directory: bool,
    writable: bool,
}

impl Scope {
    fn open(path: &Path, writable: bool) -> io::Result<Self> {
        let file = File::options()
            .access_mode(READ_CONTROL | WRITE_DAC)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)?;
        let metadata = file.metadata()?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "policy root is a reparse point",
            ));
        }
        Ok(Self {
            file,
            directory: metadata.is_dir(),
            writable,
        })
    }

    fn identity(&self) -> io::Result<[u32; 3]> {
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
        check(unsafe { GetFileInformationByHandle(self.file.as_raw_handle(), &mut info) })?;
        Ok([
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ])
    }
}

fn recover(directory: &Path) -> io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if !path.extension().is_some_and(|part| part == "json") {
            continue;
        }
        let mut file = File::options().read(true).write(true).open(&path)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => continue,
            Err(TryLockError::Error(err)) => return Err(err),
        }
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let record: Record = serde_json::from_slice(&bytes).map_err(io::Error::other)?;
        let name = profile_name(&record.profile)?;
        let mut ptr = null_mut();
        let result = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut ptr) };
        if result < 0 {
            return Err(io::Error::other(format!(
                "could not derive abandoned profile SID: {result:#x}"
            )));
        }
        let profile = Sid { ptr, derived: true };
        let restricted = Sid::from_string(&record.restricted)?;
        let mut scopes = Vec::new();
        for scope in record.scope {
            let path = PathBuf::from(OsString::from_wide(&scope.path));
            match Scope::open(&path, scope.writable) {
                Ok(open) if open.identity()? == scope.identity => scopes.push(open),
                Ok(_) => {}
                Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                Err(err) => return Err(err),
            }
        }
        revoke(&scopes, profile.raw(), restricted.raw())?;
        delete_profile(&name)?;
        drop(file);
        fs::remove_file(path)?;
    }
    Ok(())
}

impl Grants {
    pub(super) fn new(home: &Path, policy: &Policy) -> io::Result<Self> {
        let mut record = Record {
            profile: package_name()?,
            restricted: restricting_name()?,
            scope: Vec::new(),
        };
        let mut files = Vec::new();
        for (paths, writable) in [(&policy.read, false), (&policy.write, true)] {
            for path in paths {
                let file = Scope::open(path, writable)?;
                let absolute = fs::canonicalize(path)?;
                record.scope.push(ScopeRecord {
                    path: absolute.as_os_str().encode_wide().collect(),
                    identity: file.identity()?,
                    writable,
                });
                files.push(file);
            }
        }
        let name = profile_name(&record.profile)?;
        let restricted = Sid::from_string(&record.restricted)?;
        let directory = home.join("sandbox").join("windows-launches");
        let _guard = AclLock::acquire()?;
        fs::create_dir_all(&directory)?;
        recover(&directory)?;
        let path = directory.join(format!("{}.json", record.profile));
        let bytes = serde_json::to_vec(&record).map_err(io::Error::other)?;
        crate::base::atomic_write(&path, &bytes)?;
        let journal = File::options().read(true).write(true).open(&path)?;
        journal.lock()?;
        journal.sync_all()?;
        let profile = create_profile(&name)?;
        let grants = Self {
            profile,
            restricted,
            name,
            files,
            journal: (path, Some(journal)),
        };
        for scope in &grants.files {
            grants.add(scope)?;
        }
        Ok(grants)
    }

    pub(super) fn sid(&self) -> SidRef {
        self.profile.raw()
    }

    pub(super) fn restricted(&self) -> SidRef {
        self.restricted.raw()
    }

    fn add(&self, scope: &Scope) -> io::Result<()> {
        let mut rights = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
        if scope.writable {
            rights |= FILE_GENERIC_WRITE | DELETE;
            if scope.directory {
                rights |= FILE_DELETE_CHILD;
            }
        }
        change(&scope.file, self.sid(), scope.directory, Some(rights))?;
        if scope.writable {
            change(
                &scope.file,
                self.restricted(),
                scope.directory,
                Some(rights),
            )?;
        }
        Ok(())
    }
}

fn revoke(scopes: &[Scope], profile: SidRef, restricted: SidRef) -> io::Result<()> {
    let mut result = Ok(());
    for scope in scopes.iter().rev() {
        for sid in [Some(profile), scope.writable.then_some(restricted)]
            .into_iter()
            .flatten()
        {
            if let Err(err) = change(&scope.file, sid, scope.directory, None) {
                result = Err(err);
            }
        }
    }
    result
}

impl Drop for Grants {
    fn drop(&mut self) {
        if self.journal.1.is_none() {
            return;
        }
        let result = (|| {
            let _guard = AclLock::acquire()?;
            revoke(&self.files, self.sid(), self.restricted())?;
            delete_profile(&self.name)?;
            self.journal.1.take();
            fs::remove_file(&self.journal.0)
        })();
        if let Err(err) = result {
            eprintln!("sandbox Windows cleanup will be retried: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_launch_recovers_an_abandoned_windows_scope() {
        let home = tempfile::tempdir().unwrap();
        let write = home.path().join("write");
        fs::create_dir(&write).unwrap();
        let policy = Policy {
            read: vec![],
            write: vec![write],
            network: false,
        };
        let mut first = Grants::new(home.path(), &policy).unwrap();
        let journal = first.journal.0.clone();
        let profile = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap()
            .join("Packages")
            .join(journal.file_stem().unwrap());
        assert!(profile.is_dir(), "Win32 created a temporary profile");
        let second = Grants::new(home.path(), &policy).unwrap();
        assert!(journal.exists(), "another launch preserves a live scope");
        drop(second);
        first.journal.1.take();
        let restarted = Grants::new(home.path(), &policy).unwrap();
        let recovered = !journal.exists() && !profile.exists();
        if !recovered {
            let _ = revoke(&first.files, first.sid(), first.restricted());
            let _ = delete_profile(&first.name);
            let _ = fs::remove_file(&journal);
        }
        assert!(
            recovered,
            "restart releases the abandoned ACL journal and AppContainer profile"
        );
        drop(restarted);
    }
}

fn status(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        return Ok(());
    }
    Err(io::Error::from_raw_os_error(code as i32))
}

fn change(file: &File, sid: SidRef, directory: bool, rights: Option<u32>) -> io::Result<()> {
    let _guard = AclLock::acquire()?;
    let handle = file.as_raw_handle();
    let mut old: *mut ACL = null_mut();
    let mut descriptor = Local(null_mut());
    status(unsafe {
        GetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            &mut old,
            null_mut(),
            &mut descriptor.0,
        )
    })?;
    if old.is_null() {
        return Err(io::Error::other("policy root has no discretionary ACL"));
    }
    let mut entry: EXPLICIT_ACCESS_W = unsafe { std::mem::zeroed() };
    entry.grfAccessPermissions = rights.unwrap_or_default();
    entry.grfAccessMode = if rights.is_some() {
        GRANT_ACCESS
    } else {
        REVOKE_ACCESS
    };
    if directory {
        entry.grfInheritance = OBJECT_INHERIT_ACE | CONTAINER_INHERIT_ACE;
    }
    entry.Trustee.TrusteeForm = TRUSTEE_IS_SID;
    entry.Trustee.TrusteeType = TRUSTEE_IS_UNKNOWN;
    entry.Trustee.ptstrName = sid.cast();
    let mut new = Local(null_mut());
    status(unsafe { SetEntriesInAclW(1, &entry, old, (&mut new.0 as *mut SidRef).cast()) })?;
    status(unsafe {
        SetSecurityInfo(
            handle,
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            null_mut(),
            null_mut(),
            new.0.cast(),
            null_mut(),
        )
    })
}
