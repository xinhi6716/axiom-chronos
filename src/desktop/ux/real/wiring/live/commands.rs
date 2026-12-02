use super::*;

impl Engine {
    pub(super) fn fail(&self, action: Action, session: Option<&str>, message: impl Into<String>) {
        self.inbox.push(Update::Failed {
            action,
            session: session.map(str::to_owned),
            message: message.into(),
        });
    }

    pub(super) fn feed(&mut self, kind: FeedKind, error: Option<String>) {
        if let Some((_, sent)) = self.feed_sent.iter_mut().find(|(k, _)| *k == kind) {
            if *sent == error {
                return;
            }
            *sent = error.clone();
        } else {
            self.feed_sent.push((kind, error.clone()));
        }
        self.inbox.push(Update::Feed { kind, error });
    }

    pub(super) fn warn_once(&mut self, warning: String) {
        if self.reported.insert(warning.clone()) {
            self.fail(Action::ReadData, None, warning);
        }
    }

    pub(super) fn resolve(&self, session: &str) -> String {
        self.aliases
            .get(session)
            .cloned()
            .unwrap_or_else(|| session.to_owned())
    }

    pub(super) fn start(&mut self, request: WishRequest) {
        if request.council_budgets.is_some() {
            self.fail(
                Action::StartWish,
                None,
                format!(
                    "The service cannot accept research budgets yet.\n\nYour wish: {}",
                    request.wish
                ),
            );
            return;
        }
        self.provisional_count += 1;
        let key = format!("pending-{}", self.provisional_count);
        self.hosted.insert(
            key.clone(),
            Hosted::new(true, request.wish.clone(), request.cwd.clone()),
        );
        self.open = Some(key.clone());
        // Starting a process takes a moment; the run should appear before it does.
        self.publish();
        let result = self.client().and_then(|c| {
            c.start(service::StartRequest {
                wish: request.wish.clone(),
                cwd: request.cwd.to_string_lossy().into_owned(),
                creative: request.creative,
                max_turns: request.max_turns,
                advanced_research: request.advanced_research,
                codex_max_parallel: request.codex_max_parallel,
                need_bytes: None,
            })
        });
        match result {
            Ok(handle) => {
                if let Some(entry) = self.hosted.get_mut(&key) {
                    entry.handle = handle;
                }
                self.sync_service();
            }
            Err(failure) => {
                self.hosted.remove(&key);
                self.fail(
                    Action::StartWish,
                    None,
                    format!("{}\n\nYour wish: {}", failure.message, request.wish),
                );
            }
        }
    }

    pub(super) fn client(&self) -> Res<&Client> {
        self.service
            .as_ref()
            .ok_or_else(|| Failure::new("service_unavailable", "service is not connected"))
    }

    fn service_key(&self, session: &str) -> String {
        self.hosted
            .get(session)
            .map(|h| {
                if h.handle.is_empty() {
                    session.to_owned()
                } else {
                    h.handle.clone()
                }
            })
            .unwrap_or_else(|| session.to_owned())
    }

    pub(super) fn interject(&mut self, session: &str, text: &str) {
        let session = self.resolve(session);
        let key = self.service_key(&session);
        match self.client().and_then(|c| c.interject(&key, text)) {
            Ok(()) => {
                if let Some(entry) = self.hosted.get_mut(&session) {
                    entry.say(YOU, text, LogLevel::Info);
                }
            }
            Err(failure) => {
                self.fail(
                    Action::Interject,
                    Some(&session),
                    format!("{}\n\nYour message: {text}", failure.message),
                );
                self.resend_runs();
            }
        }
    }

    pub(super) fn stop(&mut self, session: &str) {
        let session = self.resolve(session);
        let key = self.service_key(&session);
        match self.client().and_then(|c| c.stop(&key)) {
            Ok(()) => {
                if let Some(entry) = self.hosted.get_mut(&session) {
                    entry.quiet_end = true;
                    entry.say(
                        "chronos",
                        "Stopping; it can be resumed later",
                        LogLevel::Info,
                    );
                }
            }
            Err(failure) => self.fail(Action::Stop, Some(&session), failure.message),
        }
    }

    pub(super) fn resume(&mut self, session: &str, note: Option<&str>) {
        let session = self.resolve(session);
        let key = self.service_key(&session);
        let note = note.map(str::trim).filter(|n| !n.is_empty());
        match self.client().and_then(|c| c.resume(&key, note)) {
            Ok(handle) => {
                let entry = self.held(&session);
                entry.handle = handle;
                entry.running = true;
                entry.ended_at = None;
                entry.limit_until = None;
                entry.quiet_end = false;
                if let Some(note) = note {
                    entry.say(YOU, note, LogLevel::Info);
                }
                entry.say("chronos", "Resumed", LogLevel::Info);
            }
            Err(failure) => {
                let typed = note.map_or(String::new(), |n| format!("\n\nYour reply: {n}"));
                self.fail(
                    Action::Resume,
                    Some(&session),
                    format!("{} ({session}){typed}", failure.message),
                );
                self.resend_runs();
            }
        }
    }

