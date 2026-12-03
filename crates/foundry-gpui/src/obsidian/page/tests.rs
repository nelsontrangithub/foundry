use super::*;
use crate::{
    file_link::OpenVaultLink,
    obsidian::{actions::DIRTY_HINT, vault::CliStatus},
    popover::MenuEvent,
};
use foundry_core::obsidian::{
    cli::{self, Cli, SearchHit},
    config::open_uri,
};
use gpui::{EntityInputHandler, Modifiers, TestAppContext, VisualTestContext, WindowHandle};
use std::path::Path;

const A: &str = "# A\n\nSee [[b]].";
const B: &str = "# B\n\nBody of b.";

/// A vault folder with a root note linking to a note inside `Projects`.
fn vault_folder() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("Projects")).unwrap();
    std::fs::write(folder.path().join("a.md"), A).unwrap();
    std::fs::write(folder.path().join("Projects/b.md"), B).unwrap();
    folder
}

/// The page over a scanned vault. Under test the vault's watch is silent, so tests drive
/// changes with `rescan`.
fn page(
    cx: &mut TestAppContext,
    root: &Path,
) -> (Entity<Vault>, WindowHandle<ObsidianPage>, VisualTestContext) {
    cx.update(crate::input::bind);
    let vault = cx.new(|_| Vault::default());
    vault.update(cx, |vault, cx| {
        vault.configure(Some(root.to_path_buf()), cx)
    });
    cx.run_until_parked();
    assert!(vault.read_with(cx, |vault, _| vault.index().is_some()));
    let owner = vault.clone();
    let window = cx.add_window(move |_, cx| ObsidianPage::new(owner, cx));
    let visual = VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    (vault, window, visual)
}

fn select(window: WindowHandle<ObsidianPage>, visual: &mut VisualTestContext, relative: &str) {
    window
        .update(visual, |page, window, cx| page.select(relative, window, cx))
        .unwrap();
    visual.run_until_parked();
}

fn loaded(window: WindowHandle<ObsidianPage>, visual: &mut VisualTestContext) -> Option<String> {
    window
        .update(visual, |page, _, _| {
            page.loaded
                .as_ref()
                .map(|(relative, text)| format!("{relative}: {text}"))
        })
        .unwrap()
}

fn click(visual: &mut VisualTestContext, selector: &'static str) {
    let at = visual
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} is drawn"))
        .center();
    visual.simulate_click(at, Modifiers::none());
    visual.run_until_parked();
    visual.refresh().unwrap();
}

#[gpui::test]
fn selecting_a_note_shows_its_preview_and_narrow_back_keeps_the_selection(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    window
        .update(&mut visual, |page, _, cx| page.set_pane_width(600., cx))
        .unwrap();
    visual.refresh().unwrap();
    // Narrow with nothing selected: the tree fills the pane, folders closed.
    assert!(visual.debug_bounds("obsidian-tree").is_some());
    assert!(visual.debug_bounds("obsidian-detail").is_none());
    assert!(visual.debug_bounds("obsidian-row-Projects/b.md").is_none());

    click(&mut visual, "obsidian-row-Projects");
    click(&mut visual, "obsidian-row-Projects/b.md");
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/b.md"));
            assert!(page.document.is_some());
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("Projects/b.md: # B\n\nBody of b.")
    );
    assert!(visual.debug_bounds("obsidian-tree").is_none());
    assert!(visual.debug_bounds("obsidian-detail").is_some());
    assert!(visual.debug_bounds("obsidian-note-preview").is_some());

    click(&mut visual, "obsidian-back");
    assert!(visual.debug_bounds("obsidian-tree").is_some());
    assert!(visual.debug_bounds("obsidian-detail").is_none());
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/b.md"));
            assert!(page.document.is_some());
            page.show_list
        })
        .map(|show_list| assert!(show_list))
        .unwrap();
    // The selected row is still marked in the list it returned to.
    assert!(visual.debug_bounds("obsidian-row-Projects/b.md").is_some());

    // Wide again: list and preview side by side, no Back.
    window
        .update(&mut visual, |page, _, cx| page.set_pane_width(1200., cx))
        .unwrap();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("obsidian-tree").is_some());
    assert!(visual.debug_bounds("obsidian-detail").is_some());
    assert!(visual.debug_bounds("obsidian-back").is_none());
}

#[gpui::test]
fn clicking_a_resolved_wikilink_selects_the_target_note(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "a.md");
    let focus = window
        .update(&mut visual, |page, window, cx| {
            let focus = page.document.as_ref().expect("previewed").focus_handle(cx);
            window.focus(&focus, cx);
            focus
        })
        .unwrap();
    visual.run_until_parked();

    // A link to a note the vault doesn't have changes nothing.
    visual.dispatch_action(OpenVaultLink("Ghost.md".into()));
    visual.run_until_parked();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("a.md: # A\n\nSee [[b]].")
    );

    window
        .update(&mut visual, |_, window, _| {
            assert!(focus.is_focused(window))
        })
        .unwrap();
    visual.dispatch_action(OpenVaultLink("Projects/b.md".into()));
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/b.md"));
            assert!(page.expanded.contains("Projects"));
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("Projects/b.md: # B\n\nBody of b.")
    );
}

#[gpui::test]
fn selection_clears_when_the_note_disappears(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    window
        .update(&mut visual, |page, _, cx| page.set_pane_width(600., cx))
        .unwrap();
    select(window, &mut visual, "Projects/b.md");
    assert!(loaded(window, &mut visual).is_some());

    std::fs::remove_file(folder.path().join("Projects/b.md")).unwrap();
    vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert!(page.selected.is_none());
            assert!(page.document.is_none());
            assert!(page.loaded.is_none());
            assert!(page.show_list);
        })
        .unwrap();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("obsidian-tree").is_some());
}

#[gpui::test]
fn an_edited_note_reloads_its_preview_and_an_unchanged_one_keeps_it(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "a.md");
    let document = |visual: &mut VisualTestContext| {
        window
            .update(visual, |page, _, _| {
                page.document.as_ref().unwrap().entity_id()
            })
            .unwrap()
    };
    let before = document(&mut visual);
    let rescan = |visual: &mut VisualTestContext| {
        vault.update(visual, |vault, cx| vault.rescan(cx));
        visual.run_until_parked();
    };

    // A scan that changed nothing keeps the preview (and its text selection).
    rescan(&mut visual);
    assert_eq!(document(&mut visual), before);

    // Same length, so the index cannot tell; the page re-reads and compares the text.
    let edited = A.replace("[[b]]", "[[c]]");
    assert_eq!(edited.len(), A.len());
    std::fs::write(folder.path().join("a.md"), &edited).unwrap();
    rescan(&mut visual);
    assert_ne!(document(&mut visual), before);
    assert_eq!(loaded(window, &mut visual), Some(format!("a.md: {edited}")));

    // A note appearing that the preview links to rebuilds it, so the link resolves.
    let unresolved = document(&mut visual);
    std::fs::write(folder.path().join("c.md"), "# C").unwrap();
    rescan(&mut visual);
    assert_ne!(document(&mut visual), unresolved);
}

