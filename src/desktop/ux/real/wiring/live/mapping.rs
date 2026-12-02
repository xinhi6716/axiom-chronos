use super::*;

use super::{run_usage::*, structure::*};
use std::time::UNIX_EPOCH;

/// Each unit brief's title, kept with the brief's stamp as the store showed it when last read
/// (AM-2026-12-02-252).
#[derive(Default)]
pub(super) struct Titles(HashMap<PathBuf, (Option<crate::base::read_view::Stamp>, SharedString)>);

impl Titles {
    /// The title kept for the brief at `path` while the store shows it with `stamp`; otherwise
    /// `title` makes one from the start of the brief, given `None` when the brief is not there,
    /// and it is kept. A brief that could not be read gives `None` and is tried again next time.
    pub(super) fn of(
        &mut self,
        path: &Path,
        stamp: &Option<crate::base::read_view::Stamp>,
        title: impl FnOnce(Option<&str>) -> SharedString,
    ) -> Option<SharedString> {
        if let Some((kept, title)) = self.0.get(path) {
            if kept == stamp {
                return Some(title.clone());
            }
        }
        let text = match read_start(path, TITLE_BYTES) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return None,
        };
        let title = title(text.as_deref());
        self.0.insert(path.to_path_buf(), (stamp.clone(), title.clone()));
        Some(title)
    }
}

fn read_start(path: &Path, bytes: u64) -> std::io::Result<String> {
    use std::io::Read;
    crate::base::listing::note_read();
    let mut text = Vec::new();
    std::fs::File::open(path)?.take(bytes).read_to_end(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}

pub(super) fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
        .min(i64::MAX as u64) as i64
}

pub(super) fn map_check(check: doctor::Check) -> Check {
    Check {
        name: check.label.into(),
        status: if check.ok {
            CheckStatus::Ok
        } else if check.required {
            CheckStatus::Fail
        } else {
            CheckStatus::Warn
        },
        detail: check.detail.into(),
    }
}

pub(super) fn read_memory(home: &Path) -> Res<Vec<MemoryEntry>> {
    // Opening creates the database, and looking must not.
    if !home.join("memory").join("memory.db").is_file() {
        return Ok(vec![]);
    }
    let listed = Memory::open(home)?.list(None, MEMORY_SHOWN)?;
    let ids: Vec<_> = listed["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["id"].as_i64())
        .collect();
    let graph: BTreeMap<i64, _> = crate::graph::desktop::memory_refs(home, &ids)
        .into_iter()
        .map(|(id, read)| (id, super::graph_view(read)))
        .collect();
    let text = |entry: &Value, key: &str| -> SharedString {
        entry[key].as_str().unwrap_or("").to_owned().into()
    };
    Ok(listed["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            Some(MemoryEntry {
                id: entry["id"].as_i64()?,
                project: text(entry, "project"),
                title: text(entry, "title"),
                body: text(entry, "body"),
                // `null` means the project is gone, so nothing is known to have changed.
                stale: entry["stale"].as_bool() == Some(true),
                wish: clean_wish(entry["wish"].as_str().unwrap_or("")).into(),
                confirmed: entry["confirmed"]
                    .as_f64()
                    .map(confirmed_text)
                    .unwrap_or_default()
                    .into(),
                corrected: entry["corrected"].as_f64().is_some(),
                graph: graph.get(&entry["id"].as_i64()?).cloned(),
            })
        })
        .collect())
}

/// "Nov 3, 05:15" for a unix time in seconds, or nothing when the time is not a plausible one.
pub(super) fn confirmed_text(unix: f64) -> String {
    if unix.is_finite() && unix > 0.0 {
        started_text(&stamp_of(unix as i64))
    } else {
        String::new()
    }
}

/// What `map_wish` needs besides the wish itself.
pub(super) struct Sources<'a> {
    pub(super) needs: &'a [app::Attention],
    pub(super) warnings: &'a [String],
    pub(super) hosted: Option<HostedView<'a>>,
    pub(super) ledger: Option<&'a Ledger>,
    pub(super) now: SystemTime,
    /// `map_wish` leaves here when the run's status next turns with the clock alone.
    pub(super) turns: std::cell::Cell<Option<SystemTime>>,
}

