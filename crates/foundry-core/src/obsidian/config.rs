//! Vault identity from Obsidian's own registry, the one vault setting Foundry reads, and the
//! `obsidian://open` link.
use std::path::{Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// Obsidian's registry of known vaults.
pub fn registry_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/obsidian/obsidian.json"))
}

fn normalized(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| {
        let text = path.to_string_lossy();
        PathBuf::from(text.trim_end_matches('/'))
    })
}

/// The id Obsidian registered for the vault at `vault`, from the registry's JSON text.
pub fn vault_id(registry_json: &str, vault: &Path) -> Option<String> {
    let registry: serde_json::Value = serde_json::from_str(registry_json).ok()?;
    let vaults = registry.get("vaults")?.as_object()?;
    let wanted = normalized(vault);
    vaults.iter().find_map(|(id, entry)| {
        let path = entry.get("path")?.as_str()?;
        (normalized(Path::new(path)) == wanted).then(|| id.clone())
    })
}

/// The registered id, or the folder name when the vault is not registered or the registry is
/// unreadable. Obsidian's URI accepts either.
pub fn identity(vault: &Path) -> String {
    registry_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|json| vault_id(&json, vault))
        .unwrap_or_else(|| {
            vault
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
}

/// Whether Obsidian keeps links in step on rename. `None` when `.obsidian/app.json` can't be
/// read or parsed; `Some(false)` when the key is absent, since Obsidian's default is off.
pub fn always_update_links(vault: &Path) -> Option<bool> {
    let text = std::fs::read_to_string(vault.join(".obsidian/app.json")).ok()?;
    let settings: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(
        settings
            .get("alwaysUpdateLinks")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false),
    )
}

fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char)
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// `obsidian://open` link for a note, with every byte outside the unreserved set escaped.
/// The path is sent in composed Unicode (NFC), as Obsidian names it.
pub fn open_uri(vault: &str, relative: &str) -> String {
    let relative: String = relative.nfc().collect();
    format!(
        "obsidian://open?vault={}&file={}",
        encode(vault),
        encode(&relative)
    )
}

#[cfg(test)]
mod tests;
