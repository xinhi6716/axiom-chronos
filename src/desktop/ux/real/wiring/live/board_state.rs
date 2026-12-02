use super::*;

impl Engine {
    fn board_entry(&mut self, session: &str, status: BoardStatus) {
        let entry = self
            .board_entries
            .entry(session.to_owned())
            .or_insert(BoardEntry {
                text: None,
                status: BoardStatus::Idle,
            });
        entry.status = status;
        self.inbox.push(Update::Board {
            session: session.to_owned(),
            entry: entry.clone(),
        });
    }

    pub(super) fn set_board(
        &mut self,
        choice: crate::board::Choice,
        lang: crate::board::Lang,
        now: Instant,
    ) {
        if self.board_choice == choice && self.board_lang == lang {
            return;
        }
        // A choice or language change alone is not a new run event. It affects the next job.
        if self.board_choice != crate::board::Choice::Off && choice != crate::board::Choice::Off {
            self.board_choice = choice;
            self.board_lang = lang;
            return;
        }
        self.board_cancel.store(true, Ordering::Release);
        self.board_cancel = Arc::new(AtomicBool::new(false));
        if choice == crate::board::Choice::Off || self.board_choice == crate::board::Choice::Off {
            self.board_scheduler =
                crate::board::Scheduler::new(Duration::from_secs(BOARD_MIN_GAP_SECS));
            self.board_known.clear();
            self.board_flights.clear();
        }
        self.board_epoch = self.board_epoch.wrapping_add(1);
        self.board_choice = choice;
        self.board_lang = lang;
        self.observe_board(now);
    }

    pub(super) fn observe_board(&mut self, now: Instant) {
        // The runs sent are looked at in place, not copied (AM-2026-12-02-258 (2)).
        let sent = self.sent.take();
        self.observe_runs(sent.as_deref().unwrap_or_default(), now);
        self.sent = sent;
        self.board_due(now);
    }

    fn observe_runs(&mut self, runs: &[Run], now: Instant) {
        let active: HashSet<String> = runs
            .iter()
            .filter(|run| run.status != RunStatus::Done)
            .map(|run| run.session.to_string())
            .collect();
        for session in self.board_known.difference(&active) {
            self.board_scheduler.forget(session);
            self.board_flights.remove(session);
            let generation = self.board_generations.entry(session.clone()).or_default();
            *generation = generation.wrapping_add(1);
        }
        self.board_known = active;
        for run in runs.iter().filter(|run| run.status != RunStatus::Done) {
            if self.board_choice == crate::board::Choice::Off {
                if !matches!(
                    self.board_entries
                        .get(run.session.as_ref())
                        .map(|e| &e.status),
                    Some(BoardStatus::Off)
                ) {
                    self.board_entry(run.session.as_ref(), BoardStatus::Off);
                }
            } else {
                let generation = self
                    .board_generations
                    .get(run.session.as_ref())
                    .copied()
                    .unwrap_or(0);
                self.board_scheduler.observe(
                    run.session.as_ref(),
                    board_revision(run, self.board_epoch, generation),
                    now,
                );
            }
        }
    }

