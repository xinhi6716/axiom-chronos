use super::{unavailable, Guard, Policy, SandboxChild};
use crate::base::{Failure, Res};
use std::{
    fs::File,
    io, mem,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{self, Command, ExitStatus, Stdio},
    ptr,
};

mod namespace;
use namespace::Scope;

const FS_EXECUTE: u64 = 1;
const FS_WRITE_FILE: u64 = 1 << 1;
const FS_READ_FILE: u64 = 1 << 2;
const FS_READ_DIR: u64 = 1 << 3;
const FS_TRUNCATE: u64 = 1 << 14;
const FS_READ: u64 = FS_EXECUTE | FS_READ_FILE | FS_READ_DIR;
const FS_ALL: u64 = (1 << 15) - 1;
const FS_FILE: u64 = FS_EXECUTE | FS_READ_FILE | FS_WRITE_FILE | FS_TRUNCATE;
const FS_DEVICES: u64 = (1 << 6) | (1 << 11);

const LANDLOCK_CREATE_RULESET_VERSION: u32 = 1;
const LANDLOCK_RULE_PATH_BENEATH: u32 = 1;

#[repr(C, packed)]
struct PathBeneath {
    access: u64,
    fd: i32,
}

pub(super) fn support() -> Result<u64, String> {
    let abi = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            ptr::null::<u64>(),
            0usize,
            LANDLOCK_CREATE_RULESET_VERSION,
        )
    };
    if abi < 0 {
        return Err(format!("Landlock: {}", io::Error::last_os_error()));
    }
    if abi < 3 {
        return Err(format!("Landlock ABI {abi} lacks truncate protection"));
    }
    if unsafe { libc::prctl(libc::PR_GET_SECCOMP, 0, 0, 0, 0) } < 0 {
        return Err(format!("seccomp: {}", io::Error::last_os_error()));
    }
    Ok(abi as u64)
}

pub(super) fn available() -> Result<String, String> {
    let abi = support()?;
    let scope = namespace::probe().map_err(|err| format!("PID namespace probe: {err}"))?;
    let signals = match scope {
        Scope::Namespace(_) => "user/PID namespaces".into(),
        Scope::ProcessGroup(reason) => {
            format!("process-group signals only (PID namespaces unavailable: {reason})")
        }
    };
    Ok(format!("Landlock ABI {abi} + seccomp + {signals}"))
}

