use super::*;
use chrono::TimeZone;

#[test]
fn create_note_picks_the_next_free_untitled_name() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("Ideas")).unwrap();
    std::fs::write(dir.path().join("Ideas/Untitled.md"), "").unwrap();
    assert_eq!(
        create_note(dir.path(), "Ideas").unwrap(),
        "Ideas/Untitled 1.md"
    );
    assert!(dir.path().join("Ideas/Untitled 1.md").is_file());
    assert_eq!(create_note(dir.path(), "").unwrap(), "Untitled.md");
}

#[test]
fn create_note_rejects_folders_outside_the_vault() {
    let dir = tempfile::tempdir().unwrap();
    for folder in ["../x", "/tmp", ".obsidian", "a/.hidden"] {
        assert!(create_note(dir.path(), folder).is_err(), "{folder}");
    }
}

#[test]
fn paths_outside_the_vault_or_into_dot_folders_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    for relative in ["../x.md", "/x.md", ".obsidian/x.md", "a.txt"] {
        assert!(
            checked_relative(dir.path(), relative).is_err(),
            "{relative}"
        );
    }
    assert_eq!(
        checked_relative(dir.path(), "a/b.md").unwrap(),
        dir.path().join("a/b.md")
    );
}

#[test]
fn append_adds_a_blank_line_reply_and_source_line_without_touching_existing_text() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("n.md"), "# T\nbody").unwrap();
    let at = chrono::Local
        .with_ymd_and_hms(2026, 12, 1, 9, 5, 0)
        .unwrap();
    let block = saved_block("reply\n\n", "Chat", at);
    append_to_note(dir.path(), "n.md", &block).unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("n.md")).unwrap(),
        "# T\nbody\n\nreply\n\n— Foundry · Chat · 2026-12-01 09:05\n"
    );
}

#[test]
fn append_to_an_empty_note_drops_the_leading_newline() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("n.md"), "").unwrap();
    append_to_note(dir.path(), "n.md", "\nhi\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("n.md")).unwrap(),
        "hi\n"
    );
}

#[test]
fn append_refuses_a_file_changed_since_it_was_read() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("n.md");
    std::fs::write(&path, "one\n").unwrap();
    let document = match read_document(&path).unwrap() {
        Document::Text(document) => document,
        _ => panic!("expected text"),
    };
    std::fs::write(&path, "external edit\n").unwrap();
    let error = append_with(&path, document, "\nreply\n").unwrap_err();
    // Save to Obsidian has nothing to reload: it reads the note afresh on every try.
    assert_eq!(error, "The note changed while saving. Try again.");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit\n");
}

#[test]
fn append_reports_why_a_note_cannot_take_the_reply() {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| std::fs::write(dir.path().join(name), bytes).unwrap();
    write("latin1.md", b"caf\xe9\n");
    write("long.md", "x".repeat(17 * 1024).as_bytes());
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(1, 1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    write("picture.md", png.get_ref());
    let error = |name: &str| append_to_note(dir.path(), name, "\nreply\n").unwrap_err();
    assert_eq!(error("latin1.md"), "This file is not UTF-8 text.");
    assert_eq!(
        error("long.md"),
        "This file contains lines too long to edit (maximum 16 KB per line)."
    );
    assert_eq!(
        error("picture.md"),
        "Only Markdown notes can be appended to."
    );
    assert_eq!(
        std::fs::read(dir.path().join("latin1.md")).unwrap(),
        b"caf\xe9\n"
    );
}

#[test]
fn notes_with_an_upper_case_extension_are_written_like_any_note() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Note.MD"), "# Note\n").unwrap();
    append_to_note(dir.path(), "Note.MD", "\nreply\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Note.MD")).unwrap(),
        "# Note\n\nreply\n"
    );
    assert!(checked_relative(dir.path(), "a/B.Md").is_ok());
    // A draft saved as a new note keeps its extension, numbered beside a taken name.
    assert_eq!(
        save_new_note(dir.path(), "Note.MD", "draft").unwrap(),
        "Note 1.MD"
    );
    assert_eq!(
        save_new_note(dir.path(), "Other.MD", "draft").unwrap(),
        "Other.MD"
    );
}

#[test]
fn save_new_note_writes_the_draft_at_its_own_path_when_free() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        save_new_note(dir.path(), "Projects/Plan.md", "# Plan\n").unwrap(),
        "Projects/Plan.md"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Projects/Plan.md")).unwrap(),
        "# Plan\n"
    );
}

#[test]
fn save_new_note_never_replaces_a_note_that_took_the_path() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("Plan.md"), "theirs").unwrap();
    std::fs::write(dir.path().join("Plan 1.md"), "also theirs").unwrap();
    assert_eq!(
        save_new_note(dir.path(), "Plan.md", "mine").unwrap(),
        "Plan 2.md"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Plan.md")).unwrap(),
        "theirs"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Plan 1.md")).unwrap(),
        "also theirs"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("Plan 2.md")).unwrap(),
        "mine"
    );
}

#[test]
fn save_new_note_rejects_paths_outside_the_vault_and_a_missing_vault() {
    let dir = tempfile::tempdir().unwrap();
    for relative in ["../x.md", ".obsidian/x.md", "a/.hidden/x.md", "x.txt"] {
        assert!(
            save_new_note(dir.path(), relative, "x").is_err(),
            "{relative}"
        );
    }
    let gone = dir.path().join("gone");
    assert!(save_new_note(&gone, "x.md", "x").is_err());
    assert!(!gone.exists(), "a missing vault is never recreated");
}
