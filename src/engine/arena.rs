mod cli;
mod models;
mod summary;
pub mod supervised;
use cli::run_command;
use models::configured_models;
pub use models::ArenaModels;
pub use summary::{active, Records};
use crate::base::{self, arena::{revision_of, runner_family, scratch_home, scratch_root, vendor}, Failure, Family, Res};
use crate::seams::model_call;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io,
    path::{Component, Path, PathBuf},
    thread,
};
pub struct ArenaSpec {
    pub id: String,
    pub kind: String,
    pub task: PathBuf,
    pub rubric: PathBuf,
    pub runners: Vec<String>,
    pub incumbent: Option<PathBuf>,
    pub references: Option<PathBuf>,
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Frame {
    id: String,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    input_revision: Option<String>,
    kind: String,
    task: Task,
    rubric: Vec<String>,
    runners: Vec<String>,
    incumbent: Option<String>,
    references: Option<String>,
    picker: String,
    pool: Vec<String>,
    scratch: Option<PathBuf>,
}
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Task {
    brief: String,
    open_space: bool,
    novel: bool,
    one_way_door: bool,
    race: bool,
    variants: Vec<String>,
}
#[derive(Serialize, Deserialize, PartialEq)]
pub struct Seat {
    pub requested: String,
    pub model: String,
    pub family: String,
    pub alias: bool,
}
#[derive(Default, Serialize, Deserialize, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub status: String,
    pub seat: Option<Seat>,
    pub artifact: Option<String>,
    pub rationale: Option<String>,
    pub red_flags: Option<String>,
    pub error: Option<Value>,
}
#[derive(Serialize, Deserialize, PartialEq)]
pub struct Run {
    pub candidates: Vec<Candidate>,
    pub judge: Judge,
    pub reframe: bool,
}
#[derive(Serialize, Deserialize, PartialEq)]
pub struct Judge {
    pub status: String,
    pub model: Option<String>,
    pub assessment: Option<Assessment>,
    pub failures: Vec<Value>,
}
#[derive(Serialize, Deserialize)]
pub struct ArenaRecord {
    pub id: String,
    pub kind: String,
    pub merge_eligible: bool,
    #[serde(flatten)]
    pub run: Run,
    pub synthesis: Synthesis,
}
#[derive(Serialize, Deserialize)]
pub struct Synthesis {
    pub base: String,
    pub grafts: Vec<Graft>,
    #[serde(flatten)]
    pub evidence: BTreeMap<String, Value>,
}
#[derive(Serialize, Deserialize)]
pub struct Graft {
    pub source: String,
    pub change: String,
    #[serde(flatten)]
    pub evidence: BTreeMap<String, Value>,
}
#[derive(Deserialize, Serialize, PartialEq)]
pub struct Assessment {
    pub base: String,
    pub reason: String,
    pub scores: Vec<Score>,
    #[serde(default)]
    pub reframe: bool,
}
#[derive(Deserialize, Serialize, PartialEq)]
pub struct Score {
    pub candidate: String,
    pub criterion: String,
    pub score: f64,
    pub reason: String,
}

fn invalid(message: impl Into<String>) -> Failure {
    Failure::new("invalid_argument", message)
}
fn io_error(path: &Path, error: io::Error) -> Failure {
    Failure::new("io", format!("{}: {error}", path.display()))
}
fn decode<T: DeserializeOwned>(bytes: &[u8], context: &str) -> Res<T> {
    serde_json::from_slice(bytes).map_err(|e| invalid(format!("{context}: {e}")))
}
fn load<T: DeserializeOwned>(path: &Path) -> Res<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => decode(&bytes, &path.display().to_string()).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io_error(path, e)),
    }
}
fn save(path: &Path, value: &impl Serialize) -> Res<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(|e| invalid(e.to_string()))?;
    write(path, &bytes)
}
fn write(path: &Path, bytes: &[u8]) -> Res<()> {
    base::atomic_write(path, bytes).map_err(|e| io_error(path, e))
}
fn read_text(path: &Path, label: &str) -> Res<String> {
    let text = fs::read_to_string(path).map_err(|e| Failure::new("io", format!("{label} {}: {e}", path.display())))?;
    if text.trim().is_empty() {
        return Err(invalid(format!("{label} is empty")));
    }
    Ok(text)
}

