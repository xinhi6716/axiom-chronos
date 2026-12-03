use super::*;
use std::sync::OnceLock;

type OwnerLint = fn(&str) -> Vec<(String, usize, String)>;
static OWNER_LINT: OnceLock<OwnerLint> = OnceLock::new();

pub(crate) fn install_owner_lint(lint: OwnerLint) {
    let _ = OWNER_LINT.set(lint);
}

pub(super) fn settle_result(
    store: Option<&Path>,
    event: &Value,
    model: &str,
    previous_cost: &mut f64,
    pending_turns: &AtomicUsize,
) -> Res<()> {
    if let Some(store) = store {
        record_spend(store, event, model, *previous_cost)?;
    }
    if let Some(total) = event["total_cost_usd"].as_f64() {
        *previous_cost = total;
    }
    if event["origin"]["kind"] != "task-notification" {
        let _ = pending_turns.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
            n.checked_sub(1)
        });
    }
    Ok(())
}

pub(super) fn record_spend(store: &Path, event: &Value, model: &str, previous: f64) -> Res<()> {
    let models = event["modelUsage"].as_object().filter(|m| !m.is_empty());
    let tokens = |per_model: &str, aggregate: &str| match models {
        Some(models) => models
            .values()
            .try_fold(0_u64, |n, usage| n.checked_add(usage[per_model].as_u64()?)),
        None => event["usage"][aggregate].as_u64(),
    };
    let input = tokens("inputTokens", "input_tokens");
    let output = tokens("outputTokens", "output_tokens");
    let total = event["total_cost_usd"].as_f64();
    let usd = total.map(|n| n - previous);
    if usd.is_some_and(|n| !n.is_finite() || n < 0.0) {
        return Err(Failure::new(
            "invalid_argument",
            "invalid cumulative session spend",
        ));
    }
    let model = models
        .filter(|m| m.len() == 1)
        .and_then(|m| m.keys().next())
        .map_or(model, String::as_str);
    let unpriced = if usd.is_some() {
        Some(0)
    } else {
        input.zip(output).and_then(|(i, o)| i.checked_add(o))
    };
    let receipt = json!({"model":model,"usd":usd,"input_tokens":input,"output_tokens":output,
        "cached_input_tokens":null,"uncached_input_tokens":null,"unpriced_tokens":unpriced,
        "usage_unknown":input.is_none() || output.is_none()});
    let pending = store.join("receipts/core-spend-pending");
    let published = flush_pending_spend(store, &pending)
        .and_then(|()| budgets::record_receipt(store, Role::Core, &receipt, "session").map(|_| ()));
    match published {
        Err(e) if e.kind == "lock_timeout" => {
            std::fs::create_dir_all(&pending).map_err(failure)?;
            let id = base::unique();
            let bytes = serde_json::to_vec(&receipt).map_err(failure)?;
            base::atomic_write(&pending.join(format!("{id}.json")), &bytes).map_err(failure)?;
            eprintln!("core spend receipt {id} deferred until the next result: {e}");
            Ok(())
        }
        other => other,
    }
}

fn flush_pending_spend(store: &Path, pending: &Path) -> Res<()> {
    use std::fs;
    let files = match fs::read_dir(pending) {
        Ok(files) => files,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(failure(e)),
    };
    let mut paths = files.map(|entry| entry.map(|e| e.path()).map_err(failure))
        .collect::<Res<Vec<_>>>()?;
    paths.sort_unstable();
    for path in paths {
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            return Err(failure("invalid pending session receipt name"));
        };
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(failure(e)),
        };
        let receipt = serde_json::from_slice(&bytes).map_err(failure)?;
        budgets::settle_session_receipt(store, id, &receipt)?;
        match fs::remove_file(&path) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(failure(e)),
        }
    }
    Ok(())
}

pub(super) fn render(
    renderer: &mut Renderer,
    event: &Value,
    out: &mut dyn Write,
    home: &Path,
    session: &Mutex<Option<String>>,
) -> Res<()> {
    renderer.event_with_owner(event, out, |text, out| {
        if !text.trim().is_empty() {
            if let Some(store) = session_store(home, session) {
                lint_requested_output(&store, text, out)?;
            }
        }
        Ok(())
    })
}

fn lint_requested_output(store: &Path, text: &str, out: &mut dyn Write) -> Res<()> {
    let history = orch::events::read_events(store, 0)?;
    let consumed = |rows: &[orch::events::Event]| {
        rows.iter()
            .rev()
            .find(|e| e.kind == "owner_output_linted")
            .and_then(|e| e.data["applied_seq"].as_u64())
    };
    let last = consumed(&history);
    let Some(request) = history
        .iter()
        .rev()
        .take_while(|e| last.is_none_or(|seq| e.seq > seq))
        .find(|e| e.kind == "interjection_applied" && e.data["output_lint"] == "unslop")
    else {
        return Ok(());
    };
    let lint = OWNER_LINT.get().ok_or_else(|| Failure::new("not_installed", "owner output lint is unavailable"))?;
    let hits = lint(text);
    let findings: Vec<_> = hits
        .iter()
        .map(|(rule, line, _)| json!({"rule":rule,"line":line}))
        .collect();
    let data = json!({"skill":"unslop","id":request.data["id"],"applied_seq":request.seq,
        "sha256":base::sha256_hex(text.as_bytes()),"findings":findings});
    let recorded =
        orch::events::append_if(store, "owner_output_linted", None, None, data, |rows| {
            if consumed(rows).is_some_and(|seq| seq >= request.seq) {
                Err(Failure::new(
                    "already_linted",
                    "another output consumed the requested lint",
                ))
            } else {
                Ok(())
            }
        });
    match recorded {
        Err(e) if e.kind == "already_linted" => return Ok(()),
        other => other?,
    };
    for (rule, line, excerpt) in hits {
        writeln!(out, "unslop line {line} (rule {rule}): {excerpt}").map_err(failure)?;
    }
    Ok(())
}
