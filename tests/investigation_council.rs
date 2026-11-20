mod common;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

const RECORD: &str = "docs/investigation/council/record.json";
const REPORT: &str = "docs/investigation/3.0.0.md";
const A20: &str = "docs/architecture/a20-evidence.md";
const REVIEW: &str = "docs/investigation/council-review.md";
const MAP: &str = "engine/pstack-map/council-gate.toml";
const RULES: &str = "tools/arch/ruled_r2.json";
const METRICS: &str = "docs/architecture/data/metrics-r2-deddcbde.json";
const PROPOSAL: &str = "docs/architecture/data/layer-proposal-r2.json";

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn read(root: &Path, path: &str) -> Result<String, String> {
    fs::read_to_string(root.join(path)).map_err(|err| format!("{path}: {err}"))
}

fn load(root: &Path, path: &str) -> Result<Value, String> {
    serde_json::from_str(&read(root, path)?).map_err(|err| format!("{path}: {err}"))
}

fn data(path: &str) -> Value {
    load(&repo(), path).unwrap_or_else(|err| panic!("read checked evidence: {err}"))
}

fn digest(root: &Path, path: &str) -> Result<String, String> {
    let text = read(root, path)?.replace("\r\n", "\n");
    Ok(format!("{:x}", Sha256::digest(text)))
}

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn names(value: &Value) -> BTreeSet<&str> {
    list(value).iter().filter_map(Value::as_str).collect()
}

fn evidence_matches(root: &Path, record: &Value) -> Result<(), String> {
    for (path, field) in [(REPORT, "report_sha256"), (A20, "a20_evidence_sha256")] {
        if record[field] != digest(root, path)? {
            return Err(format!("{field} must match {path}"));
        }
    }
    Ok(())
}

#[test]
fn approved_evidence_matches_the_checked_in_documents() {
    let record = data(RECORD);
    assert_eq!(record["version"], 1, "publish council record v1");
    assert_eq!(evidence_matches(&repo(), &record), Ok(()));

    let temp = tempfile::tempdir().unwrap();
    for path in [REPORT, A20] {
        let file = temp.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, read(&repo(), path).unwrap().replace("\r\n", "\n")).unwrap();
    }
    assert_eq!(evidence_matches(temp.path(), &record), Ok(()));
    fs::write(temp.path().join(REPORT), "stale report\n").unwrap();
    assert_eq!(
        evidence_matches(temp.path(), &record).unwrap_err(),
        format!("report_sha256 must match {REPORT}")
    );
    fs::remove_file(temp.path().join(REPORT)).unwrap();
    assert!(evidence_matches(temp.path(), &record)
        .unwrap_err()
        .starts_with(REPORT));
    let bad = temp.path().join("record.json");
    fs::write(bad, "{broken").unwrap();
    assert!(load(temp.path(), "record.json")
        .unwrap_err()
        .starts_with("record.json"));
}

const INPUTS: [&str; 4] = [
    "2704d811a60f7f9e5b4ed2cb9aa6f8b7c217471c304e8a3bdf1dddc394b8c170",
    "d0410024272256969c4a0c84c6dbeaf347876eb7e710896cd0311b87cb269f62",
    "e57f5b228b70ab5fb5570ff586744f14f9a10c5af6c55768953814481d1fa935",
    "2233393c9c71d9b33524a04c116caa2be82fd42dee8f35652051295e534185fe",
];

