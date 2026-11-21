use crate::base::{Failure, Res};
use crate::desktop::settings::{self, ColumnWidths};
use gpui_kit::{App, Global};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{mpsc::{self, Sender}, Arc, Mutex},
    time::Duration,
};

/// How long the writer waits after the last size change before it writes the file once.
const WRITE_DEBOUNCE_MS: u64 = 300;
const REPLY_POLL_MS: u64 = 10;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PanelSizes {
    pub version: u32,
    pub panels: BTreeMap<String, Vec<f32>>,
}
impl Default for PanelSizes {
    fn default() -> Self {
        Self {
            version: 1,
            panels: BTreeMap::new(),
        }
    }
}
pub(super) fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
}
fn valid_sizes(sizes: &[f32]) -> bool {
    !sizes.is_empty() && sizes.iter().all(|v| v.is_finite() && *v >= 0.)
}
pub fn load(home: &Path) -> PanelSizes {
    std::fs::read(home.join("desktop/layout.json"))
        .ok()
        .and_then(|data| serde_json::from_slice::<PanelSizes>(&data).ok())
        .filter(|s| {
            s.version == 1
                && s.panels
                    .iter()
                    .all(|(id, v)| valid_id(id) && valid_sizes(v))
        })
        .unwrap_or_default()
}
pub fn migrate_run_columns(store: &mut PanelSizes, widths: ColumnWidths) {
    if valid_sizes(&[widths.checklist, widths.details]) {
        store
            .panels
            .entry("run.columns".into())
            .or_insert_with(|| vec![widths.checklist, widths.details]);
    }
}
type LayoutResult = Result<(), Failure>;
type Reply = mpsc::Receiver<LayoutResult>;
type WriteGuard = Box<dyn FnOnce(&Path) -> LayoutResult + Send>;

struct Change {
    id: String,
    sizes: Vec<f32>,
    guard: Option<WriteGuard>,
    reply: Option<Sender<LayoutResult>>,
}

enum Message {
    Change(Change),
    Flush(Sender<LayoutResult>),
}

pub(crate) struct LayoutState {
    path: PathBuf,
    durable: Arc<Mutex<PanelSizes>>,
    previews: BTreeMap<String, Vec<f32>>,
    sender: Sender<Message>,
}
impl Global for LayoutState {}

pub(crate) fn init_state(home: &Path, legacy: Option<ColumnWidths>) -> LayoutState {
    let mut data = load(home);
    if let Some(widths) = legacy {
        migrate_run_columns(&mut data, widths);
    }
    let path = home.join("desktop/layout.json");
    let durable = Arc::new(Mutex::new(data));
    let sender = worker(home.to_path_buf(), path.clone(), durable.clone());
    LayoutState { path, durable, previews: BTreeMap::new(), sender }
}

fn queue(state: &LayoutState, change: Change) -> LayoutResult {
    if !valid_id(&change.id) || !valid_sizes(&change.sizes) {
        return Err(Failure::new("layout_input", "invalid layout id or panel widths"));
    }
    state.sender.send(Message::Change(change))
        .map_err(|_| Failure::new("layout_writer", "layout writer disconnected"))
}

fn remember_preview(state: &mut LayoutState, id: &str, sizes: Vec<f32>) -> LayoutResult {
    queue(state, Change { id: id.into(), sizes: sizes.clone(), guard: None, reply: None })?;
    state.previews.insert(id.into(), sizes);
    Ok(())
}

pub(crate) fn remember_state(state: &mut LayoutState, id: &str, sizes: Vec<f32>) -> bool {
    remember_preview(state, id, sizes).is_ok()
}

pub(super) fn remember_guarded_state(
    state: &mut LayoutState,
    id: &str,
    sizes: Vec<f32>,
    guard: impl FnOnce(&Path) -> LayoutResult + Send + 'static,
) -> Res<Reply> {
    let (reply, receive) = mpsc::channel();
    queue(state, Change { id: id.into(), sizes, guard: Some(Box::new(guard)), reply: Some(reply) })?;
    Ok(receive)
}

pub(crate) fn sizes_of(state: &LayoutState, id: &str) -> Option<Vec<f32>> {
    state.previews.get(id).cloned().or_else(|| state.durable.lock().unwrap().panels.get(id).cloned())
}

pub(crate) fn flush_state(state: &LayoutState) -> LayoutResult {
    let (reply, receive) = mpsc::channel();
    state.sender.send(Message::Flush(reply))
        .map_err(|_| Failure::new("layout_writer", "layout writer disconnected"))?;
    receive.recv().map_err(|_| Failure::new("layout_writer", "layout writer disconnected"))?
}

