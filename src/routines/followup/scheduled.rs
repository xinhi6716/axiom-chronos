use super::*;
use crate::base::atomic_write;
use std::fs;

#[derive(Serialize, Deserialize)]
pub(super) struct MaintenanceRun {
    project: PathBuf,
    verify: PathBuf,
    pub(super) outcome: Option<Maintenance>,
}

fn link(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return true;
        }
    }
    metadata.is_symlink()
}

fn checked_dir(project: &Path, directory: &Path) -> Option<PathBuf> {
    if !relative(directory) {
        return None;
    }
    let mut current = project.to_owned();
    for component in directory.components() {
        current.push(component);
        let metadata = fs::symlink_metadata(&current).ok()?;
        if link(&metadata) || !metadata.is_dir() {
            return None;
        }
    }
    Some(current)
}

fn target(project: &Path, verify: &Path, proposed: &Path) -> Option<PathBuf> {
    if !relative(proposed) || !proposed.starts_with(verify) || proposed == verify {
        return None;
    }
    let parent = checked_dir(project, proposed.parent()?)?;
    let file = parent.join(proposed.file_name()?);
    match fs::symlink_metadata(&file) {
        Ok(metadata) if metadata.is_file() && !link(&metadata) => Some(file),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(file),
        _ => None,
    }
}

impl Run<'_> {
    pub fn begin_maintenance(&self, routine: &Routine, verify: &Path) -> Res<String> {
        if !routine.enabled || routine.id != "maintain-verify" {
            return Err(Failure::new(
                "invalid_routine",
                "maintenance is not enabled",
            ));
        }
        let project = routine
            .project_dir
            .canonicalize()
            .map_err(|e| Failure::new("invalid_project", e.to_string()))?;
        let missing = || {
            Failure::new(
                "missing_verify_skill",
                "a project-local verification skill directory is required",
            )
        };
        checked_dir(&project, verify).ok_or_else(missing)?;
        let skill_path = verify.join("SKILL.md");
        target(&project, verify, &skill_path)
            .filter(|p| p.is_file())
            .ok_or_else(missing)?;
        let text = self.work.skill("maintain-verification-skill")?;
        self.approve(
            "maintain-verify",
            "launch_wish",
            &format!("Review {}", verify.display()),
        )?;
        let handle = self.work.wish(
            routine,
            Mode::Review,
            &format!("{text}\n\nVerification scope: {}", verify.display()),
        )?;
        self.store.update_followup(|state| {
            if handle.trim().is_empty() || state.maintenance.contains_key(&handle) {
                return Err(Failure::new(
                    "invalid_handle",
                    "maintenance wish handle is empty or already registered",
                ));
            }
            state.maintenance.insert(
                handle.clone(),
                MaintenanceRun {
                    project,
                    verify: verify.into(),
                    outcome: None,
                },
            );
            Ok(())
        })?;
        Ok(handle)
    }

    pub fn maintain(
        &self,
        id: &str,
        project: &Path,
        verify: &Path,
        edits: &[(PathBuf, Vec<u8>)],
    ) -> Res<Maintenance> {
        let project = project
            .canonicalize()
            .map_err(|e| Failure::new("invalid_project", e.to_string()))?;
        let check = |state: &mut FollowupState| -> Res<()> {
            let run = state
                .maintenance
                .get(id)
                .filter(|r| r.project == project && r.verify == verify)
                .ok_or_else(|| {
                    Failure::new(
                        "wrong_scope",
                        "maintenance project or scope differs from the launched wish",
                    )
                })?;
            if run.outcome.is_some() {
                return Err(Failure::new(
                    "already_finished",
                    "maintenance result already recorded",
                ));
            }
            Ok(())
        };
        self.store.update_followup(check)?;
        let in_scope = edits
            .iter()
            .all(|(path, _)| target(&project, verify, path).is_some());
        if !edits.is_empty() && in_scope {
            let summary = edits
                .iter()
                .map(|(path, bytes)| format!("{} {}", path.display(), sha256_hex(bytes)))
                .collect::<Vec<_>>()
                .join("\n");
            self.approve(id, "update_verify_skill", &summary)?;
        }
        self.store.update_followup(|state| {
            check(state)?;
            state.maintenance.get_mut(id).unwrap().outcome = Some(Maintenance::Blocked);
            Ok(())
        })?;
        if !in_scope {
            return Ok(Maintenance::Blocked);
        }
        let mut changed = false;
        for (path, bytes) in edits {
            let file = target(&project, verify, path).ok_or_else(|| {
                Failure::new("wrong_scope", "verification path changed before write")
            })?;
            match fs::read(&file) {
                Ok(old) if old == *bytes => continue,
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(Failure::new("io", e.to_string())),
            }
            atomic_write(&file, bytes).map_err(|e| Failure::new("io", e.to_string()))?;
            changed = true;
        }
        let outcome = if changed {
            Maintenance::Changed
        } else {
            Maintenance::Clean
        };
        self.store.update_followup(|state| {
            state.maintenance.get_mut(id).unwrap().outcome = Some(outcome);
            Ok(outcome)
        })
    }

    pub fn distill(&self, slot: &str) -> Res<Ece> {
        if slot.trim().is_empty() {
            return Err(Failure::new(
                "invalid_slot",
                "distill requires a schedule slot",
            ));
        }
        self.approve(
            "laya-distill",
            "distill_without_apply",
            &format!("Compute calibration for schedule slot {slot}"),
        )?;
        self.store.update_followup(|state| {
            if state.distill.contains_key(slot) {
                return Err(Failure::new("slot_seen", "distill slot already used"));
            }
            state.distill.insert(slot.into(), None);
            Ok(())
        })?;
        let ece = self.work.distill(&["laya", "distill"])?;
        if [ece.before, ece.after]
            .into_iter()
            .flatten()
            .any(|v| !(0.0..=1.0).contains(&v))
        {
            return Err(Failure::new(
                "invalid_ece",
                "ECE must be in [0, 1] or unknown",
            ));
        }
        self.store.update_followup(|state| {
            state.distill.insert(slot.into(), Some(ece));
            Ok(ece)
        })
    }
}
