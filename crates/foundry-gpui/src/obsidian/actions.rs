//! The vault page's actions through Obsidian's command line tool: full-text search, Today,
//! Append to today, Rename and Move. Every call runs off the UI thread through
//! `Vault::run_cli`, which the tool's own deadline bounds; its control shows it pending, and
//! its result is dropped when it lands for a vault folder that is no longer configured.
use super::{
    page::{Mode, ObsidianPage},
    tree::parent,
    vault::action_gate,
};
use crate::{
    controls::page,
    input::{self, Input},
    popover::{AnchorSlot, Menu, MenuAction, MenuEvent},
};
use foundry_core::obsidian::cli::{Cli, SearchHit};
use gpui::{App, AppContext, Context, Entity, Focusable, SharedString, Subscription, Task, Window};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

pub(super) const DIRTY_HINT: &str =
    "Save or discard your edits before renaming or moving this note.";
/// Typing pauses this long before the query goes to Obsidian.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(300);
/// The most notes one full-text search returns.
const SEARCH_LIMIT: usize = 50;
/// Move menu ids carry the folder after this prefix; the vault root is the empty folder.
const FOLDER: &str = "folder:";

/// The page's state for calls through the command line tool, all for one vault folder.
#[derive(Default)]
pub(super) struct Actions {
    /// The vault folder this state belongs to; another folder starts it afresh.
    root: Option<PathBuf>,
    /// The search field asks Obsidian for notes by their text instead of matching titles.
    pub(super) full_text: bool,
    /// Latest query wins: an answer publishes only while this still matches its query's.
    pub(super) search_generation: u64,
    /// The latest query's pause and call. Replacing it drops an earlier query's.
    search: Option<Task<()>>,
    pub(super) search_pending: bool,
    /// The latest answered query's notes, or why the search failed.
    pub(super) hits: Option<Result<Vec<SearchHit>, String>>,
    pub(super) today_pending: bool,
    /// Why the last Today failed, or an Append to today that ended with its popover closed.
    pub(super) today_error: Option<SharedString>,
    /// Append to today's field and its last outcome, kept while the popover is closed, so
    /// reopening it shows an append still running or how it ended.
    pub(super) append: Option<Append>,
    pub(super) append_open: bool,
    pub(super) append_anchor: AnchorSlot,
    /// The open Rename field: the note it renames, the field, and its Enter subscription.
    pub(super) rename: Option<(String, Entity<Input>, Subscription)>,
    /// The note a Rename or Move is running for; one runs at a time.
    pub(super) relocating: Option<String>,
    /// The note whose last Rename or Move failed, and why.
    pub(super) relocate_error: Option<(String, SharedString)>,
    pub(super) move_menu: Option<(Entity<Menu>, Subscription)>,
    pub(super) move_anchor: AnchorSlot,
    /// A field closed without a window at hand, kept until the next frame checks whether it
    /// held the keyboard.
    pub(super) dropped_field: Option<Entity<Input>>,
}

impl Actions {
    pub(super) fn new(root: Option<PathBuf>) -> Self {
        Self {
            root,
            ..Self::default()
        }
    }
}

pub(super) struct Append {
    pub(super) input: Entity<Input>,
    pub(super) pending: bool,
    /// The last append landed and nothing was typed since.
    pub(super) added: bool,
    pub(super) error: Option<SharedString>,
    _events: [Subscription; 2],
}

/// The stem a typed name asks for: `None` when it leaves the note as it is, or why it cannot
/// name a note. A trailing `.md` is dropped: the note keeps its own extension, which the
/// rename sends with the stem.
pub(super) fn new_stem(typed: &str, current: &str) -> Result<Option<String>, &'static str> {
    let name = typed.trim();
    let stem = name
        .len()
        .checked_sub(3)
        .filter(|&at| {
            name.get(at..)
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".md"))
        })
        .map_or(name, |at| &name[..at])
        .trim_end();
    if stem.is_empty() || stem == current {
        return Ok(None);
    }
    if stem.contains(['/', '\\']) {
        return Err("A note name can't contain / or \\.");
    }
    if stem.starts_with('.') {
        return Err("A note name can't start with a dot.");
    }
    Ok(Some(stem.to_owned()))
}

/// The note's file name without `.md`, as the Rename field starts.
fn stem(relative: &str) -> &str {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name.len()
        .checked_sub(3)
        .filter(|&at| {
            name.get(at..)
                .is_some_and(|ext| ext.eq_ignore_ascii_case(".md"))
        })
        .map_or(name, |at| &name[..at])
}

