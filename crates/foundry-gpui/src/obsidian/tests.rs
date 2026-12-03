use super::*;
use foundry_core::obsidian::{
    MAX_ENTRIES, VaultIndex, VaultNote,
    cli::{self, Cli},
    saved_block,
};
use gpui::{AppContext, TestAppContext};
use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use vault::{CHECKING_HINT, CliStatus, action_gate, classify};

const UNAVAILABLE: &str = "Live refresh is unavailable for this folder.";

fn note(root: &Path, name: &str) {
    std::fs::write(root.join(name), "# note").unwrap();
}

/// A vault owner that never opens a real FSEvents stream, so tests do not
/// depend on native event timing. Counts `Changed` events from the call on.
fn owner(cx: &mut TestAppContext) -> (gpui::Entity<Vault>, Rc<RefCell<usize>>) {
    let (vault, changes) = quiet_owner(cx);
    vault.update(cx, |vault, _| vault.simulate_unavailable_watch());
    (vault, changes)
}

/// A vault owner whose watch opened but never reports, for tests about the watch being
/// kept. They drive `rescan` the way a delivered event would.
fn live_owner(cx: &mut TestAppContext) -> (gpui::Entity<Vault>, Rc<RefCell<usize>>) {
    let (vault, changes) = quiet_owner(cx);
    vault.update(cx, |vault, _| vault.simulate_silent_watch());
    (vault, changes)
}

fn quiet_owner(cx: &mut TestAppContext) -> (gpui::Entity<Vault>, Rc<RefCell<usize>>) {
    let vault = cx.new(|_| Vault::default());
    let changes = Rc::new(RefCell::new(0));
    let seen = changes.clone();
    cx.update(|cx| {
        cx.subscribe(&vault, move |_, _: &VaultEvent, _| *seen.borrow_mut() += 1)
            .detach();
    });
    (vault, changes)
}

#[gpui::test]
fn configure_scans_the_vault_and_publishes_one_index(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    note(folder.path(), "b.md");
    let (vault, changes) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    *changes.borrow_mut() = 0; // the configure itself announces the cleared index
    cx.run_until_parked();

    vault.read_with(cx, |vault, _| {
        let index = vault.index().expect("scanned");
        let names: Vec<_> = index
            .notes
            .iter()
            .map(|note| note.relative.as_str())
            .collect();
        assert_eq!(names, ["a.md", "b.md"]);
        // The seam stands in for a folder that cannot be watched; the scan still ran.
        assert_eq!(vault.error(), Some(UNAVAILABLE));
    });
    assert_eq!(*changes.borrow(), 1);
}

