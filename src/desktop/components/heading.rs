use crate::desktop::{ornament, theme::{self, Density, Tokens, TypeSize}};
use gpui_kit::{div, Div, ParentElement, Styled};

fn text(text: &str) -> String {
    ornament::tracked(&ornament::section_caps(text))
}

pub fn section_heading(tokens: &Tokens, label: &str) -> Div {
    div().flex().flex_col().text_color(tokens.gold)
        .text_size(theme::font(Density::default(), TypeSize::Caption)).child(text(label))
}

#[cfg(test)]
pub(super) fn heading_text(label: &str) -> Result<String, &'static str> {
    Ok(text(label))
}
