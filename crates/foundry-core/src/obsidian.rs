//! Obsidian vault support: an in-memory index of a vault folder, title search and link resolution.
pub mod cli;
pub mod config;
mod links;
mod vault;
mod write;

pub use links::split_target;
pub use vault::{scan, VaultIndex, VaultNote, MAX_ENTRIES};
pub use write::{append_to_note, checked_relative, create_note, save_new_note, saved_block};
