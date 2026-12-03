use super::{current_attempt, evidence, parse, read_units, set_unit_state, unit_brief, with_lock, Evidence};
use crate::base::{self, events, Failure, Res};
use serde_json::{json, Value};
use std::{fs, io::ErrorKind, path::Path};

fn incomplete(detail: impl Into<String>) -> Failure {
    Failure::new("proof_incomplete", detail)
}

fn io(err: std::io::Error) -> Failure {
    Failure::new("io", err.to_string())
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn sha256(value: &Value) -> bool {
    text(value).is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn status(value: &Value) -> Option<&str> {
    value["status"]
        .as_str()
        .filter(|s| matches!(*s, "PASS" | "FAIL" | "NOT_RUN"))
}

fn required(ok: bool, field: &str) -> Res<()> {
    if ok {
        Ok(())
    } else {
        Err(incomplete(format!("missing or invalid {field}")))
    }
}

fn runs(value: &Value) -> &[Value] {
    match value {
        Value::Array(rows) => rows,
        Value::Object(_) => std::slice::from_ref(value),
        _ => &[],
    }
}

fn valid_shape(unit: &str, r: &Value) -> Res<()> {
    required(r["v"].as_u64() == Some(1), "receipt version")?;
    required(!unit.is_empty() && r["unit"] == unit, "receipt unit")?;
    required(
        text(&r["attempt_id"]).is_some() && text(&r["tree"]).is_some(),
        "attempt_id or tree",
    )?;
    let revision = &r["e01_revision"];
    required(
        status(revision).is_some() && text(&revision["commit"]).is_some(),
        "E01 REVISION",
    )?;
    let repro = &r["e02_repro"];
    required(
        status(repro).is_some()
            && (repro["status"] == "NOT_RUN"
                || (text(&repro["command"]).is_some() && sha256(&repro["red_output_sha256"]))),
        "E02 REPRO",
    )?;
    let rows = runs(&r["e03_run"]);
    required(
        !rows.is_empty()
            && rows.iter().all(|row| {
                matches!(
                    (status(row), row["exit"].as_i64()),
                    (Some("PASS"), Some(0)) | (Some("NOT_RUN"), None)
                ) || (status(row) == Some("FAIL") && row["exit"].as_i64().is_some_and(|n| n != 0))
            })
            && rows.iter().all(|row| text(&row["command"]).is_some()),
        "E03 RUN",
    )?;
    let proof = &r["e04_proof"];
    required(
        status(proof).is_some() && text(&proof["kind"]).is_some(),
        "E04 PROOF",
    )?;
    let limits = &r["e05_limits"];
    required(
        status(limits).is_some()
            && limits["not_run"].as_array().is_some_and(|rows| {
                rows.iter().all(|row| {
                    ["check", "reason", "missing_tool"]
                        .iter()
                        .all(|key| text(&row[*key]).is_some())
                })
            }),
        "E05 LIMITS",
    )
}

fn unit_key(unit: &str) -> Res<()> {
    required(
        !unit.is_empty()
            && !matches!(unit, "." | "..")
            && unit
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')),
        "unit id",
    )
}

fn load(path: &Path) -> Res<Vec<Value>> {
    match fs::read_to_string(path) {
        Ok(data) => data
            .lines()
            .enumerate()
            .map(|(i, row)| {
                serde_json::from_str(row)
                    .map_err(|e| incomplete(format!("proof.jsonl line {}: {e}", i + 1)))
            })
            .collect(),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(vec![]),
        Err(e) => Err(io(e)),
    }
}

/// Stores the v1 evidence row for a unit attempt. Re-recording the same attempt
/// replaces that row without dropping evidence from other attempts.
pub fn record(store: &Path, unit: &str, receipt: &Value) -> Res<()> {
    with_lock(store, false, || record_locked(store, unit, receipt))
}

pub(super) fn record_locked(store: &Path, unit: &str, receipt: &Value) -> Res<()> {
    unit_key(unit)?;
    valid_shape(unit, receipt)?;
    let dir = store.join("evidence");
    let path = dir.join("proof.jsonl");
    let mut rows = load(&path)?;
    if let Some(old) = rows
        .iter_mut()
        .find(|r| r["unit"] == unit && r["attempt_id"] == receipt["attempt_id"])
    {
        *old = receipt.clone();
    } else {
        rows.push(receipt.clone());
    }
    let mut data = Vec::new();
    for row in rows {
        serde_json::to_writer(&mut data, &row).map_err(|e| incomplete(e.to_string()))?;
        data.push(b'\n');
    }
    fs::create_dir_all(&dir).map_err(io)?;
    base::atomic_write(&path, &data).map_err(io)
}

#[derive(Clone, Copy)]
enum Class {
    Ui,
    Perf,
    Quality,
}

fn is_perf(name: &str) -> bool {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|part| matches!(part, "perf" | "performance"))
}

fn class(store: &Path, module: &str, scope: &[String], test_only: impl FnOnce(bool) -> bool) -> Res<Class> {
    if is_perf(module) || scope.iter().any(|p| is_perf(p)) {
        return Ok(Class::Perf);
    }
    let plan = read_json(&store.join("astra/plan.json"))?.unwrap_or(Value::Null);
    if plan["changes"].as_array().is_some_and(|changes| {
        changes
            .iter()
            .any(|change| change["id"] == module && text(&change["area"]).is_some_and(is_perf))
    }) {
        return Ok(Class::Perf);
    }
    let (mut desktop, mut wide) = (false, false);
    for p in scope {
        let normalized = p.replace('\\', "/");
        let p = normalized.trim_start_matches("./");
        desktop |= matches!(p, "src/desktop" | "src/desktop.rs") || p.starts_with("src/desktop/");
        wide |= matches!(p, "src" | "src/" | "." | "");
    }
    if (desktop || wide) && !test_only(!desktop) {
        Ok(Class::Ui)
    } else {
        Ok(Class::Quality)
    }
}

/// Whether the gate holds `unit` to the Quality class's runs (types, lint and matrix tests).
pub(super) fn quality_class(store: &Path, unit: &str, repo: &Path, tree: &str, rows: &[Evidence]) -> Res<bool> {
    let track = read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .map(|u| u.track)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let scope = unit_brief(store, unit)?.scope;
    let class = class(store, &track, &scope, |wide| {
        desktop_test_only(repo, "HEAD", tree, &scope, rows, wide, || super::lifecycle::proof_base(store, unit))
            .unwrap_or(false)
    })?;
    Ok(matches!(class, Class::Quality))
}

type DesktopTestOnly = fn(&Path, &str, Option<&str>, &str, Option<&str>, &[String]) -> Res<Option<bool>>;
static DESKTOP_TEST_ONLY: std::sync::OnceLock<DesktopTestOnly> = std::sync::OnceLock::new();

pub(crate) fn install_desktop_test_classifier(classify: DesktopTestOnly) {
    DESKTOP_TEST_ONLY.set(classify).expect("desktop test classifier already installed");
}

fn desktop_test_only(repo: &Path, revision: &str, tree: &str, scope: &[String], rows: &[Evidence],
    wide: bool, checkpoint_base: impl FnOnce() -> Option<String>) -> Option<bool> {
    let (classify, tree) = DESKTOP_TEST_ONLY.get().zip(tree.strip_prefix("tree:"))?;
    let run = rows.iter().rfind(|row| row.kind == "run" && row.exit_code == 0)
        .and_then(|row| row.commit.strip_prefix("tree:"));
    if wide {
        let base = if run.is_none() { checkpoint_base() } else { None };
        let base = run.or_else(|| base.as_deref().and_then(|base| base.strip_prefix("tree:")));
        return classify(repo, revision, base, tree, None, scope).unwrap_or(Some(false));
    }
    let run = run?;
    let source = super::snapshot(repo, &["src/".to_owned()]);
    let source = source.strip_prefix("tree:")?;
    classify(repo, revision, Some(run), tree, Some(source), scope).unwrap_or(Some(false))
}

fn read_json(path: &Path) -> Res<Option<Value>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|e| incomplete(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(io(e)),
    }
}

