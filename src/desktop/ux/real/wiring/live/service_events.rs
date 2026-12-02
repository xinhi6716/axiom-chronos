use super::*;

impl Engine {
    pub(super) fn sync_service(&mut self) {
        if !self.service_enabled {
            return;
        }
        let result = (|| -> Res<(Client, service::Snapshot, Subscription)> {
            let client = match &self.service {
                Some(client) => client.clone(),
                None => match &self.service_spawn {
                    Some(exe) => Client::connect_or_spawn(
                        &self.home,
                        exe,
                        Duration::from_secs(SERVICE_SPAWN_TIMEOUT_SECS),
                    )?,
                    None => Client::connect(&self.home)?,
                },
            };
            let snapshot = client.snapshot()?;
            let subscription = client.subscribe(snapshot.cursor)?;
            Ok((client, snapshot, subscription))
        })();
        match result {
            Ok((client, snapshot, subscription)) => {
                self.service_instance = snapshot.instance.clone();
                self.rebuild_service(snapshot);
                self.service = Some(client);
                self.subscription = Some(subscription);
            }
            Err(e) => {
                self.subscription = None;
                self.service = None;
                self.next_service_retry = Instant::now()
                    + if e.kind == "gap" {
                        Duration::ZERO
                    } else {
                        Duration::from_secs(SERVICE_RETRY_SECS)
                    };
                if e.kind != "gap" {
                    self.warn_service(e.message);
                }
            }
        }
    }

    fn warn_service(&mut self, message: String) {
        if self.reported.insert(format!("service: {message}")) {
            self.fail(Action::Engine, None, message);
        }
    }

    pub(super) fn rebuild_service(&mut self, snapshot: service::Snapshot) {
        self.inbox.push(Update::LoginStart(snapshot.login_start));
        let mut hosted = HashMap::new();
        for wish in snapshot.wishes {
            let key = wish.session.clone().unwrap_or_else(|| wish.handle.clone());
            if let Some(old) = self
                .hosted
                .iter()
                .find(|(_, h)| h.handle == wish.handle)
                .map(|(key, _)| key.clone())
            {
                if old != key {
                    self.aliases.insert(old.clone(), key.clone());
                    self.renamed.push((old.clone(), key.clone()));
                    if self.open.as_deref() == Some(&old) {
                        self.open = Some(key.clone());
                    }
                }
            }
            let mut entry = Hosted::new(wish.session.is_none(), wish.text, PathBuf::from(wish.cwd));
            entry.handle = wish.handle.clone();
            entry.started = wish.started_unix;
            entry.running = matches!(wish.state.as_str(), "starting" | "running" | "limit_wait");
            entry.limit_until = wish.limit_until;
            entry.ended_at = wish.ended_at;
            entry.ending = wish.ending;
            for line in wish.log {
                entry.log.push(LogLine {
                    time: clock_of(line.time_ms / 1000).into(),
                    source: line.source.into(),
                    text: line.text.into(),
                    level: match line.level.as_str() {
                        "warn" => LogLevel::Warn,
                        "error" => LogLevel::Error,
                        _ => LogLevel::Info,
                    },
                });
            }
            if let Some(line) = wish.disk_line {
                entry.say("chronos", &line, LogLevel::Warn);
                if self.reported.insert(format!("disk:{}:{line}", wish.handle)) {
                    self.fail(Action::Session, Some(&key), line);
                }
            }
            hosted.insert(key, entry);
        }
        self.hosted = hosted;
        self.due.resend();
        self.due.all();
    }

    pub(super) fn drain_events(&mut self) -> bool {
        if !self.service_enabled {
            return false;
        }
        if self.subscription.is_none() {
            if Instant::now() >= self.next_service_retry {
                self.sync_service();
                return true;
            }
            return false;
        }
        let mut changed = false;
        loop {
            let result = self
                .subscription
                .as_ref()
                .unwrap()
                .recv_timeout(Duration::ZERO);
            match result {
                Ok(Some(event)) if event.instance != self.service_instance => {
                    self.sync_service();
                    changed = true;
                    break;
                }
                Ok(Some(event)) => {
                    self.wire_event(event);
                    changed = true;
                }
                Ok(None) => break,
                Err(e) => {
                    self.subscription_failure(e);
                    changed = true;
                    break;
                }
            }
        }
        changed
    }

    pub(super) fn subscription_failure(&mut self, error: Failure) {
        self.subscription = None;
        if error.kind != "gap" {
            self.service = None;
            self.warn_service(error.message);
        }
        self.next_service_retry = Instant::now();
        self.sync_service();
    }

