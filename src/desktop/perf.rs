use gpui_kit::*;
use crate::{
 base::Res,
 desktop::data::{Cursor, Delta, Source},
};
use std::{cell::Cell, collections::HashMap, path::Path};
use std::{fs::OpenOptions, io::{BufWriter, Write}, path::PathBuf, sync::{mpsc::{sync_channel, SyncSender}, Mutex, OnceLock}, time::Instant};

struct Recorder { tx: SyncSender<String>, started: Instant, last: Option<Instant>, first: bool, first_at: Option<Instant>, content_ready: bool, interactive: bool, pending: Vec<(Option<&'static str>, u64, Instant)>,
 session: HashMap<String, u64>,
 fixture: Option<serde_json::Value>,
 dropped: Cell<u64>,
 drop_path: Option<PathBuf>,
}
static RECORDER: OnceLock<Mutex<Option<Recorder>>> = OnceLock::new();
fn recorder() -> &'static Mutex<Option<Recorder>> { RECORDER.get_or_init(|| Mutex::new(None)) }
#[cfg(test)]
std::thread_local! {
 static TEST_RECORDER: std::cell::RefCell<Option<Recorder>> = const { std::cell::RefCell::new(None) };
 static TEST_GLOBAL: Cell<bool> = const { Cell::new(false) };
}
fn with_recorder<R>(f: impl FnOnce(Option<&mut Recorder>) -> R) -> R {
 #[cfg(test)]
 if !TEST_GLOBAL.with(Cell::get) {
  return TEST_RECORDER.with(|recorder| f(recorder.borrow_mut().as_mut()));
 }
 f(recorder().lock().unwrap().as_mut())
}
fn send(r: &Recorder, line: String) -> bool {
 if r.tx.try_send(line).is_ok() {
  return true;
 }
 let total = r.dropped.get() + 1;
 r.dropped.set(total);
 // F3 stops the process before reading this sidecar. The writer may still
 // have queued records at that point, so publish drops on the sending side.
 if let Some(path) = &r.drop_path {
  write_drop_count(path, total);
 }
 false
}
fn write_drop_count(path: &Path, total: u64) {
 std::fs::write(path, format!("{total}\n")).expect("write perf drop count");
}
fn us(d: std::time::Duration) -> u128 { d.as_micros() }
const SETTLE_MARGIN_MS: u64 = 200;
fn ready_after_for(launch_seconds: f32) -> std::time::Duration { std::time::Duration::from_millis((launch_seconds * 1000.0).round() as u64 + SETTLE_MARGIN_MS) }
fn ready_after() -> std::time::Duration { ready_after_for(super::launch::duration()) }
fn display_record(id: u32, displays: &[super::targets::place::DisplayInfo], placement: &str) -> String {
 let refresh = super::targets::place::refresh_hz_of(displays, id).filter(|rate| rate.is_finite());
 serde_json::json!({ "t": "display", "display_id": id, "refresh_hz": refresh, "placement": placement }).to_string()
}

pub fn install(path: PathBuf, started: Instant, _cx: &mut App) {
 let writer = disk_recorder(path, started);
 #[cfg(not(test))]
 { *recorder().lock().unwrap() = Some(writer); }
 #[cfg(test)]
 TEST_RECORDER.with(|recorder| *recorder.borrow_mut() = Some(writer));
}

fn disk_recorder(path: PathBuf, started: Instant) -> Recorder {
 let drop_path = path.with_extension("drops");
 write_drop_count(&drop_path, 0);
 let fixture = std::fs::read(path.with_extension("target"))
  .ok().and_then(|bytes| serde_json::from_slice(&bytes).ok());
 let (tx, rx) = sync_channel::<String>(1024);
 std::thread::spawn(move || {
  let Ok(file) = OpenOptions::new().create(true).append(true).open(path) else { return };
  let mut writer = BufWriter::new(file);
  while let Ok(line) = rx.recv() { if writeln!(writer, "{line}").is_err() { break; } let _ = writer.flush(); }
 });
 Recorder { tx, started, last: None, first: false, first_at: None, content_ready: false, interactive: false, pending: Vec::new(), session: HashMap::new(), fixture, dropped: Cell::new(0), drop_path: Some(drop_path) }
}
pub fn interactive(_cx: &App) { mark_interactive(); }
fn mark_interactive() {
 with_recorder(|r| if let Some(r) = r.filter(|r| !r.interactive) {
  r.interactive = true;
  send(r, format!("{{\"t\":\"interactive\",\"since_start_us\":{}}}", us(r.started.elapsed())));
 });
}
pub fn event_received(seq: u64) { attributed_event(None, seq); }

fn attributed_event(source: Option<&'static str>, seq: u64) {
 with_recorder(|r| if let Some(r) = r { record_event(r, source, seq); });
}

fn source_field(source: Option<&str>) -> String {
 source.map_or_else(String::new, |source| format!(",\"source\":\"{source}\""))
}

fn record_event(r: &mut Recorder, source: Option<&'static str>, seq: u64) {
 let now = Instant::now();
 let tag = source_field(source);
 if send(r, format!("{{\"t\":\"event\",\"seq\":{seq},\"at_us\":{}{tag}}}", us(now.saturating_duration_since(r.started)))) {
  r.pending.push((source, seq, now));
 }
}

pub(crate) fn fixture_target(source: &str) -> Option<String> {
 with_recorder(|r| {
  let fixture = r?.fixture.as_ref()?;
  (fixture["source"] == source).then(|| fixture["id"].as_str()).flatten().map(str::to_owned)
 })
}

pub(crate) struct TranscriptSource<S, F> {
 inner: S,
 source: &'static str,
 sequences: F,
 newest: Option<u64>,
}
impl<S, F> TranscriptSource<S, F> {
 pub(crate) fn new(inner: S, source: &'static str, sequences: F) -> Self {
  Self { inner, source, sequences, newest: None }
 }
}
impl<T: 'static, S: Source<T>, F: Fn(&T) -> Vec<u64> + Send + 'static> Source<T> for TranscriptSource<S, F> {
 fn poll(&mut self, cursor: Cursor) -> Res<(Delta<T>, Cursor)> {
  let next = self.inner.poll(cursor)?;
  if let Delta::Replace(view) = &next.0 {
   with_recorder(|r| if let Some(r) = r {
    let sequences = (self.sequences)(view);
    let latest = sequences.last().copied().unwrap_or(0);
    let previous = self.newest.replace(latest.max(self.newest.unwrap_or(0)));
    if let Some(previous) = previous {
     for seq in sequences.into_iter().filter(|&seq| seq > previous) {
      record_event(r, Some(self.source), seq);
     }
    }
   });
  }
  Ok(next)
 }
}

pub(crate) fn session_frames(id: &str, frames: &[crate::desktop::ux::seams::Frame]) {
 with_recorder(|r| if let Some(r) = r {
  let latest = frames.last().map_or(0, |f| f.seq);
  let previous = r.session.entry(id.into()).or_insert(latest);
  let after = *previous;
  *previous = after.max(latest);
  for frame in frames.iter().filter(|f| f.seq > after) {
   record_event(r, Some("session"), frame.seq);
  }
 });
}

pub(crate) fn paper_progress(seq: u64) {
 attributed_event(Some("paper.progress"), seq);
}
/// Records that the engine read every wish again because change notices were lost, and why
/// (AM-2026-12-02-256 (3)); it also goes to standard error, so a run with no recorder keeps it.
pub(crate) fn rescan(reason: &str) {
 eprintln!("axiom: wishes: {reason}");
 with_recorder(|r| if let Some(r) = r {
  send(r, serde_json::json!({ "t": "rescan", "reason": reason, "at_us": us(r.started.elapsed()) as u64 }).to_string());
 });
}
/// Marks the moment an animation that a frame-time scenario measures begins to play.
pub fn motion_started(name: &str) {
 with_recorder(|r| if let Some(r) = r {
  send(r, serde_json::json!({ "t": "motion", "name": name, "at_us": us(r.started.elapsed()) as u64 }).to_string());
 });
}
fn frame_end(start: Instant, window: Option<(&Window, &App)>, motions: &[&'static str], view_ready: bool) {
 with_recorder(|r| if let Some(r) = r {
  let now = Instant::now();
  #[cfg(test)]
  let now = tests::FRAME_CLOCK.with(|clock| clock.get()).unwrap_or(now);
  let interval = r.last.map(|last| us(start.saturating_duration_since(last))).unwrap_or(0); r.last = Some(start);
  let tags = if motions.is_empty() { String::new() } else { format!(",\"motions\":{}", serde_json::json!(motions)) };
  send(r, format!("{{\"t\":\"frame\",\"start_us\":{},\"cost_us\":{},\"interval_us\":{interval}{tags}}}", us(start.saturating_duration_since(r.started)), us(now.saturating_duration_since(start))));
  if !r.first {
   r.first = true;
   r.first_at = Some(now);
   if let Some((window, cx)) = window {
    let display = window.display(cx);
    let id = display.as_ref().map(|display| super::targets::place::display_id(display.as_ref())).unwrap_or(0);
    let displays = if display.is_some() { super::targets::place::display_infos(cx) } else { Vec::new() };
    let placement = match super::targets::place::installed(cx) { Some(super::targets::place::Chosen::Display { .. }) => "secondary", Some(super::targets::place::Chosen::Offscreen) => "offscreen", None => "default" };
    send(r, display_record(id, &displays, placement));
   }
   send(r, format!("{{\"t\":\"first_frame\",\"since_start_us\":{}}}", us(now.saturating_duration_since(r.started))));
  }
  if view_ready && !r.content_ready && r.first_at.is_some_and(|first| now.saturating_duration_since(first) >= ready_after()) {
   r.content_ready = send(r, format!("{{\"t\":\"content_ready\",\"since_start_us\":{}}}", us(now.saturating_duration_since(r.started))));
  }
  for (source, seq, at) in std::mem::take(&mut r.pending) {
   if source.is_some() && start < at {
    r.pending.push((source, seq, at));
    continue;
   }
   let tag = source_field(source);
   send(r, format!("{{\"t\":\"pixel\",\"seq\":{seq},\"latency_us\":{}{tag}}}", us(now.saturating_duration_since(at))));
  }
 });
}
pub struct Root { view: AnyView, witness: Option<fn(&App) -> bool> }
impl Root {
 pub fn new(view: AnyView) -> Self { Self { view, witness: None } }
 pub fn with_witness(mut self, witness: Option<fn(&App) -> bool>) -> Self {
  self.witness = witness;
  self
 }
}
impl Render for Root {
 fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
  let start = Instant::now();
  let witness = self.witness;
  div().relative().size_full()
   .capture_key_down(|_, _, cx| interactive(cx))
   .capture_any_mouse_down(|_, _, cx| interactive(cx))
   .child(self.view.clone()).child(canvas(|_,_,_| (), move |_,_,window,cx| {
    let drawn = cx.default_global::<super::motion::Drawn>().take();
    let ready = witness.is_none_or(|check| check(cx));
    frame_end(start, Some((window, cx)), &drawn, ready);
    if with_recorder(|r| r.is_some_and(|r| !r.content_ready)) { window.request_animation_frame(); }
   }).absolute().size_full())
 }
}

#[cfg(test)]
pub(crate) mod tests {
 use super::*;
 use std::prelude::v1::test;
 use std::{cell::Cell, sync::mpsc::Receiver, time::Duration};