const CONFIGURED_MODEL: &str = "Configured Plan B seat; archived answer has no model receipt";
const FABLE_MODEL_RECEIPT: &str = "Claude JSON modelUsage";
const ANSWER_DIGESTS: [[&str; 3]; 4] = [
    [
        "ed2b218cd69c1c70784b0e46d0fdd652e00c8415b1c84a29c7fecd163968a1b0",
        "44c5cff26a0a542a9e984325b09cfabefafab61bd7faf70dc35d9201c3168d1a",
        "7028a868a103c0ba2ce5c3c4f3e07ffb0509b2e6afeb19db57306369e5594d7a",
    ],
    [
        "ecde4cbc1ff7bb21717b4bec796f74cc87a26d50ba099795fa0c91ad1a5b1987",
        "4dc8304dc3c292a650cbdac1b26cab2afba17e5675dfe7679716438fd2fced53",
        "b95f91f10349342653a03f8e35c8c50aae0a5e7928b4376b831cc066c2411a2d",
    ],
    [
        "d03a936d8cd3813474fab86dda96aa7d271673fb42d6b8fdc07e815638226b4d",
        "965f4aeee341802a301378ec49b65a6e1e55fd38a770e65eae7dcabf43e6f3e0",
        "f506f709d5fd157514c809f216386e413d4327ac4f196fb96e309240db9961f8",
    ],
    [
        "76eb9f6691a92dd66103a94c8c6704bec21bfeabe3565200ba9dc305f840e69a",
        "00007128fd5c71d100fcbc609e4f8ada3fa7f03d43395899b7350137e9a99e36",
        "a180ac681101b777d13f90359acde6a2767f69d40c377a9a506ddf42250e26f0",
    ],
];
const FOLLOWUP_INPUT: &str = "9898ca4c7d6e9f6a60032e48e03504f8b756f2e0786db125c45667ff6ef80d26";
const FOLLOWUP_ANSWER: &str = "3a77013fe4636d1b96d3e9bee4b976761ddd677183ff51f001c6b5beaec70f84";
const OPUS_REVIEW: &str = "d68d630b592def5d35c60c25e7b80cacfc58284509380dba681c846e9d4a7611";
const WINDOWS_VALIDATOR: &str = "33307c37d671f9b4b8ffe6ae19a78ed9a70209a6d9a3138b334ffac1a0205ac3";
const WSL_VALIDATOR: &str = "e8eb23c306cd101eb4c7869c8149101c46a3d8200cd6000ed45ff7132f62860a";

#[test]
fn round_three_retains_astras_followup_and_metering() {
    let record = data(RECORD);
    let attempts = list(&record["rounds"][2]["follow_up_attempts"]);
    assert_eq!(attempts.len(), 1, "record Astra's round 3 follow-up");
    let mut bad = record.clone();
    bad["rounds"][2]["follow_up_attempts"] = json!([]);
    assert_eq!(
        validate_rounds(&bad),
        Err("round 3 must keep Astra's follow-up attempt")
    );
    for (field, wrong) in [
        ("input_sha256", json!(INPUTS[2])),
        ("answer_sha256", json!(ANSWER_DIGESTS[2][0])),
        ("status", json!("empty")),
        ("usd", json!(3.9106988)),
        ("model_source", json!(FABLE_MODEL_RECEIPT)),
        ("d1_requirements", json!([])),
    ] {
        let mut bad = record.clone();
        bad["rounds"][2]["follow_up_attempts"][0][field] = wrong;
        assert_eq!(
            validate_rounds(&bad),
            Err("Astra's follow-up must match its archived evidence and D1 ruling"),
            "reject a changed follow-up field {field}"
        );
    }
    let mut bad = record.clone();
    bad["rounds"][2]["follow_up_attempts"][0]["tokens"]["output_tokens"] = json!(1);
    assert_eq!(
        validate_rounds(&bad),
        Err("Astra's follow-up must match its archived evidence and D1 ruling")
    );
}

#[test]
fn council_model_labels_distinguish_configuration_from_receipts() {
    let record = data(RECORD);
    for round in list(&record["rounds"]) {
        for member in list(&round["members"]) {
            let source = if member["name"] == "fable" {
                FABLE_MODEL_RECEIPT
            } else {
                CONFIGURED_MODEL
            };
            assert_eq!(
                member["model_source"], source,
                "identify the archived model source for round {} seat {}",
                round["round"], member["name"]
            );
        }
    }
    for (seat, source) in [(0, FABLE_MODEL_RECEIPT), (1, CONFIGURED_MODEL), (2, "")] {
        let mut bad = record.clone();
        bad["rounds"][3]["members"][seat]["model_source"] = json!(source);
        assert_eq!(
            validate_rounds(&bad),
            Err("each seat must identify its archived model source")
        );
    }
    let mut bad = record.clone();
    bad["rounds"][3]["failed_attempts"][0]["model_source"] = json!(FABLE_MODEL_RECEIPT);
    assert_eq!(
        validate_rounds(&bad),
        Err("round 4 must keep Neon's first empty attempt")
    );
}

