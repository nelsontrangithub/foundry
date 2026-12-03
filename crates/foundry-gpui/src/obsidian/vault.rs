//! The app-wide owner of the configured vault: its folder, in-memory index and scan error,
//! and the state of Obsidian's command line tool for it. Every window, the page, and Settings
//! read this one entity.
use foundry_core::obsidian::{
    MAX_ENTRIES, VaultIndex,
    cli::{self, Cli},
    config, scan,
};
use foundry_macos::filesystem_events::{Change, Watch};
use gpui::{App, AppContext, AsyncApp, Context, Entity, EventEmitter, Global, Task, WeakEntity};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

/// Quiet period that coalesces a burst of file events into one rescan.
const THROTTLE: Duration = Duration::from_millis(250);
const WATCH_UNAVAILABLE: &str = "Live refresh is unavailable for this folder.";
/// What an action waiting on the first check of the command line tool says.
pub(crate) const CHECKING_HINT: &str = "Checking Obsidian's command line tool…";

pub(crate) enum VaultEvent {
    Changed,
}

/// What Foundry knows about Obsidian's command line tool for the configured vault.
#[derive(Clone, Debug, Default)]
pub(crate) enum CliStatus {
    /// Not checked yet for this folder, or no folder is configured.
    #[default]
    Unchecked,
    /// No binary was found, or it does not answer (its switch in Obsidian is off).
    Missing,
    /// The binary was found, but Obsidian's registry does not list this folder.
    NotAVault,
    /// The binary and the vault id were found, but Obsidian was not running to answer.
    NotRunning {
        cli: Arc<Cli>,
    },
    /// The installed version, older than `cli::MIN_VERSION`.
    Old(String),
    Ready {
        cli: Arc<Cli>,
        version: String,
    },
}

/// Read the tool's state from what was found: the binary, the folder's id in Obsidian's
/// registry, and what `version` answered. A version check that fails for any reason but
/// Obsidian not running means the tool cannot be used.
pub(crate) fn classify(
    binary: Option<PathBuf>,
    vault_id: Option<String>,
    root: &Path,
    version: impl FnOnce(&Cli) -> Result<String, String>,
) -> CliStatus {
    let Some(binary) = binary else {
        return CliStatus::Missing;
    };
    let Some(vault_id) = vault_id else {
        return CliStatus::NotAVault;
    };
    let cli = Cli::new(binary, vault_id, root.to_path_buf());
    match version(&cli) {
        Ok(version) if cli::version_at_least(&version, cli::MIN_VERSION) => CliStatus::Ready {
            cli: Arc::new(cli),
            version,
        },
        Ok(version) => CliStatus::Old(version),
        Err(error) if cli::is_not_running(&error) => CliStatus::NotRunning { cli: Arc::new(cli) },
        Err(_) => CliStatus::Missing,
    }
}

/// Whether an action through the command line tool can run, or what the user must do first.
/// Rename and Move also need Obsidian to rewrite links on its own (`needs_links`).
pub(crate) fn action_gate(
    cli: &CliStatus,
    links: Option<bool>,
    needs_links: bool,
) -> Result<(), &'static str> {
    match cli {
        CliStatus::Unchecked => Err(CHECKING_HINT),
        CliStatus::Missing | CliStatus::Old(_) => Err(cli::INSTALL_HINT),
        CliStatus::NotAVault => Err(cli::NOT_A_VAULT_HINT),
        CliStatus::NotRunning { .. } | CliStatus::Ready { .. } => {
            if needs_links && links != Some(true) {
                Err(cli::LINKS_HINT)
            } else {
                Ok(())
            }
        }
    }
}

/// A check of the tool for a vault folder: its state and, when the version check failed, the
/// tool's own words.
type CheckCli = fn(&Path) -> (CliStatus, Option<String>);

/// Blocking: finds the binary (which may start the login shell), reads Obsidian's registry,
/// and asks the running app for its version.
#[cfg_attr(
    test,
    allow(dead_code, reason = "tests never run the command line tool")
)]
fn check_cli(root: &Path) -> (CliStatus, Option<String>) {
    let vault_id = config::registry_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|json| config::vault_id(&json, root));
    let mut failure = None;
    let status = classify(cli::resolve_binary(), vault_id, root, |cli| {
        cli.version()
            .inspect_err(|error| failure = Some(error.clone()))
    });
    (status, failure)
}

