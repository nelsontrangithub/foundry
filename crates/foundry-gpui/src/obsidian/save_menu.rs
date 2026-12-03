//! Save to Obsidian: the menu a reply's button opens, the vault note picker it leads to, and
//! the append that saves the reply.
use super::vault::action_gate;
use crate::{
    input,
    popover::{Anchor, AnchorSlot, Menu, MenuAction, Popover, Side, menu_popover, popover},
};
use foundry_core::obsidian::{VaultIndex, VaultNote, append_to_note, saved_block};
use foundry_ui::{
    radius,
    theme::{content, icon},
};
use gpui::{
    AnyElement, App, Context, CursorStyle, Entity, EventEmitter, FocusHandle, Focusable, Role,
    ScrollHandle, Subscription, Task, Window, div, prelude::*, px,
};
use std::{path::Path, sync::Arc};

/// The menu row that opens the note picker.
pub(crate) const CHOOSE_NOTE: &str = "obsidian-choose-note";
/// The menu row that appends the reply to today's daily note through Obsidian.
pub(crate) const DAILY_NOTE: &str = "obsidian-daily-note";
/// How many ranked notes the picker lists.
const ROWS: usize = 50;

/// Append `reply` and its source line to the note at `relative`. The title is put on one line
/// first, so a line break in a conversation title cannot split the source line.
pub(crate) fn save_reply(
    root: &Path,
    relative: &str,
    reply: &str,
    title: &str,
    at: chrono::DateTime<chrono::Local>,
) -> Result<(), String> {
    append_to_note(root, relative, &reply_block(reply, title, at))
}

/// Append `reply` and its source line to today's daily note through Obsidian's command line
/// tool, off the UI thread. Obsidian creates the note when it is missing.
pub(crate) fn save_reply_to_today(
    reply: &str,
    title: &str,
    at: chrono::DateTime<chrono::Local>,
    cx: &mut App,
) -> Task<Result<(), String>> {
    let block = reply_block(reply, title, at);
    super::vault(cx).update(cx, |vault, cx| {
        vault.run_cli(move |cli| cli.daily_append(&block), cx)
    })
}

fn reply_block(reply: &str, title: &str, at: chrono::DateTime<chrono::Local>) -> String {
    let title = title.replace(['\r', '\n'], " ");
    saved_block(reply, &title, at)
}

/// What Save to Obsidian shows at its button: first where to save, then which note.
pub(crate) enum SaveMenu {
    Destinations(Entity<Menu>),
    Notes(Entity<VaultNotePicker>),
}

impl SaveMenu {
    /// "Today's daily note", which needs Obsidian's command line tool and says what is
    /// missing without it, and "Choose note…".
    pub(crate) fn destinations(window: &mut Window, cx: &mut App) -> Entity<Menu> {
        let vault = super::vault(cx);
        let gate = {
            let vault = vault.read(cx);
            action_gate(vault.cli(), vault.links_safe(), false)
        };
        let daily = MenuAction::new(DAILY_NOTE, "Today's daily note");
        let daily = match gate {
            Ok(()) => daily,
            Err(hint) => daily.description(hint).disabled(true),
        };
        let items = vec![
            daily.into(),
            MenuAction::new(CHOOSE_NOTE, "Choose note…").into(),
        ];
        cx.new(|cx| {
            Menu::new("Save to Obsidian", items, window, cx)
                .width(260.)
                .select_value(CHOOSE_NOTE)
        })
    }

    /// The open surface, above the button like the transfer menus.
    pub(crate) fn popover(&self, anchor: AnchorSlot, cx: &App) -> Popover {
        let anchor = Anchor::Slot(anchor);
        match self {
            Self::Destinations(menu) => menu_popover(menu, anchor, cx).side(Side::Top),
            Self::Notes(picker) => {
                let weak = picker.downgrade();
                popover(
                    ("obsidian-note-picker", picker.entity_id().as_u64() as usize),
                    anchor,
                )
                .side(Side::Top)
                .width(320.)
                .height(320.)
                .on_dismiss(move |_, cx| {
                    let _ = weak.update(cx, |_, cx| cx.emit(NotePickerEvent::PickerDismissed));
                })
                .child(picker.clone())
            }
        }
    }
}

pub(crate) enum NotePickerEvent {
    /// The picked note's vault-relative path.
    NotePicked(String),
    PickerDismissed,
}

/// A search field over the vault's notes, ranked by title. Arrows and Enter in the field move
/// and pick in the list, as in the project picker.
pub(crate) struct VaultNotePicker {
    index: Arc<VaultIndex>,
    search: Entity<input::Input>,
    /// The ranked matches for the query, rebuilt when it changes, never per frame.
    pub(super) rows: Vec<VaultNote>,
    active: usize,
    scroll: ScrollHandle,
    _changed: Subscription,
}