 std::thread_local! {
  pub(super) static FRAME_CLOCK: Cell<Option<Instant>> = const { Cell::new(None) };
 }

 pub(crate) fn transcript_fixture(id: &str) -> (tempfile::TempDir, PathBuf) {
  let home = tempfile::tempdir().unwrap();
  let session = home.path().join("modes/sessions").join(id);
  std::fs::create_dir_all(&session).unwrap();
  let record = serde_json::json!({
   "id": id, "created": "2026-01-01T00:00:00.000Z", "project": null, "scope": []
  });
  std::fs::write(session.join("session.json"), record.to_string()).unwrap();
  (home, session.join("transcript.jsonl"))
 }

 pub(crate) fn append_fixture_message(path: &Path, kind: &str) -> u64 {
  let sequence = 1;
  let message = serde_json::json!({
   "seq": sequence, "ts": "2026-01-01T00:00:00.000Z",
   "author": "person", "kind": kind, "text": "new transcript line"
  });
  let mut transcript = OpenOptions::new().create(true).append(true).open(path).unwrap();
  writeln!(transcript, "{message}").unwrap();
  sequence
 }

 pub(crate) struct PerfLog {
  started: Instant,
  lines: Receiver<String>,
 }
 impl PerfLog {
  pub(crate) fn new() -> Self {
   Self::with_capacity(1024)
  }
  pub(crate) fn set_fixture(&self, fixture: Option<serde_json::Value>) {
   with_recorder(|r| r.unwrap().fixture = fixture);
  }
  fn with_capacity(capacity: usize) -> Self {
   let started = Instant::now();
   let (tx, lines) = sync_channel(capacity);
   TEST_RECORDER.with(|recorder| {
    assert!(recorder.borrow().is_none());
    *recorder.borrow_mut() = Some(Recorder {
    tx, started, last: None, first: false, first_at: None, content_ready: false, interactive: false, pending: Vec::new(),
    session: HashMap::new(), fixture: None, dropped: Cell::new(0), drop_path: None,
    });
   });
   Self { started, lines }
  }
  pub(crate) fn draw_at(&self, since_start: Duration) {
   self.draw_at_with_ready(since_start, true);
  }
  pub(crate) fn draw_after_receipt(&self) {
   self.draw_at(self.started.elapsed() + Duration::from_micros(1));
  }
  fn draw_at_with_ready(&self, since_start: Duration, ready: bool) {
   let now = self.started + since_start;
   FRAME_CLOCK.with(|clock| clock.set(Some(now)));
   frame_end(now, None, &[], ready);
   FRAME_CLOCK.with(|clock| clock.set(None));
  }
  fn draw_with(&self, since_start: Duration, motions: &[&'static str]) {
   frame_end(self.started + since_start, None, motions, true);
  }
  pub(crate) fn records(&self) -> Vec<serde_json::Value> {
   self.lines.try_iter().map(|line| {
    assert_eq!(line.lines().count(), 1, "one JSON record per perf log line");
    serde_json::from_str(&line).expect("perf log must contain JSON")
   }).collect()
  }
 }

