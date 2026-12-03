use crate::popover::AnchorSlot;
use foundry_core::{
    agent::Settings,
    response::{Target, TransferKind},
    transcript::Row,
};
use foundry_ui::radius;
use foundry_ui::theme::*;
use gpui::{Role, SharedString, div, prelude::*, px};

pub(crate) enum Request {
    QuoteSelection {
        text: String,
    },
    EditLastTurn {
        turn: usize,
    },
    Draft {
        send: bool,
    },
    EditDraft {
        id: String,
        edit_id: String,
        text: String,
        finish: bool,
        cancel: bool,
    },
    SaveNote {
        turn: usize,
        text: String,
        selection: bool,
    },
    /// Save to Obsidian: its menu opens at `anchor`, the button.
    SaveObsidian {
        turn: usize,
        text: String,
        anchor: AnchorSlot,
    },
    Target {
        turn: usize,
        kind: TransferKind,
        anchor: AnchorSlot,
    },
}
#[derive(Clone)]
pub(crate) struct Transfer {
    pub kind: TransferKind,
    pub target: Target,
    pub from: String,
    pub turn: Vec<Row>,
    pub through: Vec<Row>,
    pub cwd: String,
    pub title: String,
    pub settings: Settings,
}
pub(crate) fn button(
    turn: usize,
    action: &'static str,
    label: impl Into<SharedString>,
    glyph: &'static str,
    active: bool,
) -> gpui::Stateful<gpui::Div> {
    foundry_ui::theme::keyboard_reachable(div().id((action, turn)), true)
        .role(Role::Button)
        .aria_label(label.into())
        .group("response-action")
        .flex_shrink_0()
        .size(px(22.))
        .p(px(4.))
        .rounded(px(radius::CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .text_color(content(if active { 0.7 } else { 0.4 }))
        .when(active, |d| d.bg(content(0.08)))
        .hover(|s| {
            s.bg(foundry_ui::fluid::hover(0.08))
                .text_color(content(0.7))
        })
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            icon(glyph, 14.)
                .text_color(content(if active { 0.7 } else { 0.4 }))
                .group_hover("response-action", |s| s.text_color(content(0.7))),
        )
}
