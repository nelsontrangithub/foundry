//! The `obsidian` command line tool: locating the binary, running commands
//! against one vault, and reading their output.
//!
//! The CLI reports most failures as plain text on stdout with exit status 0, so
//! every call goes through [`checked`]. Each command runs with `vault=<id>`
//! first and the vault root as its working directory: without both the CLI acts
//! on the active vault, which may be a different one.
use crate::bounded::{self, Stdin};
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{Mutex, PoisonError};
use unicode_normalization::UnicodeNormalization;

const LABEL: &str = "Obsidian CLI";

pub const FALLBACK_BINARY: &str = "/Applications/Obsidian.app/Contents/MacOS/obsidian-cli";
pub const MIN_VERSION: &str = "1.15.1";
pub const INSTALL_HINT: &str =
    "Install Obsidian 1.15.1 or later, then turn on Settings → General → Command line interface.";
pub const LINKS_HINT: &str =
    "Turn on Settings → Files and links → Automatically update internal links in this vault.";
pub const NOT_A_VAULT_HINT: &str =
    "Open this folder in Obsidian once (Open folder as vault) so its command line tool can reach it.";
pub const NOT_RUNNING_HINT: &str = "Open Obsidian, then try again.";

/// Every command is answered by the running app; with Obsidian closed, each one fails with
/// this text, `version` included.
pub fn is_not_running(error: &str) -> bool {
    error.starts_with("The CLI is unable to find Obsidian")
}

/// `obsidian` on the login-shell PATH, else the binary inside the app bundle.
pub fn resolve_binary() -> Option<PathBuf> {
    resolve_binary_from(
        crate::scm::resolve_gui_binary("obsidian"),
        Path::new(FALLBACK_BINARY),
    )
}

fn resolve_binary_from(found: Option<PathBuf>, fallback: &Path) -> Option<PathBuf> {
    found.or_else(|| fallback.is_file().then(|| fallback.to_path_buf()))
}

/// One file matching a search, with the matching lines (1-based) when the
/// match was in the text rather than only the name.
#[derive(Clone, Debug, PartialEq)]
pub struct SearchHit {
    pub path: String,
    pub lines: Vec<(u32, String)>,
}

/// A vault-scoped handle on the CLI. `vault` is the id from `obsidian.json`
/// and `root` is that vault's folder.
#[derive(Debug)]
pub struct Cli {
    binary: PathBuf,
    vault: String,
    root: PathBuf,
}

impl Cli {
    pub fn new(binary: PathBuf, vault: String, root: PathBuf) -> Self {
        Self {
            binary,
            vault,
            root,
        }
    }

    /// `args` are pre-joined `key=value` entries or bare flags such as `inline`.
    /// Each becomes one argv entry; nothing passes through a shell.
    fn command(&self, name: &str, args: &[&str]) -> Command {
        let mut command = Command::new(&self.binary);
        command
            .arg(format!("vault={}", self.vault))
            .arg(name)
            .args(args)
            .current_dir(&self.root);
        command
    }

    fn run(&self, mut command: Command) -> Result<String, String> {
        checked(bounded::output(&mut command, LABEL, Stdin::Pipe)?)
    }

    pub fn version(&self) -> Result<String, String> {
        parse_version(&self.run(self.command("version", &[]))?)
    }

    pub fn search(&self, query: &str, limit: usize) -> Result<Vec<SearchHit>, String> {
        let query = format!("query={query}");
        let limit = format!("limit={limit}");
        let stdout = self.run(self.command("search:context", &[&query, &limit, "format=json"]))?;
        parse_search(&stdout)
    }

    /// Today's daily note, relative to the vault root.
    pub fn daily_path(&self) -> Result<String, String> {
        parse_daily_path(&self.run(self.command("daily:path", &[]))?)
    }

    /// Today's daily note, created from the user's daily-note template when it does not exist
    /// yet, relative to the vault root. `daily:path` only names the note; `daily:read` creates
    /// a missing one and prints its text, which is not needed here.
    pub fn open_daily(&self) -> Result<String, String> {
        let [mut read, path] = self.open_daily_commands();
        exited(bounded::output(&mut read, LABEL, Stdin::Pipe)?)?;
        parse_daily_path(&self.run(path)?)
    }

