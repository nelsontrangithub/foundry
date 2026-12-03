use super::*;
use std::path::PathBuf;

/// A literal index, sorted case-insensitively by path as a scan leaves it.
fn index() -> VaultIndex {
    let note = |relative: &str| VaultNote {
        relative: relative.into(),
        name: relative
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".md")
            .into(),
        bytes: 0,
    };
    VaultIndex::new(
        PathBuf::from("/vault"),
        vec![
            note("Alpha.md"),
            note("Ideas/Idea.md"),
            note("Projects/b.md"),
            note("Projects/Roadmap.md"),
            note("Projects/Sub/Deep.md"),
            note("Today.md"),
        ],
        vec![
            "Ideas".into(),
            "Projects".into(),
            "Projects/Sub".into(),
            "zeta".into(),
        ],
        Vec::new(),
        false,
    )
}

fn folder(path: &str, depth: usize, open: bool) -> TreeRow {
    TreeRow::Folder {
        path: path.into(),
        name: path.rsplit('/').next().unwrap().into(),
        depth,
        open,
    }
}

fn note(relative: &str, depth: usize, detail: Option<&str>) -> TreeRow {
    TreeRow::Note {
        relative: relative.into(),
        name: relative
            .rsplit('/')
            .next()
            .unwrap()
            .trim_end_matches(".md")
            .into(),
        depth,
        detail: detail.map(Into::into),
    }
}

fn open(paths: &[&str]) -> HashSet<String> {
    paths.iter().map(|path| path.to_string()).collect()
}

#[test]
fn tree_rows_nest_notes_under_open_folders_only() {
    let index = index();
    assert_eq!(
        tree_rows(&index, &open(&[]), ""),
        [
            folder("Ideas", 0, false),
            folder("Projects", 0, false),
            folder("zeta", 0, false),
            note("Alpha.md", 0, None),
            note("Today.md", 0, None),
        ]
    );
    assert_eq!(
        tree_rows(&index, &open(&["Projects"]), ""),
        [
            folder("Ideas", 0, false),
            folder("Projects", 0, true),
            folder("Projects/Sub", 1, false),
            note("Projects/b.md", 1, None),
            note("Projects/Roadmap.md", 1, None),
            folder("zeta", 0, false),
            note("Alpha.md", 0, None),
            note("Today.md", 0, None),
        ]
    );
    // An open folder inside a closed one stays hidden with its parent.
    assert_eq!(
        tree_rows(&index, &open(&["Projects/Sub"]), ""),
        tree_rows(&index, &open(&[]), "")
    );
    assert!(
        tree_rows(&index, &open(&["Projects", "Projects/Sub"]), "").contains(&note(
            "Projects/Sub/Deep.md",
            2,
            None
        ))
    );
}

#[test]
fn folders_sort_before_notes_at_each_level() {
    let index = index();
    let rows = tree_rows(&index, &open(&["Ideas", "Projects", "Projects/Sub"]), "");
    // "Alpha.md" sorts before "zeta" by name, yet every folder at a level leads.
    let is_folder: Vec<_> = rows
        .iter()
        .map(|row| match row {
            TreeRow::Folder { path, depth, .. } => (path.as_str(), *depth, true),
            TreeRow::Note {
                relative, depth, ..
            } => (relative.as_str(), *depth, false),
        })
        .collect();
    assert_eq!(
        is_folder,
        [
            ("Ideas", 0, true),
            ("Ideas/Idea.md", 1, false),
            ("Projects", 0, true),
            ("Projects/Sub", 1, true),
            ("Projects/Sub/Deep.md", 2, false),
            ("Projects/b.md", 1, false),
            ("Projects/Roadmap.md", 1, false),
            ("zeta", 0, true),
            ("Alpha.md", 0, false),
            ("Today.md", 0, false),
        ]
    );
}

#[test]
fn a_query_lists_matching_notes_flat_with_their_folder() {
    let index = index();
    // Search ignores which folders are open, including closed ancestors.
    assert_eq!(
        tree_rows(&index, &open(&[]), "road"),
        [note("Projects/Roadmap.md", 0, Some("Projects"))]
    );
    assert_eq!(
        tree_rows(&index, &open(&[]), "deep"),
        [note("Projects/Sub/Deep.md", 0, Some("Projects/Sub"))]
    );
    // A note at the vault root has no folder to show.
    assert_eq!(
        tree_rows(&index, &open(&["Projects"]), "today"),
        [note("Today.md", 0, None)]
    );
    // Whitespace alone is no query.
    assert_eq!(
        tree_rows(&index, &open(&[]), "  "),
        tree_rows(&index, &open(&[]), "")
    );
    assert!(tree_rows(&index, &open(&[]), "nothing like it").is_empty());
}
