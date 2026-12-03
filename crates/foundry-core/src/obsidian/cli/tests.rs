use super::*;
use std::os::unix::process::ExitStatusExt;
use std::process::{ExitStatus, Output};

#[test]
fn binary_lookup_prefers_the_path_hit_then_the_app_bundle() {
    let dir = tempfile::tempdir().unwrap();
    let fallback = dir.path().join("obsidian-cli");
    std::fs::write(&fallback, "").unwrap();
    let hit = PathBuf::from("/usr/local/bin/obsidian");
    assert_eq!(resolve_binary_from(Some(hit.clone()), &fallback), Some(hit));
    assert_eq!(resolve_binary_from(None, &fallback), Some(fallback.clone()));
    assert_eq!(resolve_binary_from(None, &dir.path().join("missing")), None);
}

fn cli() -> Cli {
    Cli::new(
        PathBuf::from("/nonexistent/obsidian"),
        "v".into(),
        PathBuf::from("/vault/root"),
    )
}

fn output(code: i32, stdout: &str, stderr: &str) -> Output {
    Output {
        // `from_raw` takes a wait status, which keeps the exit code in bits 8..16.
        status: ExitStatus::from_raw(code << 8),
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    }
}

#[test]
fn arguments_are_separate_argv_entries_with_the_vault_first() {
    let command = cli().command("rename", &["path=A & B/C #1.md", "name=D"]);
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args, ["vault=v", "rename", "path=A & B/C #1.md", "name=D"]);
}

#[test]
fn valueless_flags_are_bare_argv_entries() {
    let command = cli().command("daily:append", &["inline", "content=x"]);
    let args: Vec<_> = command.get_args().collect();
    assert_eq!(args, ["vault=v", "daily:append", "inline", "content=x"]);
}

#[test]
fn the_child_runs_in_the_vault_root() {
    let command = cli().command("version", &[]);
    assert_eq!(command.get_current_dir(), Some(Path::new("/vault/root")));
    assert_eq!(command.get_program(), "/nonexistent/obsidian");
}

#[test]
fn search_context_fixture_parses_paths_and_matching_lines() {
    let hits = parse_search(include_str!("fixtures/search_context.json")).unwrap();
    assert_eq!(
        hits,
        vec![
            SearchHit {
                path: "Projects/Idea.md".into(),
                lines: vec![(1, "# Idea".into())],
            },
            SearchHit {
                path: "Home.md".into(),
                lines: vec![(9, "- Resolved: [[Idea]]".into())],
            },
        ]
    );
}

#[test]
fn a_name_only_match_has_no_lines() {
    let hits = parse_search(include_str!("fixtures/search_context_name_match.json")).unwrap();
    assert_eq!(hits[0].path, "assets/Idea2.md");
    assert!(hits[0].lines.is_empty());
    assert_eq!(
        hits[1].lines,
        vec![(9, "- Resolved: [[Idea2]]".to_string())]
    );
}

#[test]
fn no_matches_is_an_empty_result() {
    let stdout = include_str!("fixtures/search_no_matches.txt");
    assert_eq!(parse_search(stdout).unwrap(), vec![]);
}

#[test]
fn unexpected_search_output_is_an_error_not_a_panic() {
    for stdout in [
        "",
        "garbage",
        "{\"file\":1}",
        include_str!("fixtures/search.json"),
    ] {
        let error = parse_search(stdout).unwrap_err();
        assert_eq!(error, "Obsidian CLI returned unexpected search output");
    }
}

#[test]
fn error_text_on_stdout_fails_even_with_exit_zero() {
    let stdout = include_str!("fixtures/error_missing_file.txt");
    let error = checked(output(0, stdout, "")).unwrap_err();
    assert_eq!(error, "Error: File \"nope.md\" not found.");
    assert!(checked(output(0, &format!("\n{stdout}"), "")).is_err());
}

#[test]
fn unknown_vault_error_is_reported() {
    let stdout = include_str!("fixtures/error_unknown_vault.txt");
    assert_eq!(
        checked(output(0, stdout, "")).unwrap_err(),
        "Vault not found."
    );
}

#[test]
fn a_non_zero_exit_reports_stdout_when_stderr_is_empty() {
    assert_eq!(checked(output(2, "out", " boom \n")).unwrap_err(), "boom");
    let not_running =
        "The CLI is unable to find Obsidian. Please make sure Obsidian is running and try again.\n";
    assert_eq!(
        checked(output(1, not_running, "")).unwrap_err(),
        not_running.trim()
    );
    assert_eq!(
        checked(output(3, "", "")).unwrap_err(),
        "Obsidian CLI exited with 3"
    );
}

#[test]
fn success_returns_stdout_untouched() {
    assert_eq!(checked(output(0, "a\nb\n", "")).unwrap(), "a\nb\n");
}