#[gpui::test]
fn a_new_note_opens_even_when_a_walk_that_missed_it_finishes_first(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    // A walk is in flight and reads the folder before the note exists.
    let walk = vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    let (generation, before) = vault.read_with(&visual, |vault, _| {
        (vault.generation, vault.index().unwrap())
    });
    // New note writes its file and asks for a rescan while that walk still runs.
    std::fs::write(folder.path().join("Untitled.md"), "").unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_new_note(folder.path(), None, Ok("Untitled.md".into()), cx)
        })
        .unwrap();
    // The walk publishes what it read, which predates the note: the page keeps waiting.
    vault.update(&mut visual, |vault, cx| {
        vault.finish_scan(generation, walk, Ok((*before).clone()), None, cx)
    });
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected, None);
            assert!(page.pending_open.is_some(), "the page still waits");
        })
        .unwrap();

    // The trailing walk lists the note, and it opens in Edit.
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Untitled.md"));
            assert_eq!(page.mode, Mode::Edit);
            assert!(page.pending_open.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn a_new_note_is_dropped_when_the_vault_folder_changes_before_its_rescan_publishes(
    cx: &mut TestAppContext,
) {
    let first = vault_folder();
    let second = tempfile::tempdir().unwrap();
    std::fs::write(second.path().join("Untitled.md"), "another vault's note").unwrap();
    let (vault, window, mut visual) = page(cx, first.path());
    // New note writes its file and asks for a rescan; the vault moves to another folder,
    // which holds a note at the same path, before that walk publishes.
    std::fs::write(first.path().join("Untitled.md"), "").unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_new_note(first.path(), None, Ok("Untitled.md".into()), cx)
        })
        .unwrap();
    let request = window
        .update(&mut visual, |page, _, _| {
            page.pending_open.as_ref().unwrap().2
        })
        .unwrap();
    vault.update(&mut visual, |vault, cx| {
        vault.configure(Some(second.path().to_path_buf()), cx)
    });
    visual.run_until_parked();

    vault.read_with(&visual, |vault, _| {
        assert!(vault.covered() >= request);
        assert!(vault.index().unwrap().note("Untitled.md").is_some());
    });
    window
        .update(&mut visual, |page, _, _| {
            assert!(page.pending_open.is_none());
            assert_eq!(
                page.selected, None,
                "the other vault's note is not the new one"
            );
            assert!(page.editor.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn a_note_too_large_to_preview_still_selects(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let big = vec![b'x'; foundry_core::files::document::MAX_TEXT_BYTES + 1];
    std::fs::write(folder.path().join("Big.md"), big).unwrap();
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "Big.md");
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Big.md"));
            assert!(page.document.is_none() && page.loaded.is_none());
            assert_eq!(
                page.unpreviewable
                    .as_ref()
                    .map(|problem| problem.title.as_ref()),
                Some("Too large to preview")
            );
        })
        .unwrap();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("obsidian-detail").is_some());
    assert!(visual.debug_bounds("obsidian-open").is_some());
}

#[gpui::test]
fn open_in_obsidian_uses_the_registered_vault_id(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    assert_eq!(
        window
            .update(&mut visual, |page, _, cx| page.open_target(cx))
            .unwrap(),
        None,
        "nothing selected"
    );
    select(window, &mut visual, "Projects/b.md");
    // A tempdir is never in Obsidian's registry, so the folder name stands in for the id.
    let name = folder.path().file_name().unwrap().to_string_lossy();
    let expected = open_uri(&name, "Projects/b.md");
    assert_eq!(
        window
            .update(&mut visual, |page, _, cx| page.open_target(cx))
            .unwrap()
            .as_deref(),
        Some(expected.as_str())
    );
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-open");
    assert_eq!(cx.opened_url(), Some(expected));
}

#[gpui::test]
fn escape_returns_a_narrow_page_to_its_list_then_closes_it(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    let closes = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = closes.clone();
    window
        .update(&mut visual, |page, window, cx| {
            cx.subscribe_in(&cx.entity(), window, move |_, _, _: &PageEvent, _, _| {
                seen.set(seen.get() + 1)
            })
            .detach();
            page.set_pane_width(600., cx);
            window.focus(&page.focus, cx);
        })
        .unwrap();
    select(window, &mut visual, "a.md");

    visual.simulate_keystrokes("escape");
    window
        .update(&mut visual, |page, _, _| {
            assert!(page.show_list);
            assert_eq!(page.selected.as_deref(), Some("a.md"));
        })
        .unwrap();
    assert_eq!(closes.get(), 0, "the first Escape only leaves the note");

    visual.simulate_keystrokes("escape");
    assert_eq!(closes.get(), 1);
}

#[gpui::test]
fn a_large_flat_vault_draws_only_the_rows_in_view(cx: &mut TestAppContext) {
    const NOTES: usize = 5_000;
    let folder = tempfile::tempdir().unwrap();
    let names: Vec<String> = (0..NOTES).map(|n| format!("Note {n:04}.md")).collect();
    for name in &names {
        std::fs::write(folder.path().join(name), "x").unwrap();
    }
    let (_vault, window, mut visual) = page(cx, folder.path());
    window
        .update(&mut visual, |page, _, cx| page.set_pane_width(1200., cx))
        .unwrap();
    visual.refresh().unwrap();
    // Debug selectors are looked up by `&'static str`, so the test leaks one per row.
    let selectors: Vec<&'static str> = names
        .iter()
        .map(|name| &*Box::leak(format!("obsidian-row-{name}").into_boxed_str()))
        .collect();
    let drawn = |visual: &mut VisualTestContext| -> Vec<usize> {
        (0..NOTES)
            .filter(|&ix| visual.debug_bounds(selectors[ix]).is_some())
            .collect()
    };
    let list = visual.debug_bounds("obsidian-tree").unwrap();
    let fits = (list.size.height.as_f32() / page::CONTROL_HEIGHT).ceil() as usize;

    let rows = drawn(&mut visual);
    assert!(rows.len() > 1, "the list is drawn");
    assert!(
        rows.len() <= fits + 1,
        "{} rows drawn for about {fits} in view",
        rows.len()
    );
    assert_eq!(rows, (0..rows.len()).collect::<Vec<_>>());

    // A link to the last note brings its row into view, still drawing only what fits.
    select(window, &mut visual, "Note 4999.md");
    visual.refresh().unwrap();
    let rows = drawn(&mut visual);
    assert_eq!(rows.last(), Some(&(NOTES - 1)));
    assert!(!rows.contains(&0));
    assert!(rows.len() <= fits + 1);
    let row = visual.debug_bounds("obsidian-row-Note 4999.md").unwrap();
    assert_eq!(row.size.height.as_f32(), page::CONTROL_HEIGHT);
    assert!(row.bottom() <= list.bottom());
}

/// Prettier rewrites these bullets and ends the file with a newline, so a formatted save shows.
const LIST: &str = "* one\n* two";

fn editor(
    window: WindowHandle<ObsidianPage>,
    visual: &mut VisualTestContext,
) -> Option<Entity<FileEditor>> {
    window
        .update(visual, |page, _, _| page.editor.clone())
        .unwrap()
}

/// Open the selected note in Edit and let its editor read the file.
fn edit(visual: &mut VisualTestContext) {
    visual.refresh().unwrap();
    click(visual, "obsidian-edit");
    visual.run_until_parked();
    visual.refresh().unwrap();
}

/// Type at the editor's caret.
fn type_into(window: WindowHandle<ObsidianPage>, visual: &mut VisualTestContext, text: &str) {
    window
        .update(visual, |page, window, cx| {
            let input = page
                .editor
                .as_ref()
                .expect("editing")
                .read(cx)
                .input
                .clone();
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, text, window, cx)
            });
        })
        .unwrap();
    visual.run_until_parked();
}

fn read(root: &Path, relative: &str) -> String {
    std::fs::read_to_string(root.join(relative)).unwrap()
}