pub(super) fn clipped(text: &str, max_chars: usize) -> String {
    match text.char_indices().nth(max_chars) {
        Some((end, _)) => format!("{}…", text[..end].trim_end()),
        None => text.to_owned(),
    }
}

pub(super) fn stamp_of(unix: i64) -> String {
    crate::desktop::model::facade::usage::log_stamp(unix, crate::base::clock::local_offset_secs(unix))
}

/// `HH:MM` local time.
pub(super) fn clock_of(unix: i64) -> String {
    let stamp = stamp_of(unix);
    match (stamp.get(9..11), stamp.get(11..13)) {
        (Some(hours), Some(minutes)) => format!("{hours}:{minutes}"),
        _ => "—".into(),
    }
}

/// "Nov 3, 05:15" from a `YYYYMMDD-HHMMSS` stamp, or nothing when it cannot be read.
pub(super) fn started_text(stamp: &str) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let month = stamp
        .get(4..6)
        .and_then(|m| m.parse::<usize>().ok())
        .and_then(|m| MONTHS.get(m.checked_sub(1)?));
    let day = stamp.get(6..8).and_then(|d| d.parse::<u32>().ok());
    match (month, day, stamp.get(9..11), stamp.get(11..13)) {
        (Some(month), Some(day), Some(hours), Some(minutes)) => {
            format!("{month} {day}, {hours}:{minutes}")
        }
        _ => String::new(),
    }
}

pub(super) fn note_of(warning: &Warning) -> Note {
    match warning {
        Warning::ContextHigh {
            agent_type,
            model,
            peak_context,
            ..
        } => Note::ContextHigh {
            agent: agent_type.clone(),
            model: model.clone(),
            peak: *peak_context,
        },
        Warning::CacheRewritesAfterGap {
            agent_type,
            count,
            tokens,
            usd,
            ..
        } => Note::CacheRewrites {
            agent: agent_type.clone(),
            count: *count,
            tokens: *tokens,
            usd: *usd,
        },
        Warning::LargeFileRead {
            agent_type,
            path,
            reads,
            largest_bytes,
            ..
        } => Note::FileReads {
            agent: agent_type.clone(),
            path: path.clone(),
            reads: *reads,
            largest: *largest_bytes,
        },
        Warning::CopiedHistoryNotSeparable { file, zeroed_calls } => Note::CopiedHistory {
            file: file.clone(),
            calls: *zeroed_calls,
        },
    }
}

