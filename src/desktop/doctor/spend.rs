use crate::base::{Failure, Res};

pub(super) const UNKNOWN: &str = "unknown";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct SpendRow {
    pub member: String,
    pub dollars: String,
    pub tokens: String,
}

pub(super) fn parse(input: &str) -> Res<Vec<SpendRow>> {
    #[derive(serde::Deserialize)]
    struct Budget { spent: std::collections::BTreeMap<String, Meter> }
    #[derive(serde::Deserialize)]
    struct Meter {
        usd: Option<f64>,
        priced_tokens: u64,
        unpriced_tokens: u64,
        price: Option<String>,
        #[serde(default)]
        usage_unknown: bool,
    }
    let budget: Budget = serde_json::from_str(input).map_err(|error| Failure::new("json", error.to_string()))?;
    Ok(budget.spent.into_iter().map(|(member, meter)| {
        let mut chars = member.chars();
        let member = chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default();
        let dollars = meter.usd
            .filter(|usd| usd.is_finite() && *usd >= 0.0 && meter.unpriced_tokens == 0
                && !meter.usage_unknown && meter.price.as_deref() != Some(UNKNOWN))
            .map(|usd| format!("${usd:.2}")).unwrap_or_else(|| UNKNOWN.into());
        let total = u128::from(meter.priced_tokens) + u128::from(meter.unpriced_tokens);
        let tokens = if meter.usage_unknown {
            UNKNOWN.into()
        } else if total > 0 && total % 1000 == 0 {
            format!("{}k", total / 1000)
        } else {
            total.to_string()
        };
        SpendRow { member, dollars, tokens }
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::{parse, SpendRow};

    #[test]
    fn ledger_unknown_usage_differs_from_reported_zero() {
        let rows = parse(r#"{"spent":{
            "astra":{"usd":null,"price":"unknown","usage_unknown":true,
                     "priced_tokens":0,"unpriced_tokens":0,"input_tokens":null,"output_tokens":null},
            "fable":{"usd":null,"price":"unknown","priced_tokens":10,"unpriced_tokens":7},
            "hydrogen":{"usd":0.0,"price":"priced","priced_tokens":0,"unpriced_tokens":0}
        }}"#).unwrap();
        assert_eq!(
            rows.iter().map(|row| (row.member.as_str(), row.dollars.as_str(), row.tokens.as_str())).collect::<Vec<_>>(),
            [("Astra", "unknown", "unknown"), ("Fable", "unknown", "17"), ("Hydrogen", "$0.00", "0")],
            "a missing turn is unknown while unpriced and reported zero counts remain visible",
        );
    }

    #[test]
    fn spend_rows_read_budget_json_fixture() {
        let fixture = r#"{
            "run_id": "doctor-spend-fixture",
            "initial_cap_usd": 20.0,
            "spent": {
                "fable": {"usd": 6.0, "priced_tokens": 1234, "unpriced_tokens": 0},
                "astra": {"usd": 1.5, "priced_tokens": 200000, "unpriced_tokens": 0},
                "argon": {"usd": 1.25, "priced_tokens": 47779, "unpriced_tokens": 552221},
                "hydrogen": {"usd": 0.0, "priced_tokens": 1000, "unpriced_tokens": 0}
            },
            "raises": []
        }"#;

        for (case, fixture) in [
            ("partially priced", fixture.to_owned()),
            ("zero dollars with unpriced tokens", fixture.replace("\"usd\": 1.25", "\"usd\": 0.0")),
        ] {
            let mut rows = parse(&fixture).unwrap();
            rows.sort_by(|left, right| left.member.cmp(&right.member));
            assert_eq!(
                rows,
                vec![
                    SpendRow {
                        member: "Argon".into(),
                        dollars: "unknown".into(),
                        tokens: "600k".into(),
                    },
                    SpendRow {
                        member: "Astra".into(),
                        dollars: "$1.50".into(),
                        tokens: "200k".into(),
                    },
                    SpendRow {
                        member: "Fable".into(),
                        dollars: "$6.00".into(),
                        tokens: "1234".into(),
                    },
                    SpendRow {
                        member: "Hydrogen".into(),
                        dollars: "$0.00".into(),
                        tokens: "1k".into(),
                    },
                ],
                "{case}: one row per member; dollars are unknown if any tokens are unpriced; tokens include both counts",
            );
        }
    }

    #[test]
    fn malformed_ledger_is_distinct_from_a_known_empty_ledger() {
        for input in [
            "not valid JSON", "{", "", "null", "[]", "{}",
            r#"{"spent":[]}"#,
            r#"{"spent":{"fable":{"usd":6.0}}}"#,
        ] {
            assert_eq!(parse(input).unwrap_err().kind, "json", "malformed ledger {input:?}");
        }
        assert!(parse(r#"{"run_id":"empty","initial_cap_usd":20.0,"spent":{},"raises":[]}"#).unwrap().is_empty());
    }
}