#[gpui::test]
fn edit_saves_to_disk_without_formatting_or_acquiring_a_checkout(cx: &mut TestAppContext) {
    let folder = vault_folder();
    std::fs::write(folder.path().join("list.md"), LIST).unwrap();
    cx.update(crate::file_tools::file_editor::bind);
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "list.md");
    edit(&mut visual);
    let editor = editor(window, &mut visual).expect("Edit builds the note's editor");

    // Keys reach the note's source: Edit focuses the editor in source view, not a second
    // rendered preview.
    visual.simulate_input("x");
    visual.run_until_parked();
    window
        .update(&mut visual, |_, _, cx| assert!(editor.read(cx).is_dirty()))
        .unwrap();
    visual.simulate_keystrokes("cmd-s");
    visual.run_until_parked();

    assert_eq!(read(folder.path(), "list.md"), format!("x{LIST}"));
    window
        .update(&mut visual, |_, _, cx| {
            let editor = editor.read(cx);
            assert!(!editor.is_dirty());
            assert!(!editor.format_on_save());
            assert!(!editor.has_checkout(), "a vault is not a project");
        })
        .unwrap();

    // Preview reads the saved file; the editor stays for the next edit, and the hidden
    // editor hands the keyboard back to the page.
    click(&mut visual, "obsidian-preview");
    window
        .update(&mut visual, |page, window, _| {
            assert!(page.focus.is_focused(window))
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual),
        Some(format!("list.md: x{LIST}"))
    );
    assert_eq!(
        self::editor(window, &mut visual).map(|e| e.entity_id()),
        Some(editor.entity_id())
    );
}

#[gpui::test]
fn the_note_editor_is_source_only_without_add_to_chat_and_leaves_the_view_preference(
    cx: &mut TestAppContext,
) {
    let folder = vault_folder();
    cx.update(|cx| {
        crate::file_tools::file_editor::bind(cx);
        // Review's remembered mode would open a Markdown file rendered.
        cx.set_global(foundry_ui::preferences::Preferences {
            file_view_mode: "preview".into(),
            ..Default::default()
        });
    });
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    let editor = editor(window, &mut visual).expect("Edit builds the note's editor");
    window
        .update(&mut visual, |_, window, cx| {
            assert!(
                !editor.read(cx).previewing(),
                "Edit shows the note's source"
            );
            let input = editor.read(cx).input.clone();
            window.focus(&input.focus_handle(cx), cx);
            input.update(cx, |input, cx| input.select_range(2..5, cx));
        })
        .unwrap();
    // Draw, deliver the frame a selection menu waits on to place itself, and draw again.
    for _ in 0..2 {
        visual.run_until_parked();
        visual.refresh().unwrap();
        visual.update(|window, cx| window.simulate_next_frame(cx));
    }
    visual.run_until_parked();
    visual.refresh().unwrap();
    // The page's own Preview tab is the only rendered view, and a note has no chat to join.
    assert!(visual.debug_bounds("file-view-mode").is_none());
    assert!(visual.debug_bounds("file-add-to-chat").is_none());
    visual.update(|_, cx| {
        assert_eq!(
            cx.global::<foundry_ui::preferences::Preferences>()
                .file_view_mode,
            "preview",
            "Review's remembered view mode is untouched"
        );
    });
}

#[gpui::test]
fn new_note_creates_untitled_in_the_selected_folder_and_opens_edit(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    let opened = |visual: &mut VisualTestContext| {
        window
            .update(visual, |page, _, cx| {
                assert_eq!(page.mode, Mode::Edit);
                let editor = page.editor.as_ref().expect("the new note opens in Edit");
                let selected = page.selected.clone().unwrap();
                assert_eq!(
                    editor.read(cx).path,
                    folder.path().join(&selected).to_string_lossy()
                );
                selected
            })
            .unwrap()
    };
    visual.refresh().unwrap();

    // Nothing selected: the folder row last picked is where it goes.
    click(&mut visual, "obsidian-row-Projects");
    click(&mut visual, "obsidian-new");
    assert_eq!(opened(&mut visual), "Projects/Untitled.md");
    assert_eq!(read(folder.path(), "Projects/Untitled.md"), "");

    // Again beside the selected note, which is now the new one.
    click(&mut visual, "obsidian-new");
    assert_eq!(opened(&mut visual), "Projects/Untitled 1.md");

    // A note at the vault root puts the next one at the root.
    select(window, &mut visual, "a.md");
    click(&mut visual, "obsidian-new");
    assert_eq!(opened(&mut visual), "Untitled.md");
    assert!(folder.path().join("Untitled.md").is_file());
}

#[gpui::test]
fn switching_notes_saves_unsaved_edits_first_and_stays_when_the_save_fails(
    cx: &mut TestAppContext,
) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    type_into(window, &mut visual, "x");

    select(window, &mut visual, "Projects/b.md");
    assert_eq!(read(folder.path(), "a.md"), format!("x{A}"));
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/b.md"));
            assert!(page.pending_select.is_none());
            assert!(
                page.editor.is_none(),
                "the editor belonged to the previous note"
            );
        })
        .unwrap();
    // The dropped editor held the keyboard; the page takes it back.
    visual.refresh().unwrap();
    window
        .update(&mut visual, |page, window, _| {
            assert!(page.focus.is_focused(window))
        })
        .unwrap();

    // The disk refuses the save: the switch is dropped and the edits stay in view.
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    type_into(window, &mut visual, "y");
    std::fs::write(folder.path().join("a.md"), "external").unwrap();
    select(window, &mut visual, "Projects/b.md");
    window
        .update(&mut visual, |page, _, cx| {
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert!(page.pending_select.is_none());
            assert_eq!(page.mode, Mode::Edit);
            let editor = page.editor.as_ref().unwrap().read(cx);
            assert!(editor.is_dirty());
            assert!(editor.error().unwrap().contains("changed on disk"));
        })
        .unwrap();
    assert_eq!(read(folder.path(), "a.md"), "external");
}

#[gpui::test]
fn a_switch_from_preview_whose_save_fails_shows_the_editor_and_its_message(
    cx: &mut TestAppContext,
) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    type_into(window, &mut visual, "y");
    // Back in Preview the draft is out of sight, and still unsaved.
    click(&mut visual, "obsidian-preview");
    std::fs::write(folder.path().join("a.md"), "external").unwrap();

    select(window, &mut visual, "Projects/b.md");
    window
        .update(&mut visual, |page, _, cx| {
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert!(page.pending_select.is_none());
            assert_eq!(page.mode, Mode::Edit, "Edit shows why the switch stopped");
            let editor = page.editor.as_ref().unwrap().read(cx);
            assert!(editor.is_dirty());
            assert!(editor.error().unwrap().contains("changed on disk"));
        })
        .unwrap();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("obsidian-note-editor").is_some());
    assert_eq!(read(folder.path(), "a.md"), "external");
}

#[gpui::test]
fn closing_waits_for_the_draft_to_save_and_a_failed_save_shows_edit(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    let ready = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = ready.clone();
    window
        .update(&mut visual, |_, window, cx| {
            cx.subscribe_in(
                &cx.entity(),
                window,
                move |_, _, event: &PageEvent, _, _| {
                    if matches!(event, PageEvent::ReadyToClose) {
                        seen.set(seen.get() + 1)
                    }
                },
            )
            .detach();
        })
        .unwrap();
    let close = |visual: &mut VisualTestContext| {
        window
            .update(visual, |page, _, cx| {
                let closes = page.prepare_close(cx);
                (closes, page.close_pending())
            })
            .unwrap()
    };
    assert_eq!(close(&mut visual), (true, false), "nothing to save");

    // Unsaved edits refuse the close and start saving; the page says when it can go.
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    type_into(window, &mut visual, "x");
    click(&mut visual, "obsidian-preview");
    assert_eq!(close(&mut visual), (false, true));
    visual.run_until_parked();
    assert_eq!(read(folder.path(), "a.md"), format!("x{A}"));
    assert_eq!(ready.get(), 1);
    assert_eq!(close(&mut visual), (true, false));

    // A failed save keeps the page, in Edit, where the editor says why.
    type_into(window, &mut visual, "y");
    std::fs::write(folder.path().join("a.md"), "external").unwrap();
    assert_eq!(close(&mut visual), (false, true));
    visual.run_until_parked();
    assert_eq!(ready.get(), 1);
    window
        .update(&mut visual, |page, _, cx| {
            assert!(!page.close_pending());
            assert_eq!(page.mode, Mode::Edit);
            let editor = page.editor.as_ref().unwrap().read(cx);
            assert!(editor.error().unwrap().contains("changed on disk"));
        })
        .unwrap();
    assert_eq!(read(folder.path(), "a.md"), "external");
}