#[test]
fn council_answer_digest_must_match_the_archived_answer() {
    let mut record = data(RECORD);
    record["rounds"][0]["members"][0]["answer_sha256"] = json!(INPUTS[0]);
    assert_eq!(
        validate_rounds(&record),
        Err("each successful seat must match its archived answer digest"),
        "reject a well-formed but wrong answer digest"
    );
}

#[test]
fn approval_digests_must_match_the_archived_review_and_validators() {
    let record = data(RECORD);
    for (section, field) in [
        ("reviewer", "review_sha256"),
        ("validator", "windows_sha256"),
        ("validator", "wsl_sha256"),
    ] {
        let mut bad = record.clone();
        bad["approval"][section][field] = json!(INPUTS[0]);
        assert_eq!(
            validate_approval(&bad),
            Err("round 4 approval requires core, cross-family and two-platform confirmation of R1–R9"),
            "reject a well-formed but wrong approval digest in {section}.{field}"
        );
    }
}

fn validate_usage(member: &Value) -> Result<(), &'static str> {
    let tokens = &member["tokens"];
    if !(tokens.is_object() || tokens.is_null()) || member.get("tokens").is_none() {
        return Err("token usage must be measured or explicitly null");
    }
    if let Some(counters) = tokens.as_object() {
        if counters.is_empty() || counters.values().any(|counter| counter.as_u64().is_none()) {
            return Err("token counters must be unsigned integers");
        }
    }
    let usd = &member["usd"];
    if member.get("usd").is_none()
        || (!usd.is_null() && !usd.as_f64().is_some_and(|value| value > 0.0))
        || member["unknown_usage"] != (tokens.is_null() || usd.is_null())
    {
        return Err("unavailable usage must be recorded as unknown");
    }
    Ok(())
}

fn validate_astra_followup(attempt: &Value) -> Result<(), &'static str> {
    let requirements = list(&attempt["d1_requirements"]);
    if attempt["name"] != "astra"
        || attempt["cli"] != "opencode"
        || attempt["model"] != "gpt-6.2-astra"
        || attempt["model_source"] != CONFIGURED_MODEL
        || attempt["status"] != "ok"
        || attempt["nonempty_answer"] != true
        || attempt["input_sha256"] != FOLLOWUP_INPUT
        || attempt["answer_sha256"] != FOLLOWUP_ANSWER
        || attempt["tokens"]
            != json!({
                "input_tokens": 38_070,
                "output_tokens": 1_424,
                "reasoning_tokens": 90,
                "cache_read_input_tokens": 91_064,
                "cache_write_input_tokens": 46_626
            })
        || attempt["usd"] != 0.8678056
        || requirements.len() != 3
        || !requirements.iter().all(nonempty)
    {
        return Err("Astra's follow-up must match its archived evidence and D1 ruling");
    }
    validate_usage(attempt)
}

