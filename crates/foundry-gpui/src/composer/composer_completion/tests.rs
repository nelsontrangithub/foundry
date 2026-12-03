use super::*;
use gpui::{TestAppContext, WindowHandle};

#[test]
fn chip_notice_marks_only_oversized_text() {
    let cap = composer::MAX_TEXT_ATTACHMENT_BYTES as u64;
    assert_eq!(chip_notice(0, false), None);
    assert_eq!(chip_notice(cap, false), None);
    assert_eq!(
        chip_notice(cap + 1, false),
        Some("over 128 KB: the agent gets its path only")
    );
    assert_eq!(
        chip_notice(cap + 1, true),
        None,
        "images are never read as text"
    );
}

fn window(cx: &mut TestAppContext) -> WindowHandle<Completion> {
    let window = cx.update(|cx| {
        input::bind(cx);
        bind(cx);
        crate::popover::bind(cx);
        cx.open_window(Default::default(), |_, cx| {
            cx.new(|cx| {
                let input = cx.new(input::Input::new);
                let mut completion = Completion::new(input, "/not-a-real-project".into(), cx);
                completion.loaded = Some(Instant::now());
                completion
            })
        })
        .unwrap()
    });
    window
        .update(cx, |v, w, cx| w.focus(&v.input.focus_handle(cx), cx))
        .unwrap();
    cx.run_until_parked();
    window
}
#[gpui::test]
fn bot_chat_hides_session_mode_suggestions(cx: &mut TestAppContext) {
    let window = window(cx);
    for (query, label) in [
        ("/pla", "Plan mode"),
        ("/operator", "Operator"),
        ("/orchestrator", "Orchestrator"),
    ] {
        window
            .update(cx, |view, _, cx| {
                view.input
                    .update(cx, |input, cx| input.set_text(query.into(), cx))
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, _| {
                assert!(view.choices.iter().any(|choice| choice.label == label))
            })
            .unwrap();
    }
    window
        .update(cx, |view, _, cx| view.set_bot_chat(cx))
        .unwrap();
    for (query, label) in [
        ("/pla", "Plan mode"),
        ("/operator", "Operator"),
        ("/orchestrator", "Orchestrator"),
    ] {
        window
            .update(cx, |view, _, cx| {
                view.input
                    .update(cx, |input, cx| input.set_text(query.into(), cx))
            })
            .unwrap();
        cx.run_until_parked();
        window
            .update(cx, |view, _, _| {
                assert!(!view.choices.iter().any(|choice| choice.label == label))
            })
            .unwrap();
    }
}
#[gpui::test]
fn slash_accept_keeps_input_focus_and_does_not_submit(cx: &mut TestAppContext) {
    let window = window(cx);
    let submitted = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = submitted.clone();
    let _submission = window
        .update(cx, |v, _, cx| {
            cx.subscribe(&v.input, move |_, _, _: &input::Submitted, _| {
                count.set(count.get() + 1)
            })
        })
        .unwrap();
    window
        .update(cx, |v, _, cx| {
            v.input.update(cx, |i, cx| i.set_text("/pla".into(), cx))
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |v, w, cx| {
            assert_eq!(v.input.read(cx).content, "/plan ");
            assert!(v.token.is_none());
            assert!(v.input.focus_handle(cx).is_focused(w));
        })
        .unwrap();
    assert_eq!(submitted.get(), 0);
}
#[gpui::test]
fn compact_completion_inserts_a_local_command_without_mode_selection(cx: &mut TestAppContext) {
    let window = window(cx);
    window
        .update(cx, |view, _, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("/comp".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |view, _, cx| {
            assert_eq!(view.input.read(cx).content, "/compact ")
        })
        .unwrap();
}
#[gpui::test]
fn mcp_selection_replaces_the_command_and_only_present_tags_add_context(cx: &mut TestAppContext) {
    let window = window(cx);
    window
        .update(cx, |view, window, cx| {
            view.input
                .update(cx, |input, cx| input.set_text("/mcp".into(), cx));
            view.loading = true;
            view.mcp = vec![foundry_core::mcp::McpConnection {
                provider: "codex".into(),
                name: "docs".into(),
                scope: "project".into(),
                config_path: "/repo/config.toml".into(),
                transport: "stdio".into(),
                enabled: true,
            }];
            view.open_mcp(cx);
            view.pick(0, window, cx);
            assert_eq!(view.input.read(cx).content, "@mcp/docs ");
            assert!(
                view.prepare_prompt("Use @mcp/docs.")
                    .starts_with("MCP context: Use the configured server ")
            );
            assert_eq!(
                view.prepare_prompt("Use @mcp/docs-extra"),
                "Use @mcp/docs-extra"
            );
            assert_eq!(view.prepare_prompt("Ordinary request"), "Ordinary request");
            assert_eq!(view.prepare_prompt("> Use @mcp/docs"), "> Use @mcp/docs");
            assert_eq!(
                view.prepare_prompt("Quote:\n  > @mcp/docs\nOrdinary request"),
                "Quote:\n  > @mcp/docs\nOrdinary request"
            );
        })
        .unwrap();
}
#[gpui::test]
fn ime_composition_does_not_open_a_picker_or_send(cx: &mut TestAppContext) {
    use gpui::EntityInputHandler;
    let window = window(cx);
    window
        .update(cx, |v, w, cx| {
            v.input.update(cx, |i, cx| {
                i.replace_and_mark_text_in_range(None, "/pla", None, w, cx)
            })
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "enter");
    cx.run_until_parked();
    window
        .update(cx, |v, _, cx| {
            assert!(v.input.read(cx).is_composing());
            assert!(v.token.is_none());
            assert_eq!(v.input.read(cx).content, "/pla");
        })
        .unwrap();
}
#[gpui::test]
fn mention_accept_replaces_only_the_caret_token_and_escape_dismisses(cx: &mut TestAppContext) {
    let window = window(cx);
    window
        .update(cx, |v, _, cx| {
            v.files = vec![ProjectFile {
                name: "my file.rs".into(),
                relative: "src/my file.rs".into(),
                path: "/repo/src/my file.rs".into(),
            }];
            v.input.update(cx, |i, cx| {
                i.set_text("Use @my trailing".into(), cx);
                i.select_range(7..7, cx);
            });
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    window
        .update(cx, |v, _, cx| {
            assert_eq!(v.input.read(cx).content, "Use @\"src/my file.rs\" trailing");
            v.input.update(cx, |i, cx| i.set_text("@my".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "escape");
    cx.run_until_parked();
    window
        .update(cx, |v, _, cx| {
            assert_eq!(v.input.read(cx).content, "@my");
            assert!(v.token.is_none());
        })
        .unwrap();
}
/// A literal vault index rooted at `/vault`, as a scan leaves it.
fn vault_index(notes: &[(&str, u64)]) -> Arc<foundry_core::obsidian::VaultIndex> {
    Arc::new(foundry_core::obsidian::VaultIndex::new(
        "/vault".into(),
        notes
            .iter()
            .map(|(relative, bytes)| foundry_core::obsidian::VaultNote {
                relative: (*relative).into(),
                name: relative
                    .rsplit('/')
                    .next()
                    .unwrap()
                    .trim_end_matches(".md")
                    .into(),
                bytes: *bytes,
            })
            .collect(),
        Vec::new(),
        Vec::new(),
        false,
    ))
}
#[gpui::test]
fn vault_mention_attaches_the_note_and_removes_the_token(cx: &mut TestAppContext) {
    let window = window(cx);
    let picked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let record = picked.clone();
    let completion = window.root(cx).unwrap();
    let _picks = cx.update(|cx| {
        cx.subscribe(&completion, move |_, event: &AttachPicked, _| {
            record.borrow_mut().push(event.0.clone())
        })
    });
    window
        .update(cx, |v, _, cx| {
            v.set_vault(Some(vault_index(&[("Idea.md", 12)])), cx);
            v.input.update(cx, |i, cx| i.set_text("@ide".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    cx.simulate_keystrokes(window.into(), "tab");
    cx.run_until_parked();
    assert_eq!(
        *picked.borrow(),
        [std::path::PathBuf::from("/vault/Idea.md")]
    );
    window
        .update(cx, |v, w, cx| {
            assert!(!v.input.read(cx).content.contains("@ide"));
            assert!(v.token.is_none());
            assert!(v.input.focus_handle(cx).is_focused(w));
        })
        .unwrap();
}
#[gpui::test]
fn vault_section_is_absent_without_a_vault(cx: &mut TestAppContext) {
    let window = window(cx);
    let attachable = |v: &Completion| {
        v.choices
            .iter()
            .filter(|choice| choice.attach.is_some())
            .map(|choice| (choice.label.clone(), choice.detail.clone()))
            .collect::<Vec<_>>()
    };
    window
        .update(cx, |v, _, cx| {
            v.files = vec![ProjectFile {
                name: "idea.rs".into(),
                relative: "src/idea.rs".into(),
                path: "/repo/src/idea.rs".into(),
            }];
            v.input.update(cx, |i, cx| i.set_text("@ide".into(), cx));
        })
        .unwrap();
    cx.run_until_parked();
    window
        .update(cx, |v, _, cx| {
            assert_eq!(v.choices.len(), 1);
            assert!(attachable(v).is_empty());
            let big = composer::MAX_TEXT_ATTACHMENT_BYTES as u64 + 1;
            v.set_vault(
                Some(vault_index(&[("Idea.md", 12), ("Ideas/Big idea.md", big)])),
                cx,
            );
            // Vault rows follow the project files, with their folder and size notice.
            assert_eq!(v.choices[0].label, "idea.rs");
            assert!(v.choices[0].attach.is_none());
            let mut rows = attachable(v);
            rows.sort();
            assert_eq!(
                rows,
                [
                    (
                        "Big idea".to_owned(),
                        "Obsidian · Ideas · over 128 KB: the agent gets its path only".to_owned()
                    ),
                    ("Idea".to_owned(), "Obsidian".to_owned()),
                ]
            );
            assert!(
                v.choices[1..]
                    .iter()
                    .all(|choice| choice.file && choice.attach.is_some())
            );
            // Turning the feature off removes the section while the popover is open.
            v.set_vault(None, cx);
            assert!(attachable(v).is_empty());
            assert_eq!(v.choices.len(), 1);
        })
        .unwrap();
}