 #[test]
 fn review_content_ready_waits_for_the_view_feed() {
  let log = PerfLog::new();
  log.draw_at_with_ready(Duration::ZERO, false);
  log.draw_at_with_ready(ready_after(), false);
  assert!(!log.records().iter().any(|record| record["t"] == "content_ready"),
      "a settled frame cannot certify a loading capture view");
  log.draw_at_with_ready(ready_after(), true);
  assert!(log.records().iter().any(|record| record["t"] == "content_ready"));
 }
 impl Drop for PerfLog {
  fn drop(&mut self) {
   FRAME_CLOCK.with(|clock| clock.set(None));
   TEST_RECORDER.with(|recorder| *recorder.borrow_mut() = None);
  }
 }

 pub(crate) fn assert_attributed(log: &PerfLog, source: &str, seq: u64) {
  log.draw_after_receipt();
  let records = log.records();
  for kind in ["event", "pixel"] {
   let attributed: Vec<_> = records.iter().filter(|r| r["t"] == kind).collect();
   assert_eq!(attributed.len(), 1, "{source}: expected one attributed {kind}: {records:?}");
   assert_eq!(attributed[0]["source"], source);
   assert_eq!(attributed[0]["seq"], seq);
   let field = if kind == "event" { "at_us" } else { "latency_us" };
   assert!(attributed[0][field].is_u64());
  }
 }

