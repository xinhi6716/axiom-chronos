//! Background sources for the settings and storage panels.
use crate::desktop::{data::{Cursor, Delta, Source}, ux::seams::{StorageItem, StorageService}};
use std::sync::Arc;

pub(in crate::desktop) fn verdict_label(verdict: crate::desktop::model::Verdict) -> &'static str {
    match verdict {
        crate::desktop::model::Verdict::Improved => "Improved",
        crate::desktop::model::Verdict::NotImproved => "Not improved",
        crate::desktop::model::Verdict::Unknown => "Unknown",
    }
}

pub(super) fn ensure_folder(path: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)
}

#[derive(Clone)]
pub(super) struct SettingsSnapshot {
    pub argon: bool,
    pub fast_cost: Option<crate::desktop::ux::seams::FastCost>,
    pub spend: crate::base::Res<Vec<super::spend::SpendRow>>,
}
impl SettingsSnapshot {
    /// The feed cursor for this snapshot. It is never 0, the cursor of a feed that holds nothing yet.
    fn fingerprint(&self) -> Cursor {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        self.argon.hash(&mut hasher);
        self.fast_cost.map(|cost| cost.multiplier.to_bits()).hash(&mut hasher);
        match &self.spend {
            Ok(rows) => (true, rows).hash(&mut hasher),
            Err(error) => (false, &error.kind, &error.message).hash(&mut hasher),
        }
        Cursor(hasher.finish().max(1))
    }
}
pub(super) struct SettingsSource(pub crate::base::Res<std::path::PathBuf>, pub Option<Arc<dyn crate::desktop::ux::seams::TurnPolicy>>);
impl Source<SettingsSnapshot> for SettingsSource {
    /// The cursor is the fingerprint of the snapshot the feed holds, which the feed updates only when it
    /// applies a value, so an unchanged poll returns `Delta::Unchanged` and notifies nobody (AM-2026-12-01-246).
    fn poll(&mut self, cursor: Cursor) -> crate::base::Res<(Delta<SettingsSnapshot>, Cursor)> {
        let home = self.0.as_ref().map_err(Clone::clone)?;
        let spend = match std::fs::read_to_string(home.join("research/program/budget.json")) {
            Ok(input) => super::spend::parse(&input),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(crate::base::Failure::new("io", error.to_string())),
        };
        let snapshot = SettingsSnapshot {
            argon: crate::desktop::model::facade::usage::argon_every_round(home),
            fast_cost: self.1.as_ref().and_then(|policy| policy.fast_cost()),
            spend,
        };
        let fingerprint = snapshot.fingerprint();
        if fingerprint == cursor {
            return Ok((Delta::Unchanged, cursor));
        }
        Ok((Delta::Replace(snapshot), fingerprint))
    }
}

pub(super) fn set_plain_words(on: bool, cx: &mut gpui_kit::App) -> crate::desktop::model::facade::settings::SettingPrior {
    use crate::desktop::model::facade::{settings, work};
    if !cx.has_global::<settings::PlainWordsApply>() {
        cx.set_global(settings::PlainWordsApply(work::apply_plain_words));
    }
    settings::set_plain_words(on, cx)
}

pub(super) fn set_argon(home: &std::path::Path, on: bool) -> crate::base::Res<()> {
    crate::desktop::model::facade::usage::set_argon_every_round(home, on).map(|_| ())
}

pub(super) struct StorageSource(pub Option<Arc<dyn StorageService>>);
impl Source<Vec<StorageItem>> for StorageSource {
    fn poll(&mut self, cursor: Cursor) -> crate::base::Res<(Delta<Vec<StorageItem>>, Cursor)> {
        let items = match &self.0 {
            Some(service) => service.report()?.items,
            None => Vec::new(),
        };
        Ok((Delta::Replace(items), cursor))
    }
}

impl super::storage::Flow {
    pub fn preview(self, service: &dyn StorageService) -> Self {
        match self {
            Self::Selecting(ids) if !ids.is_empty() => match service.preview(&ids) {
                Ok(p) => Self::Previewed(p),
                Err(e) => Self::Failed(e.to_string()),
            },
            other => other,
        }
    }
    pub fn confirm(self, service: &dyn StorageService) -> Self {
        match self {
            Self::Previewed(plan) => match service.clean(&plan.id, plan.version, true) {
                Ok(job) => Self::Running { plan, job },
                Err(e) => Self::Failed(e.to_string()),
            },
            other => other,
        }
    }
    pub fn poll(self, service: &dyn StorageService) -> Self {
        match self {
            Self::Running { plan, job } => match service.progress(&job) {
                Ok(progress) if progress.finished => Self::Finished { plan, progress },
                Ok(_) => Self::Running { plan, job },
                Err(e) => Self::Failed(e.to_string()),
            },
            other => other,
        }
    }
}

pub(super) fn progress(service: &dyn StorageService, job: &str) -> crate::base::Res<crate::desktop::ux::seams::CleanupProgress> {
    service.progress(job)
}