fn write_changes(
    home: &Path,
    path: &Path,
    durable: &Mutex<PanelSizes>,
    changes: &mut Vec<Change>,
) -> LayoutResult {
    let mut data = durable.lock().unwrap().clone();
    let mut replies = Vec::new();
    let mut rejected = None;
    for Change { id, sizes, guard, reply } in changes.drain(..) {
        if let Some(Err(error)) = guard.map(|verify| verify(path)) {
            if let Some(reply) = reply {
                let _ = reply.send(Err(error.clone()));
            }
            rejected.get_or_insert(error);
            continue;
        }
        data.panels.insert(id, sizes);
        replies.push(reply);
    }
    if replies.is_empty() {
        return rejected.map_or(Ok(()), Err);
    }
    let result = write(home, &data).map_err(|error| Failure::new("layout_write", format!("{}: {error}", path.display())));
    if result.is_ok() {
        *durable.lock().unwrap() = data;
    }
    for reply in replies.into_iter().flatten() {
        let _ = reply.send(result.clone());
    }
    result.and_then(|_| rejected.map_or(Ok(()), Err))
}

fn worker(home: PathBuf, path: PathBuf, durable: Arc<Mutex<PanelSizes>>) -> Sender<Message> {
    let (sender, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut pending = Vec::new();
        let mut last = Ok(());
        loop {
            let message = if pending.is_empty() {
                rx.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected)
            } else {
                rx.recv_timeout(Duration::from_millis(WRITE_DEBOUNCE_MS))
            };
            match message {
                Ok(Message::Change(change)) => pending.push(change),
                Ok(Message::Flush(reply)) => {
                    if !pending.is_empty() {
                        last = write_changes(&home, &path, &durable, &mut pending);
                    }
                    let _ = reply.send(last.clone());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    last = write_changes(&home, &path, &durable, &mut pending);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if !pending.is_empty() {
                        let _ = write_changes(&home, &path, &durable, &mut pending);
                    }
                    break;
                }
            }
        }
    });
    sender
}

fn write(home: &Path, data: &PanelSizes) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQUENCE: AtomicU64 = AtomicU64::new(0);
    let dir = home.join("desktop");
    std::fs::create_dir_all(&dir)?;
    let temp = dir.join(format!(
        ".layout.{}.{}.tmp",
        std::process::id(),
        SEQUENCE.fetch_add(1, Ordering::Relaxed)
    ));
    let result = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        serde_json::to_writer(&mut f, data)?;
        f.flush()?;
        drop(f);
        std::fs::rename(&temp, dir.join("layout.json"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}
/// Bind a layout store to a home directory before use. Existing legacy run widths are migrated in memory.
pub fn init(home: &Path, cx: &mut App) {
    let legacy = cx
        .try_global::<settings::Store>()
        .and_then(|s| s.settings.columns);
    cx.set_global(init_state(home, legacy));
}
#[track_caller]
pub fn remember(id: &'static str, sizes: Vec<f32>, cx: &mut App) -> LayoutResult {
    if !valid_id(id) || !valid_sizes(&sizes) {
        return Ok(());
    }
    if cx.try_global::<LayoutState>().is_none() {
        init(&crate::base::axiom_home()?, cx);
    }
    remember_preview(cx.global_mut::<LayoutState>(), id, sizes)
}

/// Queue a write authorized against the destination when the worker persists it.
pub fn remember_guarded(
    id: &str,
    sizes: Vec<f32>,
    guard: impl FnOnce(&Path) -> LayoutResult + Send + 'static,
    cx: &mut App,
) -> Res<Reply> {
    if cx.try_global::<LayoutState>().is_none() {
        init(&crate::base::axiom_home()?, cx);
    }
    remember_guarded_state(cx.global_mut::<LayoutState>(), id, sizes, guard)
}

pub(crate) fn output_path(cx: &App) -> Option<&Path> {
    cx.try_global::<LayoutState>().map(|state| state.path.as_path())
}

pub(crate) async fn write_result(reply: Reply, cx: &gpui_kit::AsyncApp) -> LayoutResult {
    loop {
        match reply.try_recv() {
            Ok(result) => return result,
            Err(mpsc::TryRecvError::Disconnected) => {
                return Err(Failure::new("layout_writer", "layout writer disconnected"));
            }
            Err(mpsc::TryRecvError::Empty) => {
                cx.background_executor().timer(Duration::from_millis(REPLY_POLL_MS)).await;
            }
        }
    }
}

pub fn sizes(id: &str, cx: &App) -> Option<Vec<f32>> {
    cx.try_global::<LayoutState>().and_then(|state| sizes_of(state, id))
}

pub(crate) fn durable_sizes(id: &str, cx: &App) -> Option<Vec<f32>> {
    cx.try_global::<LayoutState>().and_then(|state| state.durable.lock().unwrap().panels.get(id).cloned())
}

/// Wait for the background worker to finish its latest queued write.
pub fn flush(cx: &App) -> LayoutResult {
    cx.try_global::<LayoutState>().map_or(Ok(()), flush_state)
}
