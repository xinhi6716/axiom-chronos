use crate::{
    base::{Failure, Res},
    paper::locator::{canonical, encode_component},
    seams::FakeClock,
};
use serde::Deserialize;
use std::{
    collections::HashMap,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::Ordering,
        Arc, Mutex,
    },
    time::Duration,
};

pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub timeout: Duration,
    openalex_credentials: OpenAlexCredentials,
}
impl HttpRequest {
    pub fn new(url: &str, timeout: Duration) -> Self {
        Self {
            url: canonical(url).into_owned(),
            headers: Vec::new(),
            timeout,
            openalex_credentials: OpenAlexCredentials::default(),
        }
    }

    pub(super) fn with_openalex_credentials(mut self, credentials: &OpenAlexCredentials) -> Self {
        self.openalex_credentials = credentials.clone();
        self
    }

    pub(super) fn contains_credentials(&self, bytes: &[u8]) -> bool {
        self.matches_credentials(bytes, "")
    }

    pub(super) fn echoes_credentials(&self, bytes: &[u8]) -> bool {
        self.matches_credentials(bytes, "mailto=")
    }

    fn matches_credentials(&self, bytes: &[u8], mailto_prefix: &str) -> bool {
        self.openalex_credentials.params().any(|(name, value)| {
            let prefix = if name == "mailto" { mailto_prefix } else { "" };
            let raw = format!("{prefix}{value}");
            let encoded = format!("{prefix}{}", encode_component(value));
            bytes.windows(raw.len()).any(|w| w == raw.as_bytes())
                || bytes
                    .windows(encoded.len())
                    .any(|w| w.eq_ignore_ascii_case(encoded.as_bytes()))
        })
    }
}