    fn open_daily_commands(&self) -> [Command; 2] {
        [
            self.command("daily:read", &[]),
            self.command("daily:path", &[]),
        ]
    }

    /// Appends `content` to today's daily note exactly as given. The CLI turns
    /// every `\n` and `\t` in a value into a newline or tab with no way to
    /// escape them, so the text is sent in pieces that never contain either
    /// sequence, joined with `inline`. One append's pieces never interleave with
    /// another's from this process (see [`append_in_order`]). A failed call is
    /// never retried: the earlier pieces may already be in the note. The CLI
    /// rejects empty content, so empty text is refused here without a call.
    pub fn daily_append(&self, content: &str) -> Result<(), String> {
        if content.is_empty() {
            return Err("Nothing to add.".into());
        }
        append_in_order(self.daily_append_commands(content), |command| {
            self.run(command)
        })
    }

    fn daily_append_commands(&self, content: &str) -> Vec<Command> {
        split_escapes(content)
            .iter()
            .enumerate()
            .map(|(index, piece)| {
                let piece = format!("content={piece}");
                if index == 0 {
                    self.command("daily:append", &[&piece])
                } else {
                    self.command("daily:append", &["inline", &piece])
                }
            })
            .collect()
    }

    /// Gives the note at `path` the file name `stem` plus its own extension, and returns its
    /// new vault-relative path.
    pub fn rename(&self, path: &str, stem: &str) -> Result<String, String> {
        new_path(&self.run(self.rename_command(path, stem))?, "Renamed", path)
    }

    /// Obsidian adds the note's extension only to a name without a dot: `name=Next.js basics`
    /// would leave the note with no extension at all. So the name always carries the note's
    /// own extension, in its own case.
    fn rename_command(&self, path: &str, stem: &str) -> Command {
        let (path, stem) = (nfc(path), nfc(stem));
        let (path, stem) = (path.as_str(), stem.as_str());
        let file = file_name(path);
        let name = match file.rfind('.').filter(|&dot| dot > 0) {
            Some(dot) => format!("name={stem}{}", &file[dot..]),
            None => format!("name={stem}"),
        };
        self.command("rename", &[&format!("path={path}"), &name])
    }

    /// Moves the note into `folder` and returns its new vault-relative path. The empty folder
    /// is the vault root.
    pub fn move_to(&self, path: &str, folder: &str) -> Result<String, String> {
        new_path(&self.run(self.move_command(path, folder))?, "Moved", path)
    }

    /// `to=` names the destination file, not the folder: Obsidian takes a `to=` holding a dot
    /// (a folder such as `v2.0`) as a file path, and refuses an empty one. The vault root is
    /// the bare file name.
    fn move_command(&self, path: &str, folder: &str) -> Command {
        let (path, folder) = (nfc(path), nfc(folder));
        let (path, folder) = (path.as_str(), folder.as_str());
        let file = file_name(path);
        let to = if folder.is_empty() {
            format!("to={file}")
        } else {
            format!("to={folder}/{file}")
        };
        self.command("move", &[&format!("path={path}"), &to])
    }
}

/// A vault path in the composed Unicode form (NFC) Obsidian keeps every path in. A macOS file
/// name may be stored decomposed, and Obsidian does not find a note by that spelling. Only
/// paths go through here: appended text is never normalized.
fn nfc(path: &str) -> String {
    path.nfc().collect()
}

/// The last component of a vault-relative path.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Turns a finished CLI call into its stdout, or the CLI's own error text.
fn checked(output: Output) -> Result<String, String> {
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    if let Some(line) = stdout.lines().find(|line| !line.trim().is_empty()) {
        if line.starts_with("Error:") {
            return Err(line.trim().to_string());
        }
    }
    if stdout.trim() == "Vault not found." {
        return Err("Vault not found.".into());
    }
    exited(output)?;
    Ok(stdout)
}

/// A call that exited non-zero fails with its stderr, else its stdout, else the exit code.
/// Its stdout is not read otherwise, for commands that print a note's own text.
fn exited(output: Output) -> Result<(), String> {
    if output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    for text in [stderr.trim(), stdout.trim()] {
        if !text.is_empty() {
            return Err(text.to_string());
        }
    }
    Err(match output.status.code() {
        Some(code) => format!("{LABEL} exited with {code}"),
        None => format!("{LABEL} was stopped by a signal"),
    })
}

