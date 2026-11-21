mod summary;
pub use summary::active;
use crate::base::{self, Failure, Family, Res};
use crate::seams::model_call;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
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
#[derive(Default, Deserialize)]
#[serde(default)]
struct Models {
    core: Core,
    #[serde(flatten)]
    rosters: ArenaModels,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Core {
    planning: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Seat {
    pub requested: String,
    pub model: String,
    pub family: String,
    pub alias: bool,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Candidate {
    pub label: String,
    pub status: String,
    pub seat: Option<Seat>,
    pub artifact: Option<String>,
    pub rationale: Option<String>,
    pub red_flags: Option<String>,
    pub error: Option<Value>,
}
#[derive(Serialize, Deserialize)]
pub struct Run {
    pub candidates: Vec<Candidate>,
    pub judge: Judge,
    pub reframe: bool,
}
#[derive(Serialize, Deserialize)]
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
#[derive(Deserialize, Serialize)]
pub struct Assessment {
    pub base: String,
    pub reason: String,
    pub scores: Vec<Score>,
    #[serde(default)]
    pub reframe: bool,
}
#[derive(Deserialize, Serialize)]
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
fn lock(root: &Path) -> Res<File> {
    let path = root.join("run.lock");
    let file = OpenOptions::new().read(true).write(true).create(true).truncate(false).open(&path).map_err(|e| io_error(&path, e))?;
    file.lock().map_err(|e| io_error(&path, e))?;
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
fn vendor(model: &str) -> Family {
    base::family_of(normalized(model))
}
pub fn runner_family(model: &str) -> &str {
    let model = normalized(model);
    if model == "claude-fable" || model.starts_with("claude-fable-") {
        "claude-fable"
    } else if vendor(model) == Family::Anthropic {
        "claude"
    } else {
        model.split('-').next().unwrap_or(model)
    }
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

const DEFAULT_GEMINI: &str = "gemini-4-neon-high";

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct ArenaModels {
    #[serde(skip)]
    pub picker: String,
    pub arena_runners: Option<Vec<String>>,
    pub architect_runners: Option<Vec<String>>,
    pub cross_judge_pool: Option<Vec<String>>,
}

fn configured_models(store: &Path) -> Res<ArenaModels> {
    let local = load::<BTreeMap<String, Value>>(&store.join("policy.json"))?;
    let home = base::axiom_home()?;
    let document = match local.as_ref().and_then(|p| p.get("models")).filter(|v| !v.is_null()) {
        Some(models) => models.clone(),
        None => load::<Value>(&home.join("settings/models.json"))?
            .map(|v| v.get("models").cloned().ok_or_else(|| invalid("settings/models.json requires models")))
            .transpose()?.unwrap_or_else(|| json!({})),
    };
    let mut models: Models = serde_json::from_value(document).map_err(|e| invalid(format!("models.json: {e}")))?;
    models.rosters.picker = models.core.planning.unwrap_or_else(|| "opus".into());
    Ok(models.rosters)
}

fn read_frame(store: &Path, home: &Path, spec: &ArenaSpec, models: ArenaModels) -> Res<Frame> {
    base::require_slug("arena id", &spec.id)?;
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
    let defaults = || {
        let mut runners = vec!["opus".to_owned(), "gpt-6-astra".to_owned()];
        if task.one_way_door {
            runners.push(DEFAULT_GEMINI.into());
        }
        runners
    };
    let runners = if spec.kind == "map" {
        models.architect_runners.unwrap_or_else(defaults)
    } else if spec.runners.is_empty() {
        models.arena_runners.unwrap_or_else(defaults)
    } else {
        spec.runners.clone()
    };
    if runners.is_empty() {
        return Err(invalid("arena requires at least one runner"));
    }
    let pool = models.cross_judge_pool.unwrap_or_else(|| vec![base::FABLE_MODEL.into(), DEFAULT_GEMINI.into(), "gpt-6-astra".into()]);
    for model in runners.iter().chain(&pool) {
        model_token(model)?;
    }
    let incumbent = spec.incumbent.as_ref().map(|p| read_text(p, "incumbent")).transpose()?;
    let scratch = (spec.kind == "prototype").then(|| {
        let hash = format!("{:x}", Sha256::digest(store.as_os_str().as_encoded_bytes()));
        home.join("scratch/arena").join(hash).join(&spec.id)
    });
    Ok(Frame { id: spec.id.clone(), kind: spec.kind.clone(), task, rubric, runners, incumbent, references, picker, pool, scratch })
}

fn schema(kind: &str) -> Value {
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

fn call(model: &str, cwd: &Path, prompt: &str, schema: &Value) -> Result<(Value, Value), model_call::Error> {
    let model = normalized(model);
    match vendor(model) {
        Family::Anthropic | Family::Google => {
            let reply = model_call::call(&model_call::Request { model, cwd, prompt, schema })?;
            Ok((reply.output, reply.usage))
        }
        Family::OpenAi => {
            let server = crate::codex::AppServer::new(base::resolve_command("AXIOM_CODEX_CMD", "codex")?);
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
            let report = server.run_reading(&request, None, &[], &[])?;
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
    save(&path, &json!({"status":"running","model":model,"usage":null}))?;
    let result = match call(model, cwd, prompt, schema) {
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
fn fallback<'a>(model: &str, error: &'a Value) -> Option<&'a str> {
    let message = error["message"].as_str()?.to_ascii_lowercase();
    if !["model_not_found", "model not found", "invalid model", "unsupported model", "unknown model"].iter().any(|pattern| message.contains(pattern))
        && error["kind"] != "model_unavailable"
    {
        return None;
    }
    advertised_replacement(model, error).or_else(|| match runner_family(model) {
        "claude" => Some("opus"),
        "claude-fable" => Some(base::FABLE_MODEL),
        "gemini" => Some(DEFAULT_GEMINI),
        "gpt" => Some("gpt-6-astra"),
        _ => None,
    }
    .filter(|alt| *alt != normalized(model)))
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
        model = alt.to_owned();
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
        if frame.kind == "map" && (nonempty(&reply["red_flags"]).is_none() || crate::orch::parse::parse_map(artifact).is_err()) {
            row.error = Some(json!({"kind":"candidate","message":"map requires a valid module graph and red-flag screen"}));
        } else {
            write(&cwd.join("artifact.md"), artifact.as_bytes())?;
            if frame.kind == "map" {
                let rel = Path::new("map-candidates").join(&frame.id).join(index.to_string());
                write(&dir_under(store, &rel)?.join("modules.md"), artifact.as_bytes())?;
            }
            row.status = "submitted".into();
            row.artifact = Some(artifact.into());
            row.rationale = Some(rationale.into());
            row.red_flags = nonempty(&reply["red_flags"]).map(str::to_owned);
        }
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

fn judge(root: &Path, frame: &Frame, candidates: &[Candidate]) -> Res<Judge> {
    let mut judge = Judge { status: "skipped".into(), model: None, assessment: None, failures: vec![] };
    let labels = submitted(candidates);
    let prompt = format!(
        "{}\nReturn base, reason, per-candidate criterion scores (candidate, criterion, score, reason), and reframe=true if the task needs reframing before synthesis.\n{}",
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
    let store = canonical(store)?;
    let home = base::data_home()?;
    let home = canonical(&home).or_else(|e| if home.try_exists().map_err(|err| io_error(&home, err))? { Err(e) } else { Ok(home) })?;
    let frame = read_frame(&store, &home, spec, models)?;
    let root = dir_under(&store, &Path::new("arena").join(&frame.id))?;
    let _lock = lock(&root)?;
    let frame_path = root.join("frame.json");
    match load::<Frame>(&frame_path)? {
        Some(prior) if prior != frame => return Err(invalid("arena id already has a different frame")),
        Some(_) => {}
        None => save(&frame_path, &frame)?,
    }
    if load::<Run>(&root.join("ready.json"))?.is_some() {
        return Ok(frame.id);
    }
    let work = if let Some(scratch) = &frame.scratch { dir_under(&home, scratch.strip_prefix(&home).map_err(|_| invalid("scratch outside data home"))?)? } else { root.clone() };
    let mut candidates = Vec::with_capacity(frame.runners.len());
    if let Some(artifact) = &frame.incumbent {
        let path = dir_under(&work, Path::new("candidate-0"))?;
        write(&path.join("artifact.md"), artifact.as_bytes())?;
        candidates.push(Candidate { label: "candidate-0".into(), status: "incumbent".into(), artifact: Some(artifact.clone()), ..Candidate::default() });
    }
    let role = if frame.kind == "map" {
        format!(
            "{}\n{}\nReturn the module map as artifact and report your red-flag screen.",
            super::pstack::role("architect-runner")?,
            super::pstack::skill("architect/references/design-red-flags.md")?
        )
    } else {
        "Produce an independent candidate artifact and rationale with alternatives considered.".into()
    };
    let prompt = format!("{role}\nReturn artifact, rationale and red_flags strings.\n{}", json!({"task":frame.task.brief,"references":frame.references}));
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
    let judge = judge(&root, &frame, &candidates)?;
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
    Ok((path, format!("{:x}", Sha256::digest(&bytes))))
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
    if (frame.task.novel || frame.task.one_way_door || frame.kind == "prototype") && (families.len() < 2 || artifacts.len() < 2) {
        return Err(invalid("at least two distinct submitted arms from different families are required"));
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
    let _lock = lock(&root)?;
    let frame: Frame = load(&root.join("frame.json"))?.ok_or_else(|| invalid("arena has no frame"))?;
    let run: Run = load(&root.join("ready.json"))?.ok_or_else(|| invalid("arena has not finished running"))?;
    if frame.id != id {
        return Err(invalid("arena frame belongs to a different scope"));
    }
    let path = root.join("closed.json");
    if let Some(mut closed) = load::<ArenaRecord>(&path)? {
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

fn command_store() -> Res<PathBuf> {
    let mut store = std::env::var_os("ORCH_STORE").filter(|s| !s.is_empty()).map(PathBuf::from);
    let mut argv = std::env::args_os().skip(1);
    if argv.next().as_deref() == Some(std::ffi::OsStr::new("orch")) {
        while let Some(arg) = argv.next() {
            match arg.to_str() {
                Some("--store") => store = argv.next().map(PathBuf::from),
                Some("--json" | "--force") => {}
                _ => break,
            }
        }
    }
    store.ok_or_else(|| invalid("orch arena requires --store or ORCH_STORE"))
}
fn run_command(args: &[String]) -> Res<()> {
    let Some((action, tail)) = args.split_first() else {
        return Err(invalid("expected arena start or close"));
    };
    let allowed: &[&str] = match action.as_str() {
        "start" => &["--id", "--kind", "--task", "--rubric", "--runners", "--incumbent", "--references"],
        "close" => &["--id", "--synthesis"],
        _ => return Err(invalid("expected arena start or close")),
    };
    let mut options = BTreeMap::new();
    for pair in tail.chunks(2) {
        let flag = pair[0].as_str();
        if !allowed.contains(&flag) {
            return Err(invalid(format!("unknown arena option {flag}")));
        }
        let value = pair.get(1).filter(|v| !v.starts_with("--")).ok_or_else(|| invalid(format!("{flag} requires a value")))?;
        if options.insert(flag, value.as_str()).is_some() {
            return Err(invalid(format!("duplicate {flag}")));
        }
    }
    let required = |flag: &str| options.get(flag).copied().ok_or_else(|| invalid(format!("missing {flag}")));
    let store = command_store()?;
    if action == "start" {
        let spec = ArenaSpec {
            id: options.get("--id").map_or_else(base::unique, |id| (*id).into()),
            kind: options.get("--kind").copied().unwrap_or("design").into(),
            task: required("--task")?.into(),
            rubric: required("--rubric")?.into(),
            runners: options.get("--runners").map_or_else(Vec::new, |v| v.split(',').map(str::trim).map(str::to_owned).collect()),
            incumbent: options.get("--incumbent").map(PathBuf::from),
            references: options.get("--references").map(PathBuf::from),
        };
        let id = start(&store, &spec)?;
        let run: Run = load(&store.join("arena").join(&id).join("ready.json"))?.ok_or_else(|| invalid("missing arena result"))?;
        println!("{}", json!({"id":id,"judge":run.judge.status,"reframe":run.reframe}));
    } else {
        let id = required("--id")?;
        close(&store, id, Path::new(required("--synthesis")?))?;
        let value = record(&store, id)?.ok_or_else(|| invalid("missing closed arena record"))?;
        println!("{value}");
    }
    Ok(())
}
pub fn command(args: &[String]) -> i32 {
    if let Err(e) = run_command(args) {
        eprintln!("axiom: {e}");
        return 2;
    }
    0
}