/// Edit `a.md`, type `x`, then delete the note outside the app; the rescan orphans the draft.
fn orphan_a(
    folder: &Path,
    vault: &Entity<Vault>,
    window: WindowHandle<ObsidianPage>,
    visual: &mut VisualTestContext,
) -> Entity<FileEditor> {
    select(window, visual, "a.md");
    edit(visual);
    type_into(window, visual, "x");
    std::fs::remove_file(folder.join("a.md")).unwrap();
    vault.update(visual, |vault, cx| vault.rescan(cx));
    visual.run_until_parked();
    visual.refresh().unwrap();
    editor(window, visual).unwrap()
}

/// The orphan banner is drawn over the kept draft, and the editor shows no error of its own.
fn assert_orphaned(
    window: WindowHandle<ObsidianPage>,
    visual: &mut VisualTestContext,
    kept: &Entity<FileEditor>,
) {
    window
        .update(visual, |page, _, cx| {
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert_eq!(page.mode, Mode::Edit);
            assert_eq!(
                page.editor.as_ref().map(Entity::entity_id),
                Some(kept.entity_id())
            );
            assert!(page.orphaned(cx));
            let editor = kept.read(cx);
            assert!(editor.is_dirty());
            assert!(editor.input.read(cx).content.starts_with('x'));
            assert_eq!(editor.error(), None, "the banner replaces the OS error");
        })
        .unwrap();
    visual.refresh().unwrap();
    assert!(visual.debug_bounds("obsidian-orphan").is_some());
    assert!(visual.debug_bounds("obsidian-note-editor").is_some());
}

#[gpui::test]
fn a_vanished_note_keeps_unsaved_edits(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    let kept = orphan_a(folder.path(), &vault, window, &mut visual);
    assert_orphaned(window, &mut visual, &kept);
    assert!(
        visual
            .debug_bounds("obsidian-save-new")
            .is_some_and(|_| visual.debug_bounds("obsidian-discard").is_some())
    );

    // Saving never brings the note back by itself.
    window
        .update(&mut visual, |_, _, cx| {
            kept.update(cx, |editor, cx| editor.save(cx))
        })
        .unwrap();
    visual.run_until_parked();
    // Another note waits: picking it from Preview comes back to Edit and the banner.
    click(&mut visual, "obsidian-preview");
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(
                page.unpreviewable.as_ref().map(|p| p.title.as_ref()),
                Some(ORPHANED)
            );
        })
        .unwrap();
    select(window, &mut visual, "Projects/b.md");
    assert_orphaned(window, &mut visual, &kept);
    let mut entries: Vec<_> = walk(folder.path());
    entries.sort();
    assert_eq!(entries, ["Projects", "Projects/b.md"]);
}

#[gpui::test]
fn a_note_deleted_before_the_index_noticed_orphans_its_draft_on_save(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    type_into(window, &mut visual, "x");
    let kept = editor(window, &mut visual).unwrap();
    // No rescan: the index still lists the note when the switch saves it.
    std::fs::remove_file(folder.path().join("a.md")).unwrap();
    select(window, &mut visual, "Projects/b.md");
    assert_orphaned(window, &mut visual, &kept);
    assert!(!folder.path().join("a.md").exists());
}

#[gpui::test]
fn save_as_new_note_writes_the_orphaned_draft_where_its_note_was(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    let kept = orphan_a(folder.path(), &vault, window, &mut visual);
    click(&mut visual, "obsidian-save-new");

    assert_eq!(read(folder.path(), "a.md"), format!("x{A}"));
    window
        .update(&mut visual, |page, _, cx| {
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert!(!page.orphaned(cx));
            assert!(page.vault.read(cx).index().unwrap().note("a.md").is_some());
            let editor = kept.read(cx);
            assert!(!editor.is_dirty());
            assert_eq!(editor.path, folder.path().join("a.md").to_string_lossy());
        })
        .unwrap();
    assert!(visual.debug_bounds("obsidian-orphan").is_none());

    // The editor carries on at the note it was saved as.
    type_into(window, &mut visual, "z");
    window
        .update(&mut visual, |_, _, cx| {
            kept.update(cx, |editor, cx| editor.save(cx))
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(read(folder.path(), "a.md"), format!("xz{A}"));
}

#[gpui::test]
fn a_saved_copy_survives_a_publish_that_predates_it(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    let kept = orphan_a(folder.path(), &vault, window, &mut visual);
    // A walk is in flight and reads the folder before the draft is written.
    let walk = vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    let (generation, before) = vault.read_with(&visual, |vault, _| {
        (vault.generation, vault.index().unwrap())
    });
    // Save as new note writes the draft and adopts it while that walk still runs. This is
    // `ObsidianPage::save_orphan`'s background write done by hand, then its
    // `finish_save_orphan`: run by the scheduler, the walk's publish could land before the
    // save instead of after it.
    let text = kept.read_with(&visual, |editor, cx| {
        editor.input.read(cx).content.to_string()
    });
    let saved = save_new_note(folder.path(), "a.md", &text).unwrap();
    let document::Document::Text(document) =
        document::read_document(&folder.path().join(&saved)).unwrap()
    else {
        panic!("the saved note reads back as text");
    };
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_save_orphan(
                folder.path().to_path_buf(),
                kept.clone(),
                Ok((saved, document)),
                cx,
            )
        })
        .unwrap();

    // The walk publishes what it read, which predates the note: the page keeps it.
    vault.update(&mut visual, |vault, cx| {
        vault.finish_scan(generation, walk, Ok((*before).clone()), None, cx)
    });
    window
        .update(&mut visual, |page, _, cx| {
            assert!(page.vault.read(cx).index().unwrap().note("a.md").is_none());
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert_eq!(
                page.editor.as_ref().map(Entity::entity_id),
                Some(kept.entity_id())
            );
            assert!(!page.orphaned(cx));
            assert!(page.copy_rescan.is_some(), "the page still waits");
        })
        .unwrap();

    // The trailing walk lists the note, and the page stops waiting.
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, cx| {
            assert!(page.vault.read(cx).index().unwrap().note("a.md").is_some());
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert!(page.copy_rescan.is_none());
            assert!(!page.orphaned(cx));
            let editor = kept.read(cx);
            assert!(!editor.is_dirty());
            assert_eq!(editor.path, folder.path().join("a.md").to_string_lossy());
        })
        .unwrap();
}

