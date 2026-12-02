use super::*;

impl Engine {
    pub(super) fn new(
        home: PathBuf,
        projects: PathBuf,
        config: Box<dyn Fn() -> Config + Send>,
        commands: mpsc::Sender<Command>,
        inbox: Inbox,
    ) -> Self {
        let codex = Arc::new(quota::SharedCodex::default());
        Self {
            // ux: begin feed state init
            ux_feed: feed::Feed::default(),
            ux_pushed: feed::Pushed::default(),
            due: Default::default(),
            // ux: end
            disk: disk::DiskWatch::default(),
            board_scheduler: crate::board::Scheduler::new(Duration::from_secs(BOARD_MIN_GAP_SECS)),
            board_cache: Arc::new(Mutex::new(crate::board::Cache::new())),
            board_model: None,
            board_worker: None,
            board_cancel: Arc::new(AtomicBool::new(false)),
            board_choice: crate::board::Choice::Off,
            board_lang: crate::board::Lang::ZhTw,
            board_epoch: 0,
            board_known: HashSet::new(),
            board_flights: HashMap::new(),
            board_generations: HashMap::new(),
            board_entries: HashMap::new(),
            quotas: Quotas::default(),
            pools_sent: None,
            pools_updates_seen: 0,
            rate_source: codex.clone(),
            codex,
            quota_stop: Arc::new(AtomicBool::new(false)),
            quota_events_started: Arc::new(AtomicBool::new(false)),
            quota_busy: false,
            quota_reload_pending: false,
            quota_started: Instant::now(),
            quota_last: None,
            runs_revision: 0,
            evolve_digest: None,
            evolve_starting: false,
            evolve_job: Arc::new(|inputs, repo, config| {
                evolve::start(
                    inputs,
                    Some(repo),
                    config,
                    Box::new(std::io::empty()),
                    &mut std::io::sink(),
                )
            }),
            // The open wishes typed into Claude Code are seen at work by their transcripts.
            poller: Poller::new(&home).with_transcripts(projects.clone(), QUIET_LIMIT, IDLE_POLL),
            home,
            projects,
            config,
            hosted: HashMap::new(),
            service_enabled: false,
            service_spawn: None,
            service: None,
            subscription: None,
            service_instance: String::new(),
            next_service_retry: Instant::now(),
            aliases: HashMap::new(),
            snapshot: None,
            ledgers: HashMap::new(),
            ledger_busy: false,
            ledger_reload_pending: false,
            memory_busy: false,
            memory_read: None,
            memory_dirty: true,
            memory: vec![],
            followed: None,
            titles: Default::default(),
            reported: HashSet::new(),
            feed_sent: vec![],
            sent: None,
            mesh_graph_sent: BTreeMap::new(),
            live_models: vec![],
            renamed: vec![],
            open: None,
            provisional_count: 0,
            commands,
            inbox,
        }
    }

    pub(super) fn run(mut self, commands: mpsc::Receiver<Command>) {
        let _close = CloseOnExit(self.inbox.clone());
        self.refresh_pools(true);
        self.recheck();
        if self.service_enabled {
            self.sync_service();
        }
        let mut next_poll = Instant::now();
        'running: loop {
            let now = Instant::now();
            let wake = next_wake(now, next_poll, self.board_scheduler.next_wake(now));
            let wake = if self.service_enabled {
                wake.min(Duration::from_millis(SERVICE_WAKE_MS))
            } else {
                wake
            };
            match commands.recv_timeout(wake) {
                Ok(Command::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(command) => {
                    let mut poll_now = self.handle(command);
                    while let Ok(command) = commands.try_recv() {
                        if matches!(command, Command::Quit) {
                            break 'running;
                        }
                        poll_now |= self.handle(command);
                    }
                    self.drain_events();
                    // A command or an event marks the runs and rows it can change (`touch`,
                    // `on_event`); they are made again now, and the rows at the next tick.
                    self.publish();
                    if poll_now {
                        next_poll = Instant::now();
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    let now = Instant::now();
                    if now >= next_poll {
                        self.tick();
                        next_poll = Instant::now() + self.interval();
                    } else {
                        if self.drain_events() {
                            self.publish();
                        }
                        self.board_due(now);
                    }
                }
            }
            self.refresh_pools(false);
        }
        self.shutdown();
    }

    // Poll once per worker cycle that sent updates, even if the UI has already drained them.
    pub(super) fn refresh_pools(&mut self, force: bool) {
        let pushed = self.inbox.lock().pushed;
        if !force && pushed == self.pools_updates_seen {
            return;
        }
        let now_ms = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis().min(i64::MAX as u128) as i64)
            .unwrap_or(0);
        let snapshot = quota::pool_snapshot(&self.home, now_ms);
        if self.pools_sent.as_ref() != Some(&snapshot) {
            self.pools_sent = Some(snapshot.clone());
            self.inbox.push(Update::Pools(snapshot));
        }
        self.pools_updates_seen = self.inbox.lock().pushed;
    }