#[test]
fn version_gate_requires_1_15_1() {
    assert!(version_at_least("1.15.1", MIN_VERSION));
    assert!(version_at_least("1.16.0", MIN_VERSION));
    assert!(version_at_least("2.0", MIN_VERSION));
    assert!(!version_at_least("1.15.0", MIN_VERSION));
    assert!(!version_at_least("1.12.7", MIN_VERSION));
    assert!(!version_at_least("", MIN_VERSION));
    assert!(!version_at_least("nonsense", MIN_VERSION));
    let version = parse_version(include_str!("fixtures/version.txt")).unwrap();
    assert_eq!(version, "1.15.1");
    assert!(version_at_least(&version, MIN_VERSION));
}

#[test]
fn an_answer_without_a_dotted_version_is_not_a_version() {
    // What `version` prints with the app's command line switch off; the text comes from the
    // app bundle, not a capture.
    let off = "Command line interface is not enabled. Please turn it on in Settings > General > Advanced.";
    for stdout in [off, "", "1", "1.", "v1.15.1", "1.x.2"] {
        assert_eq!(
            parse_version(stdout),
            Err("Obsidian CLI returned unexpected version output".to_string()),
            "{stdout:?}"
        );
    }
    assert_eq!(parse_version("2.0\n"), Ok("2.0".to_string()));
}

#[test]
fn daily_path_returns_the_vault_relative_path() {
    let path = parse_daily_path(include_str!("fixtures/daily_path.txt")).unwrap();
    assert_eq!(path, "2026-12-03.md");
    assert!(parse_daily_path("\n").is_err());
}

#[test]
fn rename_and_move_return_the_new_path() {
    let renamed = |stdout, old| new_path(stdout, "Renamed", old);
    let moved = |stdout, old| new_path(stdout, "Moved", old);
    assert_eq!(
        renamed(include_str!("fixtures/rename.txt"), "Projects/Idea.md").unwrap(),
        "Projects/Idea2.md"
    );
    assert_eq!(
        renamed(
            include_str!("fixtures/rename_with_extension.txt"),
            "Projects/Idea.md"
        )
        .unwrap(),
        "Projects/Idea.v2.md"
    );
    assert_eq!(
        moved(include_str!("fixtures/move.txt"), "Projects/Idea2.md").unwrap(),
        "assets/Idea2.md"
    );
    assert_eq!(
        moved(
            include_str!("fixtures/move_full_path.txt"),
            "Projects/Idea.md"
        )
        .unwrap(),
        "v2.0/Idea.md"
    );
    assert_eq!(
        moved(include_str!("fixtures/move_root_name.txt"), "v2.0/Idea.md").unwrap(),
        "Idea.md"
    );
    // A new name may itself contain the arrow; only the known prefix is cut.
    assert_eq!(
        renamed("Renamed: a.md -> b -> c.md\n", "a.md").unwrap(),
        "b -> c.md"
    );
    assert_eq!(
        renamed("Renamed: a.md", "a.md").unwrap_err(),
        "Obsidian CLI returned unexpected output: Renamed: a.md"
    );
    assert_eq!(
        moved("Renamed: a.md -> b.md", "a.md").unwrap_err(),
        "Obsidian CLI returned unexpected output: Renamed: a.md -> b.md"
    );
}

#[test]
fn a_rename_without_the_extension_loses_it() {
    // Obsidian adds the note's extension only to a name without a dot, so `name=Idea.v2`
    // leaves the note with no extension at all: the reason a rename always sends one.
    assert_eq!(
        new_path(
            include_str!("fixtures/rename_dotted_stem.txt"),
            "Renamed",
            "Projects/Idea.md"
        )
        .unwrap(),
        "Projects/Idea.v2"
    );
}

#[test]
fn a_rename_sends_the_new_stem_with_the_notes_own_extension() {
    assert_eq!(
        argv(&cli().rename_command("Projects/Idea.md", "Idea2")),
        [
            "vault=v",
            "rename",
            "path=Projects/Idea.md",
            "name=Idea2.md"
        ]
    );
    assert_eq!(
        argv(&cli().rename_command("Next.md", "Next.js basics")),
        [
            "vault=v",
            "rename",
            "path=Next.md",
            "name=Next.js basics.md"
        ]
    );
    // The extension keeps its case, and a dotted folder is not an extension.
    assert_eq!(
        argv(&cli().rename_command("v2.0/Idea.MD", "Idea.v2")),
        ["vault=v", "rename", "path=v2.0/Idea.MD", "name=Idea.v2.MD"]
    );
}

