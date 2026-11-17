use super::protocol::{SteerMessage, SteerReply, SteerRequest};
use crate::base::{self, ipc, Failure, Res};
use std::{fs, io::BufReader, path::Path, time::Duration};

#[derive(Default)]
pub struct Steering {
    owner: Option<String>,
}

impl Steering {
    /// One handler per live wish. The server resolves the request's wish to its running session.
    pub fn handle(
        &mut self,
        home: &Path,
        session: Option<&str>,
        message: &SteerMessage,
    ) -> Res<SteerReply> {
        let session = session.ok_or_else(|| Failure::new("not_running", "wish is not running"))?;
        base::require_slug("steering client", &message.client)?;
        if self
            .owner
            .as_ref()
            .is_some_and(|owner| owner != &message.client)
        {
            return Err(Failure::new(
                "attached_elsewhere",
                "another client is steering this wish",
            ));
        }
        let interjection = match &message.request {
            SteerRequest::AttachSteer { .. } => {
                if self.owner.is_none() {
                    self.owner = Some(message.client.clone());
                }
                None
            }
            SteerRequest::ReleaseToDaemon { .. } => {
                self.owner = None;
                None
            }
            SteerRequest::InjectInterjection { text, .. } => {
                if self.owner.is_none() {
                    return Err(Failure::new(
                        "not_attached",
                        "attach before steering this wish",
                    ));
                }
                if text.trim().is_empty() || text.trim_start().starts_with('<') {
                    return Err(Failure::new(
                        "invalid_argument",
                        "expected user interjection text",
                    ));
                }
                let (id, _) = crate::engine::interjections::submit(home, session, text)?
                    .ok_or_else(|| {
                        Failure::new("not_found", "session has no interjection store")
                    })?;
                Some(id)
            }
        };
        Ok(SteerReply { interjection })
    }
}

pub fn request(home: &Path, message: &SteerMessage) -> Res<SteerReply> {
    let unavailable = |e: Failure| Failure::new("service_unavailable", e.message);
    let endpoint = ipc::endpoint_for(home).map_err(unavailable)?;
    let mut conn = ipc::Conn::connect(&endpoint, Duration::from_secs(2)).map_err(unavailable)?;
    let wire = serde_json::to_value(message).map_err(protocol)?;
    ipc::write_json(&mut conn, &wire)?;
    let response = ipc::read_json(&mut BufReader::new(conn), 4 * 1024 * 1024)?
        .ok_or_else(|| Failure::new("service_unavailable", "service disconnected"))?;
    if response["ok"] != true {
        return Err(Failure::new(
            response["error"]["kind"].as_str().unwrap_or("protocol"),
            response["error"]["message"]
                .as_str()
                .unwrap_or("invalid response"),
        ));
    }
    serde_json::from_value(response).map_err(protocol)
}

fn protocol(error: serde_json::Error) -> Failure {
    Failure::new("protocol", error.to_string())
}

fn io(error: std::io::Error) -> Failure {
    Failure::new("io", error.to_string())
}

fn cli_client(home: &Path) -> Res<String> {
    let dir = home.join("service/steer-cli");
    fs::create_dir_all(&dir).map_err(io)?;
    let _lock = crate::orch::lock_store(&dir)?;
    let path = dir.join("identity");
    match fs::read_to_string(&path) {
        Ok(id) => {
            base::require_slug("steering client", &id)?;
            Ok(id)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let id = format!("cli-{}", base::unique());
            base::atomic_write(&path, id.as_bytes()).map_err(io)?;
            Ok(id)
        }
        Err(e) => Err(io(e)),
    }
}

fn parse(cmd: &str, args: &[String]) -> Res<SteerRequest> {
    let invalid = || {
        Failure::new(
            "invalid_argument",
            "expected --wish <id> and --text <text> for steer only",
        )
    };
    let mut wish = None;
    let mut text = None;
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--wish" if wish.is_none() => wish = Some(args.next().ok_or_else(invalid)?.clone()),
            "--text" if text.is_none() => text = Some(args.next().ok_or_else(invalid)?.clone()),
            _ => return Err(invalid()),
        }
    }
    let wish = wish.ok_or_else(invalid)?;
    base::require_slug("wish", &wish)?;
    match (cmd, text) {
        ("attach", None) => Ok(SteerRequest::AttachSteer { wish }),
        ("steer", Some(text)) if !text.trim().is_empty() => {
            Ok(SteerRequest::InjectInterjection { wish, text })
        }
        ("release", None) => Ok(SteerRequest::ReleaseToDaemon { wish }),
        _ => Err(invalid()),
    }
}

pub fn command(cmd: &str, args: &[String]) -> i32 {
    let result = parse(cmd, args).and_then(|op| {
        let home = base::axiom_home();
        let client = cli_client(&home)?;
        request(
            &home,
            &SteerMessage {
                request: op,
                client,
            },
        )
    });
    match result {
        Ok(reply) => {
            if let Some(id) = reply.interjection {
                println!("{id}");
            }
            0
        }
        Err(e) => {
            eprintln!("axiom: {cmd}: {}: {}", e.kind, e.message);
            if e.kind == "invalid_argument" {
                2
            } else {
                1
            }
        }
    }
}