impl ObsidianPage {
    /// Whether a call through the command line tool can run now, or what to do first.
    pub(super) fn cli_gate(&self, needs_links: bool, cx: &App) -> Result<(), &'static str> {
        let vault = self.vault.read(cx);
        action_gate(vault.cli(), vault.links_safe(), needs_links)
    }

    /// Rename and Move need the tool, Obsidian rewriting links on its own, and no unsaved
    /// edits: the note moves under its editor, and a later save would write the old path back.
    pub(super) fn relocate_gate(&self, cx: &App) -> Result<(), &'static str> {
        self.cli_gate(true, cx)?;
        if self.has_unsaved_edits(cx) {
            return Err(DIRTY_HINT);
        }
        Ok(())
    }

    /// A Rename or Move of the selected note is running: it stays in Preview until the
    /// selection follows it.
    pub(super) fn relocating_selected(&self) -> bool {
        self.actions.relocating.is_some() && self.actions.relocating == self.selected
    }

    /// Another vault folder starts the actions afresh: its calls, answers and fields belong to
    /// the folder they were made for. Calls still running finish there and are dropped here.
    pub(super) fn sync_actions(&mut self, cx: &mut Context<Self>) {
        let root = self.vault.read(cx).root().map(Path::to_path_buf);
        if self.actions.root != root {
            let generation = self.actions.search_generation + 1;
            self.actions = Actions {
                search_generation: generation,
                ..Actions::new(root)
            };
        }
    }

    /// Another note was selected, or none is: the Rename field and Move menu were for the note
    /// before. A Rename or Move already running finishes for that note.
    pub(super) fn close_note_actions(&mut self) {
        if let Some((_, field, _)) = self.actions.rename.take() {
            self.actions.dropped_field = Some(field);
        }
        self.actions.move_menu = None;
    }

    pub(super) fn query_changed(&mut self, cx: &mut Context<Self>) {
        if self.actions.full_text {
            self.search_notes(cx);
        }
    }

    /// "Search in notes" needs the tool; "Titles" always works.
    pub(super) fn set_full_text(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.actions.full_text == on || (on && self.cli_gate(false, cx).is_err()) {
            return;
        }
        self.actions.full_text = on;
        if on {
            self.search_notes(cx);
        } else {
            self.actions.search_generation += 1;
            self.actions.search = None;
            self.actions.search_pending = false;
            self.actions.hits = None;
        }
        cx.notify();
    }

    /// Ask Obsidian for notes whose text matches the query once typing pauses. Each query
    /// replaces the one before it; the last answer stays in view until the next one lands.
    fn search_notes(&mut self, cx: &mut Context<Self>) {
        self.actions.search_generation += 1;
        self.actions.search = None;
        let query = self.query.read(cx).content.trim().to_owned();
        let root = self.vault.read(cx).root().map(Path::to_path_buf);
        let Some(root) = root.filter(|_| !query.is_empty()) else {
            self.actions.search_pending = false;
            self.actions.hits = None;
            return;
        };
        let generation = self.actions.search_generation;
        self.actions.search_pending = true;
        self.actions.search = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let Ok(call) = this.update(cx, |this, cx| {
                this.vault.update(cx, |vault, cx| {
                    vault.run_cli(move |cli| cli.search(&query, SEARCH_LIMIT), cx)
                })
            }) else {
                return;
            };
            let found = call.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_search(generation, &root, found, cx)
            });
        }));
    }

    pub(super) fn finish_search(
        &mut self,
        generation: u64,
        root: &Path,
        found: Result<Vec<SearchHit>, String>,
        cx: &mut Context<Self>,
    ) {
        if generation != self.actions.search_generation || self.vault.read(cx).root() != Some(root)
        {
            return;
        }
        self.actions.search = None;
        self.actions.search_pending = false;
        // Obsidian names paths in composed Unicode; a row names the note as the list does.
        let index = self.vault.read(cx).index();
        self.actions.hits = Some(found.map(|mut hits| {
            if let Some(index) = &index {
                for hit in &mut hits {
                    if let Some(listed) = index.listed_path(&hit.path) {
                        hit.path = listed.to_owned();
                    }
                }
            }
            hits
        }));
        cx.notify();
    }

    /// Today: Obsidian opens today's daily note, creating it from the user's template when
    /// it is missing, and the page selects it once a walk lists it, unless the user picked
    /// another note in the meantime.
    pub(super) fn open_today(&mut self, cx: &mut Context<Self>) {
        if self.actions.today_pending || self.cli_gate(false, cx).is_err() {
            return;
        }
        let Some(root) = self.vault.read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        self.actions.today_pending = true;
        self.actions.today_error = None;
        let selected = self.selected.clone();
        let call = self
            .vault
            .update(cx, |vault, cx| vault.run_cli(|cli| cli.open_daily(), cx));
        // The call may create the note, so it is never cancelled.
        cx.spawn(async move |this, cx| {
            let opened = call.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_today(&root, selected.as_deref(), opened, cx)
            });
        })
        .detach();
        cx.notify();
    }

    /// Today's note is selected only while the user is still on the note they pressed Today
    /// from; once they picked another, the vault is read again and their selection stays.
    pub(super) fn finish_today(
        &mut self,
        root: &Path,
        was_selected: Option<&str>,
        opened: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        if self.vault.read(cx).root() != Some(root) {
            return;
        }
        self.actions.today_pending = false;
        match opened {
            Ok(relative) => {
                self.open_unless_moved_on(root, was_selected, relative, Mode::Preview, cx)
            }
            Err(error) => {
                self.actions.today_error =
                    Some(format!("Couldn't open today's note: {error}").into())
            }
        }
        cx.notify();
    }

    /// Append to today's popover opens on its field, and closes when pressed again.
    pub(super) fn toggle_append(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions.append_open {
            self.close_append(window, cx);
            return;
        }
        if self.cli_gate(false, cx).is_err() {
            return;
        }
        let append = match &self.actions.append {
            Some(append) => append.input.clone(),
            None => {
                let append = Self::new_append(cx);
                let input = append.input.clone();
                self.actions.append = Some(append);
                input
            }
        };
        self.actions.append_open = true;
        window.focus(&append.focus_handle(cx), cx);
        cx.notify();
    }

    fn new_append(cx: &mut Context<Self>) -> Append {
        let input = cx.new(|cx| {
            Input::field(
                "Add to today's note",
                "Add to today's note",
                page::secondary_ink(),
                cx,
            )
        });
        let submitted = cx.subscribe(&input, |this, _, _: &input::Submitted, cx| {
            this.submit_append(cx)
        });
        // Typing again clears how the last append ended; emptying the field after a
        // successful append keeps its check.
        let changed = cx.subscribe(&input, |this, input, _: &input::Changed, cx| {
            if let Some(append) = &mut this.actions.append
                && !input.read(cx).content.is_empty()
                && (append.added || append.error.is_some())
            {
                append.added = false;
                append.error = None;
                cx.notify();
            }
        });
        Append {
            input,
            pending: false,
            added: false,
            error: None,
            _events: [submitted, changed],
        }
    }

    pub(super) fn close_append(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.actions.append_open) {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn submit_append(&mut self, cx: &mut Context<Self>) {
        let gate = self.cli_gate(false, cx);
        let root = self.vault.read(cx).root().map(Path::to_path_buf);
        let Some(append) = self.actions.append.as_mut() else {
            return;
        };
        let text = append.input.read(cx).content.to_string();
        if append.pending || text.trim().is_empty() {
            return;
        }
        let Some(root) = root else {
            return;
        };
        if let Err(hint) = gate {
            append.error = Some(hint.into());
            cx.notify();
            return;
        }
        append.pending = true;
        append.added = false;
        append.error = None;
        let submitted = text.clone();
        let call = self.vault.update(cx, |vault, cx| {
            vault.run_cli(move |cli| cli.daily_append(&submitted), cx)
        });
        // A write is never cancelled, so this runs detached.
        cx.spawn(async move |this, cx| {
            let added = call.await;
            let _ = this.update(cx, |this, cx| this.finish_append(&root, &text, added, cx));
        })
        .detach();
        cx.notify();
    }

    pub(super) fn finish_append(
        &mut self,
        root: &Path,
        submitted: &str,
        added: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if self.vault.read(cx).root() != Some(root) {
            return;
        }
        let open = self.actions.append_open;
        let Some(append) = self.actions.append.as_mut() else {
            return;
        };
        append.pending = false;
        match added {
            Ok(()) => {
                append.added = true;
                // An earlier failure shown in the list is out of date now.
                self.actions.today_error = None;
                // The field empties for the next entry, unless the user typed into it while the
                // call ran: that text is their next draft.
                let input = append.input.clone();
                if input.read(cx).content.as_ref() == submitted {
                    input.update(cx, |input, cx| input.set_text(String::new(), cx));
                }
            }
            Err(error) => {
                let error = SharedString::from(format!("Couldn't add to today's note: {error}"));
                if !open {
                    self.actions.today_error = Some(error.clone());
                }
                if let Some(append) = self.actions.append.as_mut() {
                    append.error = Some(error);
                }
            }
        }
        cx.notify();
    }

    /// Rename opens a field on the note's name in place of its button.
    pub(super) fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(relative) = self.selected.clone() else {
            return;
        };
        if self.actions.relocating.is_some() || self.relocate_gate(cx).is_err() {
            return;
        }
        let current = stem(&relative).to_owned();
        let field = cx.new(|cx| Input::field("Note name", "Note name", page::secondary_ink(), cx));
        field.update(cx, |field, cx| {
            field.set_text(current.clone(), cx);
            field.select_range(0..current.len(), cx);
        });
        let submitted = cx.subscribe_in(
            &field,
            window,
            |this, _, _: &input::Submitted, window, cx| this.submit_rename(window, cx),
        );
        window.focus(&field.focus_handle(cx), cx);
        self.actions.rename = Some((relative, field, submitted));
        self.actions.relocate_error = None;
        cx.notify();
    }

    pub(super) fn cancel_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.actions.rename.take().is_some() {
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    fn submit_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((relative, field, _)) = &self.actions.rename else {
            return;
        };
        if self.actions.relocating.is_some() {
            return;
        }
        let relative = relative.clone();
        match new_stem(&field.read(cx).content, stem(&relative)) {
            Err(problem) => {
                self.actions.relocate_error = Some((relative, problem.into()));
                cx.notify();
            }
            Ok(None) => self.cancel_rename(window, cx),
            Ok(Some(name)) => {
                let from = relative.clone();
                self.relocate(relative, move |cli| cli.rename(&from, &name), cx);
            }
        }
    }

    /// Move lists the vault root and every folder; the note's own folder is checked.
    pub(super) fn open_move_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(relative) = self.selected.clone() else {
            return;
        };
        if self.actions.relocating.is_some() || self.relocate_gate(cx).is_err() {
            return;
        }
        let Some(index) = self.vault.read(cx).index() else {
            return;
        };
        let current = parent(&relative).unwrap_or("");
        let items = std::iter::once(("", "Vault root"))
            .chain(
                index
                    .folders
                    .iter()
                    .map(|folder| (folder.as_str(), folder.as_str())),
            )
            .map(|(folder, label)| {
                MenuAction::new(format!("{FOLDER}{folder}"), label.to_owned())
                    .checked(folder == current)
                    .disabled(folder == current)
                    .into()
            })
            .collect();
        let menu = cx.new(|cx| Menu::new("Move to folder", items, window, cx).width(260.));
        let events = cx.subscribe_in(&menu, window, move |this, _, event: &MenuEvent, _, cx| {
            this.actions.move_menu = None;
            if let MenuEvent::Picked(id, _) = event
                && let Some(folder) = id.strip_prefix(FOLDER)
            {
                let (from, folder) = (relative.clone(), folder.to_owned());
                this.relocate(relative.clone(), move |cli| cli.move_to(&from, &folder), cx);
            }
            cx.notify();
        });
        self.actions.move_menu = Some((menu, events));
        cx.notify();
    }

    /// Rename or move `relative` through Obsidian, which rewrites the links to it.
    fn relocate(
        &mut self,
        relative: String,
        call: impl FnOnce(&Cli) -> Result<String, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.actions.relocating.is_some() {
            return;
        }
        if let Err(hint) = self.relocate_gate(cx) {
            // The field or menu opened while the call could run; say what changed since.
            self.actions.relocate_error = Some((relative, hint.into()));
            cx.notify();
            return;
        }
        let Some(root) = self.vault.read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        if self.selected.as_deref() == Some(relative.as_str()) && self.mode == Mode::Edit {
            // The note moves under its editor; it shows in Preview until the selection follows.
            self.set_mode(Mode::Preview, cx);
        }
        self.actions.relocating = Some(relative.clone());
        self.actions.relocate_error = None;
        let call = self.vault.update(cx, |vault, cx| vault.run_cli(call, cx));
        // The file moves on disk, so the call is never cancelled.
        cx.spawn(async move |this, cx| {
            let moved = call.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_relocate(&root, &relative, moved, cx)
            });
        })
        .detach();
        cx.notify();
    }

    /// The tool's answer is the note's new path. The selection follows the note only while the
    /// user is still on it; otherwise the vault is read again and their selection stays.
    pub(super) fn finish_relocate(
        &mut self,
        root: &Path,
        from: &str,
        moved: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        if self.vault.read(cx).root() != Some(root) {
            return;
        }
        if self.actions.relocating.as_deref() == Some(from) {
            self.actions.relocating = None;
        }
        match moved {
            Ok(to) => {
                if self
                    .actions
                    .rename
                    .as_ref()
                    .is_some_and(|(note, ..)| note == from)
                    && let Some((_, field, _)) = self.actions.rename.take()
                {
                    self.actions.dropped_field = Some(field);
                }
                self.open_unless_moved_on(root, Some(from), to, Mode::Preview, cx);
            }
            Err(error) => {
                // The page held the note while the call ran, and a call that failed, at its
                // deadline say, may still have moved it: a fresh walk decides what is left.
                if self.selected.as_deref() == Some(from) {
                    self.vault.update(cx, |vault, cx| vault.rescan(cx));
                }
                self.actions.relocate_error = Some((from.to_owned(), error.into()));
            }
        }
        cx.notify();
    }
}
