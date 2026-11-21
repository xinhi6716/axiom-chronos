mod access;
mod command;
mod provider_cache;
mod staging;

pub(super) use access::create_private_directory;

use super::{unavailable, Guard, Policy, SandboxChild};
use crate::base::{Failure, Res};
use std::{
    ffi::c_void,
    fs::File,
    io,
    mem::{size_of, size_of_val, zeroed},
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::ExitStatusExt,
    },
    path::{Path, PathBuf},
    process::{Command, ExitStatus},
    ptr::{null, null_mut},
    sync::{Arc, Mutex},
};
use windows_sys::Win32::{
    Foundation::{SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0, WAIT_TIMEOUT},
    Security::{SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES},
    System::{
        JobObjects::{
            CreateJobObjectW, JobObjectBasicAccountingInformation,
            JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject,
            TerminateJobObject, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        },
        Pipes::CreatePipe,
        Threading::{
            CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
            InitializeProcThreadAttributeList, ResumeThread, UpdateProcThreadAttribute,
            WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT, DETACHED_PROCESS,
            EXTENDED_STARTUPINFO_PRESENT, INFINITE, LPPROC_THREAD_ATTRIBUTE_LIST,
            PROCESS_INFORMATION, PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST, PROC_THREAD_ATTRIBUTE_JOB_LIST,
            PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, STARTF_USESTDHANDLES, STARTUPINFOEXW,
        },
    },
};

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn step<T>(operation: &str, result: io::Result<T>) -> io::Result<T> {
    result.map_err(|err| io::Error::new(err.kind(), format!("{operation}: {err}")))
}

fn job(name: Option<&[u16]>) -> io::Result<OwnedHandle> {
    let handle = unsafe { CreateJobObjectW(null(), name.map_or(null(), <[u16]>::as_ptr)) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    check(unsafe {
        SetInformationJobObject(
            handle.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        )
    })?;
    Ok(handle)
}

fn wait_for_job(job: &OwnedHandle) -> io::Result<()> {
    loop {
        let mut accounting: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
        check(unsafe {
            QueryInformationJobObject(
                job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                size_of_val(&accounting) as u32,
                null_mut(),
            )
        })?;
        if accounting.ActiveProcesses == 0 {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
}

struct Attributes {
    storage: Vec<usize>,
}

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut bytes = 0;
        unsafe { InitializeProcThreadAttributeList(null_mut(), count, 0, &mut bytes) };
        if bytes == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0; bytes.div_ceil(size_of::<usize>())];
        check(unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), count, 0, &mut bytes)
        })?;
        Ok(Self { storage })
    }

    fn raw(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }

    fn set<T>(&mut self, kind: u32, value: &T) -> io::Result<()> {
        check(unsafe {
            UpdateProcThreadAttribute(
                self.raw(),
                0,
                kind as usize,
                (value as *const T).cast(),
                size_of_val(value),
                null_mut(),
                null(),
            )
        })
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        unsafe { DeleteProcThreadAttributeList(self.raw()) }
    }
}

fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let (mut read, mut write) = (null_mut(), null_mut());
    check(unsafe { CreatePipe(&mut read, &mut write, null(), 0) })?;
    Ok(unsafe {
        (
            OwnedHandle::from_raw_handle(read),
            OwnedHandle::from_raw_handle(write),
        )
    })
}

fn capabilities(network: bool) -> io::Result<Vec<access::Sid>> {
    let mut sids = access::Sid::capability("registryRead")?;
    if network {
        sids.extend(access::Sid::capability("internetClient")?);
    }
    Ok(sids)
}

pub(super) fn available() -> Result<String, String> {
    support(false)?;
    let online = match capabilities(true) {
        Ok(_) => "network on: staged AppContainer + job object + internetClient".into(),
        Err(err) => format!("network on unavailable: {err}"),
    };
    Ok(format!(
        "{online}; network off: staged AppContainer + job object"
    ))
}

