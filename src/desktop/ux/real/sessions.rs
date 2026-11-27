use crate::{
    base::{self, Failure, Res},
    desktop::ux::seams::{
        Connection, Controller, Frame, SessionKind, SessionStream, WorkerSession,
    },
    service::{client::Client, protocol::{SteerMessage, SteerRequest}, steer, Snapshot, WireEvent},
};
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

/// While subscribed, the worker waits this long for an event before it checks its commands again.
const EVENT_WAIT_MS: u64 = 100;
/// After the connection is lost, the worker waits this long (or for a command) before it reconnects.
const RECONNECT_WAIT_MS: u64 = 500;
pub(super) struct Entry {
    session: WorkerSession,
    pub(super) frames: Vec<Frame>,
    closed: bool,
    log: Vec<String>,
    gap: Option<u64>,
    ticket: Option<String>,
}
#[derive(Default)]
pub(super) struct State {
    pub(super) entries: HashMap<String, Entry>,
    instance: Option<String>,
    cursor: u64,
    #[cfg(test)]
    pub(super) snapshot_count: usize,
    max_seq: u64,
    connection: Option<Connection>,
}
impl State {
    #[cfg(test)]
    pub(super) fn force_cursor(&mut self, cursor: u64) {
        self.cursor = cursor;
    }
    #[cfg(test)]
    pub(super) fn seed_live(&mut self, snapshot: &Snapshot) {
        self.snapshot(snapshot);
        self.connection = Some(Connection::Live);
    }
    pub(super) fn frames(&self, id: &str, after: u64) -> Res<Vec<Frame>> {
        let entry = self.entries.get(id)
            .ok_or_else(|| Failure::new("not_found", "Session not found"))?;
        if entry.frames.last().is_some_and(|frame| after < frame.seq)
            && entry.gap.is_some_and(|boundary| after <= boundary)
        {
            return Err(Failure::new("gap", "The service log was truncated; some session frames may be missing."));
        }
        let frames: Vec<_> = entry.frames.iter().filter(|f| f.seq > after).cloned().collect();
        crate::desktop::perf::session_frames(id, &frames);
        Ok(frames)
    }
    pub(super) fn snapshot(&mut self, snapshot: &Snapshot) {
        #[cfg(test)]
        { self.snapshot_count += 1; }
        let previous_cursor = self.cursor;
        let changed = self
            .instance
            .as_deref()
            .is_some_and(|i| i != snapshot.instance);
        self.instance = Some(snapshot.instance.clone());
        self.cursor = snapshot.cursor;
        let mut old = std::mem::take(&mut self.entries);
        for wish in &snapshot.wishes {
            let Some(id) = &wish.session else { continue };
            let previous = old.remove(id);
            let closed = wish.state == "ended";
            let (mut frames, previous_log, mut gap, ticket) = previous
                .map(|entry| {
                    let ticket = if changed || closed || entry.session.run != wish.handle {
                        None
                    } else {
                        entry.ticket
                    };
                    (entry.frames, entry.log, entry.gap, ticket)
                })
                .unwrap_or_default();
            let log: Vec<String> = wish
                .log
                .iter()
                .filter(|r| r.source == "assistant")
                .map(|r| r.text.clone())
                .collect();
            // Logs are bounded by the service; retain their largest overlapping suffix.
            let overlap = if changed {
                0
            } else {
                (0..=previous_log.len().min(log.len()))
                    .rev()
                    .find(|&n| previous_log[previous_log.len() - n..] == log[..n])
                    .unwrap_or(0)
            };
            // The cursor is global, so even a large advance can consist of
            // unrelated events. A repeating log can have multiple plausible
            // overlaps, however, and a capacity-sized advance could have
            // replaced it entirely.
            if !changed && !previous_log.is_empty() && wish.log.len() == 2000
                && snapshot.cursor > previous_cursor
                && (overlap == 0
                    || (snapshot.cursor - previous_cursor >= wish.log.len() as u64
                        && (1..overlap).any(|n| previous_log[previous_log.len() - n..] == log[..n])))
            {
                let boundary = frames.last().map_or(0, |frame| frame.seq);
                gap = Some(gap.map_or(boundary, |old| old.max(boundary)));
            }
            for text in &log[overlap..] {
                self.max_seq += 1;
                frames.push(Frame {
                    seq: self.max_seq,
                    text: text.clone(),
                });
            }
            self.entries.insert(
                id.clone(),
                Entry {
                    session: WorkerSession {
                        id: id.clone(),
                        run: wish.handle.clone(),
                        unit: None,
                        title: wish.text.clone(),
                        kind: SessionKind::Terminal,
                    },
                    frames,
                    closed,
                    log,
                    gap,
                    ticket,
                },
            );
        }
    }
    pub(super) fn event(&mut self, event: &WireEvent) -> bool {
        if self.instance.as_deref() != Some(&event.instance) {
            return false;
        }
        if event.seq <= self.cursor {
            return true;
        }
        if event.seq != self.cursor + 1 {
            return false;
        }
        self.cursor = event.seq;
        if let Some(entry) = event
            .session
            .as_ref()
            .and_then(|id| self.entries.get_mut(id))
        {
            if event.kind == "text" {
                if let Some(text) = event.data["text"].as_str() {
                    self.max_seq += 1;
                    entry.frames.push(Frame {
                        seq: self.max_seq,
                        text: text.into(),
                    });
                    entry.log.push(text.into());
                    if entry.log.len() > 2000 {
                        entry.log.remove(0);
                    }
                }
            }
        }
        true
    }
}
enum Command {
    Reconnect,
    Stop,
}
pub struct ServiceSessions {
    home: PathBuf,
    pub(super) state: Arc<Mutex<State>>,
    worker: Mutex<Option<(mpsc::Sender<Command>, JoinHandle<()>)>>,
    steer_client: String,
    steer_operation: Mutex<()>,
}
impl ServiceSessions {
    pub fn new(home: PathBuf) -> Self {
        Self {
            home,
            state: Arc::new(Mutex::new(State::default())),
            worker: Mutex::new(None),
            steer_client: format!("desktop-{}", base::unique()),
            steer_operation: Mutex::new(()),
        }
    }
    fn steer(&self, request: SteerRequest) -> Res<crate::service::protocol::SteerReply> {
        steer::request(&self.home, &SteerMessage { request, client: self.steer_client.clone() })
    }

