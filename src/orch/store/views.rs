use super::*;

pub(super) const LEDGER_HEADER: &str = "pr\tsha\tverdict\tevidence\tverifier\tts";
pub(super) const VERDICTS: [&str; 5] = [
    "live-ui-verified",
    "unit-test-verified",
    "type-check-only",
    "verifier-blocked",
    "verifier-failed",
];
pub(super) fn line(s: &str, label: &str) -> Res<String> {
    let v = s.replace(['\r', '\n'], " ").trim().to_string();
    if v.is_empty() {
        Err(fail(format!("{label} must not be empty")))
    } else {
        Ok(v)
    }
}
pub(super) fn required_option(args: &[String], name: &str) -> Res<String> {
    Ok(option(args, name)?
        .ok_or_else(|| fail(format!("{name} is required")))?
        .to_string())
}
pub(super) fn pr(s: &str) -> Res<String> {
    if s.starts_with('0')
        || !s.bytes().all(|c| c.is_ascii_digit())
        || s.parse::<u64>()
            .ok()
            .filter(|n| *n > 0 && *n <= 9007199254740991)
            .is_none()
    {
        return Err(fail("PR must be a positive integer"));
    }
    Ok(s.to_string())
}
pub(super) fn ledger(store: &Path) -> Res<Vec<serde_json::Value>> {
    let text = read_file(store, "ledger.tsv")?.replace('\r', "");
    let mut lines = text.split('\n');
    if lines.next() != Some(LEDGER_HEADER) {
        return Err(fail("ledger.tsv has an invalid header"));
    }
    lines.filter(|x| !x.is_empty()).map(|x| {
        let c: Vec<_> = x.split('\t').collect();
        if c.len()!=6 { return Err(fail("ledger.tsv has a malformed row")); }
        if !VERDICTS.contains(&c[2]) { return Err(fail(format!("ledger.tsv has invalid verdict {}",c[2]))); }
        Ok(serde_json::json!({"pr":c[0],"sha":c[1],"verdict":c[2],"evidence":c[3],"verifier":c[4],"ts":c[5]}))
    }).collect()
}
pub(super) fn cell(v: &serde_json::Value, k: &str) -> String {
    v[k].as_str().unwrap_or("").to_string()
}
pub(super) fn save_ledger(store: &Path, rows: &[serde_json::Value]) -> Res<()> {
    let mut out = format!("{LEDGER_HEADER}\n");
    for r in rows {
        out.push_str(
            &["pr", "sha", "verdict", "evidence", "verifier", "ts"]
                .iter()
                .map(|k| clean(&cell(r, k)))
                .collect::<Vec<_>>()
                .join("\t"),
        );
        out.push('\n');
    }
    write(store, "ledger.tsv", &out)
}
pub(super) fn counts(vals: impl Iterator<Item = String>) -> serde_json::Value {
    let mut m = std::collections::BTreeMap::<String, usize>::new();
    for x in vals {
        *m.entry(x).or_default() += 1;
    }
    serde_json::json!(m)
}
pub(super) fn count_line(v: &serde_json::Value) -> String {
    let xs: Vec<_> = v
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| format!("{k}={v}"))
        .collect();
    if xs.is_empty() {
        "none".into()
    } else {
        xs.join(", ")
    }
}
/// `None` when the pointer has gone. On Windows a file being deleted refuses readers for a moment.
pub(super) fn read_pointer(path: &Path) -> Res<Option<String>> {
    for _ in 0..40 {
        match std::fs::read_to_string(path) {
            Ok(text) => return Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(std::time::Duration::from_millis(5))
            }
            Err(e) => return Err(io(e)),
        }
    }
    std::fs::read_to_string(path).map(Some).map_err(io)
}
/// Another process may hold the pointer open for a moment, so a failed delete is retried.
pub(super) fn remove_pointer(path: &Path) -> Res<()> {
    for _ in 0..250 {
        match std::fs::remove_file(path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
        }
    }
    std::fs::remove_file(path).map_err(io)
}
pub(super) fn pointers(store: &Path) -> Res<Vec<serde_json::Value>> {
    Ok(pointer_files(store)?
        .into_iter()
        .map(|(_, row)| row)
        .collect())
}
pub(super) fn pointer_files(store: &Path) -> Res<Vec<(PathBuf, serde_json::Value)>> {
    let dir = store.join("inbox");
    let mut files = std::fs::read_dir(&dir)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                fail(format!(
                    "store is not initialized at {}; run orch init",
                    store.display()
                ))
            } else {
                io(e)
            }
        })?
        .collect::<Result<Vec<_>, _>>()
        .map_err(io)?;
    files.sort_by_key(|e| e.file_name());
    let mut rows = Vec::new();
    for f in files {
        if !f.file_type().map_err(io)?.is_file()
            || !f.file_name().to_string_lossy().ends_with(".tsv")
        {
            continue;
        }
        let Some(mut raw) = read_pointer(&f.path())? else {
            continue;
        };
        if raw.ends_with('\n') {
            raw.pop();
            if raw.ends_with('\r') {
                raw.pop();
            }
        }
        let c: Vec<_> = raw.split('\t').collect();
        if c.len() != 5 || raw.contains(['\r', '\n']) {
            return Err(fail(format!(
                "inbox pointer {} is malformed",
                f.file_name().to_string_lossy()
            )));
        }
        rows.push((
            f.path(),
            serde_json::json!({"ts":c[0],"agent":c[1],"unit":c[2],"status":c[3],"report":c[4]}),
        ));
    }
    Ok(rows)
}
pub(super) fn gates(store: &Path) -> Res<Vec<serde_json::Value>> {
    let raw = read_file(store, "gates.md")?.replace('\r', "");
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(vec![]);
    }
    let rest = raw
        .strip_prefix("# Gates\n\n## ")
        .ok_or_else(|| fail("gates.md has an invalid heading"))?;
    let mut rows = Vec::new();
    for block in rest.split("\n\n## ") {
        let mut lines = block.lines().filter(|x| !x.is_empty());
        let id = lines.next().unwrap_or("");
        let mut f = std::collections::HashMap::new();
        for l in lines {
            let (k, v) = l
                .strip_prefix("- ")
                .and_then(|x| x.split_once(": "))
                .ok_or_else(|| fail(format!("gates.md has a malformed gate {id}")))?;
            f.insert(k, v);
        }
        let (Some(q), Some(o), Some(d)) = (f.get("Question"), f.get("Options"), f.get("Default"))
        else {
            return Err(fail(format!("gates.md has a malformed gate {id}")));
        };
        if id.is_empty() {
            return Err(fail(format!("gates.md has a malformed gate {id}")));
        }
        let status = *f.get("Status").unwrap_or(&"");
        let mut row =
            serde_json::json!({"kind":status,"id":id,"question":q,"options":o,"defaultAnswer":d});
        if status == "resolved" && f.contains_key("Answer") {
            row["answer"] = serde_json::json!(f["Answer"])
        } else if status != "open" {
            return Err(fail(format!("gates.md has invalid status {status}")));
        }
        if rows.iter().any(|v| cell(v, "id") == id) {
            return Err(fail("gates.md has duplicate gate ids"));
        }
        rows.push(row);
    }
    Ok(rows)
}
pub(super) fn save_gates(store: &Path, rows: &[serde_json::Value]) -> Res<()> {
    if rows.is_empty() {
        return write(store, "gates.md", "");
    }
    let blocks: Vec<_> = rows
        .iter()
        .map(|g| {
            let mut x = format!(
                "## {}\n\n- Status: {}\n- Question: {}\n- Options: {}\n- Default: {}",
                cell(g, "id"),
                cell(g, "kind"),
                cell(g, "question"),
                cell(g, "options"),
                cell(g, "defaultAnswer")
            );
            if cell(g, "kind") == "resolved" {
                x.push_str(&format!("\n- Answer: {}", cell(g, "answer")))
            }
            x
        })
        .collect();
    write(
        store,
        "gates.md",
        &format!("# Gates\n\n{}\n", blocks.join("\n\n")),
    )
}
pub(super) fn standing(store: &Path) -> Res<Vec<serde_json::Value>> {
    let raw = read_file(store, "preferences.md")?.replace('\r', "");
    let mut rows = Vec::new();
    for l in raw.lines().filter(|x| !x.is_empty()) {
        let (n, v) = l
            .split_once(". ")
            .ok_or_else(|| fail("preferences.md has malformed numbering"))?;
        if n != format!("{}", rows.len() + 1) || v.is_empty() {
            return Err(fail("preferences.md has malformed numbering"));
        }
        rows.push(serde_json::json!({"number":rows.len()+1,"line":v}));
    }
    Ok(rows)
}
pub(super) fn frontier(store: &Path) -> Res<serde_json::Value> {
    let raw = read_file(store, "frontier.json")?;
    let v: serde_json::Value =
        serde_json::from_str(&raw).map_err(|_| fail("frontier.json is not valid JSON"))?;
    let obj = v
        .as_object()
        .ok_or_else(|| fail("frontier.json must contain an object"))?;
    if obj.is_empty() {
        return Ok(serde_json::json!({"generation":0,"prs":[],"lowestUnmerged":null}));
    }
    if v["generation"]
        .as_u64()
        .filter(|x| *x <= 9007199254740991)
        .is_none()
        || !v["prs"].is_array()
        || !(v["lowestUnmerged"].is_null() || v["lowestUnmerged"].as_i64().is_some())
    {
        return Err(fail("frontier.json has an invalid shape"));
    }
    for r in v["prs"].as_array().unwrap() {
        if r["pr"]
            .as_u64()
            .filter(|x| *x > 0 && *x <= 9007199254740991)
            .is_none()
            || r["branches"].as_str().is_none_or(|s| s.is_empty())
            || !r["sha"].is_string()
            || !["OPEN", "MERGED", "CLOSED"].contains(&r["state"].as_str().unwrap_or(""))
        {
            return Err(fail("frontier.json has an invalid PR row"));
        }
    }
    Ok(
        serde_json::json!({"generation":v["generation"],"prs":v["prs"].as_array().unwrap().iter().map(|r|serde_json::json!({"pr":r["pr"],"branches":r["branches"],"sha":r["sha"],"state":r["state"]})).collect::<Vec<_>>(),"lowestUnmerged":v["lowestUnmerged"]}),
    )
}
pub(super) fn rows_display(
    rows: &[serde_json::Value],
    f: impl Fn(&serde_json::Value) -> String,
    empty: &str,
    limit: Option<usize>,
) -> String {
    if rows.is_empty() {
        return empty.into();
    }
    let n = limit.unwrap_or(rows.len());
    let mut out: Vec<_> = rows.iter().take(n).map(f).collect();
    if rows.len() > n {
        out.push(format!("... {} more; use --json", rows.len() - n))
    }
    out.join("\n")
}

