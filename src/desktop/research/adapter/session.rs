use super::*;
use engine::manifest::Located;
use std::sync::OnceLock;

pub(in crate::desktop::research) enum SessionCommand {
    Load(mpsc::Sender<dto::SessionPrefs>),
    #[cfg(test)]
    Save(dto::SessionPrefs),
    Update(Arc<Located>, SessionUpdate, UpdateReply),
}

type UpdateReply = Box<dyn FnOnce(Res<SessionPrefs>) + Send>;

pub(in crate::desktop::research) struct OpenWrites {
    queue: mpsc::Sender<SessionCommand>,
    outputs: Arc<Outputs>,
    state: Mutex<OpenWritesState>,
}

enum OpenWritesState {
    Indexing(Vec<SessionUpdate>),
    Ready(Arc<Located>),
    Closed,
}

impl OpenWrites {
    pub(super) fn new(queue: mpsc::Sender<SessionCommand>, outputs: Arc<Outputs>) -> Self {
        Self {
            queue,
            outputs,
            state: Mutex::new(OpenWritesState::Indexing(Vec::new())),
        }
    }

    pub(in crate::desktop::research) fn save(&self, change: SessionUpdate) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        match &mut *state {
            OpenWritesState::Indexing(pending) => pending.push(change),
            OpenWritesState::Ready(source) => {
                self.enqueue(source, change);
                // save runs on the UI thread, which may wake feeds parked on a quiet worker.
                self.outputs.activity.wake();
            }
            OpenWritesState::Closed => {}
        }
    }

    pub(super) fn complete(&self, source: Option<Arc<Located>>) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let OpenWritesState::Indexing(pending) = &mut *state else {
            return;
        };
        *state = if let Some(source) = source {
            for change in std::mem::take(pending) {
                self.enqueue(&source, change);
            }
            OpenWritesState::Ready(source)
        } else {
            OpenWritesState::Closed
        };
    }

    pub(in crate::desktop::research) fn layout_safe(&self, path: &Path) -> bool {
        let source = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let OpenWritesState::Ready(source) = &*state else {
                return false;
            };
            source.clone()
        };
        engine::export::home_is_separate_from_sources(&source, path)
            && path.parent().is_some_and(|parent| engine::export::home_is_separate_from_sources(&source, parent))
    }

    /// Counts the write until its report has run, so a parked feed still sees a failed save's notice.
    /// From the research worker (`complete`) the open command's own count is still running, so only `save`
    /// needs to wake parked feeds.
    fn enqueue(&self, source: &Arc<Located>, change: SessionUpdate) {
        let outputs = self.outputs.clone();
        let done = self.outputs.activity.begin();
        let report = Box::new(move |result: Res<SessionPrefs>| {
            if let Err(error) = result {
                outputs.preference_notices.replace(vec![error.message]);
            }
            drop(done);
        });
        if let Err(unsent) = self
            .queue
            .send(SessionCommand::Update(source.clone(), change, report))
        {
            self.outputs
                .preference_notices
                .replace(vec!["session writer stopped".into()]);
            drop(unsent);
        }
    }
}

pub(in crate::desktop::research) fn session_queue(home: &Path) -> mpsc::Sender<SessionCommand> {
    static QUEUES: OnceLock<Mutex<HashMap<PathBuf, mpsc::Sender<SessionCommand>>>> =
        OnceLock::new();
    let mut queues = QUEUES
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    queues
        .entry(home.to_path_buf())
        .or_insert_with(|| {
            let (tx, rx) = mpsc::channel();
            let home = home.to_path_buf();
            std::thread::spawn(move || {
                for command in rx {
                    match command {
                        SessionCommand::Update(source, change, reply) => {
                            reply(apply_update(&home, &source, change));
                        }
                        SessionCommand::Load(reply) => {
                            let _ = reply.send(display_prefs(&engine::session::load(&home)));
                        }
                        #[cfg(test)]
                        SessionCommand::Save(prefs) => {
                            engine::session::save(&home, &engine_prefs(&prefs)).unwrap();
                        }
                    }
                }
            });
            tx
        })
        .clone()
}

fn apply_update(home: &Path, source: &Located, change: SessionUpdate) -> Res<SessionPrefs> {
    let resolved_home = engine::export::separate_home(source, home)?;
    let mut prefs = engine::session::load_for_update(&resolved_home)?;
    match change {
        SessionUpdate::Remember(reference) => {
            engine::session::remember(&mut prefs, engine_ref(&reference))
        }
        SessionUpdate::Tab(id, tab) => prefs.views.entry(id).or_default().tab = tab,
        SessionUpdate::View(id, tab, view) => {
            prefs
                .views
                .entry(id)
                .or_default()
                .tabs
                .insert(tab, engine_view(&view));
        }
    }
    if engine::export::separate_home(source, home)? != resolved_home {
        return Err(Failure::new(
            "invalid_argument",
            "research home changed during save",
        ));
    }
    engine::session::save(&resolved_home, &prefs)?;
    Ok(prefs)
}

fn display_ref(r: &ResearchRef) -> dto::ResearchRef {
    dto::ResearchRef {
        root: r.root.clone(),
        store: r.store.clone(),
    }
}
fn engine_ref(r: &dto::ResearchRef) -> ResearchRef {
    ResearchRef {
        root: r.root.clone(),
        store: r.store.clone(),
    }
}
fn display_prefs(p: &SessionPrefs) -> dto::SessionPrefs {
    dto::SessionPrefs {
        last: p.last.as_ref().map(display_ref),
        recent: p.recent.iter().map(display_ref).collect(),
        views: p
            .views
            .iter()
            .map(|(id, v)| {
                (
                    id.clone(),
                    dto::ViewState {
                        tab: v.tab.clone(),
                        tabs: v
                            .tabs
                            .iter()
                            .map(|(k, v)| (k.clone(), display_view(v)))
                            .collect(),
                    },
                )
            })
            .collect(),
    }
}
fn engine_prefs(p: &dto::SessionPrefs) -> SessionPrefs {
    SessionPrefs {
        last: p.last.as_ref().map(engine_ref),
        recent: p.recent.iter().map(engine_ref).collect(),
        views: p
            .views
            .iter()
            .map(|(id, v)| {
                (
                    id.clone(),
                    engine::session::ViewState {
                        tab: v.tab.clone(),
                        tabs: v
                            .tabs
                            .iter()
                            .map(|(k, v)| (k.clone(), engine_view(v)))
                            .collect(),
                    },
                )
            })
            .collect(),
    }
}
pub(in crate::desktop::research) fn remember(p: &mut dto::SessionPrefs, r: dto::ResearchRef) {
    let mut engine = engine_prefs(p);
    engine::session::remember(&mut engine, engine_ref(&r));
    *p = display_prefs(&engine);
}

pub(in crate::desktop::research) enum SessionUpdate {
    Remember(dto::ResearchRef),
    Tab(String, String),
    View(String, String, dto::TabView),
}

pub(super) fn session_update(
    home: &Path,
    source: Arc<Located>,
    change: SessionUpdate,
) -> Res<SessionPrefs> {
    let (reply, response) = mpsc::channel();
    session_queue(home)
        .send(SessionCommand::Update(
            source,
            change,
            Box::new(move |result| {
                let _ = reply.send(result);
            }),
        ))
        .map_err(|_| Failure::new("session_save", "session writer stopped"))?;
    response.recv().map_err(|_| {
        Failure::new(
            "session_save",
            "session writer did not acknowledge the save",
        )
    })?
}