fn validate_rounds(record: &Value) -> Result<(), &'static str> {
    let rounds = list(&record["rounds"]);
    if record["runner"] != "Plan B council runner" || rounds.len() != INPUTS.len() {
        return Err("Plan B runner must record rounds 1–4");
    }
    for (index, (round, input)) in rounds.iter().zip(INPUTS).enumerate() {
        if round["round"] != index + 1 || round["input_sha256"] != input {
            return Err("each round must match its archived input digest");
        }
        let gemini = if index == 3 { "neon" } else { "argon" };
        let (astra_cli, astra_model) = match index {
            0 | 1 => ("codex exec", "gpt-6-astra"),
            2 => ("opencode", "gpt-6.2-astra"),
            _ => ("codex exec", "gpt-6.2-astra"),
        };
        let gemini_model = if index == 3 {
            "gemini-4-neon-xhigh"
        } else {
            "gemini-4-argon-high"
        };
        let [astra_answer, fable_answer, gemini_answer] = ANSWER_DIGESTS[index];
        let expected = BTreeMap::from([
            (
                "astra",
                (astra_cli, astra_model, CONFIGURED_MODEL, astra_answer),
            ),
            (
                "fable",
                (
                    "claude",
                    "claude-fable-5-2",
                    FABLE_MODEL_RECEIPT,
                    fable_answer,
                ),
            ),
            (
                gemini,
                ("agy", gemini_model, CONFIGURED_MODEL, gemini_answer),
            ),
        ]);
        let members = list(&round["members"]);
        if members.len() != expected.len() {
            return Err("each round must include the three distinct seats");
        }
        let mut seen = BTreeSet::new();
        for member in members {
            let name = member["name"].as_str().unwrap_or_default();
            let Some(&(cli, model, source, answer)) = expected.get(name) else {
                return Err("each round must include the three distinct seats");
            };
            if !seen.insert(name) || member["cli"] != cli {
                return Err("each round must include the three distinct seats");
            }
            if member["status"] != "ok" || member["nonempty_answer"] != true {
                return Err("a degraded round cannot pass");
            }
            if member["answer_sha256"] != answer {
                return Err("each successful seat must match its archived answer digest");
            }
            if member["model"] != model || member["model_source"] != source {
                return Err("each seat must identify its archived model source");
            }
            validate_usage(member)?;
        }
        if index == 2 {
            let [astra] = list(&round["follow_up_attempts"]) else {
                return Err("round 3 must keep Astra's follow-up attempt");
            };
            validate_astra_followup(astra)?;
        } else if round.get("follow_up_attempts").is_some() {
            return Err("unexpected follow-up attempts outside round 3");
        }
        let attempts = list(&round["failed_attempts"]);
        if index == 3 {
            if attempts.len() != 1
                || attempts[0]["name"] != "neon"
                || attempts[0]["status"] != "empty"
                || attempts[0]["nonempty_answer"] != false
                || attempts[0]["attempt"] != 1
                || attempts[0]["cli"] != "agy"
                || attempts[0]["model"] != "gemini-4-neon-xhigh"
                || attempts[0]["model_source"] != CONFIGURED_MODEL
                || attempts[0]["answer_sha256"] != format!("{:x}", Sha256::digest(b""))
            {
                return Err("round 4 must keep Neon's first empty attempt");
            }
            validate_usage(&attempts[0])?;
        } else if !attempts.is_empty() {
            return Err("unexpected failed attempts in rounds 1–3");
        }
    }
    Ok(())
}