fn ruleset(policy: &Policy) -> io::Result<OwnedFd> {
    let handled = FS_ALL;
    let fd = unsafe {
        libc::syscall(
            libc::SYS_landlock_create_ruleset,
            &handled,
            mem::size_of_val(&handled),
            0u32,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let ruleset = unsafe { OwnedFd::from_raw_fd(fd as i32) };
    for path in [
        "/lib",
        "/lib64",
        "/usr/lib",
        "/usr/lib64",
        "/etc/ld.so.cache",
    ] {
        match permit(&ruleset, Path::new(path), FS_READ) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
    }
    for path in &policy.read {
        permit(&ruleset, path, FS_READ)?;
    }
    for path in &policy.write {
        permit(&ruleset, path, FS_ALL & !FS_DEVICES)?;
    }
    Ok(ruleset)
}

fn permit(ruleset: &OwnedFd, path: &Path, access: u64) -> io::Result<()> {
    let fd = File::options()
        .read(true)
        .custom_flags(libc::O_PATH)
        .open(path)?;
    let access = if fd.metadata()?.is_dir() {
        access
    } else {
        access & FS_FILE
    };
    let rule = PathBeneath {
        access,
        fd: fd.as_raw_fd(),
    };
    let result = unsafe {
        libc::syscall(
            libc::SYS_landlock_add_rule,
            ruleset.as_raw_fd(),
            LANDLOCK_RULE_PATH_BENEATH,
            &rule,
            0u32,
        )
    };
    check(result)
}

fn check(result: libc::c_long) -> io::Result<()> {
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn stmt(code: u32, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf: 0,
        k,
    }
}

fn jump(code: u32, k: u32, jt: u8, jf: u8) -> libc::sock_filter {
    libc::sock_filter {
        code: code as u16,
        jt,
        jf,
        k,
    }
}

fn filter(network: bool, namespaced: bool) -> (Vec<libc::sock_filter>, usize, Option<usize>) {
    use libc::*;
    const AUDIT_ARCH_X86_64: u32 = 0xc000_003e;
    const X32_SYSCALL_BIT: u32 = 0x4000_0000;
    let mut program = vec![
        stmt(BPF_LD | BPF_W | BPF_ABS, 4),
        jump(BPF_JMP | BPF_JEQ | BPF_K, AUDIT_ARCH_X86_64, 1, 0),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
        stmt(BPF_LD | BPF_W | BPF_ABS, 0),
        jump(BPF_JMP | BPF_JSET | BPF_K, X32_SYSCALL_BIT, 0, 1),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_KILL_PROCESS),
    ];
    let metadata = [
        SYS_chmod,
        SYS_fchmod,
        SYS_fchmodat,
        SYS_fchmodat2,
        SYS_chown,
        SYS_fchown,
        SYS_lchown,
        SYS_fchownat,
        SYS_setxattr,
        SYS_lsetxattr,
        SYS_fsetxattr,
        SYS_removexattr,
        SYS_lremovexattr,
        SYS_fremovexattr,
        SYS_utime,
        SYS_utimes,
        SYS_futimesat,
        SYS_utimensat,
    ];
    let process = [
        SYS_io_uring_setup,
        SYS_ptrace,
        SYS_process_vm_writev,
        SYS_pidfd_getfd,
        SYS_tkill,
        SYS_rt_sigqueueinfo,
        SYS_rt_tgsigqueueinfo,
        SYS_pidfd_send_signal,
        SYS_setsid,
        SYS_setpgid,
        SYS_mount,
        SYS_move_mount,
        SYS_pivot_root,
        SYS_renameat2,
        SYS_open_by_handle_at,
    ];
    let offline = [
        SYS_socket,
        SYS_connect,
        SYS_bind,
        SYS_sendto,
        SYS_sendmsg,
        SYS_sendmmsg,
    ];
    for syscall in metadata
        .into_iter()
        .chain(process)
        .chain(offline.into_iter().filter(|_| !network))
    {
        program.push(jump(BPF_JMP | BPF_JEQ | BPF_K, syscall as u32, 0, 1));
        program.push(stmt(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EACCES as u32));
    }
    let thread_group_operand = if namespaced {
        None
    } else {
        let operand = program.len() + 2;
        program.extend([
            jump(BPF_JMP | BPF_JEQ | BPF_K, SYS_tgkill as u32, 0, 4),
            stmt(BPF_LD | BPF_W | BPF_ABS, 16),
            jump(BPF_JMP | BPF_JEQ | BPF_K, 0, 1, 0),
            stmt(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EACCES as u32),
            stmt(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
        ]);
        Some(operand)
    };
    let allow_nonnegative = if namespaced {
        jump(BPF_JMP | BPF_JSET | BPF_K, 1 << 31, 0, 2)
    } else {
        jump(BPF_JMP | BPF_JEQ | BPF_K, 0, 2, 0)
    };
    program.extend([
        jump(BPF_JMP | BPF_JEQ | BPF_K, SYS_kill as u32, 0, 4),
        stmt(BPF_LD | BPF_W | BPF_ABS, 16),
        allow_nonnegative,
        jump(BPF_JMP | BPF_JEQ | BPF_K, 0, 1, 0),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_ERRNO | EACCES as u32),
        stmt(BPF_RET | BPF_K, SECCOMP_RET_ALLOW),
    ]);
    let group_operand = program.len() - 3;
    (program, group_operand, thread_group_operand)
}

pub(super) fn readonly(cmd: &mut Command, policy: &Policy) -> Res<Guard> {
    support().map_err(unavailable)?;
    configure(cmd, policy)
}

pub(super) fn bind_parent(cmd: &mut Command) {
    let parent = std::process::id() as libc::pid_t;
    unsafe {
        cmd.pre_exec(move || {
            check(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0).into())?;
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}

fn configure(cmd: &mut Command, policy: &Policy) -> Res<Guard> {
    let ruleset = ruleset(policy).map_err(|err| unavailable(format!("Landlock rules: {err}")))?;
    let scope =
        namespace::probe().map_err(|err| unavailable(format!("PID namespace probe: {err}")))?;
    let (mut filters, group_operand, thread_group_operand) =
        filter(policy.network, matches!(scope, Scope::Namespace(_)));
    cmd.process_group(0);
    unsafe {
        cmd.pre_exec(move || {
            if let Scope::Namespace(mapping) = &scope {
                mapping.enter()?;
            }
            let pid = libc::getpid();
            if libc::getpgrp() != pid {
                return Err(io::Error::from_raw_os_error(libc::EPERM));
            }
            filters[group_operand].k = (-pid) as u32;
            if let Some(operand) = thread_group_operand {
                filters[operand].k = pid as u32;
            }
            check(libc::syscall(
                libc::SYS_close_range,
                3u32,
                u32::MAX,
                libc::CLOSE_RANGE_CLOEXEC,
            ))?;
            check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0).into())?;
            check(libc::syscall(
                libc::SYS_landlock_restrict_self,
                ruleset.as_raw_fd(),
                0u32,
            ))?;
            let program = libc::sock_fprog {
                len: filters.len() as u16,
                filter: filters.as_mut_ptr(),
            };
            check(libc::syscall(
                libc::SYS_seccomp,
                libc::SECCOMP_SET_MODE_FILTER,
                0u32,
                &program,
            ))
        });
    }
    Ok(Guard { opted_out: None })
}

pub(super) struct Child {
    child: process::Child,
    status: Option<ExitStatus>,
}

impl Child {
    pub(super) fn id(&self) -> u32 {
        self.child.id()
    }

    pub(super) fn kill(&mut self) -> io::Result<()> {
        if self.status.is_none() {
            let result = unsafe { libc::kill(-(self.id() as i32), libc::SIGKILL) };
            if result < 0 {
                let err = io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::ESRCH) {
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    fn collect(&mut self, options: i32) -> io::Result<Option<ExitStatus>> {
        if self.status.is_none() {
            let mut info: libc::siginfo_t = unsafe { mem::zeroed() };
            let flags = libc::WEXITED | libc::WNOWAIT | options;
            loop {
                let result = unsafe { libc::waitid(libc::P_PID, self.id(), &mut info, flags) };
                match check(result.into()) {
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    other => other?,
                }
                break;
            }
            if unsafe { info.si_pid() } != 0 {
                self.kill()?;
                self.status = Some(self.child.wait()?);
            }
        }
        Ok(self.status)
    }

    pub(super) fn wait(&mut self) -> io::Result<ExitStatus> {
        self.collect(0)?
            .ok_or_else(|| io::Error::other("child did not exit"))
    }

    pub(super) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.collect(libc::WNOHANG)
    }
}

impl Drop for Child {
    fn drop(&mut self) {
        let _ = self.kill();
        let _ = self.child.wait();
    }
}

pub(super) fn spawn(
    cmd: &mut Command,
    policy: &Policy,
    _home: &Path,
) -> Res<(SandboxChild, Guard)> {
    let guard = configure(cmd, policy)?;
    let child = launch(cmd).map_err(|err| unavailable(format!("sandboxed spawn: {err}")))?;
    Ok((child, guard))
}

pub(super) fn spawn_unrestricted(cmd: &mut Command) -> Res<(SandboxChild, Guard)> {
    let child = launch(cmd).map_err(|err| Failure::new("process", err.to_string()))?;
    Ok((child, Guard { opted_out: None }))
}

fn launch(cmd: &mut Command) -> io::Result<SandboxChild> {
    let mut child = cmd
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdin = child
        .stdin
        .take()
        .map(|pipe| File::from(OwnedFd::from(pipe)));
    let stdout = child
        .stdout
        .take()
        .map(|pipe| File::from(OwnedFd::from(pipe)));
    let stderr = child
        .stderr
        .take()
        .map(|pipe| File::from(OwnedFd::from(pipe)));
    let inner = Child {
        child,
        status: None,
    };
    Ok(SandboxChild {
        inner,
        stdin,
        stdout,
        stderr,
    })
}
