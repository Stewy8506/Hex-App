//! Harness identity: protocol kind (driver) vs. configured instance.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::HarnessError;

/// Protocol family an adapter speaks.
///
/// This is the *driver* identity. Several instances of one kind (two Claude
/// accounts, two Codex workspaces) are distinct [`HarnessInstance`]s.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HarnessKind {
    /// The HEX Agent runtime (`hex-protocol` superset of ACP).
    Hex,
    /// A spec-pure Agent Client Protocol agent (Claude Code ACP, Gemini, Kiro, …).
    Acp,
    /// `codex app-server` JSON-RPC/stdio.
    Codex,
    /// Claude Code's native `stream-json` CLI interface.
    Claude,
    /// Qoder CLI's spec-pure ACP interface (`qodercli --acp`).
    Qoder,
}

impl HarnessKind {
    /// Stable identifier used in the catalog and preferences JSON.
    pub fn id(self) -> &'static str {
        match self {
            Self::Hex => "hex",
            Self::Acp => "acp",
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Qoder => "qoder",
        }
    }

    /// UI copy for the harness picker. The plan prefers "Agent"/"Backend"
    /// wording over "harness" in operator-facing strings.
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Hex => "HEX Agent",
            Self::Acp => "ACP agent",
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
            Self::Qoder => "Qoder",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "hex" => Some(Self::Hex),
            "acp" => Some(Self::Acp),
            "codex" => Some(Self::Codex),
            "claude" => Some(Self::Claude),
            "qoder" => Some(Self::Qoder),
            _ => None,
        }
    }
}

impl fmt::Display for HarnessKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.id())
    }
}

/// Stable identifier for one configured harness instance.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HarnessInstanceId(String);

impl HarnessInstanceId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The built-in HEX Agent instance, always present.
    pub fn hex() -> Self {
        Self::new("hex")
    }
}

impl fmt::Display for HarnessInstanceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for HarnessInstanceId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for HarnessInstanceId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

/// How a harness distribution is launched.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LaunchDistribution {
    /// A binary resolved on `PATH`.
    Bin,
    /// An npm-distributed agent run through `npx`.
    Npx,
    /// A Python-distributed agent run through `uvx`.
    Uvx,
    /// A user-entered command. Explicit local-execution trust decision.
    Custom,
}

impl LaunchDistribution {
    pub fn id(self) -> &'static str {
        match self {
            Self::Bin => "binary",
            Self::Npx => "npx",
            Self::Uvx => "uvx",
            Self::Custom => "custom",
        }
    }
}

/// A launchable command for one harness instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchSpec {
    pub distribution: LaunchDistribution,
    /// Executable as written (`codex`, `npx`, `uvx`, or a user path).
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Optional integrity digest for registry-discovered distributions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl LaunchSpec {
    pub fn binary(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            distribution: LaunchDistribution::Bin,
            command: command.into(),
            args,
            env: BTreeMap::new(),
            sha256: None,
        }
    }

    pub fn npx(package: impl Into<String>, args: Vec<String>) -> Self {
        let mut argv = vec!["-y".to_string(), package.into()];
        argv.extend(args);
        Self {
            distribution: LaunchDistribution::Npx,
            command: "npx".to_string(),
            args: argv,
            env: BTreeMap::new(),
            sha256: None,
        }
    }

    pub fn uvx(package: impl Into<String>, args: Vec<String>) -> Self {
        let mut argv = vec![package.into()];
        argv.extend(args);
        Self {
            distribution: LaunchDistribution::Uvx,
            command: "uvx".to_string(),
            args: argv,
            env: BTreeMap::new(),
            sha256: None,
        }
    }

    pub fn custom(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            distribution: LaunchDistribution::Custom,
            command: command.into(),
            args,
            env: BTreeMap::new(),
            sha256: None,
        }
    }

    /// Human-readable command line for install hints and diagnostics.
    pub fn command_line(&self) -> String {
        let mut line = self.command.clone();
        for arg in &self.args {
            line.push(' ');
            line.push_str(arg);
        }
        line
    }

    /// Reject specs that cannot be launched at all. Custom specs may use an
    /// absolute or relative path but never an empty command.
    pub fn validate(&self) -> Result<(), HarnessError> {
        if self.command.trim().is_empty() {
            return Err(HarnessError::Io("launch command is empty".to_string()));
        }
        Ok(())
    }
}