#[test]
fn four_rounds_require_three_non_degraded_seats_and_explicit_usage() {
    let record = data(RECORD);
    assert_eq!(validate_rounds(&record), Ok(()));
    for status in ["empty", "budget_cut", "refused", "timeout", "missing"] {
        let mut bad = record.clone();
        bad["rounds"][3]["members"][2]["status"] = json!(status);
        assert_eq!(validate_rounds(&bad), Err("a degraded round cannot pass"));
    }
    let mut bad = record.clone();
    bad["rounds"][3]["members"][2]["nonempty_answer"] = json!(false);
    assert_eq!(validate_rounds(&bad), Err("a degraded round cannot pass"));
    let mut bad = record.clone();
    bad["rounds"][3]["members"][2] = bad["rounds"][3]["members"][1].clone();
    assert_eq!(
        validate_rounds(&bad),
        Err("each round must include the three distinct seats")
    );
    let mut bad = record.clone();
    bad["rounds"][3]["failed_attempts"] = json!([]);
    assert_eq!(
        validate_rounds(&bad),
        Err("round 4 must keep Neon's first empty attempt")
    );
    let mut bad = record.clone();
    bad["rounds"][3]["members"][2]["usd"] = json!(0);
    assert_eq!(
        validate_rounds(&bad),
        Err("unavailable usage must be recorded as unknown")
    );
    let mut bad = record.clone();
    bad["rounds"][3]["members"][0]["tokens"]["input_tokens"] = json!(-1);
    assert_eq!(
        validate_rounds(&bad),
        Err("token counters must be unsigned integers")
    );

    let members = list(&record["rounds"][3]["members"]);
    assert_eq!(members[0]["tokens"]["input_tokens"], 2_949_738);
    assert_eq!(members[0]["tokens"]["cached_input_tokens"], 2_774_656);
    assert_eq!(members[0]["tokens"]["output_tokens"], 40_675);
    assert_eq!(members[1]["usd"], 5.231823);
    assert_eq!(members[2]["tokens"]["input_tokens"], 1_123_256);
    assert_eq!(members[2]["tokens"]["output_tokens"], 80_891);
}

fn validate_approval(record: &Value) -> Result<(), &'static str> {
    if record["verdict"] != "approve" || record["approval"]["round"] != 4 {
        return Err("approval must come from the round 4 adjudication");
    }
    let approval = &record["approval"];
    if approval["report_commit"] != "cadced0cc237a7e330bf473d93ed13ead66be269"
        || approval["decision"] != "AM-2026-11-21-53"
        || approval["core_verified"] != true
        || approval["reviewer"]["family"] != "Claude"
        || approval["reviewer"]["verdict"] != "pass"
        || approval["reviewer"]["review_sha256"] != OPUS_REVIEW
        || approval["validator"]["windows"] != "pass"
        || approval["validator"]["wsl"] != "pass"
        || approval["validator"]["windows_sha256"] != WINDOWS_VALIDATOR
        || approval["validator"]["wsl_sha256"] != WSL_VALIDATOR
        || approval["confirmed"]
            != json!((1..=9)
                .map(|number| format!("R{number}"))
                .collect::<Vec<_>>())
    {
        return Err(
            "round 4 approval requires core, cross-family and two-platform confirmation of R1–R9",
        );
    }
    let decisions = list(&record["decisions"]);
    if decisions.len() != 16
        || decisions.iter().enumerate().any(|(index, row)| {
            row["id"] != format!("D{}", index + 1) || !nonempty(&row["resolution"])
        })
    {
        return Err("D1–D16 must each have a recorded resolution");
    }
    let mut ids = BTreeSet::new();
    let mut findings_by_round = BTreeMap::<_, BTreeSet<_>>::new();
    for finding in list(&record["findings"]) {
        let id = finding["id"].as_str().unwrap_or_default();
        if id.is_empty()
            || !ids.insert(id)
            || !nonempty(&finding["member"])
            || !nonempty(&finding["text"])
            || !nonempty(&finding["resolution"])
            || finding["severity"] != "blocking"
        {
            return Err("every finding must have a unique ID and a resolution");
        }
        findings_by_round
            .entry(finding["round"].as_u64())
            .or_default()
            .insert(id);
    }
    let counts: BTreeMap<_, _> = findings_by_round
        .iter()
        .map(|(round, ids)| (*round, ids.len()))
        .collect();
    if counts != BTreeMap::from([(Some(1), 11), (Some(2), 16), (Some(3), 10), (Some(4), 10)]) {
        return Err("every blocking finding from all four rounds must be recorded");
    }
    Ok(())
}

