use crate::base::{Failure, Res};
use std::sync::Mutex;
#[derive(Clone, Debug, PartialEq)]
pub struct RoutineRow {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub schedule: String,
    pub next_run_ms: Option<i64>,
    pub last_run_ms: Option<i64>,
    pub last_outcome: Option<String>,
    pub last_error: Option<String>,
}
pub trait RoutineSeam: Send + Sync + 'static {
    fn list(&self) -> Res<Vec<RoutineRow>>;
    fn put(&self, row: &RoutineRow) -> Res<()>;
    fn set_enabled(&self, id: &str, on: bool) -> Res<()>;
    fn retry(&self, id: &str) -> Res<()>;
    fn remove(&self, id: &str) -> Res<()>;
}
/// An in-memory routine list for the demo and tests; it keeps what was saved and refuses unknown ids.
#[derive(Default)]
pub struct FakeRoutines {
    rows: Mutex<Vec<RoutineRow>>,
}
impl FakeRoutines {
    pub fn new(rows: Vec<RoutineRow>) -> Self {
        Self { rows: Mutex::new(rows) }
    }
    fn with_row(&self, id: &str, change: impl FnOnce(&mut RoutineRow)) -> Res<()> {
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        let row = rows
            .iter_mut()
            .find(|row| row.id == id)
            .ok_or_else(|| Failure::new("not_found", format!("no routine {id}")))?;
        change(row);
        Ok(())
    }
}
impl RoutineSeam for FakeRoutines {
    fn list(&self) -> Res<Vec<RoutineRow>> {
        Ok(self.rows.lock().unwrap_or_else(|e| e.into_inner()).clone())
    }
    fn put(&self, row: &RoutineRow) -> Res<()> {
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        match rows.iter_mut().find(|existing| existing.id == row.id) {
            Some(existing) => *existing = row.clone(),
            None => rows.push(row.clone()),
        }
        Ok(())
    }
    fn set_enabled(&self, id: &str, on: bool) -> Res<()> {
        self.with_row(id, |row| row.enabled = on)
    }
    fn retry(&self, id: &str) -> Res<()> {
        self.with_row(id, |row| row.last_error = None)
    }
    fn remove(&self, id: &str) -> Res<()> {
        let mut rows = self.rows.lock().unwrap_or_else(|e| e.into_inner());
        let before = rows.len();
        rows.retain(|row| row.id != id);
        if rows.len() == before {
            return Err(Failure::new("not_found", format!("no routine {id}")));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn row(id: &str) -> RoutineRow {
        RoutineRow {
            id: id.into(),
            name: "Review changes".into(),
            enabled: true,
            schedule: "every 60 min".into(),
            next_run_ms: None,
            last_run_ms: None,
            last_outcome: None,
            last_error: Some("failed".into()),
        }
    }

    #[test]
    fn fake_routines_keep_saved_rows_and_refuse_unknown_ids() {
        let fake = FakeRoutines::new(vec![row("audit")]);
        fake.put(&row("nightly")).unwrap();
        fake.set_enabled("audit", false).unwrap();
        fake.retry("audit").unwrap();
        let rows = fake.list().unwrap();
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["audit", "nightly"]);
        assert!(!rows[0].enabled);
        assert_eq!(rows[0].last_error, None);
        fake.remove("nightly").unwrap();
        assert_eq!(fake.list().unwrap().len(), 1);
        for result in [fake.remove("nightly"), fake.set_enabled("missing", true), fake.retry("missing")] {
            assert_eq!(result.unwrap_err().kind, "not_found");
        }
    }
}
