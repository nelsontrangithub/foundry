//! A project's identity in lists, menus and pickers.
use foundry_core::project_appearance::project_color;
use foundry_ui::theme::icon;
use gpui::{AnyElement, prelude::*, rgb};

pub(crate) fn project_icon(project: &str, side: f32) -> AnyElement {
    icon("folder", side)
        .text_color(rgb(project_color(project)))
        .flex_shrink_0()
        .into_any_element()
}
