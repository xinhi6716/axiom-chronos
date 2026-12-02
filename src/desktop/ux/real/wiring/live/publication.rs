use super::*;
use std::collections::BTreeSet;

/// The wishes whose shown parts are to be made again, or all of them.
#[derive(Default)]
pub(super) struct Stale {
    all: bool,
    sessions: BTreeSet<String>,
}

impl Stale {
    pub(super) fn all(&mut self) {
        self.all = true;
        self.sessions.clear();
    }

    pub(super) fn mark(&mut self, session: &str) {
        if !self.all {
            self.sessions.insert(session.to_owned());
        }
    }

    pub(super) fn has(&self, session: &str) -> bool {
        self.all || self.sessions.contains(session)
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.all && self.sessions.is_empty()
    }

    pub(super) fn is_all(&self) -> bool {
        self.all
    }

    /// The wishes marked, short of all of them.
    pub(super) fn sessions(&self) -> impl Iterator<Item = &str> {
        self.sessions.iter().map(String::as_str)
    }
}

/// What a tick on which nothing on disk changed still has to do, and what it reuses from the last
/// compose: a wish's run and its feed row are made again only when something they show may have
/// changed (AM-2026-12-02-256 (3)).
#[derive(Default)]
pub(super) struct Due {
    /// A run's status turns with the clock alone at this time: compose again.
    pub(super) compose: Option<SystemTime>,
    /// The runs to compose again.
    pub(super) runs: Stale,
    /// The feed rows to make again.
    pub(super) rows: Stale,
    /// The models the runs themselves were using when last composed.
    pub(super) models: Vec<RunningModel>,
    /// Each wish's run as last composed, with when its status next turns with the clock alone.
    composed: HashMap<String, (Run, Option<SystemTime>)>,
    /// The runs started here with no goal yet, as last composed.
    early: Vec<Run>,
    /// What every run was last composed with: the warnings, and the language of the data.
    warnings: Vec<String>,
    lang: Option<crate::desktop::i18n::Lang>,
    /// The runs composed since the last publish that read differently, by session: only these are
    /// sent (AM-2026-12-02-258 (2)).
    fresh: BTreeSet<String>,
    /// The screen's copy of every run is replaced at the next publish, not merged: a message the
    /// screen logged before the engine refused it leaves the log though no run reads differently.
    resend: bool,
    /// Each store's modules as the graph had them, read since memory.db, which holds the graph,
    /// last changed; `None` until read again after it changed.
    graph: Option<HashMap<PathBuf, BTreeMap<String, GraphRef>>>,
    /// The warnings last reported, and whether there were no wishes then.
    reported: Option<(Vec<String>, bool)>,
}

impl Due {
    /// The run of `session` as last composed: one started here with no goal yet, or a wish's.
    fn run(&self, session: &str) -> Option<&Run> {
        self.early.iter().find(|run| run.session.as_ref() == session).or_else(|| self.composed.get(session).map(|(run, _)| run))
    }

    pub(super) fn compose_by(&self, now: SystemTime) -> bool {
        self.compose.is_some_and(|at| at <= now)
    }

    /// Every run and every feed row is made again.
    pub(super) fn all(&mut self) {
        self.runs.all();
        self.rows.all();
    }

    /// The wish of `session` shows something new: its run and its row are made again.
    pub(super) fn mark(&mut self, session: &str) {
        self.runs.mark(session);
        self.rows.mark(session);
    }

    /// What a poll built again is shown again: every wish when it read the whole home, or else
    /// the `sessions` it built. When memory.db may have changed, the graph it holds is read again
    /// (AM-2026-12-02-257 (2)).
    pub(super) fn refreshed<'a>(&mut self, whole: bool, memory: bool, sessions: impl Iterator<Item = &'a str>) {
        if whole {
            self.all();
        }
        if memory {
            self.graph = None;
        }
        sessions.for_each(|session| self.mark(session));
    }

    /// Whether the language of the data changed since the runs were last composed.
    pub(super) fn language_changed(&self) -> bool {
        self.lang != Some(crate::desktop::i18n::data_lang())
    }

    /// Every run is sent at the next publish, in order, to replace the screen's copy whole.
    pub(super) fn resend(&mut self) {
        self.resend = true;
    }

    /// The warnings are reported again after the user asked for the runs again.
    pub(super) fn report_again(&mut self) {
        self.reported = None;
    }
}