fn dir_under(root: &Path, relative: &Path) -> Res<PathBuf> {
    let mut path = root.to_owned();
    for part in relative.components() {
        let Component::Normal(part) = part else {
            return Err(invalid("arena directory must be relative"));
        };
        path.push(part);
        match fs::create_dir(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(io_error(&path, e)),
        }
        if !existing_dir(&path)? {
            return Err(invalid(format!("arena directory disappeared: {}", path.display())));
        }
    }
    Ok(path)
}

fn canonical(path: &Path) -> Res<PathBuf> {
    fs::canonicalize(path).map_err(|e| io_error(path, e))
}
fn existing_dir(path: &Path) -> Res<bool> {
    match fs::canonicalize(path) {
        Ok(real) if real == path && path.is_dir() => Ok(true),
        Ok(_) => Err(invalid(format!("arena directory is not a local directory: {}", path.display()))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(io_error(path, e)),
    }
}
fn lock_path(path: &Path) -> Res<File> {
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).map_err(|e| io_error(path, e))?;
    file.lock().map_err(|e| io_error(path, e))?;
    Ok(file)
}

fn task(text: &str) -> Res<Task> {
    let mut task = if text.trim_start().starts_with('{') {
        let value: Value = decode(text.as_bytes(), "task")?;
        if value.get("slices").is_some() || value.get("partition").is_some() {
            return Err(invalid("partitioned tasks belong in the unit DAG or RACE units"));
        }
        decode(text.as_bytes(), "task")?
    } else {
        let mut task = Task { brief: text.to_owned(), ..Task::default() };
        for line in text.lines().map(|line| line.trim().trim_start_matches('#').trim()) {
            let (key, value) = line.split_once(':').unwrap_or((line, ""));
            let key = key.trim();
            if matches!(key.to_ascii_lowercase().as_str(), "slices" | "partition") {
                return Err(invalid("partitioned tasks belong in the unit DAG or RACE units"));
            }
            task.race |= (key.eq_ignore_ascii_case("kind") && value.trim().eq_ignore_ascii_case("race")) || line.eq_ignore_ascii_case("kind race");
        }
        task
    };
    task.brief = task.brief.trim().to_owned();
    if task.brief.is_empty() || task.variants.iter().any(|v| v.trim().is_empty()) || task.variants.iter().collect::<BTreeSet<_>>().len() != task.variants.len() {
        return Err(invalid("task requires a brief and distinct, nonempty variant labels"));
    }
    Ok(task)
}

fn alias(model: &str) -> bool {
    matches!(model, "auto" | "inherit-parent")
}
fn normalized(model: &str) -> &str {
    model.strip_prefix("cursor-").unwrap_or(model)
}
fn model_token(model: &str) -> Res<()> {
    if model.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && model.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        && !model.split('-').any(|part| matches!(part, "fast" | "ultrafast"))
    {
        Ok(())
    } else {
        Err(invalid(format!("invalid or fast arena model: {model}")))
    }
}

fn references(path: &Path) -> Res<String> {
    let text = read_text(path, "references")?;
    for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
        let fields = line.split_once('\t').or_else(|| line.split_once(" — "));
        if !fields.is_some_and(|(source, theme)| !source.trim().is_empty() && !theme.trim().is_empty()) {
            return Err(invalid("references entries require a path or URL and a theme, separated by a tab or spaced em dash"));
        }
    }
    Ok(text)
}