#[test]
fn text_is_split_between_a_backslash_and_n_or_t() {
    let cases: [(&str, &[&str]); 7] = [
        ("print(\"a\\n\")", &["print(\"a\\", "n\")"]),
        ("a\\tb\\nc", &["a\\", "tb\\", "nc"]),
        ("\\\\n", &["\\\\", "n"]),
        ("line one\nline two\n", &["line one\nline two\n"]),
        ("C:\\path\\x", &["C:\\path\\x"]),
        ("plain", &["plain"]),
        ("", &[""]),
    ];
    for (content, expected) in cases {
        let pieces = split_escapes(content);
        assert_eq!(pieces, expected, "{content:?}");
        assert_eq!(pieces.concat(), content);
        for piece in &pieces {
            assert!(
                !piece.contains("\\n") && !piece.contains("\\t"),
                "{piece:?}"
            );
        }
    }
}

#[test]
fn splitting_keeps_multibyte_text_whole() {
    let content = "héllo \\n wörld 🙂\\t!";
    let pieces = split_escapes(content);
    assert_eq!(pieces.concat(), content);
    assert_eq!(pieces.len(), 3);
}

#[test]
fn daily_append_commands_send_the_first_piece_then_inline_pieces() {
    let cli = cli();
    let commands = cli.daily_append_commands("a\\nb");
    let argv: Vec<Vec<_>> = commands
        .iter()
        .map(|c| {
            c.get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    assert_eq!(
        argv,
        vec![
            vec!["vault=v", "daily:append", "content=a\\"],
            vec!["vault=v", "daily:append", "inline", "content=nb"],
        ]
    );
}

#[test]
fn a_failed_later_piece_says_part_of_the_text_was_added() {
    assert_eq!(
        partial_failure("boom".into(), 1),
        "boom (part of the text was already added to today's note)"
    );
    assert_eq!(partial_failure("boom".into(), 0), "boom");
}

fn argv(command: &Command) -> Vec<String> {
    command
        .get_args()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn open_daily_reads_the_note_then_asks_for_its_path() {
    let commands = cli().open_daily_commands();
    let argv: Vec<_> = commands.iter().map(argv).collect();
    assert_eq!(
        argv,
        [vec!["vault=v", "daily:read"], vec!["vault=v", "daily:path"]]
    );
}

#[test]
fn a_move_names_the_full_destination_path() {
    // A `to=` holding a dot is taken as a file path, so a bare folder such as `v2.0` fails.
    assert_eq!(
        checked(output(
            0,
            include_str!("fixtures/move_dotted_folder.txt"),
            ""
        ))
        .unwrap_err(),
        "Error: Destination file already exists!"
    );
    assert_eq!(
        argv(&cli().move_command("Projects/Idea.md", "v2.0")),
        [
            "vault=v",
            "move",
            "path=Projects/Idea.md",
            "to=v2.0/Idea.md"
        ]
    );
    assert_eq!(
        argv(&cli().move_command("Idea.md", "Projects/Archive")),
        [
            "vault=v",
            "move",
            "path=Idea.md",
            "to=Projects/Archive/Idea.md"
        ]
    );
}

#[test]
fn a_move_to_the_vault_root_names_just_the_file() {
    // An empty `to=` is refused with "Error: Missing required parameter: to".
    assert_eq!(
        argv(&cli().move_command("v2.0/Idea.md", "")),
        ["vault=v", "move", "path=v2.0/Idea.md", "to=Idea.md"]
    );
}

#[test]
fn reading_the_daily_note_fails_only_on_a_non_zero_exit() {
    // `daily:read` prints the note itself, which may start with `Error:` or be empty.
    assert_eq!(exited(output(0, "Error: a line of the note\n", "")), Ok(()));
    assert_eq!(exited(output(0, "", "")), Ok(()));
    let not_running =
        "The CLI is unable to find Obsidian. Please make sure Obsidian is running and try again.\n";
    assert_eq!(
        exited(output(1, not_running, "")),
        Err(not_running.trim().to_string())
    );
}

#[test]
fn the_not_running_message_is_recognised() {
    assert!(is_not_running(
        "The CLI is unable to find Obsidian. Please make sure Obsidian is running and try again."
    ));
    assert!(!is_not_running("Vault not found."));
    assert!(!is_not_running("Obsidian CLI exited with 1"));
}

#[test]
fn an_empty_append_is_refused_without_calling_the_cli() {
    // The binary does not exist, so a call would fail with a different error.
    assert_eq!(cli().daily_append(""), Err("Nothing to add.".to_string()));
}

#[test]
fn a_hit_without_matches_is_a_name_only_hit() {
    let hits = parse_search(r#"[{"file":"assets/Idea2.md"}]"#).unwrap();
    assert_eq!(
        hits,
        vec![SearchHit {
            path: "assets/Idea2.md".into(),
            lines: Vec::new(),
        }]
    );
}

/// The argv of each piece, recorded by a stand-in runner.
fn pieces(commands: &[Command]) -> Vec<Vec<String>> {
    commands.iter().map(argv).collect()
}

#[test]
fn concurrent_appends_run_their_pieces_one_sequence_at_a_time() {
    use std::sync::{mpsc, Arc, Mutex, TryLockError};
    let log = Arc::new(Mutex::new(Vec::new()));
    let first = cli().daily_append_commands("a\\nb");
    let second = cli().daily_append_commands("c\\nd");
    let (first_pieces, second_pieces) = (pieces(&first), pieces(&second));
    let (started, wait_started) = mpsc::channel();
    let (go, wait_go) = mpsc::channel::<()>();

    // The first sequence stops inside its first piece until the test lets it go on.
    let a = std::thread::spawn({
        let log = log.clone();
        move || {
            let mut wait_go = Some(wait_go);
            append_in_order(first, |command| {
                log.lock().unwrap().push(argv(&command));
                if let Some(wait_go) = wait_go.take() {
                    started.send(()).unwrap();
                    wait_go.recv().unwrap();
                }
                Ok(String::new())
            })
        }
    });
    wait_started.recv().unwrap();
    // Between pieces the sequence still holds the process-wide lock.
    assert!(matches!(
        DAILY_APPEND.try_lock(),
        Err(TryLockError::WouldBlock)
    ));
    let b = std::thread::spawn({
        let log = log.clone();
        move || {
            append_in_order(second, |command| {
                log.lock().unwrap().push(argv(&command));
                Ok(String::new())
            })
        }
    });
    go.send(()).unwrap();
    assert_eq!(a.join().unwrap(), Ok(()));
    assert_eq!(b.join().unwrap(), Ok(()));
    let expected: Vec<_> = first_pieces.into_iter().chain(second_pieces).collect();
    assert_eq!(*log.lock().unwrap(), expected);
}

#[test]
fn an_append_that_panicked_does_not_stop_the_next_one() {
    let panicked = std::thread::spawn(|| {
        append_in_order(cli().daily_append_commands("x"), |_| panic!("runner"))
    })
    .join();
    assert!(panicked.is_err());
    let mut ran = 0;
    let result = append_in_order(cli().daily_append_commands("a\\nb"), |_| {
        ran += 1;
        Ok(String::new())
    });
    assert_eq!((result, ran), (Ok(()), 2));
}

#[test]
fn a_failed_piece_stops_the_sequence_and_says_how_far_it_got() {
    let mut ran = 0;
    let result = append_in_order(cli().daily_append_commands("a\\nb\\nc"), |_| {
        ran += 1;
        if ran == 2 {
            Err("boom".into())
        } else {
            Ok(String::new())
        }
    });
    assert_eq!(
        (result, ran),
        (
            Err("boom (part of the text was already added to today's note)".to_string()),
            2
        )
    );
}

/// `Café` stored decomposed (`e` + combining acute) and composed (`é`), as macOS file names
/// and Obsidian respectively keep them.
const NFD: &str = "Cafe\u{301}";
const NFC: &str = "Caf\u{e9}";

#[test]
fn paths_sent_to_the_cli_are_nfc() {
    assert_eq!(
        argv(&cli().rename_command("Cafe\u{301}/Cafe\u{301}.md", "Cafe\u{301} 2")),
        [
            "vault=v",
            "rename",
            "path=Caf\u{e9}/Caf\u{e9}.md",
            "name=Caf\u{e9} 2.md"
        ]
    );
    assert_eq!(
        argv(&cli().move_command("Cafe\u{301}.md", "Cafe\u{301}/Archive")),
        [
            "vault=v",
            "move",
            "path=Caf\u{e9}.md",
            "to=Caf\u{e9}/Archive/Caf\u{e9}.md"
        ]
    );
    assert_eq!(
        argv(&cli().move_command("Cafe\u{301}/Cafe\u{301}.md", "")),
        [
            "vault=v",
            "move",
            "path=Caf\u{e9}/Caf\u{e9}.md",
            "to=Caf\u{e9}.md"
        ]
    );
}

#[test]
fn appended_text_is_never_normalized() {
    let commands = cli().daily_append_commands(&format!("{NFD} and {NFC}"));
    assert_eq!(
        argv(&commands[0]),
        [
            "vault=v".to_string(),
            "daily:append".to_string(),
            format!("content={NFD} and {NFC}")
        ]
    );
    assert!(argv(&commands[0])[2].contains("Cafe\u{301}"));
}

#[test]
fn a_rename_echoing_the_nfc_old_path_parses() {
    let old = format!("{NFD}.md");
    assert_eq!(
        new_path(
            &format!("Renamed: {NFC}.md -> {NFC} 2.md\n"),
            "Renamed",
            &old
        )
        .unwrap(),
        format!("{NFC} 2.md")
    );
    assert_eq!(
        new_path(&format!("Moved: {NFC}.md -> A/{NFC}.md\n"), "Moved", &old).unwrap(),
        format!("A/{NFC}.md")
    );
}
