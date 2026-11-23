use super::*;

fn add_known(total: Option<f64>, value: Option<f64>) -> Option<f64> {
    let sum = total? + value?;
    sum.is_finite().then_some(sum)
}

pub(super) fn sum_u64(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    left?.checked_add(right?)
}

pub(super) fn claude_models(wish: &app::Wish, ledger: Option<&Ledger>) -> Vec<ModelCost> {
    // Whether a resumed session's figures repeat the earlier ones is not documented, so figures
    // are read from a summary only when the session has exactly one log.
    let single = match wish.runs.as_slice() {
        [only] => only.summary.as_ref().filter(|s| !s.models.is_empty()),
        _ => None,
    };
    if let Some(summary) = single {
        let mut rows: Vec<ModelCost> = summary
            .models
            .iter()
            .map(|(name, model)| ModelCost {
                model: name.clone().into(),
                usd: model.cost_usd,
                input: model.input,
                cached: model.cache_read,
                cache_write: model.cache_creation,
                output: model.output,
                total: sum_u64(
                    sum_u64(model.input, model.cache_read),
                    sum_u64(model.cache_creation, model.output),
                ),
            })
            .collect();
        if let Some(ledger) = ledger {
            for row in &ledger.by_agent {
                if !rows.iter().any(|m| m.model.as_ref() == row.model) {
                    rows.push(ModelCost {
                        model: row.model.clone().into(),
                        usd: None,
                        input: None,
                        cached: None,
                        cache_write: None,
                        output: None,
                        total: None,
                    });
                }
            }
        }
        return rows;
    }
    if let Some(ledger) = ledger {
        let mut rows: Vec<ModelCost> = vec![];
        for row in &ledger.by_agent {
            let tally = &row.tally;
            let total = if tally.missing.iter().any(|missing| *missing) {
                None
            } else {
                [
                    tally.input,
                    tally.cache_read,
                    tally.cache_write,
                    tally.output,
                ]
                .into_iter()
                .try_fold(0u64, u64::checked_add)
            };
            match rows
                .iter_mut()
                .find(|r| r.model.as_ref() == row.model.as_str())
            {
                Some(found) => {
                    found.usd = add_known(found.usd, tally.usd);
                    found.input = sum_u64(found.input, (!tally.missing[0]).then_some(tally.input));
                    found.cached = sum_u64(
                        found.cached,
                        (!tally.missing[1]).then_some(tally.cache_read),
                    );
                    found.cache_write = sum_u64(
                        found.cache_write,
                        (!tally.missing[2]).then_some(tally.cache_write),
                    );
                    found.output =
                        sum_u64(found.output, (!tally.missing[3]).then_some(tally.output));
                    found.total = sum_u64(found.total, total);
                }
                None => rows.push(ModelCost {
                    model: row.model.clone().into(),
                    usd: tally.usd,
                    input: (!tally.missing[0]).then_some(tally.input),
                    cached: (!tally.missing[1]).then_some(tally.cache_read),
                    cache_write: (!tally.missing[2]).then_some(tally.cache_write),
                    output: (!tally.missing[3]).then_some(tally.output),
                    total: total,
                }),
            }
        }
        for name in wish
            .runs
            .iter()
            .filter_map(|r| r.summary.as_ref())
            .flat_map(|s| s.models.keys())
        {
            if !rows.iter().any(|m| m.model.as_ref() == name.as_str()) {
                rows.push(ModelCost {
                    model: name.clone().into(),
                    usd: None,
                    input: None,
                    cached: None,
                    cache_write: None,
                    output: None,
                    total: None,
                });
            }
        }
        return rows;
    }
    let mut names: Vec<&String> = wish
        .runs
        .iter()
        .filter_map(|r| r.summary.as_ref())
        .flat_map(|s| s.models.keys())
        .collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| ModelCost {
            model: name.clone().into(),
            usd: None,
            input: None,
            cached: None,
            cache_write: None,
            output: None,
            total: None,
        })
        .collect()
}