fn read_frame(store: &Path, subject: &str, spec: &ArenaSpec, models: ArenaModels, map_plan: Option<&str>) -> Res<Frame> {
    if !matches!(spec.kind.as_str(), "design" | "map" | "prototype") {
        return Err(invalid("kind must be design, map or prototype"));
    }
    let task = task(&read_text(&spec.task, "task")?)?;
    let references = spec.references.as_deref().map(references).transpose()?;
    if spec.kind == "prototype" && task.open_space && references.is_none() {
        return Err(invalid("an open-space prototype requires references before runners start"));
    }
    let text = read_text(&spec.rubric, "rubric")?;
    let rubric: Vec<String> =
        if text.trim_start().starts_with('[') { decode(text.as_bytes(), "rubric")? } else { text.lines().map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect() };
    let rubric: Vec<_> = rubric.into_iter().map(|criterion| criterion.trim().to_owned()).collect();
    if !(3..=6).contains(&rubric.len()) || rubric.iter().any(String::is_empty) || rubric.iter().collect::<BTreeSet<_>>().len() != rubric.len() {
        return Err(invalid("rubric needs 3–6 distinct, nonempty criteria"));
    }
    let picker = models.picker;
    model_token(&picker)?;
    if vendor(&picker) == Family::Unknown {
        return Err(invalid("arena requires a known picker vendor for alias and cross-judge routing"));
    }
    let (arena, architect, pool) = models::resolved_rosters(models.arena_runners, models.architect_runners, models.cross_judge_pool)?;
    let runners = if spec.kind == "map" { architect } else if spec.runners.is_empty() { arena } else { spec.runners.clone() };
    if runners.is_empty() {
        return Err(invalid("arena requires at least one runner"));
    }
    for model in runners.iter().chain(&pool) {
        model_token(model)?;
    }
    let incumbent = spec.incumbent.as_ref().map(|p| read_text(p, "incumbent")).transpose()?;
    let scratch = (spec.kind == "prototype").then(|| scratch_root(store).map(|root| root.join(&spec.id))).transpose()?;
    let input_revision = if spec.kind == "map" {
        map_plan.map(|plan| revision_of(plan.as_bytes()))
    } else {
        summary::input_revision(store, subject)?
    };
    Ok(Frame {
        id: spec.id.clone(), subject: subject.into(), input_revision, kind: spec.kind.clone(), task,
        rubric, runners, incumbent, references, picker, pool, scratch,
    })
}

pub(crate) fn schema(kind: &str) -> Value {
    match kind {
        "judge" => json!({"type":"object","additionalProperties":false,"required":["base","reason","scores","reframe"],
            "properties":{"base":{"type":"string"},"reason":{"type":"string"},"reframe":{"type":"boolean"},"scores":{
                "type":"array","items":{"type":"object","additionalProperties":false,
                "required":["candidate","criterion","score","reason"],"properties":{
                    "candidate":{"type":"string"},"criterion":{"type":"string"},
                    "score":{"type":"number"},"reason":{"type":"string"}}}}}}),
        _ => json!({"type":"object","additionalProperties":false,"required":["artifact","rationale","red_flags"],
            "properties":{"artifact":{"type":"string"},"rationale":{"type":"string"},"red_flags":{"type":"string"}}}),
    }
}

fn call(model: &str, cwd: &Path, packet: &Path, prompt: &str, schema: &Value) -> Result<(Value, Value), model_call::Error> {
    let model = normalized(model);
    match vendor(model) {
        Family::Anthropic | Family::Google => {
            let reply = model_call::call(&model_call::Request { model, cwd, packet, prompt, schema })?;
            Ok((reply.output, reply.usage))
        }
        Family::OpenAi => {
            let home = base::axiom_home()?;
            let mut scope = base::proc::ReadScope::new(&home, cwd);
            scope.files.push(packet.to_owned());
            let server = crate::codex::AppServer::new(base::resolve_command("AXIOM_CODEX_CMD", "codex")?)
                .confined(Box::new(move |argv, args| crate::seams::launch_codex(argv, args, &scope)));
            let request = crate::codex::RunRequest {
                brief: prompt.into(),
                cwd: cwd.to_string_lossy().into_owned(),
                model: model.into(),
                sandbox: "read-only".into(),
                effort: None,
                output_schema: Some(schema.clone()),
                developer_instructions: None,
                timeout_s: u64::MAX,
                lean: true,
                keep_plugins: Vec::new(),
                web_search: false,
            };
            let report = server.run(&request)?;
            if report["status"] != "completed" {
                return Err(Failure::new(report["error"]["kind"].as_str().unwrap_or("codex_call"), report["error"]["message"].as_str().unwrap_or("Codex call did not complete")).into());
            }
            Ok((report["structured_output"].clone(), report["usage"].clone()))
        }
        _ => Err(Failure::new("model_unavailable", format!("arena cannot launch {model}")).into()),
    }
}

