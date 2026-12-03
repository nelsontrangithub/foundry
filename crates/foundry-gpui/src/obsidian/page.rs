//! The vault page: a folder tree with title search beside the selected note, previewed or
//! edited in place. Its layouts live in `view.rs`, and its calls through Obsidian's command
//! line tool in `actions.rs`.
use super::{
    Vault, VaultEvent,
    actions::Actions,
    tree::{TreeRow, parent, tree_rows},
};
use crate::{
    controls::page,
    file_tools::file_editor::{FileEditor, FileEvent},
    input::{self, Input},
    markdown::Document,
};
use foundry_core::{
    files::document::{self, MAX_TEXT_BYTES, TextDocument},
    obsidian::{VaultIndex, config, create_note, save_new_note},
};
use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, ScrollHandle, ScrollStrategy,
    SharedString, Subscription, UniformListScrollHandle, Window, prelude::*,
};
use std::{
    collections::HashSet,
    io::Read as _,
    path::{Path, PathBuf},
    sync::Arc,
};

/// What the vault page shows over a draft whose note is gone from where it was opened.
pub(super) const ORPHANED: &str = "This note was moved or deleted outside Foundry.";

pub(crate) enum PageEvent {
    Close,
    /// A pane close the page refused while its draft saved can run now.
    ReadyToClose,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Mode {
    Preview,
    Edit,
}

/// Why the selected note shows no preview.
pub(super) struct Unpreviewable {
    pub(super) title: SharedString,
    pub(super) detail: SharedString,
}

pub(crate) struct ObsidianPage {
    pub(super) vault: Entity<Vault>,
    pub(super) focus: FocusHandle,
    pub(super) query: Entity<Input>,
    /// Open folders, kept across searches and rescans.
    expanded: HashSet<String>,
    /// The list, rebuilt when the index, the open folders or the query change, never per frame.
    pub(super) rows: Vec<TreeRow>,
    pub(super) selected: Option<String>,
    pub(super) document: Option<Entity<Document>>,
    /// The selected note's path and the text its preview was built from.
    loaded: Option<(String, String)>,
    /// The index the preview resolved its links against.
    linked: Option<Arc<VaultIndex>>,
    pub(super) unpreviewable: Option<Unpreviewable>,
    /// Latest read wins: each read publishes only while this still matches it.
    load_generation: u64,
    pub(super) list_width: f32,
    pub(super) pane_width: Option<f32>,
    pub(super) list_scroll: UniformListScrollHandle,
    pub(super) detail_scroll: ScrollHandle,
    /// In a single-column page, whether the list shows instead of the selected note.
    pub(super) show_list: bool,
    pub(super) resize: Option<(f32, f32)>,
    pub(super) mode: Mode,
    /// The selected note's editor, built the first time Edit opens and kept while the note
    /// stays selected, so unsaved edits survive switching to Preview and back.
    pub(super) editor: Option<Entity<FileEditor>>,
    /// The vault folder the editor opened its note in. The editor writes there only while the
    /// vault is still that folder and lists the note.
    editor_root: Option<PathBuf>,
    _editor_events: Option<Subscription>,
    /// A note picked while the editor had unsaved edits, and the mode to show it in. The
    /// switch waits for the save and is dropped when the save fails.
    pub(super) pending_select: Option<(String, Mode)>,
    /// Shell asked to close the page's pane while its draft saved; it asks again once saved.
    pending_close: bool,
    /// A note to select once the index lists it: one New note created (opened in Edit), or one
    /// Today, Rename or Move named (shown in Preview). It carries the vault folder it is in, its
    /// path, the rescan the page asked for once it was there, and the mode. It opens at the
    /// first publish covering that rescan, if listed, and is dropped if the vault changes
    /// folders first; an earlier publish may not list it yet. The user's own pick of a note,
    /// or **+**, replaces it: their latest choice wins.
    pub(super) pending_open: Option<(PathBuf, String, u64, Mode)>,
    /// Save as new note is writing the orphaned draft; a second click would write it twice.
    pub(super) saving_copy: bool,
    /// The rescan Save as new note asked for once it wrote the selected note. Until a publish
    /// covers it, the note counts as listed in the editor's folder, since an index read before
    /// the write cannot list it. It is dropped with the editor, or once the vault leaves the
    /// editor's folder.
    copy_rescan: Option<u64>,
    /// Why the last Save as new note failed.
    pub(super) orphan_error: Option<SharedString>,
    /// The folder row last picked: where New note puts a note while none is selected.
    pub(super) folder: Option<String>,
    /// Why the last New note failed.
    pub(super) create_error: Option<SharedString>,
    /// Edit opened without a window at hand; the next frame focuses the editor.
    focus_editor: bool,
    /// The editor last dropped, kept, hidden, until the next frame checks whether it held the
    /// keyboard.
    dropped: Option<Entity<FileEditor>>,
    /// A hidden page skips re-reading the selected note on each rescan and catches up when shown.
    active: bool,
    /// Full-text search, Today, Append to today, Rename and Move.
    pub(super) actions: Actions,
    _vault_events: Subscription,
    _query_events: Subscription,
}

impl EventEmitter<PageEvent> for ObsidianPage {}

impl Focusable for ObsidianPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ObsidianPage {
    pub(crate) fn new(vault: Entity<Vault>, cx: &mut Context<Self>) -> Self {
        let query =
            cx.new(|cx| Input::field("Search notes", "Search notes", page::secondary_ink(), cx));
        let _vault_events =
            cx.subscribe(&vault, |this, _, _: &VaultEvent, cx| this.vault_changed(cx));
        let _query_events = cx.subscribe(&query, |this, _, _: &input::Changed, cx| {
            this.refresh_rows(cx);
            this.query_changed(cx);
            cx.notify();
        });
        let actions = Actions::new(vault.read(cx).root().map(Path::to_path_buf));
        let mut this = Self {
            vault,
            focus: cx.focus_handle(),
            query,
            expanded: HashSet::new(),
            rows: Vec::new(),
            selected: None,
            document: None,
            loaded: None,
            linked: None,
            unpreviewable: None,
            load_generation: 0,
            list_width: page::LIST_WIDTH,
            pane_width: None,
            list_scroll: UniformListScrollHandle::new(),
            detail_scroll: ScrollHandle::new(),
            show_list: false,
            resize: None,
            mode: Mode::Preview,
            editor: None,
            editor_root: None,
            _editor_events: None,
            pending_select: None,
            pending_close: false,
            pending_open: None,
            saving_copy: false,
            copy_rescan: None,
            orphan_error: None,
            folder: None,
            create_error: None,
            focus_editor: false,
            dropped: None,
            active: true,
            actions,
            _vault_events,
            _query_events,
        };
        this.refresh_rows(cx);
        // The page opens shown: what Obsidian answers may have changed since the vault was set.
        this.vault.update(cx, |vault, cx| vault.recheck_cli(cx));
        this
    }

