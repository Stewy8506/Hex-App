//! Qoder CLI helpers: the login probe behind the composer pill and picker.
//!
//! Qoder sessions are driven by the kind-aware `AcpAdapter` (`qodercli --acp`);
//! only the auth surface is Qoder-specific. Credentials live in the OS
//! keychain, so the CLI's own `status` subcommand is the only honest probe.

use std::time::Duration;

/// Result of querying `qodercli status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QoderAuthStatus {
    pub logged_in: bool,
    pub username: String,
    pub login_method: String,
}

/// Parses the key/value text output of `qodercli status`. Signed out it prints
/// `Account: Not logged in`; signed in it prints `Username:`/`Login Method:`.
pub fn parse_qoder_auth_status(raw: &str) -> Option<QoderAuthStatus> {
    let field = |key: &str| {
        raw.lines()
            .find_map(|line| line.strip_prefix(key).map(str::trim))
            .map(str::to_string)
    };
    if let Some(account) = field("Account:") {
        if account.eq_ignore_ascii_case("not logged in") {
            return Some(QoderAuthStatus {
                logged_in: false,
                username: String::new(),
                login_method: String::new(),
            });
        }
    }
    let username = field("Username:")?;
    Some(QoderAuthStatus {
        logged_in: true,
        username,
        login_method: field("Login Method:").unwrap_or_default(),
    })
}

/// `qodercli status` starts the whole Node CLI and checks in with Qoder's
/// servers: about 7 s on a warm machine, so 5 s timed out signed-in users.
const QODER_STATUS_TIMEOUT: Duration = Duration::from_secs(25);

/// Probes local Qoder CLI authentication status (`qodercli status`). The CLI
/// is a Node binary, so allow a slower cold start than the native probes.
pub async fn probe_qoder_auth_status(command: &str) -> Result<QoderAuthStatus, String> {
    let program = if command.trim().is_empty() {
        "qodercli"
    } else {
        command.trim()
    };
    let mut cmd = tokio::process::Command::new(program);
    cmd.arg("status")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(QODER_STATUS_TIMEOUT, cmd.output())
        .await
        .map_err(|_| "Timed out checking `qodercli status`".to_string())?
        .map_err(|err| format!("Failed to run `{program} status`: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if let Some(status) = parse_qoder_auth_status(&stdout) {
        return Ok(status);
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if !output.status.success() && !stderr.is_empty() {
        return Err(stderr);
    }
    Err("Unexpected output from `qodercli status`".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_signed_in_status() {
        let raw = "Version: 1.1.103\nUsername: Ada Lovelace\nEmail: ada@example.com\nUser Type: personal_lite\nLogin Method: browser\nAuth Source: local\n";
        let status = parse_qoder_auth_status(raw).unwrap();
        assert!(status.logged_in);
        assert_eq!(status.username, "Ada Lovelace");
        assert_eq!(status.login_method, "browser");
    }

    #[test]
    fn parses_signed_out_status() {
        let raw = "Version: 1.1.103\nAccount: Not logged in\n";
        let status = parse_qoder_auth_status(raw).unwrap();
        assert!(!status.logged_in);
        assert!(status.username.is_empty());
    }

    #[test]
    fn unrelated_output_is_not_guessed() {
        assert!(parse_qoder_auth_status("bash: qodercli: command not found").is_none());
        assert!(parse_qoder_auth_status("").is_none());
    }
}