fn contradictory_codex_splits(wish: &app::Wish) -> HashSet<&str> {
    wish.runs
        .iter()
        .filter_map(|run| run.scan.as_ref())
        .flat_map(|scan| &scan.codex)
        .filter(|(_, tokens)| {
            !tokens.missing[0] && !tokens.missing[1] && tokens.cached > tokens.input
        })
        .map(|(model, _)| model.as_str())
        .collect()
}

/// Codex rows. Codex's input count includes its cached tokens; the screens add the columns
/// together, so the cached part is taken out of input here.
fn codex_models(
    wish: &app::Wish,
    ledger: Option<&Ledger>,
    contradictory: &HashSet<&str>,
) -> Vec<ModelCost> {
    let row = |model: &str, [input, cached, output]: [Option<u64>; 3]| {
        let uncached = if contradictory.contains(model) {
            None
        } else {
            input
                .zip(cached)
                .and_then(|(all, cached)| all.checked_sub(cached))
        };
        let usd = match (input, cached, output) {
            (Some(input), Some(cached_input), Some(output)) if uncached.is_some() => {
                crate::usage::price::codex_usd(
                    model,
                    &crate::usage::price::CodexUsage {
                        input,
                        cached_input,
                        output,
                    },
                )
            }
            _ => None,
        };
        ModelCost {
            model: model.to_owned().into(),
            usd,
            input: uncached,
            cached,
            cache_write: None,
            output,
            total: sum_u64(input, output),
        }
    };
    let counts = |values: [u64; 3], missing: [bool; 3]| {
        std::array::from_fn(|index| (!missing[index]).then_some(values[index]))
    };
    let scans: Vec<&app::Scan> = wish.runs.iter().filter_map(|r| r.scan.as_ref()).collect();
    if !scans.is_empty() && scans.len() == wish.runs.len() && scans.iter().all(|s| s.complete) {
        let mut totals = BTreeMap::<&str, [Option<u64>; 3]>::new();
        for (name, tokens) in scans.iter().flat_map(|s| s.codex.iter()) {
            let total = totals.entry(name.as_str()).or_insert([Some(0); 3]);
            for (total, count) in total.iter_mut().zip(counts(
                [tokens.input, tokens.cached, tokens.output],
                tokens.missing,
            )) {
                *total = sum_u64(*total, count);
            }
        }
        let mut rows: Vec<ModelCost> = totals
            .into_iter()
            .map(|(name, total)| row(name, total))
            .collect();
        if let Some(ledger) = ledger {
            for c in &ledger.codex {
                if !rows.iter().any(|m| m.model.as_ref() == c.model) {
                    rows.push(row(
                        &c.model,
                        counts(
                            [c.tokens.input, c.tokens.cached_input, c.tokens.output],
                            c.tokens.missing,
                        ),
                    ));
                }
            }
            add_missing_codex_models(&mut rows, ledger);
        }
        return rows;
    }
    if let Some(ledger) = ledger {
        let mut rows: Vec<ModelCost> = ledger
            .codex
            .iter()
            .map(|c| {
                row(
                    &c.model,
                    counts(
                        [c.tokens.input, c.tokens.cached_input, c.tokens.output],
                        c.tokens.missing,
                    ),
                )
            })
            .collect();
        add_missing_codex_models(&mut rows, ledger);
        for name in scans.iter().flat_map(|s| s.codex.keys()) {
            if !rows.iter().any(|m| m.model.as_ref() == name.as_str()) {
                rows.push(ModelCost {
                    model: name.clone().into(),
                    usd: None,
                    input: None,
                    cached: None,
                    cache_write: None,
                    output: None,
                    total: None,
                });
            }
        }
        return rows;
    }
    let mut names: Vec<&String> = scans.iter().flat_map(|s| s.codex.keys()).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| ModelCost {
            model: name.clone().into(),
            usd: None,
            input: None,
            cached: None,
            cache_write: None,
            output: None,
            total: None,
        })
        .collect()
}

