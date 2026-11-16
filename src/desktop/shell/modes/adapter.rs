use crate::{base::Res, desktop::{data::{Cursor, Delta, Outbox, Outcome, Source, Ticket}, ux::seams::{ChatThread, ModeEngine, ModeRef, PlazaRoom}}};
use std::sync::Arc;
enum Command { Chat(String) }
#[derive(Clone, Default)]
struct View { chat: ChatThread, plaza: PlazaRoom }
#[derive(Clone)]
struct ModeSource;
impl Source<View> for ModeSource {
    fn poll(&mut self, cursor: Cursor) -> Res<(Delta<View>, Cursor)> {
        Ok((Delta::Replace(View::default()), cursor))
    }
}
struct Adapter { source: ModeSource, outbox: Outbox<Command> }
impl Adapter {
    fn new(_: Option<Arc<dyn ModeEngine>>, _: ModeRef) -> Self {
        Self { source: ModeSource, outbox: Outbox::with_max_attempts(|_, _| Outcome::Refused("not_implemented".into()), 1) }
    }
    fn submit(&self, command: Command) -> Ticket { self.outbox.submit(command, "red") }
    fn earlier(&self, _: u64) {}
}
#[cfg(test)]
mod accept;
