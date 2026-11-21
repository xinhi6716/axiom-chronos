use super::protocol::{SteerMessage, SteerReply, SteerRequest};
use crate::base::{self, ipc, Failure, Res};
use std::{env, io::BufReader, path::Path, time::Duration};

const CLI_CLIENT: &str = "AXIOM_STEER_CLIENT";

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
        if session.is_none() && matches!(message.request, SteerRequest::ReleaseToDaemon { .. }) {
            base::require_slug("steering client", &message.client)?;
            self.owner = None;
            return Ok(SteerReply { interjection: None });
        }
        let session = session.ok_or_else(|| Failure::new("not_running", "wish is not running"))?;
        base::require_slug("steering client", &message.client)?;
        if !matches!(message.request, SteerRequest::InjectInterjection { .. })
            && self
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
                validate_text(text)?;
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

fn validate_text(text: &str) -> Res<()> {
    let text = text.trim();
    if text.is_empty() || text.starts_with('<') {
        return Err(Failure::new(
            "invalid_argument",
            "expected user interjection text",
        ));
    }
    Ok(())
}

fn cli_client() -> Res<Option<String>> {
    match env::var(CLI_CLIENT) {
        Ok(id) => {
            base::require_slug(CLI_CLIENT, &id)?;
            Ok(Some(id))
        }
        Err(env::VarError::NotPresent) => Ok(None),
        Err(env::VarError::NotUnicode(_)) => Err(Failure::new(
            "invalid_argument",
            format!("invalid {CLI_CLIENT}"),
        )),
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
        ("steer", Some(text)) => {
            validate_text(&text)?;
            Ok(SteerRequest::InjectInterjection { wish, text })
        }
        ("release", None) => Ok(SteerRequest::ReleaseToDaemon { wish }),
        _ => Err(invalid()),
    }
}

pub fn command(cmd: &str, args: &[String]) -> i32 {
    let result = parse(cmd, args).and_then(|op| {
        let home = base::axiom_home()?;
        let attaching = matches!(op, SteerRequest::AttachSteer { .. });
        let client = cli_client()?;
        let anonymous = client.is_none();
        let message = SteerMessage {
            request: op,
            client: client.unwrap_or_else(|| format!("cli-{}", base::unique())),
        };
        let reply = request(&home, &message).map_err(|mut error| {
            if anonymous
                && !attaching
                && matches!(error.kind.as_str(), "attached_elsewhere" | "not_attached")
            {
                error.message.push_str(&format!(
                    ". Set {CLI_CLIENT} to the identity printed by attach"
                ));
            }
            error
        })?;
        if attaching {
            println!("{}", message.client);
        }
        Ok(reply)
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