    pub(super) fn shutdown(&mut self) {
        self.board_cancel.store(true, Ordering::Release);
        self.board_worker.take();
        self.quota_stop.store(true, Ordering::Release);
        self.codex.close();
    }

    fn interval(&self) -> Duration {
        let hosted = self.hosted.values().any(|h| h.view().running);
        let live = |run: &Run| matches!(run.status, RunStatus::Active | RunStatus::LimitWait);
        if hosted || self.sent.as_ref().is_some_and(|runs| runs.iter().any(live)) {
            ACTIVE_POLL
        } else {
            IDLE_POLL
        }
    }

    pub(super) fn tick(&mut self) {
        let events = self.drain_events();
        // The poller lists and reads only what a change notice, a live writer or memory.db shows
        // changed; when nothing did, it leaves the snapshot as it is, and the tick composes and
        // reads nothing per wish (AM-2026-12-02-256 (3)). Lost notices are recorded.
        let refreshed = self.poller.refreshed(&mut self.snapshot);
        let changed = refreshed.any();
        // Only the wishes it built again are composed and fed again.
        self.due.refreshed(refreshed.whole(), refreshed.memory(), refreshed.sessions());
        for rescan in self.poller.take_rescans() {
            crate::desktop::perf::rescan(&rescan);
        }
        // Runs this app hosts end on their own threads, which no file change shows.
        self.reap();
        if changed || events {
            self.merge_snapshot_quotas();
            self.report_warnings();
        }
        self.schedule_ledger();
        self.schedule_memory();
        let stale = !self.due.runs.is_empty() || self.due.language_changed();
        if changed || events || stale || self.due.compose_by(SystemTime::now()) {
            self.publish();
        } else {
            self.live_models(false);
        }
        // ux: begin feed poll
        // Each push redraws the whole window, and rows with no new events that show the same as the
        // last batch pushed change nothing, so an idle tick over an unchanged home, wishes or not,
        // stays off the UI thread (AM-2026-12-01-246 F5, review of r14/idle-d). Labels that read
        // the clock have their own redraws (quota and run clocks in live.rs). Receipts are stamped
        // in `poll`.
        // The feed reads its files through the same listings, and makes a wish's row again only
        // when something it shows may have changed or its last read must be done again.
        self.ux_feed.mark(std::mem::take(&mut self.due.rows));
        let feed_due = self.ux_feed.pending();
        // Only the rows made again, and of them only those that show something new, are sent,
        // with the wishes gone: a live writer's row alone, not every wish's (AM-2026-12-02-258 (2)).
        if let Some(snapshot) = self.snapshot.as_ref().filter(|_| feed_due) {
            let (rows, gone) = self.ux_feed.poll_changed(snapshot, &self.hosted, &self.ledgers, self.poller.listings());
            let rows = self.ux_pushed.changes(rows, &gone);
            if !rows.is_empty() || !gone.is_empty() {
                self.inbox.push(Update::UxChanged(rows, gone));
            }
        }
        // ux: end
        // The strip's low-disk notice reads the disk when it is drawn, and an idle tick no longer
        // redraws, so a reading goes to the UI whenever that notice would read differently.
        if let Some(space) = self.disk.changed() {
            self.inbox.push(Update::Disk(space));
        }
        self.schedule_quota(false);
        // The ledger is read every tick, as before, now that an idle tick pushes nothing.
        self.refresh_pools(true);
    }