#[test]
fn approval_requires_all_confirmations_and_decisions() {
    let record = data(RECORD);
    assert_eq!(validate_approval(&record), Ok(()));
    for (path, value) in [
        ("/approval/validator/wsl", json!("fail")),
        ("/approval/reviewer/family", json!("Codex")),
        ("/approval/confirmed", json!(["R1", "R2"])),
        ("/approval/core_verified", json!(false)),
    ] {
        let mut bad = record.clone();
        *bad.pointer_mut(path).unwrap() = value;
        assert!(
            validate_approval(&bad).is_err(),
            "refuse missing confirmation: {path}"
        );
    }
    let mut bad = record.clone();
    bad["findings"][0]["resolution"] = json!("");
    assert_eq!(
        validate_approval(&bad),
        Err("every finding must have a unique ID and a resolution")
    );
    let mut bad = record;
    bad["decisions"][0]["id"] = json!("D2");
    assert_eq!(
        validate_approval(&bad),
        Err("D1–D16 must each have a recorded resolution")
    );
}

type Edge<'a> = (&'a str, &'a str);

fn components<'a>(
    modules: &BTreeSet<&'a str>,
    edges: &BTreeSet<Edge<'a>>,
) -> BTreeSet<BTreeSet<&'a str>> {
    fn reachable<'a>(start: &'a str, edges: &BTreeSet<Edge<'a>>) -> BTreeSet<&'a str> {
        let mut seen = BTreeSet::new();
        let mut pending = vec![start];
        while let Some(node) = pending.pop() {
            if seen.insert(node) {
                pending.extend(
                    edges
                        .iter()
                        .filter_map(|(from, to)| (*from == node).then_some(*to)),
                );
            }
        }
        seen
    }

    let mut remaining = modules.clone();
    let mut groups = BTreeSet::new();
    while let Some(node) = remaining.pop_first() {
        let group: BTreeSet<_> = reachable(node, edges)
            .into_iter()
            .filter(|candidate| reachable(candidate, edges).contains(node))
            .collect();
        remaining = remaining.difference(&group).copied().collect();
        if group.len() > 1 {
            groups.insert(group);
        }
    }
    groups
}

fn edge(row: &Value) -> Edge<'_> {
    (
        row["from"].as_str().unwrap_or_default(),
        row["to"].as_str().unwrap_or_default(),
    )
}

fn validate_graph(
    structure: &Value,
    rules: &Value,
    metrics: &Value,
    proposal: &Value,
) -> Result<(), &'static str> {
    if structure["layers"] != rules["layers"] || list(&structure["layers"]).is_empty() {
        return Err("layers must preserve the round 2 ruling and registered additions");
    }
    let mut layers = BTreeMap::new();
    for (index, layer) in list(&structure["layers"]).iter().enumerate() {
        for module in names(&layer["modules"]) {
            if layers.insert(module, index).is_some() {
                return Err("each measured module must have exactly one layer");
            }
        }
    }
    let top = names(&metrics["top_modules"]);
    if top.is_empty() || !top.iter().all(|module| layers.contains_key(module)) {
        return Err("layers must cover all measured top-level modules");
    }

    let edges: BTreeSet<_> = list(&metrics["edges"]).iter().map(edge).collect();
    if edges
        .iter()
        .any(|(from, to)| !top.contains(from) || !top.contains(to))
    {
        return Err("a measured edge has an undeclared endpoint");
    }
    let upward: BTreeMap<_, _> = list(&structure["upward"])
        .iter()
        .map(|row| (edge(row), row))
        .collect();
    if structure["upward"] != rules["upward"]
        || upward.keys().copied().collect::<BTreeSet<_>>()
            != edges
                .iter()
                .copied()
                .filter(|(from, to)| layers[from] < layers[to])
                .collect()
    {
        return Err("all measured upward edges need the recorded round 2 breaks");
    }
    let measured_pairs: BTreeSet<_> = edges
        .iter()
        .copied()
        .filter(|(a, b)| a < b && edges.contains(&(*b, *a)))
        .collect();
    let pairs = list(&structure["cycles"]);
    let mut ruled_pairs = BTreeSet::new();
    for pair in pairs {
        let a = pair["a"].as_str().unwrap_or_default();
        let b = pair["b"].as_str().unwrap_or_default();
        let direction = edge(pair);
        if !((direction == (a, b)) || (direction == (b, a))) || !ruled_pairs.insert((a, b)) {
            return Err("a pair break must name one of its two directions");
        }
        let Some(ruled) = upward.get(&direction) else {
            return Err("each pair break must use its ruled upward direction");
        };
        if !list(&ruled["owners"]).contains(&pair["module"])
            || !nonempty(&pair["module"])
            || pair["break_side"] != ruled["break_side"]
            || pair["method"] != ruled["method"]
        {
            return Err("each pair break must name its ruling and owner");
        }
    }
    if ruled_pairs != measured_pairs || ruled_pairs.len() != 21 {
        return Err("all 21 measured bidirectional pairs must be covered");
    }

    let measured_scc = components(&top, &edges);
    let declared_scc = list(&structure["sccs"]);
    if structure["sccs"] != metrics["sccs"]
        || measured_scc != declared_scc.iter().map(names).collect()
    {
        return Err("record both measured SCCs, including the 20-module SCC");
    }
    let remaining: BTreeSet<_> = edges
        .into_iter()
        .filter(|edge| !upward.contains_key(edge))
        .collect();
    if !components(&top, &remaining).is_empty()
        || structure["same_layer_cycles_forbidden"] != true
        || !list(&proposal["same_layer_sccs"]).is_empty()
    {
        return Err("projection after the ruled breaks must be acyclic");
    }
    Ok(())
}

