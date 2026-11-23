use crate::desktop::{ornament, theme::{self, Density, Tokens, TypeSize}};
use gpui_kit::{div, Div, FontWeight, ParentElement, Styled};
use gpui_kit::base::TestTextExt as _;

fn text(text: &str) -> String {
    ornament::tracked_latin(&ornament::section_caps(text))
}

/// The observed text keeps the words as a reader meets them; only the painting is tracked.
fn read_text(text: &str) -> String {
    ornament::tracked(&ornament::section_caps(text))
}

pub fn section_heading(tokens: &Tokens, label: &str) -> Div {
    div().flex().flex_col().text_color(tokens.text).font_weight(FontWeight::SEMIBOLD)
        .text_size(theme::font(Density::default(), TypeSize::Caption)).child(text(label).test_text(read_text(label)))
}

#[cfg(test)]
pub(super) fn heading_text(label: &str) -> String {
    text(label)
}
