//! The vault's list rows: a folder tree, or a flat list of title matches while searching.
use foundry_core::obsidian::{VaultIndex, VaultNote};
use std::collections::{HashMap, HashSet};

/// The most title matches the list shows at once.
const SEARCH_LIMIT: usize = 200;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TreeRow {
    Folder {
        path: String,
        name: String,
        depth: usize,
        open: bool,
    },
    Note {
        relative: String,
        name: String,
        depth: usize,
        /// The parent folder, shown beside a search match.
        detail: Option<String>,
    },
}

/// With an empty query, folders come before notes at each level, and only open folders
/// show their children. Otherwise, the best title matches at depth 0 with their folder.
pub(super) fn tree_rows(
    index: &VaultIndex,
    expanded: &HashSet<String>,
    query: &str,
) -> Vec<TreeRow> {
    if !query.trim().is_empty() {
        return index
            .search(query, SEARCH_LIMIT)
            .into_iter()
            .map(|note| TreeRow::Note {
                relative: note.relative.clone(),
                name: note.name.clone(),
                depth: 0,
                detail: parent(&note.relative).map(str::to_owned),
            })
            .collect();
    }
    // One pass groups every entry by its folder, so the walk visits only open folders.
    // The index keeps each list sorted by path, which orders siblings by name.
    let mut levels: HashMap<&str, Level> = HashMap::new();
    for folder in &index.folders {
        let level = levels.entry(parent(folder).unwrap_or("")).or_default();
        level.folders.push(folder);
    }
    for note in &index.notes {
        let level = levels
            .entry(parent(&note.relative).unwrap_or(""))
            .or_default();
        level.notes.push(note);
    }
    let mut rows = Vec::new();
    push_level(&mut rows, &levels, expanded, "", 0);
    rows
}

#[derive(Default)]
struct Level<'a> {
    folders: Vec<&'a str>,
    notes: Vec<&'a VaultNote>,
}

fn push_level(
    rows: &mut Vec<TreeRow>,
    levels: &HashMap<&str, Level>,
    expanded: &HashSet<String>,
    folder: &str,
    depth: usize,
) {
    let Some(level) = levels.get(folder) else {
        return;
    };
    for &path in &level.folders {
        let open = expanded.contains(path);
        rows.push(TreeRow::Folder {
            path: path.to_owned(),
            name: path.rsplit('/').next().unwrap_or(path).to_owned(),
            depth,
            open,
        });
        if open {
            push_level(rows, levels, expanded, path, depth + 1);
        }
    }
    rows.extend(level.notes.iter().map(|note| TreeRow::Note {
        relative: note.relative.clone(),
        name: note.name.clone(),
        depth,
        detail: None,
    }));
}

/// The folder holding a vault-relative path, or `None` at the vault root.
pub(super) fn parent(relative: &str) -> Option<&str> {
    relative.rsplit_once('/').map(|(folder, _)| folder)
}

#[cfg(test)]
mod tests;
