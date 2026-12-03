//! Settings → Obsidian: the switch, the vault folder, and what Foundry found about it.
use crate::{
    controls::secondary_button,
    obsidian::{CliStatus, Vault, VaultEvent},
    settings::{Section, SettingsView},
};
use foundry_core::obsidian::{cli, config};
use gpui::{AnyElement, Context, PathPromptOptions, SharedString, Subscription, Task, prelude::*};
use std::path::Path;

const CHECKING: &str = "Checking…";
const CHOOSE: &str = "Choose a vault folder";

/// The status rows that come from disk.
#[derive(Clone, Debug, PartialEq)]
struct Status {
    registered: String,
    links: String,
}

/// The page's status, kept off the render path: the disk rows are read when the page opens
/// and when the vault folder changes, the vault row follows the vault owner's events, and the
/// command line row is the vault owner's own check of the tool, which runs again each time the
/// page opens.
#[derive(Default)]
pub(in crate::settings) struct ObsidianState {
    /// The folder `status` describes; `None` until the first read starts.
    checked: Option<Option<String>>,
    status: Option<Status>,
    vault: Option<SharedString>,
    _read: Option<Task<()>>,
    vault_events: Option<Subscription>,
}

fn status(vault: Option<&Path>, registry: Option<&str>, links: Option<bool>) -> Status {
    let registered = match vault {
        None => CHOOSE.into(),
        Some(vault) => match registry.and_then(|json| config::vault_id(json, vault)) {
            Some(id) => format!("Yes ({id})"),
            None => "No. Open this folder as a vault in Obsidian once.".into(),
        },
    };
    let links = match links {
        Some(true) => "On".into(),
        Some(false) => format!("Off. {}", cli::LINKS_HINT),
        None => "Unknown".into(),
    };
    Status { registered, links }
}

/// Blocking: reads Obsidian's registry and the vault's settings.
fn read_status(vault: Option<&Path>) -> Status {
    let registry = vault
        .and(config::registry_path())
        .and_then(|path| std::fs::read_to_string(path).ok());
    status(
        vault,
        registry.as_deref(),
        vault.and_then(config::always_update_links),
    )
}

/// The Command line row: the version the configured vault's tool reported, or what is missing.
fn command_line(vault: Option<&Path>, status: &CliStatus) -> String {
    if vault.is_none() {
        return CHOOSE.into();
    }
    match status {
        CliStatus::Unchecked => CHECKING.into(),
        CliStatus::Ready { version, .. } => version.clone(),
        CliStatus::Old(version) => {
            format!("Version {version} is older than {}", cli::MIN_VERSION)
        }
        CliStatus::NotRunning { .. } => cli::NOT_RUNNING_HINT.into(),
        CliStatus::NotAVault => cli::NOT_A_VAULT_HINT.into(),
        CliStatus::Missing => format!("Not installed. {}", cli::INSTALL_HINT),
    }
}

fn vault_summary(vault: &Vault) -> SharedString {
    if vault.root().is_none() {
        return CHOOSE.into();
    }
    if let Some(error) = vault.error() {
        return error.to_owned().into();
    }
    match vault.index().map(|index| index.notes.len()) {
        Some(1) => "1 note".into(),
        Some(count) => format!("{count} notes").into(),
        None => CHECKING.into(),
    }
}