#[test]
fn round_two_structure_covers_all_pairs_and_sccs() {
    let record = data(RECORD);
    let rules = data(RULES);
    let metrics = data(METRICS);
    let proposal = data(PROPOSAL);
    let structure = &record["structure"];
    assert_eq!(
        validate_graph(structure, &rules, &metrics, &proposal),
        Ok(())
    );

    let mut missing_pair = structure.clone();
    missing_pair["cycles"].as_array_mut().unwrap().pop();
    assert_eq!(
        validate_graph(&missing_pair, &rules, &metrics, &proposal),
        Err("all 21 measured bidirectional pairs must be covered")
    );
    let mut wrong_owner = structure.clone();
    wrong_owner["cycles"][0]["module"] = json!("unowned");
    assert_eq!(
        validate_graph(&wrong_owner, &rules, &metrics, &proposal),
        Err("each pair break must name its ruling and owner")
    );
    let mut missing_scc = structure.clone();
    missing_scc["sccs"].as_array_mut().unwrap().pop();
    assert_eq!(
        validate_graph(&missing_scc, &rules, &metrics, &proposal),
        Err("record both measured SCCs, including the 20-module SCC")
    );

    let nodes = BTreeSet::from(["a", "b", "c"]);
    let loop_edges = BTreeSet::from([("a", "b"), ("b", "c"), ("c", "a")]);
    assert_eq!(
        components(&nodes, &loop_edges),
        BTreeSet::from([nodes.clone()])
    );
    assert!(components(&nodes, &BTreeSet::from([("a", "b"), ("b", "c")])).is_empty());

    let measured = axiom::base::proc::cmd(common::python())
        .args(["-B", "tools/arch/measure.py", "--repo", ".", "--json"])
        .current_dir(repo())
        .output()
        .expect("launch the existing arch-metrics measurement");
    assert!(
        measured.status.success(),
        "arch-metrics failed: {}",
        String::from_utf8_lossy(&measured.stderr)
    );
    let current: Value = serde_json::from_slice(&measured.stdout).expect("read arch-metrics JSON");
    let covered: BTreeSet<_> = list(&structure["layers"])
        .iter()
        .flat_map(|layer| names(&layer["modules"]))
        .collect();
    let live_modules = names(&current["top_modules"]);
    assert!(
        !live_modules.is_empty() && live_modules.is_subset(&covered),
        "every measured top-level module needs a layer"
    );
}

