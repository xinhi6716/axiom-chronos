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
