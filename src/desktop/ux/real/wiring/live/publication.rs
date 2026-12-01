use super::*;

impl Engine {
    /// Warnings a run owns are shown on that run; the rest are reported once.
    pub(super) fn report_warnings(&mut self) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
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

    /// The ledger reads whole transcripts, so it covers only live runs and the one on screen. A
    /// run is live while a writer holds one of its logs or this app hosts it running; an open goal
    /// whose process is gone gets its ledger once it is on screen. Every ledger due is read in one
    /// helper run and comes back in one batch, so the window is drawn once for all of them, not
    /// twice for each (AM-2026-12-02-256 (5)).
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
                let live = w.goal.status == "active" && (hosted || w.runs.iter().any(|run| run.live));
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

    pub(super) fn compose(&mut self) -> Vec<Run> {
        let now = SystemTime::now();
        let mut runs = Vec::new();
        let mut known = HashSet::new();
        if let Some(snapshot) = &self.snapshot {
            for wish in &snapshot.wishes {
                known.insert(wish.session.clone());
                let sources = Sources {
                    needs: &snapshot.needs_you,
                    warnings: &snapshot.warnings,
                    hosted: self.hosted.get(&wish.session).map(Hosted::view),
                    ledger: self
                        .ledgers
                        .get(&wish.session)
                        .and_then(|e| e.ledger.as_ref()),
                    now,
                };
                runs.push(map_wish(wish, &sources, &mut self.titles));
            }
        }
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
        runs.splice(0..0, early);
        runs
    }

    /// Sends the runs if anything about them changed.
    pub(super) fn publish(&mut self) {
        let runs = self.compose();
        let mut live = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot_models(snapshot, &runs))
            .unwrap_or_default();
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
        let changed = self.sent.as_ref() != Some(&runs);
        if changed {
            self.refresh_codex_models();
            let graph = self
                .snapshot
                .iter()
                .flat_map(|snapshot| &snapshot.wishes)
                .filter_map(|wish| wish.store.as_deref())
                .flat_map(|store| crate::graph::desktop::module_refs(&self.home, store))
                .map(|(key, read)| (key, super::graph_view(read)))
                .collect();
            if self.mesh_graph_sent != graph {
                self.mesh_graph_sent = graph;
                self.inbox
                    .push(Update::MeshGraph(self.mesh_graph_sent.clone()));
            }
        }
        if !changed && self.renamed.is_empty() && self.open.is_none() {
            return;
        }
        if changed {
            self.runs_revision = self.runs_revision.wrapping_add(1);
        }
        self.sent = Some(runs.clone());
        // ux: begin feed rename
        self.ux_feed.rename(&self.renamed);
        self.inbox.push(Update::Runs {
            runs,
            renamed: std::mem::take(&mut self.renamed),
            open: self.open.take(),
        });
        // ux: end
        self.observe_board(Instant::now());
    }
}
