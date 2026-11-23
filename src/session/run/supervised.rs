use super::{base, drive, failure, goal, orch, spawn, Config, Launch, Path, PathBuf, Res, CONTINUE_TAG};
use crate::session::launch::{register_worktree, worktree_owner, worktree_root};
use crate::storage::worktree;
use orch::hooks::{RealSupervisor, SupervisorCtl};
use serde_json::json;
use std::sync::Mutex;

pub(crate) struct HostedSupervisor {
    pub(crate) id: String,
    home: PathBuf,
    bin: PathBuf,
    store: Mutex<PathBuf>,
}

impl HostedSupervisor {
    pub(super) fn new(config: &Config, id: String, store: PathBuf) -> Self {
        Self { id, home: config.home.clone(), bin: config.bin.clone(), store: Mutex::new(store) }
    }

    pub(crate) fn steer(&self, text: &str) -> Res<()> {
        let store = self.store.lock().unwrap_or_else(|error| error.into_inner());
        steer(&self.home, &self.id, &store, text, true)
    }

    pub(crate) fn poll(&self, stopping: bool) -> Res<(bool, bool)> {
        let mut store = self.store.lock().unwrap_or_else(|error| error.into_inner());
        let next = goal::committed_switch(&self.home, &self.id, &store)?;
        let status = RealSupervisor.status(&store)?;
        if (stopping || next.is_some()) && status["stopped"] != true {
            RealSupervisor.stop(&store)?;
        }
        if status["running"] == true {
            return Ok((true, false));
        }
        if let Some(next) = next {
            let next_store = orch::store_for_goal(&self.home, &next)?;
            if !stopping {
                let checkout = next.cwd.as_deref().map(Path::new)
                    .ok_or_else(|| failure("new_task has no project directory"))?;
                prepare_store(&next_store, true)?;
                RealSupervisor.start_configured(&next_store, checkout, &self.bin)?;
            }
            *store = next_store;
            if !stopping {
                return Ok((true, true));
            }
        }
        if stopping {
            goal::interrupt_supervised(&self.home, &self.id, "interrupted by the user")?;
        }
        Ok((false, false))
    }
}

fn steer(home: &Path, id: &str, store: &Path, text: &str, hosted: bool) -> Res<()> {
    if let Some((interjection, _)) = crate::engine::interjections::submit_from(home, id, text, Some(store))? {
        let mut ticket = json!({
            "id": format!("steer-{interjection}"), "message": text
        });
        if hosted {
            ticket["session"] = json!(id);
            ticket["interjection"] = json!(interjection);
        }
        orch::events::append_event(store, "core_decision_pending", None, None, ticket)?;
    }
    Ok(())
}

pub(super) fn start(
    config: &Config,
    text: &str,
    project: &Path,
    resume: Option<&str>,
    launch: &Launch,
    hosted: bool,
) -> Res<Option<(String, PathBuf)>> {
    let home = &config.home;
    let (id, store) = if let Some(id) = resume {
        let Some(store) = resume_store(home, id, project)? else {
            return Ok(None);
        };
        (id.to_owned(), store)
    } else {
        let Some(land) = goal::wish_land(text.trim(), launch.land) else {
            return Ok(None);
        };
        if worktree::common_dir(project)?.is_none() {
            return Ok(None);
        }
        let cwd = project.to_str().ok_or_else(|| failure("project path is not UTF-8"))?;
        let id = spawn::fresh_session_id();
        let g = goal::open_with_land(home, &id, text.trim(), Some(cwd), Some(land))?;
        if let Some(need) = launch.need_bytes {
            goal::record_need(home, &id, need)?;
        }
        if let Some(root) = worktree_root(project)? {
            register_worktree(home, root, &worktree_owner(Some(&g)))?;
        }
        (id, orch::store_for_goal(home, &g)?)
    };
    prepare_store(&store, hosted)?;
    if resume.is_some() && !text.starts_with(CONTINUE_TAG) {
        steer(home, &id, &store, text, hosted)?;
    }
    RealSupervisor.start_configured(&store, project, &config.bin)?;
    Ok(Some((id, store)))
}

pub(super) fn resume_store(home: &Path, id: &str, project: &Path) -> Res<Option<PathBuf>> {
    let Some(store) = drive::task_store(home, id)? else {
        return Ok(None);
    };
    if orch::worktrees::land_policy(&store)?.is_none() || worktree::common_dir(project)?.is_none() {
        return Ok(None);
    }
    Ok(Some(store))
}

fn prepare_store(store: &Path, hosted: bool) -> Res<()> {
    let init = orch::run(store, &["init".into()], false, false);
    if init.exit_code != 0 {
        return Err(base::Failure::new("wish_store", init.stderr));
    }
    if hosted {
        request_plan(store)?;
    }
    Ok(())
}

fn request_plan(store: &Path) -> Res<()> {
    let _lock = orch::lock_store(store)?;
    for artifact in ["astra/plan-final.md", "modules.md"] {
        if store.join(artifact).try_exists().map_err(failure)? {
            return Ok(());
        }
    }
    let id = "plan/start";
    let result = orch::events::append_if(store, "core_decision_pending", None, None, json!({
        "id": id, "phase": "plan", "message": "Produce the ruled plan for this wish. Return action plan and the complete plan."
    }), |rows| {
        if rows.iter().any(|row| row.kind == "core_decision_pending" && row.data["id"] == id) {
            return Err(base::Failure::new("already_pending", "startup plan was requested"));
        }
        Ok(())
    });
    match result {
        Ok(_) => Ok(()),
        Err(error) if error.kind == "already_pending" => Ok(()),
        Err(error) => Err(error),
    }
}