fn call_result(value: Value) -> Res<Value> {
    let message = value["error"]["message"].as_str().unwrap_or("");
    if value["error"]["kind"] == "security_denied" || message.split(|c: char| !c.is_ascii_digit()).any(|number| number == "403") {
        return Err(Failure::new("security_denied", format!("arena stopped after provider denial: {message}")));
    }
    Ok(value)
}
fn attempt(model: &str, cwd: &Path, prompt: &str, schema: &Value, index: impl std::fmt::Display) -> Res<Value> {
    let path = cwd.join(format!("attempt-{index}.json"));
    if let Some(value) = load::<Value>(&path)? {
        if value["model"] != model {
            return Err(invalid("persisted attempt has a different model"));
        }
        if value["status"] != "running" {
            return call_result(value);
        }
        let interrupted = json!({"status":"error","model":model,"usage":null,
            "error":{"kind":"interrupted","message":"runner exited before its result was persisted"}});
        save(&path, &interrupted)?;
        return Ok(interrupted);
    }
    let packet = cwd.join("arena-input.json");
    save(&packet, &json!({"prompt":prompt}))?;
    save(&path, &json!({"status":"running","model":model,"usage":null}))?;
    let brief = format!("{prompt}\nThe relative file arena-input.json contains the submitted prompt.");
    let result = match call(model, cwd, &packet, &brief, schema) {
        Ok((answer, usage)) => json!({"status":"completed","model":model,"answer":answer,"usage":usage}),
        Err(model_call::Error::Failed(e)) => json!({"status":"error","model":model,"error":e,"usage":null}),
        Err(model_call::Error::Refused { message, replacements }) => json!({
            "status":"error","model":model,"usage":null,
            "error":{"kind":"model_unavailable","message":message,"replacements":replacements}
        }),
    };
    save(&path, &result)?;
    call_result(result)
}
fn advertised_replacement<'a>(model: &str, error: &'a Value) -> Option<&'a str> {
    error["replacements"].as_array()?.iter().filter_map(Value::as_str).find(|replacement|
        normalized(replacement) != normalized(model) && runner_family(replacement) == runner_family(model)
            && vendor(replacement) == vendor(model) && model_token(replacement).is_ok())
}
fn fallback(model: &str, error: &Value) -> Option<String> {
    let message = error["message"].as_str()?.to_ascii_lowercase();
    if !["model_not_found", "model not found", "invalid model", "unsupported model", "unknown model"].iter().any(|pattern| message.contains(pattern))
        && error["kind"] != "model_unavailable"
    {
        return None;
    }
    advertised_replacement(model, error).map(str::to_owned)
}

fn nonempty(value: &Value) -> Option<&str> {
    value.as_str().map(str::trim).filter(|s| !s.is_empty())
}

fn candidate(store: &Path, work: &Path, frame: &Frame, index: usize, requested: &str, prompt: &str) -> Res<Candidate> {
    let label = format!("candidate-{index}");
    let cwd = dir_under(work, Path::new(&label))?;
    let alias = alias(requested);
    let mut model = if alias { frame.picker.clone() } else { requested.into() };
    let schema = schema("runner");
    let mut result = attempt(&model, &cwd, prompt, &schema, 0)?;
    if let Some(alt) = (!alias).then(|| fallback(&model, &result["error"])).flatten() {
        model = alt;
        result = attempt(&model, &cwd, prompt, &schema, 1)?;
    }
    let mut row = Candidate {
        label,
        status: "dropout".into(),
        seat: Some(Seat { requested: requested.into(), family: runner_family(&model).into(), model, alias }),
        ..Candidate::default()
    };
    let reply = &result["answer"];
    if let (Some(artifact), Some(rationale)) = (nonempty(&reply["artifact"]), nonempty(&reply["rationale"])) {
        if frame.kind == "map" {
            let problem = crate::orch::parse::parse_map(artifact).err().or_else(||
                nonempty(&reply["red_flags"]).is_none().then(|| "missing red-flag screen".into()));
            if let Some(message) = problem {
                row.error = Some(json!({"kind":"candidate","message":message}));
                return Ok(row);
            }
        }
        write(&cwd.join("artifact.md"), artifact.as_bytes())?;
        if frame.kind == "map" {
            let rel = Path::new("map-candidates").join(&frame.id).join(index.to_string());
            write(&dir_under(store, &rel)?.join("modules.md"), artifact.as_bytes())?;
        }
        row.status = "submitted".into();
        row.artifact = Some(artifact.into());
        row.rationale = Some(rationale.into());
        row.red_flags = nonempty(&reply["red_flags"]).map(str::to_owned);
    } else {
        row.error = Some(if result["error"].is_null() { json!({"kind":"candidate","message":"runner returned no usable artifact or rationale"}) } else { result["error"].clone() });
    }
    Ok(row)
}
fn submitted(candidates: &[Candidate]) -> BTreeSet<&str> {
    candidates.iter().filter(|row| row.artifact.is_some()).map(|row| row.label.as_str()).collect()
}
fn validate_scores(rows: &[Score], labels: &BTreeSet<&str>, rubric: &[String]) -> Res<()> {
    let expected: BTreeSet<_> = labels.iter().flat_map(|&label| rubric.iter().map(move |criterion| (label, criterion.as_str()))).collect();
    let actual: BTreeSet<_> = rows.iter().map(|score| (score.candidate.as_str(), score.criterion.as_str())).collect();
    if actual != expected || actual.len() != rows.len() || rows.iter().any(|row| !row.score.is_finite() || row.reason.trim().is_empty()) {
        return Err(invalid("scores must cover each submitted candidate and rubric criterion exactly once, with reasons"));
    }
    Ok(())
}

