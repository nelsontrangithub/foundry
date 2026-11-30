//! Runs Atlassian's Teamwork Graph CLI (`twg`) for Jira. `twg login` owns
//! authentication: Foundry never reads, stores or passes its credentials, and
//! asks only for machine-readable output on a pinned contract version.
use std::process::Command;

use serde_json::Value;

pub(crate) const INSTALL_HINT: &str =
    "Install Atlassian's twg CLI with `brew install --cask teamwork-graph-cli`, then check again.";
pub(crate) const SIGN_IN_HINT: &str = "Run `twg login` in Terminal, then check again.";
const OUTPUT: [&str; 6] = [
    "--output",
    "json",
    "--api-version",
    "v2",
    "--output-summary",
    "none",
];

pub(super) fn installed() -> bool {
    crate::scm::resolve_gui_binary("twg").is_some()
}

/// Runs `twg <args>` and returns the `data` of its JSON envelope.
pub(super) fn run(args: &[&str]) -> Result<Value, String> {
    let binary = crate::scm::resolve_gui_binary("twg")
        .ok_or_else(|| format!("twg is not installed. {INSTALL_HINT}"))?;
    let mut command = Command::new(binary);
    command.args(args).args(OUTPUT).env("NO_COLOR", "1");
    crate::shell_env::apply_gui_env(&mut command);
    let output = super::super::bounded::output(&mut command, "twg")?;
    envelope(
        output.status.success(),
        &output.stdout,
        &String::from_utf8_lossy(&output.stderr),
    )
}

/// Reads one JSON envelope. Failures carry `{ok: false, error}` on stdout;
/// success carries `{apiVersion, command, data}`.
fn envelope(success: bool, stdout: &[u8], stderr: &str) -> Result<Value, String> {
    let value: Option<Value> = serde_json::from_slice(stdout).ok();
    if let Some(error) = value
        .as_ref()
        .filter(|value| !success || value.get("ok") == Some(&Value::Bool(false)))
        .and_then(|value| value.get("error"))
    {
        return Err(error_message(error));
    }
    if !success {
        let detail = stderr.lines().map(str::trim).find(|line| !line.is_empty());
        return Err(match detail {
            Some(line) => format!("twg failed: {line}"),
            None => "twg failed without an error message".into(),
        });
    }
    value
        .ok_or("twg returned invalid JSON")?
        .get_mut("data")
        .map(Value::take)
        .ok_or_else(|| "twg returned no data".into())
}

fn error_message(error: &Value) -> String {
    let text = |key: &str| {
        error
            .get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    if text("code") == Some("AUTH_REQUIRED") {
        return format!("twg is not signed in. {SIGN_IN_HINT}");
    }
    text("summary")
        .or_else(|| text("message"))
        .unwrap_or("twg returned an error")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_out_errors_point_at_twg_login() {
        let stdout = include_str!("fixtures/signed-out.json");
        assert_eq!(
            envelope(false, stdout.as_bytes(), "Error: authentication required.").unwrap_err(),
            format!("twg is not signed in. {SIGN_IN_HINT}")
        );
    }

    #[test]
    fn other_errors_use_twgs_summary_then_message() {
        let error = |body: &str| envelope(false, body.as_bytes(), "").unwrap_err();
        assert_eq!(
            error(r#"{"ok":false,"error":{"code":"NOT_FOUND","summary":"No work item ABC-1.","message":"404"}}"#),
            "No work item ABC-1."
        );
        assert_eq!(
            error(r#"{"ok":false,"error":{"code":"X","message":"Site unavailable"}}"#),
            "Site unavailable"
        );
    }

    #[test]
    fn a_failure_without_an_envelope_reports_stderr() {
        assert_eq!(
            envelope(false, b"", "\n  boom\nmore").unwrap_err(),
            "twg failed: boom"
        );
        assert_eq!(
            envelope(false, b"", "").unwrap_err(),
            "twg failed without an error message"
        );
    }

    #[test]
    fn success_returns_the_envelope_data() {
        let stdout = br#"{"apiVersion":"v2","command":"x","data":{"items":[1]},"meta":{}}"#;
        assert_eq!(
            envelope(true, stdout, "").unwrap(),
            serde_json::json!({"items": [1]})
        );
        assert_eq!(
            envelope(true, b"not json", "").unwrap_err(),
            "twg returned invalid JSON"
        );
        assert_eq!(
            envelope(true, br#"{"apiVersion":"v2"}"#, "").unwrap_err(),
            "twg returned no data"
        );
    }
}