/// Per-instance default model and mode applied to new sessions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstanceDefaults {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// One configured harness instance: what to launch, and its defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HarnessInstance {
    pub id: HarnessInstanceId,
    pub kind: HarnessKind,
    /// Operator-facing label (`HEX Agent`, `Claude Code (ACP)`, …).
    pub name: String,
    /// `None` for in-process harnesses (the HEX runtime binary is resolved by
    /// the protocol crate itself).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<LaunchSpec>,
    /// Workspace this instance is pinned to, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<PathBuf>,
    /// The protocol advertises `session/load`, so this instance can resume.
    #[serde(default)]
    pub can_resume: bool,
    #[serde(default)]
    pub defaults: InstanceDefaults,
}

impl HarnessInstance {
    /// The built-in HEX Agent instance. The runtime binary is spawned by
    /// `hex-protocol`, so no launch spec is needed.
    pub fn hex() -> Self {
        Self {
            id: HarnessInstanceId::hex(),
            kind: HarnessKind::Hex,
            name: HarnessKind::Hex.display_name().to_string(),
            launch: None,
            workspace: None,
            can_resume: true,
            defaults: InstanceDefaults::default(),
        }
    }

    pub fn new(
        id: impl Into<HarnessInstanceId>,
        kind: HarnessKind,
        name: impl Into<String>,
        launch: LaunchSpec,
    ) -> Self {
        Self {
            id: id.into(),
            kind,
            name: name.into(),
            launch: Some(launch),
            workspace: None,
            can_resume: false,
            defaults: InstanceDefaults::default(),
        }
    }

    pub fn with_workspace(mut self, workspace: impl Into<PathBuf>) -> Self {
        self.workspace = Some(workspace.into());
        self
    }

    pub fn with_resume(mut self, can_resume: bool) -> Self {
        self.can_resume = can_resume;
        self
    }

    pub fn launch_spec(&self) -> Result<&LaunchSpec, HarnessError> {
        self.launch
            .as_ref()
            .ok_or_else(|| HarnessError::unsupported(format!("{} has no launch spec", self.name)))
    }
}

/// One model advertised by a harness.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_limit: Option<u64>,
    /// The harness will accept a live switch to this model.
    #[serde(default)]
    pub switchable: bool,
    /// Reasoning effort ids the model accepts, lowest first; empty when it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub efforts: Vec<String>,
    /// The effort the harness uses when none is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    /// The agent's own one-line blurb (Qoder: `Reasoning · Vision · 0.40x Credit`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_round_trips_through_ids() {
        for kind in [
            HarnessKind::Hex,
            HarnessKind::Acp,
            HarnessKind::Codex,
            HarnessKind::Claude,
            HarnessKind::Qoder,
        ] {
            assert_eq!(HarnessKind::parse(kind.id()), Some(kind));
            assert!(!kind.display_name().is_empty());
        }
        assert_eq!(HarnessKind::parse("nope"), None);
    }

    #[test]
    fn npx_spec_prepends_yes() {
        let spec = LaunchSpec::npx("@zed-industries/claude-code-acp", vec![]);
        assert_eq!(spec.command, "npx");
        assert_eq!(spec.args, vec!["-y", "@zed-industries/claude-code-acp"]);
        assert_eq!(
            spec.command_line(),
            "npx -y @zed-industries/claude-code-acp"
        );
    }

    #[test]
    fn empty_launch_command_is_rejected() {
        let spec = LaunchSpec::custom("   ", vec![]);
        assert!(spec.validate().is_err());
    }

    #[test]
    fn hex_instance_is_resumable_and_launchless() {
        let instance = HarnessInstance::hex();
        assert_eq!(instance.kind, HarnessKind::Hex);
        assert!(instance.can_resume);
        assert!(instance.launch_spec().is_err());
    }
}