fn meets_class(class: Class, proof: &Value) -> bool {
    if proof["status"] != "PASS" || text(&proof["artifact"]).is_none() {
        return false;
    }
    match class {
        Class::Ui => {
            proof["kind"] == "journey"
                && text(&proof["feature"]).is_some()
                && text(&proof["end_state"]).is_some()
                && match proof["writes"].as_bool() {
                    Some(false) => true,
                    Some(true) => {
                        proof["side_effects"]["checked"] == true
                            && ["store_diff", "file_diff"]
                                .iter()
                                .any(|key| text(&proof["side_effects"][*key]).is_some())
                    }
                    None => false,
                }
        }
        Class::Perf => {
            proof["kind"] == "profile_pair"
                && sha256(&proof["method_sha256"])
                && text(&proof["base"]).is_some()
                && text(&proof["change"]).is_some()
                && proof["base"] != proof["change"]
        }
        Class::Quality => true,
    }
}

fn emit_once(store: &Path, kind: &str, module: &str, unit: &str, data: Value) -> Res<()> {
    match events::append_if(
        store,
        kind,
        Some(module),
        Some(unit),
        data.clone(),
        |rows| {
            if rows.iter().any(|r| {
                r.kind == kind
                    && r.unit.as_deref() == Some(unit)
                    && (r.data == data
                        || (kind == "check_obligation" && r.data["follow_on"] == data["follow_on"]))
            }) {
                Err(Failure::new("proof_event_exists", kind))
            } else {
                Ok(())
            }
        },
    ) {
        Ok(_) => Ok(()),
        Err(e) if e.kind == "proof_event_exists" => Ok(()),
        Err(e) => Err(e),
    }
}

