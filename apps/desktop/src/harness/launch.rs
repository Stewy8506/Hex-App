//! Harness discovery: `PATH` binaries, registry-published distributions, and
//! user-configured commands.
//!
//! Distribution kinds mirror the ACP registry: `binary`, `npx`, `uvx`, and the
//! explicit `custom` escape hatch. Discovery never silently downloads: it
//! reports what is installed and how to install what is missing.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hex_harness::{
    HarnessInstance, HarnessInstanceId, HarnessKind, LaunchDistribution, LaunchSpec,
};
use serde::Deserialize;

/// A harness that could be launched from this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HarnessCandidate {
    /// Stable instance id (`claude-acp`, `gemini`, `codex`, …).
    pub id: String,
    /// Operator-facing name.
    pub name: String,
    pub kind: HarnessKind,
    pub launch: LaunchSpec,
    /// What the operator must install when `available` is false.
    pub install_hint: String,
    /// The launch command resolves on this machine.
    pub available: bool,
}

impl HarnessCandidate {
    pub fn into_instance(self) -> HarnessInstance {
        HarnessInstance::new(
            HarnessInstanceId::new(self.id),
            self.kind,
            self.name,
            self.launch,
        )
    }
}

/// Resolve an executable on `PATH`. Mirrors `which(1)` for the pieces we need.
pub fn which(command: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    which_in(command, &path)
}

/// Testable `PATH` lookup.
pub fn which_in(command: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    if command.contains('/') {
        let candidate = PathBuf::from(command);
        return is_executable(&candidate).then_some(candidate);
    }
    for dir in std::env::split_paths(path) {
        let candidate = dir.join(command);
        if is_executable(&candidate) {
            return Some(candidate);
        }
    }
    None
}

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.is_file()
}

/// Built-in launch specs for agents we know how to start. Each entry is only
/// offered when its distribution actually resolves.
pub fn builtin_candidates() -> Vec<HarnessCandidate> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    builtin_candidates_with_path(&path)
}

pub fn builtin_candidates_with_path(path: &std::ffi::OsStr) -> Vec<HarnessCandidate> {
    let npx = which_in("npx", path).is_some();
    let uvx = which_in("uvx", path).is_some();
    let mut candidates = Vec::new();

    // Claude Code's official ACP adapter ships on npm.
    let launch = LaunchSpec::npx("@zed-industries/claude-code-acp", vec![]);
    candidates.push(HarnessCandidate {
        id: "claude-acp".to_string(),
        name: "Claude Code (ACP)".to_string(),
        kind: HarnessKind::Acp,
        install_hint: "npm i -g npx, then Claude Code's ACP adapter runs on demand".to_string(),
        available: npx,
        launch,
    });

    for (id, name, command, args, hint) in [
        (
            "gemini",
            "Gemini CLI",
            "gemini",
            vec!["--experimental-acp".to_string()],
            "npm i -g @google/gemini-cli",
        ),
        (
            "kiro",
            "Kiro",
            "kiro-cli",
            vec!["acp".to_string()],
            "install Kiro CLI from kiro.dev",
        ),
        (
            "opencode",
            "OpenCode",
            "opencode",
            vec!["acp".to_string()],
            "npm i -g opencode-ai",
        ),
    ] {
        let available = which_in(command, path).is_some();
        candidates.push(HarnessCandidate {
            id: id.to_string(),
            name: name.to_string(),
            kind: HarnessKind::Acp,
            launch: LaunchSpec::binary(command, args),
            install_hint: hint.to_string(),
            available,
        });
    }

    // Python-distributed agents are launched through uvx when available.
    candidates.push(HarnessCandidate {
        id: "uvx-agent".to_string(),
        name: "Python ACP agent (uvx)".to_string(),
        kind: HarnessKind::Acp,
        launch: LaunchSpec::uvx("agent-client-protocol", vec!["serve".to_string()]),
        install_hint: "install uv (https://docs.astral.sh/uv/) and the agent package".to_string(),
        available: uvx,
    });

    candidates
}

/// Claude Code's native CLI, discovered separately from its ACP adapter.
pub fn claude_candidate(path: &std::ffi::OsStr) -> HarnessCandidate {
    let available = which_in("claude", path).is_some();
    HarnessCandidate {
        id: "claude-native".to_string(),
        name: "Claude Code".to_string(),
        kind: HarnessKind::Claude,
        launch: LaunchSpec::binary(
            "claude",
            vec![
                "-p".to_string(),
                "--input-format".to_string(),
                "stream-json".to_string(),
                "--output-format".to_string(),
                "stream-json".to_string(),
                "--verbose".to_string(),
                "--include-partial-messages".to_string(),
                "--permission-prompt-tool".to_string(),
                "stdio".to_string(),
            ],
        ),
        install_hint: "npm i -g @anthropic-ai/claude-code, then run `claude` once to sign in"
            .to_string(),
        available,
    }
}