impl Engine {
    /// Warnings a run owns are shown on that run; the rest are reported once. Nothing is done
    /// while the warnings, and whether there are wishes, are as last reported.
    pub(super) fn report_warnings(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let seen = (snapshot.warnings.clone(), snapshot.wishes.is_empty());
        if self.due.reported.as_ref() == Some(&seen) {
            return;
        }
        self.due.reported = Some(seen);
        let stores: Vec<String> = snapshot.wishes.iter().filter_map(store_prefix).collect();
        let loose: Vec<String> = snapshot
            .warnings
            .iter()
            .filter(|warning| {
                !stores
                    .iter()
                    .any(|store| warning.starts_with(store.as_str()))
            })
            .cloned()
            .collect();
        let error = if snapshot.wishes.is_empty() {
            loose.first().cloned()
        } else {
            None
        };
        if !self
            .feed_sent
            .iter()
            .any(|(kind, _)| *kind == FeedKind::Runs)
        {
            self.feed(FeedKind::Runs, None);
        }
        self.feed(FeedKind::Runs, error);
        for warning in loose {
            self.warn_once(warning);
        }
    }

    /// Marks what `command` can change of what the runs and the feed's rows show: a ledger read
    /// changes its wishes'; quotas, memory, checks, the board and evolution change none; any
    /// other command may change any.
    pub(super) fn touch(&mut self, command: &Command) {
        match command {
            Command::Ledger(read) => read.iter().for_each(|reply| self.due.mark(&reply.session)),
            Command::Board { .. }
            | Command::BoardDone { .. }
            | Command::EvolveCheck
            | Command::EvolveChecked(_)
            | Command::EvolveStart(_)
            | Command::EvolveStarted { .. }
            | Command::Memory(_)
            | Command::DeleteMemory(_)
            | Command::CorrectMemory(..)
            | Command::RestoreMemory { .. }
            | Command::Checks(_)
            | Command::Recheck
            | Command::CodexRead { .. }
            | Command::CodexUpdate { .. }
            | Command::Quit => {}
            _ => self.due.all(),
        }
    }

