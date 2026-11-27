use axiom::base::ipc::{self, Conn, Listener};
use serde_json::{json, Value};
use std::{
    io::BufReader,
    path::Path,
    sync::{mpsc, Arc, Mutex},
    thread::{self, JoinHandle},
    time::Duration,
};

pub(super) const SESSION_ID: &str = "s1";
const SEED_LINES: u64 = 80;

/// The real desktop subscription reads a private IPC endpoint with synthetic transcript traffic.
pub(super) struct SessionFeed {
    events: Arc<Mutex<Vec<Value>>>,
    stop: mpsc::Sender<()>,
    worker: Option<JoinHandle<()>>,
}

impl SessionFeed {
    pub(super) fn start(home: &Path) -> Self {
        let listener = Listener::bind(&ipc::endpoint_for(home).unwrap()).unwrap();
        let log: Vec<_> = (0..SEED_LINES)
            .map(|n| json!({"time_ms":0,"source":"assistant","text":format!("Session line {n}\n"),"level":"info"}))
            .collect();
        let snapshot = json!({"ok":true,"snapshot":{
            "instance":"f3-session","cursor":0,"login_start":false,"wishes":[
                {"key":super::WISH,"handle":super::WISH,"session":SESSION_ID,"text":"Session fixture",
                 "cwd":home,"started_unix":0,"state":"running","ending":"","log":log}
            ]
        }});
        let events = Arc::new(Mutex::new(Vec::new()));
        let published = events.clone();
        let (stop, commands) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut subscribers: Vec<(usize, Conn)> = Vec::new();
            while matches!(commands.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                if let Some(conn) = listener.accept_timeout(Duration::from_millis(10)).unwrap() {
                    let mut reader = BufReader::new(conn);
                    if let Ok(Some(request)) = ipc::read_json(&mut reader, 4096) {
                        let mut conn = reader.into_inner();
                        match request["op"].as_str() {
                            Some("hello") => { let _ = ipc::write_json(&mut conn, &json!({"ok":true,"version":1})); }
                            Some("snapshot" | "status") => { let _ = ipc::write_json(&mut conn, &snapshot); }
                            Some("subscribe") => {
                                let after = request["after"].as_u64().unwrap() as usize;
                                if ipc::write_json(&mut conn, &json!({"ok":true})).is_ok() {
                                    subscribers.push((after, conn));
                                }
                            }
                            _ => { let _ = ipc::write_json(&mut conn, &json!({"ok":false})); }
                        }
                    }
                }
                let events = published.lock().unwrap();
                subscribers.retain_mut(|(after, conn)| {
                    for event in events.iter().skip(*after) {
                        if ipc::write_json(conn, event).is_err() {
                            return false;
                        }
                        *after += 1;
                    }
                    true
                });
            }
        });
        Self { events, stop, worker: Some(worker) }
    }

    pub(super) fn append(&self, count: usize) -> std::collections::BTreeSet<u64> {
        let mut events = self.events.lock().unwrap();
        (0..count).map(|_| {
            let seq = events.len() as u64 + 1;
            events.push(json!({"seq":seq,"instance":"f3-session","handle":super::WISH,
                "session":SESSION_ID,"kind":"text","data":{"text":format!("Session update {seq}\n")}}));
            // The snapshot lines are delivered before the new wire events.
            SEED_LINES + seq
        }).collect()
    }
}

impl Drop for SessionFeed {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        let worker = self.worker.take().unwrap().join();
        if !thread::panicking() {
            worker.expect("session IPC fixture worker");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axiom::service::Client;

    #[test]
    fn session_fixture_delivers_transcript_updates_over_the_normal_subscription() {
        let home = tempfile::tempdir().unwrap();
        let feed = SessionFeed::start(home.path());
        let client = Client::connect(home.path()).unwrap();
        let snapshot = client.snapshot().unwrap();
        assert_eq!(snapshot.wishes[0].session.as_deref(), Some(SESSION_ID));
        let sub = client.subscribe(snapshot.cursor).unwrap();
        assert_eq!(feed.append(1), [81].into());
        let event = sub.recv_timeout(Duration::from_secs(2)).unwrap().unwrap();
        assert_eq!(event.seq, 1);
        assert_eq!(event.kind, "text");
        assert_eq!(event.data["text"], "Session update 1\n");
    }
}
