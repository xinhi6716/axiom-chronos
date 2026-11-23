//! A token-coloured, keyboard-operable list row.
use super::button::Button;
use crate::desktop::components::tokens::{ButtonVariant, Radius, Tokens, ROW_LABEL_SHARE};
use gpui_kit::{
    div, App, ClickEvent, ElementId, FocusHandle, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window,
};

#[derive(IntoElement)]
pub struct ListRow {
    button: Button,
}

impl ListRow {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, tokens: &Tokens) -> Self {
        let mut button = Button::new(id, label, tokens)
            .variant(ButtonVariant::Ghost)
            .rounded(Radius::Md);
        button.label_share = Some(ROW_LABEL_SHARE);
        Self { button }
    }
    pub fn variant(mut self, variant: ButtonVariant) -> Self {
        self.button = self.button.variant(variant);
        self
    }
    pub fn track_focus(mut self, focus: &FocusHandle) -> Self {
        self.button = self.button.track_focus(focus);
        self
    }
    pub fn on_click(
        mut self,
        callback: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.button = self.button.on_click(callback);
        self
    }
    /// Append a cell to the row. The first cell takes the room left after the label and ends in an
    /// ellipsis; later cells keep their width.
    pub fn child(mut self, child: impl IntoElement) -> Self {
        let cell = if self.button.children.is_empty() {
            div().flex_1().min_w_0().truncate().child(child)
        } else {
            div().flex_none().child(child)
        };
        self.button = self.button.child(cell);
        self
    }
}
impl ListRow {
    pub(super) fn into_button(mut self) -> Button {
        if self.button.children.is_empty() {
            self.button = self.button.child(div().flex_1());
        }
        self.button
    }
}
impl RenderOnce for ListRow {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        self.into_button()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::components::tokens::button_colors;
    #[test]
    fn a_row_reads_left_to_right_even_without_cells() {
        let t = crate::desktop::theme::night();
        let button = ListRow::new("bare", "Only a label", &t).into_button();
        assert_eq!(button.children.len(), 1, "a filler takes the rest, so the label sits on the left, not centred");
        assert!(ROW_LABEL_SHARE > 0.0 && ROW_LABEL_SHARE < 1.0);
    }
    #[test]
    fn render_forwards_button_configuration() {
        for t in crate::desktop::theme::both() {
            let control = ListRow::new("control", "Label", &t)
                .variant(ButtonVariant::Danger)
                .child("detail");
            let button = control.into_button();
            assert_eq!(button.id, ElementId::from("control"));
            assert_eq!(button.rounded, Radius::Md);
            assert_eq!(button.children.len(), 1);
            assert_eq!(button.label_share, Some(ROW_LABEL_SHARE), "the label keeps its share and the cells start at its end");
            assert_eq!(
                button_colors(button.variant, &button.tokens).background,
                t.fail
            );
        }
    }
}