    pub(super) fn board_due(&mut self, now: Instant) {
        if self.board_choice == crate::board::Choice::Off {
            return;
        }
        for (session, revision) in self.board_scheduler.due(now) {
            let Some(run) = self
                .sent
                .as_ref()
                .and_then(|runs| runs.iter().find(|r| r.session.as_ref() == session))
            else {
                self.board_scheduler.forget(&session);
                continue;
            };
            let job = board::Job {
                store: self
                    .snapshot
                    .as_ref()
                    .and_then(|s| s.wishes.iter().find(|w| w.session == session))
                    .and_then(|w| w.store.clone()),
                repo: run.cwd.clone(),
                events: run
                    .log
                    .iter()
                    .skip(run.log.len().saturating_sub(20))
                    .map(|l| format!("{}: {}", l.source, l.text))
                    .collect(),
                session: session.clone(),
                revision,
                choice: self.board_choice,
                lang: self.board_lang,
                cancel: self.board_cancel.clone(),
            };
            if self.board_worker.is_none() {
                let (sender, receiver) = mpsc::channel::<board::Job>();
                let commands = self.commands.clone();
                let cache = self.board_cache.clone();
                let codex = self.codex.clone();
                let claude = (self.config)().claude;
                let mut model = self.board_model.clone();
                std::thread::Builder::new()
                    .name("chronos-board".into())
                    .spawn(move || {
                        let build = || -> Res<Arc<dyn crate::board::Model>> {
                            Ok(Arc::new(crate::board::Real::new(
                                codex.server()?,
                                claude.clone().unwrap_or_default(),
                            )))
                        };
                        while let Ok(job) = receiver.recv() {
                            let (result, real_call) =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    board::execute(&job, &cache, &mut model, &build)
                                }))
                                .unwrap_or_else(|_| {
                                    (
                                        Err(Failure::new("board_worker", "board worker panicked")),
                                        false,
                                    )
                                });
                            let _ = commands.send(Command::BoardDone {
                                session: job.session,
                                revision: job.revision,
                                result,
                                real_call,
                            });
                        }
                    })
                    .expect("could not start board worker");
                self.board_worker = Some(sender);
            }
            self.board_entry(&session, BoardStatus::Writing);
            self.board_flights.insert(session.clone(), revision);
            if self.board_worker.as_ref().unwrap().send(job).is_err() {
                self.board_worker.take();
                self.board_flights.remove(&session);
                self.board_scheduler.finished(&session, revision, now);
                self.board_entry(&session, BoardStatus::Failed("board worker stopped".into()));
            }
        }
    }

    pub(super) fn board_done(
        &mut self,
        session: String,
        revision: u64,
        result: Res<crate::board::Summary>,
        real_call: bool,
        now: Instant,
    ) {
        // A reply from before Off (or from a forgotten run) must not consume a newer flight.
        if self.board_flights.get(&session) != Some(&revision) {
            if !self.board_flights.contains_key(&session) {
                self.board_idle_if_writing(&session);
            }
            return;
        }
        self.board_flights.remove(&session);
        if !self.board_scheduler.finished(&session, revision, now) {
            self.board_idle_if_writing(&session);
            return;
        }
        match result {
            Ok(summary) => {
                let entry = BoardEntry {
                    text: Some(BoardText {
                        recent: summary.recent.into(),
                        next: summary.next.map(Into::into),
                        written_unix: unix_now(),
                    }),
                    status: BoardStatus::Idle,
                };
                self.board_entries.insert(session.clone(), entry.clone());
                self.inbox.push(Update::Board { session, entry });
                if real_call {
                    self.inbox.push(Update::BoardSpent(summary.tokens));
                }
            }
            Err(error) if error.kind == "cancelled" || error.kind == "off" => {
                self.board_idle_if_writing(&session)
            }
            Err(error) => self.board_entry(&session, BoardStatus::Failed(error.message.into())),
        }
    }
    fn board_idle_if_writing(&mut self, session: &str) {
        if matches!(
            self.board_entries.get(session).map(|entry| &entry.status),
            Some(BoardStatus::Writing)
        ) {
            self.board_entry(session, BoardStatus::Idle);
        }
    }
}

pub(super) fn board_revision(run: &Run, epoch: u64, generation: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hash = std::collections::hash_map::DefaultHasher::new();
    epoch.hash(&mut hash);
    generation.hash(&mut hash);
    format!(
        "{:?}{:?}{:?}{:?}",
        run.status,
        run.units
            .iter()
            .map(|u| (&u.id, u.state, &u.raw_state, u.attempts))
            .collect::<Vec<_>>(),
        run.stages
            .iter()
            .map(|s| (&s.name, s.phase))
            .collect::<Vec<_>>(),
        run.needs
    )
    .hash(&mut hash);
    for line in run.log.iter().skip(run.log.len().saturating_sub(20)) {
        line.time.hash(&mut hash);
        line.source.hash(&mut hash);
        line.text.hash(&mut hash);
        format!("{:?}", line.level).hash(&mut hash);
    }
    hash.finish()
}
