//! OpenCode's model catalog.
//!
//! OpenCode runs over ACP, which only advertises models once a session has
//! started. The picker needs them before that, so ask the CLI directly:
//! `opencode models` prints one `provider/model` id per line, covering every
//! upstream provider the user has connected.

use std::path::Path;
use std::time::Duration;

use hex_harness::{HarnessError, HarnessInstance, ModelEntry};

/// How long `opencode models` may take; the first call starts its background service.
const CATALOG_TIMEOUT: Duration = Duration::from_secs(30);

/// The OpenCode executable behind `instance`, if it is OpenCode.
pub fn opencode_command(instance: &HarnessInstance) -> Option<String> {
    let spec = instance.launch_spec().ok()?;
    let program = Path::new(spec.command.trim()).file_stem()?.to_str()?;
    (program == "opencode" || instance.id.as_str() == "opencode").then(|| spec.command.clone())
}

/// Run `opencode models` and parse its output.
pub async fn opencode_model_catalog(
    command: &str,
    env: &[(String, String)],
) -> Result<Vec<ModelEntry>, HarnessError> {
    let mut cmd = tokio::process::Command::new(command);
    cmd.arg("models")
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let output = tokio::time::timeout(CATALOG_TIMEOUT, cmd.output())
        .await
        .map_err(|_| HarnessError::Transport("`opencode models` timed out".to_string()))?
        .map_err(|err| HarnessError::Io(format!("could not run `{command} models`: {err}")))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let detail = stderr.lines().rev().find(|line| !line.trim().is_empty());
        return Err(HarnessError::Transport(format!(
            "`opencode models` failed: {}",
            detail.unwrap_or("no output").trim()
        )));
    }
    Ok(parse_opencode_models(&String::from_utf8_lossy(
        &output.stdout,
    )))
}

/// Parse `provider/model` lines; anything else (banners, blank lines) is skipped.
pub fn parse_opencode_models(stdout: &str) -> Vec<ModelEntry> {
    stdout
        .lines()
        .map(str::trim)
        .filter_map(|line| {
            let (provider, model) = line.split_once('/')?;
            let valid = |part: &str| !part.is_empty() && !part.contains(char::is_whitespace);
            (valid(provider) && valid(model)).then(|| ModelEntry {
                id: line.to_string(),
                name: model.to_string(),
                provider: Some(provider.to_string()),
                switchable: true,
                ..Default::default()
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_provider_model_lines() {
        let models = parse_opencode_models(
            "anthropic/claude-opus-5-5\n\nconsole-nvidia/nvidia/nemotron-3-ultra\nnot a model\n",
        );
        let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "anthropic/claude-opus-5-5",
                "console-nvidia/nvidia/nemotron-3-ultra"
            ]
        );
        assert_eq!(models[1].name, "nvidia/nemotron-3-ultra");
        assert_eq!(models[1].provider.as_deref(), Some("console-nvidia"));
    }
}