fn missing_check(store: &Path, module: &str, unit: &str, class: Class, receipt: &Value) -> Res<()> {
    let (class, check) = match class {
        Class::Ui => ("C01", "journey"),
        Class::Perf => ("C02", "profile_pair"),
        Class::Quality => return Err(incomplete("missing passing E04 PROOF")),
    };
    let proof = &receipt["e04_proof"];
    let missing_tool = (proof["kind"] == check)
        .then(|| text(&proof["missing_tool"]))
        .flatten()
        .or_else(|| {
            receipt["e05_limits"]["not_run"]
                .as_array()
                .and_then(|rows| {
                    rows.iter()
                        .find(|r| r["check"] == check)
                        .and_then(|r| text(&r["missing_tool"]))
                })
        });
    set_unit_state(store, unit, "blocked_missing_check")?;
    emit_once(
        store,
        "alert",
        module,
        unit,
        json!({"message":"missing check","class":class,"check":check,"attempt_id":receipt["attempt_id"]}),
    )?;
    if let Some(missing_tool) = missing_tool {
        emit_once(
            store,
            "tool_gap",
            module,
            unit,
            json!({"unit":unit,"class":class,"check":check,"missing_tool":missing_tool}),
        )?;
    }
    Err(Failure::new(
        "blocked_missing_check",
        format!("{unit}: missing check {class} {check}"),
    ))
}

pub(super) fn quality_runs(receipt: &Value, brief: &parse::Brief) -> bool {
    let rows = runs(&receipt["e03_run"]);
    let ran = |kind: &str, command: &str| {
        rows.iter()
            .any(|r| r["kind"] == kind && r["status"] == "PASS" && r["command"] == command)
    };
    rows.iter()
        .any(|r| r["kind"] == "types" && r["status"] == "PASS")
        && ran("lint", "axiom lint --code")
        && if brief.test_matrix.is_empty() {
            rows.iter()
                .any(|r| r["kind"] == "matrix" && r["status"] == "PASS")
        } else {
            brief
                .test_matrix
                .iter()
                .all(|row| ran("matrix", &row.command))
        }
}

pub(super) fn check_selfcheck(store: &Path, unit: &str, brief: &parse::Brief) -> Res<()> {
    if let Some(report) = read_json(&store.join("reports").join(format!("{unit}.selfcheck.json")))?
    {
        let findings = report["findings"]
            .as_array()
            .ok_or_else(|| incomplete("invalid self-check findings"))?;
        let mut blocked = vec![];
        for f in findings.iter().filter(|f| f["fixed"] != true) {
            let (kind, reference, detail) = (
                text(&f["kind"]).unwrap_or("unknown"),
                text(&f["reference"]).unwrap_or_default(),
                text(&f["detail"]).unwrap_or_default(),
            );
            if kind == "untested" && route_coverage(store, unit, brief, reference, detail)? {
                continue;
            }
            blocked.push(format!("{kind} {reference}: {detail}"));
        }
        if !blocked.is_empty() || report["status"] == "fail" {
            return Err(Failure::new(
                "selfcheck_blocked",
                format!("{unit}: {}", blocked.join("; ")),
            ));
        }
    }
    Ok(())
}

type Binding = crate::base::verify::ProofBinding;
type Journey = fn(&Path, &Path, &str, &parse::Brief, &dyn Fn() -> Res<Binding>) -> Res<Value>;

