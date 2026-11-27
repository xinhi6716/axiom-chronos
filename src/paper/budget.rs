use crate::base::{Failure, Res};
use crate::engine::budgets::{self, Role};
use crate::paper::{models::PassModels, paper_dir, SpendEstimate};
use crate::research_program::{budget::Budget, history};
use crate::seams::sha256_hex;
use serde_json::json;
use std::path::Path;

pub const PAPER_PROGRAM_TYPE: &str = "paper_four_pass";

pub fn estimate(home: &Path, models: &[String], pass_models: &PassModels) -> Res<SpendEstimate> {
    let est = history::estimate(home, PAPER_PROGRAM_TYPE, models)?;
    let per_member = models
        .iter()
        .map(|name| {
            (
                name.clone(),
                est.per_provider.get(name).filter(|avg| !avg.has_unpriced).and_then(|avg| avg.priced_usd),
            )
        })
        .collect();
    let unpriced = models
        .iter()
        .filter(|name| est.per_provider.get(*name).is_none_or(|avg| avg.has_unpriced || avg.priced_usd.is_none()))
        .cloned()
        .collect();
    let line = format!(
        "{}; pass models: {}",
        est.line(),
        PassModels::display(pass_models)
    );
    let mut sorted_models = models.to_vec();
    sorted_models.sort();
    let digest = sha256_hex(format!("{line}\0{}", sorted_models.join(",")).as_bytes());
    Ok(SpendEstimate {
        per_member,
        priced_usd: est.priced_usd,
        samples: est.samples,
        unpriced,
        line,
        digest,
    })
}

fn role(member: &str) -> Role {
    if member == "reviewer" {
        Role::Reviewer
    } else {
        Role::CouncilMember
    }
}

#[derive(Debug)]
pub struct PaperBudget {
    budget: Budget,
    latched: bool,
}

impl PaperBudget {
    pub fn open(store: &Path, run_id: &str, fable_cap_usd: f64) -> Res<Self> {
        let budget = Budget::open(&paper_dir(store).join("budget.json"), run_id, fable_cap_usd)?;
        Ok(Self {
            budget,
            latched: false,
        })
    }

    pub fn before_call(&self, store: &Path, home: &Path, member: &str, model: &str) -> Res<()> {
        if self.latched {
            return Err(Failure::new("metering_failed", "budget recording failed"));
        }
        budgets::check_model(store, home, role(member), "paper", model)
    }

    pub fn charge(
        &mut self,
        store: &Path,
        home: &Path,
        member: &str,
        model: &str,
        usd: Option<f64>,
        tokens: u64,
    ) -> Res<()> {
        let total = (tokens > 0).then_some(tokens);
        let result = self.budget.charge_total(member, usd, total).and_then(|()| {
            budgets::record_receipt(store, role(member), &json!({
                "model":model, "usd":usd, "total_tokens":total,
                "input_tokens":null, "cached_input_tokens":null, "uncached_input_tokens":null,
                "output_tokens":null, "unpriced_tokens":if usd.is_none() { total } else { Some(0) },
            }), "paper")?;
            crate::usage::pools::charge(home, model, total, usd, "paper").map(|_| ())
        });
        if result.is_err() {
            self.latched = true;
        }
        result
    }

    pub fn fable_spent(&self) -> f64 {
        self.budget
            .summary(PAPER_PROGRAM_TYPE, &[], false)
            .per_provider
            .get("fable")
            .and_then(|spend| spend.priced_usd).unwrap_or_default()
    }

    pub fn finish(&self, home: &Path, models: &[String], completed: bool) -> Res<()> {
        history::append(
            home,
            &self.budget.summary(PAPER_PROGRAM_TYPE, models, completed),
        )
    }
}