#[gpui::test]
fn a_superseded_scan_never_publishes(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    let (vault, changes) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    *changes.borrow_mut() = 0;

    let (before, covered) =
        vault.read_with(cx, |vault, _| (vault.index().unwrap(), vault.covered()));
    vault.update(cx, |vault, cx| {
        let stale = vault.generation - 1;
        let other = VaultIndex::new(
            folder.path().to_path_buf(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            false,
        );
        vault.finish_scan(stale, covered + 1, Ok(other), None, cx);
        vault.finish_scan(stale, covered + 1, Err("late".into()), None, cx);
    });
    vault.read_with(cx, |vault, _| {
        assert!(Arc::ptr_eq(&vault.index().unwrap(), &before));
        assert_eq!(vault.error(), Some(UNAVAILABLE));
        assert_eq!(vault.covered(), covered);
    });
    assert_eq!(*changes.borrow(), 0);
}

/// Run only background work, such as a walk, leaving its result unpublished.
fn run_background(cx: &mut TestAppContext) {
    while cx.dispatcher.tick(true) {}
}

fn note_names(vault: &gpui::Entity<Vault>, cx: &mut TestAppContext) -> Vec<String> {
    vault.read_with(cx, |vault, _| {
        let index = vault.index().expect("scanned");
        index.notes.iter().map(|n| n.relative.clone()).collect()
    })
}

/// Run the app until the walk in flight finishes, stopping before any walk it starts runs.
fn finish_walk(vault: &gpui::Entity<Vault>, cx: &mut TestAppContext) {
    let walk = vault
        .read_with(cx, |vault, _| vault.walk_cancel())
        .expect("a walk is in flight");
    let running = |cx: &mut TestAppContext| {
        vault.read_with(cx, |vault, _| {
            vault
                .walk_cancel()
                .is_some_and(|cancel| Arc::ptr_eq(&cancel, &walk))
        })
    };
    while running(cx) {
        assert!(cx.dispatcher.tick(false), "the walk in flight finishes");
    }
}

#[gpui::test]
fn rescans_while_a_walk_runs_fold_into_one_trailing_walk(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    let (vault, changes) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let walks = |cx: &mut TestAppContext| vault.read_with(cx, |vault, _| vault.walks());
    assert_eq!(walks(cx), 1);
    *changes.borrow_mut() = 0;

    let covered = |cx: &mut TestAppContext| vault.read_with(cx, |vault, _| vault.covered());

    // A walk reads the folder; its result is not published yet.
    let first = vault.update(cx, |vault, cx| vault.rescan(cx));
    run_background(cx);
    assert_eq!(walks(cx), 2);
    // A note lands after the walk read the folder, and the watch asks twice more.
    note(folder.path(), "b.md");
    let later = vault.update(cx, |vault, cx| {
        vault.rescan(cx);
        vault.rescan(cx)
    });
    assert!(later > first);
    assert_eq!(walks(cx), 2, "no second walk starts while one is in flight");

    // The running walk publishes what it read, which predates the note, and only then
    // does the one trailing walk start.
    finish_walk(&vault, cx);
    assert_eq!(*changes.borrow(), 1);
    assert_eq!(note_names(&vault, cx), ["a.md"]);
    assert_eq!(walks(cx), 3, "the requests fold into one trailing walk");
    assert_eq!(covered(cx), first);
    assert!(
        covered(cx) < later,
        "a reader waiting on the later request keeps waiting"
    );

    cx.run_until_parked();
    assert_eq!(*changes.borrow(), 2);
    assert_eq!(note_names(&vault, cx), ["a.md", "b.md"]);
    assert_eq!(covered(cx), later);
    assert_eq!(walks(cx), 3, "the trailing walk queues nothing more");
}

#[gpui::test]
fn sustained_rescans_publish_every_walk(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    let (vault, changes) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let walks = |cx: &mut TestAppContext| vault.read_with(cx, |vault, _| vault.walks());
    *changes.borrow_mut() = 0;

    // A long burst of file events: a change and a request arrive while every walk runs.
    vault.update(cx, |vault, cx| vault.rescan(cx));
    let mut expected = vec!["a.md".to_owned()];
    for round in 1..=4 {
        let name = format!("n{round}.md");
        note(folder.path(), &name);
        expected.push(name);
        let started = walks(cx);
        vault.update(cx, |vault, cx| vault.rescan(cx));
        assert_eq!(walks(cx), started, "no second walk starts while one runs");
        run_background(cx);
        finish_walk(&vault, cx);
        assert_eq!(*changes.borrow(), round, "the walk published");
        assert_eq!(note_names(&vault, cx), expected, "the index grows");
        assert_eq!(walks(cx), started + 1, "one trailing walk follows it");
    }

    // The burst ends: the last trailing walk publishes and nothing follows it.
    let started = walks(cx);
    cx.run_until_parked();
    assert_eq!(*changes.borrow(), 5);
    assert_eq!(note_names(&vault, cx), expected);
    assert_eq!(walks(cx), started);
    assert!(vault.read_with(cx, |vault, _| vault.walk_cancel().is_none()));
}

#[gpui::test]
fn a_new_folder_cancels_the_running_walk_and_scans_without_waiting(cx: &mut TestAppContext) {
    let first = tempfile::tempdir().unwrap();
    note(first.path(), "a.md");
    let second = tempfile::tempdir().unwrap();
    note(second.path(), "b.md");
    let (vault, _) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(first.path().to_path_buf()), cx)
    });
    cx.run_until_parked();

    vault.update(cx, |vault, cx| vault.rescan(cx));
    let cancel = vault
        .read_with(cx, |vault, _| vault.walk_cancel())
        .expect("a walk is in flight");
    vault.update(cx, |vault, cx| {
        vault.configure(Some(second.path().to_path_buf()), cx)
    });
    assert!(
        cancel.load(std::sync::atomic::Ordering::SeqCst),
        "the old folder's walk stops at its next folder"
    );
    // Nothing waits on the old walk: the new folder's scan starts once its watch opens.
    cx.run_until_parked();
    assert_eq!(note_names(&vault, cx), ["b.md"]);
    assert!(vault.read_with(cx, |vault, _| vault.walk_cancel().is_none()));
}