#[derive(Clone, Default)]
pub(super) struct OpenAlexCredentials {
    pub mailto: Option<String>,
    pub api_key: Option<String>,
}
impl OpenAlexCredentials {
    fn params(&self) -> impl Iterator<Item = (&'static str, &str)> {
        [
            ("mailto", self.mailto.as_deref()),
            ("api_key", self.api_key.as_deref()),
        ]
        .into_iter()
        .filter_map(|(name, value)| value.filter(|v| !v.is_empty()).map(|v| (name, v)))
    }
}
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}
pub trait Transport: Send + Sync {
    fn get(&self, req: &HttpRequest) -> Res<HttpResponse>;
}
pub struct CurlTransport {
    command: Vec<String>,
}
impl CurlTransport {
    pub fn from_env() -> Res<Self> {
        Ok(Self {
            command: crate::base::resolve_command("AXIOM_CURL_CMD", "curl")?,
        })
    }
}
impl Transport for CurlTransport {
    fn get(&self, req: &HttpRequest) -> Res<HttpResponse> {
        let locator = canonical(&req.url);
        let mut params = req.openalex_credentials.params().peekable();
        let authenticated = params.peek().is_some();
        let mut config = String::new();
        if authenticated {
            if !locator.starts_with("https://api.openalex.org/") {
                return Err(Failure::new("http", "invalid OpenAlex API origin"));
            }
            let (base, fragment) = locator.split_once('#').unwrap_or((&locator, ""));
            let mut url = base.to_owned();
            let mut separator = if base.contains('?') { '&' } else { '?' };
            for (name, value) in params {
                url.push(separator);
                url.push_str(name);
                url.push('=');
                url.push_str(&encode_component(value));
                separator = '&';
            }
            if !fragment.is_empty() {
                url.push('#');
                url.push_str(fragment);
            }
            config.push_str(&format!("url = {}\n", curl_quote(&url)));
        }
        for (name, value) in &req.headers {
            config.push_str(&format!(
                "header = {}\n",
                curl_quote(&format!("{name}: {value}"))
            ));
        }
        let mut cmd = crate::base::proc::command(&self.command);
        cmd.args([
            "--disable",
            "--globoff",
            "-sS",
            "-L",
            "--max-time",
            &req.timeout.as_secs_f64().to_string(),
        ])
        .args([
            "-D",
            "-",
            "-w",
            "\n%{size_header}:%{size_download}\nAXIOM_CURL_STATUS:%{http_code}",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        if !config.is_empty() {
            cmd.args(["--config", "-"]).stdin(Stdio::piped());
        }
        if !authenticated {
            cmd.arg("--").arg(locator.as_ref());
        }
        // Curl diagnostics can include the authenticated URL.
        let mut child = cmd
            .spawn()
            .map_err(|e| Failure::new("http", e.to_string()))?;
        // Curl reads the config to EOF before starting the transfer.
        let config_written = child
            .stdin
            .take()
            .map(|mut stdin| stdin.write_all(config.as_bytes()))
            .transpose();
        let out = child
            .wait_with_output()
            .map_err(|e| Failure::new("http", e.to_string()))?;
        if !out.status.success() {
            return Err(Failure::new(
                "http",
                format!("curl failed ({})", out.status),
            ));
        }
        config_written.map_err(|_| Failure::new("http", "could not send curl configuration"))?;
        curl_response(&out.stdout)
    }
}

fn curl_quote(value: &str) -> String {
    serde_json::to_string(value).expect("string serializes")
}

impl CurlTransport {
    pub(crate) fn gemini_json(
        url: &str,
        body: &serde_json::Value,
        timeout: Duration,
        stop: &std::sync::atomic::AtomicBool,
    ) -> Res<serde_json::Value> {
        use std::{io::{Read, Write}, process::Stdio, time::Instant};
        if !url.starts_with("https://generativelanguage.googleapis.com/") {
            return Err(Failure::new("http", "invalid Gemini API origin"));
        }
        let key = std::env::var("GEMINI_API_KEY")
            .ok()
            .filter(|key| !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')))
            .ok_or_else(|| Failure::new("argon_credentials", "set GEMINI_API_KEY to enable the Argon API transport"))?;
        let config = format!(
            "header = \"x-goog-api-key: {key}\"\nheader = \"Content-Type: application/json\"\ndata-binary = {}\n",
            serde_json::to_string(&body.to_string()).expect("JSON string serializes"),
        );
        let transport = Self::from_env()?;
        let mut cmd = crate::base::proc::command(&transport.command);
        cmd.args([
            "--disable", "--silent", "--proto", "=https",
            "--config", "-", "--max-time", &timeout.as_secs_f64().to_string(),
            "--write-out", "\nAXIOM_CURL_STATUS:%{http_code}", "--", url,
        ])
        .env_remove("GEMINI_API_KEY")
        .env_remove("GOOGLE_API_KEY")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
        if stop.load(Ordering::SeqCst) {
            return Err(Failure::new("cancelled", "council cancelled"));
        }
        let mut child = crate::base::proc::spawn_group(&mut cmd)
            .map_err(|_| Failure::new("http", "could not launch curl for the Gemini API"))?;
        let mut input = child.stdin.take().expect("piped curl stdin");
        let mut output = child.stdout.take().expect("piped curl stdout");
        let start = Instant::now();
        let bytes = std::thread::scope(|scope| {
            let writer = scope.spawn(move || input.write_all(config.as_bytes()));
            let reader = scope.spawn(move || {
                let mut bytes = Vec::new();
                output.read_to_end(&mut bytes).map(|_| bytes)
            });
            let status = loop {
                if stop.load(Ordering::SeqCst) || start.elapsed() >= timeout {
                    let _ = crate::base::proc::terminate_tree(&mut child);
                    return Err(if stop.load(Ordering::SeqCst) {
                        Failure::new("cancelled", "council cancelled")
                    } else {
                        Failure::new("timeout", "Gemini API timed out")
                    });
                }
                match child.try_wait() {
                    Ok(Some(status)) => break status,
                    Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                    Err(_) => {
                        let _ = crate::base::proc::terminate_tree(&mut child);
                        return Err(Failure::new("http", "could not wait for curl"));
                    }
                }
            };
            if status.code() == Some(28) {
                return Err(Failure::new("timeout", "Gemini API timed out"));
            }
            if !status.success() || !writer.join().is_ok_and(|result| result.is_ok()) {
                return Err(Failure::new("http", "curl failed during the Gemini API request"));
            }
            reader.join().ok().and_then(Result::ok)
                .ok_or_else(|| Failure::new("http", "could not read the Gemini API reply"))
        })?;
        let (body, status) = curl_body(&bytes)?;
        match status {
            200..=299 => {},
            403 => return Err(Failure::new("forbidden", "Gemini API denied access (HTTP 403)")),
            429 => return Err(Failure::new("quota", "Gemini API returned HTTP 429")),
            _ => return Err(Failure::new("http", format!("Gemini API returned HTTP {status}"))),
        }
        let reply: serde_json::Value = serde_json::from_slice(body)
            .map_err(|_| Failure::new("http", "invalid Gemini API response"))?;
        if reply.to_string().contains(&key) {
            return Err(Failure::new("http", "Gemini API response contained credentials"));
        }
        Ok(reply)
    }
}

fn curl_body(output: &[u8]) -> Res<(&[u8], u16)> {
    const MARKER: &[u8] = b"\nAXIOM_CURL_STATUS:";
    let at = output.len().checked_sub(MARKER.len() + 3)
        .ok_or_else(|| Failure::new("http", "invalid HTTP status"))?;
    let (body, suffix) = output.split_at(at);
    let status = suffix.strip_prefix(MARKER)
        .filter(|code| code.iter().all(u8::is_ascii_digit))
        .and_then(|code| std::str::from_utf8(code).ok())
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| Failure::new("http", "invalid HTTP status"))?;
    Ok((body, status))
}

fn curl_response(output: &[u8]) -> Res<HttpResponse> {
    let (output, status) = curl_body(output)?;
    let invalid_sizes = || Failure::new("http", "invalid curl response sizes");
    let mut parts = output.rsplitn(2, |&byte| byte == b'\n');
    let (header_len, body_len) = parts
        .next()
        .and_then(|line| std::str::from_utf8(line).ok())
        .and_then(|line| line.split_once(':'))
        .and_then(|(head, body)| Some((head.parse::<usize>().ok()?, body.parse::<usize>().ok()?)))
        .ok_or_else(invalid_sizes)?;
    // curl emits all status lines and headers before the final body, then any trailers.
    let (head, rest) = parts
        .next()
        .and_then(|bytes| bytes.split_at_checked(header_len))
        .ok_or_else(invalid_sizes)?;
    let (body, trailers) = rest.split_at_checked(body_len).ok_or_else(invalid_sizes)?;
    let head = String::from_utf8_lossy(head);
    let trailers = String::from_utf8_lossy(trailers);
    let mut headers = Vec::new();
    for line in head.lines().chain(trailers.lines()) {
        if line.starts_with("HTTP/") {
            headers.clear();
        } else if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    Ok(HttpResponse {
        status,
        headers,
        body: body.to_vec(),
    })
}
pub struct Offline;
impl Transport for Offline {
    fn get(&self, _: &HttpRequest) -> Res<HttpResponse> {
        Err(Failure::new("offline", "network disabled"))
    }
}
#[derive(Deserialize)]
struct Canned {
    url: String,
    status: u16,
    file: String,
    #[serde(default)]
    headers: HashMap<String, String>,
}
pub struct CannedTransport {
    dir: PathBuf,
    entries: Vec<Canned>,
    state: Mutex<(Vec<String>, HashMap<String, usize>)>,
}
impl CannedTransport {
    pub fn from_dir(dir: &Path) -> Res<Self> {
        let data =
            std::fs::read(dir.join("index.json")).map_err(|e| Failure::new("io", e.to_string()))?;
        let entries =
            serde_json::from_slice(&data).map_err(|e| Failure::new("json", e.to_string()))?;
        Ok(Self {
            dir: dir.to_owned(),
            entries,
            state: Mutex::new((Vec::new(), HashMap::new())),
        })
    }
    pub fn requests(&self) -> Vec<String> {
        self.state.lock().unwrap().0.clone()
    }
}
impl Transport for CannedTransport {
    fn get(&self, req: &HttpRequest) -> Res<HttpResponse> {
        let mut state = self.state.lock().unwrap();
        state.0.push(req.url.clone());
        let idx = state.1.entry(req.url.clone()).or_default();
        let entry = self
            .entries
            .iter()
            .filter(|e| e.url == req.url)
            .nth(*idx)
            .ok_or_else(|| Failure::new("http", format!("no canned response for {}", req.url)))?;
        *idx += 1;
        let body = std::fs::read(self.dir.join(&entry.file))
            .map_err(|e| Failure::new("io", e.to_string()))?;
        Ok(HttpResponse {
            status: entry.status,
            headers: entry
                .headers
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            body,
        })
    }
}
pub trait Pause: Send + Sync {
    fn pause(&self, d: Duration);
}
pub struct RealPause;
impl Pause for RealPause {
    fn pause(&self, d: Duration) {
        std::thread::sleep(d);
    }
}
pub struct ClockPause(pub Arc<FakeClock>);
impl Pause for ClockPause {
    fn pause(&self, d: Duration) {
        self.0
            .advance(i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
    }
}

#[cfg(test)]
mod tests {
    use super::{CurlTransport, HttpRequest, HttpResponse, Offline, OpenAlexCredentials, Transport};
    use crate::{
        paper::{
            cache::{Cache, FetchMode},
            http::ClockPause,
            journals::openalex::OpenAlex,
        },
        seams::FakeClock,
    };
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        path::Path,
        sync::Arc,
        time::Duration,
    };

    const EMAIL: &str = "sentinel@invalid";
    const ENCODED_EMAIL: &str = "sentinel%40invalid";
    const KEY: &str = "SENTINEL-KEY-123";

    fn assert_clean(surface: &str, text: &str) {
        assert!(
            [EMAIL, ENCODED_EMAIL, KEY]
                .iter()
                .all(|s| !text.contains(s)),
            "{surface} must not contain credentials"
        );
    }

    fn fake_curl(script: &Path, source: &str) -> CurlTransport {
        fs::write(script, source).unwrap();
        let python = std::env::var("AXIOM_TEST_PYTHON")
            .ok()
            .or_else(|| crate::base::on_path("python"))
            .expect("Python for fake curl");
        CurlTransport {
            command: vec![python, script.to_string_lossy().into_owned()],
        }
    }

    #[test]
    fn curl_search_keeps_credentials_off_public_surfaces() {
        let scratch = tempfile::tempdir().unwrap();
        let transport = fake_curl(
            &scratch.path().join("curl.py"),
            r#"
import json, os, pathlib, sys

root = pathlib.Path(__file__).parent
args = sys.argv[1:]
log = root / 'argv.jsonl'
step = len(log.read_text().splitlines()) if log.exists() else 0
with log.open('a') as f:
    f.write(json.dumps(args) + '\n')
if '--config' in args:
    config_arg = args[args.index('--config') + 1]
    from_stdin = config_arg == '-'
    config = sys.stdin.read() if from_stdin else pathlib.Path(config_arg).read_text()
    url = next(line.split('"', 2)[1] for line in config.splitlines() if line.startswith('url '))
else:
    from_stdin = False
    url = args[-1]
destination = args[args.index('-D') + 1]
status = ['200','500','404','000','200','200'][step]
header_bytes = b''
if step == 0:
    header_bytes += ('HTTP/1.1 301 Moved Permanently\r\nLocation: ' + url + '\r\n\r\n').encode()
header_bytes += ('HTTP/1.1 ' + status + '\r\n\r\n').encode()
request_files = []
if destination == '-':
    sys.stdout.buffer.write(header_bytes)
else:
    headers = pathlib.Path(destination)
    headers.write_bytes(header_bytes)
    request_files.append(destination)
if '--config' in args and not from_stdin:
    request_files.append(config_arg)
files = list(root.parent.glob(f'axiom-curl-{os.getppid()}-*'))
files += list(root.rglob('*')) + [pathlib.Path(path) for path in request_files]
sentinels = [b'sentinel' + b'@invalid', b'sentinel' + b'%40invalid', b'SENTINEL-' + b'KEY-123']
has_credentials = False
for path in files:
    if not path.is_file():
        continue
    try:
        contents = path.read_bytes()
    except FileNotFoundError:
        continue
    has_credentials |= any(credential in contents for credential in sentinels)
with (root / 'requests.jsonl').open('a', encoding='utf-8') as f:
    f.write(json.dumps([from_stdin, has_credentials,
                        'mailto=' + sentinels[1].decode() in url, 'api_key=' + sentinels[2].decode() in url,
                        request_files]) + '\n')
if step == 3:
    print(url, file=sys.stderr)
    sys.exit(7)
if step == 0:
    body = b'{"results":[{"id":"https://openalex.org/W1"}]}'
elif step == 4:
    body = b'{"id":"https://openalex.org/W1","display_name":"Work 1"}'
else:
    body = url.encode()
write_out = args[args.index('-w') + 1]
for name, value in [('size_header', len(header_bytes)), ('size_download', len(body)), ('http_code', status)]:
    write_out = write_out.replace('%{' + name + '}', str(value))
sys.stdout.buffer.write(body + write_out.encode())
"#,
        );
        let home = scratch.path().join("home");
        fs::create_dir_all(home.join("paper")).unwrap();
        let settings = home.join("paper/settings.json");
        fs::write(
            &settings,
            serde_json::json!({"contact_email": EMAIL, "openalex_api_key": KEY}).to_string(),
        )
        .unwrap();
        let root = scratch.path().join("cache");
        let clock = Arc::new(FakeClock::new(1_700_000_000_000));
        let cache = Cache::open(&root, clock.clone(), Arc::new(ClockPause(clock))).unwrap();
        let api = OpenAlex::new(&cache, &transport, FetchMode::Online, &home).unwrap();
        fs::remove_file(settings).unwrap();

        assert_eq!(api.search_works("success", 2020, 1).unwrap().len(), 1);
        assert_clean(
            "curl argv",
            &fs::read_to_string(scratch.path().join("argv.jsonl")).unwrap(),
        );
        for (query, kind) in [
            ("server error", "http"),
            ("missing", "not_found"),
            ("curl error", "http"),
        ] {
            let error = api.search_works(query, 2020, 1).unwrap_err();
            assert_eq!(error.kind, kind);
            assert_clean("error text", &error.to_string());
        }
        let work = api.work("W1").unwrap().unwrap();
        let tag = serde_json::to_string(&work.source).unwrap();
        assert_clean("provenance record", &tag);
        assert_eq!(
            work.source.url.as_deref(),
            Some("https://api.openalex.org/works/W1")
        );
        let echoed = api.search_works("echo", 2020, 1).unwrap_err();
        assert_eq!(echoed.message, "OpenAlex response contained credentials");
        assert_clean("echo error text", &echoed.to_string());
        let entries = fs::read_dir(root.join("openalex"))
            .unwrap()
            .map(|f| fs::read_to_string(f.unwrap().path()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 2);
        for entry in entries {
            assert_clean("cache file", &entry);
        }
        let requests = fs::read_to_string(scratch.path().join("requests.jsonl")).unwrap();
        assert_eq!(requests.lines().count(), 6);
        for request in requests.lines() {
            let (from_stdin, has_credentials, sent_email, sent_key, files): (
                bool,
                bool,
                bool,
                bool,
                Vec<String>,
            ) = serde_json::from_str(request).unwrap();
            assert!(
                !has_credentials,
                "curl scratch files must not contain credentials from redirect headers or config"
            );
            assert!(from_stdin, "curl must receive its config on stdin");
            assert!(sent_email && sent_key, "curl must receive both credentials");
            for file in files {
                assert!(!Path::new(&file).exists());
            }
        }
        assert_clean(
            "curl argv",
            &fs::read_to_string(scratch.path().join("argv.jsonl")).unwrap(),
        );
        let curl_file_prefix = format!("axiom-curl-{}-", std::process::id());
        for entry in fs::read_dir(scratch.path().parent().unwrap()).unwrap() {
            let entry = entry.unwrap();
            if entry.file_name().to_string_lossy().starts_with(&curl_file_prefix) {
                assert_clean("curl temp file", &fs::read_to_string(entry.path()).unwrap());
            }
        }
        for entry in fs::read_dir(scratch.path()).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                assert_clean("scratch file", &fs::read_to_string(entry.path()).unwrap());
            }
        }
    }

    #[test]
    fn openalex_caches_public_email_and_rejects_credential_echoes() {
        struct Reply(String);
        impl Transport for Reply {
            fn get(&self, _: &HttpRequest) -> crate::base::Res<HttpResponse> {
                Ok(HttpResponse {
                    status: 200,
                    headers: vec![],
                    body: self.0.as_bytes().to_vec(),
                })
            }
        }

        let scratch = tempfile::tempdir().unwrap();
        let clock = Arc::new(FakeClock::new(1_700_000_000_000));
        let cache = Cache::open(scratch.path(), clock.clone(), Arc::new(ClockPause(clock))).unwrap();
        let credentials = OpenAlexCredentials {
            mailto: Some(EMAIL.into()),
            api_key: Some(KEY.into()),
        };
        let url = "https://api.openalex.org/works/W1";
        let body = serde_json::json!({
            "id": "https://openalex.org/W1",
            "authorships": [{
                "raw_affiliation_strings": [format!("Electronic address: {EMAIL}")]
            }]
        })
        .to_string();
        let fetched = cache
            .get_openalex(url, FetchMode::Online, &Reply(body.clone()), &credentials)
            .expect("a public affiliation email must be accepted");
        assert!(!fetched.from_cache);
        let cached = cache
            .get_openalex(url, FetchMode::OfflineOnly, &Offline, &credentials)
            .expect("a response with a public affiliation email must be cached");
        assert!(cached.from_cache);
        assert_eq!(cached.body, body.as_bytes());

        for (id, echo) in [
            (
                "W2",
                format!("https://api.openalex.org/works?per_page=1&mailto={EMAIL}"),
            ),
            (
                "W3",
                format!("https://api.openalex.org/works?per_page=1&mailto={ENCODED_EMAIL}"),
            ),
            ("W4", format!("request contained {KEY}")),
        ] {
            let url = format!("https://api.openalex.org/works/{id}");
            let reply = Reply(serde_json::json!({"message": echo}).to_string());
            let failure = cache
                .get_openalex(&url, FetchMode::Online, &reply, &credentials)
                .err()
                .expect("a credential echo must be rejected");
            assert_eq!(failure.message, "OpenAlex response contained credentials");
            let miss = cache
                .get_openalex(&url, FetchMode::OfflineOnly, &Offline, &credentials)
                .err()
                .expect("a response echoing a credential must not be cached");
            assert_eq!(miss.kind, "offline_miss");
        }
    }

    #[test]
    fn curl_follows_redirect_and_preserves_body_and_final_headers() {
        let Some(curl) = crate::base::on_path("curl") else {
            return;
        };
        const BODY: &[u8] = b"HTTP/1.1 200 OK\r\n\r\n\0body\nAXIOM_CURL_STATUS:123\xff";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let mut headers_received = Vec::new();
            for path in ["/start", "/final"] {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(&format!("GET {path} ")));
                let mut has_header = false;
                loop {
                    line.clear();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    has_header |= line.trim_end().eq_ignore_ascii_case("x-test: value");
                }
                headers_received.push(has_header);
                if path == "/start" {
                    write!(stream, "HTTP/1.1 302 Found\r\nLocation: http://{address}/final\r\nRetry-After: 99\r\nContent-Length: 7\r\nConnection: close\r\n\r\nignored").unwrap();
                } else {
                    write!(stream, "HTTP/1.1 103 Early Hints\r\nLink: </hint>\r\n\r\nHTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\nTransfer-Encoding: chunked\r\nTrailer: X-Trailer\r\nConnection: close\r\n\r\n{:x}\r\n", BODY.len()).unwrap();
                    stream.write_all(BODY).unwrap();
                    stream.write_all(b"\r\n0\r\nX-Trailer: done\r\n\r\n").unwrap();
                }
            }
            headers_received
        });
        let transport = CurlTransport {
            command: vec![
                curl,
                "--disable".into(),
                "--noproxy".into(),
                "127.0.0.1".into(),
            ],
        };
        let mut req = HttpRequest::new(&format!("http://{address}/start"), Duration::from_secs(5));
        req.headers.push(("X-Test".into(), "value".into()));
        let response = transport.get(&req).unwrap();
        assert_eq!(
            server.join().unwrap(),
            [true, true],
            "curl must send the configured X-Test header on both requests"
        );
        assert_eq!(response.status, 429);
        assert_eq!(response.body, BODY);
        let retry_after = response
            .headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case("retry-after"));
        assert_eq!(retry_after.map(|(_, v)| v.as_str()), Some("2"));
        assert!(!response.headers.iter().any(|(_, v)| v == "99"));
        assert!(!response
            .headers
            .iter()
            .any(|(k, _)| k == "Location" || k == "Link"));
        assert!(response
            .headers
            .iter()
            .any(|(k, v)| k == "X-Trailer" && v == "done"));
    }
}