#[gpui::test]
fn a_saved_copy_with_new_edits_stays_orphaned_across_a_vault_folder_round_trip(
    cx: &mut TestAppContext,
) {
    let first = vault_folder();
    let second = tempfile::tempdir().unwrap();
    let (vault, window, mut visual) = page(cx, first.path());
    let kept = orphan_a(first.path(), &vault, window, &mut visual);
    // Save as new note writes and adopts the draft; the walk its rescan starts has not run.
    window
        .update(&mut visual, |page, _, cx| page.save_orphan(cx))
        .unwrap();
    while window
        .update(&mut visual, |page, _, _| page.saving_copy)
        .unwrap()
    {
        assert!(visual.dispatcher.tick(false), "the copy is written");
    }
    let request = window
        .update(&mut visual, |page, _, _| page.copy_rescan)
        .unwrap()
        .expect("the page waits for its rescan");
    assert!(vault.read_with(&visual, |vault, _| vault.covered()) < request);

    // New edits, then the vault moves to another folder and back before either is scanned.
    window
        .update(&mut visual, |_, window, cx| {
            let input = kept.read(cx).input.clone();
            input.update(cx, |input, cx| {
                input.replace_text_in_range(None, "y", window, cx)
            });
        })
        .unwrap();
    let configure = |visual: &mut VisualTestContext, root: &Path| {
        vault.update(visual, |vault, cx| {
            vault.configure(Some(root.to_path_buf()), cx)
        })
    };
    configure(&mut visual, second.path());
    configure(&mut visual, first.path());
    window
        .update(&mut visual, |page, _, cx| {
            assert!(page.orphaned(cx), "the first folder is not scanned yet");
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert!(kept.read(cx).is_dirty());
            assert!(page.copy_rescan.is_none());
        })
        .unwrap();

    // The first folder's scan lists the saved note, and the draft is back on it.
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, cx| {
            assert!(!page.orphaned(cx));
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert!(kept.read(cx).is_dirty());
        })
        .unwrap();
}

#[gpui::test]
fn discard_edits_drops_the_orphaned_draft_and_its_selection(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    orphan_a(folder.path(), &vault, window, &mut visual);
    click(&mut visual, "obsidian-discard");
    window
        .update(&mut visual, |page, _, cx| {
            assert!(page.selected.is_none());
            assert!(page.editor.is_none());
            assert!(!page.has_unsaved_edits(cx));
            assert_eq!(page.mode, Mode::Preview);
        })
        .unwrap();
    let mut entries: Vec<_> = walk(folder.path());
    entries.sort();
    assert_eq!(entries, ["Projects", "Projects/b.md"]);
}

#[gpui::test]
fn a_new_vault_folder_orphans_a_draft_and_drops_a_clean_editor(cx: &mut TestAppContext) {
    let first = vault_folder();
    let second = tempfile::tempdir().unwrap();
    std::fs::write(second.path().join("a.md"), "another vault's a").unwrap();
    let (vault, window, mut visual) = page(cx, first.path());
    let configure = |visual: &mut VisualTestContext, root: &Path| {
        vault.update(visual, |vault, cx| {
            vault.configure(Some(root.to_path_buf()), cx)
        });
        visual.run_until_parked();
        visual.refresh().unwrap();
    };

    // A clean editor has nothing to keep.
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    configure(&mut visual, second.path());
    window
        .update(&mut visual, |page, _, _| {
            assert!(page.editor.is_none() && page.selected.is_none());
        })
        .unwrap();

    // A draft stays, orphaned, even though the new folder lists a note at the same path.
    configure(&mut visual, first.path());
    select(window, &mut visual, "a.md");
    edit(&mut visual);
    type_into(window, &mut visual, "x");
    let kept = editor(window, &mut visual).unwrap();
    configure(&mut visual, second.path());
    assert_orphaned(window, &mut visual, &kept);
    click(&mut visual, "obsidian-preview");
    window
        .update(&mut visual, |page, _, _| {
            assert!(
                page.loaded.is_none(),
                "the other vault's a.md is not this note"
            );
        })
        .unwrap();
    edit(&mut visual);

    // Save as new note writes into the vault as it is now, beside the note it must not
    // replace, and leaves the first vault alone.
    click(&mut visual, "obsidian-save-new");
    assert_eq!(read(second.path(), "a 1.md"), format!("x{A}"));
    assert_eq!(read(second.path(), "a.md"), "another vault's a");
    assert_eq!(read(first.path(), "a.md"), A);
    window
        .update(&mut visual, |page, _, cx| {
            assert_eq!(page.selected.as_deref(), Some("a 1.md"));
            assert!(!page.orphaned(cx));
            let editor = kept.read(cx);
            assert!(!editor.is_dirty());
            assert_eq!(editor.path, second.path().join("a 1.md").to_string_lossy());
        })
        .unwrap();
}

fn walk(root: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            found.push(
                path.strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
            if path.is_dir() {
                folders.push(path);
            }
        }
    }
    found
}

/// The tool as Obsidian 1.15.1 would report it, on a binary that does not exist: tests drive
/// the finish functions with canned results and never run it.
fn ready(vault: &Entity<Vault>, visual: &mut VisualTestContext, root: &Path) {
    let cli = Cli::new(
        PathBuf::from("/nonexistent/obsidian"),
        "0123456789abcdef".into(),
        root.to_path_buf(),
    );
    vault.update(visual, |vault, cx| {
        vault.set_cli_status(
            CliStatus::Ready {
                cli: Arc::new(cli),
                version: "1.15.1".into(),
            },
            cx,
        )
    });
    visual.run_until_parked();
}

/// Obsidian's "Automatically update internal links" for the vault at `root`.
fn links_setting(root: &Path, on: bool) {
    std::fs::create_dir_all(root.join(".obsidian")).unwrap();
    let app = format!(r#"{{"alwaysUpdateLinks":{on}}}"#);
    std::fs::write(root.join(".obsidian/app.json"), app).unwrap();
}

fn relocate_gate(
    window: WindowHandle<ObsidianPage>,
    visual: &mut VisualTestContext,
) -> Result<(), &'static str> {
    window
        .update(visual, |page, _, cx| page.relocate_gate(cx))
        .unwrap()
}

/// Whether the inline Rename field or the Move menu is open.
fn relocating_controls(
    window: WindowHandle<ObsidianPage>,
    visual: &mut VisualTestContext,
) -> (bool, bool) {
    window
        .update(visual, |page, _, _| {
            (
                page.actions.rename.is_some(),
                page.actions.move_menu.is_some(),
            )
        })
        .unwrap()
}

#[gpui::test]
fn rename_and_move_are_disabled_until_links_update_automatically(cx: &mut TestAppContext) {
    let folder = vault_folder();
    links_setting(folder.path(), false);
    let (vault, window, mut visual) = page(cx, folder.path());
    ready(&vault, &mut visual, folder.path());
    select(window, &mut visual, "a.md");
    assert_eq!(relocate_gate(window, &mut visual), Err(cli::LINKS_HINT));
    window
        .update(&mut visual, |page, _, cx| {
            // Today and Append to today rename nothing, so the setting does not hold them.
            assert_eq!(page.cli_gate(false, cx), Ok(()));
        })
        .unwrap();
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-rename");
    click(&mut visual, "obsidian-move");
    assert_eq!(relocating_controls(window, &mut visual), (false, false));

    // Turned on in Obsidian: the next walk reads it, and Rename opens its field on the stem.
    links_setting(folder.path(), true);
    vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    visual.run_until_parked();
    assert_eq!(relocate_gate(window, &mut visual), Ok(()));
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-rename");
    window
        .update(&mut visual, |page, _, cx| {
            let (_, field, _) = page.actions.rename.as_ref().expect("the field opens");
            assert_eq!(field.read(cx).content.as_ref(), "a");
        })
        .unwrap();
}

#[gpui::test]
fn rename_and_move_are_disabled_while_the_open_note_has_unsaved_edits(cx: &mut TestAppContext) {
    let folder = vault_folder();
    links_setting(folder.path(), true);
    let (vault, window, mut visual) = page(cx, folder.path());
    ready(&vault, &mut visual, folder.path());
    select(window, &mut visual, "a.md");
    assert_eq!(relocate_gate(window, &mut visual), Ok(()));

    // The note would move under the editor, and a later save would write the old path back.
    edit(&mut visual);
    type_into(window, &mut visual, "x");
    assert_eq!(relocate_gate(window, &mut visual), Err(DIRTY_HINT));
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-rename");
    click(&mut visual, "obsidian-move");
    assert_eq!(relocating_controls(window, &mut visual), (false, false));

    // Saved, the note can move again.
    let kept = editor(window, &mut visual).unwrap();
    window
        .update(&mut visual, |_, _, cx| {
            kept.update(cx, |editor, cx| editor.save(cx))
        })
        .unwrap();
    visual.run_until_parked();
    assert_eq!(relocate_gate(window, &mut visual), Ok(()));
}

