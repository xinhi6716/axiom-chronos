use serde_json::Value;
use std::collections::{HashMap, HashSet};

type Run = (String, Option<String>);

#[derive(Default)]
pub struct BackgroundTasks {
    open: HashMap<Run, bool>,
    seen: HashSet<Run>,
    tools: HashMap<String, Option<String>>,
    progressed: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum TaskChange {
    Started(String),
    Finished { id: String, status: String },
}

impl BackgroundTasks {
    pub fn observe(&mut self, event: &Value) -> Option<TaskChange> {
        self.observe_tools(event);
        if event["type"] != "system" {
            return None;
        }
        let id = event["task_id"].as_str()?;
        let call = event["tool_use_id"].as_str();
        let run = (id.to_owned(), call.map(str::to_owned));
        match event["subtype"].as_str()? {
            "task_started" => {
                let background = event["is_backgrounded"].as_bool()?;
                // Claude reuses the agent id when resuming it, with a new tool use id.
                if !self.seen.insert(run.clone()) {
                    return None;
                }
                self.open.insert(run, background);
                self.progressed = true;
                background.then(|| TaskChange::Started(id.to_owned()))
            }
            "task_notification" => {
                let status = event["status"].as_str()?;
                let key = if self.open.contains_key(&run) || call.is_some() {
                    run
                } else {
                    let mut matching = self.open.keys().filter(|(task, _)| task == id);
                    let key = matching.next()?;
                    if matching.next().is_some() {
                        return None;
                    }
                    key.clone()
                };
                let background = self.open.remove(&key)?;
                if let Some(parent) = key.1 {
                    self.tools
                        .retain(|_, owner| owner.as_deref() != Some(parent.as_str()));
                }
                self.progressed = true;
                background.then(|| TaskChange::Finished {
                    id: id.to_owned(),
                    status: status.to_owned(),
                })
            }
            _ => None,
        }
    }

    fn observe_tools(&mut self, event: &Value) {
        let Some(blocks) = event["message"]["content"].as_array() else {
            return;
        };
        for block in blocks {
            if event["type"] == "assistant" && block["type"] == "tool_use" {
                let Some(id) = block["id"].as_str().filter(|id| !id.is_empty()) else {
                    continue;
                };
                let name = block["name"]
                    .as_str()
                    .and_then(|name| name.strip_prefix(super::BRIDGE));
                let args = block["input"]["args"].as_array();
                let orch = args.is_some_and(|args| {
                    let offset = usize::from(args.first().is_some_and(|arg| arg == "--json"));
                    match args.get(offset).and_then(Value::as_str) {
                        Some("verify" | "accept" | "fulltest" | "selfcheck") => true,
                        Some("setup") => args.get(offset + 1).is_some_and(|arg| arg == "start"),
                        _ => false,
                    }
                });
                let bridge_query = name == Some("bridge_status") && block["input"]["job_id"].is_string();
                if name == Some("codex_run") || (name == Some("orch") && orch) || bridge_query {
                    let parent = event["parent_tool_use_id"].as_str().map(str::to_owned);
                    self.tools.insert(id.to_owned(), parent);
                }
            } else if event["type"] == "user" && block["type"] == "tool_result" {
                if let Some(id) = block["tool_use_id"].as_str() {
                    self.tools.retain(|call, parent| call != id && parent.as_deref() != Some(id));
                }
            }
        }
    }

    pub fn open(&self) -> usize {
        self.open.values().filter(|&&background| background).count()
    }

    pub(super) fn busy(&mut self) -> bool {
        let live = !self.open.is_empty() || !self.tools.is_empty();
        self.progressed |= live;
        live
    }

    pub(super) fn take_progress(&mut self) -> bool {
        std::mem::take(&mut self.progressed)
    }
}