pub(super) fn map_wish(
    wish: &app::Wish,
    sources: &Sources<'_>,
    titles: &mut Titles,
) -> Run {
    crate::base::listing::note_work("run composed");
    let (status, hosted) = status_of(wish, sources.hosted, sources.now);
    // An active run with no process of this app behind it turns interrupted once it has been quiet
    // for its limit, with no new data: the engine composes again then, and not on every tick
    // (AM-2026-12-02-256 (3)). Its status only ever turns once, so the first whole second is found
    // by halving.
    let turned = |after: u64| status_of(wish, sources.hosted, sources.now + Duration::from_secs(after)).0 != status;
    let horizon = LONG_QUIET_LIMIT.as_secs();
    if status == RunStatus::Active && turned(horizon) {
        let (mut same, mut turns) = (0, horizon);
        while turns - same > 1 {
            let mid = same + (turns - same) / 2;
            if turned(mid) {
                turns = mid;
            } else {
                same = mid;
            }
        }
        sources.turns.set(Some(sources.now + Duration::from_secs(turns)));
    }
    let mut warnings: Vec<SharedString> = vec![];
    if let Some(prefix) = store_prefix(wish) {
        warnings.extend(
            sources
                .warnings
                .iter()
                .filter(|w| w.starts_with(&prefix))
                .map(|w| w.clone().into()),
        );
    }
    let notes = sources
        .ledger
        .map(|ledger| group_notes(ledger.warnings.iter().map(note_of)))
        .unwrap_or_default();
    let lang = crate::desktop::i18n::data_lang();
    warnings.extend(notes.iter().map(|note| SharedString::from(note.text(lang))));
    let (modules, units) = structure(wish, titles, &mut warnings);
    let goals = goal_items(&wish.goals, &modules);
    let mut stages: Vec<Stage> = wish.stages.iter().map(stage_of).collect();
    if let Some(until) = sources
        .hosted
        .and_then(|h| h.limit_until)
        .filter(|_| status == RunStatus::LimitWait)
    {
        if let Some(stage) = stages.iter_mut().find(|s| s.phase == Phase::Running) {
            stage.note = Some(format!("Continues at {}", clock_of(until)).into());
        }
    }
    let mut needs: Vec<Need> = sources
        .needs
        .iter()
        .filter(|a| a.session == wish.session)
        .map(need_of)
        .collect();
    if status == RunStatus::Interrupted {
        needs.push(Need {
            kind: NeedKind::Blocked,
            title: "The session stopped without closing its goal".into(),
            note: "Its process is gone but the wish is still open. Resume to continue.".into(),
        });
    }
    let started_unix = wish.runs.iter().filter_map(|r| r.started_unix).min();
    let first_stamp = wish.runs.iter().filter_map(|r| r.started.as_deref()).min();
    // A live run's time runs on with the clock: the screen that draws it reads it from its start
    // (`Run::elapsed_at`), so a minute passing changes nothing the engine sends.
    let end = if matches!(status, RunStatus::Active | RunStatus::LimitWait) {
        None
    } else {
        wish.runs.iter().filter_map(|r| r.modified_unix).max()
    };
    let elapsed = started_unix
        .zip(end)
        .map(|(start, end)| elapsed_text(end.saturating_sub(start.max(0) as u64)));
    let cwd = wish.goal.cwd.as_deref().map(PathBuf::from);
    let project = wish
        .goal
        .project
        .clone()
        .or_else(|| {
            cwd.as_deref()
                .and_then(Path::file_name)
                .map(|n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    let report = wish
        .runs
        .last()
        .and_then(|r| r.summary.as_ref())
        .filter(|s| !s.is_error)
        .and_then(|s| s.result.as_deref())
        .filter(|text| !text.trim().is_empty())
        .map(|text| TextSource::Inline(text.to_owned().into()));
    Run {
        session: wish.session.clone().into(),
        project: project.into(),
        cwd,
        wish: app::unmarked(&clean_wish(&wish.goal.wish))
            .to_owned()
            .into(),
        status,
        hosted,
        started: first_stamp.map(started_text).unwrap_or_default().into(),
        started_at: started_unix.and_then(|s| u64::try_from(s).ok()),
        stages,
        goals,
        modules,
        units,
        usage: usage_of(wish, sources.ledger),
        needs,
        log: sources.hosted.map(|h| h.log.to_vec()).unwrap_or_default(),
        decisions: wish
            .decisions
            .iter()
            .filter_map(|d| plain_line(d))
            .map(SharedString::from)
            .collect(),
        report,
        elapsed,
        warnings,
        notes,
    }
}

/// A run with no goal on disk yet: only what the app itself knows, and every figure unknown.
pub(super) fn early_run(key: &str, entry: &Hosted) -> Run {
    Run {
        session: key.to_owned().into(),
        project: entry
            .cwd
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
            .into(),
        cwd: Some(entry.cwd.clone()).filter(|cwd| !cwd.as_os_str().is_empty()),
        wish: clean_wish(&entry.text).into(),
        status: if entry.limit_until.is_some() {
            RunStatus::LimitWait
        } else if !entry.running || entry.ended_at.is_some() {
            RunStatus::Interrupted
        } else {
            RunStatus::Active
        },
        hosted: true,
        started: started_text(&stamp_of(entry.started as i64)).into(),
        started_at: Some(entry.started),
        stages: STAGE_NAMES
            .iter()
            .map(|(_, name)| Stage {
                name: (*name).into(),
                phase: Phase::Waiting,
                note: None,
            })
            .collect(),
        goals: vec![],
        modules: vec![],
        units: vec![],
        usage: Usage::default(),
        needs: vec![],
        log: entry.log.clone(),
        decisions: vec![],
        report: None,
        elapsed: None,
        warnings: vec![],
        notes: vec![],
    }
}
