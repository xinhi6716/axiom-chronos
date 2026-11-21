use super::check;
use std::{
    ffi::CStr,
    io,
    mem::size_of,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr,
};

pub(super) enum Scope {
    Namespace(Mapping),
    ProcessGroup(io::Error),
}

pub(super) struct Mapping {
    uid: String,
    gid: String,
}

pub(super) fn probe() -> io::Result<Scope> {
    let uid = unsafe { libc::geteuid() };
    let gid = unsafe { libc::getegid() };
    let mapping = Mapping {
        uid: format!("{uid} {uid} 1\n"),
        gid: format!("{gid} {gid} 1\n"),
    };
    match mapping.probe() {
        Ok(()) => Ok(Scope::Namespace(mapping)),
        Err(err)
            if matches!(
                err.raw_os_error(),
                Some(
                    libc::EACCES
                        | libc::EINVAL
                        | libc::ENOENT
                        | libc::ENOSPC
                        | libc::ENOSYS
                        | libc::EPERM
                        | libc::EROFS
                        | libc::EUSERS
                )
            ) =>
        {
            Ok(Scope::ProcessGroup(err))
        }
        Err(err) => Err(err),
    }
}

impl Mapping {
    fn probe(&self) -> io::Result<()> {
        let watcher = watcher_fd()?;
        let init = clone_init()?;
        if init == 0 {
            let status = self
                .initialize(&watcher)
                .err()
                .map_or(0, |err| err.raw_os_error().unwrap_or(libc::EIO));
            unsafe { libc::_exit(status) }
        }
        let (_, status) = wait_for(init)?;
        match (libc::WIFEXITED(status), libc::WEXITSTATUS(status)) {
            (true, 0) => Ok(()),
            (true, errno) => Err(io::Error::from_raw_os_error(errno)),
            _ => Err(io::Error::other("PID namespace probe was terminated")),
        }
    }

    fn initialize(&self, watcher: &OwnedFd) -> io::Result<()> {
        const SECBIT_NOROOT_AND_LOCK: libc::c_ulong = 3;
        check(unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL, 0, 0, 0) }.into())?;
        let mut parent = libc::pollfd {
            fd: watcher.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        if retry_interrupted(|| unsafe { libc::poll(&mut parent, 1, 0) }.into())? != 0 {
            return Err(io::Error::from_raw_os_error(libc::ECHILD));
        }
        write_map(c"/proc/self/uid_map", self.uid.as_bytes())?;
        write_map(c"/proc/self/setgroups", b"deny")?;
        write_map(c"/proc/self/gid_map", self.gid.as_bytes())?;
        check(
            unsafe { libc::prctl(libc::PR_SET_SECUREBITS, SECBIT_NOROOT_AND_LOCK, 0, 0, 0) }.into(),
        )
    }

    /// Runs in pre-exec. Only the role returns to the exec path.
    pub(super) fn enter(&self) -> io::Result<()> {
        let watcher = watcher_fd()?;
        let mut pipe = [0; 2];
        check(unsafe { libc::pipe2(pipe.as_mut_ptr(), libc::O_CLOEXEC) }.into())?;
        let [rx, tx] = pipe.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });
        let init = clone_init()?;
        if init != 0 {
            wait_as_watcher(init, rx.as_raw_fd());
        }
        self.initialize(&watcher)?;
        let role = unsafe { libc::syscall(libc::SYS_fork) };
        check(role)?;
        if role != 0 {
            wait_as_init(role as libc::pid_t, tx.as_raw_fd());
        }
        check(unsafe { libc::setpgid(0, 0) }.into())
    }
}

fn watcher_fd() -> io::Result<OwnedFd> {
    let pid = unsafe { libc::getpid() };
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0u32) };
    check(fd)?;
    Ok(unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) })
}