    pub(crate) fn set_pane_width(&mut self, width: f32, cx: &mut Context<Self>) {
        if width.is_finite() && width > 0. && self.pane_width != Some(width) {
            self.pane_width = Some(width);
            cx.notify();
        }
    }

    pub(super) fn available_width(&self, window: &Window) -> f32 {
        self.pane_width
            .unwrap_or_else(|| window.viewport_size().width.as_f32())
    }

    pub(super) fn is_narrow(&self, window: &Window) -> bool {
        self.pane_width
            .map_or_else(|| page::narrow(window), |width| width < 900.)
    }

    pub(crate) fn set_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
        self.show_editor(cx);
        if active {
            self.load(cx);
            self.vault.update(cx, |vault, cx| vault.recheck_cli(cx));
        }
    }

    /// Leaving the page is the user's save: unsaved edits are written, never dropped. An
    /// orphaned draft has nowhere to go until the user says where, so it waits in the editor.
    pub(crate) fn flush(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.editor.clone()
            && editor.read(cx).is_dirty()
        {
            editor.update(cx, |editor, cx| editor.save(cx));
        }
    }

    /// Whether Shell may close the page's pane now. Unsaved edits keep it open, as a Notes
    /// draft does: closing starts their save and Shell asks again once it lands. A save that
    /// fails, or an orphaned draft, shows its message in Edit and keeps the pane.
    pub(crate) fn prepare_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.pending_close = false;
        let Some(editor) = self.editor.clone() else {
            return true;
        };
        if self.orphaned(cx) {
            self.reveal_editor(cx);
            return false;
        }
        if !editor.read(cx).is_dirty() && !editor.read(cx).saving {
            return true;
        }
        self.flush(cx);
        // Edits that could not start saving (text mid-composition) refuse without a retry.
        self.pending_close = editor.read(cx).saving;
        false
    }

    /// The last close was refused only until the draft's save lands.
    pub(crate) fn close_pending(&self) -> bool {
        self.pending_close
    }

    /// Edits not yet on disk: a dirty or orphaned draft, or one still saving. Quit, Restart
    /// and closing the window ask first, as they do for a file edited in Review.
    pub(crate) fn has_unsaved_edits(&self, cx: &App) -> bool {
        self.editor.as_ref().is_some_and(|editor| {
            let editor = editor.read(cx);
            editor.is_dirty() || editor.saving || editor.is_detached()
        })
    }

    /// Select `relative` and open it in Edit, for Shell's tests.
    #[cfg(test)]
    pub(crate) fn edit_note(
        &mut self,
        relative: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<FileEditor>> {
        self.select(relative, window, cx);
        self.set_mode(Mode::Edit, cx);
        self.editor.clone()
    }

    /// Show a note the vault's index holds, opening the folders above it. Paths the scan
    /// did not find are ignored: the index is what keeps reads inside the vault. The user's
    /// pick (a row, a search result or a link) outranks a note still waiting to be selected.
    pub(crate) fn select(&mut self, relative: &str, _window: &mut Window, cx: &mut Context<Self>) {
        self.pending_open = None;
        self.open(relative, Mode::Preview, cx);
    }

    /// Select a note the index holds and show it in `mode`. Unsaved edits to the current note
    /// are saved first: the switch finishes when the save does, and a failed save keeps the
    /// current note with the editor's message saying why.
    fn open(&mut self, relative: &str, mode: Mode, cx: &mut Context<Self>) {
        let Some(index) = self.vault.read(cx).index() else {
            return;
        };
        // A path from Obsidian is in composed Unicode; the list keeps the file name's own form.
        let Some(relative) = index.listed_path(relative) else {
            return;
        };
        let mut folder = parent(relative);
        while let Some(path) = folder {
            self.expanded.insert(path.to_owned());
            folder = parent(path);
        }
        self.refresh_rows(cx);
        // A wikilink can select a note far down the list; bring its row into view. The list
        // applies this when it next lays out, so a narrow page's Back shows the row too.
        let row = self.rows.iter().position(
            |row| matches!(row, TreeRow::Note { relative: note, .. } if note == relative),
        );
        if let Some(row) = row {
            self.list_scroll
                .scroll_to_item(row, ScrollStrategy::Nearest);
        }
        self.show_list = false;
        if self.orphaned(cx) {
            // The draft must be saved as a new note or discarded before another opens.
            self.pending_select = None;
            self.reveal_editor(cx);
            cx.notify();
            return;
        }
        if self.selected.as_deref() == Some(relative) {
            // Picking the open note again cancels a switch still waiting on its save.
            self.pending_select = None;
        } else if let Some(editor) = self.editor.clone()
            && editor.read(cx).is_dirty()
        {
            self.pending_select = Some((relative.to_owned(), mode));
            editor.update(cx, |editor, cx| editor.save(cx));
            if !editor.read(cx).saving {
                // The save could not start (text mid-composition), so neither can the switch.
                self.pending_select = None;
            }
            cx.notify();
            return;
        } else {
            self.pending_select = None;
            self.close_note_actions();
            self.selected = Some(relative.to_owned());
            self.folder = None;
            self.mode = Mode::Preview;
            self.drop_editor(cx);
            self.detail_scroll = ScrollHandle::new();
            self.clear_preview();
            self.load(cx);
        }
        if mode == Mode::Edit {
            self.set_mode(Mode::Edit, cx);
        }
        cx.notify();
    }

    /// Preview reads the note from disk, as saved; Edit shows the note's editor, built once
    /// per selected note.
    pub(super) fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        // A note being renamed or moved has no file to edit at its path until the selection
        // follows it.
        if mode == Mode::Edit && (self.relocating_selected() || self.ensure_editor(cx).is_none()) {
            return;
        }
        let changed = self.mode != mode;
        self.mode = mode;
        match mode {
            Mode::Edit => self.focus_editor = true,
            // Re-read: the editor may have saved since. Unchanged text keeps the preview.
            Mode::Preview if changed => self.load(cx),
            Mode::Preview => {}
        }
        self.show_editor(cx);
        cx.notify();
    }

    /// Show the editor and its message, such as a failed save, without taking the keyboard
    /// from wherever the user is typing.
    fn reveal_editor(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Edit && self.ensure_editor(cx).is_some() {
            self.mode = Mode::Edit;
            self.show_editor(cx);
            cx.notify();
        }
    }

    /// The editor polls its file only while it shows.
    fn show_editor(&self, cx: &mut Context<Self>) {
        if let Some(editor) = &self.editor {
            let visible = self.active && self.mode == Mode::Edit;
            editor.update(cx, |editor, cx| editor.set_visible(visible, cx));
        }
    }

    fn ensure_editor(&mut self, cx: &mut Context<Self>) -> Option<Entity<FileEditor>> {
        if let Some(editor) = &self.editor {
            return Some(editor.clone());
        }
        let relative = self.selected.clone()?;
        let root = self.vault.read(cx).root()?.to_path_buf();
        let path = root.join(&relative).to_string_lossy().into_owned();
        let cwd = root.to_string_lossy().into_owned();
        let editor = cx.new(|cx| {
            // A vault is not a project: no Git baseline, no Git polling and no second watch
            // of its folder.
            let mut editor = FileEditor::new_without_git(path, cwd, cx);
            editor.set_format_on_save(false);
            // The page's Preview is the note's rendered view, with vault links; Edit is its
            // source. The editor's own Markdown view would render it as a chat reply.
            editor.set_source_only(true);
            // A note has no chat to add a selection to.
            editor.set_add_to_chat(false);
            editor
        });
        self._editor_events = Some(cx.subscribe(&editor, Self::editor_event));
        self.editor = Some(editor.clone());
        self.editor_root = Some(root);
        Some(editor)
    }

    fn drop_editor(&mut self, cx: &mut Context<Self>) {
        // A save still running finishes on its own; only its result goes unobserved.
        if let Some(editor) = self.editor.take() {
            editor.update(cx, |editor, cx| editor.set_visible(false, cx));
            self.dropped = Some(editor);
        }
        self.editor_root = None;
        self._editor_events = None;
        self.pending_close = false;
        self.orphan_error = None;
        self.copy_rescan = None;
    }

    /// Unsaved edits whose note is gone from where the editor opened it: moved or deleted
    /// outside the app, or the vault changed folders. The editor stops reading and writing
    /// that path until the user saves the draft as a new note or discards it.
    pub(super) fn orphaned(&self, cx: &App) -> bool {
        self.editor
            .as_ref()
            .is_some_and(|editor| editor.read(cx).is_detached())
    }

    /// The selected note is in the index of the vault folder its editor (if any) opened it in,
    /// or Save as new note wrote it there and no publish covers its rescan yet.
    fn selected_listed(&self, cx: &App) -> bool {
        let vault = self.vault.read(cx);
        let same_folder = self.editor.is_none() || vault.root() == self.editor_root.as_deref();
        let awaiting_copy_scan = self
            .copy_rescan
            .is_some_and(|request| vault.covered() < request);
        same_folder
            && (awaiting_copy_scan
                || self.selected.as_deref().is_some_and(|relative| {
                    vault
                        .index()
                        .is_some_and(|index| index.note(relative).is_some())
                }))
    }

    /// Nothing is selected any more: the note went away with nothing unsaved, or its draft
    /// was discarded.
    fn forget_selection(&mut self, cx: &mut Context<Self>) {
        self.close_note_actions();
        self.selected = None;
        self.show_list = true;
        self.mode = Mode::Preview;
        self.pending_select = None;
        self.drop_editor(cx);
        self.clear_preview();
        cx.notify();
    }

    /// Save as new note: write the orphaned draft at its note's path in the vault as it is
    /// now, or beside it when another note took that path, then carry on editing there.
    pub(super) fn save_orphan(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(relative)) = (self.editor.clone(), self.selected.clone()) else {
            return;
        };
        if !self.orphaned(cx) || self.saving_copy {
            return;
        }
        let Some(root) = self.vault.read(cx).root().map(Path::to_path_buf) else {
            self.orphan_error = Some("Choose a vault in Settings to save this note.".into());
            cx.notify();
            return;
        };
        let text = editor.read(cx).input.read(cx).content.to_string();
        self.saving_copy = true;
        self.orphan_error = None;
        cx.notify();
        let work = cx.background_executor().spawn({
            let root = root.clone();
            async move {
                let saved = save_new_note(&root, &relative, &text)?;
                match document::read_document(&root.join(&saved))? {
                    document::Document::Text(document) => Ok((saved, document)),
                    _ => Err("The new note could not be read back as text.".to_string()),
                }
            }
        });
        // A write is never cancelled, so this runs detached.
        cx.spawn(async move |this, cx| {
            let saved = work.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_save_orphan(root, editor, saved, cx)
            });
        })
        .detach();
    }

    fn finish_save_orphan(
        &mut self,
        root: PathBuf,
        editor: Entity<FileEditor>,
        saved: Result<(String, TextDocument), String>,
        cx: &mut Context<Self>,
    ) {
        self.saving_copy = false;
        let (relative, document) = match saved {
            Ok(saved) => saved,
            Err(error) => {
                self.orphan_error = Some(format!("Couldn't save the note: {error}").into());
                cx.notify();
                return;
            }
        };
        let path = root.join(&relative).to_string_lossy().into_owned();
        let cwd = root.to_string_lossy().into_owned();
        editor.update(cx, |editor, cx| editor.adopt(path, cwd, document, cx));
        if self.editor.as_ref() == Some(&editor) {
            self.selected = Some(relative);
            self.editor_root = Some(root);
            self.orphan_error = None;
            self.clear_preview();
            // The page keeps only what the index lists; the rescan lists the new note, and a
            // walk that read the folder before the write may publish first.
            self.copy_rescan = Some(self.vault.update(cx, |vault, cx| vault.rescan(cx)));
        }
        cx.notify();
    }

    /// Discard edits: drop the orphaned draft and its selection.
    pub(super) fn discard_orphan(&mut self, cx: &mut Context<Self>) {
        if self.orphaned(cx) {
            self.forget_selection(cx);
        }
    }

    fn editor_event(&mut self, _: Entity<FileEditor>, event: &FileEvent, cx: &mut Context<Self>) {
        match event {
            FileEvent::Saved => {
                if std::mem::take(&mut self.pending_close) {
                    cx.emit(PageEvent::ReadyToClose);
                }
                if let Some((relative, mode)) = self.pending_select.take() {
                    self.open(&relative, mode, cx);
                }
            }
            FileEvent::SaveFailed => {
                let waiting =
                    self.pending_select.take().is_some() | std::mem::take(&mut self.pending_close);
                if waiting {
                    // The switch or close that waited on this save is dropped; Edit shows why.
                    self.reveal_editor(cx);
                }
                // A note gone from disk before the index noticed: the rescan says so, and the
                // draft becomes an orphan instead of showing the file system's error.
                self.vault.update(cx, |vault, cx| vault.rescan(cx));
            }
            FileEvent::Dirty | FileEvent::WordWrap(_) | FileEvent::AddToChat(_) => return,
        }
        cx.notify();
    }

    /// Create `Untitled.md` (or the next free `Untitled N.md`) beside the selected note, in
    /// the folder row last picked, or at the vault root, and open it in Edit.
    pub(super) fn new_note(&mut self, cx: &mut Context<Self>) {
        if self.orphaned(cx) {
            self.reveal_editor(cx);
            return;
        }
        let Some(root) = self.vault.read(cx).root().map(Path::to_path_buf) else {
            return;
        };
        let folder = match &self.selected {
            Some(relative) => parent(relative).unwrap_or_default().to_owned(),
            None => self.folder.clone().unwrap_or_default(),
        };
        // The new note is the user's latest choice.
        self.pending_open = None;
        let selected = self.selected.clone();
        self.create_error = None;
        cx.notify();
        let work = cx.background_executor().spawn({
            let root = root.clone();
            async move { create_note(&root, &folder) }
        });
        // A write is never cancelled, so this runs detached; the page opens what it created
        // only while the vault is still the one it wrote to.
        cx.spawn(async move |this, cx| {
            let created = work.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_new_note(&root, selected.as_deref(), created, cx)
            });
        })
        .detach();
    }

    /// The new note opens only while the user is still where they pressed **+**; otherwise
    /// the vault is read again and their selection stays.
    fn finish_new_note(
        &mut self,
        root: &Path,
        was_selected: Option<&str>,
        created: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        match created {
            Ok(relative) if self.vault.read(cx).root() == Some(root) => {
                self.open_unless_moved_on(root, was_selected, relative, Mode::Edit, cx);
            }
            Ok(_) => {}
            Err(error) => {
                self.create_error = Some(format!("Couldn't create a note: {error}").into());
                cx.notify();
            }
        }
    }

    /// Select `relative` in `mode` once a walk that started after now lists it, unless the vault
    /// changes folders first. The page selects only what the index lists, and a walk already
    /// running may have read the folder before the note was there.
    pub(super) fn select_after_rescan(
        &mut self,
        root: &Path,
        relative: String,
        mode: Mode,
        cx: &mut Context<Self>,
    ) {
        let request = self.vault.update(cx, |vault, cx| vault.rescan(cx));
        self.pending_open = Some((root.to_path_buf(), relative, request, mode));
    }

    /// Select `relative` once a covering walk lists it if the selection is still
    /// `was_selected`, as it was when the user acted; once they picked something else, only
    /// read the vault again so the list shows the note.
    pub(super) fn open_unless_moved_on(
        &mut self,
        root: &Path,
        was_selected: Option<&str>,
        relative: String,
        mode: Mode,
        cx: &mut Context<Self>,
    ) {
        if self.selected.as_deref() == was_selected {
            self.select_after_rescan(root, relative, mode, cx);
        } else {
            self.vault.update(cx, |vault, cx| vault.rescan(cx));
        }
    }

    pub(super) fn toggle_folder(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_owned());
        }
        self.folder = Some(path.to_owned());
        self.refresh_rows(cx);
        cx.notify();
    }

    /// The `obsidian://open` link for the selected note, naming the vault by its registered
    /// id, or by its folder name when Obsidian has not registered it.
    pub(super) fn open_target(&self, cx: &App) -> Option<String> {
        let root = self.vault.read(cx).root()?;
        let relative = self.selected.as_deref()?;
        Some(config::open_uri(&config::identity(root), relative))
    }

    fn refresh_rows(&mut self, cx: &App) {
        let query = self.query.read(cx).content.clone();
        self.rows = self
            .vault
            .read(cx)
            .index()
            .map(|index| tree_rows(&index, &self.expanded, &query))
            .unwrap_or_default();
    }

    fn vault_changed(&mut self, cx: &mut Context<Self>) {
        self.sync_actions(cx);
        self.refresh_rows(cx);
        let (index, covered, editor_folder) = {
            let vault = self.vault.read(cx);
            let editor_folder = vault.root() == self.editor_root.as_deref();
            (vault.index(), vault.covered(), editor_folder)
        };
        // Save as new note's wait ends once a publish covers its rescan, or once the vault
        // leaves the folder it wrote to, even if the vault comes back before a scan: from then
        // on only the index says whether its note is listed.
        if !editor_folder || self.copy_rescan.is_some_and(|request| covered >= request) {
            self.copy_rescan = None;
        }
        // A selected note being renamed or moved leaves its old path while Obsidian still
        // rewrites links, and a note waiting to be selected (from +, Today, Rename or Move)
        // replaces the selection only at the publish covering its rescan. Until then a selected
        // note missing from the index keeps showing as it was.
        let awaiting = self.relocating_selected()
            || self
                .pending_open
                .as_ref()
                .is_some_and(|(root, _, request, _)| {
                    covered < *request && self.vault.read(cx).root() == Some(root.as_path())
                });
        if self.selected.is_some() {
            // Another vault folder lists other notes, even under the same path, so the
            // editor's note counts as listed only in the folder it was opened in.
            let listed = self.selected_listed(cx);
            if let Some(editor) = self.editor.clone() {
                // Unsaved edits outrank the index: a draft whose note is gone stays, orphaned,
                // until the user saves it as a new note or discards it.
                let keep = listed || editor.read(cx).is_dirty() || self.orphaned(cx);
                if keep {
                    editor.update(cx, |editor, cx| editor.set_detached(!listed, cx));
                }
            }
            if !listed && !self.orphaned(cx) {
                // The note, or the whole vault, is gone: nothing is left to show.
                if !awaiting {
                    self.forget_selection(cx);
                }
            } else if self.active {
                // The index records names and sizes, so an edit can leave it equal; the read
                // compares the text and keeps the preview when nothing it shows changed.
                self.load(cx);
            }
        }
        // A note to open waits only while the vault is the folder it is in: another folder
        // holds other notes, even at the same path. A publish covering its rescan read the
        // folder after the note got there; an earlier one leaves it waiting.
        if let Some((root, relative, request, mode)) = self.pending_open.take()
            && self.vault.read(cx).root() == Some(root.as_path())
        {
            if covered < request {
                self.pending_open = Some((root, relative, request, mode));
            } else if let Some(listed) =
                index.and_then(|index| index.listed_path(&relative).map(str::to_owned))
            {
                self.open(&listed, mode, cx);
            }
        }
        cx.notify();
    }

    /// Move focus for changes made without a window at hand, before the frame draws: into
    /// the editor Edit opened, and back to the page from an editor that was dropped or hidden,
    /// so keys such as Escape still reach the page.
    pub(super) fn settle_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The frame on screen still drew the dropped editor, so it can say what it held.
        if let Some(dropped) = self.dropped.take()
            && dropped.focus_handle(cx).contains_focused(window, cx)
        {
            window.focus(&self.focus, cx);
        }
        if let Some(field) = self.actions.dropped_field.take()
            && field.focus_handle(cx).contains_focused(window, cx)
        {
            window.focus(&self.focus, cx);
        }
        let Some(editor) = &self.editor else {
            return;
        };
        if std::mem::take(&mut self.focus_editor) && self.mode == Mode::Edit {
            window.focus(&editor.focus_handle(cx), cx);
        } else if self.mode != Mode::Edit && editor.focus_handle(cx).contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
    }

    fn clear_preview(&mut self) {
        // A read still in flight for the previous note can no longer publish.
        self.load_generation += 1;
        self.document = None;
        self.loaded = None;
        self.linked = None;
        self.unpreviewable = None;
    }

    /// Read the selected note on the background executor; the latest read wins.
    fn load(&mut self, cx: &mut Context<Self>) {
        let Some(relative) = self.selected.clone() else {
            return;
        };
        if self.orphaned(cx) {
            // Nothing on disk is this note now; another vault may even hold a different note
            // at the same path.
            self.clear_preview();
            self.unpreviewable = Some(Unpreviewable {
                title: ORPHANED.into(),
                detail: "Its unsaved edits are in Edit.".into(),
            });
            cx.notify();
            return;
        }
        let Some(path) = self.vault.read(cx).root().map(|root| root.join(&relative)) else {
            return;
        };
        self.load_generation += 1;
        let generation = self.load_generation;
        let read = cx
            .background_executor()
            .spawn(async move { read_note(&path) });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            let _ = this.update(cx, |this, cx| {
                this.finish_load(generation, &relative, read, cx)
            });
        })
        .detach();
    }

    fn finish_load(
        &mut self,
        generation: u64,
        relative: &str,
        read: NoteRead,
        cx: &mut Context<Self>,
    ) {
        if generation != self.load_generation || self.selected.as_deref() != Some(relative) {
            return;
        }
        let Some(index) = self.vault.read(cx).index() else {
            return;
        };
        let problem = match read {
            NoteRead::Text(text) => {
                let unchanged = self.document.is_some()
                    && self
                        .loaded
                        .as_ref()
                        .is_some_and(|(_, loaded)| *loaded == text)
                    && self
                        .linked
                        .as_ref()
                        .is_some_and(|linked| same_targets(linked, &index));
                if unchanged {
                    return;
                }
                self.document = Some(cx.new(|cx| Document::vault(&text, relative, &index, cx)));
                self.loaded = Some((relative.to_owned(), text));
                self.linked = Some(index);
                self.unpreviewable = None;
                cx.notify();
                return;
            }
            NoteRead::TooLarge => Unpreviewable {
                title: "Too large to preview".into(),
                detail: format!(
                    "This note is over {} MB. Open it in Obsidian instead.",
                    MAX_TEXT_BYTES / 1024 / 1024
                )
                .into(),
            },
            NoteRead::Failed(error) => Unpreviewable {
                title: "Can't read this note".into(),
                detail: error.into(),
            },
        };
        self.document = None;
        self.loaded = None;
        self.linked = None;
        self.unpreviewable = Some(problem);
        cx.notify();
    }
}

