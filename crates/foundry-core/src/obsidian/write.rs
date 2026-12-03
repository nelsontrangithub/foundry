//! The only paths that write into a vault: a new empty note, a draft saved as a new note,
//! and appending a saved reply.
use crate::files::document::{
    read_document, save_document, Document, TextDocument, CHANGED_ON_DISK,
};
use std::io::Write as _;
use std::path::{Component, Path, PathBuf};

/// A relative path made only of plain components, none of them hidden (so never `.obsidian`).
fn checked_components(relative: &str) -> Result<(), String> {
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(name) if !name.to_string_lossy().starts_with('.') => {}
            _ => return Err(format!("Not a path inside the vault: {relative}")),
        }
    }
    Ok(())
}

/// Whether `relative` ends in `.md`, in any case, as the vault scan counts notes.
fn is_markdown(relative: &str) -> bool {
    relative
        .len()
        .checked_sub(3)
        .and_then(|at| relative.get(at..))
        .is_some_and(|extension| extension.eq_ignore_ascii_case(".md"))
}

/// `root.join(relative)` for a Markdown note path inside the vault, or an error.
pub fn checked_relative(root: &Path, relative: &str) -> Result<PathBuf, String> {
    if !is_markdown(relative) {
        return Err("Only Markdown notes can be written.".into());
    }
    checked_components(relative)?;
    Ok(root.join(relative))
}

/// Create an empty `Untitled.md` (or the next free `Untitled N.md`) in `folder`, and return its
/// vault-relative path. `folder` is `""` for the vault root.
pub fn create_note(root: &Path, folder: &str) -> Result<String, String> {
    checked_components(folder)?;
    let folder = folder.trim_end_matches('/');
    let directory = root.join(folder);
    for n in 0..=999 {
        let name = if n == 0 {
            "Untitled.md".to_string()
        } else {
            format!("Untitled {n}.md")
        };
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join(&name));
        match created {
            Ok(_) => {
                return Ok(if folder.is_empty() {
                    name
                } else {
                    format!("{folder}/{name}")
                })
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Too many untitled notes in this folder.".into())
}

/// Write `text` as a new note at `relative`, or at the next free `Name 1.md`, `Name 2.md`, …
/// beside it, and return the path used. It never replaces a file: this saves a draft whose
/// note was moved or deleted outside the app, and only on the user's word. Missing folders
/// inside the vault are made again; a missing vault is not.
pub fn save_new_note(root: &Path, relative: &str, text: &str) -> Result<String, String> {
    checked_relative(root, relative)?;
    if !root.is_dir() {
        return Err(format!("Vault folder not found: {}", root.display()));
    }
    let (folder, name) = match relative.rsplit_once('/') {
        Some((folder, name)) => (folder, name),
        None => ("", relative),
    };
    // `checked_relative` saw an ASCII `.md`, in any case; the new note keeps it as written.
    let (stem, extension) = name.split_at(name.len() - 3);
    let directory = root.join(folder);
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    for n in 0..=999 {
        let name = if n == 0 {
            format!("{stem}{extension}")
        } else {
            format!("{stem} {n}{extension}")
        };
        let path = directory.join(&name);
        let created = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path);
        match created {
            Ok(mut file) => {
                if let Err(e) = file
                    .write_all(text.as_bytes())
                    .and_then(|()| file.sync_all())
                {
                    // Leave no half-written note behind.
                    let _ = std::fs::remove_file(&path);
                    return Err(e.to_string());
                }
                return Ok(if folder.is_empty() {
                    name
                } else {
                    format!("{folder}/{name}")
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("Too many notes with this name in this folder.".into())
}

/// The text appended to a note when a reply is saved: the reply, then a source line.
pub fn saved_block(reply: &str, title: &str, at: chrono::DateTime<chrono::Local>) -> String {
    format!(
        "\n{}\n\n— Foundry · {title} · {}\n",
        reply.trim_end(),
        at.format("%Y-%m-%d %H:%M")
    )
}

/// Append `block` to an existing Markdown note, leaving its earlier text as it was.
pub fn append_to_note(root: &Path, relative: &str, block: &str) -> Result<(), String> {
    let path = checked_relative(root, relative)?;
    match read_document(&path)? {
        Document::Text(document) => append_with(&path, document, block),
        // Why the editor could not open it as text either: not UTF-8, too large, a line too
        // long, or binary.
        Document::Unsupported(reason) => Err(reason),
        Document::Image { .. } | Document::Video { .. } => {
            Err("Only Markdown notes can be appended to.".into())
        }
    }
}

fn append_with(path: &Path, document: TextDocument, block: &str) -> Result<(), String> {
    let mut text = document.text.clone();
    if text.is_empty() {
        text.push_str(block.strip_prefix('\n').unwrap_or(block));
    } else {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(block);
    }
    save_document(path, &document, &text)
        .map(|_| ())
        .map_err(|error| {
            // The editor asks for a reload; an append reads the note afresh on each try.
            if error == CHANGED_ON_DISK {
                "The note changed while saving. Try again.".into()
            } else {
                error
            }
        })
}

#[cfg(test)]
mod tests;