#[derive(Default)]
pub(crate) struct Vault {
    root: Option<PathBuf>,
    index: Option<Arc<VaultIndex>>,
    /// What the vault page should tell the user. Precedence, most severe first:
    /// a failed scan (no index), then truncation (index kept), then an unavailable
    /// watch (index kept). Every scan recomputes this from all three, so a healthy
    /// scan never erases a standing watch problem and a note never hides a scan failure.
    error: Option<String>,
    /// The folder could not be watched; the index is only as fresh as the last scan.
    watch_failed: bool,
    pub(super) generation: u64,
    /// The walk in flight and its `cancel` flag. At most one walk runs at a time: the walk
    /// is blocking work on the background executor, and dropping its task does not stop it.
    scan: Option<(Task<()>, Arc<AtomicBool>)>,
    /// How many rescans have been asked for. Each request's number is this count just after
    /// it; the count is never reset, not even for another folder.
    requested: u64,
    /// The last request the published index reflects: the value of `requested` when the walk
    /// behind it started. Only a published walk sets it, and walks start one after another,
    /// so it only grows.
    covered: u64,
    watch: Option<Task<()>>,
    /// The command line tool's state for this folder, checked at each `configure` and each
    /// `recheck_cli`.
    cli: CliStatus,
    /// The check in flight. A new folder or a later check replaces it, so only the latest check
    /// of the configured folder publishes.
    cli_check: Option<Task<()>>,
    /// `alwaysUpdateLinks` from `.obsidian/app.json`, read by each walk beside the index and by
    /// each check of the tool.
    links: Option<bool>,
    #[cfg(test)]
    test_open: Option<OpenWatch>,
    #[cfg(test)]
    test_check: Option<CheckCli>,
    /// Walks handed to the background executor, for tests.
    #[cfg(test)]
    walks: usize,
}

type OpenWatch = fn(&Path) -> Option<Stream>;

/// An open watch. Tests always substitute a silent one (see `opener`).
enum Stream {
    Native(Watch),
    #[cfg(test)]
    Silent,
}

impl EventEmitter<VaultEvent> for Vault {}

impl Vault {
    /// Point the owner at `root`, or at nothing. A new folder drops the previous
    /// folder's index, error and tasks, then watches and scans the new one; the same
    /// folder changes nothing.
    pub(crate) fn configure(&mut self, root: Option<PathBuf>, cx: &mut Context<Self>) {
        if self.root == root {
            return;
        }
        // The old folder's walk stops at its next folder and never publishes, and dropping
        // the watch task closes its stream. Nothing waits for the old walk: the new folder's
        // scan starts as soon as its watch opens. Request numbers carry on, so the new
        // folder's first publish covers requests made for the old one: a reader waiting on
        // a request checks the folder too.
        if let Some((_, cancel)) = self.scan.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.generation += 1;
        self.index = None;
        self.error = None;
        self.links = None;
        self.watch_failed = false;
        self.watch = None;
        self.cli = CliStatus::Unchecked;
        self.cli_check = None;
        if let Some(root) = &root {
            let open = self.opener();
            let watched = root.clone();
            self.watch =
                Some(cx.spawn(async move |this, cx| observe(this, watched, open, cx).await));
        }
        self.root = root;
        self.recheck_cli(cx);
        cx.emit(VaultEvent::Changed);
        cx.notify();
    }

    /// Check the command line tool again and re-read the links setting, on the background
    /// executor. Nothing tells Foundry when Obsidian starts, its command line switch flips or
    /// `.obsidian/app.json` changes (`.obsidian` is not watched), so the page and Settings →
    /// Obsidian ask each time they show. What is known stays until the answer replaces it; a
    /// later check replaces this one, and another folder drops it.
    pub(crate) fn recheck_cli(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        let check = self.checker();
        let work = cx
            .background_executor()
            .spawn(async move { (check(&root).0, config::always_update_links(&root)) });
        self.cli_check = Some(cx.spawn(async move |this, cx| {
            let (status, links) = work.await;
            let _ = this.update(cx, |vault, cx| {
                vault.cli = status;
                vault.links = links;
                vault.cli_check = None;
                cx.notify();
            });
        }));
    }

    /// Read the folder again on the background executor, and return the request's number:
    /// the index reflects the folder as it was at the request once `covered` reaches it. A
    /// request while a walk runs folds into one walk that starts when the running one
    /// finishes. With no folder there is nothing to read, and the last number is returned.
    pub(crate) fn rescan(&mut self, cx: &mut Context<Self>) -> u64 {
        if self.root.is_none() {
            return self.requested;
        }
        self.requested += 1;
        if self.scan.is_none() {
            self.start_scan(cx);
        }
        self.requested
    }

