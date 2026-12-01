use super::*;

pub(super) fn store_prefix(wish: &app::Wish) -> Option<String> {
    let name = wish
        .store
        .as_ref()?
        .file_name()?
        .to_string_lossy()
        .into_owned();
    Some(format!("{name}/"))
}

pub(super) fn stage_of(stage: &app::Stage) -> Stage {
    let name = STAGE_NAMES
        .iter()
        .find(|(key, _)| *key == stage.name)
        .map_or(stage.name, |(_, name)| name);
    let mut phase = match stage.status {
        app::Status::NotStarted => Phase::Waiting,
        app::Status::Running => Phase::Running,
        app::Status::Done => Phase::Done,
        app::Status::Failed => Phase::Failed,
        app::Status::Skipped => Phase::Skipped,
    };
    // A pass from before the units last changed says nothing about the code as it is now.
    if stage.name == "full_test"
        && phase == Phase::Done
        && stage
            .detail
            .as_deref()
            .is_some_and(|d| d.contains("stale:"))
    {
        phase = Phase::Waiting;
    }
    Stage {
        name: name.into(),
        phase,
        note: stage.detail.clone().map(Into::into),
    }
}

/// Stored state and the evidence behind it must agree before a unit is called verified.
fn unit_state(unit: &app::UnitView) -> UnitState {
    if unit.claim.is_some() {
        return UnitState::Running;
    }
    match unit.state.as_str() {
        "verified" if unit.derived == "verified" => UnitState::Verified,
        "verified" | "built" => UnitState::Built,
        "failed" | "accept-failed" | "review-failed" => UnitState::Failed,
        _ => UnitState::Pending,
    }
}

/// The GOAL field of a brief: the rest of its line, or the next line when that is empty.
pub(super) fn goal_line(text: &str) -> Option<String> {
    const OTHER_FIELDS: [&str; 3] = ["SCOPE", "VERIFY", "CONTEXT"];
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some(rest) = line.strip_prefix("GOAL") else {
            continue;
        };
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let rest = rest.trim();
        if !rest.is_empty() {
            return Some(rest.to_owned());
        }
        let next = lines.map(str::trim).find(|l| !l.is_empty())?;
        return (!OTHER_FIELDS.iter().any(|field| next.starts_with(field)))
            .then(|| next.to_owned());
    }
    None
}