impl SettingsView {
    /// Start the page's reads when it opens or its folder changes; leaving the page drops them.
    pub(in crate::settings) fn sync_obsidian(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Obsidian {
            self.obsidian = ObsidianState::default();
            return;
        }
        if self.obsidian.vault_events.is_none() {
            let vault = crate::obsidian::vault(cx);
            // The page opened: the tool and the links setting may have changed in Obsidian since
            // the last check, and the vault page shows the same answer as this one.
            vault.update(cx, |vault, cx| vault.recheck_cli(cx));
            self.obsidian.vault = Some(vault_summary(vault.read(cx)));
            self.obsidian.vault_events =
                Some(cx.subscribe(&vault, |this, vault, _: &VaultEvent, cx| {
                    this.obsidian.vault = Some(vault_summary(vault.read(cx)));
                    cx.notify();
                }));
        }
        let folder = self.prefs.obsidian_vault.clone();
        if self.obsidian.checked.as_ref() == Some(&folder) {
            return;
        }
        self.obsidian.checked = Some(folder.clone());
        self.obsidian.status = None;
        let work = cx
            .background_executor()
            .spawn(async move { read_status(folder.as_deref().map(Path::new)) });
        // Replacing the task drops a read for a folder no longer chosen.
        self.obsidian._read = Some(cx.spawn(async move |this, cx| {
            let status = work.await;
            let _ = this.update(cx, |this, cx| {
                this.obsidian.status = Some(status);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn choose_obsidian_vault(&mut self, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Choose Obsidian vault".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = prompt.await
                && let Some(path) = paths.into_iter().next()
            {
                let folder = path.to_string_lossy().into_owned();
                let _ = this.update(cx, |this, cx| {
                    this.update(cx, |prefs| prefs.obsidian_vault = Some(folder))
                });
            }
        })
        .detach();
    }

    pub(super) fn obsidian_page(&mut self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut page = self.local_feature_page(Section::Obsidian, cx);
        let folder: SharedString = self.prefs.obsidian_vault.as_deref().map_or_else(
            || "No vault chosen".into(),
            |folder| crate::panel_kit::home_relative(Path::new(folder)).into(),
        );
        let choose = secondary_button("obsidian-choose-vault", "Choose vault folder", false, false)
            .debug_selector(|| "obsidian-choose-vault".into())
            .child("Choose…")
            .on_click(cx.listener(|this, _, _, cx| this.choose_obsidian_vault(cx)))
            .into_any_element();
        let folder_row = self.row(None, true, folder, None, vec![choose]);
        page.push(self.group(
            Some("obsidian-vault"),
            false,
            "Vault",
            None,
            None,
            vec![folder_row],
        ));

        let command_line: SharedString = {
            let vault = crate::obsidian::vault(cx);
            let vault = vault.read(cx);
            command_line(vault.root(), vault.cli()).into()
        };
        let disk = |pick: fn(&Status) -> &String| -> SharedString {
            self.obsidian
                .status
                .as_ref()
                .map_or(CHECKING.into(), |status| pick(status).clone().into())
        };
        let rows = [
            (
                "Vault",
                self.obsidian.vault.clone().unwrap_or(CHECKING.into()),
            ),
            ("Registered in Obsidian", disk(|s| &s.registered)),
            ("Command line", command_line),
            ("Automatically update internal links", disk(|s| &s.links)),
        ]
        .into_iter()
        .enumerate()
        .map(|(ix, (label, value))| self.row(None, ix == 0, label, Some(value), Vec::new()))
        .collect();
        page.push(self.group(Some("obsidian-status"), false, "Status", None, None, rows));
        page
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Preferences, SettingsContext};
    use foundry_core::obsidian::cli::Cli;
    use gpui::TestAppContext;
    use std::{path::PathBuf, sync::Arc};

    #[gpui::test]
    fn opening_the_page_checks_the_tool_again(cx: &mut TestAppContext) {
        let folder = tempfile::tempdir().unwrap();
        let vault = cx.update(crate::obsidian::vault);
        vault.update(cx, |vault, cx| {
            vault.simulate_cli_check(|_| (CliStatus::Missing, None));
            vault.configure(Some(folder.path().to_path_buf()), cx)
        });
        cx.run_until_parked();
        let state =
            |cx: &mut TestAppContext| vault.read_with(cx, |vault, _| format!("{:?}", vault.cli()));
        assert_eq!(state(cx), "Missing");

        // Obsidian's command line was turned on since: opening Settings → Obsidian finds it,
        // so its row and the vault page agree.
        vault.update(cx, |vault, _| {
            vault.simulate_cli_check(|_| (CliStatus::NotAVault, None))
        });
        let prefs = Preferences {
            obsidian: true,
            obsidian_vault: Some(folder.path().to_string_lossy().into_owned()),
            ..Preferences::default()
        };
        cx.add_window(|_, cx| {
            SettingsView::new(Section::Obsidian, prefs, SettingsContext::default(), cx)
        });
        cx.run_until_parked();
        assert_eq!(state(cx), "NotAVault");
    }

    #[test]
    fn status_rows_name_each_state_and_its_fix() {
        let vault = tempfile::tempdir().unwrap();
        let registry = serde_json::json!({
            "vaults": {"a1b2c3": {"path": vault.path(), "ts": 1, "open": true}}
        })
        .to_string();
        let found = status(Some(vault.path()), Some(&registry), Some(true));
        assert_eq!(found.registered, "Yes (a1b2c3)");
        assert_eq!(found.links, "On");

        let missing = status(Some(vault.path()), None, Some(false));
        assert_eq!(
            missing.registered,
            "No. Open this folder as a vault in Obsidian once."
        );
        assert_eq!(missing.links, format!("Off. {}", cli::LINKS_HINT));

        let unchosen = status(None, Some(&registry), None);
        assert_eq!(unchosen.registered, CHOOSE);
        assert_eq!(unchosen.links, "Unknown");
    }

    #[test]
    fn command_line_row_reports_the_checked_tool() {
        let root = Path::new("/vault");
        let cli = || {
            Arc::new(Cli::new(
                PathBuf::from("/nonexistent/obsidian"),
                "0123456789abcdef".into(),
                root.to_path_buf(),
            ))
        };
        let row = |status: CliStatus| command_line(Some(root), &status);
        assert_eq!(
            row(CliStatus::Ready {
                cli: cli(),
                version: "1.15.2".into()
            }),
            "1.15.2"
        );
        assert_eq!(
            row(CliStatus::Old("1.12.7".into())),
            "Version 1.12.7 is older than 1.15.1"
        );
        assert_eq!(
            row(CliStatus::NotRunning { cli: cli() }),
            cli::NOT_RUNNING_HINT
        );
        assert_eq!(row(CliStatus::NotAVault), cli::NOT_A_VAULT_HINT);
        assert_eq!(
            row(CliStatus::Missing),
            format!("Not installed. {}", cli::INSTALL_HINT)
        );
        assert_eq!(row(CliStatus::Unchecked), CHECKING);
        // With no vault there is nothing to check the tool against.
        assert_eq!(command_line(None, &CliStatus::Unchecked), CHOOSE);
    }
}
