use super::*;

#[cfg(test)]
pub(super) type IndexProbe = Box<dyn FnOnce()>;

#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_INDEX: std::cell::RefCell<Option<IndexProbe>> = Default::default();
}

pub(super) struct Worker {
    seams: ResearchSeams,
    interjections: Option<Arc<dyn crate::desktop::ux::seams::Interjections>>,
    outputs: Arc<Outputs>,
    current: Option<ResearchRef>,
    pub(super) index: Option<Arc<Index>>,
    prefs: SessionPrefs,
    located_items: HashMap<String, dto::EvidenceItem>,
    selected_entity: Option<String>,
    action_state: Option<actions::State>,
}
impl Worker {
    pub(super) fn new(
        seams: ResearchSeams,
        interjections: Option<Arc<dyn crate::desktop::ux::seams::Interjections>>,
        outputs: Arc<Outputs>,
    ) -> Self {
        Self {
            seams,
            interjections,
            outputs,
            current: None,
            index: None,
            prefs: SessionPrefs::default(),
            located_items: HashMap::new(),
            selected_entity: None,
            action_state: None,
        }
    }
    /// `_done` drops after the command's last Slot write, so feeds may park once every command has run.
    pub(super) fn run(mut self, rx: mpsc::Receiver<(Command, Done)>) {
        for (command, _done) in rx {
            match command {
                #[cfg(test)]
                Command::Probe(probe) => probe(),
                Command::Open(root, store, signals, observer) => {
                    self.located_items.clear();
                    self.selected_entity = None;
                    self.outputs.preference_notices.replace(Vec::new());
                    self.outputs.map.replace(Default::default());
                    self.outputs.sources.replace(Default::default());
                    self.outputs.evidence.replace(Default::default());
                    self.outputs.dataset.replace(Default::default());
                    self.outputs.exports.replace(Default::default());
                    self.current = Some(ResearchRef { root, store });
                    self.action_state = None;
                    self.open(signals, observer);
                }
                Command::MapReady(signal) => signal.notify(),
                Command::Action(request, now, reply) => {
                    let _ = reply.send(self.action(request, now));
                }
                Command::Refresh => self.open(Vec::new(), None),
                Command::View(tab, view, persist) => {
                    let old = self.view(tab);
                    if tab == dto::Tab::Evidence
                        && (old.node != view.node || old.offset != view.offset)
                    {
                        self.selected_entity = None;
                    }
                    if persist {
                        self.set_view(tab, view);
                    } else {
                        self.outputs
                            .views
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .insert(tab, view);
                    }
                    self.update_tab(tab);
                }
                Command::Filters(tab, filters) => {
                    let mut view = self.view(tab);
                    view.filters = filters;
                    view.offset = 0;
                    self.set_view(tab, view);
                    self.update_tab(tab);
                }
                Command::Sample(node, count, seed) => self.sample(node, count, seed),
                Command::Correct(c) => self.correct(c),
                Command::Export(action, dest) => self.export(action, dest),
                Command::Locate(id, render) => self.locate(id, render),
                Command::Entity(entity) => {
                    self.selected_entity = Some(entity);
                    self.update_tab(dto::Tab::Evidence);
                }
            }
        }
    }
    fn view(&self, tab: dto::Tab) -> dto::TabView {
        self.outputs
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&tab)
            .cloned()
            .unwrap_or_default()
    }
    pub(super) fn set_view(&mut self, tab: dto::Tab, view: dto::TabView) {
        self.outputs
            .views
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(tab, view.clone());
        if let Some(ix) = &self.index {
            let result = self.save_preferences(SessionUpdate::View(
                ix.located().manifest.research_id.clone(),
                tab.key().into(),
                view,
            ));
            self.record_session_update(result);
        }
    }
    fn save_preferences(&mut self, change: SessionUpdate) -> Res<()> {
        if let (Some(ix), Some(home)) = (&self.index, &self.seams.research_home) {
            if safe_home(home, ix) {
                #[cfg(test)]
                persistence_accept::before_write();
                self.prefs = session_update(home, ix.located().clone(), change)?;
            }
        }
        Ok(())
    }
    fn record_session_update(&self, result: Res<()>) {
        if let Err(error) = result {
            self.outputs.preference_notices.replace(vec![error.message]);
        }
    }
    fn notify_preview(signals: &mut Vec<MapSignal>) {
        for signal in std::mem::take(signals) {
            signal.notify();
        }
    }
    fn open(
        &mut self,
        mut preview_signals: Vec<MapSignal>,
        observer: Option<OpenObserver>,
    ) {
        let Some(reference) = self.current.clone() else {
            return;
        };
        *self.outputs.load.lock().unwrap_or_else(|e| e.into_inner()) = dto::LoadState::Opening;
        self.index = None;
        let result = (|| -> Res<Arc<Index>> {
            let located = Arc::new(locate(
                &reference.root,
                &LocateOptions {
                    store: reference.store.clone(),
                    orch_home: self.seams.orch_home.clone(),
                },
            )?);
            if let Some(OpenObserver { events, .. }) = &observer {
                let source = match &located.source {
                    engine::manifest::ManifestSource::File { .. } => dto::ManifestSource::File,
                    engine::manifest::ManifestSource::Adapter { name } => {
                        dto::ManifestSource::Adapter { name: name.clone() }
                    }
                };
                let _ = events.send(dto::OpenEvent::Located(
                    dto::ResearchInfo {
                        id: located.manifest.research_id.clone(),
                        title: located.manifest.title.clone(),
                        version: located.manifest.research_version.clone(),
                        source,
                    },
                    located.manifest.artifacts.len(),
                ));
            }
            if let Some(artifact) = located
                .manifest
                .artifacts
                .iter()
                .find(|a| a.role == engine::manifest::Role::Measurements)
            {
                if let Ok(page) =
                    engine::read::read_first_rows(&located, &artifact.id, 200, &Limits::default())
                {
                    self.outputs.dataset.replace(preview_display(page.rows));
                }
            }
            Self::notify_preview(&mut preview_signals);
            if let Some(OpenObserver { events, .. }) = &observer {
                let preview = self.outputs.dataset.snapshot().unwrap_or_default();
                let _ = events.send(dto::OpenEvent::Preview(preview));
            }
            let progress = self.outputs.clone();
            let events = observer.as_ref().map(|observer| observer.events.clone());
            #[cfg(test)]
            BEFORE_INDEX.with(|slot| {
                if let Some(probe) = slot.take() {
                    probe();
                }
            });
            let index = Index::build(located, Limits::default(), &move |done, total| {
                *progress.load.lock().unwrap_or_else(|e| e.into_inner()) =
                    dto::LoadState::Indexing { done, total };
                if let Some(events) = &events {
                    let _ = events.send(dto::OpenEvent::Progress(done, total));
                }
            })?;
            Ok(Arc::new(index))
        })();
        Self::notify_preview(&mut preview_signals);
        match result {
            Err(e) => {
                if let Some(OpenObserver { events, writes, .. }) = &observer {
                    if let Some(writes) = writes {
                        writes.complete(None);
                    }
                    let _ = events.send(dto::OpenEvent::Failed(e.clone()));
                }
                *self.outputs.load.lock().unwrap_or_else(|p| p.into_inner()) =
                    dto::LoadState::Failed {
                        kind: e.kind.clone(),
                        message: e.message.clone(),
                    };
                self.outputs.map.set(Err(e.clone()));
                self.outputs.sources.set(Err(e.clone()));
                self.outputs.evidence.set(Err(e.clone()));
                self.outputs.dataset.set(Err(e.clone()));
                let mut exports = unavailable_exports();
                exports.notices.push(dto::ResearchNotice {
                    kind: e.kind,
                    message: e.message,
                });
                self.outputs.exports.replace(exports);
            }
            Ok(ix) => {
                if let Some(home) = &self.seams.research_home {
                    if safe_home(home, &ix) {
                        let result = session_update(
                            home,
                            ix.located().clone(),
                            SessionUpdate::Remember(dto::ResearchRef {
                                root: reference.root,
                                store: reference.store,
                            }),
                        )
                        .map(|prefs| self.prefs = prefs);
                        self.record_session_update(result);
                    }
                }
                let mut views = self.outputs.views.lock().unwrap_or_else(|e| e.into_inner());
                views.clear();
                if let Some(saved) = self.prefs.views.get(&ix.located().manifest.research_id) {
                    for (key, view) in &saved.tabs {
                        if let Some(tab) = dto::Tab::from_key(key) {
                            views.insert(tab, display_view(view));
                        }
                    }
                }
                drop(views);
                if let Some(OpenObserver { events, now, writes }) = &observer {
                    if let Some(writes) = writes {
                        writes.complete(Some(ix.located().clone()));
                    }
                    let map = stages::research_map(&ix, *now);
                    let safe = self
                        .seams
                        .research_home
                        .as_ref()
                        .is_some_and(|home| safe_home(home, &ix));
                    let _ = events.send(dto::OpenEvent::Ready {
                        blocker_en: blocker_text(&map, Lang::En),
                        blocker_zh: blocker_text(&map, Lang::ZhTw),
                        safe,
                    });
                }
                self.index = Some(ix);
                *self.outputs.load.lock().unwrap_or_else(|e| e.into_inner()) =
                    dto::LoadState::Ready;
                for tab in [
                    dto::Tab::Map,
                    dto::Tab::Sources,
                    dto::Tab::Evidence,
                    dto::Tab::Dataset,
                    dto::Tab::Exports,
                ] {
                    self.update_tab(tab);
                }
            }
        }
    }
    fn action(&mut self, request: dto::ActionRequest, now: i64) -> Res<dto::ActionSnapshot> {
        let ix = self
            .index
            .as_ref()
            .ok_or_else(|| Failure::new("index", "research is not ready"))?;
        if self.action_state.is_none() {
            let home = self
                .seams
                .research_home
                .as_ref()
                .ok_or_else(|| Failure::new("no_home", "research home unavailable"))?;
            if !safe_home(home, ix) {
                return Err(Failure::new(
                    "invalid_argument",
                    "research home overlaps source",
                ));
            }
            let store = engine::annotations::AnnotationStore::open(
                home,
                &ix.located().manifest.research_id,
            )?;
            let session = self.interjections.as_ref().and_then(|_| {
                actions::resolve_session(ix.located(), self.seams.goals_home.as_deref())
            });
            self.action_state = Some(actions::State {
                store,
                session,
                bridge: self.interjections.clone(),
            });
        }
        let state = self.action_state.as_mut().unwrap();
        let clock = crate::seams::FakeClock::new(now);
        match request {
            dto::ActionRequest::Open => {}
            dto::ActionRequest::Spot {
                target,
                node,
                verdict,
            } => {
                let verdict = match verdict {
                    dto::SpotVerdict::Confirm => engine::annotations::Verdict::Confirm,
                    dto::SpotVerdict::Dispute { reason } => {
                        engine::annotations::Verdict::Dispute { reason }
                    }
                };
                state.spot(ix, &target, node.as_deref(), verdict, &clock)?;
            }
            dto::ActionRequest::Correct(c) => state.correct(
                ix,
                engine::annotations::CorrectionDraft {
                    target: c.target,
                    field: c.field,
                    after: c.after,
                    who: c.who,
                    why: c.why,
                },
                &clock,
            )?,
            dto::ActionRequest::Retry(id) => state.retry(&id)?,
            dto::ActionRequest::Poll => state.poll()?,
        }
        Ok(dto::ActionSnapshot {
            session: state.session.is_some(),
            corrections: state
                .store
                .corrections(None)
                .into_iter()
                .map(|c| dto::CorrectionStatus {
                    id: c.id,
                    who: c.who,
                    why: c.why,
                    research_version: c.research_version,
                    reverify: match c.reverify {
                        engine::annotations::Reverify::Pending => dto::Reverify::Pending,
                        engine::annotations::Reverify::Passed => dto::Reverify::Passed,
                        engine::annotations::Reverify::Failed { reason } => {
                            dto::Reverify::Failed { reason }
                        }
                    },
                    invalidates: c.invalidates,
                    receipt: c.receipt.map(|r| dto::CorrectionReceipt {
                        stage: r.stage,
                        detail: r.detail,
                    }),
                    draft: c.draft,
                })
                .collect(),
        })
    }
    fn update_tab(&mut self, tab: dto::Tab) {
        let Some(ix) = self.index.as_ref() else {
            return;
        };
        let view = self.view(tab);
        match tab {
            dto::Tab::Map => self.outputs.map.set(map_display(ix)),
            dto::Tab::Sources => {
                let previous = self.outputs.sources.snapshot().ok();
                self.outputs
                    .sources
                    .set(sources_display(ix, &view).map(|mut display| {
                        if let Some(previous) = previous {
                            if display.sample.is_empty() {
                                display.sample = previous.sample;
                            }
                            for row in &mut display.rows {
                                if let Some(old) = previous.rows.iter().find(|old| old.id == row.id)
                                {
                                    row.page = old.page;
                                    row.locate_state = old.locate_state.clone();
                                }
                            }
                        }
                        display
                    }));
            }
            dto::Tab::Evidence => {
                self.outputs.evidence.set(
                    evidence_display(ix, &view, self.selected_entity.as_deref()).map(
                        |mut display| {
                            for item in &mut display.items {
                                if let Some(old) = self.located_items.get(&item.id) {
                                    item.locator = old.locator.clone();
                                    item.target = old.target.clone();
                                    item.image = old.image.clone();
                                    item.notice = old.notice.clone();
                                }
                            }
                            display
                        },
                    ),
                );
            }
            dto::Tab::Dataset => self.outputs.dataset.set(
                dataset_display(ix, &view)
                    .map_err(|e| Failure::new(&e.kind, format!("{}: {}", e.kind, e.message))),
            ),
            dto::Tab::Exports => {
                let mut display = unavailable_exports();
                let status = engine::repro::guard(ix).status;
                display.repro_en = exports::repro_text(&status, crate::desktop::i18n::Lang::En);
                display.repro_zh = exports::repro_text(&status, crate::desktop::i18n::Lang::ZhTw);
                if let Ok(previous) = self.outputs.exports.snapshot() {
                    display.results = previous.results;
                }
                self.outputs.exports.replace(display);
            }
        }
    }
    fn sample(&mut self, node: String, count: usize, seed: u64) {
        if let Some(ix) = &self.index {
            let result = (|| {
                let mut display = self.outputs.sources.snapshot()?;
                display.sample = funnel::sample(
                    ix,
                    &Node::from_key(&node).unwrap_or(Node::Total),
                    count,
                    seed,
                )?;
                Ok(display)
            })();
            self.outputs.sources.set(result);
        }
    }
    fn correct(&mut self, c: dto::Correction) {
        let Some(ix) = &self.index else { return };
        let result = (|| -> Res<()> {
            let home = self
                .seams
                .research_home
                .as_ref()
                .ok_or_else(|| Failure::new("no_home", "research home unavailable"))?;
            if !safe_home(home, ix) {
                return Err(Failure::new(
                    "invalid_argument",
                    "research home overlaps source",
                ));
            }
            let store = engine::annotations::AnnotationStore::open(
                home,
                &ix.located().manifest.research_id,
            )?;
            let session = self.interjections.as_ref().and_then(|_| {
                actions::resolve_session(ix.located(), self.seams.goals_home.as_deref())
            });
            let mut state = actions::State {
                store,
                session,
                bridge: self.interjections.clone(),
            };
            state.correct(
                ix,
                engine::annotations::CorrectionDraft {
                    target: c.target,
                    field: c.field,
                    after: c.after,
                    who: c.who,
                    why: c.why,
                },
                &crate::seams::SystemClock,
            )?;
            Ok(())
        })();
        match result {
            Err(e) => self.outputs.evidence.set(Err(e)),
            Ok(()) => {
                self.update_tab(dto::Tab::Evidence);
                self.update_tab(dto::Tab::Dataset);
            }
        }
    }
    fn export(&mut self, action: exports::Action, dest: PathBuf) {
        let Some(ix) = &self.index else { return };
        let view = engine_view(&self.view(dto::Tab::Dataset));
        let q = exports::query(&view);
        if matches!(action, exports::Action::Snapshot)
            && self
                .seams
                .research_home
                .as_ref()
                .is_some_and(|home| !safe_home(home, ix))
        {
            self.outputs
                .exports
                .fail("invalid_argument", "research home overlaps source");
            return;
        }
        let action_name = match action {
            exports::Action::Csv => "csv",
            exports::Action::Bundle => "bundle",
            exports::Action::Snapshot => "snapshot",
        };
        let mut display = self.outputs.exports.snapshot().unwrap_or_default();
        display.results.push(dto::ExportStatus {
            action: action_name.into(),
            busy: true,
            ..Default::default()
        });
        self.outputs.exports.replace(display);
        let result = exports::perform_action(
            action,
            ix,
            ix.located(),
            &q,
            &self.seams,
            &crate::seams::SystemClock,
            &dest,
        );
        let status = match result {
            Ok(exports::Outcome::Export(item)) => dto::ExportStatus {
                action: action_name.into(),
                path: Some(item.path),
                rows: item.rows,
                sha256: Some(item.sha256),
                ..Default::default()
            },
            Ok(exports::Outcome::Snapshot(item, handoff)) => dto::ExportStatus {
                action: "snapshot".into(),
                path: Some(item.path),
                rows: item.rows,
                sha256: Some(item.sha256),
                handoff: Some({
                    let paper = exports::delivery_text(
                        &handoff.consumer,
                        "paper",
                        crate::desktop::i18n::Lang::En,
                    );
                    if self.seams.vault.is_some() {
                        format!(
                            "{} · {}",
                            paper,
                            exports::delivery_text(
                                &handoff.vault,
                                "vault",
                                crate::desktop::i18n::Lang::En
                            )
                        )
                    } else {
                        paper
                    }
                }),
                handoff_zh: Some({
                    let paper = exports::delivery_text(
                        &handoff.consumer,
                        "paper",
                        crate::desktop::i18n::Lang::ZhTw,
                    );
                    if self.seams.vault.is_some() {
                        format!(
                            "{} · {}",
                            paper,
                            exports::delivery_text(
                                &handoff.vault,
                                "vault",
                                crate::desktop::i18n::Lang::ZhTw
                            )
                        )
                    } else {
                        paper
                    }
                }),
                ..Default::default()
            },
            Ok(exports::Outcome::Empty) => dto::ExportStatus {
                notice: Some(dto::ResearchNotice {
                    kind: "empty".into(),
                    message: "No evidence in the current dataset filter".into(),
                }),
                ..Default::default()
            },
            Ok(exports::Outcome::NoHome) => dto::ExportStatus {
                notice: Some(dto::ResearchNotice {
                    kind: "no_home".into(),
                    message: "Research home is not configured".into(),
                }),
                ..Default::default()
            },
            Err(e) => dto::ExportStatus {
                notice: Some(dto::ResearchNotice {
                    kind: e.kind,
                    message: e.message,
                }),
                ..Default::default()
            },
        };
        let mut display = self.outputs.exports.snapshot().unwrap_or_default();
        if status.notice.is_some() {
            display.results.pop();
            display
                .notices
                .retain(|notice| notice.kind == "unavailable");
            display.notices.push(status.notice.unwrap());
        } else if let Some(last) = display.results.last_mut() {
            *last = status;
            display
                .notices
                .retain(|notice| notice.kind == "unavailable");
        }
        self.outputs.exports.replace(display);
    }
    fn locate(&mut self, id: String, render: bool) {
        let Some(ix) = &self.index else { return };
        let result = (|| -> Res<dto::EvidenceDisplay> {
            let resolved = evidence::resolve(ix, &id, &Limits::default())?;
            let image = if render && matches!(resolved.target, evidence::Target::PdfPage { .. }) {
                let renderer = self
                    .seams
                    .renderer
                    .as_ref()
                    .ok_or_else(|| Failure::new("renderer_missing", "renderer unavailable"))?;
                let home = self
                    .seams
                    .research_home
                    .as_ref()
                    .ok_or_else(|| Failure::new("no_home", "research home unavailable"))?;
                if !safe_home(home, ix) {
                    return Err(Failure::new(
                        "invalid_argument",
                        "research home overlaps source",
                    ));
                }
                let cache = engine::pdf::PageCache::open(
                    &home.join("cache/pages"),
                    self.seams.page_cache_bytes,
                )?;
                Some(engine::pdf::page_image(ix, renderer.as_ref(), &cache, &resolved, 1.0)?.path)
            } else {
                None
            };
            if let evidence::Locator::PdfPage {
                sha256,
                physical_page,
                ..
            } = &resolved.item.locator
            {
                if let Ok(mut sources) = self.outputs.sources.snapshot() {
                    for row in &mut sources.rows {
                        if row.sha256.eq_ignore_ascii_case(sha256) {
                            row.page = Some(*physical_page);
                            row.locate_state = if image.is_some() {
                                "rendered"
                            } else {
                                "located"
                            }
                            .into();
                        }
                    }
                    self.outputs.sources.replace(sources);
                }
            }
            let mut display = self.outputs.evidence.snapshot()?;
            let item = dto::EvidenceItem {
                id: resolved.item.evidence_id,
                record_id: resolved.item.record_id,
                layer: format!("{:?}", resolved.item.layer),
                quote: resolved.item.quote,
                locator: format!("{:?}", resolved.target),
                target: Some(match &resolved.target {
                    evidence::Target::PdfPage {
                        physical_page,
                        printed_page,
                        highlight,
                        ..
                    } => dto::EvidenceLocator::PdfPage {
                        physical_page: *physical_page,
                        printed_page: printed_page.clone(),
                        highlight: highlight.is_some(),
                    },
                    evidence::Target::RawField {
                        file, row, column, ..
                    } => dto::EvidenceLocator::RawField {
                        file: file.clone(),
                        row: *row,
                        column: column.clone(),
                    },
                }),
                image: image.or_else(|| {
                    display
                        .items
                        .iter()
                        .find(|item| item.id == id)
                        .and_then(|item| item.image.clone())
                }),
                notice: None,
            };
            if let Some(previous) = display
                .items
                .iter_mut()
                .find(|previous| previous.id == item.id)
            {
                *previous = item;
            } else {
                display.items.push(item);
            }
            Ok(display)
        })();
        match result {
            Ok(display) => {
                if let Some(item) = display.items.iter().find(|item| item.id == id) {
                    self.located_items.insert(id, item.clone());
                }
                self.outputs.evidence.replace(display);
            }
            Err(error) => {
                if let Ok(mut display) = self.outputs.evidence.snapshot() {
                    let notice = dto::ResearchNotice {
                        kind: error.kind,
                        message: error.message,
                    };
                    if let Some(item) = display.items.iter_mut().find(|item| item.id == id) {
                        item.notice = Some(notice);
                        self.located_items.insert(id, item.clone());
                    } else {
                        let item = dto::EvidenceItem {
                            id,
                            notice: Some(notice),
                            ..Default::default()
                        };
                        self.located_items.insert(item.id.clone(), item.clone());
                        display.items.push(item);
                    }
                    self.outputs.evidence.replace(display);
                }
            }
        }
    }
}