/// `Projects/Idea.md` beside the usual notes, selected.
fn idea_selected(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<Vault>,
    WindowHandle<ObsidianPage>,
    VisualTestContext,
) {
    let folder = vault_folder();
    std::fs::write(folder.path().join("Projects/Idea.md"), "# Idea").unwrap();
    let (vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, "Projects/Idea.md");
    (folder, vault, window, visual)
}

#[gpui::test]
fn a_renamed_note_is_selected_at_its_new_path_once_a_covering_scan_lists_it(
    cx: &mut TestAppContext,
) {
    let (folder, vault, window, mut visual) = idea_selected(cx);
    // A walk is in flight and reads the folder before the rename.
    let walk = vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    let (generation, before) = vault.read_with(&visual, |vault, _| {
        (vault.generation, vault.index().unwrap())
    });
    // What Obsidian did; the tool answered with the new path.
    std::fs::rename(
        folder.path().join("Projects/Idea.md"),
        folder.path().join("Projects/Idea2.md"),
    )
    .unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_relocate(
                folder.path(),
                "Projects/Idea.md",
                Ok("Projects/Idea2.md".into()),
                cx,
            )
        })
        .unwrap();
    // The walk publishes what it read before the rename: nothing is selected at the new path yet.
    vault.update(&mut visual, |vault, cx| {
        vault.finish_scan(generation, walk, Ok((*before).clone()), None, cx)
    });
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/Idea.md"));
            assert!(page.pending_open.is_some(), "the page still waits");
        })
        .unwrap();

    // The trailing walk lists the new path, and the selection follows the note there.
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/Idea2.md"));
            assert_eq!(page.mode, Mode::Preview);
            assert!(page.pending_open.is_none());
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("Projects/Idea2.md: # Idea")
    );
}

#[gpui::test]
fn a_renamed_note_stays_shown_until_the_covering_scan_selects_its_new_path(
    cx: &mut TestAppContext,
) {
    let (folder, vault, window, mut visual) = idea_selected(cx);
    // A walk is in flight and reads the folder after the rename, but started before the tool
    // answered: it lists the new path and not the old one, and does not cover the page's rescan.
    let walk = vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    let generation = vault.read_with(&visual, |vault, _| vault.generation);
    std::fs::rename(
        folder.path().join("Projects/Idea.md"),
        folder.path().join("Projects/Idea2.md"),
    )
    .unwrap();
    let after = foundry_core::obsidian::scan(
        folder.path(),
        foundry_core::obsidian::MAX_ENTRIES,
        &std::sync::atomic::AtomicBool::new(false),
    )
    .unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_relocate(
                folder.path(),
                "Projects/Idea.md",
                Ok("Projects/Idea2.md".into()),
                cx,
            )
        })
        .unwrap();
    vault.update(&mut visual, |vault, cx| {
        vault.finish_scan(generation, walk, after, None, cx)
    });
    // The note keeps showing as it was rather than an empty pane while the page waits.
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/Idea.md"));
            assert!(!page.show_list);
            assert!(page.pending_open.is_some(), "the page still waits");
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("Projects/Idea.md: # Idea")
    );

    // The trailing walk covers the rescan, and the selection moves to the new path in one step.
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/Idea2.md"));
            assert!(page.pending_open.is_none());
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("Projects/Idea2.md: # Idea")
    );
}

/// `Projects/Idea.md` selected with its Rename field open and its rename running: Obsidian
/// has moved the file to `Projects/Idea2.md` and not answered yet. The running call is set
/// directly; a real one would finish at the first parked run.
fn idea_renaming(
    cx: &mut TestAppContext,
) -> (
    tempfile::TempDir,
    Entity<Vault>,
    WindowHandle<ObsidianPage>,
    VisualTestContext,
) {
    let folder = vault_folder();
    links_setting(folder.path(), true);
    std::fs::write(folder.path().join("Projects/Idea.md"), "# Idea").unwrap();
    let (vault, window, mut visual) = page(cx, folder.path());
    ready(&vault, &mut visual, folder.path());
    select(window, &mut visual, "Projects/Idea.md");
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-rename");
    window
        .update(&mut visual, |page, _, _| {
            page.actions.relocating = Some("Projects/Idea.md".into())
        })
        .unwrap();
    std::fs::rename(
        folder.path().join("Projects/Idea.md"),
        folder.path().join("Projects/Idea2.md"),
    )
    .unwrap();
    (folder, vault, window, visual)
}

#[gpui::test]
fn a_walk_that_misses_a_note_while_its_rename_runs_keeps_the_note_and_its_field(
    cx: &mut TestAppContext,
) {
    let (folder, vault, window, mut visual) = idea_renaming(cx);
    // The vault's watch rescans before the tool answers; the walk no longer lists the old path.
    vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/Idea.md"));
            assert!(!page.show_list);
            assert!(page.actions.rename.is_some(), "the Rename field stays");
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("Projects/Idea.md: # Idea")
    );

    // The tool answers, and the selection follows the note to its new path.
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_relocate(
                folder.path(),
                "Projects/Idea.md",
                Ok("Projects/Idea2.md".into()),
                cx,
            )
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/Idea2.md"));
            assert!(page.actions.rename.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn a_failed_rename_whose_note_left_its_path_lets_the_selection_go(cx: &mut TestAppContext) {
    let (folder, vault, window, mut visual) = idea_renaming(cx);
    vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    visual.run_until_parked();
    // The tool failed after the file moved (its deadline passed, say): nothing will select the
    // note at its new path, so a fresh walk decides what is left to show.
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_relocate(
                folder.path(),
                "Projects/Idea.md",
                Err("timed out".into()),
                cx,
            )
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected, None);
            assert!(page.show_list);
        })
        .unwrap();
}

#[gpui::test]
fn text_typed_while_an_append_runs_stays_in_the_field(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    ready(&vault, &mut visual, folder.path());
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-append");
    let field = window
        .update(&mut visual, |page, _, _| {
            page.actions
                .append
                .as_ref()
                .expect("the popover's field")
                .input
                .clone()
        })
        .unwrap();
    let set = |visual: &mut VisualTestContext, text: &str| {
        let text = text.to_owned();
        field.update(visual, |field, cx| field.set_text(text, cx));
    };
    let finish = |visual: &mut VisualTestContext, submitted: &str| {
        window
            .update(visual, |page, _, cx| {
                page.actions.append.as_mut().unwrap().pending = true;
                page.finish_append(folder.path(), submitted, Ok(()), cx);
            })
            .unwrap();
    };

    // A second line typed while the first was being added is the user's next draft.
    set(&mut visual, "second line");
    finish(&mut visual, "first line");
    assert_eq!(
        field.read_with(&visual, |field, _| field.content.to_string()),
        "second line"
    );

    // Untouched since Enter, the field empties for the next entry.
    finish(&mut visual, "second line");
    assert_eq!(
        field.read_with(&visual, |field, _| field.content.to_string()),
        ""
    );
    window
        .update(&mut visual, |page, _, _| {
            assert!(page.actions.append.as_ref().unwrap().added)
        })
        .unwrap();
}