    pub(super) fn wire_event(&mut self, event: service::WireEvent) {
        if event.kind == "quit_requested" {
            self.inbox.push(Update::QuitRequested);
            return;
        }
        let Some(mut key) = self
            .hosted
            .iter()
            .find(|(_, h)| h.handle == event.handle)
            .map(|(k, _)| k.clone())
        else {
            self.sync_service();
            return;
        };
        let data = &event.data;
        let string = |name: &str| data[name].as_str().unwrap_or_default().to_owned();
        let mapped = match event.kind.as_str() {
            "started" => Some(Event::Started {
                session: event.session.unwrap_or_else(|| string("session")),
            }),
            "text" => Some(Event::Text(string("text"))),
            "tool_use" => Some(Event::ToolUse {
                name: string("name"),
                label: data["label"].as_str().map(str::to_owned),
            }),
            "tool_result" => Some(Event::ToolResult {
                name: string("name"),
                summary: string("summary"),
            }),
            "result" => Some(Event::Result {
                text: string("text"),
                is_error: data["is_error"].as_bool().unwrap_or(false),
            }),
            "waiting" => Some(Event::Waiting {
                until: data["until"].as_i64().unwrap_or(0),
            }),
            "disk_paused" => Some(Event::DiskPaused {
                line: string("line"),
            }),
            "exited" => Some(Event::Exited {
                code: data["code"].as_i64().unwrap_or(1) as i32,
            }),
            "failed" => Some(Event::Failed(Failure::new(
                data["kind"].as_str().unwrap_or("service"),
                data["message"].as_str().unwrap_or("wish failed"),
            ))),
            "rate_limit" => {
                use crate::usage::quota::{Window, WindowKind};
                let window = |name: &str, kind| {
                    let w = &data[name];
                    Some(Window {
                        kind,
                        used: w["used"].as_f64()? as f32,
                        resets_at: w["resets_at"].as_i64(),
                        observed_at: w["observed_at"].as_i64()?,
                        status: w["status"].as_str().map(str::to_owned),
                    })
                };
                Some(Event::RateLimit(ProviderQuota {
                    observed_at: data["observed_at"].as_i64(),
                    present: [
                        data["present"][0].as_bool().unwrap_or(false),
                        data["present"][1].as_bool().unwrap_or(false),
                    ],
                    five_hour: window("five_hour", WindowKind::FiveHour),
                    weekly: window("weekly", WindowKind::Weekly),
                }))
            }
            _ => None,
        };
        if let Some(event) = mapped {
            self.on_event(&mut key, event);
        }
    }

    pub(super) fn on_event(&mut self, key: &mut String, event: Event) {
        // A hosted run shows on its wish's run and row, under its key and under the session it
        // may be renamed to.
        self.due.mark(key);
        if let Event::Started { session } = &event {
            self.due.mark(session);
            if self.hosted.get(key.as_str()).is_some_and(|h| h.provisional) {
                if let Some(mut entry) = self.hosted.remove(key.as_str()) {
                    entry.provisional = false;
                    self.hosted.insert(session.clone(), entry);
                }
                self.aliases.insert(key.clone(), session.clone());
                self.renamed.push((key.clone(), session.clone()));
                if self.open.as_deref() == Some(key.as_str()) {
                    self.open = Some(session.clone());
                }
                self.poller.follow(session);
                *key = session.clone();
            }
        }
        let Some(entry) = self.hosted.get_mut(key.as_str()) else {
            return;
        };
        match event {
            Event::Started { .. } => {
                entry.running = true;
                entry.ended_at = None;
                entry.limit_until = None;
                entry.say("chronos", "Session started", LogLevel::Info);
            }
            Event::Text(text) => entry.say("claude", text, LogLevel::Info),
            Event::ToolUse { name, label } => {
                let text = label.unwrap_or_else(|| name.clone());
                entry.say(&name, text, LogLevel::Info);
            }
            Event::ToolResult { name, summary } => entry.say(&name, summary, LogLevel::Info),
            Event::Result {
                text,
                is_error: true,
            } => entry.say(
                "claude",
                format!("Model session reported an error: {text}"),
                LogLevel::Error,
            ),
            // Only the units' evidence can say whether the work was done right.
            Event::Result {
                is_error: false, ..
            } => entry.say(
                "claude",
                "Model session finished; this does not verify the work",
                LogLevel::Info,
            ),
            Event::Waiting { until } => {
                entry.limit_until = Some(until);
                entry.say(
                    "chronos",
                    format!("Usage limit reached; continuing at {}", clock_of(until)),
                    LogLevel::Warn,
                );
            }
            Event::RateLimit(quota) => self.merge_quota(Provider::Claude, quota),
            Event::DiskPaused { line } => {
                entry.running = false;
                entry.say("chronos", &line, LogLevel::Warn);
                let session = key.clone();
                self.fail(Action::Session, Some(&session), line);
            }
            Event::Exited { code } => {
                entry.running = false;
                entry.ended_at = Some(base::now_iso());
                entry.limit_until = None;
                entry.ending =
                    format!("the session exited with code {code} before it recorded a goal");
                let (text, level) = match code {
                    0 => ("Session exited".to_owned(), LogLevel::Info),
                    130 => ("Stopped".to_owned(), LogLevel::Info),
                    code => (format!("Session exited with code {code}"), LogLevel::Warn),
                };
                entry.say("chronos", text, level);
            }
            Event::Failed(failure) => {
                entry.running = false;
                entry.ended_at = Some(base::now_iso());
                entry.limit_until = None;
                entry.quiet_end = true;
                entry.say("chronos", &failure.message, LogLevel::Error);
                let session = key.clone();
                self.fail(Action::Session, Some(&session), failure.message);
            }
        }
    }

    /// Lets go of finished wishes, and forgets ones that ended before recording any goal.
    pub(super) fn reap(&mut self) {
        if self.service_enabled || self.hosted.is_empty() {
            return;
        }
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        let known: HashSet<&str> = snapshot.wishes.iter().map(|w| w.session.as_str()).collect();
        let mut gone = vec![];
        for (key, entry) in &mut self.hosted {
            if entry.ended_at.is_some() {
                if !known.contains(key.as_str()) && !entry.running {
                    gone.push(key.clone());
                }
            }
        }
        for key in gone {
            let Some(entry) = self.hosted.remove(&key) else {
                continue;
            };
            if !entry.quiet_end {
                self.fail(Action::StartWish, None, entry.ending);
            }
        }
    }
}
