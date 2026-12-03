use super::*;
use gpui::{EntityInputHandler, TestAppContext};

#[gpui::test]
fn explicit_conflict_save_keeps_the_draft_and_refreshes_only_the_disk_baseline(
    cx: &mut TestAppContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("draft.txt");
    std::fs::write(&path, "original\r\n").unwrap();
    let file = path.clone();
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            let git =
                cx.new(|cx| ProjectGit::new(directory.path().to_string_lossy().into_owned(), cx));
            cx.new(|cx| FileEditor::new(file.to_string_lossy().into_owned(), git, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |editor, w, cx| {
            editor.input.update(cx, |input, cx| {
                input.replace_text_in_range(None, "my draft", w, cx)
            });
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::write(&path, "external\r\n").unwrap();
    window.update(cx, |editor, _, cx| editor.save(cx)).unwrap();
    cx.run_until_parked();
    window
        .update(cx, |editor, _, cx| {
            assert!(editor.disk_changed);
            assert!(editor.dirty);
            assert!(editor.input.read(cx).content.contains("my draft"));
            editor.save_my_changes(cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |editor, _, cx| {
            assert!(!editor.dirty && !editor.disk_changed);
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                editor.input.read(cx).content.replace('\n', "\r\n")
            );
        })
        .unwrap();
}

#[gpui::test]
fn replace_is_one_undo_and_autosave_formats_with_original_encoding(cx: &mut TestAppContext) {
    let path =
        std::env::temp_dir().join(format!("foundry-editor-parity-{}.json", std::process::id()));
    let original = "\u{feff}{\"word\":\"hello\",\"other\":\"hello\"}\r\n";
    std::fs::write(&path, original).unwrap();
    cx.update(|cx| cx.set_global(foundry_ui::preferences::Preferences::default()));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            let git = cx
                .new(|cx| ProjectGit::new(std::env::temp_dir().to_string_lossy().into_owned(), cx));
            cx.new(|cx| FileEditor::new(path.to_string_lossy().into_owned(), git, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |e, w, cx| {
            e.open_search(w, cx);
            e.replace_open = true;
            e.search.update(cx, |i, cx| i.set_text("hello".into(), cx));
            e.replacement
                .update(cx, |i, cx| i.set_text("planet".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |e, _, cx| {
            assert_eq!(e.find_state.count(), 2);
            e.replace_matches(true, cx);
            let replaced = e.input.read(cx).content.clone();
            e.replace_matches(true, cx);
            assert_eq!(e.input.read(cx).content, replaced);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    window
        .update(cx, |e, w, cx| {
            assert!(e.dirty);
            e.dismiss_search(w, cx);
            w.dispatch_action(Box::new(input::Undo), cx);
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |e, w, cx| {
            assert!(!e.dirty);
            e.input.update(cx, |i, cx| i.select_range(0..0, cx));
            e.open_search(w, cx);
            assert!(matches!(e.find_state, FindState::Searching { .. }));
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |e, _, cx| {
            assert_eq!(e.find_state.count(), 2);
            e.replace_matches(true, cx);
        })
        .unwrap();
    cx.run_until_parked();
    cx.update(|cx| {
        cx.update_global::<foundry_ui::preferences::Preferences, _>(|p, _| p.autosave = true)
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_millis(999));
    cx.run_until_parked();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
    cx.executor().advance_clock(Duration::from_millis(1));
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "\u{feff}{ \"word\": \"planet\", \"other\": \"planet\" }\r\n"
    );
    window
        .update(cx, |e, _, _| assert!(!e.dirty && !e.saving))
        .unwrap();
    std::fs::remove_file(path).unwrap();
}

#[gpui::test]
fn autosave_refuses_external_edits_even_before_the_file_poll(cx: &mut TestAppContext) {
    let path = std::env::temp_dir().join(format!(
        "foundry-autosave-conflict-{}.txt",
        std::process::id()
    ));
    std::fs::write(&path, "original\n").unwrap();
    cx.update(|cx| {
        cx.set_global(foundry_ui::preferences::Preferences {
            autosave: true,
            ..Default::default()
        })
    });
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            let git = cx
                .new(|cx| ProjectGit::new(std::env::temp_dir().to_string_lossy().into_owned(), cx));
            cx.new(|cx| FileEditor::new(path.to_string_lossy().into_owned(), git, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |e, w, cx| {
            e.input
                .update(cx, |i, cx| i.replace_text_in_range(None, "draft ", w, cx))
        })
        .unwrap();
    cx.run_until_parked();
    std::fs::write(&path, "external\n").unwrap();
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    window
        .update(cx, |e, _, _| {
            assert!(e.dirty);
            assert!(e.error.as_ref().unwrap().contains("changed on disk"));
        })
        .unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external\n");
    std::fs::remove_file(path).unwrap();
}

#[gpui::test]
fn saving_a_clean_file_still_applies_the_format_on_save_preference(cx: &mut TestAppContext) {
    let path =
        std::env::temp_dir().join(format!("foundry-clean-format-{}.json", std::process::id()));
    std::fs::write(&path, "{\"value\":1}").unwrap();
    cx.update(|cx| cx.set_global(foundry_ui::preferences::Preferences::default()));
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            let git = cx
                .new(|cx| ProjectGit::new(std::env::temp_dir().to_string_lossy().into_owned(), cx));
            cx.new(|cx| FileEditor::new(path.to_string_lossy().into_owned(), git, cx))
        })
        .unwrap()
    });
    cx.run_until_parked();
    window
        .update(cx, |e, _, cx| {
            assert!(!e.dirty);
            e.save(cx);
        })
        .unwrap();
    cx.run_until_parked();
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "{ \"value\": 1 }\n"
    );
    std::fs::remove_file(path).unwrap();
}

#[gpui::test]
fn only_an_editor_built_without_git_takes_no_checkout(cx: &mut TestAppContext) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("note.md");
    std::fs::write(&path, "# Note").unwrap();
    let path = path.to_string_lossy().into_owned();
    let cwd = directory.path().to_string_lossy().into_owned();
    let catalog = cx.new(|_| crate::git_status::CheckoutCatalog::default());
    // Review's construction is unchanged: a ProjectGit naming no project still checks out the
    // working copy the file is in.
    let review = cx.new(|cx| {
        let git = cx.new(|cx| ProjectGit::shared(String::new(), catalog.clone(), cx));
        FileEditor::new_in_working_copy(path.clone(), cwd.clone(), git, false, cx)
    });
    let vault = cx.new(|cx| FileEditor::new_without_git(path.clone(), cwd.clone(), cx));
    cx.run_until_parked();
    cx.read(|cx| {
        assert!(review.read(cx).has_checkout());
        assert!(!vault.read(cx).has_checkout());
        assert_eq!(catalog.read(cx).live_checkouts(), 1);
        assert_eq!(vault.read(cx).input.read(cx).content.as_ref(), "# Note");
    });
}

/// A visible editor on a Markdown file with its heading's text selected, drawn until the
/// selection's menu would show. `owner` sets the editor up as its owner does.
fn markdown_editor_with_a_selection(
    cx: &mut TestAppContext,
    owner: fn(&mut FileEditor),
) -> (
    tempfile::TempDir,
    gpui::WindowHandle<FileEditor>,
    gpui::VisualTestContext,
) {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("note.md");
    std::fs::write(&path, "# Heading\n\nSome words here.\n").unwrap();
    let path = path.to_string_lossy().into_owned();
    let cwd = directory.path().to_string_lossy().into_owned();
    cx.update(|cx| {
        // Review's remembered mode would open Markdown rendered.
        cx.set_global(foundry_ui::preferences::Preferences {
            file_view_mode: "preview".into(),
            ..Default::default()
        });
        crate::input::bind(cx);
        bind(cx);
    });
    let window = cx.update(|cx| {
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let mut editor = FileEditor::new_without_git(path, cwd, cx);
                owner(&mut editor);
                editor.set_visible(true, cx);
                editor
            })
        })
        .unwrap()
    });
    let mut visual = gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    window
        .update(&mut visual, |editor, window, cx| {
            // Source view, as a user who picked Source would see it; a source-only editor
            // is already there.
            if editor.preview {
                editor.toggle_preview(window, cx);
            }
            window.focus(&editor.input.focus_handle(cx), cx);
            editor
                .input
                .update(cx, |input, cx| input.select_range(2..9, cx));
        })
        .unwrap();
    // Draw, deliver the frame the menu waits on to place itself, and draw again.
    for _ in 0..2 {
        visual.run_until_parked();
        visual.refresh().unwrap();
        visual.update(|window, cx| window.simulate_next_frame(cx));
    }
    visual.run_until_parked();
    visual.refresh().unwrap();
    (directory, window, visual)
}

fn file_view_mode(cx: &mut gpui::VisualTestContext) -> String {
    cx.update(|_, cx| {
        cx.global::<foundry_ui::preferences::Preferences>()
            .file_view_mode
            .clone()
    })
}

#[gpui::test]
fn owner_switches_hide_the_view_mode_control_and_add_to_chat(cx: &mut TestAppContext) {
    // With the defaults Review keeps: a Preview | Source control that remembers the choice,
    // and Add to chat on a selection.
    let (_folder, _, mut visual) = markdown_editor_with_a_selection(cx, |_| {});
    assert!(visual.debug_bounds("file-view-mode").is_some());
    assert!(visual.debug_bounds("file-add-to-chat").is_some());
    assert_eq!(
        file_view_mode(&mut visual),
        "source",
        "the control writes it"
    );

    // An owner that renders its own preview and has no chat to add to.
    let (_folder, window, mut visual) = markdown_editor_with_a_selection(cx, |editor| {
        editor.set_source_only(true);
        editor.set_add_to_chat(false);
    });
    assert!(visual.debug_bounds("file-view-mode").is_none());
    assert!(visual.debug_bounds("file-add-to-chat").is_none());
    window
        .update(&mut visual, |editor, window, cx| {
            assert!(
                !editor.preview,
                "Markdown opens in source despite the preference"
            );
            assert!(editor.input.read(cx).selection_range() == (2..9));
            editor.toggle_preview(window, cx);
            assert!(!editor.preview, "nothing switches it to the rendered view");
        })
        .unwrap();
    assert_eq!(file_view_mode(&mut visual), "preview", "never written");
}