 #[test]
 fn unrelated_thread_cannot_record_into_a_test_log() {
  let log = PerfLog::new();
  std::thread::spawn(|| event_received(2)).join().unwrap();
  assert!(log.records().is_empty(), "an unrelated thread wrote into this test's log");
 }

 #[test]
 fn attribution_accepts_receipts_more_than_one_second_after_start() {
  let mut log = PerfLog::new();
  log.started -= Duration::from_secs(2);
  with_recorder(|r| r.unwrap().started = log.started);
  attributed_event(Some("session"), 1);
  assert_attributed(&log, "session", 1);
 }

 #[test]
 fn full_channel_counts_a_dropped_record() {
  let log = PerfLog::with_capacity(1);
  let dir = tempfile::tempdir().unwrap();
  let path = dir.path().join("run.drops");
  with_recorder(|r| r.unwrap().drop_path = Some(path.clone()));
  event_received(1);
  event_received(2);
  let records = log.records();
  assert_eq!(records.len(), 1, "the bounded queue must refuse the second send");
  assert_eq!(drop_total(), 1, "a failed try_send must count as one dropped record");
  assert_eq!(std::fs::read_to_string(path).unwrap(), "1\n");
 }

 fn drop_total() -> u64 { with_recorder(|r| r.unwrap().dropped.get()) }

