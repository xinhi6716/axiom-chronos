//! Shared budget validation for the engine, CLI and desktop.
use crate::base::{Failure, Res};
/// Legacy name retained for desktop source compatibility; never read by council.
pub const FABLE_CAP: &str = "AXIOM_FABLE_CAP_USD";
/// Legacy name retained for desktop source compatibility; never read by council.
pub const ASTRA_CAP: &str = "AXIOM_ASTRA_TOKEN_CAP";
/// Legacy name retained for desktop source compatibility; never read by council.
pub const ARGON_CAP: &str = "AXIOM_ARGON_TOKEN_CAP";
pub const ROUNDS: &str = "AXIOM_COUNCIL_ROUNDS";
pub const POSITIVE_INTEGER: &str = "Rounds must be positive whole numbers.";
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetError {
    pub variable: &'static str,
    pub value: String,
    pub reason: &'static str,
}
impl std::fmt::Display for BudgetError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} got {:?}: {}", self.variable, self.value, self.reason)
    }
}
impl From<BudgetError> for Failure {
    fn from(e: BudgetError) -> Self {
        Failure::new("invalid_argument", e.to_string())
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Budgets {
    /// legacy, display-only, never enforced.
    pub fable_cap_usd: f64,
    /// legacy, display-only, never enforced.
    pub astra_token_cap: u64,
    /// legacy, display-only, never enforced.
    pub argon_token_cap: u64,
    pub rounds: u64,
}
impl Default for Budgets {
    fn default() -> Self {
        Self {
            fable_cap_usd: super::DEFAULT_FABLE_CAP_USD,
            astra_token_cap: 200_000,
            argon_token_cap: 400_000,
            rounds: 3,
        }
    }
}
impl Budgets {
    pub fn parse(mut get: impl FnMut(&str) -> Option<String>) -> Result<Self, BudgetError> {
        let mut b = Self::default();
        if let Some(value) = get(ROUNDS) {
            b.rounds = value
                .parse::<u64>()
                .ok()
                .filter(|n| *n > 0)
                .ok_or_else(|| BudgetError {
                    variable: ROUNDS,
                    value,
                    reason: POSITIVE_INTEGER,
                })?;
        }
        Ok(b)
    }
    pub fn from_env() -> Res<Self> {
        Self::parse(env_value).map_err(Into::into)
    }
    pub fn env(self) -> [(&'static str, String); 1] {
        [(ROUNDS, self.rounds.to_string())]
    }
    pub fn validate(self) -> Res<Self> {
        Self::parse(|_| Some(self.rounds.to_string()))
            .map(|_| self)
            .map_err(Into::into)
    }
    pub fn notice(self) -> String {
        self.notice_for(false)
    }
    pub fn notice_for(self, argon_every_round: bool) -> String {
        format!(
            "{}no per-member caps; Argon {}; up to {} rounds per phase",
            super::NOTICE,
            if argon_every_round {
                "reviews every round"
            } else {
                "reviews once"
            },
            self.rounds
        )
    }
}
pub fn env_value(key: &str) -> Option<String> {
    std::env::var_os(key).map(|v| v.to_string_lossy().into_owned())
}
pub fn tokens(n: u64) -> String {
    if n % 1000 == 0 {
        format!("{}k", n / 1000)
    } else {
        n.to_string()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rounds_only() {
        assert_eq!(Budgets::parse(|_| None).unwrap(), Budgets::default());
        let b = Budgets::parse(|k| Some(if k == ROUNDS { "5" } else { "NaN" }.into())).unwrap();
        assert_eq!(b.rounds, 5);
        assert!(!b.notice().contains("capped"));
        for value in [
            "",
            "text",
            "0",
            "-1",
            "NaN",
            "inf",
            "1.5",
            "18446744073709551616",
        ] {
            let e = Budgets::parse(|k| (k == ROUNDS).then(|| value.into())).unwrap_err();
            assert_eq!(e.variable, ROUNDS);
            assert_eq!(e.value, value);
        }
    }
}
