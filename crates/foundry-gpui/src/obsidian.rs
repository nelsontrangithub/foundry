//! The Obsidian vault page, and Save to Obsidian for replies.
mod actions;
mod page;
mod save_menu;
mod tree;
mod vault;
mod view;

pub(crate) use crate::file_link::OpenVaultLink;
pub(crate) use page::{ObsidianPage, PageEvent};
pub(crate) use save_menu::{
    CHOOSE_NOTE, DAILY_NOTE, NotePickerEvent, SaveMenu, VaultNotePicker, save_reply,
    save_reply_to_today,
};
pub(crate) use vault::{CliStatus, Vault, VaultEvent, vault};

#[cfg(test)]
mod tests;