    /// Runs one command. Returns whether the disk should be read again right away.
    pub(super) fn handle(&mut self, command: Command) -> bool {
        self.touch(&command);
        match command {
            Command::Board { choice, lang } => {
                self.set_board(choice, lang, Instant::now());
                false
            }
            Command::BoardDone {
                session,
                revision,
                result,
                real_call,
            } => {
                self.board_done(session, revision, result, real_call, Instant::now());
                false
            }
            Command::EvolveCheck => {
                self.evolve_check();
                false
            }
            Command::EvolveChecked(result) => {
                let result = result.map(|(digest, preview, runs)| {
                    self.evolve_digest = Some(digest);
                    (preview, runs)
                });
                self.inbox.push(Update::EvolveChecked(result));
                false
            }
            Command::EvolveStart(repo) => {
                self.evolve_start(repo);
                false
            }
            Command::EvolveStarted { result, runs } => {
                self.evolve_starting = false;
                self.inbox.push(Update::EvolveStarted { result, runs });
                false
            }
            Command::Start(request) => {
                self.start(request);
                false
            }
            Command::Interject { session, text } => {
                self.interject(&session, &text);
                false
            }
            Command::Stop(session) => {
                self.stop(&session);
                false
            }
            Command::Resume { session, note } => {
                self.resume(&session, note.as_deref());
                true
            }
            Command::DeleteMemory(id) => {
                self.delete_memory(id);
                false
            }
            Command::CorrectMemory(id, text) => {
                self.correct_memory(id, &text);
                false
            }
            Command::RestoreMemory { id, prior } => {
                self.restore_memory(id, prior);
                false
            }
            // The user asked for the runs again: the home is read whole, whatever the change
            // notices showed.
            Command::Reload(kind) => match kind {
                FeedKind::Runs => {
                    self.poller.rescan();
                    self.due.report_again();
                    true
                }
                FeedKind::Quota => {
                    self.schedule_quota(true);
                    true
                }
                FeedKind::Memory => {
                    self.memory_dirty = true;
                    self.schedule_memory();
                    false
                }
                FeedKind::Checks => {
                    self.recheck();
                    false
                }
                FeedKind::Usage => {
                    self.ledgers.clear();
                    if self.ledger_busy {
                        self.ledger_reload_pending = true;
                    } else {
                        self.schedule_ledger();
                    }
                    false
                }
            },
            Command::Refresh => {
                self.poller.rescan();
                self.due.report_again();
                true
            }
            Command::Recheck => {
                self.recheck();
                false
            }
            Command::Follow(session) => {
                self.poller.follow(&session);
                self.followed = Some(session);
                true
            }
            Command::Ledger(read) => {
                self.ledger_busy = false;
                if self.ledger_reload_pending {
                    self.ledger_reload_pending = false;
                    self.schedule_ledger();
                    return false;
                }
                for LedgerReply { session, activity, result } in read {
                    let ledger = match result {
                        Ok(ledger) => {
                            self.feed(FeedKind::Usage, None);
                            Some(ledger)
                        }
                        Err(e) if e.kind == "not_found" => {
                            self.feed(FeedKind::Usage, None);
                            None
                        }
                        Err(e) => {
                            self.feed(FeedKind::Usage, Some(e.message.clone()));
                            self.warn_once(format!("usage for {session}: {}", e.message));
                            None
                        }
                    };
                    self.ledgers.insert(
                        session,
                        LedgerEntry {
                            ledger,
                            activity,
                            at: Instant::now(),
                        },
                    );
                }
                false
            }
            Command::Memory(result) => {
                let superseded = self.memory_busy && self.memory_dirty;
                self.memory_busy = false;
                if superseded {
                    self.schedule_memory();
                    return false;
                }
                match result {
                    Ok(memory) => {
                        self.feed(FeedKind::Memory, None);
                        if memory != self.memory {
                            self.memory = memory.clone();
                            self.inbox.push(Update::Memory(memory));
                        }
                    }
                    Err(e) => {
                        self.feed(FeedKind::Memory, Some(e.message.clone()));
                        self.warn_once(format!("memory: {}", e.message));
                    }
                }
                if self.memory_dirty {
                    self.schedule_memory();
                }
                false
            }
            Command::Checks(checks) => {
                self.inbox.push(Update::Checks(checks));
                self.feed(FeedKind::Checks, None);
                false
            }
            Command::CodexRead {
                result,
                generation,
                at,
            } => {
                self.quota_busy = false;
                if let Some(last) = &mut self.quota_last {
                    last.1 = generation;
                }
                match result {
                    Ok(value) => {
                        self.feed(FeedKind::Quota, None);
                        self.merge_quota(
                            Provider::Codex,
                            crate::usage::quota::parse_codex_read(&value, at),
                        );
                    }
                    Err(error) => self.feed(FeedKind::Quota, Some(error.message)),
                }
                if self.quota_reload_pending {
                    self.quota_reload_pending = false;
                    self.schedule_quota(true);
                }
                false
            }
            Command::CodexUpdate { params, at } => {
                self.merge_quota(
                    Provider::Codex,
                    crate::usage::quota::parse_codex_update(&params, at),
                );
                false
            }
            Command::LoginStart(on) => {
                let result = self.client().and_then(|c| c.set_login_start(on));
                if let Err(e) = result {
                    self.fail(Action::Engine, None, e.message);
                } else {
                    self.sync_service();
                }
                false
            }
            Command::Quit => false,
        }
    }
}
