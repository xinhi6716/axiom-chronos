use crate::base::{Failure, Res};
use serde_json::Value;

fn discussions(_history: &str, _fetch: impl FnMut(u64) -> Res<Value>) -> Res<Vec<Value>> {
    Err(Failure::new("not_implemented", "PR discussion collection"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn attaches_each_named_pull_request_discussion_once() {
        let mut fetched = Vec::new();
        let result = discussions("Merge pull request #42 from fixture\nFix from PR #17\nBackport (#42)\nIssue #13", |id| {
            fetched.push(id);
            Ok(json!({"number":id,"comments":["author rationale"]}))
        });
        assert!(result.is_ok(), "named PR discussions must reach the source collector");
        assert_eq!(fetched, vec![42, 17]);
        assert_eq!(result.unwrap(), vec![
            json!({"number":42,"comments":["author rationale"]}),
            json!({"number":17,"comments":["author rationale"]}),
        ]);
        let failed = discussions("PR #17", |_| Err(Failure::new("history_unavailable", "fixture offline")));
        assert_eq!(failed.unwrap_err().message, "fixture offline");
    }
}
