use super::{install, required};
use crate::base::{Failure, Res};
use serde_json::Value;
use std::{path::Path, sync::OnceLock};

pub struct Request<'a> {
    pub model: &'a str,
    pub prompt: &'a str,
    pub cwd: &'a Path,
    pub packet: &'a Path,
    pub schema: &'a Value,
}

pub struct Reply {
    pub output: Value,
    pub usage: Value,
}

pub enum Error {
    Failed(Failure),
    Refused {
        message: String,
        replacements: Vec<String>,
    },
}

impl From<Failure> for Error {
    fn from(error: Failure) -> Self {
        Self::Failed(error)
    }
}

pub trait ModelCall: Send + Sync {
    fn call(&self, request: &Request<'_>) -> Result<Reply, Error>;
}

static CALL: OnceLock<Box<dyn ModelCall>> = OnceLock::new();

pub(crate) fn install_adapter(adapter: Box<dyn ModelCall>) -> Res<()> {
    install(&CALL, "model_call", adapter)
}

pub fn call(request: &Request<'_>) -> Result<Reply, Error> {
    required(&CALL, "model_call")
        .map_err(Error::Failed)?
        .call(request)
}