#[gpui::test]
fn a_walk_cancelled_by_a_new_folder_never_advances_covered(cx: &mut TestAppContext) {
    let first = tempfile::tempdir().unwrap();
    note(first.path(), "a.md");
    let second = tempfile::tempdir().unwrap();
    note(second.path(), "b.md");
    let (vault, _) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(first.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    // Every index published from here on, with the request it covers.
    let published = Rc::new(RefCell::new(Vec::new()));
    let seen = published.clone();
    cx.update(|cx| {
        cx.subscribe(&vault, move |vault, _: &VaultEvent, cx| {
            let vault = vault.read(cx);
            if let Some(index) = vault.index() {
                let names: Vec<_> = index.notes.iter().map(|n| n.relative.clone()).collect();
                seen.borrow_mut().push((vault.covered(), names));
            }
        })
        .detach();
    });

    // The walk has read the first folder and holds a result when the vault moves on.
    let request = vault.update(cx, |vault, cx| vault.rescan(cx));
    run_background(cx);
    assert!(vault.read_with(cx, |vault, _| vault.covered()) < request);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(second.path().to_path_buf()), cx)
    });
    cx.run_until_parked();

    // The only publish is the new folder's own scan, asked for when its watch opened.
    assert_eq!(
        *published.borrow(),
        [(request + 1, vec!["b.md".to_owned()])]
    );
}

#[gpui::test]
fn a_missing_root_reports_the_error_and_clears_the_index(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    let (vault, _) = live_owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    assert!(vault.read_with(cx, |vault, _| vault.index().is_some()));

    let missing = folder.path().join("gone");
    vault.update(cx, |vault, cx| vault.configure(Some(missing.clone()), cx));
    cx.run_until_parked();
    vault.read_with(cx, |vault, _| {
        assert!(vault.index().is_none());
        assert!(vault.error().unwrap().starts_with("Vault folder not found"));
        // The watch is kept on purpose: FSEvents opens a stream on a missing folder, so
        // the vault can recover by itself when the folder appears.
        assert!(vault.watching());
    });

    // The folder appears; a delivered root-changed event reopens and rescans.
    std::fs::create_dir(&missing).unwrap();
    note(&missing, "back.md");
    vault.update(cx, |vault, cx| vault.rescan(cx));
    cx.run_until_parked();
    vault.read_with(cx, |vault, _| {
        let index = vault.index().expect("recovered");
        assert_eq!(index.notes.len(), 1);
        assert!(vault.error().is_none());
        assert!(vault.watching());
    });
}

#[gpui::test]
fn configure_none_clears_the_index_and_stops_watching(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    let (vault, changes) = live_owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    vault.read_with(cx, |vault, _| {
        assert!(vault.watching() && vault.holds_tasks())
    });
    *changes.borrow_mut() = 0;

    vault.update(cx, |vault, cx| vault.rescan(cx));
    let cancel = vault
        .read_with(cx, |vault, _| vault.walk_cancel())
        .expect("a walk is in flight");
    vault.update(cx, |vault, cx| vault.configure(None, cx));
    assert!(cancel.load(std::sync::atomic::Ordering::SeqCst));
    vault.read_with(cx, |vault, _| {
        assert!(!vault.watching() && !vault.holds_tasks());
        assert!(vault.root().is_none());
        assert!(vault.index().is_none());
        assert!(vault.error().is_none());
    });
    assert_eq!(*changes.borrow(), 1);
    // A scan that was already running cannot publish into the cleared owner.
    cx.run_until_parked();
    assert_eq!(*changes.borrow(), 1);
}

#[gpui::test]
fn configuring_the_same_root_does_not_rescan(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    let (vault, changes) = owner(cx);
    let configure = |cx: &mut TestAppContext| {
        vault.update(cx, |vault, cx| {
            vault.configure(Some(folder.path().to_path_buf()), cx)
        })
    };
    configure(cx);
    cx.run_until_parked();
    let generation = vault.read_with(cx, |vault, _| vault.generation);
    *changes.borrow_mut() = 0;
    configure(cx);
    cx.run_until_parked();
    assert_eq!(vault.read_with(cx, |vault, _| vault.generation), generation);
    assert_eq!(*changes.borrow(), 0);
}