 #[test]
 fn chat_fixture_target_requires_a_matching_source() {
  let log = PerfLog::new();
  assert_eq!(fixture_target("chat"), None);
  log.set_fixture(Some(serde_json::json!({"source": "session", "id": "s1"})));
  assert_eq!(fixture_target("chat"), None);
  log.set_fixture(Some(serde_json::json!({"source": "chat", "id": "thread1"})));
  assert_eq!(fixture_target("chat").as_deref(), Some("thread1"));
 }

 #[test]
 fn attributed_event_waits_for_a_frame_that_started_after_receipt() {
  let log = PerfLog::new();
  attributed_event(Some("session"), 1);
  frame_end(log.started - Duration::from_micros(1), None, &[], true);
  let early = log.records();
  assert!(!early.iter().any(|r| r["t"] == "pixel"), "an already-started frame cannot acknowledge new feed data");
  log.draw_after_receipt();
  assert_eq!(log.records().iter().filter(|r| r["t"] == "pixel" && r["source"] == "session").count(), 1);
 }

 #[test]
 fn paper_progress_preserves_the_paper_service_dependency_direction() {
  let service = include_str!("../paper/service.rs");
  assert!(!service.contains("crate::desktop"), "paper service must stay independent of desktop");
 }

 #[test]
 fn content_ready_follows_first_frame_after_settle() {
  let log = PerfLog::new();
  mark_interactive();
  event_received(42);
  let mut records = log.records();
  assert!(!records.iter().any(|r| r["t"] == "first_frame" || r["t"] == "content_ready"),
   "no first_frame or content_ready before drawing");
  assert_eq!(records.len(), 2);
  assert_eq!(records[0], serde_json::json!({
   "t": "interactive", "since_start_us": records[0]["since_start_us"],
  }), "interactive record shape must not change");
  assert!(records[0]["since_start_us"].is_u64());
  assert_eq!(records[1], serde_json::json!({
   "t": "event", "seq": 42, "at_us": records[1]["at_us"],
  }), "event record shape must not change");
  assert!(records[1]["at_us"].is_u64());

  let first = Duration::from_secs(9);
  let mut previous_us = 0;
  for elapsed_us in [0, 1, 2_399_999, 2_400_000, 2_599_999] {
   log.draw_at(first + Duration::from_micros(elapsed_us));
   let frame_records = log.records();
   let frames: Vec<_> = frame_records.iter().filter(|r| r["t"] == "frame").collect();
   assert_eq!(frames.len(), 1);
   assert_eq!(frames[0], &serde_json::json!({
    "t": "frame", "start_us": 9_000_000 + elapsed_us,
    "cost_us": 0, "interval_us": elapsed_us - previous_us,
   }), "existing frame record shape and units must not change");
   previous_us = elapsed_us;
   assert!(!frame_records.iter().any(|r| r["t"] == "content_ready"),
    "content_ready before first_frame + 2.6 s, at +{elapsed_us} us");
   records.extend(frame_records);
  }
  let first_index = records.iter().position(|r| r["t"] == "first_frame").unwrap();
  assert_eq!(records[first_index], serde_json::json!({
   "t": "first_frame", "since_start_us": 9_000_000,
  }));
  let pixels: Vec<_> = records.iter().filter(|r| r["t"] == "pixel").collect();
  assert_eq!(pixels.len(), 1, "the input must be acknowledged by a drawn frame");
  assert_eq!(pixels[0], &serde_json::json!({
   "t": "pixel", "seq": 42, "latency_us": pixels[0]["latency_us"],
  }), "pixel record shape must not change");
  assert!(pixels[0]["latency_us"].is_u64());

  log.draw_at(first + Duration::from_micros(2_600_001));
  records.extend(log.records());
  let ready: Vec<_> = records.iter().enumerate().filter(|(_, r)| r["t"] == "content_ready").collect();
  assert_eq!(ready.len(), 1, "the first drawn frame after settling must emit content_ready");
  assert!(ready[0].0 > first_index, "content_ready must follow first_frame in the log");
  assert_eq!(ready[0].1, &serde_json::json!({
   "t": "content_ready", "since_start_us": 11_600_001,
  }), "content_ready must retain exactly the contracted JSON shape");

  let render = include_str!("perf.rs").split("impl Render for Root").nth(1).unwrap().split("#[cfg(test)]").next().unwrap();
  assert!(render.contains("request_animation_frame"),
   "Root must keep requesting frames so an idle app reaches content_ready");
 }