fn judge(root: &Path, frame: &Frame, candidates: &[Candidate], map_context: &str) -> Res<Judge> {
    let mut judge = Judge { status: "skipped".into(), model: None, assessment: None, failures: vec![] };
    let labels = submitted(candidates);
    let prompt = format!(
        "{}\n{map_context}\nReturn base, reason, per-candidate criterion scores (candidate, criterion, score, reason), and reframe=true if the task needs reframing before synthesis.\n{}",
        super::pstack::role("judge")?,
        json!({"rubric":frame.rubric, "candidates":candidates.iter()
            .filter_map(|row| row.artifact.as_ref().map(|artifact| json!({"label":row.label,"artifact":artifact})))
            .collect::<Vec<_>>()})
    );
    let schema = schema("judge");
    for (index, model) in frame.pool.iter().enumerate().filter(|(_, model)| !alias(model) && vendor(model) != Family::Unknown && vendor(model) != vendor(&frame.picker)) {
        if labels.is_empty() {
            break;
        }
        let cwd = dir_under(root, Path::new("judge"))?;
        let mut model = model.clone();
        let mut reply = attempt(&model, &cwd, &prompt, &schema, index)?;
        if let Some(replacement) = advertised_replacement(&model, &reply["error"]) {
            judge.failures.push(json!({"model":model,"error":reply["error"]}));
            model = replacement.into();
            reply = attempt(&model, &cwd, &prompt, &schema, format_args!("{index}-replacement"))?;
        }
        let assessment = serde_json::from_value::<Assessment>(reply["answer"].clone())
            .ok()
            .filter(|a| labels.contains(a.base.as_str()) && !a.reason.trim().is_empty() && validate_scores(&a.scores, &labels, &frame.rubric).is_ok());
        if let Some(assessment) = assessment {
            return Ok(Judge { status: "completed".into(), model: Some(model), assessment: Some(assessment), failures: judge.failures });
        }
        let error = reply.get("error").cloned().unwrap_or_else(|| json!({"kind":"invalid_scores"}));
        judge.failures.push(json!({"model":model,"error":error}));
    }
    Ok(judge)
}

type MapShape = BTreeMap<String, BTreeSet<String>>;

fn map_shape(text: &str) -> Res<MapShape> {
    Ok(crate::orch::parse::parse_map(text).map_err(invalid)?.modules.into_iter().map(|module| (module.id, module.depends.into_iter().collect())).collect())
}
fn distinct_maps(candidates: &[Candidate]) -> Res<bool> {
    let mapped = candidates
        .iter()
        .filter_map(|row| Some((row.seat.as_ref()?, row.artifact.as_ref()?)))
        .map(|(seat, text)| Ok((seat.family.as_str(), map_shape(text)?)))
        .collect::<Res<Vec<_>>>()?;
    Ok(mapped.iter().enumerate().any(|(i, (family, shape))| mapped[..i].iter().any(|(prior, other)| family != prior && shape != other)))
}

