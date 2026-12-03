//! The vault page's layouts: the tree and search list beside the selected note, previewed or
//! edited.
use super::{
    OpenVaultLink,
    page::{Mode, ORPHANED, ObsidianPage, PageEvent},
    tree::{TreeRow, parent},
};
use crate::{
    controls::{Tooltip, page},
    panel_kit::spinner,
    popover::{Anchor, Popover, Side, menu_popover, popover},
};
use foundry_core::obsidian::{VaultIndex, cli::SearchHit};
use foundry_ui::{
    radius,
    theme::{content, icon},
};
use gpui::{
    AnyElement, Context, Div, Focusable, MouseButton, Role, SharedString, Stateful, Window, div,
    prelude::*, px, uniform_list,
};
use std::ops::Range;

/// Tree indentation per folder level.
const INDENT: f32 = 16.;
/// Matching lines shown under each full-text result.
const HIT_LINES: usize = 3;

/// An action that is enabled, or disabled with a tooltip saying what would enable it.
fn gated(control: Stateful<Div>, gate: Result<(), &'static str>) -> Stateful<Div> {
    match gate {
        Ok(()) => control,
        Err(hint) => control.tooltip(move |_, cx| cx.new(|_| Tooltip(hint.into())).into()),
    }
}

/// Inline danger text under a control.
fn failure(error: SharedString) -> Div {
    page::meta()
        .w_full()
        .text_color(foundry_ui::theme::danger())
        .child(error)
}

