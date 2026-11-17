use crate::base::{Failure, Res};

pub struct UnitAttrs {
    pub risk: Vec<String>,
    pub area: Option<String>,
    pub scope: Vec<String>,
    pub mode: String,
    pub role: String,
    pub unattended: bool,
}

pub struct Selected {
    pub skill: String,
    pub lanes: Vec<String>,
    pub text: String,
}

pub fn skill(name: &str) -> Res<String> {
    Err(Failure::new(
        "unknown_skill",
        format!("unknown skill: {name}"),
    ))
}

pub fn role(name: &str) -> Res<String> {
    Err(Failure::new(
        "unknown_role",
        format!("unknown role: {name}"),
    ))
}

pub fn select(a: &UnitAttrs) -> Vec<Selected> {
    let _ = a;
    vec![]
}

pub fn principle_ids() -> Vec<String> {
    vec![]
}

pub fn resolve_principles(text: &str) -> Vec<String> {
    let _ = text;
    vec![]
}

pub fn help_command(args: &[String]) -> i32 {
    let _ = args;
    eprintln!("axiom: not_implemented: help");
    2
}

pub fn sharpen_command(args: &[String]) -> i32 {
    let _ = args;
    eprintln!("axiom: not_implemented: sharpen");
    2
}
