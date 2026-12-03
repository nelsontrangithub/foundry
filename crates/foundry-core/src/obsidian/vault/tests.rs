use super::*;
use std::fs;
use std::sync::atomic::AtomicBool;
use tempfile::TempDir;

/// A scan nothing cancels.
pub(crate) fn scanned(root: &Path, limit: usize) -> Result<VaultIndex, String> {
    scan(root, limit, &AtomicBool::new(false)).expect("not cancelled")
}

/// Builds a vault; paths ending in `/` become empty folders.
pub(crate) fn vault(paths: &[&str]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for path in paths {
        let full = dir.path().join(path);
        if path.ends_with('/') {
            fs::create_dir_all(&full).unwrap();
        } else {
            fs::create_dir_all(full.parent().unwrap()).unwrap();
            fs::write(&full, "x").unwrap();
        }
    }
    dir
}

fn relatives(index: &VaultIndex) -> Vec<&str> {
    index.notes.iter().map(|n| n.relative.as_str()).collect()
}

#[test]
fn scan_lists_notes_and_folders_and_skips_dot_entries_and_icloud_placeholders() {
    let dir = vault(&[
        "a.md",
        "Projects/b.md",
        ".obsidian/app.json",
        ".trash/x.md",
        "Projects/.hidden.md",
        "c.md.icloud",
    ]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(relatives(&index), ["a.md", "Projects/b.md"]);
    assert_eq!(index.folders, ["Projects"]);
    assert!(index.files.is_empty());
    assert!(!index.truncated);
    assert_eq!(index.notes[1].name, "b");
    assert_eq!(index.notes[1].bytes, 1);
}

#[test]
fn scan_lists_other_files_and_sorts_case_insensitively() {
    let dir = vault(&["b.md", "A.md", "assets/pic.png", "Zed.md"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(relatives(&index), ["A.md", "b.md", "Zed.md"]);
    assert_eq!(index.files, ["assets/pic.png"]);
}

#[test]
fn scan_stops_at_the_entry_limit_and_reports_truncation() {
    let names: Vec<String> = (0..7).map(|i| format!("n{i}.md")).collect();
    let paths: Vec<&str> = names.iter().map(String::as_str).collect();
    let dir = vault(&paths);
    let index = scanned(dir.path(), 5).unwrap();
    assert_eq!(
        index.notes.len() + index.folders.len() + index.files.len(),
        5
    );
    assert!(index.truncated);
    let exact = scanned(dir.path(), 7).unwrap();
    assert!(!exact.truncated);
}

#[test]
fn scan_of_a_missing_root_reports_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let err = scanned(&dir.path().join("nope"), 10).unwrap_err();
    assert!(err.starts_with("Vault folder not found: "), "{err}");
}

#[test]
fn scan_of_a_file_root_reports_it_is_not_a_folder() {
    let dir = vault(&["a.md"]);
    let err = scanned(&dir.path().join("a.md"), 10).unwrap_err();
    assert!(err.starts_with("Vault path is not a folder: "), "{err}");
}

#[cfg(unix)]
#[test]
fn scan_does_not_follow_symlinked_directories() {
    let dir = vault(&["real/inside.md"]);
    std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(relatives(&index), ["real/inside.md"]);
    assert_eq!(index.folders, ["real"]);
}

#[test]
fn title_search_ranks_name_matches_first_and_empty_query_lists_by_path() {
    let dir = vault(&[
        "Zeta.md",
        "Notes/Alpha plan.md",
        "Plan.md",
        "Archive/Planet/x.md",
    ]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    let names = |q: &str, limit| -> Vec<&str> {
        index
            .search(q, limit)
            .into_iter()
            .map(|n| n.relative.as_str())
            .collect()
    };
    assert_eq!(
        names("", 3),
        ["Archive/Planet/x.md", "Notes/Alpha plan.md", "Plan.md"]
    );
    let hits = names("plan", 10);
    assert_eq!(hits[0], "Plan.md");
    assert!(hits.contains(&"Notes/Alpha plan.md"));
    assert!(!hits.contains(&"Zeta.md"));
    assert_eq!(names("plan", 1), ["Plan.md"]);
}

#[test]
fn note_looks_up_by_relative_path() {
    let dir = vault(&["Projects/b.md"]);
    let index = scanned(dir.path(), MAX_ENTRIES).unwrap();
    assert_eq!(index.note("Projects/b.md").unwrap().name, "b");
    assert!(index.note("b.md").is_none());
}

#[test]
fn a_cancelled_scan_stops_and_returns_nothing() {
    let dir = vault(&["a.md", "Projects/b.md"]);
    assert!(scan(dir.path(), MAX_ENTRIES, &AtomicBool::new(true)).is_none());
    let index = scan(dir.path(), MAX_ENTRIES, &AtomicBool::new(false))
        .expect("not cancelled")
        .unwrap();
    assert_eq!(relatives(&index), ["a.md", "Projects/b.md"]);
}

fn index_of(paths: &[&str]) -> VaultIndex {
    let notes = paths
        .iter()
        .map(|path| VaultNote {
            relative: (*path).to_owned(),
            name: path.trim_end_matches(".md").to_owned(),
            bytes: 1,
        })
        .collect();
    VaultIndex::new(PathBuf::from("/vault"), notes, vec![], vec![], false)
}

#[test]
fn listed_path_finds_a_note_stored_in_the_other_form() {
    let decomposed = index_of(&["A/Cafe\u{301}.md", "b.md"]);
    assert_eq!(
        decomposed.listed_path("A/Caf\u{e9}.md"),
        Some("A/Cafe\u{301}.md")
    );
    assert_eq!(
        decomposed.listed_path("A/Cafe\u{301}.md"),
        Some("A/Cafe\u{301}.md")
    );
    let composed = index_of(&["A/Caf\u{e9}.md"]);
    assert_eq!(
        composed.listed_path("A/Cafe\u{301}.md"),
        Some("A/Caf\u{e9}.md")
    );
    assert_eq!(composed.listed_path("b.md"), None);
    assert_eq!(composed.listed_path("A/Cafe.md"), None);
    assert_eq!(index_of(&["b.md"]).listed_path("b.md"), Some("b.md"));
}