    fn start_scan(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root.clone() else {
            return;
        };
        self.generation += 1;
        let generation = self.generation;
        // The walk reads the folder after every request so far was made.
        let covers = self.requested;
        #[cfg(test)]
        {
            self.walks += 1;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let work = cx.background_executor().spawn({
            let cancel = cancel.clone();
            async move {
                let result = scan(&root, MAX_ENTRIES, &cancel)?;
                Some((result, config::always_update_links(&root)))
            }
        });
        let task = cx.spawn(async move |this, cx| {
            // A cancelled walk has nothing to publish.
            let Some((result, links)) = work.await else {
                return;
            };
            let _ = this.update(cx, |vault, cx| {
                vault.finish_scan(generation, covers, result, links, cx)
            });
        });
        self.scan = Some((task, cancel));
    }

    /// Publish the walk `generation`, which reflects every request up to `covers`, and the
    /// links setting it read, then start one more walk if requests arrived while it ran.
    pub(super) fn finish_scan(
        &mut self,
        generation: u64,
        covers: u64,
        result: Result<VaultIndex, String>,
        links: Option<bool>,
        cx: &mut Context<Self>,
    ) {
        // A walk of a folder no longer configured never publishes nor advances `covered`.
        if generation != self.generation {
            return;
        }
        self.scan = None;
        let (index, error) = match result {
            Ok(index) => {
                let note = index.truncated.then(|| {
                    format!("Showing the first {MAX_ENTRIES} entries; the vault has more.")
                });
                let unavailable = self.watch_failed.then(|| WATCH_UNAVAILABLE.to_owned());
                (Some(index), note.or(unavailable))
            }
            Err(error) => (None, Some(error)),
        };
        // Every finished walk publishes, so the index keeps moving through a long burst of
        // file events. It publishes even when equal: the index records only names and sizes,
        // so an equal index can still hide an edited note. Readers compare file text themselves.
        self.index = index.map(Arc::new);
        self.error = error;
        self.links = links;
        self.covered = covers;
        cx.emit(VaultEvent::Changed);
        cx.notify();
        // A request that arrived while this walk ran may name a change the walk had already
        // passed, so one more walk reads the folder for all of them. A reader waiting on its
        // own request compares `covered`, not the next publish.
        if self.requested > covers {
            self.start_scan(cx);
        }
    }

    pub(crate) fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }

    /// The last rescan request the published index reflects. A publish below the number a
    /// `rescan` returned came from a walk that may have read the folder before that change.
    pub(crate) fn covered(&self) -> u64 {
        self.covered
    }