impl EventEmitter<NotePickerEvent> for VaultNotePicker {}

impl VaultNotePicker {
    pub(crate) fn new(index: Arc<VaultIndex>, cx: &mut Context<Self>) -> Self {
        let search =
            cx.new(|cx| input::Input::field("Search notes", "Search notes…", content(0.35), cx));
        let changed = cx.subscribe(&search, |this, search, _: &input::Changed, cx| {
            this.rows = ranked(&this.index, &search.read(cx).content);
            this.active = 0;
            this.scroll.scroll_to_item(0);
            cx.notify();
        });
        Self {
            rows: ranked(&index, ""),
            index,
            search,
            active: 0,
            scroll: ScrollHandle::new(),
            _changed: changed,
        }
    }

    pub(crate) fn search_focus(&self, cx: &App) -> FocusHandle {
        self.search.focus_handle(cx)
    }

    fn step(&mut self, direction: isize, cx: &mut Context<Self>) {
        let count = self.rows.len();
        if count > 0 {
            self.active = (self.active as isize + direction).clamp(0, count as isize - 1) as usize;
            self.scroll.scroll_to_item(self.active);
            cx.notify();
        }
    }

    fn pick(&mut self, ix: usize, cx: &mut Context<Self>) {
        if let Some(note) = self.rows.get(ix) {
            cx.emit(NotePickerEvent::NotePicked(note.relative.clone()));
        }
    }
}

fn ranked(index: &VaultIndex, query: &str) -> Vec<VaultNote> {
    index.search(query, ROWS).into_iter().cloned().collect()
}

impl Render for VaultNotePicker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.search.focus_handle(cx).is_focused(window);
        let rows: Vec<AnyElement> = self
            .rows
            .iter()
            .enumerate()
            .map(|(ix, note)| {
                let active = self.active == ix;
                let folder = note
                    .relative
                    .rsplit_once('/')
                    .map(|(folder, _)| folder.to_owned())
                    .unwrap_or_default();
                div()
                    .id(("vault-note-option", ix))
                    .role(Role::ListBoxOption)
                    .aria_label(note.name.clone())
                    .aria_description(note.relative.clone())
                    .aria_selected(active)
                    .cursor(CursorStyle::Arrow)
                    .flex_shrink_0()
                    .h(px(36.))
                    .px(px(10.))
                    .gap(px(10.))
                    .rounded(px(radius::CONTAINER))
                    .flex()
                    .items_center()
                    .text_color(content(if active { 1. } else { 0.75 }))
                    .when(active, |d| d.bg(content(0.1)))
                    .when(!active, |d| {
                        d.hover(|s| s.bg(foundry_ui::fluid::hover(0.05)).text_color(content(1.)))
                    })
                    .child(icon("note", 14.).text_color(content(0.6)))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(note.name.clone()),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .max_w(px(112.))
                            .truncate()
                            .font_family(foundry_ui::fonts::MONO)
                            .text_size(px(11.))
                            .text_color(content(0.4))
                            .child(folder),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if *hovered {
                            this.active = ix;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick(ix, cx)))
                    .into_any()
            })
            .collect();
        let empty = rows.is_empty();
        div()
            .id("vault-note-picker")
            .role(Role::Dialog)
            .aria_label("Choose note")
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .capture_action(cx.listener(|this, _: &input::Up, _, cx| {
                this.step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Down, _, cx| {
                this.step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &input::Submit, _, cx| {
                this.pick(this.active, cx);
                cx.stop_propagation();
            }))
            // Escape closes the picker only; the window's own Escape must not see it.
            .on_action(
                cx.listener(|_, _: &foundry_ui::actions::DismissMenu, _, cx| {
                    cx.emit(NotePickerEvent::PickerDismissed)
                }),
            )
            .on_key_down(cx.listener(|_, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" {
                    cx.emit(NotePickerEvent::PickerDismissed);
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .h(px(44.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px_3()
                    .border_b_1()
                    .border_color(content(0.07))
                    .text_color(content(1.))
                    .child(icon("search", 16.).text_color(content(if focused {
                        0.7
                    } else {
                        0.45
                    })))
                    .child(div().flex_1().min_w_0().child(self.search.clone())),
            )
            .child(
                div()
                    .id("vault-note-list")
                    .role(Role::ListBox)
                    .aria_label("Notes")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .p(px(6.))
                    .flex()
                    .flex_col()
                    .when(empty, |d| {
                        d.child(
                            div()
                                .px(px(10.))
                                .py(px(20.))
                                .flex()
                                .justify_center()
                                .text_size(px(12.))
                                .text_color(content(0.45))
                                .child("No notes found"),
                        )
                    })
                    .children(rows),
            )
    }
}