/// A preview resolves links against note and file paths only, so another index with the same
/// paths (sizes aside) leaves every link where it was.
fn same_targets(a: &Arc<VaultIndex>, b: &Arc<VaultIndex>) -> bool {
    Arc::ptr_eq(a, b)
        || (a.root == b.root
            && a.files == b.files
            && a.notes.len() == b.notes.len()
            && a.notes
                .iter()
                .zip(&b.notes)
                .all(|(a, b)| a.relative == b.relative))
}

enum NoteRead {
    Text(String),
    TooLarge,
    Failed(String),
}

/// Reads at most one byte past the preview limit, so an oversized note costs no more than
/// a note that fits.
fn read_note(path: &Path) -> NoteRead {
    use std::os::unix::fs::OpenOptionsExt;
    let read = || -> std::io::Result<NoteRead> {
        // A FIFO left where a note was must not block the reader.
        let file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Ok(NoteRead::Failed("Not a regular file.".into()));
        }
        let mut bytes = Vec::new();
        file.take(MAX_TEXT_BYTES as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(if bytes.len() > MAX_TEXT_BYTES {
            NoteRead::TooLarge
        } else {
            NoteRead::Text(String::from_utf8_lossy(&bytes).into_owned())
        })
    };
    read().unwrap_or_else(|error| NoteRead::Failed(error.to_string()))
}

#[cfg(test)]
mod tests;