impl ObsidianPage {
    fn library(
        &self,
        narrow: bool,
        notice: Option<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let searching = self.searching(cx);
        let gate = self.cli_gate(false, cx);
        let full_text = self.actions.full_text && searching;
        let today_pending = self.actions.today_pending;
        div()
            .relative()
            .w(px(self.list_width))
            .when(narrow, |d| d.w_full())
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                page::toolbar()
                    .child(
                        page::search_frame(&self.query.focus_handle(cx))
                            .flex_1()
                            .child(icon("search", page::ICON_SIZE))
                            .child(div().flex_1().min_w_0().child(self.query.clone()))
                            .when(full_text && self.actions.search_pending, |d| {
                                d.child(spinner("obsidian-searching", page::ICON_SIZE))
                            }),
                    )
                    .child(
                        page::icon_action("obsidian-new", "New note", true)
                            .debug_selector(|| "obsidian-new".into())
                            .child(icon("plus", page::ICON_SIZE))
                            .on_click(cx.listener(|this, _, _, cx| this.new_note(cx))),
                    )
                    .child(
                        page::hinted_icon_action(
                            "obsidian-today",
                            "Today",
                            gate.is_ok() && !today_pending,
                            gate.err().unwrap_or("Open today's daily note"),
                        )
                        .debug_selector(|| "obsidian-today".into())
                        .child(if today_pending {
                            spinner("obsidian-today-pending", page::ICON_SIZE)
                        } else {
                            icon("clock", page::ICON_SIZE).into_any_element()
                        })
                        .when(gate.is_ok(), |d| {
                            d.on_click(cx.listener(|this, _, _, cx| this.open_today(cx)))
                        }),
                    )
                    .child(
                        page::hinted_icon_action(
                            "obsidian-append",
                            "Append to today",
                            gate.is_ok(),
                            gate.err().unwrap_or("Append to today's daily note"),
                        )
                        .debug_selector(|| "obsidian-append".into())
                        .aria_expanded(self.actions.append_open)
                        .child(self.actions.append_anchor.probe())
                        .child(icon("comment-add", page::ICON_SIZE))
                        .when(
                            gate.is_ok() || self.actions.append_open,
                            |d| {
                                d.on_click(
                                    cx.listener(|this, _, window, cx| {
                                        this.toggle_append(window, cx)
                                    }),
                                )
                            },
                        ),
                    ),
            )
            .child(self.search_modes(gate, cx))
            .child(
                // A vault can hold thousands of notes in one folder, so only the rows in view
                // are built and laid out each frame. `uniform_list` carries no role; this frame
                // does.
                div()
                    .id("obsidian-tree")
                    .debug_selector(|| "obsidian-tree".into())
                    .role(Role::Tree)
                    .aria_label("Vault notes")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .when_some(notice, |d, notice| {
                        d.child(page::meta().px(px(12.)).pt(px(8.)).child(notice))
                    })
                    .when_some(self.create_error.clone(), |d, error| {
                        d.child(page::meta().px(px(12.)).pt(px(8.)).child(error))
                    })
                    .when_some(self.actions.today_error.clone(), |d, error| {
                        d.child(failure(error).px(px(12.)).pt(px(8.)))
                    })
                    .map(|d| {
                        if full_text {
                            d.child(self.hits(cx))
                        } else if self.rows.is_empty() {
                            d.child(page::meta().p(px(12.)).child(if searching {
                                "No matching notes"
                            } else {
                                "No notes in this vault yet."
                            }))
                        } else {
                            d.child(
                                uniform_list(
                                    "obsidian-tree-rows",
                                    self.rows.len(),
                                    cx.processor(|this, range: Range<usize>, _, cx| {
                                        let searching = this.searching(cx);
                                        range
                                            .filter(|&ix| ix < this.rows.len())
                                            .map(|ix| this.tree_row(ix, searching, cx))
                                            .collect::<Vec<_>>()
                                    }),
                                )
                                .track_scroll(&self.list_scroll)
                                .flex_1()
                                .min_h_0()
                                .p(px(4.)),
                            )
                        }
                    }),
            )
            .when(!narrow, |d| {
                d.child(
                    page::detail_resize_handle(
                        "resize-obsidian-list",
                        "Resize vault list",
                        self.resize.is_some(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                            if event.click_count == 2 {
                                this.list_width = page::LIST_WIDTH;
                            } else {
                                this.resize = Some((event.position.x.as_f32(), this.list_width));
                            }
                            cx.notify();
                        }),
                    ),
                )
            })
            .into_any_element()
    }

    fn searching(&self, cx: &gpui::App) -> bool {
        !self.query.read(cx).content.trim().is_empty()
    }

    /// The search field matches titles, or asks Obsidian for notes by their text.
    fn search_modes(
        &self,
        gate: Result<(), &'static str>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let full_text = self.actions.full_text;
        page::toolbar()
            .id("obsidian-search-modes")
            .role(Role::TabList)
            .aria_label("Search by")
            .child(
                page::tab("obsidian-search-titles", "Titles", !full_text)
                    .debug_selector(|| "obsidian-search-titles".into())
                    .child("Titles")
                    .on_click(cx.listener(|this, _, _, cx| this.set_full_text(false, cx))),
            )
            .child(gated(
                page::tab("obsidian-search-notes", "Search in notes", full_text)
                    .debug_selector(|| "obsidian-search-notes".into())
                    .aria_disabled(gate.is_err())
                    .child("Search in notes")
                    .when(gate.is_err(), |d| d.opacity(0.4))
                    .when(gate.is_ok(), |d| {
                        d.on_click(cx.listener(|this, _, _, cx| this.set_full_text(true, cx)))
                    }),
                gate,
            ))
    }

    /// Full-text results: each note's path over its first matching lines.
    fn hits(&self, cx: &mut Context<Self>) -> AnyElement {
        let empty = |text: SharedString| page::meta().p(px(12.)).child(text).into_any_element();
        match &self.actions.hits {
            None => empty("Searching notes…".into()),
            Some(Err(error)) => failure(error.clone().into()).p(px(12.)).into_any_element(),
            Some(Ok(hits)) if hits.is_empty() => empty("No matching notes".into()),
            Some(Ok(hits)) => div()
                .id("obsidian-hits")
                .debug_selector(|| "obsidian-hits".into())
                .role(Role::List)
                .aria_label("Notes matching the text")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .p(px(4.))
                .flex()
                .flex_col()
                .children(
                    hits.iter()
                        .enumerate()
                        .map(|(ix, hit)| self.hit_row(ix, hit, cx)),
                )
                .into_any_element(),
        }
    }

    fn hit_row(&self, ix: usize, hit: &SearchHit, cx: &mut Context<Self>) -> AnyElement {
        let selected = self.selected.as_deref() == Some(hit.path.as_str());
        let target = hit.path.clone();
        let selector = format!("obsidian-hit-{}", hit.path);
        page::row(("obsidian-hit", ix), hit.path.clone(), selected)
            .debug_selector(move || selector)
            .role(Role::ListItem)
            .aria_selected(selected)
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(2.))
            .child(
                page::label()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .child(hit.path.clone()),
            )
            .children(hit.lines.iter().take(HIT_LINES).map(|(_, text)| {
                page::meta()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .child(text.trim().to_owned())
            }))
            .on_click(cx.listener(move |this, _, window, cx| this.select(&target, window, cx)))
            .into_any_element()
    }

    fn tree_row(&self, ix: usize, searching: bool, cx: &mut Context<Self>) -> AnyElement {
        match &self.rows[ix] {
            TreeRow::Folder {
                path,
                name,
                depth,
                open,
            } => {
                let open_path = path.clone();
                // With no note selected, the folder row last picked is where New note goes.
                let target =
                    self.selected.is_none() && self.folder.as_deref() == Some(path.as_str());
                tree_item(ix, name, *depth, target)
                    .debug_selector(|| format!("obsidian-row-{path}"))
                    .aria_expanded(*open)
                    .aria_selected(target)
                    .child(
                        indent(*depth)
                            .child(icon(
                                if *open {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                },
                                page::ICON_SIZE,
                            ))
                            .child(page::label().min_w_0().truncate().child(name.clone())),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_folder(&open_path, cx)))
                    .into_any_element()
            }
            TreeRow::Note {
                relative,
                name,
                depth,
                detail,
            } => {
                let selected = self.selected.as_deref() == Some(relative.as_str());
                let target = relative.clone();
                tree_item(ix, name, *depth, selected)
                    .debug_selector(|| format!("obsidian-row-{relative}"))
                    .aria_selected(selected)
                    .child(
                        indent(*depth)
                            // In the tree, a note's name lines up with its sibling folders'
                            // names after their chevrons.
                            .when(!searching, |d| {
                                d.child(div().size(px(page::ICON_SIZE)).flex_shrink_0())
                            })
                            .child(
                                page::label()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(name.clone()),
                            )
                            .when_some(detail.clone(), |d, folder| {
                                d.child(
                                    page::meta()
                                        .flex_shrink_0()
                                        .max_w(gpui::relative(0.5))
                                        .truncate()
                                        .child(folder),
                                )
                            }),
                    )
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.select(&target, window, cx)),
                    )
                    .into_any_element()
            }
        }
    }

    fn detail(
        &self,
        relative: &str,
        index: &VaultIndex,
        narrow: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = index
            .note(relative)
            .map_or_else(|| relative.to_owned(), |note| note.name.clone());
        let actions = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                page::action("obsidian-open", "Open in Obsidian", true)
                    .debug_selector(|| "obsidian-open".into())
                    .child(icon("external-link", page::ICON_SIZE))
                    .child("Open in Obsidian")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(uri) = this.open_target(cx) {
                            cx.open_url(&uri);
                        }
                    })),
            )
            .children(self.relocate_actions(relative, cx));
        // The editor scrolls its own text, so Edit fills the pane instead of scrolling it.
        let editor = self.editor.clone().filter(|_| self.mode == Mode::Edit);
        let editing = editor.is_some();
        let orphaned = editing && self.orphaned(cx);
        div()
            .id("obsidian-detail")
            .debug_selector(|| "obsidian-detail".into())
            .flex_1()
            .min_w_0()
            .min_h_0()
            .when(editing, |d| d.flex().flex_col())
            .when(!editing, |d| {
                d.overflow_y_scroll().track_scroll(&self.detail_scroll)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .gap(px(16.))
                    .w_full()
                    .max_w(px(page::DETAIL_MAX))
                    .mx_auto()
                    .p(page::detail_padding(narrow))
                    .when(editing, |d| d.flex_1().min_h_0())
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .items_baseline()
                                    .gap_x_2()
                                    .child(page::title().min_w_0().child(name))
                                    .when_some(parent(relative), |d, folder| {
                                        d.child(
                                            page::meta()
                                                .min_w_0()
                                                .truncate()
                                                .child(SharedString::from(folder.to_owned())),
                                        )
                                    }),
                            )
                            .child(actions),
                    )
                    .child(self.detail_tabs(cx))
                    .when(orphaned, |d| d.child(self.orphan_banner(cx)))
                    .child(match editor {
                        Some(editor) => div()
                            .debug_selector(|| "obsidian-note-editor".into())
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::CONTROL))
                            .border_1()
                            .border_color(page::divider())
                            .child(editor)
                            .into_any_element(),
                        None => self.preview(),
                    }),
            )
            .into_any_element()
    }

    /// Rename and Move go through Obsidian, which rewrites the links to the note. Rename opens
    /// a field on the note's name in place of its button; Move opens a menu of folders.
    fn relocate_actions(&self, relative: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let gate = self.relocate_gate(cx);
        let idle = self.actions.relocating.is_none();
        let running = self.actions.relocating.as_deref() == Some(relative);
        let field = self
            .actions
            .rename
            .as_ref()
            .filter(|(note, ..)| note == relative)
            .map(|(_, field, _)| field.clone());
        let renaming = field.is_some();
        let rename = match field {
            Some(field) => page::field_frame()
                .id("obsidian-rename-field")
                .debug_selector(|| "obsidian-rename-field".into())
                .w(px(220.))
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        this.cancel_rename(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .on_action(
                    cx.listener(|this, _: &foundry_ui::actions::DismissMenu, window, cx| {
                        this.cancel_rename(window, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(icon("pencil-edit-02", page::ICON_SIZE))
                .child(div().flex_1().min_w_0().child(field))
                .when(running, |d| {
                    d.child(spinner("obsidian-renaming", page::ICON_SIZE))
                })
                .into_any_element(),
            None => gated(
                page::action("obsidian-rename", "Rename", gate.is_ok() && idle)
                    .debug_selector(|| "obsidian-rename".into())
                    .child(icon("pencil-edit-02", page::ICON_SIZE))
                    .child("Rename")
                    .when(gate.is_ok() && idle, |d| {
                        d.on_click(cx.listener(|this, _, window, cx| this.start_rename(window, cx)))
                    }),
                gate,
            )
            .into_any_element(),
        };
        let moving = running && !renaming;
        let move_note = gated(
            page::action("obsidian-move", "Move", gate.is_ok() && idle)
                .debug_selector(|| "obsidian-move".into())
                .aria_expanded(self.actions.move_menu.is_some())
                .child(self.actions.move_anchor.probe())
                .child(if moving {
                    spinner("obsidian-moving", page::ICON_SIZE)
                } else {
                    icon("folder", page::ICON_SIZE).into_any_element()
                })
                .child("Move")
                .when(gate.is_ok() && idle, |d| {
                    d.on_click(cx.listener(|this, _, window, cx| this.open_move_menu(window, cx)))
                }),
            gate,
        )
        .into_any_element();
        let error = self
            .actions
            .relocate_error
            .as_ref()
            .filter(|(note, _)| note == relative)
            .map(|(_, error)| failure(error.clone()).into_any_element());
        [rename, move_note].into_iter().chain(error).collect()
    }

    /// Append to today: one field; Enter adds its text to today's daily note.
    fn append_popover(&self, cx: &mut Context<Self>) -> Option<Popover> {
        let append = self
            .actions
            .append
            .as_ref()
            .filter(|_| self.actions.append_open)?;
        let page = cx.entity().downgrade();
        Some(
            popover(
                "obsidian-append-popover",
                Anchor::Slot(self.actions.append_anchor.clone()),
            )
            .side(Side::Bottom)
            .width(300.)
            .padding(8.)
            .on_dismiss(move |window, cx| {
                let _ = page.update(cx, |this, cx| this.close_append(window, cx));
            })
            .child(
                div()
                    .id("obsidian-append-today")
                    .debug_selector(|| "obsidian-append-today".into())
                    .role(Role::Dialog)
                    .aria_label("Append to today's note")
                    .flex()
                    .flex_col()
                    .gap_2()
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape" {
                            this.close_append(window, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .on_action(cx.listener(
                        |this, _: &foundry_ui::actions::DismissMenu, window, cx| {
                            this.close_append(window, cx);
                            cx.stop_propagation();
                        },
                    ))
                    .child(
                        page::field_frame()
                            .child(div().flex_1().min_w_0().child(append.input.clone()))
                            .map(|d| {
                                if append.pending {
                                    d.child(spinner("obsidian-appending", page::ICON_SIZE))
                                } else if append.added {
                                    d.child(
                                        icon("check", page::ICON_SIZE)
                                            .text_color(foundry_ui::theme::success()),
                                    )
                                } else {
                                    d
                                }
                            }),
                    )
                    .when_some(append.error.clone(), |d, error| d.child(failure(error))),
            ),
        )
    }

    /// The draft's note is gone: say so, and offer the only two ways out.
    fn orphan_banner(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.saving_copy;
        div()
            .id("obsidian-orphan")
            .debug_selector(|| "obsidian-orphan".into())
            .role(Role::Alert)
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .text_size(px(12.))
            .text_color(foundry_ui::theme::warning())
            .child(div().flex_1().min_w(px(200.)).child(ORPHANED))
            .child(
                page::secondary("obsidian-save-new", "Save as new note", false, busy)
                    .debug_selector(|| "obsidian-save-new".into())
                    .child("Save as new note")
                    .on_click(cx.listener(|this, _, _, cx| this.save_orphan(cx))),
            )
            .child(
                page::secondary("obsidian-discard", "Discard edits", true, busy)
                    .debug_selector(|| "obsidian-discard".into())
                    .child("Discard edits")
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.saving_copy {
                            this.discard_orphan(cx);
                        }
                    })),
            )
            .when_some(self.orphan_error.clone(), |d, error| {
                d.child(
                    div()
                        .w_full()
                        .text_color(foundry_ui::theme::danger())
                        .child(error),
                )
            })
    }

    fn detail_tabs(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("obsidian-sections")
            .role(Role::TabList)
            .aria_label("Note sections")
            .h(px(page::TOOLBAR_HEIGHT))
            .flex()
            .items_center()
            .gap_1()
            .border_b_1()
            .border_color(page::divider())
            .child(
                page::tab("obsidian-preview", "Preview", self.mode == Mode::Preview)
                    .debug_selector(|| "obsidian-preview".into())
                    .child("Preview")
                    .on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::Preview, cx))),
            )
            .child(
                page::tab("obsidian-edit", "Edit", self.mode == Mode::Edit)
                    .debug_selector(|| "obsidian-edit".into())
                    .child("Edit")
                    .on_click(cx.listener(|this, _, _, cx| this.set_mode(Mode::Edit, cx))),
            )
    }

    fn preview(&self) -> AnyElement {
        if let Some(problem) = &self.unpreviewable {
            return page::empty(
                icon("note", 24.),
                problem.title.clone(),
                problem.detail.clone(),
            )
            .into_any_element();
        }
        div()
            .debug_selector(|| "obsidian-note-preview".into())
            .min_w_0()
            .children(self.document.clone())
            .into_any_element()
    }

    fn back_to_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_list = true;
        window.focus(&self.query.focus_handle(cx), cx);
        cx.notify();
    }
}

