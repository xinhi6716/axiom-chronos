use super::check;
use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::Path,
    ptr::null_mut,
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::{LocalFree, ERROR_SUCCESS},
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
        DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DELETE_CHILD, FILE_FLAG_BACKUP_SEMANTICS,
        FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE, FILE_GENERIC_READ, FILE_GENERIC_WRITE,
        READ_CONTROL, WRITE_DAC,
    },
};

#[link(name = "userenv")]
extern "system" {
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

unsafe impl Send for Local {}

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
    let [a, b, c, d] = entropy()?;
    Sid::from_string(&format!("S-1-0-{a}-{b}-{c}-{d}"))
}

fn package_name() -> io::Result<Vec<u16>> {
    let [a, b, c, d] = entropy()?;
    let name = format!("Axiom.Readonly.{a:08x}{b:08x}{c:08x}{d:08x}");
    Ok(name.encode_utf16().chain([0]).collect())
}

struct Profile {
    name: Vec<u16>,
    sid: Sid,
}

impl Profile {
    fn new() -> io::Result<Self> {
        let name = package_name()?;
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
        Ok(Self {
            name,
            sid: Sid { ptr, derived: true },
        })
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        let result = unsafe { DeleteAppContainerProfile(self.name.as_ptr()) };
        if result < 0 {
            eprintln!("sandbox profile cleanup failed: {result:#x}");
        }
    }
}

static ACL_UPDATE: Mutex<()> = Mutex::new(());

pub(super) struct Grants {
    profile: Profile,
    restricted: Sid,
    files: Vec<(File, bool, bool)>,
}

impl Grants {
    pub(super) fn new() -> io::Result<Self> {
        Ok(Self {
            profile: Profile::new()?,
            restricted: restricting_sid()?,
            files: Vec::new(),
        })
    }

    pub(super) fn sid(&self) -> SidRef {
        self.profile.sid.raw()
    }

    pub(super) fn restricted(&self) -> SidRef {
        self.restricted.raw()
    }

    pub(super) fn add(&mut self, path: &Path, writable: bool) -> io::Result<()> {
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
        let is_dir = metadata.is_dir();
        let mut rights = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
        if writable {
            rights |= FILE_GENERIC_WRITE | DELETE;
            if is_dir {
                rights |= FILE_DELETE_CHILD;
            }
        }
        change(&file, self.sid(), is_dir, Some(rights))?;
        self.files.push((file, is_dir, writable));
        if writable {
            let (file, is_dir, _) = self.files.last().unwrap();
            change(file, self.restricted(), *is_dir, Some(rights))?;
        }
        Ok(())
    }
}

impl Drop for Grants {
    fn drop(&mut self) {
        for (file, is_dir, writable) in self.files.iter().rev() {
            if *writable {
                if let Err(err) = change(file, self.restricted(), *is_dir, None) {
                    eprintln!("sandbox ACL cleanup failed: {err}");
                }
            }
            if let Err(err) = change(file, self.sid(), *is_dir, None) {
                eprintln!("sandbox ACL cleanup failed: {err}");
            }
        }
    }
}

fn status(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        return Ok(());
    }
    Err(io::Error::from_raw_os_error(code as i32))
}

fn change(file: &File, sid: SidRef, directory: bool, rights: Option<u32>) -> io::Result<()> {
    let _guard = ACL_UPDATE.lock().unwrap();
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
