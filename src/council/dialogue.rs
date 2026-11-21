use super::*;

fn claims_of(position: &Value) -> Vec<(String, String)> {
    let field = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_owned();
    if let Some(changes) = position["changes"].as_array() {
        return changes
            .iter()
            .map(|c| {
                (
                    format!(
                        "{}: {} (because: {})",
                        field(c, "location"),
                        field(c, "change"),
                        field(c, "problem")
                    ),
                    field(c, "evidence"),
                )
            })
            .collect();
    }
    position["claims"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|c| (field(c, "claim"), field(c, "evidence")))
        .collect()
}

/// Replace explicit attributions and self-identification, not technical identifiers.
fn anonymised(text: &str) -> String {
    static SUFFIX: OnceLock<regex::Regex> = OnceLock::new();
    static PREFIX: OnceLock<regex::Regex> = OnceLock::new();
    static PAIR: OnceLock<regex::Regex> = OnceLock::new();
    let names = r"astra|fable|argon|gemini|claude|anthropic|codex|openai";
    let suffix = SUFFIX.get_or_init(|| regex::Regex::new(&format!(
        r"(?i)(^|[^\w.-])({names})(\b(?:'s|:| says| said| proposes| suggests| argues| believes| recommends| evidence| problem| summary| wrote| reviewed| found| concluded| identified| notes| reports| states| explains| fix))"
    )).unwrap());
    let prefix = PREFIX.get_or_init(|| {
        regex::Regex::new(&format!(
            r"(?i)\b(by|from|according to|as|i am|i'm)\s+({names})\b(?:$|[^\w.-])"
        ))
        .unwrap()
    });
    let pair = PAIR.get_or_init(|| regex::Regex::new(&format!(
        r"(?i)(^|[^\w.-])({names})\s+and\s+({names})(\s+(?:fix|say|said|propose|agree|recommend|review))"
    )).unwrap());
    let text = pair.replace_all(text, "${1}[member] and [member]${4}");
    let text = suffix.replace_all(&text, "${1}[member]${3}");
    prefix
        .replace_all(&text, |caps: &regex::Captures| {
            let full = &caps[0];
            let name = caps.get(2).unwrap();
            let end = name.end() - caps.get(0).unwrap().start();
            format!(
                "{}[member]{}",
                &full[..name.start() - caps.get(0).unwrap().start()],
                &full[end..]
            )
        })
        .into_owned()
}

