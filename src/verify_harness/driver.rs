use super::{io, Res};
use crate::base::proc;
use serde_json::Value;
use std::{
    path::Path,
    process::{Child, Command, ExitStatus},
    thread,
    time::{Duration, Instant},
};

pub struct Execution<'a, L> {
    pub lease: &'a dyn Fn(&Path) -> Res<L>,
    pub timeout: Duration,
    pub clock: &'a dyn Fn() -> Instant,
    pub control: &'a dyn DriverControl,
}

pub enum DriverExit {
    Exited(ExitStatus),
    Timeout,
}

pub trait DriverControl {
    fn begin_replay(
        &self,
        _repo: &Path,
        _dir: &Path,
        _feature: &str,
        _cleanup: &[String],
    ) -> Res<()> {
        Ok(())
    }

    fn spawn(&self, command: &mut Command) -> Res<std::io::Result<Child>> {
        Ok(proc::spawn_group(command))
    }

    fn poll(&self, child: &mut Child, expired: bool) -> Res<Option<DriverExit>> {
        poll_child(child, expired)
    }

    fn cleanup_control(&self) -> Option<&dyn DriverControl> {
        None
    }

    fn cleanup_failed(&self) -> Res<()> {
        Ok(())
    }

    fn publish(&self, _proof: &Value, write: &mut dyn FnMut() -> Res<()>) -> Res<()> {
        write()
    }
}

impl DriverControl for () {}

pub fn poll_child(child: &mut Child, expired: bool) -> Res<Option<DriverExit>> {
    if let Some(status) = child.try_wait().map_err(io)? {
        return Ok(Some(DriverExit::Exited(status)));
    }
    if expired {
        proc::terminate_tree(child)?;
        child.wait().map_err(io)?;
        return Ok(Some(DriverExit::Timeout));
    }
    Ok(None)
}

impl<L> Execution<'_, L> {
    pub(super) fn execute(&self, command: &mut Command) -> Res<std::io::Result<DriverExit>> {
        let started = (self.clock)();
        let mut child = match self.control.spawn(command)? {
            Ok(child) => child,
            Err(err) => return Ok(Err(err)),
        };
        loop {
            let expired = (self.clock)().saturating_duration_since(started) >= self.timeout;
            match self.control.poll(&mut child, expired) {
                Ok(Some(exit)) => return Ok(Ok(exit)),
                Ok(None) => thread::sleep(Duration::from_millis(10)),
                Err(err) => {
                    if proc::terminate_tree(&mut child).is_ok() || child.kill().is_ok() {
                        child.wait().map_err(io)?;
                    }
                    return Err(err);
                }
            }
        }
    }
}
