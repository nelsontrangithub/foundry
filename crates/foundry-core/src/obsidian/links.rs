//! Wikilink and embed resolution against a scanned vault.
use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::PathBuf;

use super::vault::{VaultIndex, VaultNote};

/// Splits `Name#Heading` into the target and its optional heading or block suffix.
pub fn split_target(dest: &str) -> (&str, Option<&str>) {
    match dest.split_once('#') {
        Some((name, heading)) => (name, Some(heading)),
        None => (dest, None),
    }
}

fn escapes_vault(target: &str) -> bool {
    target.starts_with('/') || target.split('/').any(|part| part == "..")
}

fn without_md(value: &str) -> &str {
    match value.len().checked_sub(3).and_then(|at| value.get(at..)) {
        Some(ext) if ext.eq_ignore_ascii_case(".md") => &value[..value.len() - 3],
        _ => value,
    }
}

/// The order resolution picks among several matches: the shortest path, then path order.
fn shortest(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// A note or file in the index, by its position in `notes` or `files`.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Entry {
    Note(usize),
    File(usize),
}

/// Case-folded lookups over an index's notes and files, built once with the index on the
/// background executor, so resolving a link reads a map instead of walking the vault. Each
/// key is folded exactly as resolution folds the link target.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Lookup {
    /// Folded note name → the notes with that name, in resolution order.
    by_name: HashMap<String, Vec<usize>>,
    /// Folded vault path without `.md` → the note a folder-qualified link names.
    by_path: HashMap<String, usize>,
    /// Folded file name → the note or file an embed finds by name anywhere in the vault.
    by_leaf: HashMap<String, Entry>,
}

impl Lookup {
    pub(super) fn build(notes: &[VaultNote], files: &[String]) -> Self {
        let path = |entry: Entry| match entry {
            Entry::Note(i) => notes[i].relative.as_str(),
            Entry::File(i) => files[i].as_str(),
        };
        let mut by_name: HashMap<String, Vec<usize>> = HashMap::with_capacity(notes.len());
        let mut by_path: HashMap<String, usize> = HashMap::with_capacity(notes.len());
        let mut by_leaf: HashMap<String, Entry> = HashMap::with_capacity(notes.len() + files.len());
        let mut by_leaf_keep = |key: String, entry: Entry| {
            let slot = by_leaf.entry(key).or_insert(entry);
            if shortest(path(entry), path(*slot)).is_lt() {
                *slot = entry;
            }
        };
        for (i, note) in notes.iter().enumerate() {
            by_name.entry(note.name.to_lowercase()).or_default().push(i);
            let slot = by_path
                .entry(without_md(&note.relative).to_lowercase())
                .or_insert(i);
            if shortest(&note.relative, &notes[*slot].relative).is_lt() {
                *slot = i;
            }
            by_leaf_keep(leaf(&note.relative).to_lowercase(), Entry::Note(i));
        }
        for (i, file) in files.iter().enumerate() {
            by_leaf_keep(leaf(file).to_lowercase(), Entry::File(i));
        }
        for candidates in by_name.values_mut() {
            candidates.sort_by(|&a, &b| shortest(&notes[a].relative, &notes[b].relative));
        }
        Self {
            by_name,
            by_path,
            by_leaf,
        }
    }
}

impl VaultIndex {
    /// Resolve a wikilink target to a note. Names match case-insensitively and the
    /// shortest path wins, then path order; a target with `/` must match the vault path
    /// exactly.
    pub fn resolve(&self, target: &str) -> Option<&VaultNote> {
        let target = split_target(target).0.trim();
        if target.is_empty() || escapes_vault(target) {
            return None;
        }
        let wanted = without_md(target).to_lowercase();
        let found = if target.contains('/') {
            self.lookup.by_path.get(&wanted).copied()
        } else {
            self.lookup
                .by_name
                .get(&wanted)
                .and_then(|candidates| candidates.first().copied())
        };
        found.map(|i| &self.notes[i])
    }

    /// Resolve an embed target to an absolute path. `from` is the embedding note's
    /// vault-relative path. Tries its folder, then the vault root, then any file with
    /// that name (shortest path first, then path order).
    pub fn resolve_file(&self, target: &str, from: &str) -> Option<PathBuf> {
        let target = target.trim();
        if target.is_empty() || escapes_vault(target) {
            return None;
        }
        let known = |relative: &str| self.has_file(relative) || self.note(relative).is_some();
        let beside = match from.rsplit_once('/') {
            Some((dir, _)) => format!("{dir}/{target}"),
            None => target.to_owned(),
        };
        let found = [beside, target.to_owned()]
            .into_iter()
            .find(|candidate| known(candidate))
            .or_else(|| {
                let entry = *self.lookup.by_leaf.get(&leaf(target).to_lowercase())?;
                Some(match entry {
                    Entry::Note(i) => self.notes[i].relative.clone(),
                    Entry::File(i) => self.files[i].clone(),
                })
            })?;
        Some(self.root.join(found))
    }
}

#[cfg(test)]
mod tests;
