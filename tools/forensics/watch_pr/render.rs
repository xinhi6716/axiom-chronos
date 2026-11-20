use serde_json::Value;

pub fn render_json(verdict: &Value) -> String {
    format!("{}\n", serde_json::to_string(verdict).unwrap_or_default())
}
pub fn render_pretty(v: &Value) -> String {
    match v["kind"].as_str() {
        Some("STATUS") => {
            let mut lines = vec![
                "| PR | CI | Review | Merge |".into(),
                "| --- | --- | --- | --- |".into(),
            ];
            for row in v["rows"].as_array().into_iter().flatten() {
                let (o, r, n) = (
                    row["context"]["owner"].as_str().unwrap_or(""),
                    row["context"]["repo"].as_str().unwrap_or(""),
                    row["context"]["number"].as_u64().unwrap_or(0),
                );
                let (ci, rev, mrg): (String, String, String) = if row["kind"] == "merged" {
                    (
                        "\u{2014}".into(),
                        "\u{2014}".into(),
                        "\u{2705} merged".into(),
                    )
                } else if row["kind"] == "closed" {
                    (
                        "\u{2014}".into(),
                        "\u{2014}".into(),
                        "\u{274c} closed".into(),
                    )
                } else {
                    let was = if row["ci"]["hadPreviousPassingCi"] == true {
                        ", was \u{2705}"
                    } else {
                        ""
                    };
                    let ci = match row["ci"]["kind"].as_str() {
                        Some("ci-clean") => "\u{2705}".into(),
                        Some("ci-pending") => format!(
                            "\u{23f3} {} pending{was}",
                            row["ci"]["pending"].as_array().map_or(0, Vec::len)
                        ),
                        Some("ci-failing") => format!(
                            "\u{274c} {} failed{was}",
                            row["ci"]["failed"].as_array().map_or(0, Vec::len)
                        ),
                        _ => format!("\u{274c} GitHub reports failing checks{was}"),
                    };
                    let open = row["threads"].as_array().map_or(0, Vec::len);
                    let rev = if row["reviewAutomationRunning"] == true {
                        if open > 0 {
                            format!("\u{1f916} running, {open} open")
                        } else {
                            "\u{1f916} running".into()
                        }
                    } else if open > 0 {
                        format!("\u{1f4dd} {open} open")
                    } else {
                        "\u{2705}".into()
                    };
                    let mrg = if row["facts"]["isDraft"] == true {
                        "\u{23f8} draft"
                    } else if row["facts"]["reviewDecision"] == "CHANGES_REQUESTED" {
                        "\u{26a0}\u{fe0f} changes requested"
                    } else if row["facts"]["mergeable"] == "CONFLICTING"
                        || matches!(
                            row["facts"]["mergeStateStatus"].as_str(),
                            Some("DIRTY" | "CONFLICTING")
                        )
                    {
                        "\u{26a0}\u{fe0f} conflict"
                    } else {
                        "\u{2705}"
                    };
                    (ci, rev, mrg.into())
                };
                lines.push(format!(
                    "| [#{n}](https://github.com/{o}/{r}/pull/{n}) | {ci} | {rev} | {mrg} |"
                ));
            }
            format!("{}\n", lines.join("\n"))
        }
        _ => progress_text(v),
    }
}