#[gpui::test]
fn a_rename_that_finishes_after_the_user_moved_on_keeps_their_selection(cx: &mut TestAppContext) {
    let (folder, vault, window, mut visual) = idea_selected(cx);
    // The user picks another note while the rename runs.
    select(window, &mut visual, "a.md");
    std::fs::rename(
        folder.path().join("Projects/Idea.md"),
        folder.path().join("Projects/Idea2.md"),
    )
    .unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_relocate(
                folder.path(),
                "Projects/Idea.md",
                Ok("Projects/Idea2.md".into()),
                cx,
            )
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert!(page.pending_open.is_none());
            assert_eq!(page.selected.as_deref(), Some("a.md"));
        })
        .unwrap();
    // The vault was read again, so the list shows the new name.
    vault.read_with(&visual, |vault, _| {
        let index = vault.index().unwrap();
        assert!(index.note("Projects/Idea2.md").is_some());
        assert!(index.note("Projects/Idea.md").is_none());
    });
}

#[gpui::test]
fn today_selects_the_daily_note_once_a_covering_scan_lists_it(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    // A walk is in flight and reads the folder before Obsidian creates today's note.
    let walk = vault.update(&mut visual, |vault, cx| vault.rescan(cx));
    let (generation, before) = vault.read_with(&visual, |vault, _| {
        (vault.generation, vault.index().unwrap())
    });
    std::fs::write(folder.path().join("2026-12-03.md"), "# Today").unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_today(folder.path(), None, Ok("2026-12-03.md".into()), cx)
        })
        .unwrap();
    vault.update(&mut visual, |vault, cx| {
        vault.finish_scan(generation, walk, Ok((*before).clone()), None, cx)
    });
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected, None);
            assert!(page.pending_open.is_some(), "the page still waits");
        })
        .unwrap();

    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("2026-12-03.md"));
            assert_eq!(page.mode, Mode::Preview);
            assert!(page.pending_open.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn a_note_picked_after_the_tool_answered_stays_selected(cx: &mut TestAppContext) {
    let (folder, vault, window, mut visual) = idea_selected(cx);
    std::fs::rename(
        folder.path().join("Projects/Idea.md"),
        folder.path().join("Projects/Idea2.md"),
    )
    .unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_relocate(
                folder.path(),
                "Projects/Idea.md",
                Ok("Projects/Idea2.md".into()),
                cx,
            );
            assert!(
                page.pending_open.is_some(),
                "the page waits for the new path"
            );
        })
        .unwrap();
    // The user picks another note before a scan lists the new path; that scan then publishes.
    select(window, &mut visual, "a.md");
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("a.md"));
            assert!(page.pending_open.is_none());
        })
        .unwrap();
    vault.read_with(&visual, |vault, _| {
        assert!(vault.index().unwrap().note("Projects/Idea2.md").is_some())
    });
}

#[gpui::test]
fn today_finishing_after_the_user_moved_on_only_rescans(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    // Today was pressed on `a.md`; the user picked another note while Obsidian answered.
    select(window, &mut visual, "a.md");
    select(window, &mut visual, "Projects/b.md");
    std::fs::write(folder.path().join("2026-12-03.md"), "# Today").unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_today(folder.path(), Some("a.md"), Ok("2026-12-03.md".into()), cx)
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/b.md"));
            assert!(page.pending_open.is_none());
        })
        .unwrap();
    // The vault was read again, so the list shows the daily note.
    vault.read_with(&visual, |vault, _| {
        assert!(vault.index().unwrap().note("2026-12-03.md").is_some())
    });
}

#[gpui::test]
fn a_new_note_is_a_later_choice_than_a_note_still_waiting(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (_vault, window, mut visual) = page(cx, folder.path());
    std::fs::write(folder.path().join("2026-12-03.md"), "# Today").unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_today(folder.path(), None, Ok("2026-12-03.md".into()), cx);
            assert!(page.pending_open.is_some());
            page.new_note(cx);
            assert!(page.pending_open.is_none(), "+ replaces the wait");
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Untitled.md"));
            assert_eq!(page.mode, Mode::Edit);
        })
        .unwrap();
}

#[gpui::test]
fn a_new_note_created_after_the_user_moved_on_stays_in_the_list(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    // + was pressed on `a.md`; the user picked another note before the note was written.
    select(window, &mut visual, "a.md");
    select(window, &mut visual, "Projects/b.md");
    std::fs::write(folder.path().join("Untitled.md"), "").unwrap();
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_new_note(folder.path(), Some("a.md"), Ok("Untitled.md".into()), cx)
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/b.md"));
            assert!(page.pending_open.is_none());
        })
        .unwrap();
    vault.read_with(&visual, |vault, _| {
        assert!(vault.index().unwrap().note("Untitled.md").is_some())
    });
}

#[gpui::test]
fn a_successful_append_clears_the_last_failure_in_the_list(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    ready(&vault, &mut visual, folder.path());
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-append");
    window
        .update(&mut visual, |page, window, cx| {
            page.close_append(window, cx);
            page.actions.append.as_mut().unwrap().pending = true;
            page.finish_append(folder.path(), "x", Err("boom".into()), cx);
            assert_eq!(
                page.actions.today_error.as_deref(),
                Some("Couldn't add to today's note: boom")
            );
            page.actions.append.as_mut().unwrap().pending = true;
            page.finish_append(folder.path(), "y", Ok(()), cx);
            assert_eq!(page.actions.today_error, None);
        })
        .unwrap();
}

#[gpui::test]
fn a_rename_or_move_whose_gate_closed_after_it_opened_says_why(cx: &mut TestAppContext) {
    let folder = vault_folder();
    links_setting(folder.path(), true);
    std::fs::write(folder.path().join("Projects/Idea.md"), "# Idea").unwrap();
    let (vault, window, mut visual) = page(cx, folder.path());
    ready(&vault, &mut visual, folder.path());
    select(window, &mut visual, "Projects/Idea.md");
    let links = |visual: &mut VisualTestContext, on: bool| {
        links_setting(folder.path(), on);
        vault.update(visual, |vault, cx| vault.rescan(cx));
        visual.run_until_parked();
        visual.refresh().unwrap();
    };
    let error = |visual: &mut VisualTestContext| {
        window
            .update(visual, |page, _, _| page.actions.relocate_error.clone())
            .unwrap()
    };
    let hint = Some(("Projects/Idea.md".to_string(), cli::LINKS_HINT.into()));

    // The Rename field opened; the links setting went off before Enter.
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-rename");
    let field = window
        .update(&mut visual, |page, _, _| {
            page.actions.rename.as_ref().unwrap().1.clone()
        })
        .unwrap();
    field.update(&mut visual, |field, cx| field.set_text("Idea2".into(), cx));
    links(&mut visual, false);
    visual.simulate_keystrokes("enter");
    visual.run_until_parked();
    assert_eq!(error(&mut visual), hint);
    window
        .update(&mut visual, |page, window, cx| {
            assert!(page.actions.relocating.is_none());
            page.cancel_rename(window, cx);
            page.actions.relocate_error = None;
        })
        .unwrap();

    // The Move menu opened; the setting went off before a folder was picked.
    links(&mut visual, true);
    click(&mut visual, "obsidian-move");
    let menu = window
        .update(&mut visual, |page, _, _| {
            page.actions.move_menu.as_ref().unwrap().0.clone()
        })
        .unwrap();
    links(&mut visual, false);
    menu.update(&mut visual, |_, cx| {
        cx.emit(MenuEvent::Picked("folder:".into(), None))
    });
    visual.run_until_parked();
    assert_eq!(error(&mut visual), hint);
    assert!(folder.path().join("Projects/Idea.md").is_file());
}

