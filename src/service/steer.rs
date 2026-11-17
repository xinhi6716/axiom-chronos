use super::protocol::{SteerMessage, SteerReply};
use crate::base::{Failure, Res};
use std::path::Path;

#[derive(Default)]
pub struct Steering;

impl Steering {
    pub fn handle(&mut self, _: &Path, _: Option<&str>, _: &SteerMessage) -> Res<SteerReply> {
        Err(Failure::new("not_implemented", "steering handler"))
    }
}

pub fn request(_: &Path, _: &SteerMessage) -> Res<SteerReply> {
    Err(Failure::new("not_implemented", "steering transport"))
}

pub fn command(cmd: &str, args: &[String]) -> i32 {
    let _ = args;
    eprintln!("axiom: not_implemented: {cmd}");
    2
}
