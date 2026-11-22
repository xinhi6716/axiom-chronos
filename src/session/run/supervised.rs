use super::{base, drive, failure, goal, orch, spawn, Config, Launch, Path, PathBuf, Res, CONTINUE_TAG};
use crate::session::launch::{register_worktree, worktree_owner, worktree_root};
use crate::storage::worktree;
use orch::hooks::{RealSupervisor, SupervisorCtl};
use serde_json::json;

pub(crate) struct HostedSupervisor {
    pub(crate) id: String,
    home: PathBuf,
    store: PathBuf,
}

impl HostedSupervisor {
    pub(super) fn new(home: PathBuf, id: String, store: PathBuf) -> Self {
        Self { id, home, store }
    }

    pub(crate) fn steer(&self, text: &str) -> Res<()> {
        steer(&self.home, &self.id, &self.store, text)
    }

    pub(crate) fn running(&self) -> Res<bool> {
        Ok(RealSupervisor.status(&self.store)?["running"] == true)
    }

    pub(crate) fn stop(&self) -> Res<()> {
        RealSupervisor.stop(&self.store)
    }

    pub(crate) fn interrupt(&self) -> Res<()> {
        goal::interrupt(&self.home, &self.id, "interrupted by the user")?;
        Ok(())
    }
}

fn steer(home: &Path, id: &str, store: &Path, text: &str) -> Res<()> {
    if let Some((interjection, _)) = crate::engine::interjections::submit(home, id, text)? {
        orch::events::append_event(store, "core_decision_pending", None, None, json!({
            "id": format!("steer-{interjection}"), "message": text
        }))?;
    }
    Ok(())
}

pub(super) fn start(
    config: &Config,
    text: &str,
    project: &Path,
    resume: Option<&str>,
    launch: &Launch,
) -> Res<Option<(String, PathBuf)>> {
    let home = &config.home;
    let (id, store) = if let Some(id) = resume {
        let Some(store) = drive::task_store(home, id)? else {
            return Ok(None);
        };
        if orch::worktrees::land_policy(&store)?.is_none() || worktree::common_dir(project)?.is_none() {
            return Ok(None);
        }
        if !text.starts_with(CONTINUE_TAG) {
            steer(home, id, &store, text)?;
        }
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
    let init = orch::run(&store, &["init".into()], false, false);
    if init.exit_code != 0 {
        return Err(base::Failure::new("wish_store", init.stderr));
    }
    RealSupervisor.start_configured(&store, project, &config.bin)?;
    Ok(Some((id, store)))
}