pub fn start(store: &Path, spec: &ArenaSpec) -> Res<String> {
    start_with_models(store, spec, configured_models(store)?)
}
pub fn start_with_models(store: &Path, spec: &ArenaSpec, models: ArenaModels) -> Res<String> {
    start_subject(store, &spec.id, spec, models)
}

pub fn start_subject(store: &Path, subject: &str, spec: &ArenaSpec, models: ArenaModels) -> Res<String> {
    base::require_slug("arena subject", subject)?;
    base::require_slug("arena id", &spec.id)?;
    if !summary::valid_scope(subject, &spec.id, &spec.kind) {
        return Err(invalid("arena id must match its subject or be a reframe of it; map is reserved for map arenas"));
    }
    let store = canonical(store)?;
    let map_plan = if spec.kind == "map" {
        let path = base::arena::map_input(&store);
        match fs::read_to_string(&path) {
            Ok(plan) => Some(plan),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(io_error(&path, error)),
        }
    } else { None };
    let frame = read_frame(&store, subject, spec, models, map_plan.as_deref())?;
    let root = dir_under(&store, &Path::new("arena").join(&frame.id))?;
    let _lock = lock_path(&root.join("run.lock"))?;
    let frame_path = root.join("frame.json");
    match load::<Frame>(&frame_path)? {
        Some(prior) if prior != frame => return Err(invalid("arena id already has a different frame")),
        Some(_) => {}
        None => save(&frame_path, &frame)?,
    }
    summary::publish(&store, &frame)?;
    if load::<Run>(&root.join("ready.json"))?.is_some() {
        return Ok(frame.id);
    }
    let work = if let Some(scratch) = &frame.scratch {
        let home = scratch_home()?;
        dir_under(&home, scratch.strip_prefix(&home).map_err(|_| invalid("scratch outside data home"))?)?
    } else {
        root.clone()
    };
    let mut candidates = Vec::with_capacity(frame.runners.len());
    if let Some(artifact) = &frame.incumbent {
        let path = dir_under(&work, Path::new("candidate-0"))?;
        write(&path.join("artifact.md"), artifact.as_bytes())?;
        candidates.push(Candidate { label: "candidate-0".into(), status: "incumbent".into(), artifact: Some(artifact.clone()), ..Candidate::default() });
    }
    let map_context = if frame.kind == "map" {
        let task = map_plan.as_deref()
            .and_then(|plan| frame.task.brief.strip_suffix(plan.trim_end()))
            .unwrap_or(&frame.task.brief)
            .trim_end();
        format!(
            "{}\nSAVED PLAN BEGIN\n{}\nSAVED PLAN END\nTask and references: {}",
            crate::orch::map_template(),
            map_plan.as_deref().unwrap_or("(no saved plan)"),
            json!({"task":task, "references":frame.references}),
        )
    } else { String::new() };
    let prompt = if frame.kind == "map" {
        format!(
            "{}\n{}\n{map_context}\nYour read access is limited to this packet. Use the saved plan and supplied code facts. \
             Return artifact, rationale and red_flags strings. Put the raw module map in artifact with no enclosing fence.",
            super::pstack::role("architect-runner")?,
            super::pstack::skill("architect")?
        )
    } else {
        format!("Produce an independent candidate artifact and rationale with alternatives considered.\nReturn artifact, rationale and red_flags strings.\n{}",
            json!({"task":frame.task.brief,"references":frame.references}))
    };
    let offset = candidates.len();
    let finished = thread::scope(|scope| {
        let mut jobs = Vec::new();
        for (i, requested) in (offset..).zip(&frame.runners) {
            let (store, work, frame, prompt) = (&store, &work, &frame, &prompt);
            jobs.push(thread::Builder::new().spawn_scoped(scope, move || candidate(store, work, frame, i, requested, prompt)).map_err(|e| Failure::new("spawn", e.to_string()))?);
        }
        let outcomes: Vec<_> = jobs.into_iter().map(|job| job.join().map_err(|_| Failure::new("runner", "runner panicked"))?).collect();
        outcomes.into_iter().collect::<Res<Vec<_>>>()
    })?;
    candidates.extend(finished);
    let judge = judge(&root, &frame, &candidates, &map_context)?;
    let reframe = (frame.kind == "map" && !distinct_maps(&candidates)?) || judge.assessment.as_ref().is_some_and(|a| a.reframe);
    save(&root.join("ready.json"), &Run { candidates, judge, reframe })?;
    Ok(frame.id)
}

