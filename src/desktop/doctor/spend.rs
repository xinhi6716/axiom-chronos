
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct SpendRow {
    pub member: String,
    pub dollars: String,
    pub tokens: String,
}

pub(super) fn parse(_input: &str) -> Vec<SpendRow> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::{parse, SpendRow};

    #[test]
    fn spend_rows_read_budget_json_fixture() {
        let parse: fn(&str) -> Vec<SpendRow> = parse;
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
            let mut rows = parse(&fixture);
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
    fn corrupt_or_empty_input_gives_empty_rows() {
        for input in [
            "not valid JSON", "{", "", "null", "[]", "{}",
            r#"{"spent":[]}"#,
            r#"{"spent":{"fable":{"usd":6.0}}}"#,
            r#"{"run_id":"empty","initial_cap_usd":20.0,"spent":{},"raises":[]}"#,
        ] {
            assert!(parse(input).is_empty(), "expected no spend rows for {input:?}");
        }
    }
}