pub(super) fn support(network: bool) -> Result<(), String> {
    (|| {
        step("job object", job(None))?;
        let name = access::profile_name(&access::package_name()?)?;
        let profile = access::create_profile(&name)?;
        drop(profile);
        access::delete_profile(&name)?;
        capabilities(network)?;
        Ok::<_, io::Error>(())
    })()
    .map_err(|err| err.to_string())
}

pub(super) fn readonly(_cmd: &mut Command, _policy: &Policy) -> Res<Guard> {
    Err(unavailable("Windows requires sandbox::spawn"))
}

pub(super) struct Lifetime {
    job: OwnedHandle,
    staging: Option<staging::Staging>,
}

impl Lifetime {
    pub(super) fn staged_path(&self, path: &Path) -> Option<std::path::PathBuf> {
        self.staging.as_ref()?.map(path.as_os_str())
    }
}

pub(super) struct Child {
    process: OwnedHandle,
    id: u32,
    lifetime: Arc<Mutex<Option<Lifetime>>>,
    completion_error: Option<(io::ErrorKind, String)>,
}

impl Child {
    pub(super) fn id(&self) -> u32 {
        self.id
    }

    pub(super) fn kill(&mut self) -> io::Result<()> {
        let state = self.lifetime.lock().unwrap();
        if let Some(lifetime) = state.as_ref() {
            check(unsafe { TerminateJobObject(lifetime.job.as_raw_handle(), 1) })?;
        }
        Ok(())
    }

    fn collect(&mut self, timeout: u32) -> io::Result<Option<ExitStatus>> {
        if let Some((kind, message)) = &self.completion_error {
            return Err(io::Error::new(*kind, message.clone()));
        }
        let process = self.process.as_raw_handle();
        match unsafe { WaitForSingleObject(process, timeout) } {
            WAIT_TIMEOUT => Ok(None),
            WAIT_OBJECT_0 => {
                let mut code = 0;
                check(unsafe { GetExitCodeProcess(process, &mut code) })?;
                self.kill()?;
                let scope = self.lifetime.lock().unwrap().take();
                if let Some(mut scope) = scope {
                    let result = wait_for_job(&scope.job).and_then(|_| {
                        scope
                            .staging
                            .as_mut()
                            .map_or(Ok(()), |stage| stage.finish(code == 0))
                    });
                    if let Err(err) = result {
                        self.completion_error = Some((err.kind(), err.to_string()));
                        return Err(err);
                    }
                }
                Ok(Some(ExitStatus::from_raw(code)))
            }
            _ => Err(io::Error::last_os_error()),
        }
    }

    pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
        self.collect(INFINITE)?
            .ok_or_else(|| io::Error::other("child did not exit"))
    }

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.collect(0)
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let terminated = self.kill().is_ok();
        let scope = self.lifetime.lock().unwrap().take();
        let (job, staging) = match scope {
            Some(Lifetime { job, staging }) if terminated => (Some(job), staging),
            Some(Lifetime { staging, .. }) => (None, staging),
            None => (None, None),
        };
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), INFINITE) };
        if let Some(job) = job {
            let _ = wait_for_job(&job);
        }
        drop(staging);
    }
}

