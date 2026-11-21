use super::*;

pub(super) fn add_id(ids: &mut Vec<SharedString>, id: &SharedString) {
    if !ids.contains(id) {
        ids.push(id.clone());
    }
}

/// An agent past this many tokens of context is flagged: every step re-reads all of it.
pub(super) const CONTEXT_WARNING_TOKENS: u64 = usage_data::CONTEXT_WARN;

pub(super) const UNKNOWN: &str = "—";

pub(super) fn over_line(peak: u64) -> bool {
    peak > CONTEXT_WARNING_TOKENS
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Scope {
    ThisRun,
    AllRuns,
}

/// Dollars added up from figures that may be missing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Dollars {
    /// `None` when no part reported a figure, so the sum is unknown rather than zero.
    pub(super) known: Option<f64>,
    /// Parts that reported nothing. With some known, the sum is a lower bound.
    pub(super) missing: usize,
    pub(super) overflowed: bool,
}

pub(super) fn valid_cost(value: Option<f64>) -> Option<f64> {
    value.filter(|amount| amount.is_finite() && *amount >= 0.0)
}

impl Dollars {
    pub(super) fn add(&mut self, value: Option<f64>) {
        match valid_cost(value) {
            Some(value) if !self.overflowed => {
                self.known = valid_cost(Some(self.known.unwrap_or(0.0) + value));
                self.overflowed = self.known.is_none();
            }
            Some(_) => {}
            None => self.missing += 1,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct CostRow {
    pub(super) name: SharedString,
    pub(super) usd: Dollars,
    pub(super) input: TokenCount,
    pub(super) cached: TokenCount,
    pub(super) output: TokenCount,
    pub(super) cache_write: TokenCount,
    pub(super) total: TokenCount,
    /// For a role, every id it was reported under.
    pub(super) ids: Vec<SharedString>,
}

impl CostRow {
    fn token_columns(&self) -> [TokenCount; 4] {
        [self.input, self.cached, self.cache_write, self.output]
    }

    fn tokens(&self) -> Option<u64> {
        self.token_columns().iter().try_fold(0_u64, |sum, column| {
            if column.overflowed { return None; }
            sum.checked_add(column.value.unwrap_or_default())
        })
    }

    pub(super) fn tokens_only(&self) -> bool {
        self.usd.known.is_none()
            && self.token_columns().iter().any(|column| column.overflowed || column.value.is_some_and(|value| value > 0))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct TokenCount {
    pub(super) value: Option<u64>,
    pub(super) missing: bool,
    overflowed: bool,
}

impl TokenCount {
    fn add(&mut self, value: Option<u64>) {
        let Some(value) = value else {
            self.missing = true;
            return;
        };
        if !self.overflowed {
            self.value = self.value.unwrap_or_default().checked_add(value);
            self.overflowed = self.value.is_none();
        }
    }

    pub(super) fn label(self) -> String {
        fmt_count(self.value.unwrap_or_default(), self.value.is_some(), self.missing)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct ContextRow {
    /// The role's key; see `role_key`.
    pub(super) agent: SharedString,
    /// Every id the agent was reported under.
    pub(super) ids: Vec<SharedString>,
    pub(super) peak: u64,
    /// The project of the run that reached the peak.
    pub(super) project: SharedString,
    pub(super) runs_seen: usize,
    pub(super) runs_over: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Warning {
    ContextTooLarge { agent: SharedString, peak: u64, runs_seen: usize, runs_over: usize },
    /// A warning the run itself carries, shown as written.
    Reported { project: SharedString, text: SharedString },
    /// A ledger warning, worded for the reader's language when it is drawn.
    Ledger { project: SharedString, note: Note },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Summary {
    pub(super) runs: usize,
    pub(super) cost: Dollars,
    pub(super) unpriced: bool,
    pub(super) incomplete: bool,
    pub(super) input: TokenCount,
    pub(super) cached: TokenCount,
    pub(super) output: TokenCount,
    pub(super) models: Vec<CostRow>,
    pub(super) roles: Vec<CostRow>,
    pub(super) contexts: Vec<ContextRow>,
    pub(super) warnings: Vec<Warning>,
}

impl Summary {
    pub(super) fn peak(&self) -> u64 {
        self.contexts.first().map_or(0, |row| row.peak)
    }
}

/// The run's reported total, or the dollars its models reported when it has none.
pub(super) fn run_cost(usage: &Usage) -> Option<f64> {
    valid_cost(usage.total_usd).or_else(|| {
        let mut sum = Dollars::default();
        usage.models.iter().filter(|m| m.usd.is_some()).for_each(|m| sum.add(m.usd));
        sum.known
    })
}

pub(super) fn add_cost(rows: &mut Vec<CostRow>, name: &SharedString, usd: Option<f64>, tokens: [Option<u64>; 5]) {
    let at = rows.iter().position(|row| row.name == *name).unwrap_or_else(|| {
        rows.push(CostRow { name: name.clone(), ..Default::default() });
        rows.len() - 1
    });
    let row = &mut rows[at];
    row.usd.add(usd);
    row.input.add(tokens[0]);
    row.cached.add(tokens[1]);
    row.cache_write.add(tokens[2]);
    row.output.add(tokens[3]);
    row.total.add(tokens[4]);
}

/// Largest spend first, then rows with tokens but no dollars, largest first.
pub(super) fn sort_costs(rows: &mut [CostRow]) {
    rows.sort_by(|a, b| {
        let by_spend = match (a.usd.known, b.usd.known) {
            (Some(a), Some(b)) => b.total_cmp(&a),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => b.tokens().cmp(&a.tokens()),
        };
        by_spend.then_with(|| a.name.cmp(&b.name))
    });
}

pub(super) fn add_usage_details(summary: &mut Summary, usage: &Usage) {
    summary.unpriced |= !usage.unpriced().is_empty();
    summary.incomplete |= !usage.incomplete().is_empty();
    if usage.models.is_empty() {
        summary.input.add(None);
        summary.cached.add(None);
        summary.output.add(None);
    }
    for model in &usage.models {
        summary.input.add(model.input);
        summary.cached.add(model.cached);
        summary.output.add(model.output);
    }
    for role in &usage.roles {
        let key = role_key(&role.role);
        add_cost(&mut summary.roles, &key, role.usd, [Some(role.input), Some(role.cached), None, Some(role.output), None]);
        if let Some(row) = summary.roles.iter_mut().find(|row| row.name == key) { add_id(&mut row.ids, &role.role); }
    }
}

/// Adds up the given runs. Callers pass one run for "This run" and all of them for "All runs".
pub(super) fn summarize(runs: &[Run]) -> Summary {
    let mut summary = Summary { runs: runs.len(), ..Default::default() };
    for run in runs {
        let usage = &run.usage;
        let unpriced = !usage.unpriced().is_empty();
        let incomplete = !usage.incomplete().is_empty();
        summary.unpriced |= unpriced;
        summary.incomplete |= incomplete;
        let cost = run_cost(usage);
        summary.cost.add(cost);
        if cost.is_some() && (valid_cost(usage.total_usd).is_none() || unpriced || incomplete) { summary.cost.missing += 1; }
        add_usage_details(&mut summary, usage);
        for model in &usage.models {
            add_cost(&mut summary.models, &model.model, model.usd, [model.input, model.cached, model.cache_write, model.output, model.total]);
        }
        let mut peaks: BTreeMap<SharedString, (u64, Vec<SharedString>)> = BTreeMap::new();
        for context in usage.contexts.iter().filter(|context| context.peak_tokens > 0) {
            let (peak, ids) = peaks.entry(role_key(&context.agent)).or_default();
            *peak = (*peak).max(context.peak_tokens);
            add_id(ids, &context.agent);
        }
        for (agent, (peak, ids)) in peaks {
            let at = summary.contexts.iter().position(|row| row.agent == agent).unwrap_or_else(|| {
                summary.contexts.push(ContextRow {
                    agent: agent.clone(),
                    ids: vec![],
                    peak: 0,
                    project: run.project.clone(),
                    runs_seen: 0,
                    runs_over: 0,
                });
                summary.contexts.len() - 1
            });
            let row = &mut summary.contexts[at];
            ids.iter().for_each(|id| add_id(&mut row.ids, id));
            row.runs_seen += 1;
            row.runs_over += usize::from(over_line(peak));
            if peak > row.peak {
                row.peak = peak;
                row.project = run.project.clone();
            }
        }
    }
    sort_costs(&mut summary.models);
    sort_costs(&mut summary.roles);
    summary.contexts.sort_by(|a, b| b.peak.cmp(&a.peak).then_with(|| a.agent.cmp(&b.agent)));
    summary.warnings = summary
        .contexts
        .iter()
        .filter(|row| over_line(row.peak))
        .map(|row| Warning::ContextTooLarge {
            agent: row.agent.clone(),
            peak: row.peak,
            runs_seen: row.runs_seen,
            runs_over: row.runs_over,
        })
        .collect();
    let mut ledger: Vec<(SharedString, Note)> = runs
        .iter()
        .flat_map(|run| {
            run.notes
                .iter()
                .filter(|note| !matches!(note, Note::ContextHigh { .. }))
                .map(|note| (run.project.clone(), note.clone()))
        })
        .collect();
    ledger.sort_by_key(|(_, note)| std::cmp::Reverse(note.weight()));
    summary.warnings.extend(ledger.into_iter().map(|(project, note)| Warning::Ledger { project, note }));
    for run in runs {
        summary.warnings.extend(
            run.other_warnings()
                .map(|text| Warning::Reported { project: run.project.clone(), text: text.clone() }),
        );
    }
    summary
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct RunRow {
    /// Position in `AppState::runs`, for opening the run.
    pub(super) index: usize,
    pub(super) status: RunStatus,
    pub(super) label: &'static str,
    pub(super) verified_end: bool,
    pub(super) project: SharedString,
    pub(super) wish: SharedString,
    pub(super) started: SharedString,
    pub(super) started_at: Option<u64>,
    pub(super) cost: Option<f64>,
    pub(super) cost_incomplete: bool,
    pub(super) tokens: TokenCount,
    pub(super) peak: u64,
}

/// One row per run, newest first. Runs with no time keep their order after the rest.
pub(super) fn run_rows(runs: &[Run]) -> Vec<RunRow> {
    let mut rows: Vec<RunRow> = runs
        .iter()
        .enumerate()
        .map(|(index, run)| RunRow {
            index,
            status: run.status,
            label: run.status_label(),
            verified_end: run.verified_end(),
            project: run.project.clone(),
            wish: run.wish.clone(),
            started: run.started.clone(),
            started_at: run.started_at,
            cost: run_cost(&run.usage),
            cost_incomplete: !run.usage.unpriced().is_empty() || !run.usage.incomplete().is_empty() || valid_cost(run.usage.total_usd).is_none(),
            tokens: run.usage.models.iter().fold(TokenCount::default(), |mut total, model| {
                total.add(model.total);
                total
            }),
            peak: run.usage.contexts.iter().map(|c| c.peak_tokens).max().unwrap_or(0),
        })
        .collect();
    rows.sort_by(|a, b| b.started_at.cmp(&a.started_at));
    rows
}

/// The value a full bar stands for, always leaving the warning line inside the chart.
pub(super) fn chart_scale(rows: &[ContextRow]) -> u64 {
    rows.iter()
        .map(|row| row.peak)
        .max()
        .unwrap_or(0)
        .max(CONTEXT_WARNING_TOKENS + CONTEXT_WARNING_TOKENS / 4)
}

pub(super) fn with_commas(value: u64) -> String {
    let mut text = value.to_string();
    let mut comma = text.len();
    while comma > 3 {
        comma -= 3;
        text.insert(comma, ',');
    }
    text
}

pub(super) fn fmt_usd(value: f64) -> String {
    if valid_cost(Some(value)).is_none() {
        return UNKNOWN.into();
    }
    if value > 0.0 && value < 0.005 {
        return "<$0.01".into();
    }
    let cents = (value * 100.0).round();
    if cents >= u64::MAX as f64 {
        return UNKNOWN.into();
    }
    let cents = cents as u64;
    format!("${}.{:02}", with_commas(cents / 100), cents % 100)
}

pub(super) fn fmt_cost(cost: Option<f64>) -> String {
    cost.map_or_else(|| UNKNOWN.into(), fmt_usd)
}

pub(super) fn fmt_dollars(dollars: Dollars) -> String {
    let mut text = fmt_cost(dollars.known);
    if dollars.missing > 0 && text != UNKNOWN {
        text.push('+');
    }
    text
}

/// A sum that is missing some parts is a lower bound, marked the way dollars are.
pub(super) fn fmt_sum(tokens: u64, missing: bool) -> String {
    if missing && tokens > 0 {
        format!("{}+", fmt_tokens(tokens))
    } else {
        fmt_tokens(tokens)
    }
}

pub(super) fn fmt_count(value: u64, reported: bool, missing: bool) -> String {
    if !reported { UNKNOWN.to_owned() }
    else if value == 0 { if missing { "0+" } else { "0" }.to_owned() }
    else { fmt_sum(value, missing) }
}

/// Token counts in three significant digits. Zero means nothing was reported, so it shows as unknown.
pub(super) fn fmt_tokens(tokens: u64) -> String {
    if tokens == 0 {
        return UNKNOWN.into();
    }
    let value = tokens as f64;
    let (scaled, unit) = if value >= 999_500_000.0 {
        (value / 1e9, "B")
    } else if value >= 999_500.0 {
        (value / 1e6, "M")
    } else if value >= 1_000.0 {
        (value / 1e3, "k")
    } else {
        return tokens.to_string();
    };
    if scaled < 99.95 {
        format!("{scaled:.1}{unit}")
    } else {
        format!("{scaled:.0}{unit}")
    }
}

pub(super) fn fmt_ratio(peak: u64) -> String {
    format!("{:.1}", peak as f64 / CONTEXT_WARNING_TOKENS as f64)
}

pub(super) fn fmt_limit() -> String {
    fmt_tokens(CONTEXT_WARNING_TOKENS)
}