    pub(crate) fn index(&self) -> Option<Arc<VaultIndex>> {
        self.index.clone()
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(crate) fn cli(&self) -> &CliStatus {
        &self.cli
    }

    /// Whether Obsidian rewrites links when a note is renamed or moved, as of the last walk.
    /// `None` when the setting could not be read.
    pub(crate) fn links_safe(&self) -> Option<bool> {
        self.links
    }

    /// Run `call` with the vault's command line tool on the background executor; the tool's
    /// own deadline bounds it. When Obsidian was not running at the last check, the check runs
    /// again first, in the same task, and its result is published; `call` runs only if the
    /// tool is ready then. Without a ready tool, the result says why.
    pub(crate) fn run_cli<T: Send + 'static>(
        &mut self,
        call: impl FnOnce(&Cli) -> Result<T, String> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Result<T, String>> {
        let (root, checked) = match (&self.root, &self.cli) {
            (Some(_), CliStatus::Ready { cli, .. }) => {
                let cli = cli.clone();
                return cx.background_executor().spawn(async move { call(&cli) });
            }
            (Some(root), CliStatus::NotRunning { cli }) => (root.clone(), cli.clone()),
            (_, status) => {
                let hint = action_gate(status, None, false)
                    .err()
                    .unwrap_or(CHECKING_HINT);
                return Task::ready(Err(hint.to_owned()));
            }
        };
        let check = self.checker();
        cx.spawn(async move |this, cx| {
            let (status, failure) = cx
                .background_executor()
                .spawn(async move { check(&root) })
                .await;
            let ready = match &status {
                CliStatus::Ready { cli, .. } => Ok(cli.clone()),
                other => Err(failure.unwrap_or_else(|| {
                    action_gate(other, None, false)
                        .err()
                        .unwrap_or(CHECKING_HINT)
                        .to_owned()
                })),
            };
            let _ = this.update(cx, |vault, cx| vault.finish_recheck(&checked, status, cx));
            let cli = ready?;
            cx.background_executor()
                .spawn(async move { call(&cli) })
                .await
        })
    }

    /// Publish a re-check only while the state it re-checked is still the vault's: another
    /// folder, or a re-check that already published, has its own.
    fn finish_recheck(&mut self, checked: &Arc<Cli>, status: CliStatus, cx: &mut Context<Self>) {
        if matches!(&self.cli, CliStatus::NotRunning { cli } if Arc::ptr_eq(cli, checked)) {
            self.cli = status;
            cx.notify();
        }
    }

    /// A watch task exists and its stream opened (the task ends when it could not).
    #[cfg(test)]
    pub(super) fn watching(&self) -> bool {
        self.watch.is_some() && !self.watch_failed
    }

    /// The `cancel` flag of the walk in flight.
    #[cfg(test)]
    pub(super) fn walk_cancel(&self) -> Option<Arc<AtomicBool>> {
        self.scan.as_ref().map(|(_, cancel)| cancel.clone())
    }

    #[cfg(test)]
    pub(super) fn walks(&self) -> usize {
        self.walks
    }

    #[cfg(test)]
    pub(super) fn holds_tasks(&self) -> bool {
        self.scan.is_some() || self.watch.is_some() || self.cli_check.is_some()
    }

    /// Tests set the tool's state directly; they never run the real tool.
    #[cfg(test)]
    pub(crate) fn set_cli_status(&mut self, status: CliStatus, cx: &mut Context<Self>) {
        self.cli = status;
        cx.notify();
    }

    /// Tests stand in for the check of the tool, which by default finds nothing to report.
    #[cfg(test)]
    pub(crate) fn simulate_cli_check(&mut self, check: CheckCli) {
        self.test_check = Some(check);
    }

    #[cfg(not(test))]
    fn checker(&self) -> CheckCli {
        check_cli
    }

    #[cfg(test)]
    fn checker(&self) -> CheckCli {
        self.test_check.unwrap_or(|_| (CliStatus::Unchecked, None))
    }

    #[cfg(not(test))]
    fn opener(&self) -> OpenWatch {
        open_watch
    }

    #[cfg(test)]
    fn opener(&self) -> OpenWatch {
        // Every gpui test gets a silent stream: a native one wakes from its own thread,
        // which the deterministic test scheduler rejects.
        self.test_open.unwrap_or(|_| Some(Stream::Silent))
    }

    /// Tests stand in for a folder FSEvents cannot open, keeping them off native timing.
    #[cfg(test)]
    pub(super) fn simulate_unavailable_watch(&mut self) {
        self.test_open = Some(|_| None);
    }

    /// The default under test, kept so a test can say it depends on it. Tests call
    /// `rescan` themselves, as a delivered event would.
    #[cfg(test)]
    pub(super) fn simulate_silent_watch(&mut self) {
        self.test_open = Some(|_| Some(Stream::Silent));
    }

    fn watch_state(&mut self, started: bool, cx: &mut Context<Self>) {
        self.watch_failed = !started;
        self.rescan(cx);
    }
}

/// Obsidian rewrites `.obsidian/` (workspace state) and `.trash/` constantly, and the scan
/// skips both, so the stream never reports them and they cannot cause rescans.
#[cfg_attr(test, allow(dead_code, reason = "tests never open a native stream"))]
fn open_watch(root: &Path) -> Option<Stream> {
    let excluded = [root.join(".obsidian"), root.join(".trash")];
    Watch::start_excluding(&[root.to_path_buf()], &excluded).map(Stream::Native)
}

/// Keep the vault fresh while it is configured. Each (re)start scans once the stream is
/// live, so nothing that changes between the first read and the stream start is missed.
async fn observe(vault: WeakEntity<Vault>, root: PathBuf, open: OpenWatch, cx: &mut AsyncApp) {
    loop {
        let path = root.clone();
        let watch = cx
            .background_executor()
            .spawn(async move { open(&path) })
            .await;
        let started = watch.is_some();
        if vault
            .update(cx, |vault, cx| vault.watch_state(started, cx))
            .is_err()
        {
            return;
        }
        // The folder cannot be watched; the scan above stands until it is configured again.
        // A missing folder is not that case: FSEvents still opens a stream on it, and the
        // watch is kept on purpose so the vault recovers by itself when the folder reappears
        // (root-changed, then reopen, then rescan). Only turning the feature off stops it.
        let watch = match watch {
            None => return,
            Some(Stream::Native(watch)) => watch,
            #[cfg(test)]
            Some(Stream::Silent) => return std::future::pending().await,
        };
        loop {
            let change = watch.changed().await;
            cx.background_executor().timer(THROTTLE).await;
            let change = change.max(watch.pending());
            if change == Change::Reopen {
                // The folder was moved, removed or unmounted. Reopen the same configured
                // path: it may now hold a different folder, or none yet.
                break;
            }
            if vault.update(cx, |vault, cx| vault.rescan(cx)).is_err() {
                return;
            }
        }
    }
}

struct VaultGlobal(Entity<Vault>);
impl Global for VaultGlobal {}

/// The vault owner, created on first use.
pub(crate) fn vault(cx: &mut App) -> Entity<Vault> {
    if let Some(global) = cx.try_global::<VaultGlobal>() {
        return global.0.clone();
    }
    let vault = cx.new(|_| Vault::default());
    cx.set_global(VaultGlobal(vault.clone()));
    vault
}
