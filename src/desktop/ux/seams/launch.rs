//! What the wish launch reads from the orchestrator, and when it is due.
//!
//! The launch is due once per wish, when the orchestrator claims the wish's first module: the
//! scheduler claims a module only from an accepted module map, so the claim is the moment the map
//! is fixed and work begins. A wish whose first read already holds a claim started before it was
//! watched, so it offers the replay instead of playing by itself.
use gpui_kit::SharedString;
use std::collections::{HashMap, HashSet};

/// One module as the map records it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ModuleFacts {
    pub id: SharedString,
    /// The map's KIND, or `None` when the map leaves it out.
    pub kind: Option<SharedString>,
    /// The map's SHARED_OWNER, or `None` when the map leaves it out.
    pub owner: Option<SharedString>,
}

/// The module map and the workers of one wish, as read from its store.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaunchFacts {
    /// `None` when the map could not be read; the launch then says the fields are unknown.
    pub modules: Option<Vec<ModuleFacts>>,
    /// Distinct workers holding a claim, or `None` when the claims could not be read.
    pub workers: Option<usize>,
}

impl LaunchFacts {
    pub fn module(&self, id: &str) -> Option<&ModuleFacts> {
        self.modules.as_ref()?.iter().find(|m| m.id.as_ref() == id)
    }
}

/// What one poll saw of a wish.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Seen {
    pub facts: LaunchFacts,
    /// The events read in this poll include a module claim.
    pub claimed: bool,
    /// This poll is the first read of the wish's events.
    pub first: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Launches {
    facts: HashMap<SharedString, LaunchFacts>,
    began: HashSet<SharedString>,
    due: HashSet<SharedString>,
}

impl Launches {
    pub fn observe(&mut self, session: SharedString, seen: Seen) {
        if seen.claimed && self.began.insert(session.clone()) && !seen.first {
            self.due.insert(session.clone());
        }
        self.facts.insert(session, seen.facts);
    }

    pub fn facts(&self, session: &str) -> Option<&LaunchFacts> {
        self.facts.get(session)
    }

    /// Whether the wish began while it was watched, so its launch is owed.
    pub fn is_due(&self, session: &str) -> bool {
        self.due.contains(session)
    }

    pub fn rename(&mut self, old: &str, new: &SharedString) {
        if let Some(facts) = self.facts.remove(old) {
            self.facts.entry(new.clone()).or_insert(facts);
        }
        for set in [&mut self.began, &mut self.due] {
            if set.remove(old) {
                set.insert(new.clone());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(claimed: bool, first: bool) -> Seen {
        Seen { facts: LaunchFacts::default(), claimed, first }
    }

    #[test]
    fn the_first_module_claim_of_a_watched_wish_makes_its_launch_due_once() {
        let mut l = Launches::default();
        l.observe("w".into(), seen(false, true));
        assert!(!l.is_due("w"), "planning: no module map accepted yet");
        l.observe("w".into(), seen(true, false));
        assert!(l.is_due("w"), "the map is accepted and work begins");
        l.observe("w".into(), seen(true, false));
        assert!(l.is_due("w"));
        let mut again = Launches::default();
        again.observe("w".into(), seen(false, true));
        again.observe("w".into(), seen(true, false));
        again.observe("w".into(), seen(true, false));
        assert_eq!(again.due.len(), 1, "once per wish");
    }

    #[test]
    fn a_wish_already_at_work_when_first_read_offers_the_replay_instead() {
        let mut l = Launches::default();
        l.observe("old".into(), seen(true, true));
        assert!(!l.is_due("old"));
        l.observe("old".into(), seen(true, false));
        assert!(!l.is_due("old"), "later claims of other modules do not start it again");
    }

    #[test]
    fn a_renamed_wish_keeps_its_launch() {
        let mut l = Launches::default();
        l.observe("old".into(), seen(false, true));
        l.observe("old".into(), seen(true, false));
        l.rename("old", &"new".into());
        assert!(l.is_due("new") && !l.is_due("old"));
    }
}
