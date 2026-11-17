use crate::base::Res;
use serde_json::Value;
use std::path::Path;
use std::sync::Mutex;

pub trait DomainProgram: Send + Sync {
    fn id(&self) -> &'static str;
    fn gate(&self, store: &Path) -> Res<()>;
    fn tools(&self) -> Vec<String>;
    fn call(&self, tool: &str, args: &Value, store: &Path) -> Res<Value>;
}

static PROGRAMS: Mutex<Vec<std::sync::Arc<dyn DomainProgram>>> = Mutex::new(Vec::new());

pub fn install(p: std::sync::Arc<dyn DomainProgram>) {
    PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).push(p);
}

pub fn installed() -> Vec<std::sync::Arc<dyn DomainProgram>> {
    PROGRAMS.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