fn launch(
    cmd: &Command,
    protection: Option<(&Policy, &Path, Option<&Path>, &[PathBuf])>,
) -> io::Result<(SandboxChild, Guard)> {
    let (staging, sids) = match protection {
        Some((policy, home, runtime, provider_runtime)) => {
            let mut sids = capabilities(policy.network)?;
            let cache_capability = if provider_runtime.is_empty() {
                Vec::new()
            } else {
                access::Sid::capability("ChronosAxiomProviderBinaryCache")?
            };
            let staging = staging::Staging::new(home, policy, runtime, provider_runtime, &cache_capability)?;
            sids.extend(cache_capability);
            (Some(staging), sids)
        }
        None => (None, Vec::new()),
    };
    let mut command = command::NativeCommand::prepare(cmd, staging.as_ref())?;
    let job = job(staging.as_ref().map(staging::Staging::name))?;
    let mut capabilities: Vec<_> = sids
        .iter()
        .map(|sid| SID_AND_ATTRIBUTES {
            Sid: sid.raw(),
            Attributes: 4,
        })
        .collect();
    let container = staging.as_ref().map(|stage| SECURITY_CAPABILITIES {
        AppContainerSid: stage.profile(),
        Capabilities: capabilities.as_mut_ptr(),
        CapabilityCount: capabilities.len() as u32,
        Reserved: 0,
    });
    let (child_in, stdin) = pipe()?;
    let (stdout, child_out) = pipe()?;
    let (stderr, child_err) = pipe()?;
    let inherited: [HANDLE; 3] = [
        child_in.as_raw_handle(),
        child_out.as_raw_handle(),
        child_err.as_raw_handle(),
    ];
    let jobs = [job.as_raw_handle()];
    let lpac = 1u32;
    let mut attributes = Attributes::new(if container.is_some() { 4 } else { 2 })?;
    if let Some(container) = &container {
        attributes.set(PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, container)?;
        attributes.set(PROC_THREAD_ATTRIBUTE_ALL_APPLICATION_PACKAGES_POLICY, &lpac)?;
    }
    attributes.set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)?;
    attributes.set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &inherited)?;
    let mut startup: STARTUPINFOEXW = unsafe { zeroed() };
    startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = inherited[0];
    startup.StartupInfo.hStdOutput = inherited[1];
    startup.StartupInfo.hStdError = inherited[2];
    startup.lpAttributeList = attributes.raw();
    let mut info: PROCESS_INFORMATION = unsafe { zeroed() };
    for handle in inherited {
        check(unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) })?;
    }
    step(
        "CreateProcessW",
        check(unsafe {
            CreateProcessW(
                command.program.as_ptr(),
                command.args.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED
                    | DETACHED_PROCESS
                    | CREATE_UNICODE_ENVIRONMENT
                    | EXTENDED_STARTUPINFO_PRESENT,
                command.env.as_ptr().cast::<c_void>(),
                command.cwd.as_ptr(),
                &startup.StartupInfo,
                &mut info,
            )
        }),
    )?;
    let lifetime = Arc::new(Mutex::new(Some(Lifetime { job, staging })));
    let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
    let thread = unsafe { OwnedHandle::from_raw_handle(info.hThread) };
    let inner = Child {
        process,
        id: info.dwProcessId,
        lifetime: Arc::clone(&lifetime),
        completion_error: None,
    };
    if unsafe { ResumeThread(thread.as_raw_handle()) } == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    let child = SandboxChild {
        inner,
        stdin: Some(File::from(stdin)),
        stdout: Some(File::from(stdout)),
        stderr: Some(File::from(stderr)),
    };
    Ok((
        child,
        Guard {
            opted_out: None,
            _lifetime: lifetime,
        },
    ))
}

pub(super) fn spawn(
    cmd: &mut Command,
    policy: &Policy,
    home: &Path,
    runtime: Option<&Path>,
    provider_runtime: &[PathBuf],
) -> Res<(SandboxChild, Guard)> {
    launch(cmd, Some((policy, home, runtime, provider_runtime))).map_err(launch_failure)
}

pub(super) fn validate_fallback_inputs(policy: &Policy, home: &Path, runtime: Option<&Path>) -> Res<()> {
    staging::validate_fallback_inputs(home, policy, runtime).map_err(launch_failure)
}

fn launch_failure(err: io::Error) -> Failure {
    err.get_ref()
        .and_then(|source| source.downcast_ref::<Failure>())
        .cloned()
        .unwrap_or_else(|| unavailable(format!("Windows sandbox launch: {err}")))
}

pub(super) fn spawn_unrestricted(cmd: &mut Command) -> Res<(SandboxChild, Guard)> {
    launch(cmd, None).map_err(|err| Failure::new("process", err.to_string()))
}