pub(crate) struct JourneyPorts {
    pub run: Journey,
    pub proof: fn(&Path, &str, &Binding) -> Res<Option<Value>>,
    pub smoke: fn(&Path, &str, &str, Option<&Binding>) -> Res<()>,
}

static JOURNEY: std::sync::OnceLock<JourneyPorts> = std::sync::OnceLock::new();

pub(crate) fn install_journey(ports: JourneyPorts) {
    JOURNEY.get_or_init(|| ports);
}

pub(super) fn journey() -> Res<&'static JourneyPorts> {
    JOURNEY.get().ok_or_else(|| Failure::new("seam_not_installed", "install the journey proof provider"))
}

pub(super) fn current_receipt(store: &Path, unit: &str) -> Res<Option<Value>> {
    let Some(attempt) = current_attempt(store, unit)? else {
        return Ok(None);
    };
    let rows = load(&store.join("evidence/proof.jsonl"))?;
    Ok(rows.into_iter().rfind(|row| row["unit"] == unit && row["attempt_id"] == attempt))
}

pub(super) fn block_missing_journey(store: &Path, unit: &str, attempt: &str) -> Res<()> {
    let track = read_units(store)?.into_iter().find(|row| row.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?.track;
    let rows = load(&store.join("evidence/proof.jsonl"))?;
    let receipt = rows.iter().rfind(|row| row["unit"] == unit && row["attempt_id"] == attempt)
        .ok_or_else(|| incomplete("missing current journey receipt"))?;
    missing_check(store, &track, unit, Class::Ui, receipt)
}

/// Refuses ACCEPT and review unless the unit has passing class-specific evidence.
pub fn gate(store: &Path, unit: &str) -> Res<()> {
    gate_with_repo(store, unit, None)
}

/// Runs the proof gate with Git evidence from the unit's checkout when available.
pub fn gate_with_repo(store: &Path, unit: &str, repo: Option<&Path>) -> Res<()> {
    unit_key(unit)?;
    let u = read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let brief = unit_brief(store, unit)?;
    check_selfcheck(store, unit, &brief)?;
    let attempt = current_attempt(store, unit)?;
    let history = load(&store.join("evidence/proof.jsonl"))?;
    let receipt = history.iter().rev().find(|r| {
        r["unit"] == unit
            && attempt
                .as_ref()
                .is_none_or(|a| r["attempt_id"] == a.as_str())
    });
    let r = receipt.unwrap_or(&Value::Null);
    let rows = evidence(store, unit)?;
    let verify = rows.iter().rfind(|row| row.kind == "verify");
    let class = class(store, &u.track, &brief.scope, |wide| {
        let Some(repo) = repo else { return false; };
        let revision = text(&r["e01_revision"]["commit"]);
        if wide {
            let classify = |tree: &str| desktop_test_only(repo, revision.unwrap_or("HEAD"), tree,
                &brief.scope, &rows, true, || super::lifecycle::proof_base(store, unit));
            return verify.filter(|row| row.exit_code == 0)
                .and_then(|row| classify(&row.commit))
                .or_else(|| classify(&super::snapshot(repo, &brief.scope)))
                .unwrap_or(false);
        }
        let (Some(verify), Some(revision)) = (verify, revision) else { return false; };
        verify.exit_code == 0 && r["tree"] == verify.commit
            && desktop_test_only(repo, revision, &verify.commit, &brief.scope, &rows, false, || None).unwrap_or(false)
            && super::snapshot(repo, &brief.scope) == verify.commit
    })?;
    if !matches!(class, Class::Quality) && !meets_class(class, &r["e04_proof"]) {
        return missing_check(store, &u.track, unit, class, r);
    }
    valid_shape(unit, r)?;
    if let Some(verify) = verify {
        required(
            verify.exit_code == 0 && r["tree"] == verify.commit,
            "proof for the passing VERIFY tree",
        )?;
    }
    required(
        r["e01_revision"]["status"] == "PASS",
        "passing E01 REVISION",
    )?;
    required(r["e02_repro"]["status"] != "FAIL", "E02 REPRO")?;
    required(r["e05_limits"]["status"] != "FAIL", "E05 LIMITS")?;
    required(meets_class(class, &r["e04_proof"]), "passing E04 PROOF")?;
    let failed: Vec<&str> = runs(&r["e03_run"])
        .iter()
        .filter(|r| r["status"] == "FAIL")
        .filter_map(|r| r["kind"].as_str())
        .collect();
    let outputs: Vec<String> = failed
        .iter()
        .filter(|kind| matches!(**kind, "types" | "lint"))
        .map(|kind| format!("reports/{unit}.{kind}.txt"))
        .collect();
    required(
        runs(&r["e03_run"]).iter().any(|r| r["status"] == "PASS") && failed.is_empty(),
        &if outputs.is_empty() {
            "passing E03 RUN".to_owned()
        } else {
            format!("passing E03 RUN (failed: {}; see {})", failed.join(", "), outputs.join(", "))
        },
    )?;
    if matches!(class, Class::Quality) {
        required(
            quality_runs(r, &brief),
            &format!("E03 types, axiom lint --code, and matrix tests (see reports/{unit}.types.txt and reports/{unit}.lint.txt)"),
        )?;
    }
    Ok(())
}

pub(crate) fn route_coverage(
    store: &Path,
    unit: &str,
    brief: &parse::Brief,
    reference: &str,
    detail: &str,
) -> Res<bool> {
    let Some((file, case)) = reference.split_once("::") else {
        return Ok(false);
    };
    let file = file.replace('\\', "/");
    let file = file.trim_start_matches("./");
    if file.is_empty()
        || file.contains(':')
        || file.starts_with('/')
        || file.split('/').any(|p| p == "..")
        || case.trim().is_empty()
        || detail.trim().is_empty()
        || parse::covers(&brief.scope, file)
    {
        return Ok(false);
    }
    let u = read_units(store)?
        .into_iter()
        .find(|u| u.id == unit)
        .ok_or_else(|| Failure::new("not_found", format!("unit {unit} not found")))?;
    let hash = crate::seams::sha256_hex(format!("{unit}\0{file}\0{case}").as_bytes());
    let id = format!("check-{}", &hash[..16]);
    let command = brief
        .test_matrix
        .iter()
        .find(|r| r.file == file && r.case == case)
        .map(|r| r.command.as_str());
    emit_once(
        store,
        "check_obligation",
        &u.track,
        unit,
        json!({"follow_on":id,"row":{"id":id,"kind":"check","file":file,"case":case,"assertion":detail,"command":command}}),
    )?;
    Ok(true)
}

/// Refuses module completion until each emitted check is verified by its follow-on unit.
pub fn done_gate(store: &Path, module: &str) -> Res<()> {
    for event in events::read_events(store, 0)?
        .into_iter()
        .filter(|e| e.kind == "check_obligation" && e.module.as_deref() == Some(module))
    {
        let id =
            text(&event.data["follow_on"]).ok_or_else(|| incomplete("invalid check obligation"))?;
        let row = &event.data["row"];
        if !verified_check(store, id, row)? {
            return Err(Failure::new(
                "selfcheck_blocked",
                format!(
                    "{module}: open check obligation {id} {}::{}",
                    row["file"], row["case"]
                ),
            ));
        }
    }
    Ok(())
}

fn verified_check(store: &Path, unit: &str, obligation: &Value) -> Res<bool> {
    unit_key(unit)?;
    if !read_units(store)?
        .iter()
        .any(|u| u.id == unit && u.state == "verified")
    {
        return Ok(false);
    }
    let brief = unit_brief(store, unit)?;
    closes_obligation(store, unit, &brief.test_matrix, obligation)
}

/// Whether `unit`, whose parsed TEST_MATRIX is `rows`, closes `obligation`: a matching
/// `check` row whose latest engine matrix run passed on the tree of the passing VERIFY.
pub fn closes_obligation(
    store: &Path,
    unit: &str,
    rows: &[parse::MatrixRow],
    obligation: &Value,
) -> Res<bool> {
    let Some(check) = rows.iter().find(|r| {
        r.kind == "check"
            && obligation["id"] == r.id
            && obligation["file"] == r.file
            && obligation["case"] == r.case
            && obligation["assertion"] == r.assertion
    }) else {
        return Ok(false);
    };
    let Some(attempt) = current_attempt(store, unit)? else {
        return Ok(false);
    };
    let prefix = format!("{attempt}|{}|{}", check.id, check.command);
    let rows = evidence(store, unit)?;
    let Some(verify) = rows
        .iter()
        .rev()
        .find(|r| r.kind == "verify" && !r.commit.is_empty())
    else {
        return Ok(false);
    };
    Ok(verify.exit_code == 0
        && rows
            .iter()
            .rev()
            .find(|r| r.kind == "matrix" && r.command == prefix)
            .is_some_and(|r| r.exit_code == 0 && r.commit == verify.commit))
}