#[gpui::test]
fn a_same_size_edit_still_publishes(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("a.md"), "- [ ] todo").unwrap();
    let (vault, changes) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let before = vault.read_with(cx, |vault, _| vault.index().unwrap());
    *changes.borrow_mut() = 0;

    // Same length, so the index (names and sizes) is equal, yet the note changed.
    std::fs::write(folder.path().join("a.md"), "- [x] todo").unwrap();
    vault.update(cx, |vault, cx| vault.rescan(cx));
    cx.run_until_parked();
    let after = vault.read_with(cx, |vault, _| vault.index().unwrap());
    assert_eq!(*before, *after);
    assert_eq!(*changes.borrow(), 1);
}

#[gpui::test]
fn error_precedence_is_scan_then_truncation_then_unavailable_watch(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let (vault, _) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let (generation, covered) = vault.read_with(cx, |vault, _| (vault.generation, vault.covered()));
    let truncated = || {
        VaultIndex::new(
            folder.path().to_path_buf(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            true,
        )
    };
    let publish = |cx: &mut TestAppContext, result| {
        vault.update(cx, |vault, cx| {
            vault.finish_scan(generation, covered, result, None, cx)
        })
    };
    let error = |cx: &mut TestAppContext| vault.read_with(cx, |v, _| v.error().map(str::to_owned));

    publish(cx, Ok(truncated()));
    let truncation = format!("Showing the first {MAX_ENTRIES} entries; the vault has more.");
    assert_eq!(error(cx).as_deref(), Some(truncation.as_str()));
    assert!(
        vault.read_with(cx, |v, _| v.index().is_some()),
        "kept alongside"
    );

    publish(cx, Err("Vault folder not found: x".into()));
    assert_eq!(error(cx).as_deref(), Some("Vault folder not found: x"));
    assert!(vault.read_with(cx, |v, _| v.index().is_none()));

    // A healthy scan does not erase the standing watch problem.
    publish(cx, Ok(VaultIndex::default()));
    assert_eq!(error(cx).as_deref(), Some(UNAVAILABLE));
}

/// An index over `relatives`, given in the path order a scan leaves them in.
fn indexed(relatives: &[&str]) -> Arc<VaultIndex> {
    Arc::new(VaultIndex::new(
        PathBuf::new(),
        relatives
            .iter()
            .map(|relative| VaultNote {
                relative: (*relative).to_owned(),
                name: Path::new(relative)
                    .file_stem()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                bytes: 0,
            })
            .collect(),
        Vec::new(),
        Vec::new(),
        false,
    ))
}

#[gpui::test]
fn vault_note_picker_filters_and_picks_with_enter(cx: &mut TestAppContext) {
    cx.update(crate::input::bind);
    let index = indexed(&[
        "Daily/2026-12-01.md",
        "Inbox.md",
        "Projects/Foundry plan.md",
        "Projects/Foundry.md",
    ]);
    let source = index.clone();
    let window = cx.add_window(move |window, cx| {
        let picker = VaultNotePicker::new(source, cx);
        window.focus(&picker.search_focus(cx), cx);
        picker
    });
    // `Some(note)` for a pick, `None` for a dismissal.
    let events = Rc::new(RefCell::new(Vec::new()));
    let seen = events.clone();
    let _subscription = window
        .update(cx, |_, _, cx| {
            cx.subscribe(&cx.entity(), move |_, _, event: &NotePickerEvent, _| {
                seen.borrow_mut().push(match event {
                    NotePickerEvent::NotePicked(relative) => Some(relative.clone()),
                    NotePickerEvent::PickerDismissed => None,
                })
            })
        })
        .unwrap();
    let visual = &mut gpui::VisualTestContext::from_window(window.into(), cx);
    visual.run_until_parked();
    let rows = |visual: &mut gpui::VisualTestContext| {
        window
            .update(visual, |picker, _, _| {
                picker
                    .rows
                    .iter()
                    .map(|note| note.relative.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    let all: Vec<_> = index.notes.iter().map(|n| n.relative.clone()).collect();
    assert_eq!(rows(visual), all, "an empty query lists every note by path");

    visual.simulate_input("foundry");
    visual.run_until_parked();
    let ranked: Vec<_> = index
        .search("foundry", 50)
        .into_iter()
        .map(|n| n.relative.clone())
        .collect();
    assert_eq!(ranked.len(), 2);
    assert_eq!(rows(visual), ranked, "the query keeps the ranked matches");

    visual.simulate_keystrokes("down enter");
    visual.run_until_parked();
    assert_eq!(*events.borrow(), vec![Some(ranked[1].clone())]);

    visual.simulate_keystrokes("escape");
    visual.run_until_parked();
    assert_eq!(*events.borrow(), vec![Some(ranked[1].clone()), None]);
}

#[test]
fn saving_a_reply_appends_it_to_the_chosen_note() {
    use chrono::TimeZone as _;
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("Projects")).unwrap();
    let path = folder.path().join("Projects/Plan.md");
    std::fs::write(&path, "# Plan\n\nEarlier text.").unwrap();
    let at = chrono::Local
        .with_ymd_and_hms(2026, 12, 1, 9, 30, 0)
        .unwrap();

    // A conversation title may hold line breaks; the source line must stay one line.
    save_reply(
        folder.path(),
        "Projects/Plan.md",
        "The reply.\n",
        "Weekly\rplan\nreview",
        at,
    )
    .unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let block = saved_block("The reply.\n", "Weekly plan review", at);
    assert_eq!(text, format!("# Plan\n\nEarlier text.\n{block}"));
    assert!(
        text.lines()
            .any(|line| line == "— Foundry · Weekly plan review · 2026-12-01 09:30"),
        "{text:?}"
    );

    // A note that is not there is refused, never created.
    assert!(save_reply(folder.path(), "Missing.md", "x", "t", at).is_err());
    assert!(!folder.path().join("Missing.md").exists());
}

/// What the command line tool prints for every command while Obsidian is closed.
const NOT_RUNNING: &str =
    "The CLI is unable to find Obsidian. Please make sure Obsidian is running and try again.";

/// A handle on a binary that does not exist. Tests never run it.
fn fake_cli(root: &Path) -> Arc<Cli> {
    Arc::new(Cli::new(
        PathBuf::from("/nonexistent/obsidian"),
        "0123456789abcdef".into(),
        root.to_path_buf(),
    ))
}

#[test]
fn action_gate_explains_the_missing_prerequisite() {
    let cli = fake_cli(Path::new("/vault"));
    let ready = CliStatus::Ready {
        cli: cli.clone(),
        version: "1.15.1".into(),
    };
    let closed = CliStatus::NotRunning { cli };
    // Without a usable tool, its own prerequisite comes first, whatever the links setting.
    for links in [None, Some(false), Some(true)] {
        for needs_links in [false, true] {
            let gate = |status: &CliStatus| action_gate(status, links, needs_links);
            assert_eq!(gate(&CliStatus::Unchecked), Err(CHECKING_HINT));
            assert_eq!(gate(&CliStatus::Missing), Err(cli::INSTALL_HINT));
            assert_eq!(
                gate(&CliStatus::Old("1.12.7".into())),
                Err(cli::INSTALL_HINT)
            );
            assert_eq!(gate(&CliStatus::NotAVault), Err(cli::NOT_A_VAULT_HINT));
        }
    }
    // A ready tool, or one whose app was closed at the check (the action checks again), needs
    // the links setting on only for Rename and Move.
    for status in [&ready, &closed] {
        assert_eq!(action_gate(status, None, false), Ok(()));
        assert_eq!(action_gate(status, Some(false), false), Ok(()));
        assert_eq!(action_gate(status, None, true), Err(cli::LINKS_HINT));
        assert_eq!(action_gate(status, Some(false), true), Err(cli::LINKS_HINT));
        assert_eq!(action_gate(status, Some(true), true), Ok(()));
    }
}

#[test]
fn classify_reports_each_cli_state() {
    let root = Path::new("/vault");
    let binary = || Some(PathBuf::from("/usr/local/bin/obsidian"));
    let id = || Some("0123456789abcdef".to_owned());
    let unasked = |_: &Cli| -> Result<String, String> {
        panic!("the version is asked only with a binary and a vault id")
    };
    assert!(matches!(
        classify(None, id(), root, unasked),
        CliStatus::Missing
    ));
    assert!(matches!(
        classify(binary(), None, root, unasked),
        CliStatus::NotAVault
    ));

    let ready = classify(binary(), id(), root, |cli| {
        // The version is asked of this vault, by this binary, from this folder.
        let handle = format!("{cli:?}");
        for part in ["/usr/local/bin/obsidian", "0123456789abcdef", "/vault"] {
            assert!(handle.contains(part), "{handle}");
        }
        Ok("1.15.1".into())
    });
    assert!(
        matches!(&ready, CliStatus::Ready { version, .. } if version == "1.15.1"),
        "{ready:?}"
    );
    let newer = classify(binary(), id(), root, |_| Ok("1.16.0".into()));
    assert!(matches!(newer, CliStatus::Ready { .. }), "{newer:?}");
    let old = classify(binary(), id(), root, |_| Ok("1.12.7".into()));
    assert!(
        matches!(&old, CliStatus::Old(version) if version == "1.12.7"),
        "{old:?}"
    );
    let closed = classify(binary(), id(), root, |_| Err(NOT_RUNNING.into()));
    assert!(matches!(closed, CliStatus::NotRunning { .. }), "{closed:?}");
    // The tool's switch off in Obsidian, or any answer the check cannot use.
    for error in [
        "Obsidian CLI exited with 1",
        "Vault not found.",
        "Obsidian CLI returned unexpected version output",
    ] {
        let status = classify(binary(), id(), root, |_| Err(error.into()));
        assert!(matches!(status, CliStatus::Missing), "{error}: {status:?}");
    }
}

#[gpui::test]
fn an_action_while_obsidian_was_closed_checks_again_before_it_runs(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let (vault, _) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let closed = fake_cli(folder.path());
    let ran = Arc::new(AtomicBool::new(false));
    let run = |cx: &mut TestAppContext| {
        let ran = ran.clone();
        let task = vault.update(cx, |vault, cx| {
            vault.run_cli(
                move |_| {
                    ran.store(true, Ordering::SeqCst);
                    Ok(7)
                },
                cx,
            )
        });
        cx.foreground_executor().block_test(task)
    };

    // Obsidian is still closed: the action fails with the tool's own words and never runs.
    vault.update(cx, |vault, cx| {
        vault.simulate_cli_check(|root| {
            (
                CliStatus::NotRunning {
                    cli: fake_cli(root),
                },
                Some(NOT_RUNNING.into()),
            )
        });
        vault.set_cli_status(
            CliStatus::NotRunning {
                cli: closed.clone(),
            },
            cx,
        );
    });
    assert_eq!(run(cx), Err(NOT_RUNNING.to_owned()));
    assert!(!ran.load(Ordering::SeqCst));
    vault.read_with(cx, |vault, _| {
        assert!(
            matches!(vault.cli(), CliStatus::NotRunning { cli } if !Arc::ptr_eq(cli, &closed)),
            "the new check is published"
        )
    });

    // Obsidian is open now: the check publishes the ready tool, then the action runs.
    vault.update(cx, |vault, _| {
        vault.simulate_cli_check(|root| {
            (
                CliStatus::Ready {
                    cli: fake_cli(root),
                    version: "1.15.1".into(),
                },
                None,
            )
        })
    });
    assert_eq!(run(cx), Ok(7));
    assert!(ran.load(Ordering::SeqCst));
    vault.read_with(cx, |vault, _| {
        assert!(matches!(vault.cli(), CliStatus::Ready { .. }))
    });
}

#[gpui::test]
fn a_check_for_a_folder_no_longer_configured_never_publishes(cx: &mut TestAppContext) {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    let (vault, _) = owner(cx);
    // Each check names the folder it read, so a late one would show.
    vault.update(cx, |vault, _| {
        vault.simulate_cli_check(|root| (CliStatus::Old(root.display().to_string()), None))
    });
    let configure = |cx: &mut TestAppContext, root: &Path| {
        vault.update(cx, |vault, cx| {
            vault.configure(Some(root.to_path_buf()), cx)
        })
    };
    let checked = |cx: &mut TestAppContext| {
        vault.read_with(cx, |vault, _| match vault.cli() {
            CliStatus::Old(root) => Some(root.clone()),
            _ => None,
        })
    };

    // The folder's check is still running when the feature is turned off.
    configure(cx, first.path());
    vault.update(cx, |vault, cx| vault.configure(None, cx));
    cx.run_until_parked();
    vault.read_with(cx, |vault, _| {
        assert!(matches!(vault.cli(), CliStatus::Unchecked))
    });

    // The first folder's check is still running when the second folder is chosen.
    configure(cx, first.path());
    configure(cx, second.path());
    cx.run_until_parked();
    assert_eq!(checked(cx), Some(second.path().display().to_string()));

    // An action's check of the first folder ends after the vault moved on: it is not published.
    configure(cx, first.path());
    cx.run_until_parked();
    vault.update(cx, |vault, cx| {
        vault.set_cli_status(
            CliStatus::NotRunning {
                cli: fake_cli(first.path()),
            },
            cx,
        )
    });
    let task = vault.update(cx, |vault, cx| vault.run_cli(|_| Ok(()), cx));
    configure(cx, second.path());
    assert_eq!(
        cx.foreground_executor().block_test(task),
        Err(cli::INSTALL_HINT.to_owned())
    );
    cx.run_until_parked();
    assert_eq!(checked(cx), Some(second.path().display().to_string()));
}

#[gpui::test]
fn a_recheck_replaces_the_tools_state_and_the_links_setting(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    let (vault, _) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.simulate_cli_check(|_| (CliStatus::Missing, None));
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let state = |cx: &mut TestAppContext| {
        vault.read_with(cx, |vault, _| {
            (format!("{:?}", vault.cli()), vault.links_safe())
        })
    };
    assert_eq!(state(cx), ("Missing".into(), None));

    // In Obsidian, the command line and "Automatically update internal links" are turned on;
    // neither tells Foundry, and `.obsidian` is not watched.
    std::fs::create_dir(folder.path().join(".obsidian")).unwrap();
    std::fs::write(
        folder.path().join(".obsidian/app.json"),
        r#"{"alwaysUpdateLinks":true}"#,
    )
    .unwrap();
    vault.update(cx, |vault, cx| {
        vault.simulate_cli_check(|_| (CliStatus::Old("1.15.0".into()), None));
        vault.recheck_cli(cx);
    });
    // What was known stays until the answer replaces it.
    assert_eq!(state(cx), ("Missing".into(), None));
    cx.run_until_parked();
    assert_eq!(state(cx), (r#"Old("1.15.0")"#.into(), Some(true)));

    // A recheck for a folder no longer configured never publishes.
    vault.update(cx, |vault, cx| {
        vault.simulate_cli_check(|_| (CliStatus::NotAVault, None));
        vault.recheck_cli(cx);
        vault.configure(None, cx);
    });
    cx.run_until_parked();
    assert_eq!(state(cx), ("Unchecked".into(), None));
    // With no folder there is nothing to check.
    vault.update(cx, |vault, cx| vault.recheck_cli(cx));
    cx.run_until_parked();
    assert_eq!(state(cx), ("Unchecked".into(), None));
}

#[gpui::test]
fn each_walk_reads_whether_links_update_automatically(cx: &mut TestAppContext) {
    let folder = tempfile::tempdir().unwrap();
    note(folder.path(), "a.md");
    let (vault, _) = owner(cx);
    vault.update(cx, |vault, cx| {
        vault.configure(Some(folder.path().to_path_buf()), cx)
    });
    cx.run_until_parked();
    let links = |cx: &mut TestAppContext| vault.read_with(cx, |vault, _| vault.links_safe());
    assert_eq!(links(cx), None, "no .obsidian/app.json");

    std::fs::create_dir(folder.path().join(".obsidian")).unwrap();
    let app = folder.path().join(".obsidian/app.json");
    std::fs::write(&app, r#"{"alwaysUpdateLinks":true}"#).unwrap();
    vault.update(cx, |vault, cx| vault.rescan(cx));
    cx.run_until_parked();
    assert_eq!(links(cx), Some(true));

    std::fs::write(&app, "{}").unwrap();
    vault.update(cx, |vault, cx| vault.rescan(cx));
    cx.run_until_parked();
    assert_eq!(links(cx), Some(false), "Obsidian's default is off");

    vault.update(cx, |vault, cx| vault.configure(None, cx));
    assert_eq!(links(cx), None);
}