fn clone_init() -> io::Result<libc::pid_t> {
    let flags = libc::CLONE_NEWUSER | libc::CLONE_NEWPID | libc::SIGCHLD;
    let pid = unsafe {
        libc::syscall(
            libc::SYS_clone,
            flags as libc::c_ulong,
            ptr::null_mut::<libc::c_void>(),
            ptr::null_mut::<libc::pid_t>(),
            ptr::null_mut::<libc::pid_t>(),
            0usize,
        )
    };
    check(pid)?;
    Ok(pid as libc::pid_t)
}

fn write_map(path: &CStr, data: &[u8]) -> io::Result<()> {
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
    check(fd.into())?;
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    let written = retry_interrupted(|| unsafe {
        libc::write(fd.as_raw_fd(), data.as_ptr().cast(), data.len()) as libc::c_long
    })?;
    if written as usize != data.len() {
        return Err(io::Error::from_raw_os_error(libc::EIO));
    }
    Ok(())
}

fn retry_interrupted(mut call: impl FnMut() -> libc::c_long) -> io::Result<libc::c_long> {
    loop {
        let result = call();
        match check(result) {
            Err(err) if err.kind() == io::ErrorKind::Interrupted => {}
            other => return other.map(|()| result),
        }
    }
}

fn wait_for(pid: libc::pid_t) -> io::Result<(libc::pid_t, libc::c_int)> {
    let mut status = 0;
    let waited = retry_interrupted(|| unsafe { libc::waitpid(pid, &mut status, 0) }.into())?;
    Ok((waited as libc::pid_t, status))
}

fn close_except(fd: libc::c_int) {
    let fd = fd as u32;
    if fd > 0 && unsafe { libc::syscall(libc::SYS_close_range, 0u32, fd - 1, 0u32) } < 0 {
        unsafe { libc::_exit(125) }
    }
    if unsafe { libc::syscall(libc::SYS_close_range, fd + 1, u32::MAX, 0u32) } < 0 {
        unsafe { libc::_exit(125) }
    }
}

fn wait_as_init(role: libc::pid_t, tx: libc::c_int) -> ! {
    close_except(tx);
    while let Ok((pid, status)) = wait_for(-1) {
        if pid == role {
            let written = retry_interrupted(|| unsafe {
                libc::write(
                    tx,
                    (&status as *const libc::c_int).cast(),
                    size_of::<libc::c_int>(),
                ) as libc::c_long
            });
            let code = if written.ok() == Some(size_of::<libc::c_int>() as libc::c_long) {
                0
            } else {
                125
            };
            unsafe { libc::_exit(code) }
        }
    }
    unsafe { libc::_exit(125) }
}

fn wait_as_watcher(init: libc::pid_t, rx: libc::c_int) -> ! {
    close_except(rx);
    let Ok((_, init_status)) = wait_for(init) else {
        unsafe { libc::_exit(125) }
    };
    let mut status = 0;
    let read = retry_interrupted(|| unsafe {
        libc::read(
            rx,
            (&mut status as *mut libc::c_int).cast(),
            size_of::<libc::c_int>(),
        ) as libc::c_long
    });
    if read.ok() != Some(size_of::<libc::c_int>() as libc::c_long) {
        if libc::WIFEXITED(init_status) && libc::WEXITSTATUS(init_status) == 0 {
            unsafe { libc::_exit(125) }
        }
        status = init_status;
    }
    if libc::WIFSIGNALED(status) {
        let signal = libc::WTERMSIG(status);
        unsafe {
            if libc::prctl(libc::PR_SET_DUMPABLE, 0, 0, 0, 0) < 0 {
                libc::_exit(125);
            }
            let mut mask = std::mem::zeroed();
            libc::sigemptyset(&mut mask);
            libc::sigaddset(&mut mask, signal);
            libc::signal(signal, libc::SIG_DFL);
            libc::sigprocmask(libc::SIG_UNBLOCK, &mask, ptr::null_mut());
            libc::kill(libc::getpid(), signal);
            libc::_exit(128 + signal);
        }
    }
    unsafe { libc::_exit(libc::WEXITSTATUS(status)) }
}
