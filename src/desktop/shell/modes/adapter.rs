//! All seam I/O is confined to Outbox workers and Feed sources.
use crate::{
    base::Res,
    desktop::{
        data::{Cursor, Delta, Outbox, Outcome, Source, Ticket, TicketState},
        ux::seams::modes::*,
    },
};
use std::sync::{Arc, Mutex};

pub(super) enum Command {
    Chat(String),
    Quick(QuickRequest),
    Plaza(PlazaAsk),
    Pin(u64),
    Handoff,
}
#[derive(Clone, Default, PartialEq)]
pub(super) struct View {
    pub chat: ChatThread,
    pub plaza: PlazaRoom,
    pub quick: Option<QuickTask>,
}
#[derive(Clone)]
pub(super) struct ModeSource {
    engine: Option<Arc<dyn ModeEngine>>,
    record: ModeRef,
    before: Arc<Mutex<Option<u64>>>,
    quick_id: Arc<Mutex<Option<String>>>,
}
fn window<T>(
    before: Option<u64>,
    mut read: impl FnMut(usize) -> T,
    rows: impl Fn(&mut T) -> (&mut Vec<Message>, &mut bool),
) -> T {
    let mut limit = TRANSCRIPT_CAP;
    loop {
        let mut value = read(limit);
        let (messages, older) = rows(&mut value);
        if let Some(before) = before {
            messages.retain(|m| m.id < before);
        }
        if messages.len() >= TRANSCRIPT_CAP || !*older {
            let extra = messages.len().saturating_sub(TRANSCRIPT_CAP);
            *older |= extra > 0;
            messages.drain(..extra);
            return value;
        }
        limit = limit.saturating_add(TRANSCRIPT_CAP);
    }
}
impl Source<View> for ModeSource {
    fn poll(&mut self, cursor: Cursor) -> Res<(Delta<View>, Cursor)> {
        let mut view = View::default();
        if let Some(engine) = &self.engine {
            let before = *self.before.lock().unwrap();
            match &self.record {
                ModeRef::Chat(id) => {
                    view.chat = window(
                        before,
                        |n| engine.chat_recent(id, n),
                        |v| (&mut v.messages, &mut v.older),
                    )
                }
                ModeRef::Plaza(id) => {
                    view.plaza = window(
                        before,
                        |n| engine.plaza_recent(id, n),
                        |v| (&mut v.messages, &mut v.older),
                    )
                }
                ModeRef::Quick(_) => {
                    let id = self.quick_id.lock().unwrap().clone();
                    view.quick = id.and_then(|id| engine.quick(&id));
                }
            }
        }
        Ok((Delta::Replace(view), cursor))
    }
}
pub(super) struct Adapter {
    pub source: ModeSource,
    outbox: Outbox<Command>,
    pub handoff: Arc<Mutex<Option<String>>>,
}
pub(super) fn outcome(result: Res<()>) -> Outcome {
    match result {
        Ok(()) => Outcome::Applied,
        Err(e) => Outcome::Refused(e.message),
    }
}
pub(super) fn failure(state: &TicketState) -> Option<String> {
    match state {
        TicketState::Failed(e) | TicketState::Refused(e) => Some(e.clone()),
        _ => None,
    }
}
pub(super) fn settle(ticket: &Ticket) -> TicketState {
    loop {
        let state = ticket.state();
        if state != TicketState::Pending {
            return state;
        }
        std::thread::sleep(crate::desktop::components::Dur::Quick.get() / 24);
    }
}
impl Adapter {
    pub fn new(engine: Option<Arc<dyn ModeEngine>>, record: ModeRef) -> Self {
        let source = ModeSource {
            engine: engine.clone(),
            record: record.clone(),
            before: Arc::default(),
            quick_id: Arc::default(),
        };
        let quick_id = source.quick_id.clone();
        let handoff = Arc::new(Mutex::new(None));
        let result = handoff.clone();
        let outbox = Outbox::with_max_attempts(
            move |command: &Command, _| {
                let Some(engine) = &engine else {
                    return Outcome::Refused("Mode service unavailable".into());
                };
                let call = match (&record, command) {
                    (ModeRef::Chat(id), Command::Chat(text)) => engine.chat_send(id, text),
                    (_, Command::Quick(request)) => engine
                        .quick_start(request)
                        .map(|id| *quick_id.lock().unwrap() = Some(id)),
                    (ModeRef::Plaza(id), Command::Plaza(ask)) => {
                        engine.plaza_send(id, ask).map(|_| ())
                    }
                    (ModeRef::Plaza(id), Command::Pin(message)) => engine.pin(id, *message),
                    (_, Command::Handoff) => {
                        let from = match &record {
                            ModeRef::Quick(_) => {
                                ModeRef::Quick(quick_id.lock().unwrap().clone().unwrap_or_default())
                            }
                            from => from.clone(),
                        };
                        engine
                            .handoff(&from)
                            .map(|text| *result.lock().unwrap() = Some(text))
                    }
                    _ => return Outcome::Refused("Invalid mode action".into()),
                };
                outcome(call)
            },
            1,
        );
        Self {
            source,
            outbox,
            handoff,
        }
    }
    pub fn submit(&self, command: Command) -> Ticket {
        self.outbox.submit(command, super::unique("mode-action"))
    }
    pub fn earlier(&self, first: u64) {
        *self.source.before.lock().unwrap() = Some(first);
    }
    pub fn quick_started(&self) -> bool {
        self.source.quick_id.lock().unwrap().is_some()
    }
    pub fn newest(&self) {
        *self.source.before.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod accept;