/// A one-line tree row of the 28 px control height. Every row has exactly this height, which
/// `uniform_list` relies on.
fn tree_item(ix: usize, name: &str, depth: usize, selected: bool) -> gpui::Stateful<Div> {
    page::row(("obsidian-row", ix), name.to_owned(), selected)
        .role(Role::TreeItem)
        .aria_level(depth + 1)
        .w_full()
        .h(px(page::CONTROL_HEIGHT))
        .py_0()
        .flex()
        .items_center()
}

fn indent(depth: usize) -> Div {
    div()
        .ml(px(INDENT * depth as f32))
        .min_w_0()
        .flex()
        .items_center()
        .gap_1p5()
}

impl Render for ObsidianPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.settle_focus(window, cx);
        let narrow = self.is_narrow(window);
        let (configured, index, error) = {
            let vault = self.vault.read(cx);
            (
                vault.root().is_some(),
                vault.index(),
                vault
                    .error()
                    .map(|error| SharedString::from(error.to_owned())),
            )
        };
        let show_list = !narrow || self.show_list || self.selected.is_none();
        let show_detail = index.is_some() && (!narrow || !show_list);
        let body = match index {
            _ if !configured => page::empty(
                icon("note", 24.),
                "Choose a vault in Settings → Obsidian",
                "",
            )
            .into_any_element(),
            None => match error {
                Some(error) => page::empty(icon("alert-circle", 24.), "Vault unavailable", error),
                None => page::empty(icon("note", 24.), "Reading the vault…", ""),
            }
            .into_any_element(),
            Some(index) => {
                // The index is kept beside a truncation or watch notice; the list carries it.
                let list = show_list.then(|| self.library(narrow, error, cx));
                let detail = show_detail.then(|| match self.selected.clone() {
                    Some(relative) => self.detail(&relative, &index, narrow, cx),
                    None => page::empty(
                        icon("note", 24.),
                        "Select a note",
                        "Choose a note from the vault, or search by title.",
                    )
                    .flex_1()
                    .into_any_element(),
                });
                div()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .flex()
                    .children(list)
                    .children(
                        detail.map(|detail| page::detail_pane(!narrow && show_list).child(detail)),
                    )
                    .into_any_element()
            }
        };
        let move_menu = self.actions.move_menu.as_ref().map(|(menu, _)| {
            menu_popover(menu, Anchor::Slot(self.actions.move_anchor.clone()), cx)
        });
        let append = self.append_popover(cx);
        div()
            .id("obsidian-page")
            .debug_selector(|| "obsidian-page".into())
            .role(Role::Region)
            .aria_label("Obsidian")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_color(content(1.))
            .on_action(cx.listener(|this, link: &OpenVaultLink, window, cx| {
                this.select(&link.0, window, cx)
            }))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                if this.is_narrow(window) && !this.show_list && this.selected.is_some() {
                    this.back_to_list(window, cx);
                } else {
                    cx.emit(PageEvent::Close);
                }
                cx.stop_propagation();
            }))
            .on_mouse_move(
                cx.listener(|this, event: &gpui::MouseMoveEvent, window, cx| {
                    if let Some((start, width)) = this.resize {
                        this.list_width = (width + event.position.x.as_f32() - start).clamp(
                            page::LIST_MIN,
                            page::LIST_MAX
                                .min(this.available_width(window) * 0.5)
                                .max(page::LIST_MIN),
                        );
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.resize = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, _| this.resize = None),
            )
            .when(narrow && show_detail, |d| {
                d.child(
                    page::toolbar().child(
                        page::action("obsidian-back", "Back to vault", true)
                            .debug_selector(|| "obsidian-back".into())
                            .child(icon("chevron-left", page::ICON_SIZE))
                            .child("Vault")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.back_to_list(window, cx)),
                            ),
                    ),
                )
            })
            .child(body)
            .children(move_menu)
            .children(append)
    }
}