#[gpui::test]
fn showing_the_page_checks_the_tool_again(cx: &mut TestAppContext) {
    cx.update(crate::input::bind);
    let folder = vault_folder();
    let vault = cx.new(|_| Vault::default());
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let state =
        |cx: &mut VisualTestContext| vault.read_with(cx, |vault, _| format!("{:?}", vault.cli()));
    // Obsidian's command line was turned on after launch: opening the page finds it.
    vault.update(cx, |vault, _| {
        vault.simulate_cli_check(|_| (CliStatus::NotAVault, None))
    });
    let owner = vault.clone();
    let window = cx.add_window(move |_, cx| ObsidianPage::new(owner, cx));
    let mut visual = VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    assert_eq!(state(&mut visual), "NotAVault");

    // Hidden, the page asks nothing; shown again, it checks once more.
    vault.update(&mut visual, |vault, _| {
        vault.simulate_cli_check(|_| (CliStatus::Missing, None))
    });
    window
        .update(&mut visual, |page, _, cx| page.set_active(false, cx))
        .unwrap();
    visual.run_until_parked();
    assert_eq!(state(&mut visual), "NotAVault");
    window
        .update(&mut visual, |page, _, cx| page.set_active(true, cx))
        .unwrap();
    visual.run_until_parked();
    assert_eq!(state(&mut visual), "Missing");
}

#[gpui::test]
fn full_text_results_from_a_stale_query_are_dropped(cx: &mut TestAppContext) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    let full_text =
        |visual: &mut VisualTestContext| window.update(visual, |page, _, _| page.actions.full_text);
    // Without the tool, "Search in notes" stays off.
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-search-notes");
    assert!(!full_text(&mut visual).unwrap());

    ready(&vault, &mut visual, folder.path());
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-search-notes");
    assert!(full_text(&mut visual).unwrap());
    window
        .update(&mut visual, |page, _, cx| {
            page.query
                .update(cx, |query, cx| query.set_text("Body".into(), cx))
        })
        .unwrap();
    visual.run_until_parked();
    let generation = window
        .update(&mut visual, |page, _, _| {
            assert!(page.actions.search_pending);
            page.actions.search_generation
        })
        .unwrap();
    let hit = || SearchHit {
        path: "Projects/b.md".into(),
        lines: vec![(3, "Body of b.".into())],
    };

    // An earlier query's answer lands after the query changed: nothing changes.
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_search(generation - 1, folder.path(), Ok(vec![hit()]), cx);
            assert!(page.actions.hits.is_none());
            assert!(page.actions.search_pending);
        })
        .unwrap();

    // The current query's answer shows, and its row selects the note.
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_search(generation, folder.path(), Ok(vec![hit()]), cx);
            assert!(!page.actions.search_pending);
            assert_eq!(page.actions.hits, Some(Ok(vec![hit()])));
        })
        .unwrap();
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-hit-Projects/b.md");
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some("Projects/b.md"))
        })
        .unwrap();
}

/// A vault whose `Café.md` is stored decomposed on disk (as macOS file names may be), while
/// Obsidian answers with the composed spelling.
fn decomposed_vault() -> tempfile::TempDir {
    let folder = vault_folder();
    std::fs::write(folder.path().join("Cafe\u{301}.md"), "# Cafe").unwrap();
    folder
}

const COMPOSED: &str = "Caf\u{e9}.md";
const DECOMPOSED: &str = "Cafe\u{301}.md";

#[gpui::test]
fn a_search_hit_naming_the_composed_path_selects_the_note_listed_decomposed(
    cx: &mut TestAppContext,
) {
    let folder = decomposed_vault();
    let (vault, window, mut visual) = page(cx, folder.path());
    ready(&vault, &mut visual, folder.path());
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-search-notes");
    vault.read_with(&visual, |vault, _| {
        let index = vault.index().unwrap();
        assert!(
            index.note(DECOMPOSED).is_some(),
            "the scan keeps the disk spelling"
        );
        assert!(index.note(COMPOSED).is_none());
    });
    window
        .update(&mut visual, |page, _, cx| {
            page.query
                .update(cx, |query, cx| query.set_text("Cafe".into(), cx))
        })
        .unwrap();
    visual.run_until_parked();
    let generation = window
        .update(&mut visual, |page, _, _| page.actions.search_generation)
        .unwrap();
    let hit = |path: &str| SearchHit {
        path: path.into(),
        lines: vec![(1, "# Cafe".into())],
    };
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_search(
                generation,
                folder.path(),
                Ok(vec![hit(COMPOSED), hit("Elsewhere.md")]),
                cx,
            );
            // The row names the note as the list does; a path the list lacks stays as given.
            assert_eq!(
                page.actions.hits,
                Some(Ok(vec![hit(DECOMPOSED), hit("Elsewhere.md")]))
            );
        })
        .unwrap();
    visual.refresh().unwrap();
    click(&mut visual, "obsidian-hit-Cafe\u{301}.md");
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some(DECOMPOSED));
        })
        .unwrap();
    assert_eq!(
        loaded(window, &mut visual).as_deref(),
        Some("Cafe\u{301}.md: # Cafe")
    );
}

#[gpui::test]
fn selecting_a_composed_path_selects_the_note_the_list_holds(cx: &mut TestAppContext) {
    let folder = decomposed_vault();
    let (_vault, window, mut visual) = page(cx, folder.path());
    select(window, &mut visual, COMPOSED);
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some(DECOMPOSED));
        })
        .unwrap();
}

#[gpui::test]
fn today_naming_the_composed_path_opens_the_note_listed_decomposed(cx: &mut TestAppContext) {
    let folder = decomposed_vault();
    let (_vault, window, mut visual) = page(cx, folder.path());
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_today(folder.path(), None, Ok(COMPOSED.into()), cx)
        })
        .unwrap();
    visual.run_until_parked();
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some(DECOMPOSED));
            assert!(page.pending_open.is_none());
        })
        .unwrap();
}

#[gpui::test]
fn a_pending_open_in_the_composed_form_opens_when_the_publish_lists_it_decomposed(
    cx: &mut TestAppContext,
) {
    let folder = vault_folder();
    let (vault, window, mut visual) = page(cx, folder.path());
    // A rename's answer arrives before the note is listed.
    window
        .update(&mut visual, |page, _, cx| {
            page.finish_today(folder.path(), None, Ok(COMPOSED.into()), cx)
        })
        .unwrap();
    std::fs::write(folder.path().join(DECOMPOSED), "# Cafe").unwrap();
    visual.run_until_parked();
    vault.read_with(&visual, |vault, _| {
        assert!(vault.index().unwrap().note(DECOMPOSED).is_some())
    });
    window
        .update(&mut visual, |page, _, _| {
            assert_eq!(page.selected.as_deref(), Some(DECOMPOSED));
            assert!(page.pending_open.is_none());
        })
        .unwrap();
}

#[test]
fn a_typed_name_becomes_the_new_stem_or_says_why_not() {
    use crate::obsidian::actions::new_stem;
    assert_eq!(new_stem("  Idea2 ", "Idea"), Ok(Some("Idea2".into())));
    // The note keeps its own extension, which the rename sends with the stem.
    assert_eq!(new_stem("Idea2.MD", "Idea"), Ok(Some("Idea2".into())));
    assert_eq!(
        new_stem("Next.js basics", "Idea"),
        Ok(Some("Next.js basics".into()))
    );
    // The same name, or none, leaves the note as it is.
    assert_eq!(new_stem("Idea", "Idea"), Ok(None));
    assert_eq!(new_stem("Idea.md", "Idea"), Ok(None));
    assert_eq!(new_stem("   ", "Idea"), Ok(None));
    // A rename never moves the note or hides it.
    assert!(new_stem("Archive/Idea", "Idea").is_err());
    assert!(new_stem("..\\Idea", "Idea").is_err());
    assert!(new_stem(".Idea", "Idea").is_err());
}
