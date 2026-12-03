use super::{call_body, tool_result, write_result};
use crate::base::{self, Failure};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    io::Write,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Default)]
pub(super) struct Job {
    result: Mutex<Option<Value>>,
    ready: Condvar,
}

impl Job {
    pub(super) fn finish(&self, value: Value) {
        *self.result.lock().unwrap() = Some(value);
        self.ready.notify_all();
    }

    fn result(&self) -> Option<Value> {
        let result = self.result.lock().unwrap();
        let (result, _) = self
            .ready
            .wait_timeout_while(result, Duration::from_secs(60), |value| value.is_none())
            .unwrap();
        result.clone()
    }
}

pub(super) fn start(jobs: &mut HashMap<String, Arc<Job>>) -> (String, Arc<Job>) {
    let id = base::unique();
    let job = Arc::new(Job::default());
    jobs.insert(id.clone(), job.clone());
    (id, job)
}

pub(super) fn pending(id: &str) -> Value {
    tool_result(
        json!({
            "status": "running", "job_id": id,
            "message": "Call bridge_status with this job_id for the original result. If it is still running, query the same ID again."
        }),
        false,
    )
}

pub(super) fn query<W: Write + Send + 'static>(
    output: &Arc<Mutex<W>>,
    jobs: &HashMap<String, Arc<Job>>,
    request: Value,
    id: &str,
) -> JoinHandle<()> {
    let output = output.clone();
    let job = jobs.get(id).cloned();
    let id = id.to_owned();
    thread::spawn(move || {
        let result = match job {
            Some(job) => job.result().unwrap_or_else(|| pending(&id)),
            None => call_body(|| {
                Err(Failure::new(
                    "not_found",
                    "no job with that ID in this bridge session",
                ))
            }),
        };
        write_result(&output, request, result);
    })
}

pub(super) fn should_run_in_background(name: &str, args: &Value) -> bool {
    match name {
        "codex_run" | "run_on_linux" => true,
        "approval" => args["op"] == "execute",
        "council" => matches!(args["action"].as_str().unwrap_or("run"), "run" | "program"),
        "orch" => {
            let Some(args) = args["args"].as_array() else {
                return false;
            };
            let mut args = args
                .iter()
                .filter_map(Value::as_str)
                .filter(|arg| *arg != "--json" && *arg != "--force");
            match args.next() {
                Some("accept" | "fulltest" | "selfcheck" | "verify") => true,
                Some("setup") => args.next() == Some("start"),
                Some("supervise") => args.next() == Some("run"),
                _ => false,
            }
        }
        _ => false,
    }
}

pub(super) fn describe(list: &mut Value) {
    for tool in list.as_array_mut().unwrap() {
        let name = tool["name"].as_str().unwrap();
        if name == "bridge_status" {
            tool["description"] = json!("Get a background bridge call's result by job_id, waiting up to 60 seconds. Query again while status is running. Omit job_id for the Codex and app-server status.");
            tool["inputSchema"]["properties"]["job_id"] = json!({"type": "string"});
        } else if matches!(
            name,
            "codex_run" | "orch" | "run_on_linux" | "council" | "approval"
        ) {
            let description = tool["description"].as_str().unwrap();
            tool["description"] = json!(format!("{description} If status is running, call bridge_status with job_id until it returns the original result."));
        }
    }
}