fn read_start(path: &Path, bytes: u64) -> std::io::Result<String> {
    use std::io::Read;
    crate::base::listing::note_read();
    let mut text = Vec::new();
    std::fs::File::open(path)?.take(bytes).read_to_end(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

/// Each brief's title with the brief's stamp when it was read.
pub(super) type Titles = HashMap<PathBuf, (Option<crate::base::read_view::Stamp>, SharedString)>;

/// The title from the brief's GOAL, or the unit's id when the brief has none or is not there. It
/// is read again only when the store, read again, shows the brief changed; a brief that could
/// not be read is tried again next time (AM-2026-12-02-252).
fn unit_title(unit: &app::UnitView, titles: &mut Titles) -> SharedString {
    let Some(path) = &unit.brief else {
        return unit.id.clone().into();
    };
    if let Some((stamp, title)) = titles.get(path) {
        if *stamp == unit.brief_stamp {
            return title.clone();
        }
    }
    let goal = match read_start(path, TITLE_BYTES) {
        Ok(text) => goal_line(&text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(_) => return unit.id.clone().into(),
    };
    let title: SharedString = goal.map_or_else(|| unit.id.clone(), |goal| clipped(&goal, 200)).into();
    titles.insert(path.clone(), (unit.brief_stamp.clone(), title.clone()));
    title
}

fn contract_text(module: &app::ModuleView) -> Option<TextSource> {
    let mut parts = vec![];
    if !module.contract.trim().is_empty() {
        parts.push(module.contract.trim().to_owned());
    }
    if !module.paths.is_empty() {
        parts.push(format!("PATHS\n{}", module.paths.join("\n")));
    }
    if !module.accept_command.trim().is_empty() {
        parts.push(format!("ACCEPT\n{}", module.accept_command.trim()));
    }
    (!parts.is_empty()).then(|| TextSource::Inline(parts.join("\n\n").into()))
}

/// The reviewer's verdict file when the store showed one when it was read, else the review row.
fn review_text(wish: &app::Wish, unit: &app::UnitView) -> Option<TextSource> {
    let verdict = wish.store.as_ref().map(|store| {
        store
            .join("reports")
            .join(format!("{}.verdict.json", unit.id))
    });
    if let Some(path) = verdict.filter(|_| unit.review_verdict) {
        return Some(TextSource::Path(path));
    }
    let review = unit.review.as_ref()?;
    Some(TextSource::Inline(
        format!(
            "{}\nexit {}\n{}",
            review.command, review.exit_code, review.ts
        )
        .into(),
    ))
}

/// Modules and units, joined by index. A unit outside the module map gets a module named after
/// its track, because every screen expects a unit to belong to one.
pub(super) fn structure(
    wish: &app::Wish,
    titles: &mut Titles,
    warnings: &mut Vec<SharedString>,
) -> (Vec<Module>, Vec<Unit>) {
    let position = |id: &str| wish.modules.iter().position(|m| m.id == id);
    let mut modules: Vec<Module> = wish
        .modules
        .iter()
        .map(|module| Module {
            id: module.id.clone().into(),
            purpose: module.purpose.clone().into(),
            depends: module
                .depends
                .iter()
                .filter_map(|id| {
                    let found = position(id);
                    if found.is_none() {
                        warnings.push(
                            format!(
                                "Module {} depends on {id}, which is not in the map",
                                module.id
                            )
                            .into(),
                        );
                    }
                    found
                })
                .collect(),
            units: vec![],
            contract: contract_text(module),
        })
        .collect();
    let mut units = Vec::with_capacity(wish.units.len());
    for unit in &wish.units {
        let found = modules
            .iter()
            .position(|m| m.id.as_ref() == unit.track.as_str());
        let module = found.unwrap_or_else(|| {
            modules.push(Module {
                id: unit.track.clone().into(),
                purpose: unit.track.clone().into(),
                depends: vec![],
                units: vec![],
                contract: None,
            });
            modules.len() - 1
        });
        modules[module].units.push(units.len());
        units.push(Unit {
            id: unit.id.clone().into(),
            title: unit_title(unit, titles),
            module,
            state: unit_state(unit),
            raw_state: unit.state.clone().into(),
            attempts: unit.attempts as u32,
            files: UnitFiles {
                brief: unit.brief.clone().map(TextSource::Path),
                report: unit.report.clone().map(TextSource::Path),
                verify: unit.verify_output.clone().map(TextSource::Path),
                review: review_text(wish, unit),
            },
        });
    }
    (modules, units)
}

/// The plan's items as the checklist shows them. A module id the map does not hold is left out
/// rather than guessed at, and a plan with no items gives no goals at all.
pub(super) fn goal_items(goals: &[app::GoalView], modules: &[Module]) -> Vec<GoalItem> {
    goals
        .iter()
        .map(|goal| GoalItem {
            id: goal.id.clone().into(),
            title: goal.title.clone().into(),
            modules: goal
                .modules
                .iter()
                .filter_map(|id| modules.iter().position(|m| m.id.as_ref() == id.as_str()))
                .collect(),
        })
        .collect()
}

pub(super) fn need_of(attention: &app::Attention) -> Need {
    let kind = match attention.kind.as_str() {
        "interjection" => NeedKind::Interjection,
        "waiting" => NeedKind::Waiting,
        _ => NeedKind::Blocked,
    };
    let text = attention.note.trim();
    let (title, note) = match text.split_once('\n') {
        Some((first, rest)) => (first.trim(), rest.trim()),
        None if text.is_empty() => ("No note was left.", ""),
        None => (text, ""),
    };
    Need {
        kind,
        title: clipped(title, 120).into(),
        note: note.to_owned().into(),
    }
}

/// The status of a wish, and whether this app holds it. Only hosted wishes have a process to look
/// at; for the rest, an open goal is judged by how long it has been quiet.
pub(super) fn status_of(
    wish: &app::Wish,
    hosted: Option<HostedView<'_>>,
    now: SystemTime,
) -> (RunStatus, bool) {
    match wish.goal.status.as_str() {
        "done" => return (RunStatus::Done, hosted.is_some()),
        "waiting" => return (RunStatus::Waiting, hosted.is_some()),
        "active" => {}
        // "blocked", and anything a newer engine writes: it must not look finished or running.
        _ => return (RunStatus::Blocked, hosted.is_some()),
    }
    if let Some(view) = hosted {
        if view.running {
            let status = if view.limit_until.is_some() {
                RunStatus::LimitWait
            } else {
                RunStatus::Active
            };
            return (status, true);
        }
        let touched_since = match (&wish.last_activity, view.ended_at) {
            (Some(activity), Some(ended)) => activity.as_str() > ended,
            _ => false,
        };
        if !touched_since {
            return (RunStatus::Interrupted, true);
        }
    }
    (quiet_status(wish, now), false)
}

fn quiet_status(wish: &app::Wish, now: SystemTime) -> RunStatus {
    let last = wish.runs.last();
    let may_be_waiting = last.is_some_and(|run| {
        run.scan.as_ref().is_some_and(|scan| !scan.open.is_empty())
            || run.summary.as_ref().is_some_and(|summary| summary.is_error)
    });
    let limit = if may_be_waiting {
        LONG_QUIET_LIMIT
    } else {
        QUIET_LIMIT
    };
    let cutoff = app::iso(now.checked_sub(limit).unwrap_or(SystemTime::UNIX_EPOCH));
    match &wish.last_activity {
        Some(activity) if activity.as_str() < cutoff.as_str() => RunStatus::Interrupted,
        _ => RunStatus::Active,
    }
}