fn affirmative(s: Option<&Stance>) -> bool {
    matches!(s, Some(Stance::Author | Stance::Agree | Stance::Concede))
}
pub(super) fn phase_a_open(claims: &[Claim], argon: bool) -> Vec<String> {
    claims
        .iter()
        .filter(|c| {
            c.phase == "A"
                && (!affirmative(c.stances.get("astra"))
                    || !affirmative(c.stances.get("fable"))
                    || (argon && !affirmative(c.stances.get("argon"))))
        })
        .map(|c| c.id.clone())
        .collect()
}
pub(super) fn phase_c_open(claims: &[Claim], objections: &[String], argon: bool) -> Vec<String> {
    objections
        .iter()
        .filter(|id| {
            let Some(claim) = claims.iter().find(|c| &c.id == *id) else {
                return true;
            };
            let resolved = |member| {
                claim
                    .history
                    .iter()
                    .rev()
                    .find(|h| h.phase == "C" && h.member == member && h.decision.is_some())
            };
            match (resolved("astra"), resolved("fable")) {
                (Some(a), Some(f)) => {
                    (argon
                        && resolved("argon").is_none_or(|g| {
                            g.decision != a.decision
                                || (a.decision.as_deref() == Some("accepted")
                                    && g.change != a.change)
                        }))
                        || a.decision != f.decision
                        || (a.decision.as_deref() == Some("accepted") && a.change != f.change)
                }
                _ => true,
            }
        })
        .cloned()
        .collect()
}
pub(super) fn intake(
    claims: &mut Vec<Claim>,
    member: &str,
    phase: &str,
    n: u64,
    value: &Value,
    dropped: &mut usize,
) {
    let mut pending = claims_of(value);
    // IDs carry no model identity; a neutral keyed order is used within each intake.
    pending.sort_by_key(|(text, _)| sha256(text.as_bytes()));
    for (text, evidence) in pending {
        let text = converge::cut(&text, CLAIM_TEXT_CHARS);
        let evidence = converge::cut(&evidence, CLAIM_EVIDENCE_CHARS);
        if claims
            .iter()
            .any(|c| c.author == member && c.text == text && c.evidence == evidence)
        {
            continue;
        }
        if claims.iter().filter(|c| c.author == member).count() >= CLAIMS_PER_MEMBER {
            *dropped += 1;
            continue;
        }
        claims.push(Claim {
            id: format!("C{:02}", claims.len() + 1),
            text,
            evidence,
            author: member.into(),
            phase: phase.into(),
            round: n,
            stances: MEMBERS
                .iter()
                .map(|m| {
                    (
                        (*m).into(),
                        if *m == member {
                            Stance::Author
                        } else {
                            Stance::Absent
                        },
                    )
                })
                .collect(),
            history: vec![ClaimTurn {
                phase: phase.into(),
                round: n,
                member: member.into(),
                stance: Stance::Author,
                evidence: String::new(),
                decision: None,
                change: None,
            }],
            dissent: vec![],
            status: ClaimStatus::Disputed,
            ruling: None,
        });
    }
}
pub(super) fn cross_prompt(
    brief: &str,
    claims: &[Claim],
    reader: &str,
    key: &str,
    schema: &Value,
    phase: &str,
    n: u64,
    objections: &[String],
    argon_every_round: bool,
) -> String {
    let mut others: Vec<&str> = MEMBERS.iter().copied().filter(|m| *m != reader).collect();
    others.sort_by_key(|m| sha256(format!("{key}{reader}{m}").as_bytes()));
    let label = |author: &str| {
        if author == reader {
            "YOU"
        } else if others.first().copied() == Some(author) {
            "P"
        } else {
            "Q"
        }
    };
    let mut listing = String::new();
    for claim in claims {
        listing.push_str(&format!(
            "{} [Position {}]\n  claim: {}\n  evidence: {}\n",
            claim.id,
            label(&claim.author),
            anonymised(&claim.text),
            anonymised(&claim.evidence)
        ));
        for member in MEMBERS {
            if let Some(h) = claim.history.iter().rev().find(|h| h.member == member) {
                listing.push_str(&format!(
                    "  [Position {}] phase {} round {}: {:?}; {} {} {}\n",
                    label(member),
                    h.phase,
                    h.round,
                    h.stance,
                    anonymised(&h.evidence),
                    h.decision.as_deref().unwrap_or(""),
                    anonymised(h.change.as_deref().unwrap_or(""))
                ));
            }
        }
    }
    let instruction=match phase {
        "B" if argon_every_round => "Review the plan and open disputes. Agree or object per claim, with checkable evidence. You may add claims. Give a stance for each claim.",
        "B"=>"You are the sole independent reviewer. Review the final plan or both final positions and their open disputes. Agree or object per claim, with checkable evidence. You may add claims. This is your only review turn. `stances` is a required array with one entry per claim id, for example: {\"stances\":[{\"claim\":\"C1\",\"stance\":\"agree\",\"evidence\":\"src/a.rs:12\"}]}.",
        "C" if argon_every_round => "Settle every review objection below. For each resolution give accepted with a concrete change, or rejected with a reason. All three members must settle each objection. The original review stays in the record for the core's ruling.",
        "C"=>"Settle every review objection below. For each resolution give accepted with a concrete change, or rejected with a reason. Both participants must settle each objection. The original review stays in the record for the core's ruling.",
        _=>"Agree or rebut per claim with evidence. Revise or defend the plan against the earlier replies. State approved=true only if you approve the whole plan and every rebuttal is closed. To revise one of your own claims, supply an accepted resolution with its complete revised text in change and the reason; otherwise defend it in stance evidence.",
    };
    format!("COUNCIL PHASE {phase}\nCOUNCIL ROUND {n}\nCROSS-EXAMINATION\nBrief: {}\n{instruction}\nThe turns below are in order; your partner sees your latest reply. YOUR CLAIMS and the other positions are shown under neutral labels. EARLIER REPLIES include the latest stance of each participant. Open review objections: {}. Work read-only; change no file. Answer one JSON object matching this schema: {schema}\nCLAIMS\n{listing}",anonymised(&converge::cut(brief,BRIEF_ECHO_CHARS)),objections.join(", "))
}
pub(super) fn apply_stances(claims: &mut [Claim], member: &str, phase: &str, n: u64, answer: &Value) {
    for item in answer["stances"].as_array().into_iter().flatten() {
        let Some(claim) = claims
            .iter_mut()
            .find(|c| c.id == item["claim"].as_str().unwrap_or(""))
        else {
            continue;
        };
        let evidence = item["evidence"].as_str().unwrap_or("");
        if let Some(reply_stance) =
            converge::stance_of(item["stance"].as_str().unwrap_or(""), evidence)
        {
            let stance = if claim.author == member {
                Stance::Author
            } else {
                reply_stance
            };
            claim.stances.insert(member.into(), stance);
            claim.dissent.retain(|d| d.member != member);
            if stance == Stance::Disagree {
                claim.dissent.push(Dissent {
                    member: member.into(),
                    evidence: converge::cut(evidence, CLAIM_EVIDENCE_CHARS),
                });
            }
            claim.history.push(ClaimTurn {
                phase: phase.into(),
                round: n,
                member: member.into(),
                stance,
                evidence: converge::cut(evidence, CLAIM_EVIDENCE_CHARS),
                decision: None,
                change: None,
            });
        }
    }
    if phase == "B" {
        return;
    }
    for item in answer["resolutions"].as_array().into_iter().flatten() {
        let Some(claim) = claims
            .iter_mut()
            .find(|c| c.id == item["claim"].as_str().unwrap_or(""))
        else {
            continue;
        };
        let decision = item["decision"].as_str().unwrap_or("");
        let reason = item["reason"].as_str().unwrap_or("").trim();
        let change = item["change"].as_str().unwrap_or("").trim();
        if reason.is_empty()
            || (decision == "accepted" && change.is_empty())
            || !["accepted", "rejected"].contains(&decision)
        {
            continue;
        }
        if phase == "A" {
            // An author revises its own claim. The other participant must answer the
            // new text; approval of the previous text cannot carry across a revision.
            if claim.author != member || decision != "accepted" {
                continue;
            }
            let revised = converge::cut(change, CLAIM_TEXT_CHARS);
            if claim.text != revised {
                claim.text = revised;
                claim.evidence = converge::cut(reason, CLAIM_EVIDENCE_CHARS);
                for other in MEMBERS.into_iter().filter(|m| *m != member) {
                    claim.stances.insert(other.into(), Stance::Absent);
                }
                claim.dissent.clear();
            }
        }
        // Rejecting a new review claim disputes that claim; rejecting an objection
        // to a plan claim defends the plan. The reviewer's own stance never changes.
        if claim.author != member {
            let stance = if decision == "accepted" {
                Stance::Concede
            } else if claim.author == "argon" {
                Stance::Disagree
            } else {
                Stance::Agree
            };
            claim.stances.insert(member.into(), stance);
            claim.dissent.retain(|d| d.member != member);
            if stance == Stance::Disagree {
                claim.dissent.push(Dissent {
                    member: member.into(),
                    evidence: converge::cut(reason, CLAIM_EVIDENCE_CHARS),
                });
            }
        }
        claim.history.push(ClaimTurn {
            phase: phase.into(),
            round: n,
            member: member.into(),
            stance: *claim.stances.get(member).unwrap_or(&Stance::Absent),
            evidence: converge::cut(reason, CLAIM_EVIDENCE_CHARS),
            decision: Some(decision.into()),
            change: Some(converge::cut(change, CLAIM_TEXT_CHARS)),
        });
    }
}
