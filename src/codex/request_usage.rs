use crate::base::price::CodexUsage;
use serde_json::Value;

pub(super) struct Requests {
    total: CodexUsage,
    rows: Option<Vec<Value>>,
}

impl Requests {
    pub(super) fn new() -> Self {
        Self { total: CodexUsage::default(), rows: Some(Vec::new()) }
    }

    pub(super) fn observe(&mut self, update: &Value) {
        let Some(rows) = &mut self.rows else { return };
        let total = CodexUsage::from_tokens(&update["total"]);
        if !rows.is_empty() && total == Some(self.total) {
            return;
        }
        let last = CodexUsage::from_tokens(&update["last"]);
        let sum = last.and_then(|last| self.total.checked_add(last));
        match total.filter(|total| sum == Some(*total)) {
            Some(total) => {
                self.total = total;
                rows.push(update["last"].clone());
            }
            None => self.rows = None,
        }
    }

    pub(super) fn annotate(self, report: &mut Value) {
        if let Some(rows) = self.rows.filter(|rows| !rows.is_empty()) {
            report["request_usage"] = Value::Array(rows);
        }
    }
}
