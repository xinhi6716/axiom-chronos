use std::{ffi::OsString, sync::{Mutex, MutexGuard}};

pub(crate) struct CurlEnvGuard {
    previous: Option<OsString>,
    _lock: MutexGuard<'static, ()>,
}

impl CurlEnvGuard {
    pub(crate) fn hold_on(lock: &'static Mutex<()>) -> Self {
        let lock = lock.lock().unwrap_or_else(|e| e.into_inner());
        Self { previous: std::env::var_os("AXIOM_CURL_CMD"), _lock: lock }
    }

    pub(crate) fn replace(&mut self, value: Option<&std::ffi::OsStr>) {
        match value {
            Some(value) => std::env::set_var("AXIOM_CURL_CMD", value),
            None => std::env::remove_var("AXIOM_CURL_CMD"),
        }
    }
}

impl Drop for CurlEnvGuard {
    fn drop(&mut self) {
        match self.previous.take() {
            Some(value) => std::env::set_var("AXIOM_CURL_CMD", value),
            None => std::env::remove_var("AXIOM_CURL_CMD"),
        }
    }
}
