//! A controlled set of individually focusable tabs. A gold indicator under the chosen tab slides
//! to each new choice, so the eye follows the change.
use super::{button::Button, toolbar::Toolbar};
use crate::desktop::components::tokens::{
    ButtonVariant, Radius, Tokens, TAB_INDICATOR_HEIGHT,
};
use crate::desktop::motion::{self, Driver, Slide};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, App, Bounds, ElementId, IntoElement, ParentElement, Pixels, RenderOnce,
    SharedString, Styled, Window,
};
use std::rc::Rc;

type Select = Rc<dyn Fn(usize, &mut Window, &mut App)>;
pub(super) fn variant(selected: bool) -> ButtonVariant {
    if selected {
        ButtonVariant::Secondary
    } else {
        ButtonVariant::Ghost
    }
}

#[derive(Default)]
pub(super) struct Layout {
    pub(super) slide: Slide,
    tabs: Vec<Option<Bounds<Pixels>>>,
    origin: Option<Bounds<Pixels>>,
}

impl Layout {
    /// Records where a tab or the whole bar was drawn; true when it moved.
    pub(super) fn record(&mut self, tab: Option<usize>, bounds: Bounds<Pixels>) -> bool {
        let slot = match tab {
            Some(index) => match self.tabs.get_mut(index) {
                Some(slot) => slot,
                None => return false,
            },
            None => &mut self.origin,
        };
        let moved = *slot != Some(bounds);
        *slot = Some(bounds);
        moved
    }

    /// Points the indicator at the selected tab once both it and the bar have been drawn.
    pub(super) fn aim(&mut self, count: usize, selected: usize, now: std::time::Instant, at_once: bool) {
        self.tabs.resize(count, None);
        if let (Some(origin), Some(Some(tab))) = (self.origin, self.tabs.get(selected)) {
            let left = (tab.origin.x - origin.origin.x).as_f32();
            self.slide.place(left, tab.size.width.as_f32(), now, at_once);
        }
    }
}
pub(super) fn selection(index: usize, item_count: usize) -> Option<usize> {
    (index < item_count).then_some(index)
}
struct Item {
    id: ElementId,
    label: SharedString,
}
#[derive(IntoElement)]
pub struct Tabs {
    pub(super) id: ElementId,
    tokens: Tokens,
    items: Vec<Item>,
    selected: usize,
    on_select: Option<Select>,
    pub(super) rounded: Radius,
}
impl Tabs {
    pub fn new(id: impl Into<ElementId>, tokens: &Tokens) -> Self {
        Self {
            id: id.into(),
            tokens: *tokens,
            items: Vec::new(),
            selected: 0,
            on_select: None,
            rounded: Radius::Md,
        }
    }
    /// Each item has its own stable identity and keyboard focus.
    pub fn item(mut self, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        self.items.push(Item {
            id: id.into(),
            label: label.into(),
        });
        self
    }
    pub fn selected(mut self, index: usize) -> Self {
        self.selected = index;
        self
    }
    pub fn selected_index(self, index: usize) -> Self {
        self.selected(index)
    }
    pub fn on_click(self, callback: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select(move |index, window, cx| callback(&index, window, cx))
    }
    pub fn on_select(mut self, callback: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_select = Some(Rc::new(callback));
        self
    }
    pub(super) fn item_button(&self, index: usize) -> Option<Button> {
        let selected_index = selection(index, self.items.len())?;
        let item = self.items.get(selected_index)?;
        let selected = index == self.selected;
        let mut button = Button::new(item.id.clone(), item.label.clone(), &self.tokens)
            .rounded(self.rounded)
            .toggled(selected)
            .variant(variant(selected));
        if let Some(callback) = self.on_select.clone() {
            button = button.on_click(move |_, window, cx| callback(selected_index, window, cx));
        }
        Some(button)
    }
    pub(super) fn rounded(mut self, radius: Radius) -> Self {
        self.rounded = radius;
        self
    }
}
fn recorder(
    layout: gpui_kit::Entity<Layout>,
    tab: Option<usize>,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            if layout.update(cx, |layout, _| layout.record(tab, bounds)) {
                window.request_animation_frame();
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

impl RenderOnce for Tabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.items.len();
        let layout = window.use_keyed_state((self.id.clone(), "slide"), cx, |_, _| Layout::default());
        let now = motion::now(cx);
        let at_once = motion::lands_at_once(cx);
        layout.update(cx, |layout, _| layout.aim(count, self.selected, now, at_once));
        let mut driver = Driver::new(cx.reduce_motion(), cx);
        driver.track(&layout.read(cx).slide);
        let pose = (self.selected < count)
            .then(|| layout.read(cx).slide.pose(driver.now(), driver.reduce()))
            .flatten();
        driver.finish(window);
        let mut toolbar = Toolbar::new(self.id.clone(), &self.tokens);
        for index in 0..count {
            toolbar = toolbar.child(
                div()
                    .relative()
                    .child(self.item_button(index).expect("item index is in range"))
                    .child(recorder(layout.clone(), Some(index))),
            );
        }
        div()
            .relative()
            .flex()
            .child(toolbar)
            .child(recorder(layout, None))
            .when_some(pose, |this, (left, width)| {
                this.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left(px(left))
                        .w(px(width))
                        .h(TAB_INDICATOR_HEIGHT)
                        .rounded_full()
                        .bg(self.tokens.gold),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn actual_buttons_keep_identity_selection_and_index() {
        for t in crate::desktop::theme::both() {
            for selected in [0, 1, 99, usize::MAX] {
                let tabs = Tabs::new("tabs", &t)
                    .item("first", "First")
                    .item("second", "Second")
                    .selected(selected)
                    .on_select(|_, _, _| {});
                assert_eq!(tabs.id, ElementId::from("tabs"));
                for (index, id) in ["first", "second"].into_iter().enumerate() {
                    let button = tabs.item_button(index).unwrap();
                    assert_eq!(button.id, ElementId::from(id));
                    assert_eq!(
                        button.variant,
                        if index == selected {
                            ButtonVariant::Secondary
                        } else {
                            ButtonVariant::Ghost
                        }
                    );
                    assert_eq!(button.toggled, Some(index == selected));
                    assert_eq!(selection(index, tabs.items.len()), Some(index));
                }
                assert!(tabs.item_button(2).is_none());
                assert_eq!(selection(usize::MAX, tabs.items.len()), None);
            }
        }
    }
}

#[cfg(test)]
mod wishes_api_tests {
    use super::*;
    #[test]
    fn selected_index_and_click_wire_items() {
        for t in crate::desktop::theme::both() {
            let tabs = Tabs::new("tabs", &t)
                .item("a", "A")
                .item("b", "B")
                .selected_index(1)
                .on_click(|_, _, _| {});
            assert!(tabs.on_select.is_some());
            assert_eq!(tabs.item_button(1).unwrap().toggled, Some(true));
            assert_eq!(tabs.item_button(0).unwrap().toggled, Some(false));
        }
    }
}