fn unexpected(what: &str) -> String {
    format!("{LABEL} returned unexpected {what}")
}

/// `1.15.1 (installer 1.15.1)` -> `1.15.1`. Anything but a dotted number first is not a
/// version: with its command line switch off, the app answers a sentence instead.
fn parse_version(stdout: &str) -> Result<String, String> {
    stdout
        .split_whitespace()
        .next()
        .filter(|version| {
            version.contains('.')
                && version
                    .split('.')
                    .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
        .map(str::to_string)
        .ok_or_else(|| unexpected("version output"))
}

fn parse_daily_path(stdout: &str) -> Result<String, String> {
    match stdout.trim() {
        "" => Err(unexpected("daily note output")),
        path => Ok(path.to_string()),
    }
}

/// `Renamed: <old> -> <new>` / `Moved: <old> -> <new>` -> `<new>`. The known prefix is cut,
/// since either path may itself contain ` -> `. Obsidian echoes the old path as it resolved
/// it, in composed form.
fn new_path(stdout: &str, verb: &str, old: &str) -> Result<String, String> {
    let stdout = stdout.trim();
    stdout
        .strip_prefix(&format!("{verb}: {} -> ", nfc(old)))
        .map(str::trim)
        .filter(|new| !new.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{}: {stdout}", unexpected("output")))
}

#[derive(Deserialize)]
struct RawHit {
    file: String,
    /// Absent or empty when only the name matched.
    #[serde(default)]
    matches: Vec<RawMatch>,
}

#[derive(Deserialize)]
struct RawMatch {
    line: u32,
    text: String,
}

fn parse_search(stdout: &str) -> Result<Vec<SearchHit>, String> {
    if stdout.trim() == "No matches found." {
        return Ok(Vec::new());
    }
    let hits: Vec<RawHit> =
        serde_json::from_str(stdout).map_err(|_| unexpected("search output"))?;
    Ok(hits
        .into_iter()
        .map(|hit| SearchHit {
            path: hit.file,
            lines: hit.matches.into_iter().map(|m| (m.line, m.text)).collect(),
        })
        .collect())
}

/// Cuts `content` between every `\` and an immediately following `n` or `t`,
/// so no piece holds either two-character sequence and the pieces rejoin to
/// exactly `content`.
fn split_escapes(content: &str) -> Vec<&str> {
    let bytes = content.as_bytes();
    let mut pieces = Vec::new();
    let mut start = 0;
    for index in 0..bytes.len().saturating_sub(1) {
        if bytes[index] == b'\\' && matches!(bytes[index + 1], b'n' | b't') {
            pieces.push(&content[start..=index]);
            start = index + 1;
        }
    }
    pieces.push(&content[start..]);
    pieces
}

/// Held across one append's pieces, for every vault: two appends started together (two saves
/// to today's note, or a save and Append to today) would otherwise interleave their pieces.
static DAILY_APPEND: Mutex<()> = Mutex::new(());

/// Runs one append's pieces in order with `run`, while no other append from this process
/// runs. An append that panicked leaves nothing half-held, so the next one goes ahead.
fn append_in_order(
    commands: Vec<Command>,
    mut run: impl FnMut(Command) -> Result<String, String>,
) -> Result<(), String> {
    let _one_at_a_time = DAILY_APPEND.lock().unwrap_or_else(PoisonError::into_inner);
    for (index, command) in commands.into_iter().enumerate() {
        run(command).map_err(|error| partial_failure(error, index))?;
    }
    Ok(())
}

fn partial_failure(error: String, pieces_sent: usize) -> String {
    if pieces_sent == 0 {
        error
    } else {
        format!("{error} (part of the text was already added to today's note)")
    }
}

/// Whether dotted numeric `version` is at least `min`; unreadable versions are not.
pub fn version_at_least(version: &str, min: &str) -> bool {
    fn parts(version: &str) -> Option<Vec<u64>> {
        version
            .trim()
            .split('.')
            .map(|part| part.parse().ok())
            .collect()
    }
    let (Some(mut version), Some(mut min)) = (parts(version), parts(min)) else {
        return false;
    };
    let len = version.len().max(min.len());
    version.resize(len, 0);
    min.resize(len, 0);
    version >= min
}

#[cfg(test)]
mod tests;
