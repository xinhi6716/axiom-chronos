use super::*;

impl Engine {
    pub(super) fn merge_quota(&mut self, provider: Provider, quota: ProviderQuota) {
        if self.quotas.merge(provider, quota) {
            self.inbox.push(Update::Quota(self.quotas.clone()));
        }
    }

    pub(super) fn merge_snapshot_quotas(&mut self) {
        let quotas: Vec<_> = self
            .snapshot
            .iter()
            .flat_map(|s| &s.wishes)
            .flat_map(|w| &w.runs)
            .filter_map(|r| r.scan.as_ref()?.rate_limit.clone())
            .collect();
        for quota in quotas {
            self.merge_quota(Provider::Claude, quota);
        }
    }

    pub(super) fn refresh_codex_models(&self) {
        let reading = crate::codex::slots::occupancy(&self.home).ok();
        self.inbox
            .push(Update::CodexSlots(reading.as_ref().map(|r| r.total)));
        let models = reading
            .and_then(|r| r.models)
            .unwrap_or_default()
            .into_iter()
            .map(|(model, count)| RunningModel {
                provider: ModelProvider::Codex,
                model,
                count,
            })
            .collect();
        self.inbox.push(Update::CodexModels(models));
    }

    pub(super) fn schedule_quota(&mut self, force: bool) {
        if self.quota_busy {
            if force {
                self.quota_reload_pending = true;
            }
            return;
        }
        let now = Instant::now();
        let active = self.sent.as_ref().is_some_and(|runs| {
            runs.iter()
                .any(|run| matches!(run.status, RunStatus::Active | RunStatus::LimitWait))
        });
        let generation = self.rate_source.generation();
        if !force
            && !quota::due(
                now,
                self.quota_started,
                self.quota_last,
                generation,
                self.runs_revision,
                active,
            )
        {
            return;
        }
        self.refresh_codex_models();
        self.quota_busy = true;
        self.quota_last = Some((now, generation, self.runs_revision));
        let source = self.rate_source.clone();
        let commands = self.commands.clone();
        let stop = self.quota_stop.clone();
        let listening = self.quota_events_started.clone();
        std::thread::spawn(move || {
            // Subscribe before the first read, so notifications during startup are not lost.
            if !listening.swap(true, Ordering::AcqRel) {
                match source.events() {
                    Ok(events) => {
                        let tx = commands.clone();
                        let stop = stop.clone();
                        let listening = listening.clone();
                        std::thread::spawn(move || {
                            while !stop.load(Ordering::Acquire) {
                                match events.recv_timeout(Duration::from_millis(RATE_EVENT_WAIT_MS))
                                {
                                    Ok(message)
                                        if message.get("method").and_then(Value::as_str)
                                            == Some("account/rateLimits/updated") =>
                                    {
                                        let at = unix_now();
                                        if tx
                                            .send(Command::CodexUpdate {
                                                params: message
                                                    .get("params")
                                                    .cloned()
                                                    .unwrap_or(Value::Null),
                                                at,
                                            })
                                            .is_err()
                                        {
                                            break;
                                        }
                                    }
                                    Ok(_) | Err(mpsc::RecvTimeoutError::Timeout) => {}
                                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                                }
                            }
                            listening.store(false, Ordering::Release);
                        });
                    }
                    Err(_) => {
                        listening.store(false, Ordering::Release);
                    }
                }
            }
            if stop.load(Ordering::Acquire) {
                return;
            }
            let result = source.read();
            let generation = source.generation();
            let at = unix_now();
            let _ = commands.send(Command::CodexRead {
                result,
                generation,
                at,
            });
        });
    }
}
