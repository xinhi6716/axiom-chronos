use super::*;
use super::dialogue::{apply_stances, cross_prompt, intake, phase_a_open, phase_c_open};

/// Astra's existing plan is the first turn. No other member is paid without that plan.
pub fn run(
    setup: &Setup,
    request: &Request,
    astra: &(dyn Fn(&CrossRequest) -> CrossReply + Sync),
    stop: &AtomicBool,
) -> Res<Value> {
    run_with_events(setup, request, astra, stop, &|_| {})
}

pub fn run_with_events(
    setup: &Setup,
    request: &Request,
    astra: &(dyn Fn(&CrossRequest) -> CrossReply + Sync),
    stop: &AtomicBool,
    events: &(dyn Fn(&Value) + Sync),
) -> Res<Value> {
    Budgets {
        fable_cap_usd: setup.fable_cap_usd,
        astra_token_cap: setup.astra_token_cap,
        argon_token_cap: setup.argon_token_cap,
        rounds: setup.rounds,
    }
    .validate()?;
    let invalid = |m: String| Failure::new("invalid_argument", m);
    if request.brief.trim().is_empty() {
        return Err(invalid("brief is empty".into()));
    }
    let schema: Value = std::fs::read(&request.schema_path)
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
        .map_err(|e| invalid(format!("{}: {e}", request.schema_path.display())))?;
    if schema.pointer("/properties/changes").is_none()
        && schema.pointer("/properties/claims").is_none()
    {
        return Err(invalid(
            "the schema has neither `changes` nor `claims` to compare".into(),
        ));
    }
    let astra_missing = |m: String| {
        Failure::new(
            "astra_missing",
            format!("{}: {m}", request.plan_path.display()),
        )
    };
    let plan_bytes = std::fs::read(&request.plan_path).map_err(|e| astra_missing(e.to_string()))?;
    let plan: Value =
        serde_json::from_slice(&plan_bytes).map_err(|e| astra_missing(e.to_string()))?;
    base::schema::validate(&schema, &plan).map_err(astra_missing)?;
    let dir = request
        .plan_path
        .parent()
        .ok_or_else(|| invalid("plan_path has no parent".into()))?
        .to_path_buf();
    let council_path = dir.join("council.json");
    let work = dir.join("council");
    let layout_store =
        dir.ancestors()
            .take_while(|p| p.file_name().is_none_or(|name| name != "scratch"))
            .find(|p| {
                let project = if crate::orch::store::is_wish_id(
                    &p.file_name().unwrap_or_default().to_string_lossy(),
                ) {
                    p.parent().unwrap_or(p)
                } else {
                    p
                };
                project.parent().is_some_and(|parent| {
                    parent.file_name().is_some_and(|name| name == "orchestrate")
                })
            });
    let real_store = layout_store.filter(|p| p.join("units.tsv").is_file() || p.join("reports").is_dir());
    let store = layout_store.unwrap_or(&dir);
    let (home, owner) = crate::orch::store::storage_context(store)?;
    crate::storage::ensure_dir(&home, &work, crate::storage::Class::ResearchCache, &owner)?;
    for name in MEMBERS {
        std::fs::create_dir_all(work.join(name)).map_err(io)?;
    }
    let mut roots = vec![request.cwd.clone(), home.clone(), store.to_path_buf()];
    roots.retain(|p| p.is_dir());
    let private = evidence::private_seat_dirs(&request.cwd, &roots, &work);
    let leaves = packet::referenced(&request.brief, &roots, &home, &private)?;
    let argon_model = setup.gemini_model();
    let transport = if setup.gemini_api { "api" } else { "agy" };
    let mut identity = format!("{}\0{}\0{}\0{}\0{}", request.brief,
        sha256(&plan_bytes), setup.argon_every_round, argon_model, transport);
    if !leaves.content.is_empty() {
        identity.push_str(&sha256(leaves.content.as_bytes()));
    }
    let key = sha256(identity.as_bytes());
    let previous = sandbox_guard::record(&work)?.filter(|record| record.key == key);
    let scope = base::proc::ReadScope::new(&base::axiom_home()?, &request.cwd);
    let opt_out = sandbox_guard::owner_opt_out(&scope.home)?;
    if let Some(halted) = previous.as_ref().filter(|c| c.owner_alert.is_some() && !opt_out) {
        events(&sandbox_guard::alert_event(halted.owner_alert.as_ref().unwrap()));
        save_council(&council_path, halted)?;
        return finish(&dir, halted, true);
    }
    if let Some(existing) = load_council(&council_path).filter(|c| c.key == key
        && c.sandbox_unavailable.is_none()
        && c.members.iter().all(|m| m.status != Status::BudgetCut && (opt_out || m.sandbox.is_none()))
        && c.cost.cut.is_empty()) {
        return finish(&dir, &existing, true);
    }
    let packet_sessions = MEMBERS.into_iter().map(|name| leaves.member_session(store, name, &key))
        .collect::<Res<Vec<_>>>()?;
    let mut meter = Meter::open(
        &dir.join("council-spend.json"),
        &sha256(request.brief.as_bytes()),
        setup.fable_cap_usd,
    )?;
    let schema2 = turn_schema();
    let schema2_path = work.join("turn.schema.json");
    base::atomic_write(&schema2_path, schema2.to_string().as_bytes()).map_err(io)?;
    let argon_meter = std::sync::Mutex::new(Meter::open(&dir.join("council-argon-spend.json"), &sha256(request.brief.as_bytes()), setup.fable_cap_usd)?);
    let mut astra_meter = Meter::open(&dir.join("council-astra-spend.json"), &sha256(request.brief.as_bytes()), setup.fable_cap_usd)?;
    let call_argon = |ask: Ask| -> Answer {
        let mut answer = member::gemini::ask(setup, ask, &schema2_path, &leaves.content);
        let receipt = member::turn_usage(&answer, argon_model);
        let quota = member::gemini::quota_tokens(answer.raw.as_deref());
        argon_meter
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .charge_answer(&mut answer, argon_model);
        let charged = (|| -> Res<()> {
            if !setup.gemini_api && answer.raw.is_some() {
                crate::usage::pools::charge(
                    &home,
                    argon_model,
                    quota,
                    receipt.usd,
                    "council",
                )?;
            }
            if real_store.is_some() {
                let mut persisted = member::receipt_value(receipt);
                if let Some(total) = quota {
                    persisted["total_tokens"] = json!(total);
                    if persisted["usd"].is_null() {
                        persisted["unpriced_tokens"] = json!(total);
                    }
                }
                crate::engine::budgets::record_receipt(
                    store,
                    crate::engine::budgets::Role::CouncilMember,
                    &persisted,
                    "council",
                )?;
            }
            Ok(())
        })();
        if let Err(e) = charged {
            return Answer {
                status: Status::Failed,
                output: None,
                raw: answer.raw,
                tokens: answer.tokens,
                detail: Some(e.message),
            };
        }
        answer
    };
    let mut seats = [
        Seat::new("astra", base::models::ASTRA),
        Seat::new("fable", FABLE_MODEL),
        Seat::new("argon", argon_model),
    ];
    let mut claims = Vec::new();
    let mut dropped = 0;
    intake(&mut claims, "astra", "A", 1, &plan, &mut dropped);
    let mut rounds = Vec::new();
    let mut phases = Vec::new();
    let cut = Vec::new();
    let mut objections = Vec::new();
    let mut sandbox_reason = None;
    for phase in ["A", "B", "C"] {
        if phase == "C" && objections.is_empty() {
            break;
        }
        let mut agreement = false;
        let mut reason = "round cap reached".to_owned();
        let limit = if phase == "B" { 1 } else { setup.rounds };
        for n in 1..=limit {
            let mut round = Round {
                phase: phase.into(),
                n,
                positions: vec![],
                turns: vec![],
            };
            let speakers: &[usize] = if setup.argon_every_round {
                &[0, 1, 2]
            } else if phase == "B" {
                &[2]
            } else {
                &[0, 1]
            };
            let mut failed = false;
            let mut approved = false;
            for &index in speakers {
                let seat = &mut seats[index];
                // The initial plan is retained under the same phase/round naming as every turn.
                if phase == "A" && n == 1 && index == 0 {
                    round
                        .positions
                        .push(write_position(&work, seat.name, phase, n, &plan)?);
                    round.turns.push(Turn {
                        usage: BTreeMap::new(),
                        member: seat.name.into(),
                        status: Status::Ok,
                        detail: None,
                    });
                    continue;
                }
                if seat.status != Status::Ok {
                    reason = format!("{}: {}", seat.name, seat.status.word());
                    failed = true;
                    if setup.argon_every_round {
                        continue;
                    }
                    break;
                }
                let mut schema_for = schema2.clone();
                if (index == 1 || (index == 2 && setup.argon_every_round)) && phase == "A" {
                    schema_for["required"] = json!(["stances", "approved"]);
                }
                if index == 2 {
                    base::atomic_write(&schema2_path, schema_for.to_string().as_bytes())
                        .map_err(io)?;
                }
                let prompt = format!(
                    "{}\nPlan phase agreement: {}. Open plan disputes: {}.",
                    cross_prompt(
                        &request.brief,
                        &claims,
                        seat.name,
                        &key,
                        &schema_for,
                        phase,
                        n,
                        &objections,
                        setup.argon_every_round
                    ),
                    phases.first().map(|p: &Phase| p.agreement).unwrap_or(false),
                    phase_a_open(&claims, setup.argon_every_round).join(", ")
                );
                let timeout = if phase == "A" && n == 1 {
                    setup.round1_timeout
                } else {
                    setup.round2_timeout
                };
                let raw_path = work.join(format!("{phase}-r{n}-{}.raw.txt", seat.name));
                let argon_run = argon_meter.lock().unwrap_or_else(|e| e.into_inner()).next_run();
                let (mut answer, protection) = sandbox_guard::observe(|| if index == 0 {
                    let reply = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        astra(&CrossRequest {
                            prompt: format!("{prompt}{}", leaves.content),
                            schema: schema_for.clone(),
                            timeout_s: timeout.as_secs().max(10),
                            token_cap: u64::MAX,
                        })
                    }))
                    .unwrap_or_else(|_| CrossReply {
                        status: Status::Failed,
                        output: None,
                        raw: None,
                        tokens: 0,
                        model: None,
                        detail: Some("member panicked".into()),
                    });
                    if let Some(model) = reply.model {
                        seat.model = model;
                    }
                    Answer {
                        status: reply.status,
                        output: reply.output,
                        raw: reply.raw,
                        tokens: reply.tokens,
                        detail: reply.detail,
                    }
                } else {
                    let ask = Ask {
                        prompt: if index == 1 { format!("{prompt}{}", leaves.content) } else { prompt.clone() },
                        cwd: &request.cwd,
                        readable: &[],
                        schema: &schema_for,
                        timeout,
                        stop,
                        raw_path: Some(&raw_path),
                        scope: &scope,
                        data_home: &home,
                    };
                    if index == 1 {
                        // Every turn may check evidence; a stance needs something checkable.
                        ask_fable(&setup.fable, ask, Tools::ReadOnly, &mut meter)
                    } else {
                        call_argon(ask)
                    }
                });
                protection.record(&mut seat.opted_out, &mut sandbox_reason);
                if index == 0 {
                    if let Some(raw) = &answer.raw {
                        base::atomic_write(&raw_path, raw.as_bytes()).map_err(io)?;
                    }
                }
                // Astra's raw reply has been saved above; only now parse it for validation.
                if index == 0 && answer.status == Status::Ok && answer.output.is_none() {
                    if let Some(raw) = &answer.raw {
                        match serde_json::from_str(raw) {
                            Ok(value) => answer.output = Some(value),
                            Err(e) => {
                                answer.status = Status::Malformed;
                                answer.detail = Some(format!("astra: {e}"));
                            }
                        }
                    }
                }
                seat.count_tokens(answer.tokens);
                if answer.status == Status::Ok {
                    if let Some(value) = &answer.output {
                        let complete = if index == 1 || index == 2 {
                            claims.iter().filter(|c| c.author != seat.name).all(|c| {
                                value["stances"]
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .any(|v| v["claim"] == c.id)
                            })
                        } else {
                            true
                        };
                        let valid = base::schema::validate(&schema_for, value).and_then(|_| {
                            if complete {
                                Ok(())
                            } else {
                                Err("missing per-claim stances".into())
                            }
                        });
                        if let Err(e) = valid {
                            answer.status = Status::Malformed;
                            answer.output = None;
                            answer.detail = Some(e);
                        }
                    } else {
                        answer.status = Status::Malformed;
                        answer.detail = Some("no position was returned".into());
                    }
                }
                if index == 2 && answer.status == Status::Malformed {
                    let first = answer
                        .detail
                        .clone()
                        .unwrap_or_else(|| "malformed reply".into());
                    // An empty reply has nothing to reshape: say so, and say what it may read.
                    let ask_again = if first.starts_with("argon: empty response") {
                        format!("Your previous reply was empty. Review the evidence in the packet. List any missing evidence. Answer with one JSON object matching this schema: {schema_for}")
                    } else {
                        format!(
                            "Return the same review reshaped to match this schema: {schema_for}"
                        )
                    };
                    let repair_prompt = format!(
                        "{prompt}\nREPAIR: The previous review failed validation: {first}\n{ask_again}"
                    );
                    let repair_path =
                        work.join(format!("{phase}-r{n}-{}.repair.raw.txt", seat.name));
                    let (mut repaired, protection) = sandbox_guard::observe(|| call_argon(Ask {
                        prompt: repair_prompt,
                        cwd: &request.cwd,
                        readable: &[],
                        schema: &schema_for,
                        timeout,
                        stop,
                        raw_path: Some(&repair_path),
                        scope: &scope,
                        data_home: &home,
                    }));
                    protection.record(&mut seat.opted_out, &mut sandbox_reason);
                    seat.count_tokens(repaired.tokens);
                    if repaired.status == Status::Ok {
                        let error = repaired.output.as_ref().map_or_else(
                            || Some("no position was returned".to_owned()),
                            |value| {
                                base::schema::validate(&schema_for, value)
                                    .err()
                                    .or_else(|| {
                                        claims
                                            .iter()
                                            .filter(|c| c.author != seat.name)
                                            .any(|c| {
                                                !value["stances"]
                                                    .as_array()
                                                    .into_iter()
                                                    .flatten()
                                                    .any(|v| v["claim"] == c.id)
                                            })
                                            .then(|| "missing per-claim stances".into())
                                    })
                            },
                        );
                        if let Some(error) = error {
                            repaired.status = Status::Malformed;
                            repaired.detail = Some(error);
                            repaired.output = None;
                        }
                    }
                    if repaired.status == Status::Malformed {
                        repaired.detail = Some(format!(
                            "initial: {first}; repair: {}",
                            repaired.detail.as_deref().unwrap_or("malformed reply")
                        ));
                    }
                    answer = repaired;
                }
                if answer.status != Status::Ok {
                    let item = DegradedMember {
                        member: seat.name.into(),
                        phase: phase.into(),
                        round: n,
                        status: answer.status,
                        reason: answer
                            .detail
                            .as_deref()
                            .unwrap_or(answer.status.word())
                            .chars()
                            .take(200)
                            .collect(),
                    };
                    events(
                        &json!({"type":"council", "subtype":"member_degraded", "member":item.member, "phase":item.phase, "round":item.round, "status":item.status, "reason":item.reason}),
                    );
                }
                let receipt = if index == 1 {
                    meter.run_receipt()
                } else if index == 2 {
                    argon_meter.lock().unwrap_or_else(|e| e.into_inner()).receipt_since(argon_run)
                } else {
                    astra_meter.charge_answer(&mut answer, &seat.model);
                    member::answer_receipt(&answer, &seat.model)
                };
                if let Some(model) = receipt.get("model").and_then(Value::as_str) {
                    seat.model = model.to_owned();
                }
                let unpriced = receipt.get("unpriced_tokens").and_then(Value::as_u64);
                seat.unpriced_tokens = seat.unpriced_tokens.and_then(|total| total.checked_add(unpriced?));
                seat.usage_unknown |= seat.unpriced_tokens.is_none()
                    || receipt.get("usage_unknown") == Some(&json!(true));
                if seat.usage_unknown || seat.unpriced_tokens != Some(0) {
                    seat.usd = None;
                } else {
                    if let Some(usd) = receipt.get("usd").and_then(Value::as_f64) {
                        seat.usd = Some(seat.usd.unwrap_or(0.0) + usd);
                    }
                }
                seat.status = answer.status;
                seat.detail = answer.detail;
                round.turns.push(Turn {
                    usage: receipt,
                    member: seat.name.into(),
                    status: seat.status,
                    detail: seat.detail.clone(),
                });
                if seat.status != Status::Ok {
                    reason = format!(
                        "{}: {}{}",
                        seat.name,
                        seat.status.word(),
                        seat.detail
                            .as_ref()
                            .map(|d| format!(" ({d})"))
                            .unwrap_or_default()
                    );
                    failed = true;
                    if setup.argon_every_round {
                        continue;
                    }
                    break;
                }
                if let Some(value) = answer.output {
                    round
                        .positions
                        .push(write_position(&work, seat.name, phase, n, &value)?);
                    apply_stances(&mut claims, seat.name, phase, n, &value);
                    let before = claims.len();
                    intake(&mut claims, seat.name, phase, n, &value, &mut dropped);
                    if index == 1 {
                        approved = value["approved"] == true;
                    }
                    if index == 2 && phase == "B" {
                        objections = claims
                            .iter()
                            .filter(|c| {
                                matches!(
                                    c.stances.get("argon"),
                                    Some(Stance::Disagree | Stance::Unsupported)
                                )
                            })
                            .map(|c| c.id.clone())
                            .chain(claims[before..].iter().map(|c| c.id.clone()))
                            .collect();
                    }
                }
            }
            if !round.turns.is_empty() {
                rounds.push(round);
            }
            if failed {
                break;
            }
            agreement = if phase == "B" {
                objections.is_empty()
            } else if phase == "A" {
                approved && phase_a_open(&claims, setup.argon_every_round).is_empty()
            } else {
                phase_c_open(&claims, &objections, setup.argon_every_round).is_empty()
            };
            if agreement {
                reason = if phase == "B" {
                    "no objections".into()
                } else {
                    "agreement reached".into()
                };
                break;
            }
        }
        let open = if phase == "A" {
            phase_a_open(&claims, setup.argon_every_round)
        } else if phase == "B" {
            objections.clone()
        } else {
            phase_c_open(&claims, &objections, setup.argon_every_round)
        };
        phases.push(Phase {
            phase: phase.into(),
            agreement,
            reason,
            open,
        });
    }
    for claim in &mut claims {
        converge::settle(claim);
    }
    seats[1].tokens = meter.tokens();
    seats[1].usd = (meter.priced() && !seats[1].usage_unknown).then_some(meter.spent_usd());
    seats[1].unpriced_tokens = (!seats[1].usage_unknown).then_some(meter.unpriced_tokens());
    let seat_usd: f64 = seats.iter().filter_map(|s| s.usd).sum();
    let unpriced_tokens = seats.iter().try_fold(0_u64, |total, s| {
        if s.usage_unknown { return None; }
        total.checked_add(s.unpriced_tokens?)
    });
    let usage_unknown = unpriced_tokens.is_none();
    let degraded = seats.iter().any(|s| s.status != Status::Ok);
    let owner_alert = sandbox_reason.as_deref()
        .filter(|reason| previous.as_ref().and_then(|c| c.sandbox_unavailable.as_deref()) == Some(*reason))
        .map(sandbox_guard::OwnerAlert::new);
    let council = Council {
        key,
        question: request.brief.clone(),
        members: seats
            .into_iter()
            .zip(packet_sessions)
            .map(|(s, packet_session)| Member {
                name: s.name.into(),
                family: family(&s.model).into(),
                model: s.model,
                status: s.status,
                sandbox: s.opted_out.then(|| "opted_out".into()),
                packet_session: Some(packet_session),
                tokens: (!s.usage_unknown).then_some(s.tokens),
                usd: s.usd,
                unpriced_tokens: s.unpriced_tokens.filter(|_| !s.usage_unknown),
                usage_unknown: s.usage_unknown,
                detail: s.detail,
            })
            .collect(),
        rounds,
        phases,
        claims,
        cost: Cost {
            usd: seat_usd,
            cap_usd: meter.cap_usd(),
            unpriced_tokens,
            usage_unknown,
            cut,
        },
        dropped,
        degraded,
        sandbox_unavailable: sandbox_reason,
        owner_alert,
    };
    save_council(&council_path, &council)?;
    if let Some(alert) = &council.owner_alert {
        events(&sandbox_guard::alert_event(alert));
    }
    finish(&dir, &council, false)
}