/// Codex ships its own app-server; discovered separately from ACP agents.
pub fn codex_candidate(path: &std::ffi::OsStr) -> HarnessCandidate {
    let available = which_in("codex", path).is_some();
    HarnessCandidate {
        id: "codex".to_string(),
        name: "Codex".to_string(),
        kind: HarnessKind::Codex,
        launch: LaunchSpec::binary("codex", vec!["app-server".to_string()]),
        install_hint: "npm i -g @openai/codex".to_string(),
        available,
    }
}

/// Qoder CLI speaks spec-pure ACP via `--acp`. The installer ships the entry
/// point as `qodercli`; docs also call it `qoder`, so accept either name.
pub fn qoder_candidate(path: &std::ffi::OsStr) -> HarnessCandidate {
    let found = ["qoder", "qodercli"]
        .into_iter()
        .find(|name| which_in(name, path).is_some());
    let available = found.is_some();
    HarnessCandidate {
        id: "qoder".to_string(),
        name: "Qoder".to_string(),
        kind: HarnessKind::Qoder,
        launch: LaunchSpec::binary(found.unwrap_or("qodercli"), vec!["--acp".to_string()]),
        install_hint: "curl -fsSL https://qoder.com/install | bash, then run `qodercli login`"
            .to_string(),
        available,
    }
}

