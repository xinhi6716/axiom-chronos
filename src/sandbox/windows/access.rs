use super::{check, step};
use std::{
    ffi::{c_void, OsString},
    fs::{self, OpenOptions},
    io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::Path,
    ptr::null_mut,
};
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
            SetSecurityInfo, SE_FILE_OBJECT,
        },
        DeriveCapabilitySidsFromName, FreeSid, GetSecurityDescriptorDacl, GetTokenInformation,
        TokenUser, DACL_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION,
        SECURITY_ATTRIBUTES, SID_AND_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER,
    },
    Storage::FileSystem::{
        CreateDirectoryW, DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DELETE_CHILD,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_EXECUTE,
        FILE_GENERIC_READ, FILE_GENERIC_WRITE, READ_CONTROL, WRITE_DAC,
    },
    System::Threading::{GetCurrentProcess, OpenProcessToken},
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
    fn GetAppContainerFolderPath(sid: *const u16, path: *mut *mut u16) -> i32;
}

#[link(name = "ole32")]
extern "system" {
    fn CoTaskMemFree(ptr: *mut c_void);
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

pub(super) fn package_name() -> io::Result<String> {
    let [a, b, c, d] = entropy()?;
    Ok(format!("Axiom.Readonly.{a:08x}{b:08x}{c:08x}{d:08x}"))
}

pub(super) fn profile_name(raw: &str) -> io::Result<Vec<u16>> {
    if !raw
        .strip_prefix("Axiom.Readonly.")
        .is_some_and(|suffix| suffix.len() == 32 && suffix.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err(io::Error::other("invalid sandbox profile identifier"));
    }
    Ok(raw.encode_utf16().chain([0]).collect())
}

pub(super) fn create_profile(name: &[u16]) -> io::Result<Sid> {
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

pub(super) fn delete_profile(name: &[u16]) -> io::Result<()> {
    let result = unsafe { DeleteAppContainerProfile(name.as_ptr()) };
    match result as u32 {
        0x80070002 | 0x80070490 => Ok(()),
        _ if result >= 0 => Ok(()),
        _ => Err(io::Error::other(format!(
            "DeleteAppContainerProfile: {result:#x}"
        ))),
    }
}

fn sid_text(sid: SidRef) -> io::Result<String> {
    let mut text = null_mut();
    check(unsafe { ConvertSidToStringSidW(sid, &mut text) })?;
    let _text = Local(text.cast());
    let units = unsafe {
        let mut len = 0;
        while *text.add(len) != 0 {
            len += 1;
        }
        std::slice::from_raw_parts(text, len)
    };
    String::from_utf16(units).map_err(io::Error::other)
}

pub(super) fn protect_profile(profile: &Sid, name: &[u16]) -> io::Result<()> {
    let sid: Vec<_> = sid_text(profile.raw())?.encode_utf16().chain([0]).collect();
    let mut path = null_mut();
    let result = unsafe { GetAppContainerFolderPath(sid.as_ptr(), &mut path) };
    if result < 0 || path.is_null() {
        return Err(io::Error::other(format!(
            "GetAppContainerFolderPath: {result:#x}"
        )));
    }
    let local_data = unsafe {
        let mut len = 0;
        while *path.add(len) != 0 {
            len += 1;
        }
        let local_data = OsString::from_wide(std::slice::from_raw_parts(path, len));
        CoTaskMemFree(path.cast());
        local_data
    };
    let name = OsString::from_wide(&name[..name.len() - 1]);
    let root = Path::new(&local_data)
        .parent()
        .filter(|root| {
            root.file_name()
                .is_some_and(|part| part.eq_ignore_ascii_case(&name))
        })
        .ok_or_else(|| io::Error::other("unexpected AppContainer profile path"))?;
    let metadata = fs::symlink_metadata(root)?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other(
            "AppContainer profile is not a plain directory",
        ));
    }
    let descriptor = security_descriptor(&format!(
        "D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{})",
        current_user()?
    ))?;
    let (mut present, mut defaulted, mut dacl) = (0, 0, null_mut());
    check(unsafe {
        GetSecurityDescriptorDacl(descriptor.0, &mut present, &mut dacl, &mut defaulted)
    })?;
    if present == 0 || dacl.is_null() {
        return Err(io::Error::other("missing AppContainer profile DACL"));
    }
    let mut paths = vec![root.to_owned()];
    while let Some(path) = paths.pop() {
        let entry = path.file_name().unwrap_or_default().to_string_lossy();
        let handle = step(
            &format!("open fresh AppContainer profile entry {entry}"),
            OpenOptions::new()
                .access_mode(READ_CONTROL | WRITE_DAC)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&path),
        )?;
        let result = unsafe {
            SetSecurityInfo(
                handle.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                null_mut(),
                null_mut(),
                dacl,
                null_mut(),
            )
        };
        if result != 0 {
            return step(
                &format!("set fresh AppContainer profile DACL on {entry}"),
                Err(io::Error::from_raw_os_error(result as i32)),
            );
        }
        let metadata = fs::symlink_metadata(&path)?;
        if metadata.is_dir() && metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
            for entry in step("list fresh AppContainer profile entries", path.read_dir())? {
                paths.push(entry?.path());
            }
        }
    }
    Ok(())
}

fn current_user() -> io::Result<String> {
    let mut handle = null_mut();
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut handle) })?;
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut size = 0;
    unsafe { GetTokenInformation(handle.as_raw_handle(), TokenUser, null_mut(), 0, &mut size) };
    if (size as usize) < std::mem::size_of::<TOKEN_USER>() {
        return Err(io::Error::last_os_error());
    }
    let mut aligned = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
    check(unsafe {
        GetTokenInformation(
            handle.as_raw_handle(),
            TokenUser,
            aligned.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    })?;
    let user = unsafe { &*aligned.as_ptr().cast::<TOKEN_USER>() };
    sid_text(user.User.Sid)
}

pub(super) fn create_directory(path: &Path, app_container: &Sid, writable: bool) -> io::Result<()> {
    let read = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    let rights = if writable {
        read | FILE_GENERIC_WRITE | FILE_DELETE_CHILD | DELETE
    } else {
        read
    };
    let sid = sid_text(app_container.raw())?;
    create_user_directory(path, &format!("(A;OICI;{rights:#x};;;{sid})"))
}

pub(in crate::sandbox) fn create_private_directory(path: &Path) -> io::Result<()> {
    create_user_directory(path, "")
}

pub(super) fn create_provider_cache_directory(path: &Path, capability: &[Sid]) -> io::Result<()> {
    let rights = FILE_GENERIC_READ | FILE_GENERIC_EXECUTE;
    let mut access = String::new();
    for sid in capability {
        let sid = sid_text(sid.raw())?;
        access.push_str(&format!("(A;OICI;{rights:#x};;;{sid})"));
    }
    create_user_directory(path, &access)
}

fn create_user_directory(path: &Path, app_access: &str) -> io::Result<()> {
    let user = current_user()?;
    let sddl = format!("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;{user}){app_access}");
    let descriptor = security_descriptor(&sddl)?;
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    check(unsafe { CreateDirectoryW(path.as_ptr(), &attributes) })
}

fn security_descriptor(sddl: &str) -> io::Result<Local> {
    let sddl: Vec<_> = sddl.encode_utf16().chain([0]).collect();
    let mut descriptor = null_mut();
    check(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            null_mut(),
        )
    })?;
    Ok(Local(descriptor))
}
