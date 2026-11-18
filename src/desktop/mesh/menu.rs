use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum FocusOwner { Graph, Menu }

#[derive(Default)]
pub(super) struct MenuModel {
    open: Option<(MenuTarget, Point<Pixels>)>,
    epoch: usize,
}

impl MenuModel {
    pub(super) fn open(&mut self, _run: Option<&Run>, _node: Node, _position: Point<Pixels>) -> FocusOwner { FocusOwner::Graph }
    pub(super) fn dismiss(&mut self) -> Option<FocusOwner> { None }
    pub(super) fn activate(&mut self) -> FocusOwner { FocusOwner::Graph }
    pub(super) fn current(&self) -> Option<&(MenuTarget, Point<Pixels>)> { self.open.as_ref() }
    pub(super) fn id(&self) -> (&'static str, usize) { ("popup-menu", self.epoch) }
}

pub(super) fn resolve_menu_target(_run: &Run, _target: &MenuTarget) -> Option<(Node, Selection, String)> { None }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::demo::sample_run;
    use std::prelude::v1::test;

    #[test]
    fn open_focus_dismiss_follows_the_target() {
        let run = sample_run();
        let at = point(px(10.0), px(20.0));
        let mut model = MenuModel::default();
        assert_eq!(model.open(Some(&run), Node::Unit(1), at), FocusOwner::Menu, "opening on a unit hands focus to the menu");
        assert_eq!(model.current().cloned(), menu_target(&run, Node::Unit(1)).map(|t| (t, at)), "open menu captures the unit target and position");
        assert_eq!(model.dismiss(), Some(FocusOwner::Graph), "dismissing returns focus to the graph");
        assert!(model.current().is_none(), "dismissed menu is closed");
        assert_eq!(model.dismiss(), None, "dismissing a closed menu has no focus effect");
    }

    #[test]
    fn opening_on_a_node_without_a_menu_closes_the_old_one() {
        let run = sample_run();
        let at = point(px(1.0), px(2.0));
        let mut model = MenuModel::default();
        assert_eq!(model.open(Some(&run), Node::Module(0), at), FocusOwner::Menu, "a module opens a menu");
        assert_eq!(model.open(Some(&run), Node::Core, at), FocusOwner::Graph, "a target-less node returns focus to the graph");
        assert!(model.current().is_none(), "a target-less node leaves no stale menu");
        assert_eq!(model.open(None, Node::Unit(0), at), FocusOwner::Graph, "no run, no menu");
        assert!(model.current().is_none());
    }

    #[test]
    fn each_open_gets_a_fresh_menu_identity() {
        let run = sample_run();
        let at = point(px(1.0), px(2.0));
        let mut model = MenuModel::default();
        model.open(Some(&run), Node::Unit(0), at);
        let first = model.id();
        model.open(Some(&run), Node::Unit(1), at);
        assert_ne!(model.id(), first, "moving the menu to another target must not inherit the old selection");
    }

    #[test]
    fn activation_closes_the_menu_and_restores_graph_focus() {
        let run = sample_run();
        let mut model = MenuModel::default();
        model.open(Some(&run), Node::Unit(0), point(px(0.0), px(0.0)));
        assert!(model.current().is_some(), "the menu is open before activation");
        assert_eq!(model.activate(), FocusOwner::Graph, "activating an entry returns focus to the graph");
        assert!(model.current().is_none(), "activating an entry closes the menu");
    }

    #[test]
    fn captured_target_resolves_by_id_not_index() {
        let run = sample_run();
        let target = menu_target(&run, Node::Unit(0)).unwrap();
        let mut reordered = run.clone();
        reordered.units.swap(0, 1);
        let resolved = resolve_menu_target(&reordered, &target);
        assert!(resolved.is_some(), "same unit id still resolves");
        let (node, selection, text) = resolved.unwrap();
        assert_eq!(node, Node::Unit(1), "the captured unit id follows the reorder");
        assert_eq!(selection, Selection::Unit(1));
        assert_eq!(text, format!("{} — {}", run.units[0].id, run.units[0].title));
        let mut other = run.clone();
        other.session = "another-session".into();
        assert!(resolve_menu_target(&other, &target).is_none(), "a different session never resolves");
        let mut removed = run.clone();
        removed.units.remove(0);
        assert!(resolve_menu_target(&removed, &target).is_none(), "a removed unit never resolves");
        let module = menu_target(&run, Node::Module(0)).unwrap();
        assert_eq!(resolve_menu_target(&run, &module).map(|r| r.0), Some(Node::Module(0)));
    }
}