/// One agent in the published ACP registry document.
#[derive(Debug, Clone, Deserialize)]
pub struct RegistryAgent {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub version: Option<String>,
    pub distribution: RegistryDistribution,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct RegistryDistribution {
    #[serde(default)]
    pub binary: Option<RegistryBinary>,
    #[serde(default)]
    pub npx: Option<RegistryPackage>,
    #[serde(default)]
    pub uvx: Option<RegistryPackage>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegistryBinary {
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Optional sha256 of the published artifact.
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RegistryPackage {
    pub package: String,
    #[serde(default)]
    pub args: Vec<String>,
}

/// `registry.json` document served by the ACP registry.
#[derive(Debug, Clone, Deserialize)]
pub struct RegistryDocument {
    #[serde(default)]
    pub agents: Vec<RegistryAgent>,
}

impl RegistryDistribution {
    /// First distribution kind this client knows how to launch.
    pub fn launch_spec(&self) -> Option<LaunchSpec> {
        if let Some(binary) = self.binary.as_ref() {
            let mut spec = LaunchSpec::binary(binary.command.clone(), binary.args.clone());
            spec.sha256 = binary.sha256.clone();
            return Some(spec);
        }
        if let Some(npx) = self.npx.as_ref() {
            return Some(LaunchSpec::npx(npx.package.clone(), npx.args.clone()));
        }
        if let Some(uvx) = self.uvx.as_ref() {
            return Some(LaunchSpec::uvx(uvx.package.clone(), uvx.args.clone()));
        }
        None
    }
}

/// Parse a registry document and resolve each entry against `PATH`.
pub fn candidates_from_registry(
    document: &str,
    path: &std::ffi::OsStr,
) -> Result<Vec<HarnessCandidate>, String> {
    let document: RegistryDocument =
        serde_json::from_str(document).map_err(|err| format!("invalid ACP registry: {err}"))?;
    let mut candidates = Vec::new();
    for agent in document.agents {
        let Some(launch) = agent.distribution.launch_spec() else {
            continue;
        };
        let available = which_in(&launch.command, path).is_some();
        let install_hint = match launch.distribution {
            LaunchDistribution::Npx => format!("npx {}", launch.args.join(" ")),
            LaunchDistribution::Uvx => format!("uvx {}", launch.args.join(" ")),
            LaunchDistribution::Bin => format!("install `{}`", launch.command),
            LaunchDistribution::Custom => "custom command".to_string(),
        };
        candidates.push(HarnessCandidate {
            id: agent.id,
            name: agent.name,
            kind: HarnessKind::Acp,
            launch,
            install_hint,
            available,
        });
    }
    Ok(candidates)
}

/// Merge discovered candidates, keeping the first entry for each id.
pub fn merge_candidates(
    builtins: Vec<HarnessCandidate>,
    registry: Vec<HarnessCandidate>,
) -> Vec<HarnessCandidate> {
    let mut by_id: BTreeMap<String, HarnessCandidate> = BTreeMap::new();
    for candidate in builtins.into_iter().chain(registry) {
        by_id.entry(candidate.id.clone()).or_insert(candidate);
    }
    by_id.into_values().collect()
}

/// User-entered command, parsed into a launch spec. The operator explicitly
/// accepted local execution by saving it.
pub fn custom_instance(id: &str, name: &str, command_line: &str) -> Option<HarnessInstance> {
    let mut parts = command_line.split_whitespace();
    let command = parts.next()?;
    let args: Vec<String> = parts.map(str::to_string).collect();
    let launch = LaunchSpec::custom(command, args);
    launch.validate().ok()?;
    Some(HarnessInstance::new(
        HarnessInstanceId::new(id),
        HarnessKind::Acp,
        name,
        launch,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_bin(dir: &tempfile::TempDir, name: &str) {
        let path = dir.path().join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[test]
    fn which_finds_executables_only_on_the_given_path() {
        let dir = tempfile::tempdir().unwrap();
        fake_bin(&dir, "gemini");
        let path = std::ffi::OsString::from(dir.path());
        assert_eq!(which_in("gemini", &path), Some(dir.path().join("gemini")));
        assert_eq!(which_in("missing-agent", &path), None);
    }

    #[test]
    fn builtin_candidates_track_what_is_installed() {
        let dir = tempfile::tempdir().unwrap();
        fake_bin(&dir, "gemini");
        let path = std::ffi::OsString::from(dir.path());
        let candidates = builtin_candidates_with_path(&path);
        let gemini = candidates
            .iter()
            .find(|candidate| candidate.id == "gemini")
            .unwrap();
        assert!(gemini.available);
        assert_eq!(gemini.launch.command, "gemini");
        assert_eq!(gemini.launch.args, vec!["--experimental-acp".to_string()]);
        assert_eq!(gemini.kind, HarnessKind::Acp);

        let claude = candidates
            .iter()
            .find(|candidate| candidate.id == "claude-acp")
            .unwrap();
        assert!(!claude.available, "no npx on the empty PATH");
        assert!(claude.install_hint.contains("npx"));
    }

    #[test]
    fn codex_candidate_uses_the_app_server_subcommand() {
        let dir = tempfile::tempdir().unwrap();
        fake_bin(&dir, "codex");
        let candidate = codex_candidate(&std::ffi::OsString::from(dir.path()));
        assert_eq!(candidate.kind, HarnessKind::Codex);
        assert_eq!(candidate.launch.args, vec!["app-server".to_string()]);
        assert!(candidate.available);
    }

    #[test]
    fn qoder_candidate_accepts_either_entry_point_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::ffi::OsString::from(dir.path());
        let missing = qoder_candidate(&path);
        assert!(!missing.available);
        assert_eq!(missing.kind, HarnessKind::Qoder);
        assert!(missing.install_hint.contains("qodercli login"));

        fake_bin(&dir, "qodercli");
        let candidate = qoder_candidate(&path);
        assert!(candidate.available);
        assert_eq!(candidate.launch.command, "qodercli");
        assert_eq!(candidate.launch.args, vec!["--acp".to_string()]);

        fake_bin(&dir, "qoder");
        assert_eq!(qoder_candidate(&path).launch.command, "qoder");
    }

    #[test]
    fn registry_document_is_parsed_and_resolved_against_path() {
        let dir = tempfile::tempdir().unwrap();
        fake_bin(&dir, "opencode");
        let path = std::ffi::OsString::from(dir.path());
        let document = r#"{
            "agents": [
                {
                    "id": "opencode",
                    "name": "OpenCode",
                    "description": "ACP agent",
                    "version": "1.2.3",
                    "distribution": { "binary": { "command": "opencode", "args": ["acp"] } }
                },
                {
                    "id": "npx-agent",
                    "name": "NPX Agent",
                    "distribution": { "npx": { "package": "@scope/agent", "args": ["--acp"] } }
                },
                {
                    "id": "unlaunchable",
                    "name": "Nothing",
                    "distribution": {}
                }
            ]
        }"#;
        let candidates = candidates_from_registry(document, &path).unwrap();
        assert_eq!(
            candidates.len(),
            2,
            "entries with no distribution are skipped"
        );
        let opencode = &candidates[0];
        assert!(opencode.available);
        assert_eq!(opencode.launch.distribution, LaunchDistribution::Bin);
        let npx_agent = &candidates[1];
        assert!(!npx_agent.available);
        assert_eq!(npx_agent.launch.command, "npx");
        assert!(npx_agent.launch.args.contains(&"@scope/agent".to_string()));
    }

    #[test]
    fn invalid_registry_is_reported_not_ignored() {
        assert!(candidates_from_registry("{not json", std::ffi::OsStr::new("")).is_err());
    }

    #[test]
    fn merging_keeps_the_first_entry_per_id() {
        let dir = tempfile::tempdir().unwrap();
        let path = std::ffi::OsString::from(dir.path());
        let builtins = builtin_candidates_with_path(&path);
        let registry = candidates_from_registry(
            r#"{"agents":[{"id":"gemini","name":"Gemini from registry","distribution":{"npx":{"package":"g"}}}]}"#,
            &path,
        )
        .unwrap();
        let merged = merge_candidates(builtins, registry);
        let gemini = merged.iter().find(|c| c.id == "gemini").unwrap();
        assert_eq!(gemini.name, "Gemini CLI");
    }

    #[test]
    fn custom_commands_require_a_non_empty_program() {
        let instance = custom_instance("mine", "Mine", "/opt/agent --acp").unwrap();
        assert_eq!(instance.kind, HarnessKind::Acp);
        let launch = instance.launch.unwrap();
        assert_eq!(launch.command, "/opt/agent");
        assert_eq!(launch.args, vec!["--acp".to_string()]);
        assert!(custom_instance("mine", "Mine", "   ").is_none());
    }
}