 #[test]
 fn content_ready_threshold_follows_the_opening_animation() {
  for seconds in [2.4_f32, 3.0, 5.5] {
   assert_eq!(ready_after_for(seconds), Duration::from_millis((seconds * 1000.0).round() as u64 + SETTLE_MARGIN_MS),
    "content_ready must wait the opening animation ({seconds} s) plus the settle margin");
  }
  assert_eq!(ready_after(), ready_after_for(super::super::launch::duration()),
   "the live threshold must be derived from launch::duration");
  assert!(ready_after() > Duration::from_millis((super::super::launch::duration() * 1000.0).round() as u64),
   "content_ready must come after the opening animation ends");
 }

 #[test]
 fn a_motion_start_is_recorded_with_its_name_and_time() {
  let log = PerfLog::new();
  motion_started("launch");
  let records = log.records();
  let motion: Vec<_> = records.iter().filter(|r| r["t"] == "motion").collect();
  assert_eq!(motion.len(), 1, "one record per start: {records:?}");
  assert_eq!(motion[0]["name"], "launch");
  assert!(motion[0]["at_us"].as_u64().is_some(), "the start carries its time since launch");
 }

 #[test]
 fn a_frame_names_the_measured_motions_it_drew() {
  let log = PerfLog::new();
  log.draw_with(Duration::from_secs(1), &["launch", "write"]);
  log.draw_with(Duration::from_secs(2), &[]);
  let frames: Vec<_> = log.records().into_iter().filter(|r| r["t"] == "frame").collect();
  assert_eq!(frames.len(), 2);
  assert_eq!(frames[0]["motions"], serde_json::json!(["launch", "write"]), "the frame that drew the launch and a write says so: {frames:?}");
  assert!(frames[1].get("motions").is_none(), "a frame that drew neither carries no names: {frames:?}");
 }