pub(super) fn table(headers: &[&str], rows: Vec<Vec<String>>) -> String {
    if rows.is_empty() {
        return "(none)".into();
    }
    let mut lines = vec![
        format!("| {} |", headers.join(" | ")),
        format!(
            "| {} |",
            headers
                .iter()
                .map(|_| "---")
                .collect::<Vec<_>>()
                .join(" | ")
        ),
    ];
    for r in rows {
        lines.push(format!(
            "| {} |",
            r.iter()
                .map(|s| s.replace('\\', "\\\\").replace('|', "\\|"))
                .collect::<Vec<_>>()
                .join(" | ")
        ))
    }
    lines.join("\n")
}
pub(super) fn status(store: &Path) -> Res<(serde_json::Value, String)> {
    let units = read_units(store)?;
    let ledger = ledger(store)?;
    let frontier = frontier(store)?;
    let gates = gates(store)?;
    let states = counts(units.iter().map(|r| r.state_name().to_string()));
    let verdicts = counts(ledger.iter().map(|r| cell(r, "verdict")));
    let mut ids: Vec<_> = gates
        .iter()
        .filter(|r| cell(r, "kind") == "open")
        .map(|r| cell(r, "id"))
        .collect();
    ids.sort();
    let summary = serde_json::json!({"unitStates":states,"ledgerVerdicts":verdicts,"frontierGeneration":frontier["generation"],"openGateIds":ids});
    let previous = std::fs::read_to_string(store.join("status.md"))
        .ok()
        .and_then(|x| {
            x.split("<!-- orch-summary ")
                .nth(1)
                .and_then(|x| x.split(" -->").next())
                .and_then(|x| serde_json::from_str::<serde_json::Value>(x).ok())
        })
        .filter(|v| {
            v["unitStates"]
                .as_object()
                .is_some_and(|m| m.values().all(|v| v.as_u64().is_some()))
                && v["ledgerVerdicts"]
                    .as_object()
                    .is_some_and(|m| m.values().all(|v| v.as_u64().is_some()))
                && v["frontierGeneration"].is_number()
                && v["openGateIds"]
                    .as_array()
                    .is_some_and(|a| a.iter().all(|v| v.is_string()))
        });
    let changed = if let Some(old) = previous {
        let mut changes = Vec::new();
        for (key, label) in [("unitStates", "units"), ("ledgerVerdicts", "ledger")] {
            let a = old[key].as_object().unwrap();
            let b = summary[key].as_object().unwrap();
            let names: std::collections::BTreeSet<_> = a.keys().chain(b.keys()).collect();
            for n in names {
                let x = a.get(n).and_then(|v| v.as_u64()).unwrap_or(0);
                let y = b.get(n).and_then(|v| v.as_u64()).unwrap_or(0);
                if x != y {
                    changes.push(format!("{label} {n} {x}->{y}"))
                }
            }
        }
        if old["frontierGeneration"] != summary["frontierGeneration"] {
            changes.push(format!(
                "frontier generation {}->{}",
                old["frontierGeneration"], summary["frontierGeneration"]
            ))
        }
        if old["openGateIds"] != summary["openGateIds"] {
            changes.push(format!(
                "open gates {}->{}",
                old["openGateIds"].as_array().unwrap().len(),
                ids.len()
            ))
        }
        if changes.is_empty() {
            "no derived changes".into()
        } else {
            changes.join("; ")
        }
    } else {
        "first render".into()
    };
    let unit_table = table(
        &["ID", "Track", "State", "Branch", "PR", "SHA", "Brief"],
        units
            .iter()
            .map(|u| {
                vec![
                    u.id.clone(),
                    u.track.clone(),
                    u.state.clone(),
                    u.branch.clone(),
                    u.pr.clone(),
                    u.sha.clone(),
                    u.brief.clone(),
                ]
            })
            .collect(),
    );
    let ledger_table = table(
        &["PR", "SHA", "Verdict", "Evidence", "Verifier", "Timestamp"],
        ledger
            .iter()
            .map(|r| {
                ["pr", "sha", "verdict", "evidence", "verifier", "ts"]
                    .iter()
                    .map(|k| cell(r, k))
                    .collect()
            })
            .collect(),
    );
    let frontier_table = table(
        &["Branch", "PR", "SHA", "State"],
        frontier["prs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                vec![
                    cell(r, "branches"),
                    r["pr"].to_string(),
                    cell(r, "sha"),
                    cell(r, "state"),
                ]
            })
            .collect(),
    );
    let gates_table = table(
        &["ID", "Status", "Question", "Options", "Default", "Answer"],
        gates
            .iter()
            .map(|r| {
                [
                    "id",
                    "kind",
                    "question",
                    "options",
                    "defaultAnswer",
                    "answer",
                ]
                .iter()
                .map(|k| cell(r, k))
                .collect()
            })
            .collect(),
    );
    let lowest = if frontier["lowestUnmerged"].is_null() {
        "none".into()
    } else {
        frontier["lowestUnmerged"].to_string()
    };
    let markdown=format!("# Orchestrate status\n\nGenerated: {}\n\n## Units\n\nStates: {}\n\n{}\n\n## Verification ledger\n\nVerdicts: {}\n\n{}\n\n## Frontier\n\nGeneration: {}\nLowest unmerged: {}\n\n{}\n\n## Gates\n\n{}\n\n<!-- orch-summary {} -->\n",base::now_iso(),count_line(&states),unit_table,count_line(&verdicts),ledger_table,frontier["generation"],lowest,frontier_table,gates_table,summary);
    write(store, "status.md", &markdown)?;
    let suffix = if ids.is_empty() {
        String::new()
    } else {
        format!(
            "; ids={}{}",
            ids.iter().take(4).cloned().collect::<Vec<_>>().join(","),
            if ids.len() > 4 {
                format!(",+{} more", ids.len() - 4)
            } else {
                String::new()
            }
        )
    };
    let compact = format!(
        "counts: units={}; states={}; ledger={}\nchanged: {}\ngates open: {}{}",
        units.len(),
        count_line(&states),
        count_line(&verdicts),
        changed,
        ids.len(),
        suffix
    );
    Ok((
        serde_json::json!({"units":units,"ledger":ledger,"frontier":frontier,"gates":gates,"summary":summary,"changed":changed}),
        compact,
    ))
}