fn scratch_artifact(root: &Path, name: &str) -> Res<(PathBuf, String)> {
    let path = Path::new(name);
    if !path.components().all(|part| matches!(part, Component::Normal(_))) {
        return Err(invalid("prototype artifact must be inside its scratch directory"));
    }
    let path = canonical(&root.join(path))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err(invalid("prototype artifact must be a nonempty file inside its scratch directory"));
    }
    let bytes = fs::read(&path).map_err(|e| io_error(&path, e))?;
    if bytes.is_empty() {
        return Err(invalid("prototype artifact is empty"));
    }
    Ok((path, revision_of(&bytes)))
}
fn prototype(frame: &Frame, note: &mut Value) -> Res<()> {
    let Some(scratch) = &frame.scratch else {
        return Ok(());
    };
    let root = canonical(scratch)?;
    if &root != scratch {
        return Err(invalid("prototype scratch directory redirects"));
    }
    let proof = &mut note["prototype"];
    let variants = proof["variants"].as_array().filter(|v| !v.is_empty()).ok_or_else(|| invalid("prototype needs labelled observations"))?;
    if variants.len() > 1 || frame.task.variants.len() > 1 {
        let switcher = proof["switcher"].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| invalid("prototype variants need one shared switcher"))?;
        scratch_artifact(&root, switcher)?;
    }
    let mut artifacts = BTreeMap::new();
    let mut labels = BTreeSet::new();
    let mut paths = BTreeSet::new();
    for variant in variants {
        let label = variant["label"].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| invalid("observation needs a variant label"))?;
        let name = variant["artifact"].as_str().filter(|s| !s.trim().is_empty()).ok_or_else(|| invalid("observation needs an artifact"))?;
        let (path, hash) = scratch_artifact(&root, name)?;
        if !matches!(variant["kind"].as_str(), Some("screenshot" | "timing" | "observation")) || !labels.insert(label) || !paths.insert(path) {
            return Err(invalid("each labelled variant needs its own observation artifact"));
        }
        artifacts.insert(name.to_owned(), hash);
    }
    if !frame.task.variants.is_empty() && labels != frame.task.variants.iter().map(String::as_str).collect() {
        return Err(invalid("all declared prototype variants need labelled observations"));
    }
    let decision = &proof["decision"];
    if nonempty(&decision["text"]).is_none() || !decision["artifact"].as_str().is_some_and(|name| artifacts.contains_key(name)) {
        return Err(invalid("prototype decision must cite a recorded observation artifact"));
    }
    proof["artifact_hashes"] = json!(artifacts);
    Ok(())
}
fn check_close(frame: &Frame, run: &Run, note: &mut Value) -> Res<()> {
    if frame.task.race {
        return Err(invalid("a RACE brief cannot use an arena rubric-graft close"));
    }
    let labels = submitted(&run.candidates);
    let (families, artifacts): (BTreeSet<_>, BTreeSet<_>) = run.candidates.iter()
        .filter(|row| row.status == "submitted")
        .filter_map(|row| Some((row.seat.as_ref()?.family.as_str(), row.artifact.as_deref()?)))
        .unzip();
    if frame.kind == "map" && run.reframe {
        return Err(invalid("map needs two structurally distinct candidates from different families; reframe the task"));
    }
    if run.reframe {
        return Err(invalid("judge requires reframing before synthesis"));
    }
    if frame.task.one_way_door && artifacts.len() < 3 {
        return Err(invalid("one-way-door decisions require at least three submitted arms"));
    }
    if frame.task.novel || frame.task.one_way_door || frame.kind == "prototype" {
        if families.len() < 2 || artifacts.len() < 2 {
            return Err(invalid("at least two distinct submitted arms from different families are required"));
        }
        for row in run.candidates.iter().filter(|row| row.status == "submitted") {
            if !summary::arm_verify(&note["arm_verify"][&row.label]).is_some_and(|verify| verify.passed) {
                return Err(Failure::new("arm_unverified", format!("{} needs passing arm VERIFY evidence", row.label)));
            }
        }
    }
    let base = note["base"].as_str().filter(|label| labels.contains(label)).ok_or_else(|| invalid("synthesis base must name a submitted candidate"))?;
    if nonempty(&note["reason"]).is_none()
        || nonempty(&note["convergence"]).is_none()
        || note["rejections"].as_array().is_none_or(|rows| rows.iter().any(|row| nonempty(row).is_none()))
        || note["verify"]["passed"] != true
        || nonempty(&note["verify"]["result"]).is_none()
    {
        return Err(invalid("synthesis requires rationale, rejections, convergence and a passing verify result"));
    }
    let scores: Vec<Score> = serde_json::from_value(note["scores"].clone()).map_err(|e| invalid(format!("synthesis scores: {e}")))?;
    validate_scores(&scores, &labels, &frame.rubric)?;
    let grafts = note["grafts"].as_array().ok_or_else(|| invalid("synthesis requires a graft list"))?;
    for graft in grafts {
        if !graft["source"].as_str().is_some_and(|source| source != base && labels.contains(source)) || nonempty(&graft["change"]).is_none() {
            return Err(invalid("each graft needs a change and its non-base source candidate"));
        }
    }
    if run.judge.assessment.as_ref().is_some_and(|a| a.base != base) && nonempty(&note["disagreement"]).is_none() {
        return Err(invalid("base disagreement requires an explanation"));
    }
    if frame.incumbent.is_some() && note["incumbent"] != if base == "candidate-0" { "kept" } else { "replaced" } {
        return Err(invalid("synthesis must state whether the incumbent was kept or replaced"));
    }
    prototype(frame, note)
}

