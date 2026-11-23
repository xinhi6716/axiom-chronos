use super::*;

pub(crate) fn review_candidate_comments(
    store: &Path, unit: &str, repo: &Path, base_tree: &str, head: &str, candidates: &mut Vec<Value>,
) -> Res<()> {
    let brief = orch::unit_brief(store, unit)?;
    let (home, _) = orch::store::storage_context(store)?;
    let models = policy::effective_models(Some(&home), store)?.models;
    let writer = crate::codex::routing::read_snapshot(store, unit)?.map(|row| row.model)
        .or(orch::evidence(store, unit)?.into_iter().rfind(|row| row.kind == "run").map(|row| row.command))
        .unwrap_or_default();
    let tree = format!("tree:{head}");
    let base = format!("tree:{base_tree}");
    let manifest = orch::report::verified_files(repo, &tree)?;
    let committed = String::from_utf8(git(repo, &["rev-parse", "HEAD^{tree}"])?).map_err(invalid)?;
    let committed = orch::report::verified_files(repo, &format!("tree:{}", committed.trim()))?;
    let mut requests = Vec::new();
    let mut trail = BTreeMap::new();
    let mut uncommitted = Vec::new();
    for row in candidates.iter().filter(|row| row["lane"] == "comment-sicko") {
        let path = row["path"].as_str().ok_or_else(|| invalid("comment finding has no path"))?;
        let location = row["location"].as_str().ok_or_else(|| invalid("comment finding has no location"))?;
        let line = row["line"].as_u64().and_then(|n| usize::try_from(n).ok()).filter(|&n| n > 0)
            .ok_or_else(|| invalid("invalid candidate comment line"))?;
        if !in_scope(Path::new(path), &brief.scope) || !manifest.contains_key(path) {
            return Err(invalid("comment finding is outside the candidate scope"));
        }
        let source = fs::read_to_string(repo.join(path)).map_err(io_failure)?;
        let snippet = source.lines().nth(line - 1).ok_or_else(|| invalid("comment finding line changed"))?;
        if manifest.get(path) == committed.get(path) {
            let reason = super::super::adjudicator::comment_why_trail(store, repo, unit, path, line)?;
            trail.insert(location, reason);
        } else {
            uncommitted.push(location);
        }
        requests.push(json!({"path":path,"line":line,"location":location,"snippet":snippet}));
    }
    let record = json!({"tree":tree,"locations":trail,"uncommitted":uncommitted});
    events::append_event(store, "why_trail", None, Some(unit), record.clone())?;
    let input = ReviewInput {
        home: &home, store, repo, unit, author: base::family_of(&writer),
        core_model: &models.core.planning, models: &models,
        packet: ReviewPacket {
            intent: &brief.goal, contract: &brief.contract, scope: &brief.scope,
            base_tree: &base, verified_tree: &tree,
        },
    };
    let plan = json!({"candidates":requests,"trail":record});
    let reviewed = run_lanes(&input, &[Lane::CommentSicko], sandbox::available, Some(&plan))?;
    candidates.retain_mut(|row| {
        if row["lane"] != "comment-sicko" {
            return true;
        }
        let Some(finding) = reviewed.iter().find(|finding| finding.location.as_deref() == row["location"].as_str())
        else { return false; };
        let correction = format!("{}CommentSicko: {}", row["for_worker"].as_str().unwrap_or(""), finding.text);
        row["message"] = json!(correction);
        row["for_worker"] = json!(correction);
        true
    });
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommentRow {
    file: String,
    line: usize,
    snippet: String,
    verdict: CommentVerdict,
    directive: String,
    encoding: Option<Encoding>,
}

#[derive(Deserialize)]
enum CommentVerdict {
    #[serde(rename = "MUST KILL")]
    Kill,
    #[serde(rename = "KEEP (VERIFIED)")]
    Keep,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Encoding {
    kind: EncodingKind,
    target: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum EncodingKind { Type, RuntimeCheck, Test, Lint }

pub(super) fn comment_schema() -> Value {
    json!({"type":"object","required":["comments"],"additionalProperties":false,"properties":{
        "comments":{"type":"array","items":{
            "type":"object","additionalProperties":false,"required":["file","line","snippet","verdict","directive"],
            "properties":{
                "file":{"type":"string"},"line":{"type":"integer"},"snippet":{"type":"string"},
                "verdict":{"enum":["MUST KILL","KEEP (VERIFIED)"]},"directive":{"type":"string"},
                "encoding":{"type":["object","null"],"required":["kind","target"],"additionalProperties":false,
                    "properties":{"kind":{"enum":["type","runtime_check","test","lint"]},"target":{"type":"string"}}}
            }
        }}
    }})
}

pub(super) fn comment_findings(repo: &Path, scope: &[String], rows: &Value, plan: &Value) -> Res<Vec<LaneFinding>> {
    let rows: Vec<CommentRow> = serde_json::from_value(rows.clone()).map_err(invalid)?;
    if let Some(requests) = plan["candidates"].as_array() {
        if rows.len() != requests.len() || requests.iter().any(|request| {
            rows.iter().filter(|row| request["path"] == row.file && request["line"] == row.line
                && request["snippet"] == row.snippet).count() != 1
        }) {
            return Err(Failure::new("invalid_comment", "comment report must cover each exact candidate once"));
        }
    }
    let mut findings = Vec::new();
    for row in rows {
        let location = format!("{}:{}", row.file, row.line);
        if row.directive.trim().is_empty() {
            return Err(Failure::new("invalid_comment", "comment row requires a directive"));
        }
        let candidate = plan["candidates"].is_array();
        let deletable = if candidate && !row.snippet.trim_start().starts_with("//") {
            true
        } else {
            validate_comment_finding(repo, scope, &location, &row.snippet)?
        };
        let constraint = constraint_comment(&row.snippet);
        if constraint && !row.encoding.as_ref().is_some_and(|encoding| in_scope(Path::new(&encoding.target), scope)) {
            return Err(Failure::new("invalid_comment", "constraint comment requires an in-scope encoding"));
        }
        let claimed_keep = matches!(row.verdict, CommentVerdict::Keep);
        let keep = claimed_keep && resolving_quote(&row.directive, repo)
            && (!candidate || supported_keep(&plan["trail"]["locations"][&location], &row.directive));
        if !constraint && (!deletable || keep) {
            continue;
        }
        findings.push(LaneFinding {
            lane: Lane::CommentSicko,
            severity: if constraint { "held_comment" } else { "minor" }.into(),
            location: Some(location),
            command: None,
            output: Some(row.snippet),
            expected: row.encoding.map(|encoding| json!(encoding).to_string()),
            confidence: Confidence::Inferred,
            text: if candidate && claimed_keep && !keep {
                "Remove the unsupported comment, encode the constraint in code or tests, or link its issue or RFC.".into()
            } else {
                row.directive
            },
        });
    }
    Ok(findings)
}

fn supported_keep(trail: &Value, directive: &str) -> bool {
    ["commits", "pr_discussions"].into_iter().any(|kind| {
        trail[kind].as_object().is_some_and(|entries| entries.iter().any(|(id, text)| {
            directive.contains(id) && text.as_str().is_some_and(|text| {
                let first = usize::from(kind == "commits");
                text.lines().skip(first).any(|line| !line.trim().is_empty())
            })
        }))
    })
}

fn in_scope(path: &Path, scope: &[String]) -> bool {
    !path.as_os_str().is_empty()
        && path.components().all(|part| matches!(part, std::path::Component::Normal(_)))
        && scope.iter().any(|prefix| path.starts_with(Path::new(prefix)))
}

fn constraint_comment(snippet: &str) -> bool {
    let lower = snippet.to_ascii_lowercase();
    ["do not remove", "do not change wording", "too risky", "fine for now"]
        .iter().any(|phrase| lower.contains(phrase))
        || (lower.contains("talk to ") && lower.contains(" before changing"))
}

#[doc(hidden)]
pub fn validate_comment_finding(repo: &Path, scope: &[String], location: &str, snippet: &str) -> Res<bool> {
    let reject = |message| Failure::new("invalid_comment", message);
    let (name, row) = location.rsplit_once(':').ok_or_else(|| reject("expected file and line"))?;
    let path = Path::new(name);
    if !in_scope(path, scope) {
        return Err(reject("comment is outside the unit scope"));
    }
    let root = repo.canonicalize().map_err(io_failure)?;
    let file = root.join(path).canonicalize().map_err(io_failure)?;
    if !file.starts_with(root) || path.extension().is_none_or(|ext| ext != "rs") {
        return Err(reject("comment must resolve to a Rust file within the worktree"));
    }
    let original = fs::read_to_string(file).map_err(io_failure)?;
    let index = row.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).ok_or_else(|| reject("invalid comment line"))?;
    let mut lines: Vec<_> = original.split_inclusive('\n').collect();
    let line = lines.get(index).map(|line| line.trim_end_matches(['\r', '\n']))
        .filter(|line| *line == snippet).ok_or_else(|| reject("comment snippet does not match the reviewed line"))?;
    let trimmed = line.trim_start();
    if !trimmed.starts_with("//") {
        return Err(reject("deletion must name a full comment line"));
    }
    let lower = trimmed.to_ascii_lowercase();
    let exception = trimmed.starts_with("///") || trimmed.starts_with("//!")
        || ["copyright", "spdx-", "license", "rustfmt", "prettier-ignore", "http://", "https://", "rfc", "safety:"]
            .iter().any(|text| lower.contains(text))
        || constraint_comment(line);
    if trimmed.starts_with("///") || trimmed.starts_with("//!") {
        return Ok(false);
    }
    lines.remove(index);
    let tokens = |source: &str| source.parse::<proc_macro2::TokenStream>()
        .map(|tokens| tokens.to_string()).map_err(|_| reject("unable to validate proposed deletion"));
    if tokens(&original)? != tokens(&lines.concat())? {
        return Err(reject("proposed deletion changes code tokens"));
    }
    Ok(!exception)
}