    /// The control bar logs what was sent before the engine answers; a refused message must
    /// not stay in the log, so the next publish replaces the screen's copy.
    fn resend_runs(&mut self) {
        self.due.resend();
    }

    pub(super) fn held(&mut self, session: &str) -> &mut Hosted {
        self.hosted
            .entry(session.to_owned())
            .or_insert_with(|| Hosted::new(false, String::new(), PathBuf::new()))
    }

    pub(super) fn delete_memory(&mut self, id: i64) {
        match Memory::open(&self.home).and_then(|m| m.delete(id)) {
            Ok(_) => {
                self.memory.retain(|m| m.id != id);
                self.inbox.push(Update::Memory(self.memory.clone()));
                self.memory_dirty = true;
            }
            Err(failure) => self.fail(Action::DeleteMemory, None, failure.message),
        }
    }

    pub(super) fn correct_memory(&mut self, id: i64, text: &str) {
        let result = Memory::open(&self.home).and_then(|m| {
            let prior = m.prior(id)?;
            m.correct(id, text)?;
            Ok(prior)
        });
        match result {
            Ok(prior) => {
                if let Some(entry) = self.memory.iter_mut().find(|m| m.id == id) {
                    entry.body = text.trim().to_owned().into();
                    entry.corrected = true;
                    let seconds = SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |elapsed| elapsed.as_secs());
                    entry.confirmed = confirmed_text(seconds as f64).into();
                }
                self.inbox.push(Update::Memory(self.memory.clone()));
                self.inbox.push(Update::Corrected {
                    id,
                    prior: MemoryPrior {
                        body: prior.body,
                        summary: prior.summary,
                        corrected: prior.corrected,
                        confirmed: prior.confirmed,
                    },
                });
                self.memory_dirty = true;
            }
            Err(failure) => self.fail(Action::CorrectMemory, None, failure.message),
        }
    }

    pub(super) fn restore_memory(&mut self, id: i64, prior: MemoryPrior) {
        let row = MemoryPriorRow {
            body: prior.body,
            summary: prior.summary,
            corrected: prior.corrected,
            confirmed: prior.confirmed,
        };
        match Memory::open(&self.home).and_then(|m| m.restore(id, &row)) {
            Ok(()) => {
                if let Some(entry) = self.memory.iter_mut().find(|m| m.id == id) {
                    entry.body = row.body.into();
                    entry.corrected = row.corrected.is_some();
                    entry.confirmed = confirmed_text(row.confirmed).into();
                }
                self.inbox.push(Update::Memory(self.memory.clone()));
                self.memory_dirty = true;
            }
            Err(failure) => self.fail(Action::CorrectMemory, None, failure.message),
        }
    }

    fn evolve_inputs(&self) -> evolve::Inputs {
        let now_ms = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis()
            .min(i64::MAX as u128) as i64;
        evolve::Inputs {
            home: self.home.clone(),
            projects: self.projects.clone(),
            now_ms,
            since_days: evolve::DEFAULT_SINCE_DAYS,
        }
    }

    pub(super) fn evolve_check(&self) {
        let inputs = self.evolve_inputs();
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            let result = (|| {
                let preview = evolve::preview(&inputs)?;
                let runs = evolve_runs(&inputs.home, &preview.digest)?;
                let repo = evolve::repo::remembered(&inputs.home)?;
                let view = evolve_preview(&preview.digest, repo);
                Ok((preview.digest, view, runs))
            })();
            let _ = commands.send(Command::EvolveChecked(result));
        });
    }

    pub(super) fn evolve_start(&mut self, repo: PathBuf) {
        if self.evolve_starting {
            self.inbox.push(Update::EvolveBusy);
            return;
        }
        self.evolve_starting = true;
        let inputs = self.evolve_inputs();
        let config = (self.config)();
        let digest = self.evolve_digest.clone();
        let commands = self.commands.clone();
        let job = self.evolve_job.clone();
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                job(&inputs, &repo, &config)
            }))
            .unwrap_or_else(|_| {
                Err(Failure::new(
                    "engine_stopped",
                    "evolve start worker panicked",
                ))
            })
            .map(|outcome| match outcome {
                evolve::StartOutcome::NoOp { reason } => EvolveOutcome::NoOp {
                    reason: reason.into(),
                },
                evolve::StartOutcome::Ran { exit_code, .. } => EvolveOutcome::Ran { exit_code },
            });
            let runs = (|| {
                let digest = match digest {
                    Some(digest) => digest,
                    None => evolve::preview(&inputs)?.digest,
                };
                evolve_runs(&inputs.home, &digest)
            })();
            let _ = commands.send(Command::EvolveStarted { result, runs });
        });
    }

    pub(super) fn recheck(&self) {
        let commands = self.commands.clone();
        std::thread::spawn(move || {
            let checks = doctor::checks().into_iter().map(map_check).collect();
            let _ = commands.send(Command::Checks(checks));
        });
    }
}
