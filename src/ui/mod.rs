pub mod bubble_view;
pub mod panel_view;
pub mod region_picker;
pub mod setup_view;
pub mod text_input;

use crate::theme::ThemeColors;
use gpui::{div, px, IntoElement, ParentElement, Styled};

pub fn keycap(label: &str, c: ThemeColors) -> impl IntoElement {
    div()
        .px(px(6.0))
        .py(px(2.0))
        .rounded(px(5.0))
        .bg(c.keycap_bg)
        .border_1()
        .border_color(c.keycap_border)
        .text_size(px(10.5))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .text_color(c.text_secondary)
        .child(label.to_string())
}
