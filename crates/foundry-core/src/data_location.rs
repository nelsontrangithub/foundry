//! Where the app keeps its database by default.
use std::path::PathBuf;

pub fn foundry_database() -> Option<PathBuf> {
    let base = crate::shell_env::home()?.join("Library/Application Support");
    Some(base.join("com.nelsontran.foundry/foundry.db"))
}