fn add_missing_codex_models(rows: &mut Vec<ModelCost>, ledger: &Ledger) {
    for name in &ledger.codex_missing_models {
        if let Some(row) = rows.iter_mut().find(|row| row.model.as_ref() == name) {
            row.usd = None;
            row.input = None;
            row.cached = None;
            row.output = None;
            row.total = None;
        } else {
            rows.push(ModelCost {
                model: name.clone().into(),
                usd: None,
                input: None,
                cached: None,
                cache_write: None,
                output: None,
                total: None,
            });
        }
    }
}

fn roles_of(ledger: &Ledger, contradictory: &HashSet<&str>) -> Vec<RoleCost> {
    let claude = ledger.by_agent.iter().filter_map(|row| {
        if row.tally.missing.iter().any(|missing| *missing) {
            return None;
        }
        Some(RoleCost {
            role: row.agent_type.clone().into(),
            usd: row.tally.usd,
            input: row.tally.input,
            cached: row.tally.cache_read.checked_add(row.tally.cache_write)?,
            output: row.tally.output,
        })
    });
    let codex = ledger.codex.iter().filter_map(|row| {
        if row.tokens.missing.iter().any(|missing| *missing)
            || ledger.codex_missing_models.contains(&row.model)
            || contradictory.contains(row.model.as_str())
        {
            return None;
        }
        let input = row.tokens.input.checked_sub(row.tokens.cached_input)?;
        let usd = crate::usage::price::codex_usd(
            &row.model,
            &crate::usage::price::CodexUsage {
                input: row.tokens.input,
                cached_input: row.tokens.cached_input,
                output: row.tokens.output,
            },
        );
        Some(RoleCost {
            role: format!("codex {}", row.model).into(),
            usd,
            input,
            cached: row.tokens.cached_input,
            output: row.tokens.output,
        })
    });
    claude.chain(codex).collect()
}

/// An agent whose peak was never reported has no row; zero would be a made-up figure.
pub(super) fn contexts_of(wish: &app::Wish, ledger: Option<&Ledger>) -> Vec<AgentContext> {
    let from_scans: Vec<AgentContext> = wish
        .runs
        .iter()
        .filter_map(|r| r.scan.as_ref())
        .flat_map(|s| s.agents.iter())
        .filter_map(|agent| {
            Some(AgentContext {
                agent: agent
                    .kind
                    .clone()
                    .unwrap_or_else(|| agent.id.clone())
                    .into(),
                peak_tokens: agent.peak_context?,
            })
        })
        .collect();
    if !from_scans.is_empty() {
        return from_scans;
    }
    ledger
        .into_iter()
        .flat_map(|l| l.instances.iter())
        .filter(|i| i.tally.peak_context > 0 && !i.tally.overflowed.contains("peak_context"))
        .map(|i| AgentContext {
            agent: i.agent_type.clone().into(),
            peak_tokens: i.tally.peak_context,
        })
        .collect()
}

pub(super) fn usage_of(wish: &app::Wish, ledger: Option<&Ledger>) -> Usage {
    let reported = match wish.runs.as_slice() {
        [only] => only.summary.as_ref().and_then(|s| s.total_cost_usd),
        _ => None,
    };
    let mut models = claude_models(wish, ledger);
    let contradictory = contradictory_codex_splits(wish);
    let codex = codex_models(wish, ledger, &contradictory);
    let codex_usd = if ledger.is_some_and(|ledger| ledger.codex_runs_without_usage > 0) {
        None
    } else {
        codex
            .iter()
            .try_fold(0.0, |sum, model| add_known(Some(sum), model.usd))
    };
    models.extend(codex);
    Usage {
        total_usd: reported
            .or_else(|| ledger.and_then(|l| l.totals.usd))
            .and_then(|usd| add_known(Some(usd), codex_usd)),
        models,
        roles: ledger
            .map(|ledger| roles_of(ledger, &contradictory))
            .unwrap_or_default(),
        contexts: contexts_of(wish, ledger),
    }
}