 #[test]
 fn content_ready_is_emitted_once() {
  let log = PerfLog::new();
  assert!(log.records().is_empty(), "nothing is emitted before the first frame");
  let first = Duration::from_secs(4);
  log.draw_at(first);
  let mut records = log.records();
  assert!(!records.iter().any(|r| r["t"] == "content_ready"));
  for frame in 0..256 {
   log.draw_at(first + Duration::from_micros(2_600_000 + frame * 16_667));
   records.extend(log.records());
  }
  assert_eq!(records.iter().filter(|r| r["t"] == "frame").count(), 257);
  assert_eq!(records.iter().filter(|r| r["t"] == "first_frame").count(), 1);
  let ready: Vec<_> = records.iter().filter(|r| r["t"] == "content_ready").collect();
  assert_eq!(ready.len(), 1, "many frames at and after the deadline must emit exactly once");
  assert_eq!(ready[0], &serde_json::json!({
   "t": "content_ready", "since_start_us": 6_600_000,
  }));
 }
 #[test]
 fn display_record_uses_window_refresh_and_is_json() {
  use super::super::targets::place::DisplayInfo;
  let displays = vec![
   DisplayInfo { id: 1, bounds: Bounds::default(), primary: true, refresh_hz: Some(170.) },
   DisplayInfo { id: 2, bounds: Bounds::default(), primary: false, refresh_hz: Some(60.) },
  ];
  let line = display_record(2, &displays, "secondary");
  let record: serde_json::Value = serde_json::from_str(&line).unwrap();
  assert_eq!(record["t"], "display");
  assert_eq!(record["display_id"], 2);
  assert_eq!(record["refresh_hz"], 60.);
  assert_eq!(record["placement"], "secondary");
  let unknown: serde_json::Value = serde_json::from_str(&display_record(99, &displays, "default")).unwrap();
  assert!(unknown["refresh_hz"].is_null());
 }
 #[test]
 fn window_roots_record_input_and_mini_start_is_instrumented() {
  let render = include_str!("perf.rs").split("impl Render for Root").nth(1).unwrap().split("#[cfg(test)]").next().unwrap();
  assert!(render.contains(".capture_key_down(|_, _, cx| interactive(cx))"));
  assert!(render.contains(".capture_any_mouse_down(|_, _, cx| interactive(cx))"));
  let startup = include_str!("mod.rs").split("fn instrument_mini").nth(1).unwrap().split("#[cfg(test)]").next().unwrap();
  assert!(startup.contains("base::Root::read(window, cx).view().clone()"));
  assert!(startup.contains("perf::Root::new(view)"));
  assert!(startup.contains("instrument_mini(handle, cx)"));
  assert!(!startup.contains("perf::interactive(cx)"));
 }
 #[test]
 fn bounded_writer_records_frames_events_and_pixels() {
  TEST_GLOBAL.with(|global| global.set(true));
  *recorder().lock().unwrap() = None;
  event_received(1); frame_end(Instant::now(), None, &[], true); mark_interactive();
  assert!(recorder().lock().unwrap().is_none());
  let dir = tempfile::tempdir().unwrap(); let path = dir.path().join("perf.jsonl");
  *recorder().lock().unwrap() = Some(disk_recorder(path.clone(), Instant::now()));
  let displays = [super::super::targets::place::DisplayInfo { id: 2, bounds: Bounds::default(), primary: false, refresh_hz: Some(60.) }];
  send(recorder().lock().unwrap().as_ref().unwrap(), display_record(2, &displays, "secondary"));
  event_received(42); frame_end(Instant::now(), None, &[], true); frame_end(Instant::now(), None, &[], true); mark_interactive(); mark_interactive();
  let deadline = Instant::now() + std::time::Duration::from_secs(5);
  let text = loop {
   let text = std::fs::read_to_string(&path).unwrap_or_default();
   if text.lines().count() >= 7 { break text; }
   assert!(Instant::now() < deadline, "background writer did not flush: {text}");
   std::thread::sleep(std::time::Duration::from_millis(10));
  };
  let records: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
  for kind in ["display","frame","first_frame","interactive","event","pixel"] { assert!(records.iter().any(|r| r["t"] == kind),"{kind}"); }
  assert!(records.iter().any(|r| r["t"] == "display" && r["refresh_hz"] == 60.));
  assert_eq!(records.iter().filter(|r| r["t"] == "frame").count(),2);
  assert_eq!(records.iter().filter(|r| r["t"] == "interactive").count(),1);
  assert!(records.iter().any(|r| r["t"] == "pixel" && r["seq"] == 42));
  *recorder().lock().unwrap() = None;
 }
}