    /// The ledger reads whole transcripts, so it covers only live runs and the one on screen. A
    /// run is live while a writer holds one of its logs or this app hosts it running; an open goal
    /// whose process is gone gets its ledger once it is on screen. An open goal with no run log in
    /// the home is a session typed into Claude Code, which only its ledger shows, so it gets one
    /// too. Every ledger due is read in one helper run and comes back in one batch, so the window
    /// is drawn once for all of them, not twice for each (AM-2026-12-02-256 (5)).
    pub(super) fn schedule_ledger(&mut self) {
        if self.ledger_busy {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let due: Vec<(String, Option<String>)> = snapshot
            .wishes
            .iter()
            .filter(|w| {
                let hosted = self.hosted.get(&w.session).is_some_and(|h| h.view().running);
                let live = w.goal.status == "active"
                    && (hosted || w.runs.is_empty() || w.runs.iter().any(|run| run.live));
                live || self.followed.as_deref() == Some(w.session.as_str())
            })
            .filter(|w| match self.ledgers.get(&w.session) {
                None => true,
                Some(entry) => {
                    entry.activity != w.last_activity && entry.at.elapsed() >= LEDGER_EVERY
                }
            })
            .map(|w| (w.session.clone(), w.last_activity.clone()))
            .collect();
        if due.is_empty() {
            if !self
                .feed_sent
                .iter()
                .any(|(kind, _)| *kind == FeedKind::Usage)
            {
                self.feed(FeedKind::Usage, None);
            }
            return;
        }
        let locations = Locations {
            home: self.home.clone(),
            projects: self.projects.clone(),
        };
        let commands = self.commands.clone();
        self.ledger_busy = true;
        std::thread::spawn(move || {
            let read = due
                .into_iter()
                .map(|(session, activity)| LedgerReply {
                    result: usage::ledger(&locations, Some(&session)),
                    session,
                    activity,
                })
                .collect();
            let _ = commands.send(Command::Ledger(read));
        });
    }

    /// Listing hashes every file an entry names, so it runs off this thread and at most every `MEMORY_EVERY`.
    pub(super) fn schedule_memory(&mut self) {
        if self.memory_busy {
            return;
        }
        // Whether an entry is stale depends on its source files, which the database's own time
        // does not show, so it is listed again on this cadence even when the database is unchanged.
        let due = self.memory_dirty
            || match self.memory_read {
                None => true,
                Some(at) => at.elapsed() >= MEMORY_EVERY,
            };
        if !due {
            return;
        }
        self.memory_dirty = false;
        self.memory_read = Some(Instant::now());
        self.memory_busy = true;
        let (home, commands) = (self.home.clone(), self.commands.clone());
        std::thread::spawn(move || {
            let _ = commands.send(Command::Memory(read_memory(&home)));
        });
    }

    /// The runs as they read now, composed as `compose_order` composes them.
    #[cfg(test)]
    pub(super) fn compose(&mut self) -> Vec<Run> {
        let order = self.compose_order();
        order.iter().filter_map(|session| self.due.run(session)).cloned().collect()
    }

    /// The sessions of the runs as they read now, in order. A wish's run is composed again only
    /// when it is stale, when its status turns with the clock alone by now, or when the warnings
    /// or the language of the data changed; otherwise the run last composed is reused, and not
    /// copied. It also notes when the first of them turns with the clock alone, and which read
    /// differently than when last composed.
    pub(super) fn compose_order(&mut self) -> Vec<SharedString> {
        let now = SystemTime::now();
        let mut stale = std::mem::take(&mut self.due.runs);
        let mut order = Vec::new();
        let mut known = HashSet::new();
        if let Some(snapshot) = &self.snapshot {
            // A store's warnings show on the run of every store whose path starts the same, and a
            // run's notes are in the language of the data.
            let lang = crate::desktop::i18n::data_lang();
            if self.due.lang != Some(lang) || self.due.warnings != snapshot.warnings {
                stale.all();
                self.due.lang = Some(lang);
                self.due.warnings = snapshot.warnings.clone();
            }
            for wish in &snapshot.wishes {
                known.insert(wish.session.as_str());
                let kept = self.due.composed.get(&wish.session);
                let turned = kept.and_then(|(_, turns)| *turns).is_some_and(|at| at <= now);
                if kept.is_none() || turned || stale.has(&wish.session) {
                    let sources = Sources {
                        needs: &snapshot.needs_you,
                        warnings: &snapshot.warnings,
                        hosted: self.hosted.get(&wish.session).map(Hosted::view),
                        ledger: self
                            .ledgers
                            .get(&wish.session)
                            .and_then(|e| e.ledger.as_ref()),
                        now,
                        turns: Default::default(),
                    };
                    let run = map_wish(wish, &sources, &mut self.titles);
                    if kept.is_none_or(|(old, _)| *old != run) {
                        self.due.fresh.insert(wish.session.clone());
                    }
                    self.due.composed.insert(wish.session.clone(), (run, sources.turns.get()));
                }
                order.push(self.due.composed[&wish.session].0.session.clone());
            }
            if self.due.composed.len() != snapshot.wishes.len() {
                self.due.composed.retain(|session, _| known.contains(session.as_str()));
            }
        }
        self.due.compose = self.due.composed.values().filter_map(|(_, turns)| *turns).min();
        // Started here but with no goal on disk yet.
        let mut early: Vec<(&String, &Hosted)> = self
            .hosted
            .iter()
            .filter(|(key, _)| !known.contains(key.as_str()))
            .collect();
        early.sort_by(|a, b| b.1.started.cmp(&a.1.started).then_with(|| a.0.cmp(b.0)));
        let early: Vec<Run> = early
            .into_iter()
            .map(|(key, entry)| early_run(key, entry))
            .collect();
        for run in &early {
            if !self.due.early.contains(run) {
                self.due.fresh.insert(run.session.to_string());
            }
        }
        order.splice(0..0, early.iter().map(|run| run.session.clone()));
        self.due.early = early;
        order
    }

    /// Sends the models running now if they changed: the runs' own, as the runs sent show them
    /// when `composed`, or as last composed, and the council members whose locks are held, which
    /// no file change shows, so this is asked on every tick.
    pub(super) fn live_models(&mut self, composed: bool) {
        if let (true, Some(snapshot), Some(runs)) = (composed, &self.snapshot, &self.sent) {
            self.due.models = snapshot_models(snapshot, runs);
        }
        let mut live = self.due.models.clone();
        if let Ok(models) = crate::council::running::models(&self.home) {
            live.extend(models.into_iter().map(|(model, count)| RunningModel {
                provider: if model == crate::council::ARGON_MODEL {
                    ModelProvider::Gemini
                } else {
                    ModelProvider::Claude
                },
                model,
                count,
            }));
        }
        if self.live_models != live {
            self.live_models = live.clone();
            self.inbox.push(Update::LiveModels(live));
        }
    }

    /// The modules of every store in the graph, read for a store only when it is new or memory.db
    /// changed, all of them in one sweep of the graph (AM-2026-12-02-258 (3)); sent when they
    /// changed.
    fn publish_graph(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let stores: HashSet<&Path> = snapshot.wishes.iter().filter_map(|wish| wish.store.as_deref()).collect();
        let fresh = self.due.graph.is_none();
        let graph = self.due.graph.get_or_insert_with(HashMap::new);
        let before = graph.len();
        graph.retain(|store, _| stores.contains(store.as_path()));
        let mut read = fresh || graph.len() != before;
        let unread: Vec<&Path> = stores.into_iter().filter(|store| !graph.contains_key(*store)).collect();
        if !unread.is_empty() {
            unread.iter().for_each(|_| crate::base::listing::note_work("graph read"));
            for (store, refs) in crate::graph::desktop::module_refs(&self.home, &unread) {
                graph.insert(store, refs.into_iter().map(|(key, read)| (key, super::graph_view(read))).collect());
            }
            read = true;
        }
        if !read {
            return;
        }
        let graph: BTreeMap<String, GraphRef> = graph.values().flatten().map(|(key, view)| (key.clone(), view.clone())).collect();
        if self.mesh_graph_sent != graph {
            self.mesh_graph_sent = graph;
            self.inbox.push(Update::MeshGraph(self.mesh_graph_sent.clone()));
        }
    }

    /// Sends the runs that changed, and their order when it changed (AM-2026-12-02-258 (2)): a
    /// live writer's run alone is copied and sent, not every run. The runs sent are kept as the
    /// screen has them; only when their order moved are they all laid out again. When the screen's
    /// copy is to be replaced whole, every run is sent with the order.
    pub(super) fn publish(&mut self) {
        let order = self.compose_order();
        let fresh = std::mem::take(&mut self.due.fresh);
        let whole = std::mem::take(&mut self.due.resend);
        let moved = whole || self.sent.as_ref().is_none_or(|sent| sent.len() != order.len() || sent.iter().zip(&order).any(|(run, session)| run.session != *session));
        let Self { sent, due, .. } = self;
        if moved {
            *sent = Some(order.iter().filter_map(|session| due.run(session)).cloned().collect());
        } else if let Some(sent) = sent.as_mut() {
            for run in sent.iter_mut().filter(|run| fresh.contains(run.session.as_ref())) {
                if let Some(composed) = due.run(&run.session) {
                    *run = composed.clone();
                }
            }
        }
        self.live_models(true);
        let changed = moved || !fresh.is_empty();
        if changed || self.due.graph.is_none() {
            self.publish_graph();
        }
        if changed {
            self.refresh_codex_models();
        }
        if !changed && self.renamed.is_empty() && self.open.is_none() {
            return;
        }
        if changed {
            self.runs_revision = self.runs_revision.wrapping_add(1);
        }
        let runs = self.sent.iter().flatten().filter(|run| whole || fresh.contains(run.session.as_ref())).cloned().collect();
        // ux: begin feed rename
        self.ux_feed.rename(&self.renamed);
        self.inbox.push(Update::Runs {
            runs,
            order: moved.then_some(order),
            renamed: std::mem::take(&mut self.renamed),
            open: self.open.take(),
        });
        // ux: end
        self.observe_board(Instant::now());
    }
}