    fn check_ticket(&self, id: &str, ticket: &str) -> Res<()> {
        let state = self.state.lock().unwrap();
        let entry = live_entry(&state, id)?;
        if entry.ticket.as_deref() != Some(ticket) {
            return Err(Failure::new("not_controller", "Control not granted"));
        }
        Ok(())
    }

    fn start(&self) {
        let mut worker = self.worker.lock().unwrap();
        if worker.is_none() {
            let (tx, rx) = mpsc::channel();
            let home = self.home.clone();
            let state = self.state.clone();
            *worker = Some((tx, thread::spawn(move || run(home, state, rx))));
        }
    }
}
fn run(home: PathBuf, state: Arc<Mutex<State>>, commands: mpsc::Receiver<Command>) {
    loop {
        state.lock().unwrap().connection = Some(Connection::Connecting);
        let connected = Client::connect(&home)
            .and_then(|client| client.snapshot().map(|snapshot| (client, snapshot)));
        if let Ok((client, snapshot)) = connected {
            let after = {
                let mut s = state.lock().unwrap();
                s.snapshot(&snapshot);
                s.cursor
            };
            let mut after = after;
            let subscription = loop {
                match client.subscribe(after) {
                    Ok(sub) => break Some(sub),
                    Err(e) if e.kind == "gap" => match client.snapshot() {
                        Ok(snapshot) => {
                            let mut s = state.lock().unwrap();
                            s.snapshot(&snapshot);
                            s.cursor = snapshot.cursor;
                            after = s.cursor;
                        }
                        Err(_) => break None,
                    },
                    Err(_) => break None,
                }
            };
            if let Some(subscription) = subscription {
                state.lock().unwrap().connection = Some(Connection::Live);
                loop {
                    match commands.try_recv() {
                        Ok(Command::Stop) | Err(mpsc::TryRecvError::Disconnected) => return,
                        Ok(Command::Reconnect) => break,
                        Err(mpsc::TryRecvError::Empty) => {}
                    }
                    match subscription.recv_timeout(Duration::from_millis(EVENT_WAIT_MS)) {
                        Ok(Some(event)) => {
                            let refresh = {
                                let s = state.lock().unwrap();
                                event.kind != "text"
                                    || event
                                        .session
                                        .as_ref()
                                        .is_some_and(|id| !s.entries.contains_key(id))
                                    || s.instance.as_deref() != Some(&event.instance)
                            };
                            if refresh || !state.lock().unwrap().event(&event) {
                                if let Ok(snapshot) = client.snapshot() {
                                    state.lock().unwrap().snapshot(&snapshot);
                                }
                                // Re-subscribe at the snapshot cursor: it already includes
                                // everything through that point, including events in flight.
                                break;
                            }
                        }
                        Ok(None) => {}
                        Err(_) => break,
                    }
                }
            }
        }
        state.lock().unwrap().connection = Some(Connection::Lost);
        match commands.recv_timeout(Duration::from_millis(RECONNECT_WAIT_MS)) {
            Ok(Command::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Ok(Command::Reconnect) | Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}
impl Drop for ServiceSessions {
    fn drop(&mut self) {
        if let Some((tx, worker)) = self.worker.get_mut().unwrap().take() {
            let _ = tx.send(Command::Stop);
            let _ = worker.join();
        }
        let owned_sessions: Vec<_> = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entries
            .iter()
            .filter(|(_, entry)| entry.ticket.is_some())
            .map(|(id, _)| id.clone())
            .collect();
        for wish in owned_sessions {
            let _ = self.steer(SteerRequest::ReleaseToDaemon { wish });
        }
    }
}
fn live_entry<'a>(state: &'a State, id: &str) -> Res<&'a Entry> {
    let entry = state.entries.get(id)
        .ok_or_else(|| Failure::new("not_found", "Session not found"))?;
    if entry.closed {
        return Err(Failure::new("not_running", "Session has ended"));
    }
    if state.connection != Some(Connection::Live) {
        return Err(Failure::new("service_unavailable", "Session is disconnected"));
    }
    Ok(entry)
}
impl SessionStream for ServiceSessions {
    fn sessions(&self) -> Vec<WorkerSession> {
        self.start();
        let mut v: Vec<_> = self
            .state
            .lock()
            .unwrap()
            .entries
            .values()
            .map(|e| e.session.clone())
            .collect();
        v.sort_by(|a, b| a.id.cmp(&b.id));
        v
    }
    fn frames(&self, id: &str, after: u64) -> Res<Vec<Frame>> {
        self.start();
        self.state.lock().unwrap().frames(id, after)
    }
    fn connection(&self, id: &str) -> Connection {
        self.start();
        let s = self.state.lock().unwrap();
        match s.entries.get(id) {
            Some(e) if e.closed => Connection::Closed,
            Some(_) => s.connection.unwrap_or(Connection::Connecting),
            None if s.instance.is_none() => s.connection.unwrap_or(Connection::Connecting),
            None => Connection::Closed,
        }
    }
    fn controller(&self, id: &str) -> Controller {
        let state = self.state.lock().unwrap();
        match state.entries.get(id).and_then(|entry| entry.ticket.clone()) {
            Some(ticket) => Controller::You { ticket },
            None => Controller::Worker,
        }
    }
    fn request_takeover(&self, id: &str) -> Res<String> {
        let _operation = self.steer_operation.lock().unwrap();
        let (instance, handle) = {
            let state = self.state.lock().unwrap();
            let entry = live_entry(&state, id)?;
            if entry.ticket.is_some() {
                return Err(Failure::new("busy", "Control already granted"));
            }
            (state.instance.clone(), entry.session.run.clone())
        };
        self.steer(SteerRequest::AttachSteer { wish: id.into() })?;
        {
            let mut state = self.state.lock().unwrap();
            if state.instance == instance && state.connection == Some(Connection::Live) {
                if let Some(entry) = state.entries.get_mut(id)
                    .filter(|entry| !entry.closed && entry.session.run == handle)
                {
                    let ticket = base::unique();
                    entry.ticket = Some(ticket.clone());
                    return Ok(ticket);
                }
            }
        }
        let message = match self.steer(SteerRequest::ReleaseToDaemon { wish: id.into() }) {
            Ok(_) => "The session changed during take-over".into(),
            Err(error) => format!(
                "The session changed during take-over. Could not release control: {}",
                error.message
            ),
        };
        Err(Failure::new("session_changed", message))
    }
    fn send_input(&self, id: &str, ticket: &str, text: &str) -> Res<()> {
        let _operation = self.steer_operation.lock().unwrap();
        self.check_ticket(id, ticket)?;
        let reply = self.steer(SteerRequest::InjectInterjection { wish: id.into(), text: text.into() })?;
        if reply.interjection.is_none() {
            return Err(Failure::new("protocol", "The service did not confirm the input"));
        }
        Ok(())
    }
    fn hand_back(&self, id: &str, ticket: &str) -> Res<()> {
        let _operation = self.steer_operation.lock().unwrap();
        self.check_ticket(id, ticket)?;
        self.steer(SteerRequest::ReleaseToDaemon { wish: id.into() })?;
        if let Some(entry) = self.state.lock().unwrap().entries.get_mut(id) {
            entry.ticket = None;
        }
        Ok(())
    }
    fn reconnect(&self, id: &str) -> Res<()> {
        self.start();
        if !self.state.lock().unwrap().entries.contains_key(id) {
            return Err(Failure::new("not_found", "Session not found"));
        }
        if let Some((tx, _)) = self.worker.lock().unwrap().as_ref() {
            tx.send(Command::Reconnect)
                .map_err(|_| Failure::new("service_unavailable", "Subscription stopped"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod perf_tests {
    use super::*;
    use crate::desktop::perf::tests::{assert_attributed, PerfLog};

    #[test]
    fn session_attributes_exactly_one_transcript_append() {
        let log = PerfLog::new();
        let mut state = State::default();
        let snapshot = serde_json::from_value(serde_json::json!({
            "instance":"instance","cursor":0,"login_start":false,
            "wishes":[{"key":"wish","handle":"wish","session":"s1","text":"session",
            "cwd":".","started_unix":0,"state":"running","ending":"","log":[]}]
        })).unwrap();
        state.seed_live(&snapshot);
        assert!(state.frames("s1", 0).unwrap().is_empty());
        let event = WireEvent {
            seq: 1, instance: "instance".into(), handle: "wish".into(),
            session: Some("s1".into()), kind: "text".into(),
            data: serde_json::json!({"text":"new transcript line"}),
        };
        assert!(state.event(&event));
        assert!(state.event(&event));
        assert_eq!(state.frames("s1", 0).unwrap().len(), 1);
        assert!(state.frames("s1", 1).unwrap().is_empty());
        assert_attributed(&log, "session", 1);
    }
}