pub fn close(store: &Path, id: &str, synthesis: &Path) -> Res<()> {
    base::require_slug("arena id", id)?;
    let text = read_text(synthesis, "synthesis")?;
    let mut note: Value = decode(text.as_bytes(), "synthesis")?;
    let store = canonical(store)?;
    let root = store.join("arena").join(id);
    if canonical(&root)? != root {
        return Err(invalid("arena directory redirects"));
    }
    let _lock = lock_path(&root.join("run.lock"))?;
    let frame: Frame = load(&root.join("frame.json"))?.ok_or_else(|| invalid("arena has no frame"))?;
    let run: Run = load(&root.join("ready.json"))?.ok_or_else(|| invalid("arena has not finished running"))?;
    if frame.id != id {
        return Err(invalid("arena frame belongs to a different scope"));
    }
    let path = root.join("closed.json");
    if let Some(mut closed) = load::<ArenaRecord>(&path)? {
        if closed.id != id || closed.kind != frame.kind || closed.run != run
            || closed.merge_eligible != frame.scratch.is_none()
        {
            return Err(Failure::new("arena_inconsistent", "closed record does not match the frame and ready run"));
        }
        if frame.scratch.is_some() {
            closed.synthesis.evidence.get_mut("prototype").and_then(Value::as_object_mut)
                .ok_or_else(|| invalid("missing recorded prototype"))?.remove("artifact_hashes");
        }
        return if closed.id == id && note == json!(closed.synthesis) { Ok(()) }
            else { Err(invalid("arena already closed with a different synthesis")) };
    }
    check_close(&frame, &run, &mut note)?;
    let synthesis = serde_json::from_value(note).map_err(|e| invalid(format!("synthesis: {e}")))?;
    save(&path, &ArenaRecord { id: id.into(), merge_eligible: frame.kind != "prototype", kind: frame.kind, run, synthesis })
}

pub fn record(store: &Path, scope: &str) -> Res<Option<Value>> {
    read_record(store, scope)?.map(serde_json::to_value).transpose().map_err(|e| invalid(e.to_string()))
}
pub fn read_record(store: &Path, scope: &str) -> Res<Option<ArenaRecord>> {
    base::require_slug("arena scope", scope)?;
    let arena = canonical(store)?.join("arena");
    let root = arena.join(scope);
    if !existing_dir(&arena)? || !existing_dir(&root)? {
        return Ok(None);
    }
    let closed: Option<ArenaRecord> = load(&root.join("closed.json"))?;
    if closed.as_ref().is_some_and(|row| row.id != scope) {
        return Err(invalid("arena record belongs to a different scope"));
    }
    Ok(closed)
}

pub fn command(store: &Path, args: &[String]) -> i32 {
    if let Err(e) = run_command(store, args) {
        eprintln!("axiom: {e}");
        return 2;
    }
    0
}
