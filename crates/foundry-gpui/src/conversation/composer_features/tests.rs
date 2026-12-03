use super::*;
use crate::composer::composer_completion::AttachPicked;
use foundry_core::composer::MAX_TEXT_ATTACHMENT_BYTES;
use foundry_core::store::Store;
use gpui::{TestAppContext, WindowHandle};

fn open_chat(
    store: Store,
    session: foundry_core::store::Session,
    cx: &mut TestAppContext,
) -> (WindowHandle<Conversation>, Entity<Conversation>) {
    let window = cx.update(|cx| {
        input::bind(cx);
        crate::popover::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| Conversation::new(session, Arc::new(std::sync::Mutex::new(store)), cx))
        })
        .unwrap()
    });
    let chat = window.root(cx).unwrap();
    cx.run_until_parked();
    (window, chat)
}

#[gpui::test]
fn picked_vault_notes_attach_and_follow_the_feature_switch(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().to_path_buf();
    let big = root.join("Big.md");
    std::fs::write(&big, "a".repeat(MAX_TEXT_ATTACHMENT_BYTES + 1)).unwrap();
    let small = root.join("Small.md");
    std::fs::write(&small, "small").unwrap();
    let vault = cx.update(|cx| {
        cx.set_global(foundry_ui::preferences::Preferences {
            obsidian: true,
            obsidian_vault: Some(root.display().to_string()),
            ..Default::default()
        });
        let vault = crate::obsidian::vault(cx);
        vault.update(cx, |vault, cx| vault.configure(Some(root.clone()), cx));
        vault
    });
    cx.run_until_parked();
    let index = vault.read_with(cx, |vault, _| vault.index().expect("scanned"));

    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/missing/vault-attach-test").unwrap();
    let (window, chat) = open_chat(store, session, cx);
    let completion = chat.read_with(cx, |chat, _| chat.completion.clone());
    let shown = |cx: &mut TestAppContext| completion.read_with(cx, |c, _| c.vault_for_test());
    // A new chat starts from the index the vault already holds.
    assert!(shown(cx).is_some_and(|shown| Arc::ptr_eq(&shown, &index)));

    // Picking a note attaches its file; the background read measures it.
    for path in [&big, &small] {
        completion.update(cx, |_, cx| cx.emit(AttachPicked(path.clone())));
        cx.run_until_parked();
    }
    chat.read_with(cx, |chat, _| {
        assert_eq!(chat.attachments, [big.clone(), small.clone()]);
        assert_eq!(
            chat.oversized,
            std::collections::HashSet::from([big.clone()])
        );
    });
    {
        // Only the oversized chip shows the notice.
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(
            visual
                .debug_bounds("composer-attachment-notice-0")
                .is_some()
        );
        assert!(
            visual
                .debug_bounds("composer-attachment-notice-1")
                .is_none()
        );
    }

    // Turning the feature off removes the composer's vault section; on restores it.
    cx.update(|cx| {
        cx.global_mut::<foundry_ui::preferences::Preferences>()
            .obsidian = false
    });
    cx.run_until_parked();
    assert!(shown(cx).is_none());
    cx.update(|cx| {
        cx.global_mut::<foundry_ui::preferences::Preferences>()
            .obsidian = true
    });
    cx.run_until_parked();
    assert!(shown(cx).is_some());

    // Each published scan reaches the composer.
    std::fs::write(root.join("New.md"), "new").unwrap();
    vault.update(cx, |vault, cx| vault.rescan(cx));
    cx.run_until_parked();
    let rescanned = vault.read_with(cx, |vault, _| vault.index().expect("rescanned"));
    assert!(!Arc::ptr_eq(&rescanned, &index));
    assert!(shown(cx).is_some_and(|shown| Arc::ptr_eq(&shown, &rescanned)));
}

#[gpui::test]
fn a_restored_draft_measures_its_attachments(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let small = folder.path().join("Small.md");
    std::fs::write(&small, "small").unwrap();
    let big = folder.path().join("Big.md");
    std::fs::write(&big, "a".repeat(MAX_TEXT_ATTACHMENT_BYTES + 1)).unwrap();
    let store = Store::test(Path::new(":memory:")).unwrap();
    let session = store.create("codex", "/missing/restore-test").unwrap();
    let file = |path: &PathBuf| serde_json::json!({"id": path, "path": path, "name": path.file_name().unwrap().to_string_lossy(), "kind": "file", "mimeType": "application/octet-stream", "size": 0});
    let payload = serde_json::json!({"cwd": "/missing/restore-test", "text": "read these", "selectionStart": 10, "selectionEnd": 10, "attachments": [file(&small), file(&big)], "mcpTags": []});
    store.save_composer_draft(session.id, 0, &payload).unwrap();

    // Opening the chat restores the draft, then measures it in the background.
    let (window, chat) = open_chat(store, session, cx);
    chat.read_with(cx, |chat, cx| {
        assert_eq!(chat.input.read(cx).content, "read these");
        assert_eq!(chat.attachments, [small.clone(), big.clone()]);
        assert_eq!(
            chat.oversized,
            std::collections::HashSet::from([big.clone()])
        );
    });
    {
        let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        visual.refresh().unwrap();
        assert!(
            visual
                .debug_bounds("composer-attachment-notice-0")
                .is_none()
        );
        assert!(
            visual
                .debug_bounds("composer-attachment-notice-1")
                .is_some()
        );
    }

    // The newest list wins: a list that changes while it is measured is measured again,
    // and the stale result never publishes.
    chat.update(cx, |chat, cx| {
        chat.attachments = vec![small.clone()];
        chat.remeasure_attachments(cx);
        assert!(
            chat.oversized.is_empty(),
            "entries for detached paths go at once"
        );
        chat.attachments = vec![big.clone(), small.clone()];
    });
    cx.run_until_parked();
    chat.read_with(cx, |chat, _| {
        assert_eq!(
            chat.oversized,
            std::collections::HashSet::from([big.clone()])
        );
    });
}
