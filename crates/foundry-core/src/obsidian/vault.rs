//! Scans a vault folder into an in-memory index. Nothing is cached on disk.
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use unicode_normalization::UnicodeNormalization;

use super::links::Lookup;
use crate::composer::score;

/// Upper bound on notes, folders and files indexed from one vault.
pub const MAX_ENTRIES: usize = 20_000;

#[derive(Clone, Debug, PartialEq)]
pub struct VaultNote {
    /// Vault-relative path with `/` separators, including `.md`.
    pub relative: String,
    /// File stem.
    pub name: String,
    pub bytes: u64,
}

/// A scanned vault. Built by `scan` or `new`, and read-only after that: link resolution reads
/// lookups built from these lists, so changing a list would leave them stale.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VaultIndex {
    pub root: PathBuf,
    /// Every note, sorted case-insensitively by path.
    pub notes: Vec<VaultNote>,
    /// Every non-dot folder, vault-relative.
    pub folders: Vec<String>,
    /// Non-note files, vault-relative; used to resolve embeds.
    pub files: Vec<String>,
    /// True when the scan stopped at its entry limit.
    pub truncated: bool,
    /// What link resolution reads, built from the lists above by `new`.
    pub(super) lookup: Lookup,
}

pub(super) fn path_order(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

fn is_note(name: &str) -> bool {
    name.len() > 3
        && name
            .get(name.len() - 3..)
            .is_some_and(|e| e.eq_ignore_ascii_case(".md"))
}

/// Walk `root` breadth-first, skipping dot entries, iCloud placeholders and symlinked folders.
/// The walk checks `cancel` before each folder and returns `None` once it is set: a cancelled
/// scan has no result to publish.
pub fn scan(root: &Path, limit: usize, cancel: &AtomicBool) -> Option<Result<VaultIndex, String>> {
    let shown = root.display();
    match fs::metadata(root) {
        Err(_) => return Some(Err(format!("Vault folder not found: {shown}"))),
        Ok(meta) if !meta.is_dir() => {
            return Some(Err(format!("Vault path is not a folder: {shown}")))
        }
        Ok(_) => {}
    }
    let mut index = VaultIndex::default();
    let mut count = 0;
    let mut queue = VecDeque::from([String::new()]);
    while let Some(dir) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        let Ok(read) = fs::read_dir(root.join(&dir)) else {
            continue;
        };
        let mut entries: Vec<_> = read.filter_map(Result::ok).collect();
        entries.sort_by_key(|e| e.file_name().to_string_lossy().to_lowercase());
        for entry in entries {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if name.starts_with('.') || name.ends_with(".icloud") {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let relative = if dir.is_empty() {
                name.clone()
            } else {
                format!("{dir}/{name}")
            };
            let is_dir = kind.is_dir();
            let meta = if is_dir {
                None
            } else if kind.is_symlink() {
                match fs::metadata(entry.path()) {
                    Ok(m) if m.is_file() => Some(m),
                    _ => continue,
                }
            } else if kind.is_file() {
                match entry.metadata() {
                    Ok(m) => Some(m),
                    Err(_) => continue,
                }
            } else {
                continue;
            };
            if count >= limit {
                index.truncated = true;
                break;
            }
            count += 1;
            if is_dir {
                queue.push_back(relative.clone());
                index.folders.push(relative);
            } else if is_note(&name) {
                index.notes.push(VaultNote {
                    name: name[..name.len() - 3].to_owned(),
                    relative,
                    bytes: meta.map_or(0, |m| m.len()),
                });
            } else {
                index.files.push(relative);
            }
        }
        if index.truncated {
            break;
        }
    }
    Some(Ok(VaultIndex::new(
        root.to_path_buf(),
        index.notes,
        index.folders,
        index.files,
        index.truncated,
    )))
}

impl VaultIndex {
    /// An index over these entries, sorted as a scan leaves them, with the case-folded
    /// lookups link resolution reads. A scan builds its index here, off the UI thread.
    pub fn new(
        root: PathBuf,
        mut notes: Vec<VaultNote>,
        mut folders: Vec<String>,
        mut files: Vec<String>,
        truncated: bool,
    ) -> Self {
        notes.sort_by(|a, b| path_order(&a.relative, &b.relative));
        folders.sort_by(|a, b| path_order(a, b));
        files.sort_by(|a, b| path_order(a, b));
        let lookup = Lookup::build(&notes, &files);
        Self {
            root,
            notes,
            folders,
            files,
            truncated,
            lookup,
        }
    }

    /// Whether `relative` is a non-note file in the index, matched exactly.
    pub fn has_file(&self, relative: &str) -> bool {
        self.files
            .binary_search_by(|f| path_order(f, relative))
            .is_ok()
    }

    pub fn note(&self, relative: &str) -> Option<&VaultNote> {
        self.notes
            .binary_search_by(|n| path_order(&n.relative, relative))
            .ok()
            .map(|i| &self.notes[i])
    }

    /// The index's own spelling of the note at `path`, whichever Unicode form either uses.
    /// Obsidian names every path in composed form (NFC), while a macOS file name may be
    /// stored decomposed and is indexed exactly as read. An exact match is looked up first;
    /// only a path with non-ASCII text can differ in form, so only that pays for a scan.
    pub fn listed_path(&self, path: &str) -> Option<&str> {
        if let Some(note) = self.note(path) {
            return Some(&note.relative);
        }
        if path.is_ascii() {
            return None;
        }
        self.notes
            .iter()
            .find(|note| note.relative.nfc().eq(path.nfc()))
            .map(|note| note.relative.as_str())
    }

    /// Title search. An empty query lists notes by path; otherwise the best path match
    /// wins, with the note name breaking ties.
    pub fn search(&self, query: &str, limit: usize) -> Vec<&VaultNote> {
        let query = query.trim();
        if query.is_empty() {
            return self.notes.iter().take(limit).collect();
        }
        let mut hits: Vec<_> = self
            .notes
            .iter()
            .filter_map(|note| {
                let stem = note.relative.strip_suffix(".md").unwrap_or(&note.relative);
                let by_path = score(query, stem)?;
                let by_name = score(query, &note.name).unwrap_or(i64::MIN);
                Some(((by_path, by_name), note))
            })
            .collect();
        hits.sort_by(|(a, x), (b, y)| b.cmp(a).then_with(|| path_order(&x.relative, &y.relative)));
        hits.into_iter().take(limit).map(|(_, note)| note).collect()
    }
}

#[cfg(test)]
pub(crate) mod tests;