fn count(v: &Value) -> usize {
    v.as_array().map_or(0, Vec::len)
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn field(v: &Value) -> &str {
    v.as_str().unwrap_or("None")
}

fn blocker_text(b: &Value) -> String {
    let pr = &b["pr"]["number"];
    let kind = field(&b["kind"]);
    match kind {
        "merge-conflicts" => format!("BLOCKER: {kind}\npr={pr}\nmergeable={}\nmergeStateStatus={}\naction=resolve merge conflicts before waiting for CI\n",field(&b["facts"]["mergeable"]),field(&b["facts"]["mergeStateStatus"])),
        "review-threads" => {
            let mut lines = vec![format!("BLOCKER: {kind}\npr={pr}\nunresolved={}", count(&b["threads"]))];
            for t in b["threads"].as_array().into_iter().flatten() {
                let c = &t["firstComment"];
                let line = c["line"].as_i64().map(|n| n.to_string()).unwrap_or_else(|| "None".into());
                let excerpt: String = c["body"].as_str().unwrap_or("").lines().next().unwrap_or("").chars().take(180).collect();
                lines.push(format!("{} {} {line} {} isBugBot={} bugbotReviewPasses={} {excerpt}",field(&t["id"]),field(&c["path"]),field(&c["authorLogin"]),t["isBugbot"],t["bugbotReviewPasses"]));
            }
            format!("{}\n",lines.join("\n"))
        }
        "failing-checks" => {
            let ci = &b["ci"];
            let mut lines = vec![format!("BLOCKER: {kind}\npr={pr}\nfailed={}",count(&ci["failed"]))];
            for c in ci["failed"].as_array().into_iter().flatten() {
                lines.push(format!("{} {} {} {}",field(&c["name"]),field(&c["reportedState"]),field(&c["description"]),field(&c["link"])));
            }
            if ci["kind"] == "ci-github-rejected" {
                lines.push(format!("mergeStateStatus={}\nheadRollupState={}",field(&ci["github"]["mergeStateStatus"]),field(&ci["github"]["headRollupState"])));
            }
            format!("{}\n",lines.join("\n"))
        }
        "merge-gate" => {
            let reason = field(&b["reason"]);
            let action = match reason {
                "closed-without-merge" => "restore or remove the closed PR from the queued stack",
                "draft-pr" => "mark the PR ready for review before waiting for the merge queue",
                _ => "resolve the changes-requested review before waiting for the merge queue",
            };
            format!("BLOCKER: {reason}\npr={pr}\naction={action}\n")
        }
        "status-query" => format!("BLOCKER: {kind}\nfailures={}\ndetail={}\naction=verify current PR context, GitHub authentication, and API availability, then rearm\n",b["failures"],field(&b["failure"]["detail"])),
        _ => format!("BLOCKER: {kind}\n"),
    }
}

fn progress_text(v: &Value) -> String {
    let n = count(&v["queue"]);
    let frontier = &v["frontier"]["number"];
    let reason = &v["reason"];
    match field(&v["kind"]) {
        "QUEUE" => {
            let prs: Vec<_> = v["queue"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| format!("#{}", c["number"]))
                .collect();
            format!(
                "QUEUE: captured {n} PR{} bottom-to-top: {}\n",
                plural(n),
                prs.join(",")
            )
        }
        "WAITING" if reason["kind"] == "pending-checks" => {
            let checks = count(&reason["pending"]);
            format!(
                "WAITING: frontier=#{frontier}; {checks} check{} pending\n",
                plural(checks)
            )
        }
        "WAITING" => {
            let left = reason["unmergedCount"].as_u64().unwrap_or_default() as usize;
            format!("WAITING: frontier=#{frontier} is blocker-free; waiting for merge queue ({left} PR{} unmerged)\n",plural(left))
        }
        "ADVANCE" => format!(
            "ADVANCE: merged #{}; next=#{frontier}; remaining={}\n",
            v["merged"]["number"], v["remaining"]
        ),
        "RETRY" => format!(
            "RETRY: GitHub status query failed; retrying in {}s\ndetail={}\n",
            v["retryInSeconds"].as_f64().unwrap_or_default(),
            field(&v["failure"]["detail"])
        ),
        "BLOCKER" => blocker_text(&v["blocker"]),
        "READY" => {
            let mut text = String::from("READY: no merge conflicts, no unresolved review threads, no failing or pending checks\n");
            if v["scope"]["kind"] == "single" && v["scope"]["pr"]["kind"] == "ready-pr" {
                let proof = &v["scope"]["pr"]["proof"];
                let draft = proof["gate"]["draft"] == "draft-allowed";
                text.push_str(&format!(
                    "mergeStateStatus={}\nreviewDecision={}\nisDraft={draft}\n",
                    field(&proof["ci"]["github"]["mergeStateStatus"]),
                    proof["gate"]["reviewDecision"].as_str().unwrap_or("null")
                ));
                if draft {
                    text.push_str(
                        "note=draft allowed (--allow-draft); leave draft — do not mark ready\n",
                    );
                }
            }
            text
        }
        "COMPLETE" => format!("COMPLETE: queued stack merged ({n} PR{})\n", plural(n)),
        "TIMEOUT" if reason["kind"] == "pending-checks" => "TIMEOUT: checks still pending\n".into(),
        "TIMEOUT" if reason["kind"] == "status-unavailable" => {
            "TIMEOUT: GitHub status remained unavailable\n".into()
        }
        "TIMEOUT" => {
            let left = reason["unmergedCount"].as_u64().unwrap_or_default() as usize;
            format!(
                "TIMEOUT: queued stack still has {left} PR{} unmerged; frontier=#{}\n",
                plural(left),
                reason["frontier"]["number"]
            )
        }
        _ => render_json(v),
    }
}