#[test]
fn structural_order_and_round_two_targets_are_recorded() {
    let record = data(RECORD);
    let structure = &record["structure"];
    let rules = data(RULES);
    let order = list(&structure["order"]);
    let required = [
        "shared-types",
        "council",
        "arch-metrics",
        "arch-core-cycles",
        "arch-ignores",
        "arch-split-mesh",
        "arch-split-wishes",
        "arch-split-run",
        "arch-split-panels",
        "arch-split-research",
        "arch-split-shell",
        "arch-split-overlays",
        "arch-live",
        "council-followup",
        "orch-core",
        "accept-gate",
        "briefs",
        "scheduler",
        "supervise",
        "core-session",
        "prompts",
        "pstack-gates",
        "verify-harness",
        "desk-gates",
        "arch-close",
    ];
    let ids: BTreeSet<_> = order
        .iter()
        .filter_map(|row| row["module"].as_str())
        .collect();
    assert!(
        required.into_iter().all(|module| ids.contains(module)),
        "every structural owner must be in order"
    );
    assert_eq!(order.len(), ids.len(), "structural owners must be unique");
    for (index, item) in order.iter().enumerate() {
        assert_eq!(
            item["step"],
            index + 1,
            "structural sequence must be contiguous"
        );
        assert!(
            nonempty(&item["change"]),
            "structural owner needs a ruled change"
        );
    }
    assert_eq!(order[0]["module"], "shared-types");
    assert_eq!(order[1]["module"], "council");
    assert_eq!(order[2]["module"], "arch-metrics");
    assert_eq!(order.last().unwrap()["module"], "arch-close");
    assert_eq!(structure["workspace"], "deferred");
    assert!(list(&structure["deferred"])
        .iter()
        .any(|row| nonempty(&row["claim"]) && nonempty(&row["reason"])));
    let mut public: BTreeSet<_> = list(&rules["layers"])
        .iter()
        .flat_map(|row| names(&row["modules"]))
        .collect();
    public.remove("setup");
    assert_eq!(
        names(&structure["public"]),
        public,
        "R2 single-crate facade keeps external imports"
    );
    let proposal = data(PROPOSAL);
    let targets: BTreeMap<_, _> = proposal["ruling"]["fan_out_targets"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(module, targets)| (module, list(targets).len()))
        .collect();
    assert_eq!(
        structure["fan_out"],
        json!(targets),
        "fan-out must count all ruled dependencies"
    );
    assert_eq!(
        list(&record["workspace_plan"]["crates"]).len(),
        14,
        "R4 must preserve the full crate map"
    );
}

#[test]
fn pl_054_deviation_has_the_ruling_and_gate_evidence() {
    let map = read(&repo(), MAP).expect("record PL-054’s R13 reason and tested gate evidence");
    let required = [
        "PL-054",
        "R13",
        "four_rounds_require_three_non_degraded_seats_and_explicit_usage",
        "approval_requires_all_confirmations_and_decisions",
    ];
    assert!(
        required.into_iter().all(|text| map.contains(text)),
        "record PL-054's R13 reason and tested gate evidence"
    );
    let review = read(&repo(), REVIEW).unwrap();
    let record = data(RECORD);
    assert!(review.contains("**Verdict: approve**"));
    assert!(
        !read(&repo(), RECORD).unwrap().contains(":/"),
        "the council record must be free of machine-local paths"
    );
    for finding in list(&record["findings"]) {
        let id = finding["id"].as_str().unwrap();
        assert!(
            review.contains(&format!("| {id} |")),
            "human review must show resolution for {id}"
        );
    }
}
#[test]
fn engine_install_ships_the_council_gate_map() {
    let home = tempfile::tempdir().unwrap();
    let installed = axiom::engine::install(home.path(), "council-gate-test", axiom::engine::FILES)
        .expect("install engine into a temporary home");
    let asset = installed.join("pstack-map/council-gate.toml");
    assert!(
        asset.is_file(),
        "the engine installer must ship the council-gate deviation map"
    );
    assert_eq!(
        fs::read_to_string(asset).unwrap(),
        read(&repo(), MAP).unwrap()
    );
}
