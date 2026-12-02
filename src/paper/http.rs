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
        atomic::{AtomicU64, Ordering},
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
        self.openalex_credentials.params().any(|(_, value)| {
            let encoded = encode_component(value);
            bytes.windows(value.len()).any(|w| w == value.as_bytes())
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
        let headers_file = ScratchFile::new("headers", b"")?;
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
        let config_file = if config.is_empty() {
            None
        } else {
            Some(ScratchFile::new("config", config.as_bytes())?)
        };
        let mut cmd = crate::base::proc::command(&self.command);
        cmd.args([
            "--disable",
            "--globoff",
            "-sS",
            "-L",
            "--max-time",
            &req.timeout.as_secs_f64().to_string(),
        ])
        .arg("-D")
        .arg(&headers_file.0)
        .args(["-w", "\nAXIOM_CURL_STATUS:%{http_code}"]);
        if let Some(file) = &config_file {
            cmd.arg("--config").arg(&file.0);
        }
        if !authenticated {
            cmd.arg("--").arg(locator.as_ref());
        }
        // Curl diagnostics can include the authenticated URL.
        let out = cmd
            .stderr(Stdio::null())
            .output()
            .map_err(|e| Failure::new("http", e.to_string()))?;
        if !out.status.success() {
            return Err(Failure::new(
                "http",
                format!("curl failed ({})", out.status),
            ));
        }
        let (body, status) = curl_body(&out.stdout)?;
        let header_bytes =
            std::fs::read(&headers_file.0).map_err(|e| Failure::new("http", e.to_string()))?;
        let head = String::from_utf8_lossy(&header_bytes);
        let mut headers = Vec::new();
        for line in head.lines() {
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
            .ok_or_else(|| Failure::new("gemini_credentials", "set GEMINI_API_KEY to enable the Gemini seat"))?;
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

struct ScratchFile(PathBuf);
impl ScratchFile {
    fn new(extension: &str, contents: &[u8]) -> Res<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        loop {
            let path = std::env::temp_dir().join(format!(
                "axiom-curl-{}-{}.{extension}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            match options.open(&path) {
                Ok(mut file) => {
                    let scratch = Self(path);
                    let write = file.write_all(contents);
                    drop(file);
                    write.map_err(|e| Failure::new("http", e.to_string()))?;
                    return Ok(scratch);
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Failure::new("http", e.to_string())),
            }
        }
    }
}
impl Drop for ScratchFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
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
    use super::{CurlTransport, HttpRequest, Transport};
    use crate::{
        paper::{
            cache::{Cache, FetchMode},
            http::ClockPause,
            journals::openalex::OpenAlex,
        },
        seams::FakeClock,
    };
    use std::{fs, path::Path, sync::Arc, time::Duration};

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
import json, pathlib, sys

root = pathlib.Path(__file__).parent
args = sys.argv[1:]
log = root / 'argv.jsonl'
step = len(log.read_text().splitlines()) if log.exists() else 0
with log.open('a') as f:
    f.write(json.dumps(args) + '\n')
if '--config' in args:
    config = pathlib.Path(args[args.index('--config') + 1])
    with (root / 'config-paths.jsonl').open('a', encoding='utf-8') as f:
        f.write(json.dumps(str(config)) + '\n')
    url = next(line.split('"', 2)[1] for line in config.read_text().splitlines()
               if line.startswith('url '))
else:
    url = args[-1]
with (root / 'requests').open('a') as f:
    f.write(url + '\n')
pathlib.Path(args[args.index('-D') + 1]).write_text('HTTP/1.1 200 OK\n')
if step == 3:
    print(url, file=sys.stderr)
    sys.exit(7)
if step == 0:
    print('{"results":[{"id":"https://openalex.org/W1"}]}', end='')
elif step == 4:
    print('{"id":"https://openalex.org/W1","display_name":"Work 1"}', end='')
else:
    print(url, end='')
print('\nAXIOM_CURL_STATUS:' + ['200','500','404','000','200','200'][step], end='')
"#,
        );
        let home = scratch.path().join("home");
        fs::create_dir_all(home.join("paper")).unwrap();
        fs::write(
            home.join("paper/settings.json"),
            serde_json::json!({"contact_email": EMAIL, "openalex_api_key": KEY}).to_string(),
        )
        .unwrap();
        let root = scratch.path().join("cache");
        let clock = Arc::new(FakeClock::new(1_700_000_000_000));
        let cache = Cache::open(&root, clock.clone(), Arc::new(ClockPause(clock))).unwrap();
        let api = OpenAlex::new(&cache, &transport, FetchMode::Online, &home).unwrap();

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
        let requests = fs::read_to_string(scratch.path().join("requests")).unwrap();
        assert_eq!(requests.lines().count(), 6);
        for request in requests.lines() {
            assert!(request.contains(&format!("mailto={ENCODED_EMAIL}")));
            assert!(request.contains(&format!("api_key={KEY}")));
        }
        assert_clean(
            "curl argv",
            &fs::read_to_string(scratch.path().join("argv.jsonl")).unwrap(),
        );
        let config_paths = fs::read_to_string(scratch.path().join("config-paths.jsonl")).unwrap();
        assert_eq!(config_paths.lines().count(), 6);
        for path in config_paths.lines() {
            let path: String = serde_json::from_str(path).unwrap();
            assert!(!Path::new(&path).exists());
        }
    }

    #[test]
    fn curl_preserves_binary_body_and_final_redirect_headers() {
        let scratch = tempfile::tempdir().unwrap();
        let transport = fake_curl(
            &scratch.path().join("curl.py"),
            r#"
import pathlib, sys

args = sys.argv[1:]
assert '-L' in args
assert args[-2:] == ['--', 'https://example.test/start']
config = pathlib.Path(args[args.index('--config') + 1]).read_text()
assert 'header = "X-Test: value"' in config
pathlib.Path(args[args.index('-D') + 1]).write_bytes(
    b'HTTP/1.1 302 Found\r\nRetry-After: 99\r\n\r\n'
    b'HTTP/1.1 429 Too Many Requests\r\nRetry-After: 2\r\n\r\n')
sys.stdout.buffer.write(b'\0body\r\n\r\n\nAXIOM_CURL_STATUS:123\xff\nAXIOM_CURL_STATUS:429')
"#,
        );
        let mut req = HttpRequest::new("https://example.test/start", Duration::from_secs(5));
        req.headers.push(("X-Test".into(), "value".into()));
        let response = transport.get(&req).unwrap();
        assert_eq!(response.status, 429);
        assert_eq!(response.body, b"\0body\r\n\r\n\nAXIOM_CURL_STATUS:123\xff");
        assert_eq!(response.headers, vec![("Retry-After".into(), "2".into())]);
    }
}
