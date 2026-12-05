//! Editable settings surface spanning 16 sections across ACP `config/get` /
//! `config/set`, live `tools/policy/*`, `/skills` & `/skill`, `providers/*`,
//! `maintenance/gcPreview`, and local [`DesktopPreferences`].

use std::collections::{BTreeMap, HashMap};

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::preferences::DesktopPreferences;
use crate::shortcuts::{self, ShortcutId};
use crate::theme::{
    HermesTheme, InterfaceDensity, InterfaceTextSize, MockupTypeScale, ThemePreset,
};
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, insert_text, move_horizontal,
    move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};
use crate::ui::motion::MotionPreference;
use hex_protocol::models::{
    CleanArtifactsResponse, ConfigGetResponse, GcPreviewResponse, ProviderCredentialSource,
    ProviderCredentialStorage, ProviderDescriptor, ProviderEndpointSource, ProvidersListResponse,
    StorageBreakdownResponse, ToolDefinition, ToolPolicyEntry, ToolPolicyMode,
    ToolPolicyMutationResponse, ToolsPolicyResponse,
};

/// Navigation categories displayed in [`SettingsModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Model,
    Context,
    Sessions,
    Cloud,
    Tools,
    Skills,
    Agents,
    Providers,
    Runtime,
    WebSearch,
    Learning,
    Retention,
    Appearance,
    MotionDisplay,
    Keyboard,
    Notifications,
}

impl SettingsSection {
    pub const ALL: [Self; 16] = [
        Self::Model,
        Self::Context,
        Self::Sessions,
        Self::Cloud,
        Self::Tools,
        Self::Skills,
        Self::Agents,
        Self::Providers,
        Self::Runtime,
        Self::WebSearch,
        Self::Learning,
        Self::Retention,
        Self::Appearance,
        Self::MotionDisplay,
        Self::Keyboard,
        Self::Notifications,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::Model => "Models",
            Self::Context => "Context",
            Self::Sessions => "Sessions",
            Self::Cloud => "Cloud",
            Self::Tools => "Tools",
            Self::Skills => "Skills",
            Self::Agents => "Agents",
            Self::Providers => "Providers",
            Self::Runtime => "Runtime",
            Self::WebSearch => "Web search",
            Self::Learning => "Learning",
            Self::Retention => "Retention",
            Self::Appearance => "Appearance",
            Self::MotionDisplay => "Motion & display",
            Self::Keyboard => "Keyboard",
            Self::Notifications => "Notifications",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::Model => "Choose the provider, model, and execution behavior.",
            Self::Context => "Control when the context gauge warns and the window assumed when the runtime reports none.",
            Self::Sessions => "Find, resume, rename, pin, archive, or delete sessions.",
            Self::Cloud => "Manage the HEX cloud account and enrolled devices.",
            Self::Tools => "Inspect live tools and choose whether each may run, asks for approval, or is denied.",
            Self::Skills => "Inspect skills registered with the active runtime session.",
            Self::Agents => "Choose the agent backend for new sessions and rescan for installed harnesses.",
            Self::Providers => "Manage provider credentials and inspect connection metadata.",
            Self::Runtime => "Control how long an agent turn may run.",
            Self::WebSearch => "Configure the provider used for web lookups.",
            Self::Learning => "Choose when HEX reflects on completed work.",
            Self::Retention => "Control how long stored workspaces and content data are kept. A workspace config overrides these values.",
            Self::Appearance => "Personalize the desktop theme and interface density.",
            Self::MotionDisplay => "Control animation policy and sidebar visibility.",
            Self::Keyboard => {
                "Rebind global shortcuts; native text editing stays protected. Esc cancels, Delete clears, and Cmd/Ctrl+R resets."
            }
            Self::Notifications => "Control in-app badges and update notices, and webhook delivery of approvals and alerts. No sound is played.",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Model => "models",
            Self::Context => "context",
            Self::Sessions => "sessions",
            Self::Cloud => "cloud",
            Self::Tools => "tools",
            Self::Skills => "skills",
            Self::Agents => "agents",
            Self::Providers => "providers",
            Self::Runtime => "runtime",
            Self::WebSearch => "web_search",
            Self::Learning => "learning",
            Self::Retention => "retention",
            Self::Appearance => "appearance",
            Self::MotionDisplay => "motion_display",
            Self::Keyboard => "keyboard",
            Self::Notifications => "notifications",
        }
    }

    pub fn is_local(self) -> bool {
        matches!(
            self,
            Self::Context
                | Self::Agents
                | Self::Appearance
                | Self::MotionDisplay
                | Self::Keyboard
                | Self::Notifications
        )
    }
}

/// Consolidated 6-group left-rail navigation for Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsNavGroup {
    General,
    Models,
    Agent,
    Storage,
    Cloud,
    Shortcuts,
}

impl SettingsNavGroup {
    pub const ALL: [Self; 6] = [
        Self::General,
        Self::Models,
        Self::Agent,
        Self::Storage,
        Self::Cloud,
        Self::Shortcuts,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Models => "models",
            Self::Agent => "agent",
            Self::Storage => "storage",
            Self::Cloud => "cloud",
            Self::Shortcuts => "shortcuts",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Models => "Models & Providers",
            Self::Agent => "Agent & Tools",
            Self::Storage => "Data & Storage",
            Self::Cloud => "Cloud",
            Self::Shortcuts => "Shortcuts",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::General => "Theme, layout, motion, updates, and notifications.",
            Self::Models => "Default models, context limits, web search, and API providers.",
            Self::Agent => "Execution profile, session learning, tool approvals, and skills.",
            Self::Storage => "Retention policies, cleanup tools, sessions, and local paths.",
            Self::Cloud => "HEX Cloud sign-in, sync, and enrolled devices.",
            Self::Shortcuts => "Customize keyboard shortcuts across the workspace.",
        }
    }

    pub const fn sections(self) -> &'static [SettingsSection] {
        match self {
            Self::General => &[
                SettingsSection::Appearance,
                SettingsSection::MotionDisplay,
                SettingsSection::Notifications,
            ],
            Self::Models => &[
                SettingsSection::Model,
                SettingsSection::Context,
                SettingsSection::WebSearch,
                SettingsSection::Providers,
            ],
            Self::Agent => &[
                SettingsSection::Runtime,
                SettingsSection::Learning,
                SettingsSection::Tools,
                SettingsSection::Skills,
                SettingsSection::Agents,
            ],
            Self::Storage => &[SettingsSection::Retention, SettingsSection::Sessions],
            Self::Cloud => &[SettingsSection::Cloud],
            Self::Shortcuts => &[SettingsSection::Keyboard],
        }
    }

    pub const fn default_section(self) -> SettingsSection {
        self.sections()[0]
    }

    pub const fn from_section(section: SettingsSection) -> Self {
        match section {
            SettingsSection::Appearance
            | SettingsSection::MotionDisplay
            | SettingsSection::Notifications => Self::General,
            SettingsSection::Model
            | SettingsSection::Context
            | SettingsSection::WebSearch
            | SettingsSection::Providers => Self::Models,
            SettingsSection::Runtime
            | SettingsSection::Learning
            | SettingsSection::Tools
            | SettingsSection::Skills
            | SettingsSection::Agents => Self::Agent,
            SettingsSection::Retention | SettingsSection::Sessions => Self::Storage,
            SettingsSection::Cloud => Self::Cloud,
            SettingsSection::Keyboard => Self::Shortcuts,
        }
    }

    pub const fn has_local_settings(self) -> bool {
        matches!(
            self,
            Self::General | Self::Models | Self::Agent | Self::Storage | Self::Shortcuts
        )
    }

    fn adjacent(self, delta: isize) -> Self {
        let current = Self::ALL
            .iter()
            .position(|group| *group == self)
            .unwrap_or(0) as isize;
        Self::ALL[(current + delta).rem_euclid(Self::ALL.len() as isize) as usize]
    }
}

impl SettingsSection {
    pub const fn group(self) -> SettingsNavGroup {
        SettingsNavGroup::from_section(self)
    }
}

#[derive(Debug, Clone, Copy)]
enum SettingKind {
    Text { required: bool },
    Number { min: u64, max: u64 },
    Choice { fallback: &'static [&'static str] },
    Toggle,
    Action,
    Info,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SettingDescriptor {
    section: SettingsSection,
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    description: &'static str,
    kind: SettingKind,
}

const fn keybind_setting(id: ShortcutId) -> SettingDescriptor {
    SettingDescriptor {
        section: SettingsSection::Keyboard,
        key: id.setting_key(),
        label: id.label(),
        description: id.description(),
        kind: SettingKind::Choice { fallback: &[] },
    }
}

const fn notification_setting(
    key: &'static str,
    label: &'static str,
    description: &'static str,
) -> SettingDescriptor {
    SettingDescriptor {
        section: SettingsSection::Notifications,
        key,
        label,
        description,
        kind: SettingKind::Choice {
            fallback: &["enabled", "disabled"],
        },
    }
}

pub(crate) const SETTING_DESCRIPTORS: [SettingDescriptor; 74] = [
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "model.cloudProvider",
        label: "Provider",
        description: "Cloud provider used for new agent sessions.",
        kind: SettingKind::Text { required: true },
    },
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "model.cloudModelId",
        label: "Model ID",
        description: "Default model identifier for cloud sessions.",
        kind: SettingKind::Text { required: true },
    },
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "model.localModelId",
        label: "Local model ID",
        description: "Model used on this machine when the execution profile pins work locally.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "model.reasoningEffort",
        label: "Reasoning effort",
        description: "How much reasoning the model should use.",
        kind: SettingKind::Choice {
            fallback: &["none", "minimal", "low", "medium", "high", "xhigh", "max"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "model.profile",
        label: "Execution profile",
        description: "Where HEX runs tools and model requests.",
        kind: SettingKind::Choice {
            fallback: &["cloud", "local", "offline", "hybrid", "antigravity_hybrid"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "model.compressorMode",
        label: "Log compression",
        description: "How large tool output is compressed.",
        kind: SettingKind::Choice {
            fallback: &["deterministic", "cloud", "local", "off"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "model.cloudBaseUrl",
        label: "Model endpoint",
        description: "Optional custom endpoint for the cloud provider.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Runtime,
        key: "runtime.maxTurns",
        label: "Max turns",
        description: "Maximum model turns allowed in one run.",
        kind: SettingKind::Number { min: 1, max: 1000 },
    },
    SettingDescriptor {
        section: SettingsSection::WebSearch,
        key: "webSearch.provider",
        label: "Web search",
        description: "Search backend used when a tool needs the web.",
        kind: SettingKind::Choice {
            fallback: &["auto", "duckduckgo", "tavily", "brave"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Cloud,
        key: "cloud.baseUrl",
        label: "HEX cloud URL",
        description: "Base URL for account and cloud services.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Learning,
        key: "learning.autoReflect",
        label: "Auto-reflect",
        description: "When HEX should learn from completed sessions.",
        kind: SettingKind::Choice {
            fallback: &["cloud_only", "idle", "off"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "retention.workspaceTtl",
        label: "Workspace TTL",
        description: "How long finished task workspaces are kept before cleanup.",
        kind: SettingKind::Choice {
            fallback: &["24h", "72h", "7d", "14d", "30d"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "retention.casTtl",
        label: "Content TTL",
        description: "How long unreferenced stored tool output is kept before cleanup.",
        kind: SettingKind::Choice {
            fallback: &["24h", "7d", "14d", "30d", "90d"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "retention.autoVacuum",
        label: "Auto vacuum",
        description: "Compact the session ledger after each cleanup sweep.",
        kind: SettingKind::Toggle,
    },
    SettingDescriptor {
        section: SettingsSection::Appearance,
        key: "desktop.theme",
        label: "Theme",
        description: "Base color palette applied to this desktop app (overridden while Follow agent palette is active).",
        kind: SettingKind::Choice {
            fallback: &["hermes", "midnight", "mono"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Appearance,
        key: "desktop.density",
        label: "Interface density",
        description: "Spacing used by navigation, messages, and controls.",
        kind: SettingKind::Choice {
            fallback: &["comfortable", "compact"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Appearance,
        key: "desktop.text_size",
        label: "Text size",
        description: "Interface text scaling across navigation, chat, and controls.",
        kind: SettingKind::Choice {
            fallback: &["standard", "large", "extra_large"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Appearance,
        key: "desktop.follow_agent_palette",
        label: "Follow agent palette",
        description: "Apply the active coding agent's signature palette (Claude warm obsidian, Codex emerald accent). Turn off to enforce the Theme preset everywhere.",
        kind: SettingKind::Choice {
            fallback: &["enabled", "disabled"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::MotionDisplay,
        key: "desktop.motion",
        label: "Motion",
        description: "Animation policy for spatial transitions and ambient effects.",
        kind: SettingKind::Choice {
            fallback: &["system", "reduced", "full"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::MotionDisplay,
        key: "desktop.sidebar",
        label: "Sidebar",
        description: "Whether the navigation sidebar is expanded.",
        kind: SettingKind::Choice {
            fallback: &["expanded", "collapsed"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Context,
        key: "desktop.context.warning",
        label: "Warn at",
        description: "Context gauge and rail turn amber at this share of the window.",
        kind: SettingKind::Choice {
            fallback: &["60%", "70%", "80%"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Context,
        key: "desktop.context.critical",
        label: "Critical at",
        description: "Context gauge turns rose and a notice fires at this share.",
        kind: SettingKind::Choice {
            fallback: &["80%", "90%", "95%"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Context,
        key: "desktop.context.limit",
        label: "Fallback window",
        description: "Token window assumed when the runtime does not report a context limit.",
        kind: SettingKind::Choice {
            fallback: &["64k", "128k", "200k", "256k", "1m"],
        },
    },
    keybind_setting(ShortcutId::CommandPalette),
    keybind_setting(ShortcutId::NewChat),
    keybind_setting(ShortcutId::SubmitPrompt),
    keybind_setting(ShortcutId::ToggleSidebar),
    keybind_setting(ShortcutId::ToggleRightSidebar),
    keybind_setting(ShortcutId::OpenSettings),
    keybind_setting(ShortcutId::CloseWindow),
    keybind_setting(ShortcutId::Quit),
    keybind_setting(ShortcutId::Hide),
    notification_setting(
        "desktop.notifications.approval_badges",
        "Approval badges",
        "Show pending approval counts on the header bell and in the sidebar.",
    ),
    notification_setting(
        "desktop.notifications.update_badges",
        "Update badges",
        "Include available updates in the header notification badge.",
    ),
    notification_setting(
        "desktop.notifications.update_banners",
        "Update banners",
        "Show optional update banners above the conversation. Required updates stay visible.",
    ),
    SettingDescriptor {
        section: SettingsSection::Notifications,
        key: "desktop.updates.channel",
        label: "Update channel",
        description: "Check the stable, beta, or nightly signed release channel.",
        kind: SettingKind::Choice {
            fallback: &["stable", "beta", "nightly"],
        },
    },
    notification_setting(
        "desktop.privacy.telemetry",
        "Share anonymous usage metrics",
        "Opt in to operational telemetry (cold starts, tool failures, latency). Prompts, code, and paths are never sent.",
    ),
    SettingDescriptor {
        section: SettingsSection::Notifications,
        key: "notifications.approvals",
        label: "Approval webhooks",
        description: "Send approval requests and decisions to configured Telegram or Discord channels.",
        kind: SettingKind::Toggle,
    },
    SettingDescriptor {
        section: SettingsSection::Notifications,
        key: "notifications.alerts",
        label: "Alert webhooks",
        description: "Send scheduler and failure alerts to configured Telegram or Discord channels.",
        kind: SettingKind::Toggle,
    },
    SettingDescriptor {
        section: SettingsSection::Model,
        key: "desktop.action.models",
        label: "Choose a model",
        description: "Open the live model catalog for the current session.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Sessions,
        key: "desktop.action.sessions",
        label: "Manage sessions",
        description: "Search, resume, rename, pin, archive, or delete existing sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Cloud,
        key: "desktop.action.cloud",
        label: "Account & devices",
        description: "Open HEX cloud sign-in, account status, and enrolled devices.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "desktop.action.storageScan",
        label: "Inspect disk & build caches",
        description: "Measure .hex/data storage, free disk space, and git-untracked build caches (such as target/).",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "desktop.action.gcPreview",
        label: "Preview cleanup sweep",
        description: "Run a read-only dry-run sweep that reports what a retention cleanup would reclaim. Nothing is deleted.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "desktop.action.gcRun",
        label: "Run HEX retention cleanup",
        description: "Prune expired task workspaces, CoW snapshots, and unreferenced CAS blobs now (two-step confirm).",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "desktop.action.cleanArtifacts",
        label: "Clean project build caches",
        description: "Dry-run then safely remove git-untracked derived build caches (such as Cargo target/).",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "desktop.info.storageBreakdown",
        label: "Storage & cache inventory",
        description: "Disk usage across .hex/data and derived project build caches.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "desktop.info.gcPreview",
        label: "Cleanup preview",
        description: "Last retention sweep report for this runtime's data directory.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Retention,
        key: "desktop.info.cleanArtifacts",
        label: "Build cache cleanup",
        description: "Dry-run inspection or cleanup report for derived project build caches.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Tools,
        key: "desktop.action.extensions",
        label: "Manage extensions",
        description: "Discover, install, approve, and manage skill packs and MCP connectors.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Tools,
        key: "desktop.info.tools",
        label: "Tool inventory",
        description: "Live tool names, risk classes, and allow/ask/deny approval policy from tools/policy/get.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Skills,
        key: "desktop.info.skills",
        label: "Skill inventory",
        description: "Registered skill names and gate decisions from /skills.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Providers,
        key: "desktop.info.providers",
        label: "Provider connections",
        description: "Write-only API credentials from the registered provider catalog.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.claude-native",
        label: "Claude Code",
        description: "Use Claude Code natively for new sessions; falls back to ACP automatically if needed.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.hex",
        label: "HEX Agent",
        description: "Use the built-in HEX Agent for new sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.gemini",
        label: "Gemini CLI",
        description: "Use Gemini CLI through its ACP mode for new sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.kiro",
        label: "Kiro",
        description: "Use Kiro CLI through its ACP mode for new sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.opencode",
        label: "OpenCode",
        description: "Use OpenCode through its ACP mode for new sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.uvx-agent",
        label: "Python ACP agent (uvx)",
        description: "Use a uvx-distributed ACP agent for new sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.codex",
        label: "Codex",
        description: "Use the Codex app-server for new sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.qoder",
        label: "Qoder",
        description: "Use Qoder CLI through its ACP mode for new sessions.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.action.agent.refresh",
        label: "Rescan agent backends",
        description: "Re-scan PATH and the cached ACP registry document for new agent backends.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.gemini.model",
        label: "Gemini CLI — default model",
        description: "Model id passed to Gemini CLI for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.gemini.mode",
        label: "Gemini CLI — default mode",
        description: "Mode or approval policy passed to Gemini CLI for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.kiro.model",
        label: "Kiro — default model",
        description: "Model id passed to Kiro for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.kiro.mode",
        label: "Kiro — default mode",
        description: "Mode or approval policy passed to Kiro for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.opencode.model",
        label: "OpenCode — default model",
        description: "Model id passed to OpenCode for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.opencode.mode",
        label: "OpenCode — default mode",
        description: "Mode or approval policy passed to OpenCode for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.uvx-agent.model",
        label: "Python ACP agent (uvx) — default model",
        description: "Model id passed to Python ACP agent (uvx) for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.uvx-agent.mode",
        label: "Python ACP agent (uvx) — default mode",
        description: "Mode or approval policy passed to Python ACP agent (uvx) for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.codex.model",
        label: "Codex — default model",
        description: "Model id passed to Codex for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.codex.mode",
        label: "Codex — default mode",
        description: "Mode or approval policy passed to Codex for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.claude-native.model",
        label: "Claude Code — default model",
        description: "Model id passed to Claude Code for new sessions; empty uses its own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::Agents,
        key: "desktop.harness.claude-native.mode",
        label: "Claude Code — default mode",
        description: "Permission mode (default, acceptEdits, plan, dontAsk, bypassPermissions).",
        kind: SettingKind::Text { required: false },
    },
];

impl SettingDescriptor {
    pub(crate) fn palette_subtitle(self) -> String {
        format!(
            "Open {} setting · {}",
            self.section.title(),
            self.description
        )
    }
}

fn setting_descriptor(key: &str) -> &'static SettingDescriptor {
    SETTING_DESCRIPTORS
        .iter()
        .find(|descriptor| descriptor.key == key)
        .expect("every setting field has a descriptor")
}

/// One of the per-backend defaults edited in the Agents section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HarnessDefaultKind {
    Model,
    Mode,
}

/// Split `desktop.harness.<instance>.{model,mode}` into its parts.
fn harness_default_key(key: &str) -> Option<(&str, HarnessDefaultKind)> {
    let rest = key.strip_prefix("desktop.harness.")?;
    let (instance, field) = rest.rsplit_once('.')?;
    let kind = match field {
        "model" => HarnessDefaultKind::Model,
        "mode" => HarnessDefaultKind::Mode,
        _ => return None,
    };
    Some((instance, kind))
}

fn harness_default_value(
    preferences: &DesktopPreferences,
    instance: &str,
    kind: HarnessDefaultKind,
) -> String {
    preferences
        .harness_defaults
        .get(instance)
        .map(|defaults| match kind {
            HarnessDefaultKind::Model => defaults.model.clone().unwrap_or_default(),
            HarnessDefaultKind::Mode => defaults.mode.clone().unwrap_or_default(),
        })
        .unwrap_or_default()
}

fn is_desktop_setting(key: &str) -> bool {
    key.starts_with("desktop.")
}

fn action_badge_label(key: &str) -> &'static str {
    match key {
        "desktop.action.storageScan" => "Scan",
        "desktop.action.gcPreview" => "Dry-run",
        "desktop.action.gcRun" => "Prune",
        "desktop.action.cleanArtifacts" => "Clean",
        "desktop.action.agent.refresh" => "Rescan",
        key if key.starts_with("desktop.action.agent.") => "Use",
        _ => "Open",
    }
}

fn context_limit_choice(tokens: u64) -> &'static str {
    match tokens {
        64_000 => "64k",
        200_000 => "200k",
        256_000 => "256k",
        1_000_000 => "1m",
        _ => "128k",
    }
}

fn context_window_choice_tokens(choice: &str) -> u64 {
    match choice {
        "64k" => 64_000,
        "200k" => 200_000,
        "256k" => 256_000,
        "1m" => 1_000_000,
        _ => 128_000,
    }
}

fn local_setting_fields(preferences: &DesktopPreferences) -> Vec<SettingField> {
    let theme_options: Vec<String> = ThemePreset::ALL
        .iter()
        .map(|preset| preset.id().to_string())
        .collect();
    let density_options: Vec<String> = InterfaceDensity::ALL
        .iter()
        .map(|density| density.id().to_string())
        .collect();
    let text_size_options: Vec<String> = InterfaceTextSize::ALL
        .iter()
        .map(|size| size.id().to_string())
        .collect();
    let motion_options: Vec<String> = MotionPreference::ALL
        .iter()
        .map(|motion| motion.id().to_string())
        .collect();
    let sidebar_options = vec!["expanded".to_string(), "collapsed".to_string()];
    let notification_options = vec!["enabled".to_string(), "disabled".to_string()];
    let update_channel_options = vec![
        "stable".to_string(),
        "beta".to_string(),
        "nightly".to_string(),
    ];
    let warning_options = vec!["60%".to_string(), "70%".to_string(), "80%".to_string()];
    let critical_options = vec!["80%".to_string(), "90%".to_string(), "95%".to_string()];
    let context_limit_options = vec![
        "64k".to_string(),
        "128k".to_string(),
        "200k".to_string(),
        "256k".to_string(),
        "1m".to_string(),
    ];
    let mut fields = Vec::new();
    for descriptor in SETTING_DESCRIPTORS
        .iter()
        .filter(|descriptor| is_desktop_setting(descriptor.key))
    {
        if matches!(descriptor.kind, SettingKind::Action) {
            fields.push(SettingField::Action {
                key: descriptor.key,
                label: descriptor.label,
                value: action_badge_label(descriptor.key).to_string(),
            });
            continue;
        }
        if matches!(descriptor.kind, SettingKind::Info) {
            continue;
        }
        if let Some((instance, kind)) = harness_default_key(descriptor.key) {
            let value = harness_default_value(preferences, instance, kind);
            fields.push(SettingField::Text {
                key: descriptor.key,
                label: descriptor.label,
                cursor: value.len(),
                value,
                required: false,
            });
            continue;
        }
        if let Some(id) = ShortcutId::from_setting_key(descriptor.key) {
            if id.available() {
                let value = shortcuts::effective_keystroke(preferences, id);
                fields.push(SettingField::Keybind {
                    key: descriptor.key,
                    label: descriptor.label,
                    value,
                });
            }
            continue;
        }
        fields.push(SettingField::Choice {
            key: descriptor.key,
            label: descriptor.label,
            options: match descriptor.key {
                "desktop.theme" => theme_options.clone(),
                "desktop.density" => density_options.clone(),
                "desktop.text_size" => text_size_options.clone(),
                "desktop.motion" => motion_options.clone(),
                "desktop.sidebar" => sidebar_options.clone(),
                "desktop.context.warning" => warning_options.clone(),
                "desktop.context.critical" => critical_options.clone(),
                "desktop.context.limit" => context_limit_options.clone(),
                "desktop.updates.channel" => update_channel_options.clone(),
                "desktop.notifications.approval_badges"
                | "desktop.follow_agent_palette"
                | "desktop.notifications.update_badges"
                | "desktop.notifications.update_banners"
                | "desktop.privacy.telemetry" => notification_options.clone(),
                _ => unreachable!("unknown desktop setting"),
            },
            value: Some(match descriptor.key {
                "desktop.theme" => preferences.theme.id().to_string(),
                "desktop.follow_agent_palette" => {
                    if preferences.follow_agent_palette {
                        "enabled".to_string()
                    } else {
                        "disabled".to_string()
                    }
                }
                "desktop.density" => preferences.density.id().to_string(),
                "desktop.text_size" => preferences.text_size.id().to_string(),
                "desktop.motion" => preferences.motion.id().to_string(),
                "desktop.sidebar" => {
                    if preferences.sidebar_collapsed {
                        "collapsed".to_string()
                    } else {
                        "expanded".to_string()
                    }
                }
                // Sanitized like the gauge: clamped into range and ordered.
                "desktop.context.warning" => {
                    format!("{}%", preferences.context_thresholds().0)
                }
                "desktop.context.critical" => {
                    format!("{}%", preferences.context_thresholds().1)
                }
                "desktop.context.limit" => {
                    context_limit_choice(preferences.context_limit_tokens).to_string()
                }
                "desktop.notifications.approval_badges" => {
                    if preferences.approval_badges {
                        "enabled".to_string()
                    } else {
                        "disabled".to_string()
                    }
                }
                "desktop.notifications.update_badges" => {
                    if preferences.update_badges {
                        "enabled".to_string()
                    } else {
                        "disabled".to_string()
                    }
                }
                "desktop.notifications.update_banners" => {
                    if preferences.update_banners {
                        "enabled".to_string()
                    } else {
                        "disabled".to_string()
                    }
                }
                "desktop.privacy.telemetry" => {
                    if preferences.telemetry_opt_in {
                        "enabled".to_string()
                    } else {
                        "disabled".to_string()
                    }
                }
                "desktop.updates.channel" => preferences.update_channel.clone(),
                _ => unreachable!("unknown desktop setting"),
            }),
        });
    }
    fields
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolPolicySelection {
    pub mode: ToolPolicyMode,
    pub is_default: bool,
    pub writable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InventoryItem {
    pub name: String,
    pub description: String,
    pub detail: String,
    pub policy: Option<ToolPolicySelection>,
    /// Lifecycle status for skills ("active"/"disabled"/...); tools carry None.
    pub status: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InventoryState {
    Loading,
    Ready(Vec<InventoryItem>),
    Empty,
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvidersState {
    Loading,
    Ready(ProviderCredentialStorage, Vec<ProviderDescriptor>),
    Empty,
    Unavailable(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderDraftKind {
    Credential,
    Endpoint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProviderDraft {
    kind: ProviderDraftKind,
    value: String,
    cursor: usize,
}

fn tool_policy_mode_label(mode: ToolPolicyMode) -> &'static str {
    match mode {
        ToolPolicyMode::Default => "default",
        ToolPolicyMode::Allow => "allow",
        ToolPolicyMode::Ask => "ask",
        ToolPolicyMode::Deny => "deny",
    }
}

pub fn tool_policy_wire_mode(mode: ToolPolicyMode) -> &'static str {
    tool_policy_mode_label(mode)
}

fn tool_policy_display(selection: ToolPolicySelection, draft: Option<ToolPolicyMode>) -> String {
    if !selection.writable {
        return "deny · fixed".to_string();
    }
    match draft.unwrap_or(if selection.is_default {
        ToolPolicyMode::Default
    } else {
        selection.mode
    }) {
        ToolPolicyMode::Default => format!("default ({})", tool_policy_mode_label(selection.mode)),
        mode => tool_policy_mode_label(mode).to_string(),
    }
}

fn provider_status(provider: &ProviderDescriptor) -> String {
    match provider.credential_source {
        ProviderCredentialSource::CredentialsFile => "Configured · credentials file".to_string(),
        ProviderCredentialSource::Environment => "Configured · environment".to_string(),
        ProviderCredentialSource::None => "Not configured".to_string(),
        ProviderCredentialSource::NotSupported => "Credential not required".to_string(),
    }
}

fn provider_endpoint_source(source: ProviderEndpointSource) -> &'static str {
    match source {
        ProviderEndpointSource::ProviderEnvironment => "environment",
        ProviderEndpointSource::CredentialsFile => "credentials file",
        ProviderEndpointSource::ModelConfig => "model setting",
        ProviderEndpointSource::Default => "default",
    }
}

fn provider_description(provider: &ProviderDescriptor) -> String {
    let credential = provider
        .credential_env_var
        .as_deref()
        .map(|env_var| format!(" · {env_var}"))
        .unwrap_or_default();
    let endpoint = provider
        .effective_base_url
        .as_deref()
        .map(|base_url| {
            let source = provider
                .endpoint_source
                .map(provider_endpoint_source)
                .unwrap_or("reported by runtime");
            format!(" · Endpoint: {base_url} ({source})")
        })
        .unwrap_or_default();
    let description = if provider.description.trim().is_empty() {
        String::new()
    } else {
        format!(" · {}", provider.description.trim())
    };
    format!("{}{credential}{endpoint}{description}", provider.category)
}

fn provider_fields(state: &ProvidersState) -> Vec<SettingField> {
    match state {
        ProvidersState::Loading => vec![SettingField::Info {
            key: "desktop.info.providers",
            label: "Loading providers…".to_string(),
            value: "Loading".to_string(),
            description: "Requesting registered providers with providers/list.".to_string(),
        }],
        ProvidersState::Ready(_, providers) if providers.is_empty() => vec![SettingField::Info {
            key: "desktop.info.providers",
            label: "No providers registered".to_string(),
            value: "0 providers".to_string(),
            description: "The connected runtime returned an empty provider catalog.".to_string(),
        }],
        ProvidersState::Empty => vec![SettingField::Info {
            key: "desktop.info.providers",
            label: "No providers registered".to_string(),
            value: "0 providers".to_string(),
            description: "The connected runtime returned an empty provider catalog.".to_string(),
        }],
        ProvidersState::Ready(_, providers) => providers
            .iter()
            .map(|provider| SettingField::Provider {
                key: "desktop.info.providers",
                provider: provider.clone(),
            })
            .collect(),
        ProvidersState::Unavailable(message) => vec![SettingField::Info {
            key: "desktop.info.providers",
            label: "Providers unavailable".to_string(),
            value: "Unavailable".to_string(),
            description: message.clone(),
        }],
    }
}

fn gc_preview_fields(preview: Option<&GcPreviewResponse>, is_dry_run: bool) -> Vec<SettingField> {
    let Some(preview) = preview else {
        return Vec::new();
    };
    let mut description = if is_dry_run {
        format!(
            "Would prune {} workspaces, {} snapshots, and {} CAS blobs in {} ms. Nothing was deleted.",
            preview.workspaces_deleted,
            preview.snapshots_deleted,
            preview.cas_blobs_deleted,
            preview.duration_ms
        )
    } else {
        format!(
            "Pruned {} workspaces, {} snapshots, and {} CAS blobs (vacuum: {}) in {} ms.",
            preview.workspaces_deleted,
            preview.snapshots_deleted,
            preview.cas_blobs_deleted,
            if preview.vacuum_mode.is_empty() {
                "none"
            } else {
                preview.vacuum_mode.as_str()
            },
            preview.duration_ms
        )
    };
    if !preview.errors.is_empty() {
        description.push_str(&format!(
            " The sweep reported {} error(s).",
            preview.errors.len()
        ));
    }
    vec![SettingField::Info {
        key: "desktop.info.gcPreview",
        label: if is_dry_run {
            "Cleanup preview (dry-run)".to_string()
        } else {
            "HEX retention cleanup completed".to_string()
        },
        value: preview.total_reclaimed_human.clone(),
        description,
    }]
}

fn storage_breakdown_fields(breakdown: Option<&StorageBreakdownResponse>) -> Vec<SettingField> {
    let Some(info) = breakdown else {
        return Vec::new();
    };
    let caches_summary = if info.build_caches.is_empty() {
        "No project build caches detected.".to_string()
    } else {
        let top = &info.build_caches[0];
        format!(
            "{} build cache(s) ({}) · top: {} ({}, {} tracked files)",
            info.build_caches.len(),
            info.total_build_cache_human,
            top.id,
            top.size_human,
            top.git_tracked_files
        )
    };
    vec![SettingField::Info {
        key: "desktop.info.storageBreakdown",
        label: "Disk usage (.hex/data & caches)".to_string(),
        value: format!(
            "{} hex · {} caches · {} free",
            info.total_hex_human, info.total_build_cache_human, info.disk_free_human
        ),
        description: format!(
            "Ledger: {:.1} MB · Snapshots: {:.1} MB · CAS: {:.1} MB. {}",
            info.ledger_db_bytes as f64 / (1024.0 * 1024.0),
            info.snapshots_bytes as f64 / (1024.0 * 1024.0),
            info.cas_bytes as f64 / (1024.0 * 1024.0),
            caches_summary,
        ),
    }]
}

fn clean_artifacts_fields(report: Option<&CleanArtifactsResponse>) -> Vec<SettingField> {
    let Some(rep) = report else {
        return Vec::new();
    };
    let mut description = if rep.dry_run {
        format!(
            "Dry-run: {} target(s) ({} files, {} logical) ready to clean safely. Activate Clean again to delete.",
            rep.targets_cleaned.len(),
            rep.files_removed,
            rep.logical_reclaimed_human
        )
    } else {
        format!(
            "Removed {} files across [{}] ({} logical, {} physical disk freed; {} free now) in {} ms.",
            rep.files_removed,
            rep.targets_cleaned.join(", "),
            rep.logical_reclaimed_human,
            rep.physical_reclaimed_human,
            rep.disk_free_after_human,
            rep.duration_ms
        )
    };
    if !rep.warnings.is_empty() {
        description.push_str(&format!(" Warnings: {}", rep.warnings.join("; ")));
    }
    if !rep.errors.is_empty() {
        description.push_str(&format!(" Blocked/Errors: {}", rep.errors.join("; ")));
    }
    vec![SettingField::Info {
        key: "desktop.info.cleanArtifacts",
        label: if rep.dry_run {
            "Build cache dry-run".to_string()
        } else {
            "Build cache cleaned".to_string()
        },
        value: if rep.dry_run {
            rep.logical_reclaimed_human.clone()
        } else {
            format!("{} freed", rep.physical_reclaimed_human)
        },
        description,
    }]
}

fn tool_info_fields(state: &InventoryState) -> Vec<SettingField> {
    let info = |label: &str, value: &str, description: &str| SettingField::Info {
        key: "desktop.info.tools",
        label: label.to_string(),
        value: value.to_string(),
        description: description.to_string(),
    };
    match state {
        InventoryState::Loading => vec![info(
            "Loading tools…",
            "Loading",
            "Requesting the live registry and approval policy.",
        )],
        InventoryState::Ready(items) => items
            .iter()
            .map(|item| {
                if let Some(policy) = item.policy {
                    SettingField::ToolPolicy {
                        name: item.name.clone(),
                        risk_class: item.detail.trim_start_matches("risk: ").to_string(),
                        description: item.description.clone(),
                        policy,
                    }
                } else {
                    info(&item.name, &item.detail, &item.description)
                }
            })
            .collect(),
        InventoryState::Empty => vec![info(
            "No tools registered",
            "0 tools",
            "The connected runtime returned an empty tool registry.",
        )],
        InventoryState::Unavailable(message) => {
            vec![info("Tools unavailable", "Unavailable", message)]
        }
    }
}

pub const SKILLS_SESSION_REQUIRED: &str = "Open or select a session to load the skill registry.";

fn skill_info_fields(state: &InventoryState) -> Vec<SettingField> {
    let info = |label: &str, value: &str, description: &str| SettingField::Info {
        key: "desktop.info.skills",
        label: label.to_string(),
        value: value.to_string(),
        description: description.to_string(),
    };
    match state {
        InventoryState::Loading => vec![info(
            "Loading skills…",
            "Loading",
            "Requesting the registered skills with /skills.",
        )],
        InventoryState::Ready(items) => items
            .iter()
            .map(|item| match &item.status {
                // The status drives SkillSpector's execution gate, so a parsed
                // status upgrades the row from read-only info to a toggle.
                Some(status) if status == "active" || status == "pinned" => SettingField::Skill {
                    name: item.name.clone(),
                    enabled: true,
                    gate: item.detail.clone(),
                    description: item.description.clone(),
                },
                Some(status) if status == "disabled" => SettingField::Skill {
                    name: item.name.clone(),
                    enabled: false,
                    gate: item.detail.clone(),
                    description: item.description.clone(),
                },
                _ => info(&item.name, &item.detail, &item.description),
            })
            .collect(),
        InventoryState::Empty => vec![info(
            "No skills registered",
            "0 skills",
            "The runtime skill ledger is empty.",
        )],
        InventoryState::Unavailable(message) => vec![info(
            "Skills unavailable",
            "Unavailable",
            message.as_str(),
        )],
    }
}

fn parse_skills_output(output: &str) -> Result<Vec<InventoryItem>, String> {
    let output = output.trim();
    if output.is_empty() {
        return Err("The runtime returned an empty /skills response.".to_string());
    }
    if output.starts_with("No skills registered") {
        return Ok(Vec::new());
    }

    let mut lines = output.lines().map(str::trim).filter(|line| !line.is_empty());
    let header = lines
        .next()
        .ok_or_else(|| "The runtime returned an empty /skills response.".to_string())?;
    let total = header
        .strip_prefix("Registered Skills (")
        .and_then(|header| header.strip_suffix("):"))
        .and_then(|total| total.parse::<usize>().ok())
        .ok_or_else(|| "The runtime returned an unrecognized /skills response.".to_string())?;
    if total == 0 {
        return Ok(Vec::new());
    }

    let mut items = Vec::new();
    for line in lines {
        let entry = line
            .strip_prefix('•')
            .ok_or_else(|| "The runtime returned an unrecognized /skills entry.".to_string())?
            .trim();
        let (name, gate, status) = match entry.rsplit_once(" (gate: ") {
            Some((name, tail)) => {
                let tail = tail.strip_suffix(')').unwrap_or(tail).trim();
                match tail.split_once(", status: ") {
                    Some((gate, status)) => (name.trim(), gate.trim(), Some(status.trim().to_string())),
                    None => (name.trim(), tail, None),
                }
            }
            None => (entry, "unknown", None),
        };
        if name.is_empty() {
            return Err("The runtime returned a skill without a name.".to_string());
        }
        items.push(InventoryItem {
            name: name.to_string(),
            description: "Registered in the runtime skill ledger.".to_string(),
            detail: format!("gate: {gate}"),
            policy: None,
            status,
        });
    }
    if items.is_empty() {
        return Err("The runtime reported skills but returned no entries.".to_string());
    }
    items.sort_by(|left, right| {
        left.name
            .to_lowercase()
            .cmp(&right.name.to_lowercase())
    });
    if items.len() < total {
        items.push(InventoryItem {
            name: "Additional skills not shown".to_string(),
            description: "The current /skills response is limited to the first 20 skills."
                .to_string(),
            detail: format!("{total} registered"),
            policy: None,
            status: None,
        });
    }
    Ok(items)
}

/// One editable or read-only row in the settings modal.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingField {
    /// Free-text value; Enter starts/commits editing, Esc cancels.
    Text {
        key: &'static str,
        label: &'static str,
        value: String,
        cursor: usize,
        required: bool,
    },
    /// Integer value with backend-aligned range validation.
    Number {
        key: &'static str,
        label: &'static str,
        value: String,
        cursor: usize,
        min: u64,
        max: u64,
    },
    /// Single-choice value cycled with Enter / ← / →; None = not set.
    Choice {
        key: &'static str,
        label: &'static str,
        options: Vec<String>,
        value: Option<String>,
    },
    /// Boolean value flipped with Enter / ← / →; unset keys fall back to the
    /// backend default (enabled).
    Toggle {
        key: &'static str,
        label: &'static str,
        value: bool,
    },
    /// Global shortcut; None means explicitly unbound.
    Keybind {
        key: &'static str,
        label: &'static str,
        value: Option<String>,
    },
    /// Opens an existing desktop workflow without changing a setting.
    Action {
        key: &'static str,
        label: &'static str,
        value: String,
    },
    Info {
        key: &'static str,
        label: String,
        value: String,
        description: String,
    },
    Provider {
        key: &'static str,
        provider: ProviderDescriptor,
    },
    ToolPolicy {
        name: String,
        risk_class: String,
        description: String,
        policy: ToolPolicySelection,
    },
    /// One registered skill; toggling sends a runtime `/skill` command, not a
    /// config write. Fields without a parsed status stay read-only Info rows.
    Skill {
        name: String,
        enabled: bool,
        gate: String,
        description: String,
    },
}

impl SettingField {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Text { key, .. }
            | Self::Number { key, .. }
            | Self::Choice { key, .. }
            | Self::Toggle { key, .. }
            | Self::Keybind { key, .. }
            | Self::Action { key, .. }
            | Self::Info { key, .. }
            | Self::Provider { key, .. } => key,
            Self::ToolPolicy { .. } => "desktop.info.tools",
            Self::Skill { .. } => "desktop.info.skills",
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Text { label, .. }
            | Self::Number { label, .. }
            | Self::Choice { label, .. }
            | Self::Toggle { label, .. }
            | Self::Keybind { label, .. }
            | Self::Action { label, .. } => label,
            Self::Info { label, .. } => label,
            Self::Provider { provider, .. } => provider.name.as_str(),
            Self::ToolPolicy { name, .. } => name,
            Self::Skill { name, .. } => name,
        }
    }

    fn is_action(&self) -> bool {
        matches!(self, Self::Action { .. })
    }

    fn display(&self) -> String {
        match self {
            Self::Text { value, .. } | Self::Number { value, .. } => value.clone(),
            Self::Choice { value, .. } => value.clone().unwrap_or_default(),
            Self::Toggle { value, .. } => {
                if *value {
                    "enabled".to_string()
                } else {
                    "disabled".to_string()
                }
            }
            Self::Keybind { value, .. } => value
                .as_deref()
                .map(shortcuts::display_keystroke)
                .unwrap_or_else(|| "Unbound".to_string()),
            Self::Action { value, .. } => value.clone(),
            Self::Info { value, .. } => value.clone(),
            Self::Provider { provider, .. } => provider_status(provider),
            Self::ToolPolicy { policy, .. } => tool_policy_display(*policy, None),
            Self::Skill { enabled, .. } => {
                if *enabled {
                    "enabled".to_string()
                } else {
                    "disabled".to_string()
                }
            }
        }
    }

    fn text_state_mut(&mut self) -> Option<(&mut String, &mut usize)> {
        match self {
            Self::Text { value, cursor, .. } | Self::Number { value, cursor, .. } => {
                Some((value, cursor))
            }
            Self::Choice { .. }
            | Self::Toggle { .. }
            | Self::Keybind { .. }
            | Self::Action { .. }
            | Self::Info { .. }
            | Self::Provider { .. }
            | Self::ToolPolicy { .. }
            | Self::Skill { .. } => None,
        }
    }

    fn wire_value(&self) -> Result<serde_json::Value, String> {
        match self {
            Self::Text { value, .. } => Ok(serde_json::Value::String(value.clone())),
            Self::Choice { value, .. } | Self::Keybind { value, .. } => Ok(
                serde_json::Value::String(value.as_deref().unwrap_or_default().to_string()),
            ),
            Self::Toggle { value, .. } => Ok(serde_json::Value::Bool(*value)),
            Self::Number {
                value,
                min,
                max,
                key,
                ..
            } => value
                .parse::<u64>()
                .map_err(|_| format!("{key} must be an integer between {min} and {max}"))
                .and_then(|parsed| {
                    if parsed < *min || parsed > *max {
                        Err(format!("{key} must be an integer between {min} and {max}"))
                    } else {
                        Ok(serde_json::Value::from(parsed))
                    }
                }),
            Self::Action { .. } => Err("actions cannot be saved as settings".to_string()),
            Self::Info { .. } => Err("read-only rows cannot be saved as settings".to_string()),
            Self::Provider { .. } => Err("provider credentials use the provider API".to_string()),
            Self::ToolPolicy { .. } => Err("tool policy uses the tool policy API".to_string()),
            Self::Skill { .. } => Err("skills toggle through the /skill runtime command".to_string()),
        }
    }
}

/// What the operator confirmed; executed by `ChatView` against the runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum SettingsAction {
    Save,
    Activate(&'static str),
    SaveProviderCredential(String, String),
    SaveProviderEndpoint(String, String),
    DeleteProviderCredential(String),
    SaveToolPolicy(String, ToolPolicyMode),
    ToggleSkill(String, bool),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsInteraction {
    SelectRow(usize),
    SelectSection(SettingsSection),
    SelectGroup(SettingsNavGroup),
    ToggleDropdown(String),
    SelectDropdownOption(String, String),
    SetChoice(usize, String),
    ToggleBool(usize),
    SetToolPolicy(String, ToolPolicyMode),
    ToggleSkill(String, bool),
    FocusSearch,
    RevealSetting(&'static str),
    Discard,
    Save,
    Close,
    Activate(&'static str),
    RequestProviderDelete(String),
    EditProviderEndpoint(String),
}

pub type SettingsHandler =
    std::rc::Rc<dyn Fn(SettingsInteraction, &ClickEvent, &mut Window, &mut App)>;

/// Editable settings modal (DX3). Fields are rebuilt from each `config/get`
/// response so the view never drifts from the file; `originals` snapshots the
/// loaded values to compute the dirty diff for Save.
#[derive(Debug, Clone)]
pub struct SettingsModal {
    pub path: String,
    pub workspace: String,
    pub data_dir: String,
    pub fields: Vec<SettingField>,
    pub options: serde_json::Value,
    pub revision: Option<String>,
    pub originals: HashMap<String, String>,
    pub desktop_preferences: DesktopPreferences,
    desktop_originals: DesktopPreferences,
    pub tools: InventoryState,
    pub skills: InventoryState,
    pub providers: ProvidersState,
    pub gc_preview: Option<GcPreviewResponse>,
    pub gc_last_was_dry_run: bool,
    pub storage_breakdown: Option<StorageBreakdownResponse>,
    pub clean_report: Option<CleanArtifactsResponse>,
    pub gc_confirm_armed: bool,
    pub clean_confirm_armed: bool,
    provider_drafts: HashMap<String, ProviderDraft>,
    tool_policy_drafts: HashMap<String, ToolPolicyMode>,
    tool_policy_active: bool,
    skill_drafts: HashMap<String, bool>,
    provider_delete_confirmation: Option<String>,
    pub active_section: SettingsSection,
    pub model_catalog: Vec<super::ModelEntry>,
    pub open_dropdown: Option<String>,
    last_view: Option<ConfigGetResponse>,
    pub search_query: String,
    search_cursor: usize,
    search_anchor: usize,
    pub searching: bool,
    search_snapshot: Option<(String, usize, usize)>,
    pending_setting: Option<String>,
    pub selected: usize, // index into fields; fields.len() == Save row
    pub editing: bool,
    capturing_keybind: Option<&'static str>,
    selection_anchor: usize,
    edit_snapshot: Option<(String, usize, usize)>,
    pub busy: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub load_failed: bool,
    scroll_handle: gpui::ScrollHandle,
    dropdown_scroll_handle: gpui::ScrollHandle,
}

impl PartialEq for SettingsModal {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
            && self.workspace == other.workspace
            && self.data_dir == other.data_dir
            && self.fields == other.fields
            && self.options == other.options
            && self.revision == other.revision
            && self.originals == other.originals
            && self.desktop_preferences == other.desktop_preferences
            && self.desktop_originals == other.desktop_originals
            && self.tools == other.tools
            && self.skills == other.skills
            && self.providers == other.providers
            && self.gc_preview == other.gc_preview
            && self.gc_last_was_dry_run == other.gc_last_was_dry_run
            && self.storage_breakdown == other.storage_breakdown
            && self.clean_report == other.clean_report
            && self.gc_confirm_armed == other.gc_confirm_armed
            && self.clean_confirm_armed == other.clean_confirm_armed
            && self.provider_drafts == other.provider_drafts
            && self.tool_policy_drafts == other.tool_policy_drafts
            && self.tool_policy_active == other.tool_policy_active
            && self.skill_drafts == other.skill_drafts
            && self.provider_delete_confirmation == other.provider_delete_confirmation
            && self.active_section == other.active_section
            && self.model_catalog == other.model_catalog
            && self.open_dropdown == other.open_dropdown
            && self.search_query == other.search_query
            && self.search_cursor == other.search_cursor
            && self.search_anchor == other.search_anchor
            && self.searching == other.searching
            && self.search_snapshot == other.search_snapshot
            && self.pending_setting == other.pending_setting
            && self.selected == other.selected
            && self.editing == other.editing
            && self.capturing_keybind == other.capturing_keybind
            && self.selection_anchor == other.selection_anchor
            && self.edit_snapshot == other.edit_snapshot
            && self.busy == other.busy
            && self.error == other.error
            && self.status == other.status
            && self.load_failed == other.load_failed
    }
}

impl Default for SettingsModal {
    fn default() -> Self {
        let desktop_preferences = DesktopPreferences::default();
        let tools = InventoryState::Loading;
        let skills = InventoryState::Unavailable(SKILLS_SESSION_REQUIRED.to_string());
        let providers = ProvidersState::Loading;
        let mut fields = local_setting_fields(&desktop_preferences);
        fields.extend(tool_info_fields(&tools));
        fields.extend(skill_info_fields(&skills));
        fields.extend(provider_fields(&providers));
        let selected = fields.len();
        let originals = fields
            .iter()
            .map(|field| (field.key().to_string(), field.display()))
            .collect();
        Self {
            path: String::new(),
            workspace: String::new(),
            data_dir: String::new(),
            fields,
            options: serde_json::Value::Null,
            revision: None,
            originals,
            desktop_preferences: desktop_preferences.clone(),
            desktop_originals: desktop_preferences,
            tools,
            skills,
            providers,
            gc_preview: None,
            gc_last_was_dry_run: true,
            storage_breakdown: None,
            clean_report: None,
            gc_confirm_armed: false,
            clean_confirm_armed: false,
            provider_drafts: HashMap::new(),
            tool_policy_drafts: HashMap::new(),
            tool_policy_active: false,
            skill_drafts: HashMap::new(),
            provider_delete_confirmation: None,
            active_section: SettingsSection::Appearance,
            model_catalog: Vec::new(),
            open_dropdown: None,
            last_view: None,
            search_query: String::new(),
            search_cursor: 0,
            search_anchor: 0,
            searching: false,
            search_snapshot: None,
            pending_setting: None,
            selected,
            editing: false,
            capturing_keybind: None,
            selection_anchor: 0,
            edit_snapshot: None,
            busy: false,
            error: None,
            status: None,
            load_failed: false,
            scroll_handle: gpui::ScrollHandle::new(),
            dropdown_scroll_handle: gpui::ScrollHandle::new(),
        }
    }
}

impl SettingsModal {
    /// Empty shell shown while `config/get` is in flight (or after a failure).
    pub fn loading() -> Self {
        Self::default()
    }

    pub fn loading_with_preferences(preferences: DesktopPreferences) -> Self {
        let mut modal = Self::default();
        modal.fields = local_setting_fields(&preferences);
        modal
            .fields
            .extend(tool_info_fields(&modal.tools));
        modal.fields.extend(skill_info_fields(&modal.skills));
        modal.fields.extend(provider_fields(&modal.providers));
        modal.originals = modal
            .fields
            .iter()
            .map(|field| (field.key().to_string(), field.display()))
            .collect();
        modal.desktop_preferences = preferences.clone();
        modal.desktop_originals = preferences;
        modal.selected = modal.fields.len();
        modal
    }

    fn option_list(options: &serde_json::Value, key: &str, fallback: &[&str]) -> Vec<String> {
        options
            .get(key)
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .filter(|v: &Vec<String>| !v.is_empty())
            .unwrap_or_else(|| fallback.iter().map(|s| s.to_string()).collect())
    }

    fn field_from_descriptor(
        descriptor: &SettingDescriptor,
        raw: Option<&serde_json::Value>,
        options: &serde_json::Value,
    ) -> SettingField {
        match descriptor.kind {
            SettingKind::Text { required } => {
                let value = raw
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                SettingField::Text {
                    key: descriptor.key,
                    label: descriptor.label,
                    cursor: value.len(),
                    value,
                    required,
                }
            }
            SettingKind::Number { min, max } => {
                let value = raw
                    .and_then(serde_json::Value::as_u64)
                    .map(|value| value.to_string())
                    .unwrap_or_default();
                SettingField::Number {
                    key: descriptor.key,
                    label: descriptor.label,
                    cursor: value.len(),
                    value,
                    min,
                    max,
                }
            }
            SettingKind::Choice { fallback } => SettingField::Choice {
                key: descriptor.key,
                label: descriptor.label,
                options: Self::option_list(options, descriptor.key, fallback),
                value: raw.and_then(serde_json::Value::as_str).map(str::to_string),
            },
            SettingKind::Toggle => SettingField::Toggle {
                key: descriptor.key,
                label: descriptor.label,
                // Unset keys follow the backend default (auto vacuum on).
                value: raw.and_then(serde_json::Value::as_bool).unwrap_or(true),
            },
            SettingKind::Action => SettingField::Action {
                key: descriptor.key,
                label: descriptor.label,
                value: action_badge_label(descriptor.key).to_string(),
            },
            SettingKind::Info => SettingField::Info {
                key: descriptor.key,
                label: descriptor.label.to_string(),
                value: String::new(),
                description: descriptor.description.to_string(),
            },
        }
    }

    /// Rebuild the field list from a backend view; keeps `selected` in range.
    pub fn apply_view(&mut self, view: &ConfigGetResponse) {
        let provider_edit = (self.editing && !self.searching && self.pending_setting.is_none())
            .then(|| self.selected_provider().map(|provider| provider.id.clone()))
            .flatten()
            .map(|id| (id, self.selection_anchor));
        let selected_tool_name = (!self.searching && self.pending_setting.is_none())
            .then(|| {
                self.fields.get(self.selected).and_then(|field| match field {
                    SettingField::ToolPolicy { name, .. } => Some(name.clone()),
                    _ => None,
                })
            })
            .flatten();
        let config = serde_json::to_value(&view.config).expect("settings config is serializable");
        let mut fields = SETTING_DESCRIPTORS
            .iter()
            .filter(|descriptor| !is_desktop_setting(descriptor.key))
            .map(|descriptor| {
                let mut raw = Some(&config);
                for segment in descriptor.key.split('.') {
                    raw = raw.and_then(|value| value.get(segment));
                }
                Self::field_from_descriptor(descriptor, raw, &view.options)
            })
            .collect::<Vec<_>>();
        fields.extend(
            self.fields
                .iter()
                .filter(|field| {
                    is_desktop_setting(field.key())
                        && !matches!(
                            field,
                            SettingField::Info { .. }
                                | SettingField::Provider { .. }
                                | SettingField::ToolPolicy { .. }
                        )
                })
                .cloned(),
        );
        fields.extend(tool_info_fields(&self.tools));
        fields.extend(skill_info_fields(&self.skills));
        fields.extend(provider_fields(&self.providers));
        fields.extend(gc_preview_fields(self.gc_preview.as_ref(), self.gc_last_was_dry_run));
        fields.extend(storage_breakdown_fields(self.storage_breakdown.as_ref()));
        fields.extend(clean_artifacts_fields(self.clean_report.as_ref()));

        let mut originals = HashMap::new();
        for field in &fields {
            let original = if is_desktop_setting(field.key()) {
                self.originals
                    .get(field.key())
                    .cloned()
                    .unwrap_or_else(|| field.display())
            } else {
                field.display()
            };
            originals.insert(field.key().to_string(), original);
        }

        self.path = view.path.clone();
        self.workspace = view.workspace.clone();
        self.data_dir = view.data_dir.clone();
        self.options = view.options.clone();
        self.last_view = Some(view.clone());
        if !self.tool_policy_active {
            self.revision = view.revision.clone();
        }
        self.fields = fields;
        self.originals = originals;
        self.open_dropdown = None;
        self.selected = self
            .fields
            .iter()
            .position(|field| setting_descriptor(field.key()).section == self.active_section)
            .unwrap_or(0);
        if let Some(tool_name) = selected_tool_name {
            self.selected = self
                .fields
                .iter()
                .position(|field| {
                    matches!(field, SettingField::ToolPolicy { name, .. } if name == &tool_name)
                })
                .unwrap_or(self.selected);
        }
        let preserved_provider_edit = if let Some((provider_id, anchor)) = provider_edit {
            self.fields
                .iter()
                .position(|field| {
                    matches!(field, SettingField::Provider { provider, .. } if provider.id == provider_id)
                })
                .map(|index| {
                    self.selected = index;
                    self.selection_anchor = anchor;
                })
                .is_some()
        } else {
            false
        };
        self.editing = preserved_provider_edit;
        self.capturing_keybind = None;
        if !preserved_provider_edit {
            self.provider_drafts.clear();
            self.provider_delete_confirmation = None;
            self.selection_anchor = 0;
        }
        self.edit_snapshot = None;
        self.load_failed = false;
        self.error = None;
        if preserved_provider_edit {
            self.scroll_selected_into_view();
        } else {
            self.scroll_handle.set_offset(gpui::Point::default());
        }
        if let Some(key) = self.pending_setting.take() {
            self.reveal_setting(&key);
        } else if self.searching {
            self.sync_search_selection();
        }
    }

    pub fn mark_load_failed(&mut self, message: impl Into<String>) {
        self.load_failed = true;
        if !self.tool_policy_active {
            self.revision = None;
        }
        self.error = Some(message.into());
    }

    pub fn set_tools(&mut self, mut tools: Vec<ToolDefinition>) {
        self.tool_policy_active = false;
        tools.sort_by(|left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()));
        self.tools = if tools.is_empty() {
            InventoryState::Empty
        } else {
            InventoryState::Ready(
                tools
                    .into_iter()
                    .map(|tool| {
                        let risk = tool
                            .risk_class
                            .as_deref()
                            .map(str::trim)
                            .filter(|risk| !risk.is_empty())
                            .unwrap_or("unspecified");
                        let detail = format!("risk: {risk}");
                        InventoryItem {
                            name: if tool.name.trim().is_empty() {
                                "(unnamed tool)".to_string()
                            } else {
                                tool.name
                            },
                            description: if tool.description.trim().is_empty() {
                                "No description provided.".to_string()
                            } else {
                                tool.description
                            },
                            detail,
                            policy: None,
                            status: None,
                        }
                    })
                    .collect(),
            )
        };
        self.refresh_inventory_fields();
    }

    pub fn set_tool_policy(&mut self, mut response: ToolsPolicyResponse) {
        self.tool_policy_active = true;
        response
            .tools
            .sort_by(|left, right| left.definition.name.to_lowercase().cmp(&right.definition.name.to_lowercase()));
        self.tools = if response.tools.is_empty() {
            InventoryState::Empty
        } else {
            InventoryState::Ready(
                response
                    .tools
                    .into_iter()
                    .map(Self::tool_policy_inventory_item)
                    .collect(),
            )
        };
        self.revision = Some(response.revision);
        self.refresh_inventory_fields();
    }

    fn tool_policy_inventory_item(tool: ToolPolicyEntry) -> InventoryItem {
        let risk = tool
            .definition
            .risk_class
            .as_deref()
            .map(str::trim)
            .filter(|risk| !risk.is_empty())
            .unwrap_or("unspecified");
        InventoryItem {
            name: if tool.definition.name.trim().is_empty() {
                "(unnamed tool)".to_string()
            } else {
                tool.definition.name
            },
            description: if tool.definition.description.trim().is_empty() {
                "No description provided.".to_string()
            } else {
                tool.definition.description
            },
            detail: format!("risk: {risk}"),
            policy: Some(ToolPolicySelection {
                mode: tool.policy_mode,
                is_default: tool.policy_default,
                writable: tool.policy_writable,
            }),
            status: None,
        }
    }

    pub fn apply_tool_policy(&mut self, response: ToolPolicyMutationResponse, tool: String) {
        self.tool_policy_drafts.remove(&tool);
        self.set_tool_policy(ToolsPolicyResponse {
            tools: response.tools,
            revision: response.revision,
        });
        self.busy = false;
        self.error = None;
        self.status = if response.changed.is_empty() {
            Some("Tool policy unchanged.".to_string())
        } else {
            Some(format!("{} tool policy updated.", tool))
        };
        self.scroll_selected_into_view();
    }

    pub fn fail_tool_policy(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.error = Some(message.into());
    }

    /// Skill toggle accepted by the runtime; the inventory refresh that
    /// follows rebuilds the row from the ledger and clears the draft.
    pub fn apply_skill_toggle(&mut self, name: &str, output: &str) {
        self.skill_drafts.remove(name);
        self.busy = true;
        self.error = None;
        let summary: String = output.lines().next().unwrap_or("").chars().take(120).collect();
        self.status = Some(if summary.is_empty() {
            format!("Skill {} updated.", name)
        } else {
            summary
        });
        self.scroll_selected_into_view();
    }

    pub fn fail_skill_toggle(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.error = Some(message.into());
    }

    pub fn set_gc_preview(&mut self, preview: GcPreviewResponse) {
        self.gc_preview = Some(preview);
        self.gc_last_was_dry_run = true;
        self.gc_confirm_armed = false;
        self.refresh_inventory_fields();
        self.busy = false;
        self.error = None;
        self.status = Some("Preview complete — nothing was deleted.".to_string());
        self.scroll_selected_into_view();
    }

    pub fn arm_gc_run(&mut self, preview: GcPreviewResponse) {
        let summary = preview.total_reclaimed_human.clone();
        let count = preview.workspaces_deleted + preview.snapshots_deleted + preview.cas_blobs_deleted;
        self.gc_preview = Some(preview);
        self.gc_last_was_dry_run = true;
        self.gc_confirm_armed = true;
        self.refresh_inventory_fields();
        self.busy = false;
        self.error = None;
        self.status = Some(format!(
            "Ready to prune {count} item(s) ({summary}). Activate 'Run HEX retention cleanup' again to confirm."
        ));
        self.scroll_selected_into_view();
    }

    pub fn set_gc_run(&mut self, report: GcPreviewResponse) {
        let summary = report.total_reclaimed_human.clone();
        self.gc_preview = Some(report);
        self.gc_last_was_dry_run = false;
        self.gc_confirm_armed = false;
        self.refresh_inventory_fields();
        self.busy = false;
        self.error = None;
        self.status = Some(format!("HEX retention cleanup complete — reclaimed {summary}."));
        self.scroll_selected_into_view();
    }

    pub fn set_storage_breakdown(&mut self, breakdown: StorageBreakdownResponse) {
        let summary = format!(
            "{} hex · {} build caches · {} free",
            breakdown.total_hex_human,
            breakdown.total_build_cache_human,
            breakdown.disk_free_human
        );
        self.storage_breakdown = Some(breakdown);
        self.refresh_inventory_fields();
        self.busy = false;
        self.error = None;
        self.status = Some(format!("Storage scan complete: {summary}."));
        self.scroll_selected_into_view();
    }

    pub fn set_clean_preview(&mut self, report: CleanArtifactsResponse) {
        let armable = !report.targets_cleaned.is_empty() && report.errors.is_empty();
        let summary = if armable {
            format!(
                "Dry-run verified {} file(s) ({}) with 0 tracked files. Activate 'Clean project build caches' again to remove.",
                report.files_removed, report.logical_reclaimed_human
            )
        } else if !report.errors.is_empty() {
            format!("Cleanup check blocked: {}", report.errors.join("; "))
        } else {
            "No cleanable project build caches found.".to_string()
        };
        self.clean_report = Some(report);
        self.clean_confirm_armed = armable;
        self.refresh_inventory_fields();
        self.busy = false;
        self.error = None;
        self.status = Some(summary);
        self.scroll_selected_into_view();
    }

    pub fn set_clean_executed(&mut self, report: CleanArtifactsResponse) {
        let summary = format!(
            "Cleaned {} file(s) — {} logical ({} physical disk freed, {} free now).",
            report.files_removed,
            report.logical_reclaimed_human,
            report.physical_reclaimed_human,
            report.disk_free_after_human
        );
        self.clean_report = Some(report);
        self.clean_confirm_armed = false;
        self.refresh_inventory_fields();
        self.busy = false;
        self.error = None;
        self.status = Some(summary);
        self.scroll_selected_into_view();
    }

    pub fn fail_maintenance(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.gc_confirm_armed = false;
        self.clean_confirm_armed = false;
        self.error = Some(message.into());
    }

    pub fn set_tools_error(&mut self, message: impl Into<String>) {
        self.tools = InventoryState::Unavailable(message.into());
        self.refresh_inventory_fields();
    }

    pub fn set_providers(&mut self, mut response: ProvidersListResponse) {
        let editing_provider = (self.editing && !self.searching && self.pending_setting.is_none())
            .then(|| self.selected_provider().map(|provider| provider.id.clone()))
            .flatten();
        let selection_anchor = self.selection_anchor;
        response
            .providers
            .sort_by(|left, right| left.name.to_lowercase().cmp(&right.name.to_lowercase()));
        self.providers = if response.providers.is_empty() {
            ProvidersState::Empty
        } else {
            ProvidersState::Ready(response.storage, response.providers)
        };
        self.refresh_inventory_fields();
        if let Some(provider_id) = editing_provider {
            let preserved = self.fields.iter().position(|field| {
                matches!(field, SettingField::Provider { provider, .. } if provider.id == provider_id)
            });
            if let Some(index) = preserved {
                self.selected = index;
                self.selection_anchor = selection_anchor;
                self.editing = true;
                self.capturing_keybind = None;
                return;
            }
        }
        self.provider_drafts.clear();
        self.provider_delete_confirmation = None;
        self.selection_anchor = 0;
    }

    pub fn set_providers_error(&mut self, message: impl Into<String>) {
        self.providers = ProvidersState::Unavailable(message.into());
        self.provider_drafts.clear();
        self.provider_delete_confirmation = None;
        self.refresh_inventory_fields();
    }

    pub fn apply_provider_credential(
        &mut self,
        provider: ProviderDescriptor,
        changed: bool,
        removed: bool,
    ) -> bool {
        let ProvidersState::Ready(storage, providers) = &mut self.providers else {
            return false;
        };
        let Some(index) = providers
            .iter()
            .position(|current| current.id == provider.id)
        else {
            return false;
        };
        providers[index] = provider.clone();
        self.provider_drafts.remove(&provider.id);
        self.provider_delete_confirmation = None;
        self.editing = false;
        self.edit_snapshot = None;
        self.busy = false;
        self.error = None;
        self.status = Some(if removed {
            if changed {
                format!(
                    "{} credential removed from {}.",
                    provider.name, storage.path
                )
            } else {
                format!("{} has no managed credential to remove.", provider.name)
            }
        } else if changed {
            format!("{} credential saved in {}.", provider.name, storage.path)
        } else {
            format!("{} credential is unchanged.", provider.name)
        });
        self.refresh_inventory_fields();
        true
    }

    pub fn apply_provider_endpoint(
        &mut self,
        provider: ProviderDescriptor,
        changed: bool,
        removed: bool,
    ) -> bool {
        let ProvidersState::Ready(storage, providers) = &mut self.providers else {
            return false;
        };
        let Some(index) = providers
            .iter()
            .position(|current| current.id == provider.id)
        else {
            return false;
        };
        providers[index] = provider.clone();
        self.provider_drafts.remove(&provider.id);
        self.provider_delete_confirmation = None;
        self.editing = false;
        self.edit_snapshot = None;
        self.busy = false;
        self.error = None;
        self.status = Some(if changed {
            if removed {
                format!(
                    "{} endpoint override removed from {}.",
                    provider.name, storage.path
                )
            } else {
                format!("{} endpoint saved in {}.", provider.name, storage.path)
            }
        } else {
            format!("{} endpoint is unchanged.", provider.name)
        });
        self.refresh_inventory_fields();
        true
    }

    pub fn fail_provider_endpoint(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.error = Some(message.into());
    }

    pub fn fail_provider_credential(&mut self, message: impl Into<String>) {
        self.busy = false;
        self.error = Some(message.into());
    }

    pub fn set_skills_loading(&mut self) {
        self.skills = InventoryState::Loading;
        self.refresh_inventory_fields();
    }

    pub fn set_skills_output(&mut self, output: &str) {
        match parse_skills_output(output) {
            Ok(skills) => {
                self.skills = if skills.is_empty() {
                    InventoryState::Empty
                } else {
                    InventoryState::Ready(skills)
                };
            }
            Err(message) => self.skills = InventoryState::Unavailable(message),
        }
        self.refresh_inventory_fields();
    }

    pub fn set_skills_error(&mut self, message: impl Into<String>) {
        self.skills = InventoryState::Unavailable(message.into());
        self.refresh_inventory_fields();
    }

    fn refresh_inventory_fields(&mut self) {
        let old_len = self.fields.len();
        let save_selected = self.selected == old_len;
        let selected_info_key = self
            .fields
            .get(self.selected)
            .and_then(|field| match field {
                SettingField::Info { key, .. } => Some(*key),
                _ => None,
            });
        let selected_provider_id = self
            .fields
            .get(self.selected)
            .and_then(|field| match field {
                SettingField::Provider { provider, .. } => Some(provider.id.clone()),
                _ => None,
            });
        let selected_tool_name = self
            .fields
            .get(self.selected)
            .and_then(|field| match field {
                SettingField::ToolPolicy { name, .. } => Some(name.clone()),
                _ => None,
            });
        let selected_skill_name = self
            .fields
            .get(self.selected)
            .and_then(|field| match field {
                SettingField::Skill { name, .. } => Some(name.clone()),
                _ => None,
            });
        self.fields.retain(|field| {
            !matches!(
                field,
                SettingField::Info { .. }
                    | SettingField::Provider { .. }
                    | SettingField::ToolPolicy { .. }
                    | SettingField::Skill { .. }
            )
        });
        self.fields.extend(tool_info_fields(&self.tools));
        self.fields.extend(skill_info_fields(&self.skills));
        self.fields.extend(provider_fields(&self.providers));
        self.fields
            .extend(gc_preview_fields(self.gc_preview.as_ref(), self.gc_last_was_dry_run));
        self.fields
            .extend(storage_breakdown_fields(self.storage_breakdown.as_ref()));
        self.fields
            .extend(clean_artifacts_fields(self.clean_report.as_ref()));
        if let Some(key) = selected_info_key {
            self.selected = self
                .fields
                .iter()
                .position(|field| field.key() == key)
                .unwrap_or(self.selected.min(self.fields.len()));
        } else if let Some(provider_id) = selected_provider_id {
            self.selected = self
                .fields
                .iter()
                .position(|field| {
                    matches!(field, SettingField::Provider { provider, .. } if provider.id == provider_id)
                })
                .unwrap_or(self.selected.min(self.fields.len()));
        } else if let Some(tool_name) = selected_tool_name {
            self.selected = self
                .fields
                .iter()
                .position(|field| {
                    matches!(field, SettingField::ToolPolicy { name, .. } if name == &tool_name)
                })
                .unwrap_or(self.selected.min(self.fields.len()));
        } else if let Some(skill_name) = selected_skill_name {
            self.selected = self
                .fields
                .iter()
                .position(|field| {
                    matches!(field, SettingField::Skill { name, .. } if name == &skill_name)
                })
                .unwrap_or(self.selected.min(self.fields.len()));
        } else if save_selected {
            self.selected = self.fields.len();
        }
        if self.searching {
            self.sync_search_selection();
        }
        self.scroll_selected_into_view();
    }

    fn selected_provider(&self) -> Option<&ProviderDescriptor> {
        match self.fields.get(self.selected) {
            Some(SettingField::Provider { provider, .. }) => Some(provider),
            _ => None,
        }
    }

    fn begin_provider_edit(&mut self) {
        let Some(provider) = self.selected_provider().cloned() else {
            return;
        };
        if !provider.credential_writable {
            return;
        }
        self.provider_delete_confirmation = None;
        self.provider_drafts.insert(
            provider.id.clone(),
            ProviderDraft {
                kind: ProviderDraftKind::Credential,
                value: String::new(),
                cursor: 0,
            },
        );
        self.editing = true;
        self.selection_anchor = 0;
        self.edit_snapshot = None;
        self.error = None;
    }

    pub fn request_provider_endpoint_edit(&mut self, provider_id: &str) -> bool {
        let Some((index, provider)) =
            self.fields
                .iter()
                .enumerate()
                .find_map(|(index, field)| match field {
                    SettingField::Provider { provider, .. } if provider.id == provider_id => {
                        Some((index, provider.clone()))
                    }
                    _ => None,
                })
        else {
            return false;
        };
        self.selected = index;
        self.active_section = SettingsSection::Providers;
        if provider.endpoint_source == Some(ProviderEndpointSource::ModelConfig) {
            return self.reveal_setting("model.cloudBaseUrl");
        }
        if !provider.endpoint_writable {
            self.error = Some(format!(
                "{} does not support endpoint editing.",
                provider.name
            ));
            return false;
        }
        self.provider_delete_confirmation = None;
        let value = provider.effective_base_url.clone().unwrap_or_default();
        let cursor = value.len();
        self.provider_drafts.insert(
            provider.id.clone(),
            ProviderDraft {
                kind: ProviderDraftKind::Endpoint,
                value,
                cursor,
            },
        );
        self.editing = true;
        self.selection_anchor = cursor;
        self.edit_snapshot = None;
        self.error = None;
        true
    }

    fn validate_provider_endpoint(
        provider: &ProviderDescriptor,
        value: &str,
    ) -> Result<(), String> {
        if !provider.endpoint_writable {
            return Err(format!(
                "{} does not support endpoint editing.",
                provider.name
            ));
        }
        let value = value.trim();
        if value.is_empty() {
            return Ok(());
        }
        if value.chars().count() > 500 {
            return Err("Provider endpoints must be at most 500 characters.".to_string());
        }
        if value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(
                "Provider endpoints cannot contain whitespace or control characters.".to_string(),
            );
        }
        let authority = value
            .split_once("://")
            .filter(|(scheme, _)| matches!(*scheme, "http" | "https"))
            .map(|(_, authority)| authority)
            .ok_or_else(|| "Provider endpoints must be absolute HTTP(S) URLs.".to_string())?;
        let host = authority
            .split(['/', '?', '#'])
            .next()
            .unwrap_or_default()
            .rsplit('@')
            .next()
            .unwrap_or_default();
        if host.is_empty() || value.contains('@') {
            return Err("Provider endpoints must have a host and no user information.".to_string());
        }
        if value.contains('?') || value.contains('#') {
            return Err(
                "Provider endpoints cannot include a query string or fragment.".to_string(),
            );
        }
        Ok(())
    }

    fn validate_provider_credential(
        provider: &ProviderDescriptor,
        value: &str,
    ) -> Result<(), String> {
        if !provider.credential_writable {
            return Err(format!(
                "{} does not support credential editing.",
                provider.name
            ));
        }
        if value.is_empty() {
            return Err(format!("Enter an API key or token for {}.", provider.name));
        }
        if value.chars().count() > 8192 {
            return Err("Provider credentials must be at most 8192 characters.".to_string());
        }
        if value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(
                "Provider credentials cannot contain whitespace or control characters.".to_string(),
            );
        }
        if (value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\''))
        {
            return Err("Remove the wrapping quotes from the provider credential.".to_string());
        }
        Ok(())
    }

    pub fn request_provider_delete(&mut self, provider_id: &str) -> Option<SettingsAction> {
        let Some(provider) = self
            .fields
            .iter()
            .find_map(|field| match field {
                SettingField::Provider { provider, .. } if provider.id == provider_id => {
                    Some(provider)
                }
                _ => None,
            })
            .cloned()
        else {
            return None;
        };
        if !provider.credential_writable
            || provider.credential_source != ProviderCredentialSource::CredentialsFile
        {
            self.error = Some(format!(
                "{} has no credential stored in the managed credentials file.",
                provider.name
            ));
            return None;
        }
        if self.provider_delete_confirmation.as_deref() != Some(provider_id) {
            self.provider_delete_confirmation = Some(provider_id.to_string());
            self.status = Some(format!(
                "Press Remove or Delete again to confirm removing the {} credential.",
                provider.name
            ));
            return None;
        }
        self.provider_delete_confirmation = None;
        self.busy = true;
        Some(SettingsAction::DeleteProviderCredential(provider.id))
    }

    pub fn accepts_text_edit(&self) -> bool {
        !self.busy && (self.searching || self.editing)
    }

    pub fn is_editing_provider(&self) -> bool {
        self.editing
            && matches!(
                self.fields.get(self.selected),
                Some(SettingField::Provider { .. })
            )
    }

    pub fn capturing_keybind(&self) -> Option<&'static str> {
        self.capturing_keybind
    }

    pub fn begin_keybind_capture(&mut self, key: &'static str) {
        if self.busy
            || !self
                .fields
                .iter()
                .any(|field| field.key() == key && matches!(field, SettingField::Keybind { .. }))
        {
            return;
        }
        self.commit_edit();
        self.clear_search();
        self.active_section = SettingsSection::Keyboard;
        self.selected = self
            .fields
            .iter()
            .position(|field| field.key() == key)
            .unwrap_or(self.fields.len());
        self.selection_anchor = 0;
        self.capturing_keybind = Some(key);
        self.error = None;
        self.scroll_selected_into_view();
    }

    pub fn capture_keystroke(&mut self, source: &str) {
        if self.busy || shortcuts::is_modifier_only(source) {
            return;
        }
        let Some(key) = self.capturing_keybind.take() else {
            return;
        };
        if source == "escape" {
            return;
        }
        let value = if matches!(source, "backspace" | "delete") {
            None
        } else if shortcuts::canonical_keystroke(source).as_deref()
            == shortcuts::canonical_keystroke("secondary-r").as_deref()
        {
            ShortcutId::from_setting_key(key).map(|id| id.default_keystroke().to_string())
        } else {
            Some(shortcuts::canonical_keystroke(source).unwrap_or_else(|| source.to_string()))
        };
        if let Some(SettingField::Keybind { value: current, .. }) =
            self.fields.iter_mut().find(|field| field.key() == key)
        {
            *current = value;
        }
        self.error = None;
    }

    fn keybinding_values(&self) -> BTreeMap<String, String> {
        self.fields
            .iter()
            .filter_map(|field| {
                let SettingField::Keybind { key, value, .. } = field else {
                    return None;
                };
                ShortcutId::from_setting_key(key)
                    .map(|id| (id.id().to_string(), value.clone().unwrap_or_default()))
            })
            .collect()
    }

    fn search_results(&self) -> Vec<usize> {
        let query = self.search_query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut scored = self
            .fields
            .iter()
            .enumerate()
            .filter_map(|(index, field)| {
                let descriptor = setting_descriptor(field.key());
                let key = descriptor.key.to_lowercase();
                let label = field.label().to_lowercase();
                let description = match field {
                    SettingField::Info { description, .. } => description.as_str(),
                    SettingField::Provider { provider, .. } => provider.description.as_str(),
                    SettingField::ToolPolicy { description, .. } => description.as_str(),
                    SettingField::Skill { description, .. } => description.as_str(),
                    _ => descriptor.description,
                }
                .to_lowercase();
                let provider_metadata = match field {
                    SettingField::Provider { provider, .. } => format!(
                        "{} {} {}",
                        provider.category,
                        provider.credential_env_var.as_deref().unwrap_or_default(),
                        provider.default_base_url
                    )
                    .to_lowercase(),
                    _ => String::new(),
                };
                let tool_metadata = match field {
                    SettingField::ToolPolicy { risk_class, .. } => risk_class.to_lowercase(),
                    _ => String::new(),
                };
                let score = if key == query || label == query {
                    Some(0)
                } else if key.starts_with(&query) || label.starts_with(&query) {
                    Some(1)
                } else if key.contains(&query)
                    || label.contains(&query)
                    || field.display().to_lowercase().contains(&query)
                    || description.contains(&query)
                    || tool_metadata.contains(&query)
                    || provider_metadata.contains(&query)
                    || descriptor.section.title().to_lowercase().contains(&query)
                {
                    Some(2)
                } else {
                    None
                };
                score.map(|score| (score, index))
            })
            .collect::<Vec<_>>();
        scored.sort_by_key(|(score, index)| (*score, *index));
        scored.into_iter().map(|(_, index)| index).collect()
    }

    pub fn set_model_catalog(&mut self, catalog: Vec<super::ModelEntry>) {
        self.model_catalog = catalog;
    }

    fn visible_indices(&self) -> Vec<usize> {
        if self.search_query.trim().is_empty() {
            self.section_indices()
        } else {
            self.search_results()
        }
    }

    fn sync_search_selection(&mut self) {
        if self.search_query.trim().is_empty() {
            return;
        }
        let visible = self.search_results();
        if !visible.contains(&self.selected) {
            self.selected = visible.first().copied().unwrap_or(self.fields.len());
        }
        self.scroll_selected_into_view();
    }

    pub fn focus_search(&mut self) {
        if self.busy {
            return;
        }
        self.commit_edit();
        if !self.searching {
            self.search_snapshot = Some((
                self.search_query.clone(),
                self.search_cursor,
                self.search_anchor,
            ));
        }
        self.searching = true;
        self.search_cursor = self.search_query.len();
        self.search_anchor = self.search_cursor;
    }

    pub fn cancel_search(&mut self) {
        if let Some((query, cursor, anchor)) = self.search_snapshot.take() {
            self.search_query = query;
            self.search_cursor = cursor;
            self.search_anchor = anchor;
        }
        self.searching = false;
        self.sync_search_selection();
    }

    fn clear_search(&mut self) {
        self.search_query.clear();
        self.search_cursor = 0;
        self.search_anchor = 0;
        self.searching = false;
        self.search_snapshot = None;
    }

    pub fn request_setting(&mut self, key: &str) -> bool {
        if !SETTING_DESCRIPTORS
            .iter()
            .any(|descriptor| descriptor.key == key)
        {
            return false;
        }
        self.pending_setting = Some(key.to_string());
        if self.fields.iter().any(|field| field.key() == key) {
            self.reveal_setting(key)
        } else {
            true
        }
    }

    pub fn reveal_setting(&mut self, key: &str) -> bool {
        let Some(index) = self.fields.iter().position(|field| field.key() == key) else {
            return false;
        };
        self.commit_edit();
        self.clear_search();
        self.pending_setting = None;
        self.active_section = setting_descriptor(key).section;
        self.selected = index;
        self.selection_anchor = 0;
        let field_key = self.fields[index].key();
        if matches!(self.fields.get(index), Some(SettingField::Keybind { .. })) {
            self.begin_keybind_capture(field_key);
            return true;
        }
        if matches!(self.fields.get(index), Some(SettingField::Provider { .. })) {
            self.begin_provider_edit();
            self.scroll_selected_into_view();
            return true;
        }
        let Some(field) = self.fields.get_mut(index) else {
            return false;
        };
        if let Some((value, cursor)) = field.text_state_mut() {
            self.editing = true;
            *cursor = value.len();
            self.selection_anchor = *cursor;
            self.edit_snapshot = Some((value.clone(), *cursor, *cursor));
        }
        self.scroll_selected_into_view();
        true
    }

    fn active_text_state_mut(&mut self) -> Option<(&mut String, &mut usize, &mut usize)> {
        if self.searching {
            Some((
                &mut self.search_query,
                &mut self.search_cursor,
                &mut self.search_anchor,
            ))
        } else {
            let provider_id = match self.fields.get(self.selected) {
                Some(SettingField::Provider { provider, .. }) => Some(provider.id.clone()),
                _ => None,
            };
            if let Some(provider_id) = provider_id {
                let draft = self.provider_drafts.get_mut(&provider_id)?;
                return Some((
                    &mut draft.value,
                    &mut draft.cursor,
                    &mut self.selection_anchor,
                ));
            }
            let field = self.fields.get_mut(self.selected)?;
            field
                .text_state_mut()
                .map(|(value, cursor)| (value, cursor, &mut self.selection_anchor))
        }
    }

    pub fn active_group(&self) -> SettingsNavGroup {
        self.active_section.group()
    }

    pub fn list_scroll_offset(&self) -> gpui::Point<Pixels> {
        self.scroll_handle.offset()
    }

    pub fn dropdown_scroll_offset(&self) -> gpui::Point<Pixels> {
        self.dropdown_scroll_handle.offset()
    }

    fn section_indices(&self) -> Vec<usize> {
        self.fields
            .iter()
            .enumerate()
            .filter_map(|(index, field)| {
                (setting_descriptor(field.key()).section == self.active_section).then_some(index)
            })
            .collect()
    }

    fn move_selection(&mut self, delta: isize) {
        self.commit_edit();
        let mut rows = self.visible_indices();
        rows.push(self.fields.len());
        let current = rows
            .iter()
            .position(|index| *index == self.selected)
            .unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(rows.len() as isize);
        self.selected = rows[next as usize];
        self.selection_anchor = 0;
        self.scroll_selected_into_view();
    }

    fn move_section(&mut self, delta: isize) {
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        let next_group = self.active_group().adjacent(delta);
        self.select_group(next_group);
    }

    fn scroll_selected_into_view(&self) {
        let Some(row_pos) = self
            .visible_indices()
            .iter()
            .position(|index| *index == self.selected)
        else {
            return;
        };
        self.scroll_handle.scroll_to_item(row_pos);
    }

    pub fn select_group(&mut self, group: SettingsNavGroup) {
        if self.busy {
            return;
        }
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        self.active_section = group.default_section();
        let visible = self.section_indices();
        self.selected = visible.first().copied().unwrap_or(self.fields.len());
        self.gc_confirm_armed = false;
        self.clean_confirm_armed = false;
        self.selection_anchor = 0;
        self.scroll_handle.set_offset(gpui::Point::default());
    }

    pub fn select_section(&mut self, section: SettingsSection) {
        if self.busy {
            return;
        }
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        self.active_section = section;
        self.selected = self
            .fields
            .iter()
            .position(|field| setting_descriptor(field.key()).section == section)
            .unwrap_or(self.fields.len());
        self.gc_confirm_armed = false;
        self.clean_confirm_armed = false;
        self.selection_anchor = 0;
        self.scroll_selected_into_view();
    }

    pub fn select_row(&mut self, index: usize) {
        if self.busy {
            return;
        }
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        self.selected = index.min(self.fields.len());
        self.provider_delete_confirmation = None;
        self.gc_confirm_armed = false;
        self.clean_confirm_armed = false;
        if let Some(field) = self.fields.get(self.selected) {
            self.active_section = setting_descriptor(field.key()).section;
        }
        self.selection_anchor = 0;
        if self.selected == self.fields.len() {
            self.scroll_selected_into_view();
            return;
        }
        let keybind_key = self
            .fields
            .get(self.selected)
            .and_then(|field| match field {
                SettingField::Keybind { key, .. } => Some(*key),
                _ => None,
            });
        if let Some(key) = keybind_key {
            self.begin_keybind_capture(key);
            return;
        }
        if matches!(
            self.fields.get(self.selected),
            Some(SettingField::Provider { .. })
        ) {
            self.begin_provider_edit();
            self.scroll_selected_into_view();
            return;
        }
        let Some(field) = self.fields.get_mut(self.selected) else {
            return;
        };
        if let Some((value, cursor)) = field.text_state_mut() {
            self.editing = true;
            *cursor = value.len();
            self.selection_anchor = *cursor;
            self.edit_snapshot = Some((value.clone(), *cursor, *cursor));
        } else if matches!(field, SettingField::Choice { .. }) {
            self.cycle_choice(1);
        } else if matches!(field, SettingField::Toggle { .. }) {
            self.toggle_selected();
        }
        self.scroll_selected_into_view();
    }

    pub fn toggle_dropdown(&mut self, key: &str) {
        if self.busy {
            return;
        }
        self.commit_edit();
        self.clear_search();
        if self.open_dropdown.as_deref() == Some(key) {
            self.open_dropdown = None;
        } else {
            if let Some(index) = self.fields.iter().position(|f| f.key() == key) {
                self.selected = index;
                self.active_section = setting_descriptor(key).section;
            }
            self.open_dropdown = Some(key.to_string());
            self.dropdown_scroll_handle.set_offset(gpui::Point::default());
        }
    }

    pub fn select_dropdown_option(&mut self, key: &str, value: &str) {
        if self.busy {
            return;
        }
        self.open_dropdown = None;
        let Some(index) = self.fields.iter().position(|f| f.key() == key) else {
            return;
        };
        if value == "__custom__" {
            self.select_row(index);
            return;
        }
        self.selected = index;
        self.active_section = setting_descriptor(key).section;
        self.editing = false;
        self.edit_snapshot = None;
        match self.fields.get_mut(index) {
            Some(SettingField::Text {
                value: current,
                cursor,
                ..
            }) => {
                *current = value.to_string();
                *cursor = current.len();
            }
            Some(SettingField::Choice {
                value: current, ..
            }) => {
                *current = Some(value.to_string());
            }
            _ => {}
        }
        self.error = None;
    }

    pub fn set_choice(&mut self, index: usize, value: String) {
        if self.busy {
            return;
        }
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        self.selected = index.min(self.fields.len());
        if let Some(SettingField::Choice {
            key,
            options,
            value: current,
            ..
        }) = self.fields.get_mut(self.selected)
        {
            self.active_section = setting_descriptor(key).section;
            if options.iter().any(|opt| opt == &value) {
                *current = Some(value);
            }
        }
        self.error = None;
    }

    pub fn toggle_bool(&mut self, index: usize) {
        if self.busy {
            return;
        }
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        self.selected = index.min(self.fields.len());
        if let Some(SettingField::Toggle { key, value, .. }) = self.fields.get_mut(self.selected) {
            self.active_section = setting_descriptor(key).section;
            *value = !*value;
        }
        self.error = None;
    }

    pub fn set_tool_policy_direct(
        &mut self,
        name: &str,
        mode: ToolPolicyMode,
    ) -> Option<SettingsAction> {
        if self.busy {
            return None;
        }
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        if let Some(index) = self
            .fields
            .iter()
            .position(|f| matches!(f, SettingField::ToolPolicy { name: n, .. } if n == name))
        {
            self.selected = index;
            self.active_section = SettingsSection::Tools;
        }
        let Some(SettingField::ToolPolicy { policy, .. }) = self.fields.get(self.selected) else {
            return None;
        };
        if !policy.writable {
            return None;
        }
        self.tool_policy_drafts.insert(name.to_string(), mode);
        self.busy = true;
        Some(SettingsAction::SaveToolPolicy(name.to_string(), mode))
    }

    pub fn toggle_skill_direct(&mut self, name: &str, desired: bool) -> Option<SettingsAction> {
        if self.busy {
            return None;
        }
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        if let Some(index) = self
            .fields
            .iter()
            .position(|f| matches!(f, SettingField::Skill { name: n, .. } if n == name))
        {
            self.selected = index;
            self.active_section = SettingsSection::Skills;
        }
        self.skill_drafts.insert(name.to_string(), desired);
        self.busy = true;
        Some(SettingsAction::ToggleSkill(name.to_string(), desired))
    }

    pub fn discard(&mut self) {
        if self.busy {
            return;
        }
        let section = self.active_section;
        self.commit_edit();
        self.clear_search();
        self.open_dropdown = None;
        self.desktop_preferences = self.desktop_originals.clone();
        self.tool_policy_drafts.clear();
        self.skill_drafts.clear();
        self.provider_drafts.clear();
        self.provider_delete_confirmation = None;
        self.gc_confirm_armed = false;
        self.clean_confirm_armed = false;
        self.fields.retain(|field| !is_desktop_setting(field.key()));
        let mut rebuilt = local_setting_fields(&self.desktop_originals);
        let runtime_fields = std::mem::take(&mut self.fields);
        for mut field in runtime_fields {
            let key = field.key().to_string();
            if let Some(orig) = self.originals.get(&key) {
                match &mut field {
                    SettingField::Text { value, cursor, .. }
                    | SettingField::Number { value, cursor, .. } => {
                        *value = if orig == "required" || orig == "not set" || orig == "unset" {
                            String::new()
                        } else {
                            orig.clone()
                        };
                        *cursor = value.len();
                    }
                    SettingField::Choice { value, .. } => {
                        *value = if orig == "not set" {
                            None
                        } else {
                            Some(orig.clone())
                        };
                    }
                    SettingField::Toggle { value, .. } => {
                        *value = orig == "enabled";
                    }
                    _ => {}
                }
            }
            rebuilt.push(field);
        }
        self.fields = rebuilt;
        if let Some(view) = self.last_view.clone() {
            self.apply_view(&view);
        }
        self.active_section = section;
        self.selected = self
            .section_indices()
            .first()
            .copied()
            .unwrap_or(self.fields.len());
        self.error = None;
        self.status = Some("Discarded unsaved changes.".to_string());
    }

    pub fn selected_action(&self) -> Option<&'static str> {
        match self.fields.get(self.selected) {
            Some(SettingField::Action { key, .. }) => Some(*key),
            _ => None,
        }
    }

    fn cycle_choice(&mut self, delta: isize) -> bool {
        let Some(SettingField::Choice { options, value, .. }) =
            self.fields.get_mut(self.selected)
        else {
            return false;
        };
        if options.is_empty() {
            return false;
        }
        let current = value
            .as_deref()
            .and_then(|v| options.iter().position(|o| o == v))
            .map(|i| i as isize)
            .unwrap_or_else(|| if delta > 0 { -1 } else { 0 });
        let next = (current + delta).rem_euclid(options.len() as isize);
        *value = Some(options[next as usize].clone());
        true
    }

    fn toggle_selected(&mut self) -> bool {
        let Some(SettingField::Toggle { value, .. }) = self.fields.get_mut(self.selected) else {
            return false;
        };
        *value = !*value;
        true
    }

    fn cycle_tool_policy(&mut self, delta: isize) -> bool {
        let Some(SettingField::ToolPolicy { name, policy, .. }) =
            self.fields.get(self.selected).cloned()
        else {
            return false;
        };
        if !policy.writable {
            return false;
        }
        let options = [
            ToolPolicyMode::Allow,
            ToolPolicyMode::Ask,
            ToolPolicyMode::Deny,
            ToolPolicyMode::Default,
        ];
        let current = self.tool_policy_drafts.get(&name).copied().unwrap_or(
            if policy.is_default {
                ToolPolicyMode::Default
            } else {
                policy.mode
            },
        );
        let index = options.iter().position(|mode| *mode == current).unwrap_or(0);
        let next = (index as isize + delta).rem_euclid(options.len() as isize) as usize;
        self.tool_policy_drafts.insert(name, options[next]);
        true
    }

    /// Peek-flip a skill toggle draft; committed only on Enter.
    fn toggle_skill_draft(&mut self) -> bool {
        let Some(SettingField::Skill { name, enabled, .. }) =
            self.fields.get(self.selected).cloned()
        else {
            return false;
        };
        let current = self.skill_drafts.get(&name).copied().unwrap_or(enabled);
        self.skill_drafts.insert(name, !current);
        true
    }

    fn commit_edit(&mut self) {
        self.editing = false;
        self.capturing_keybind = None;
        self.edit_snapshot = None;
        if let Some(provider_id) = self.selected_provider().map(|provider| provider.id.clone()) {
            self.provider_drafts.remove(&provider_id);
        }
    }

    fn move_text_cursor(&mut self, delta: isize, selecting: bool) -> bool {
        let Some((value, cursor, anchor)) = self.active_text_state_mut() else {
            return false;
        };
        move_horizontal(value, cursor, anchor, delta, selecting);
        true
    }

    /// Non-printable keys; printable characters route through `push_char`.
    pub fn handle_key(&mut self, key: &str) -> Option<SettingsAction> {
        if self.busy {
            return None;
        }
        if self.capturing_keybind.is_some() {
            self.capture_keystroke(key);
            return None;
        }
        match key {
            "/" if !self.searching && !self.editing => {
                self.focus_search();
                None
            }
            "pageup" => {
                self.move_section(-1);
                None
            }
            "pagedown" => {
                self.move_section(1);
                None
            }
            "up" | "arrowup" => {
                self.commit_edit();
                self.move_selection(-1);
                None
            }
            "down" | "arrowdown" => {
                self.commit_edit();
                self.move_selection(1);
                None
            }
            "tab" | "shift-tab" => {
                self.move_selection(if key == "tab" { 1 } else { -1 });
                None
            }
            "left" | "arrowleft" => {
                if !((self.searching || self.editing) && self.move_text_cursor(-1, false))
                    && (self.cycle_choice(-1)
                        || self.toggle_selected()
                        || self.cycle_tool_policy(-1)
                        || self.toggle_skill_draft())
                {
                    self.commit_edit();
                }
                None
            }
            "right" | "arrowright" => {
                if !((self.searching || self.editing) && self.move_text_cursor(1, false))
                    && (self.cycle_choice(1)
                        || self.toggle_selected()
                        || self.cycle_tool_policy(1)
                        || self.toggle_skill_draft())
                {
                    self.commit_edit();
                }
                None
            }
            "shift-left" | "shift-arrowleft" => {
                self.move_text_cursor(-1, true);
                None
            }
            "shift-right" | "shift-arrowright" => {
                self.move_text_cursor(1, true);
                None
            }
            "home" | "end" => {
                if self.searching || self.editing {
                    if let Some((value, cursor, anchor)) = self.active_text_state_mut() {
                        move_to_edge(value, cursor, anchor, key == "end", false);
                    }
                }
                None
            }
            "shift-home" | "shift-end" => {
                if self.searching || self.editing {
                    if let Some((value, cursor, anchor)) = self.active_text_state_mut() {
                        move_to_edge(value, cursor, anchor, key == "shift-end", true);
                    }
                }
                None
            }
            "delete" if !self.searching && !self.editing => {
                if let Some(provider_id) =
                    self.selected_provider().map(|provider| provider.id.clone())
                {
                    return self.request_provider_delete(&provider_id);
                }
                None
            }
            "enter" => {
                if self.searching {
                    if !self.search_query.trim().is_empty() {
                        if let Some(field) = self.fields.get(self.selected) {
                            let key = field.key();
                            if matches!(field, SettingField::Action { .. }) {
                                return Some(SettingsAction::Activate(key));
                            }
                            if matches!(field, SettingField::Provider { .. }) {
                                let index = self.selected;
                                self.select_row(index);
                                return None;
                            }
                            if matches!(field, SettingField::ToolPolicy { .. }) {
                                let index = self.selected;
                                self.select_row(index);
                                return None;
                            }
                            self.reveal_setting(key);
                        }
                        return None;
                    }
                    self.cancel_search();
                }
                if self.selected == self.fields.len() {
                    if self.dirty_count() == 0 {
                        return None;
                    }
                    if let Some(error) = self.validation_error() {
                        self.error = Some(error);
                        return None;
                    }
                    self.busy = true;
                    return Some(SettingsAction::Save);
                }
                if let Some(SettingField::Action { key, .. }) = self.fields.get(self.selected) {
                    return Some(SettingsAction::Activate(*key));
                }
                if let Some(SettingField::ToolPolicy { name, policy, .. }) =
                    self.fields.get(self.selected).cloned()
                {
                    if !policy.writable {
                        return None;
                    }
                    let mode = self.tool_policy_drafts.get(&name).copied().unwrap_or(
                        if policy.is_default {
                            ToolPolicyMode::Default
                        } else {
                            policy.mode
                        },
                    );
                    self.busy = true;
                    return Some(SettingsAction::SaveToolPolicy(
                        name,
                        mode,
                    ));
                }
                if let Some(SettingField::Toggle { .. }) = self.fields.get(self.selected) {
                    self.toggle_selected();
                    return None;
                }
                if let Some(SettingField::Skill { name, enabled, .. }) =
                    self.fields.get(self.selected).cloned()
                {
                    let desired = self.skill_drafts.get(&name).copied().unwrap_or(enabled);
                    if desired == enabled {
                        return None;
                    }
                    self.busy = true;
                    return Some(SettingsAction::ToggleSkill(name, desired));
                }
                let keybind_key = self
                    .fields
                    .get(self.selected)
                    .and_then(|field| match field {
                        SettingField::Keybind { key, .. } => Some(*key),
                        _ => None,
                    });
                if let Some(key) = keybind_key {
                    self.begin_keybind_capture(key);
                    return None;
                }
                if let Some(provider) = self.selected_provider().cloned() {
                    if !self.editing {
                        self.begin_provider_edit();
                        return None;
                    }
                    let Some(draft) = self.provider_drafts.get(&provider.id) else {
                        return None;
                    };
                    if draft.kind == ProviderDraftKind::Endpoint {
                        if let Err(error) =
                            Self::validate_provider_endpoint(&provider, &draft.value)
                        {
                            self.error = Some(error);
                            return None;
                        }
                        self.busy = true;
                        return Some(SettingsAction::SaveProviderEndpoint(
                            provider.id,
                            draft.value.trim().to_string(),
                        ));
                    }
                    if let Err(error) = Self::validate_provider_credential(&provider, &draft.value)
                    {
                        self.error = Some(error);
                        return None;
                    }
                    self.busy = true;
                    return Some(SettingsAction::SaveProviderCredential(
                        provider.id,
                        draft.value.clone(),
                    ));
                }
                let Some(field) = self.fields.get_mut(self.selected) else {
                    return None;
                };
                if let Some((value, cursor)) = field.text_state_mut() {
                    if self.editing {
                        self.commit_edit();
                    } else {
                        self.editing = true;
                        *cursor = value.len();
                        self.selection_anchor = *cursor;
                        self.edit_snapshot = Some((value.clone(), *cursor, *cursor));
                    }
                    None
                } else if matches!(field, SettingField::Choice { .. }) {
                    self.commit_edit();
                    self.cycle_choice(1);
                    None
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Leave edit mode without committing; restores the pre-edit value.
    pub fn cancel_edit(&mut self) {
        if !self.editing {
            return;
        }
        self.editing = false;
        if let Some(provider_id) = self.selected_provider().map(|provider| provider.id.clone()) {
            self.provider_drafts.remove(&provider_id);
            self.provider_delete_confirmation = None;
            return;
        }
        if let Some((snapshot, cursor, anchor)) = self.edit_snapshot.take() {
            if let Some(field) = self.fields.get_mut(self.selected) {
                if let Some((value, current)) = field.text_state_mut() {
                    *value = snapshot;
                    *current = cursor;
                    self.selection_anchor = anchor;
                }
            }
        }
    }

    pub fn text_selection(&self) -> Option<(String, usize, usize)> {
        if self.searching {
            return Some((
                self.search_query.clone(),
                self.search_cursor,
                self.search_anchor,
            ));
        }
        if !self.editing {
            return None;
        }
        if let Some(SettingField::Provider { provider, .. }) = self.fields.get(self.selected) {
            let draft = self.provider_drafts.get(&provider.id)?;
            return Some((draft.value.clone(), draft.cursor, self.selection_anchor));
        }
        let field = self.fields.get(self.selected)?;
        let (value, cursor) = match field {
            SettingField::Text { value, cursor, .. }
            | SettingField::Number { value, cursor, .. } => (value, cursor),
            SettingField::Choice { .. }
            | SettingField::Toggle { .. }
            | SettingField::Keybind { .. }
            | SettingField::Action { .. }
            | SettingField::Info { .. }
            | SettingField::Provider { .. }
            | SettingField::ToolPolicy { .. }
            | SettingField::Skill { .. } => {
                return None;
            }
        };
        Some((value.clone(), *cursor, self.selection_anchor))
    }

    pub fn replace_text_range(&mut self, range: std::ops::Range<usize>, text: &str) -> bool {
        if !self.accepts_text_edit() {
            return false;
        }
        self.move_cursor_to(range.start, false);
        self.move_cursor_to(range.end, true);
        self.push_char(text);
        true
    }

    pub fn select_text_range(&mut self, range: std::ops::Range<usize>) {
        if !self.accepts_text_edit() {
            return;
        }
        self.move_cursor_to(range.start, false);
        self.move_cursor_to(range.end, true);
    }

    pub fn push_char(&mut self, text: &str) {
        if !self.accepts_text_edit() {
            return;
        }
        if let Some((value, cursor, anchor)) = self.active_text_state_mut() {
            insert_text(value, cursor, anchor, text);
        }
        self.sync_search_selection();
    }

    pub fn backspace(&mut self) {
        if !self.accepts_text_edit() {
            return;
        }
        if let Some((value, cursor, anchor)) = self.active_text_state_mut() {
            text_backspace(value, cursor, anchor);
        }
        self.sync_search_selection();
    }

    pub fn delete(&mut self) {
        if !self.accepts_text_edit() {
            return;
        }
        if let Some((value, cursor, anchor)) = self.active_text_state_mut() {
            text_delete(value, cursor, anchor);
        }
        self.sync_search_selection();
    }

    pub fn move_cursor_to(&mut self, offset: usize, selecting: bool) {
        if !self.accepts_text_edit() {
            return;
        }
        if let Some((value, cursor, anchor)) = self.active_text_state_mut() {
            text_move_to(value, cursor, anchor, offset, selecting);
        }
    }

    pub fn select_all_text(&mut self) {
        if !self.accepts_text_edit() {
            return;
        }
        if let Some((value, cursor, anchor)) = self.active_text_state_mut() {
            select_all(value, cursor, anchor);
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let (value, cursor, anchor) = self.text_selection()?;
        Some(selected_text(&value, cursor, anchor))
    }

    fn is_dirty(&self, field: &SettingField) -> bool {
        !matches!(
            field,
            SettingField::Info { .. }
                | SettingField::Action { .. }
                | SettingField::Provider { .. }
                | SettingField::ToolPolicy { .. }
                | SettingField::Skill { .. }
        ) && field.display() != self.originals.get(field.key()).cloned().unwrap_or_default()
    }

    pub fn validation_error(&self) -> Option<String> {
        for field in &self.fields {
            if !self.is_dirty(field) {
                continue;
            }
            match field {
                SettingField::Text {
                    key,
                    value,
                    required,
                    ..
                } if *required && value.trim().is_empty() => {
                    return Some(format!("{key} must be a non-empty string"));
                }
                SettingField::Number { .. } => {
                    if let Err(error) = field.wire_value() {
                        return Some(error);
                    }
                }
                SettingField::Keybind {
                    key,
                    value: Some(source),
                    ..
                } => {
                    if let Some(id) = ShortcutId::from_setting_key(key) {
                        if let Err(error) =
                            shortcuts::validate_keybinding(id, source, &self.keybinding_values())
                        {
                            return Some(error);
                        }
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Dotted keys whose committed value differs from the loaded snapshot.
    pub fn dirty_updates(&self) -> serde_json::Value {
        let mut groups: HashMap<String, serde_json::Map<String, serde_json::Value>> =
            HashMap::new();
        for field in &self.fields {
            if is_desktop_setting(field.key()) || !self.is_dirty(field) {
                continue;
            }
            let Ok(value) = field.wire_value() else {
                continue;
            };
            let (section, key) = field.key().split_once('.').unwrap_or((field.key(), ""));
            groups
                .entry(section.to_string())
                .or_default()
                .insert(key.to_string(), value);
        }
        serde_json::Value::Object(
            groups
                .into_iter()
                .map(|(k, v)| (k, serde_json::Value::Object(v)))
                .collect(),
        )
    }

    pub fn dirty_count(&self) -> usize {
        self.fields
            .iter()
            .filter(|field| self.is_dirty(field))
            .count()
    }

    pub fn desktop_dirty_count(&self) -> usize {
        self.fields
            .iter()
            .filter(|field| {
                is_desktop_setting(field.key())
                    && !matches!(
                        field,
                        SettingField::Info { .. }
                            | SettingField::Provider { .. }
                            | SettingField::ToolPolicy { .. }
                            | SettingField::Skill { .. }
                    )
                    && self.is_dirty(field)
            })
            .count()
    }

    pub fn changed_desktop_preferences(&self) -> Option<DesktopPreferences> {
        if self.desktop_dirty_count() == 0 {
            return None;
        }
        let mut preferences = self.desktop_preferences.clone();
        for field in &self.fields {
            match field {
                SettingField::Choice { key, value, .. } => match (*key, value.as_deref()) {
                    ("desktop.theme", Some("hermes")) => preferences.theme = ThemePreset::Hermes,
                    ("desktop.theme", Some("midnight")) => {
                        preferences.theme = ThemePreset::Midnight
                    }
                    ("desktop.theme", Some("mono")) => preferences.theme = ThemePreset::Mono,
                    ("desktop.follow_agent_palette", Some("enabled")) => {
                        preferences.follow_agent_palette = true
                    }
                    ("desktop.follow_agent_palette", Some("disabled")) => {
                        preferences.follow_agent_palette = false
                    }
                    ("desktop.density", Some("comfortable")) => {
                        preferences.density = InterfaceDensity::Comfortable
                    }
                    ("desktop.density", Some("compact")) => {
                        preferences.density = InterfaceDensity::Compact
                    }
                    ("desktop.text_size", Some("standard")) => {
                        preferences.text_size = InterfaceTextSize::Standard
                    }
                    ("desktop.text_size", Some("large")) => {
                        preferences.text_size = InterfaceTextSize::Large
                    }
                    ("desktop.text_size", Some("extra_large")) => {
                        preferences.text_size = InterfaceTextSize::ExtraLarge
                    }
                    ("desktop.motion", Some("system")) => {
                        preferences.motion = MotionPreference::System
                    }
                    ("desktop.motion", Some("reduced")) => {
                        preferences.motion = MotionPreference::Reduced
                    }
                    ("desktop.motion", Some("full")) => preferences.motion = MotionPreference::Full,
                    ("desktop.sidebar", Some("expanded")) => preferences.sidebar_collapsed = false,
                    ("desktop.sidebar", Some("collapsed")) => preferences.sidebar_collapsed = true,
                    ("desktop.context.warning", Some(value)) => {
                        if let Ok(percent) = value.trim_end_matches('%').parse::<u8>() {
                            preferences.context_warning_percent = percent;
                        }
                    }
                    ("desktop.context.critical", Some(value)) => {
                        if let Ok(percent) = value.trim_end_matches('%').parse::<u8>() {
                            preferences.context_critical_percent = percent;
                        }
                    }
                    ("desktop.context.limit", Some(value)) => {
                        preferences.context_limit_tokens = context_window_choice_tokens(value);
                    }
                    ("desktop.notifications.approval_badges", Some("enabled")) => {
                        preferences.approval_badges = true
                    }
                    ("desktop.notifications.approval_badges", Some("disabled")) => {
                        preferences.approval_badges = false
                    }
                    ("desktop.notifications.update_badges", Some("enabled")) => {
                        preferences.update_badges = true
                    }
                    ("desktop.notifications.update_badges", Some("disabled")) => {
                        preferences.update_badges = false
                    }
                    ("desktop.notifications.update_banners", Some("enabled")) => {
                        preferences.update_banners = true
                    }
                    ("desktop.notifications.update_banners", Some("disabled")) => {
                        preferences.update_banners = false
                    }
                    ("desktop.privacy.telemetry", Some("enabled")) => {
                        preferences.telemetry_opt_in = true
                    }
                    ("desktop.privacy.telemetry", Some("disabled")) => {
                        preferences.telemetry_opt_in = false
                    }
                    ("desktop.updates.channel", Some(channel))
                        if matches!(channel, "stable" | "beta" | "nightly") =>
                    {
                        preferences.update_channel = channel.to_string();
                    }
                    _ => {}
                },
                SettingField::Keybind {
                    key,
                    value: Some(value),
                    ..
                } => {
                    if let Some(id) = ShortcutId::from_setting_key(key) {
                        if shortcuts::canonical_keystroke(value).as_deref()
                            == shortcuts::canonical_keystroke(id.default_keystroke()).as_deref()
                        {
                            preferences.keybindings.remove(id.id());
                        } else {
                            preferences
                                .keybindings
                                .insert(id.id().to_string(), value.clone());
                        }
                    }
                }
                SettingField::Text { key, value, .. } => {
                    if let Some((instance, kind)) = harness_default_key(key) {
                        let trimmed = value.trim().to_string();
                        let entry = preferences
                            .harness_defaults
                            .entry(instance.to_string())
                            .or_default();
                        let slot = match kind {
                            HarnessDefaultKind::Model => &mut entry.model,
                            HarnessDefaultKind::Mode => &mut entry.mode,
                        };
                        *slot = (!trimmed.is_empty()).then_some(trimmed);
                        if entry.model.is_none() && entry.mode.is_none() {
                            preferences.harness_defaults.remove(instance);
                        }
                    }
                }
                SettingField::Keybind {
                    key, value: None, ..
                } => {
                    if let Some(id) = ShortcutId::from_setting_key(key) {
                        preferences
                            .keybindings
                            .insert(id.id().to_string(), String::new());
                    }
                }
                _ => {}
            }
        }
        Some(preferences)
    }

    pub fn apply_desktop_saved(&mut self) {
        self.desktop_originals = self.desktop_preferences.clone();
        self.capturing_keybind = None;
        for field in self.fields.iter().filter(|field| {
            is_desktop_setting(field.key())
                && !matches!(
                    field,
                    SettingField::Info { .. }
                        | SettingField::Provider { .. }
                        | SettingField::ToolPolicy { .. }
                )
        }) {
            self.originals
                .insert(field.key().to_string(), field.display());
        }
    }

    /// Adopt a successful save response; returns the changed-key summary.
    pub fn apply_saved(&mut self, view: &hex_protocol::models::ConfigSetResponse) -> usize {
        let changed = view.changed.len();
        let getter = ConfigGetResponse {
            path: view.path.clone(),
            workspace: view.workspace.clone(),
            data_dir: view.data_dir.clone(),
            config: view.config.clone(),
            options: view.options.clone(),
            schema: view.schema.clone(),
            revision: view.revision.clone(),
        };
        self.apply_view(&getter);
        self.revision = view.revision.clone();
        self.busy = false;
        self.editing = false;
        self.capturing_keybind = None;
        self.status = Some(format!(
            "Saved {} key{} to {}",
            changed,
            if changed == 1 { "" } else { "s" },
            self.path
        ));
        changed
    }

    fn render_navigation(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: SettingsHandler,
    ) -> Stateful<Div> {
        let filtering = !self.search_query.trim().is_empty();
        let active_group = self.active_group();
        let mut nav = div()
            .id("settings_navigation")
            .debug_selector(|| "settings_navigation".to_string())
            .w(px(204.0))
            .min_w(px(176.0))
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(theme.space(3.0))
            .p(theme.space(12.0))
            .bg(theme.mockup_sidebar)
            .border_r_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .px(theme.space(10.0))
                    .pt(theme.space(4.0))
                    .pb(theme.space(10.0))
                    .text_size(theme.font(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child("Settings"),
            );

        for group in SettingsNavGroup::ALL {
            let selected = !filtering && active_group == group;
            let group_dirty = self.fields.iter().any(|field| {
                setting_descriptor(field.key()).section.group() == group && self.is_dirty(field)
            });
            let handler =
                settings_click_handler(&on_action, SettingsInteraction::SelectGroup(group));
            let selector = format!("settings_group_{}", group.id());
            let debug_selector = selector.clone();
            let mut row = div()
                .id(SharedString::from(selector))
                .debug_selector(move || debug_selector.clone())
                .h(px(34.0))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .px(theme.space(10.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .when(selected, |this| this.bg(theme.mockup_seg_active))
                .when(!selected && !self.busy, |this| {
                    this.hover(|this| this.bg(theme.mockup_row_hover))
                })
                .when(!self.busy, |this| {
                    this.cursor_pointer()
                        .on_click(move |event, window, cx| handler(event, window, cx))
                })
                .child(
                    div()
                        .text_size(px(MockupTypeScale::BASE_SIZE))
                        .when(selected, |this| this.font_weight(FontWeight::MEDIUM))
                        .text_color(if selected {
                            theme.mockup_text_bright
                        } else {
                            theme.mockup_text_muted
                        })
                        .child(group.title()),
                );
            if group_dirty {
                row = row.child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(theme.accent_blue));
            }
            if selected {
                row = modal_press(row, group.id(), motion);
            }
            nav = nav.child(row);
        }

        nav
    }

    /// Renders the split settings shell.
    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: SettingsHandler,
    ) -> Div {
        let filtering = !self.search_query.trim().is_empty();
        let active_group = self.active_group();
        let card = div()
            .debug_selector(|| "settings_content".to_string())
            .w(px(900.0))
            .max_w_full()
            .h(px(520.0))
            .max_h(px(600.0))
            .flex()
            .flex_row()
            .child(self.render_navigation(theme, motion, on_action.clone()));

        let mut content = div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .gap(theme.space(12.0))
            .px(theme.space(24.0))
            .py(theme.space(18.0));

        let visible_indices = self.visible_indices();
        let header_title = if filtering {
            "Search results"
        } else {
            active_group.title()
        };
        let header_subtitle = if filtering {
            format!(
                "{} matching setting{}",
                visible_indices.len(),
                if visible_indices.len() == 1 { "" } else { "s" }
            )
        } else {
            active_group.description().to_string()
        };
        let close_handler = settings_click_handler(&on_action, SettingsInteraction::Close);

        content = content.child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap(theme.space(12.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.space(2.0))
                        .child(
                            div()
                                .text_size(theme.font(18.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .child(header_title),
                        )
                        .child(
                            div()
                                .text_size(px(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child(header_subtitle),
                        ),
                )
                .child(
                    div()
                        .id("settings_close_button")
                        .debug_selector(|| "settings_close_button".to_string())
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(theme.font(16.0))
                        .text_color(theme.mockup_text_muted)
                        .hover(|s| {
                            s.bg(theme.mockup_row_hover)
                                .text_color(theme.mockup_text_bright)
                        })
                        .cursor_pointer()
                        .on_click(move |event, window, cx| close_handler(event, window, cx))
                        .child("×"),
                ),
        );

        if !filtering && active_group.sections().len() > 1 {
            let mut subtabs = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(4.0))
                .p(theme.space(3.0))
                .rounded(px(crate::theme::RadiusTokens::ROW))
                .bg(theme.mockup_dock)
                .border_1()
                .border_color(theme.mockup_dock_border);
            for &section in active_group.sections() {
                let is_active = self.active_section == section;
                let section_dirty = self.fields.iter().any(|field| {
                    setting_descriptor(field.key()).section == section && self.is_dirty(field)
                });
                let handler =
                    settings_click_handler(&on_action, SettingsInteraction::SelectSection(section));
                let sec_id = format!("settings_section_{}", section.id());
                let sec_debug = sec_id.clone();
                let mut tab = div()
                    .id(SharedString::from(sec_id))
                    .debug_selector(move || sec_debug.clone())
                    .px(theme.space(10.0))
                    .py(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .flex()
                    .items_center()
                    .gap(theme.space(6.0))
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .when(is_active, |this| {
                        this.bg(theme.mockup_seg_active)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text_bright)
                    })
                    .when(!is_active, |this| {
                        this.text_color(theme.mockup_text_muted)
                            .when(!self.busy, |this| this.hover(|s| s.bg(theme.mockup_row_hover)))
                    })
                    .when(!self.busy, |this| {
                        this.cursor_pointer()
                            .on_click(move |event, window, cx| handler(event, window, cx))
                    })
                    .child(section.title());
                if section_dirty {
                    tab = tab.child(
                        div()
                            .w(px(5.0))
                            .h(px(5.0))
                            .rounded_full()
                            .bg(theme.accent_blue),
                    );
                }
                subtabs = subtabs.child(tab);
            }
            content = content.child(subtabs);
        }

        let search_handler = settings_click_handler(&on_action, SettingsInteraction::FocusSearch);
        let search = div()
            .id("settings_search")
            .debug_selector(|| "settings_search".to_string())
            .w_full()
            .h(px(36.0))
            .flex()
            .items_center()
            .gap(theme.space(10.0))
            .px(theme.space(12.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_dock)
            .border_1()
            .border_color(if self.searching {
                theme.accent_blue
            } else {
                theme.mockup_dock_border
            })
            .when(!self.busy, |this| {
                this.cursor_pointer()
                    .on_click(move |event, window, cx| search_handler(event, window, cx))
            })
            .child(
                crate::ui::modals::text_input::input_content(
                    &self.search_query,
                    self.search_cursor,
                    self.search_anchor,
                    "Search settings…",
                    false,
                    self.searching && !self.busy,
                    theme,
                )
                .flex_1()
                .min_w_0()
                .text_size(px(MockupTypeScale::BASE_SIZE)),
            )
            .child(
                div()
                    .px(theme.space(6.0))
                    .py(theme.space(1.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_pill)
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("/"),
            );
        content = content.child(search);

        if self.load_failed {
            content = content.child(
                div()
                    .px(theme.space(12.0))
                    .py(theme.space(8.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.mockup_border_strong)
                    .flex()
                    .flex_col()
                    .gap(theme.space(2.0))
                    .child(
                        div()
                            .text_size(px(MockupTypeScale::HINT_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Runtime offline — showing local device settings only."),
                    )
                    .when(self.error.is_some(), |this| {
                        this.child(
                            div()
                                .text_size(px(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.rose_fg())
                                .child(self.error.clone().unwrap_or_default()),
                        )
                    }),
            );
        }

        if !self.active_section.is_local()
            && self.fields.iter().all(|field| is_desktop_setting(field.key()))
            && !self.load_failed
        {
            content = content.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(MockupTypeScale::BASE_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("Loading settings…"),
            );
        }

        let has_visible_runtime_row = visible_indices.iter().any(|index| {
            self.fields[*index].is_action()
                || matches!(self.fields[*index], SettingField::Info { .. })
        });
        let can_show_rows = !self.fields.is_empty()
            && (!self.load_failed
                || self.active_section.is_local()
                || active_group.has_local_settings()
                || filtering
                || has_visible_runtime_row);
        if can_show_rows {
            if visible_indices.is_empty()
                && !(active_group == SettingsNavGroup::Storage && !filtering)
            {
                let message = if filtering {
                    format!("No settings match “{}”", self.search_query.trim())
                } else {
                    "No items are available in this section.".to_string()
                };
                content = content.child(
                    div()
                        .debug_selector(|| "settings_no_results".to_string())
                        .flex_1()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(MockupTypeScale::BASE_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(message),
                );
            } else {
                let mut list = div()
                    .id("settings_list")
                    .debug_selector(|| "settings_list".to_string())
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll_handle)
                    .flex()
                    .flex_col()
                    .pr(theme.space(4.0));

                let selected_provider = self.fields.iter().find_map(|field| match field {
                    SettingField::Text { key, value, .. } if *key == "model.cloudProvider" => {
                        Some(value.as_str())
                    }
                    _ => None,
                });

                for &index in &visible_indices {
                    let field = &self.fields[index];
                    let row_el = render_setting_row(
                        field,
                        index,
                        index == self.selected,
                        self.editing && !self.searching,
                        self.capturing_keybind,
                        self.selection_anchor,
                        self.busy,
                        filtering,
                        self.open_dropdown.as_deref() == Some(field.key()),
                        &self.dropdown_scroll_handle,
                        &self.model_catalog,
                        &self.providers,
                        selected_provider,
                        &self.originals,
                        &self.provider_drafts,
                        &self.tool_policy_drafts,
                        &self.skill_drafts,
                        self.provider_delete_confirmation.as_deref(),
                        theme,
                        motion,
                        on_action.clone(),
                    );
                    list = list.child(row_el);
                }

                if !filtering && self.active_section == SettingsSection::Retention {
                    list = list.child(render_storage_paths_block(
                        &self.path,
                        &self.workspace,
                        &self.data_dir,
                        theme,
                    ));
                }

                content = content.child(list);
            }
        }

        let dirty = self.dirty_count();
        let validation_error = self.validation_error();
        let save_ready = dirty > 0 && validation_error.is_none();
        let footer_note = if let Some(err) = &validation_error {
            (err.clone(), theme.rose_fg())
        } else if let Some(err) = &self.error {
            (err.clone(), theme.rose_fg())
        } else if let Some(status) = &self.status {
            (status.clone(), theme.accent_blue)
        } else if dirty > 0 {
            (
                format!("{dirty} unsaved change{}", if dirty == 1 { "" } else { "s" }),
                theme.mockup_text_muted,
            )
        } else {
            ("All changes saved".to_string(), theme.mockup_text_dim)
        };

        let mut actions = div().flex().items_center().gap(theme.space(8.0)).flex_shrink_0();
        if dirty > 0 && !self.busy {
            let discard_handler = settings_click_handler(&on_action, SettingsInteraction::Discard);
            actions = actions.child(modal_press(
                div()
                    .id("settings_discard_button")
                    .debug_selector(|| "settings_discard_button".into())
                    .h(px(30.0))
                    .px(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_pill)
                    .border_1()
                    .border_color(theme.mockup_border_strong)
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text_muted)
                    .hover(|s| {
                        s.bg(theme.mockup_pill_hover)
                            .text_color(theme.mockup_text_bright)
                    })
                    .cursor_pointer()
                    .on_click(move |event, window, cx| discard_handler(event, window, cx))
                    .child("Discard"),
                "settings_discard_press",
                motion,
            ));
        }
        actions = actions.child(modal_press(
            div()
                .id("settings_save_row")
                .debug_selector(|| "settings_save_row".into())
                .h(px(30.0))
                .px(theme.space(14.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(MockupTypeScale::HINT_SIZE))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(if save_ready {
                    theme.accent_blue
                } else {
                    theme.mockup_pill
                })
                .border_1()
                .border_color(if save_ready {
                    theme.accent_blue
                } else {
                    theme.mockup_border_strong
                })
                .text_color(if save_ready {
                    theme.accent_contrast_fg()
                } else {
                    theme.mockup_text_dim
                })
                .cursor_pointer()
                .on_click(move |event, window, cx| {
                    on_action(SettingsInteraction::Save, event, window, cx)
                })
                .child(if validation_error.is_some() {
                    "Fix errors".to_string()
                } else if dirty > 0 {
                    format!("Save ({dirty})")
                } else {
                    "Saved".to_string()
                }),
            "settings_save_press",
            motion,
        ));

        content = content.child(
            div()
                .w_full()
                .pt(theme.space(12.0))
                .border_t_1()
                .border_color(theme.mockup_border)
                .flex()
                .items_center()
                .justify_between()
                .gap(theme.space(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(footer_note.1)
                        .child(footer_note.0),
                )
                .child(actions),
        );

        card.child(content)
    }
}

fn settings_click_handler(
    on_action: &SettingsHandler,
    interaction: SettingsInteraction,
) -> crate::ui::modals::text_input::ModalClickHandler {
    let on_action = on_action.clone();
    let interaction = interaction.clone();
    std::rc::Rc::new(move |event, window, cx| on_action(interaction.clone(), event, window, cx))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DropdownOption {
    value: String,
    label: String,
    meta: Option<String>,
}

fn is_dropdown_text_key(key: &str) -> bool {
    matches!(
        key,
        "model.cloudProvider" | "model.cloudModelId" | "model.localModelId"
    )
}

fn is_toggle_choice(options: &[String]) -> bool {
    options.len() == 2
        && options.iter().any(|opt| opt == "enabled")
        && options.iter().any(|opt| opt == "disabled")
}

fn dropdown_options_for_field(
    field: &SettingField,
    model_catalog: &[super::ModelEntry],
    providers: &ProvidersState,
    selected_provider: Option<&str>,
) -> Vec<DropdownOption> {
    match field {
        SettingField::Text { key, .. } if *key == "model.cloudProvider" => {
            let mut opts = Vec::new();
            let mut seen = std::collections::HashSet::new();
            if let ProvidersState::Ready(_, list) = providers {
                for p in list {
                    if seen.insert(p.id.to_lowercase()) {
                        opts.push(DropdownOption {
                            value: p.id.clone(),
                            label: if p.name.is_empty() {
                                p.id.clone()
                            } else {
                                p.name.clone()
                            },
                            meta: Some(if p.credential_configured {
                                "configured".to_string()
                            } else {
                                p.id.clone()
                            }),
                        });
                    }
                }
            }
            for model in model_catalog.iter().filter(|m| !m.is_local) {
                if !model.provider.trim().is_empty()
                    && seen.insert(model.provider.trim().to_lowercase())
                {
                    opts.push(DropdownOption {
                        value: model.provider.clone(),
                        label: model.provider.clone(),
                        meta: Some("catalog".to_string()),
                    });
                }
            }
            if opts.is_empty() {
                for fallback in ["anthropic", "openai", "gemini", "openrouter", "custom"] {
                    opts.push(DropdownOption {
                        value: fallback.to_string(),
                        label: fallback.to_string(),
                        meta: None,
                    });
                }
            }
            opts.push(DropdownOption {
                value: "__custom__".to_string(),
                label: "Custom provider…".to_string(),
                meta: Some("type id".to_string()),
            });
            opts
        }
        SettingField::Text { key, .. } if *key == "model.cloudModelId" => {
            let mut models: Vec<&super::ModelEntry> =
                model_catalog.iter().filter(|m| !m.is_local).collect();
            let provider_filter = selected_provider
                .map(str::trim)
                .filter(|p| !p.is_empty() && !p.eq_ignore_ascii_case("custom"));
            if let Some(target_provider) = provider_filter {
                models.sort_by_key(|m| !m.provider.eq_ignore_ascii_case(target_provider));
            }
            let mut opts: Vec<DropdownOption> = models
                .into_iter()
                .map(|m| DropdownOption {
                    value: m.id.clone(),
                    label: if m.display_name.trim().is_empty() {
                        m.id.clone()
                    } else {
                        m.display_name.clone()
                    },
                    meta: Some(m.provider.clone()),
                })
                .collect();
            opts.push(DropdownOption {
                value: "__custom__".to_string(),
                label: "Custom model ID…".to_string(),
                meta: Some("type id".to_string()),
            });
            opts
        }
        SettingField::Text { key, .. } if *key == "model.localModelId" => {
            let mut opts: Vec<DropdownOption> = model_catalog
                .iter()
                .filter(|m| m.is_local)
                .map(|m| DropdownOption {
                    value: m.id.clone(),
                    label: if m.display_name.trim().is_empty() {
                        m.id.clone()
                    } else {
                        m.display_name.clone()
                    },
                    meta: Some(if m.provider.is_empty() {
                        "local".to_string()
                    } else {
                        m.provider.clone()
                    }),
                })
                .collect();
            opts.push(DropdownOption {
                value: "__custom__".to_string(),
                label: "Custom local model…".to_string(),
                meta: Some("type id".to_string()),
            });
            opts
        }
        SettingField::Choice { options, .. } => options
            .iter()
            .map(|opt| DropdownOption {
                value: opt.clone(),
                label: opt.clone(),
                meta: None,
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn render_toggle_switch(
    id: impl Into<SharedString>,
    debug_selector_str: String,
    checked: bool,
    busy: bool,
    theme: &HermesTheme,
    on_click: crate::ui::modals::text_input::ModalClickHandler,
) -> Stateful<Div> {
    let mut track = div()
        .id(id.into())
        .debug_selector(move || debug_selector_str.clone())
        .w(px(36.0))
        .h(px(20.0))
        .rounded_full()
        .p(theme.space(2.0))
        .flex()
        .items_center()
        .when(checked, |this| {
            this.justify_end()
                .bg(theme.accent_blue)
                .border_1()
                .border_color(theme.accent_blue)
        })
        .when(!checked, |this| {
            this.justify_start()
                .bg(theme.mockup_track)
                .border_1()
                .border_color(theme.mockup_border_strong)
        })
        .child(
            div()
                .w(px(14.0))
                .h(px(14.0))
                .rounded_full()
                .bg(if checked {
                    theme.accent_contrast_fg()
                } else {
                    theme.mockup_text_muted
                }),
        );
    if !busy {
        track = track
            .cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |event, window, cx| {
                cx.stop_propagation();
                on_click(event, window, cx);
            });
    } else {
        track = track.opacity(0.5);
    }
    track
}

fn render_segmented_pills(
    prefix: &str,
    options: &[(String, String)],
    active: Option<&str>,
    busy: bool,
    theme: &HermesTheme,
    make_handler: impl Fn(&str) -> crate::ui::modals::text_input::ModalClickHandler,
) -> Div {
    let mut dock = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(2.0))
        .p(theme.space(2.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(theme.mockup_dock)
        .border_1()
        .border_color(theme.mockup_dock_border);

    for (val, label) in options {
        let is_active = active == Some(val.as_str());
        let selector = format!("{prefix}_{val}");
        let debug_sel = selector.clone();
        let handler = make_handler(val);
        let mut btn = div()
            .id(SharedString::from(selector))
            .debug_selector(move || debug_sel.clone())
            .px(theme.space(8.0))
            .py(theme.space(3.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .text_size(px(MockupTypeScale::HINT_SIZE))
            .when(is_active, |this| {
                this.bg(theme.mockup_seg_active)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text_bright)
            })
            .when(!is_active, |this| {
                this.text_color(theme.mockup_text_muted)
                    .when(!busy, |this| this.hover(|s| s.bg(theme.mockup_row_hover)))
            })
            .child(label.clone());
        if !busy {
            btn = btn
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    handler(event, window, cx);
                });
        }
        dock = dock.child(btn);
    }
    dock
}

fn render_dropdown_menu(
    key: &str,
    current_value: Option<&str>,
    options: &[DropdownOption],
    scroll_handle: &gpui::ScrollHandle,
    busy: bool,
    theme: &HermesTheme,
    on_action: &SettingsHandler,
) -> Stateful<Div> {
    let menu_id = format!("settings_dropdown_menu_{key}");
    let menu_debug = menu_id.clone();
    let mut menu = div()
        .id(SharedString::from(menu_id))
        .debug_selector(move || menu_debug.clone())
        .w_full()
        .mt(theme.space(4.0))
        .mb(theme.space(6.0))
        .p(theme.space(4.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(theme.mockup_dock)
        .border_1()
        .border_color(theme.mockup_border_strong)
        .max_h(px(210.0))
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .flex()
        .flex_col()
        .gap(theme.space(2.0));

    for (opt_idx, opt) in options.iter().enumerate() {
        let is_current = opt.value != "__custom__" && current_value == Some(opt.value.as_str());
        let opt_id = format!("settings_dropdown_opt_{key}_{opt_idx}");
        let opt_debug = opt_id.clone();
        let handler = settings_click_handler(
            on_action,
            SettingsInteraction::SelectDropdownOption(key.to_string(), opt.value.clone()),
        );
        let mut item = div()
            .id(SharedString::from(opt_id))
            .debug_selector(move || opt_debug.clone())
            .w_full()
            .px(theme.space(10.0))
            .py(theme.space(6.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .flex()
            .items_center()
            .justify_between()
            .gap(theme.space(8.0))
            .when(is_current, |this| this.bg(theme.mockup_seg_active))
            .when(!is_current && !busy, |this| {
                this.hover(|s| s.bg(theme.mockup_row_hover))
            })
            .when(!busy, |this| {
                this.cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    })
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(MockupTypeScale::BASE_SIZE))
                            .when(is_current, |this| this.font_weight(FontWeight::MEDIUM))
                            .text_color(if opt.value == "__custom__" {
                                theme.accent_blue
                            } else if is_current {
                                theme.mockup_text_bright
                            } else {
                                theme.mockup_text
                            })
                            .child(opt.label.clone()),
                    )
                    .when_some(opt.meta.clone(), |this, meta| {
                        this.child(
                            div()
                                .px(theme.space(5.0))
                                .py(theme.space(1.0))
                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                .bg(theme.mockup_pill)
                                .text_size(theme.font(11.0))
                                .text_color(theme.mockup_text_dim)
                                .child(meta),
                        )
                    }),
            );
        if is_current {
            item = item.child(
                div()
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.accent_blue)
                    .child("✓"),
            );
        } else if opt.value != "__custom__" && opt.value != opt.label {
            item = item.child(
                div()
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(opt.value.clone()),
            );
        }
        menu = menu.child(item);
    }

    menu
}

fn render_storage_paths_block(
    path: &str,
    workspace: &str,
    data_dir: &str,
    theme: &HermesTheme,
) -> Div {
    let mut block = div()
        .w_full()
        .pt(theme.space(16.0))
        .pb(theme.space(8.0))
        .flex()
        .flex_col()
        .gap(theme.space(6.0))
        .child(
            div()
                .pb(theme.space(6.0))
                .px(theme.space(6.0))
                .border_b_1()
                .border_color(theme.mockup_border)
                .text_size(theme.font(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.mockup_text_dim)
                .child("PATHS"),
        );

    for (label, val) in [
        ("Config file", path),
        ("Workspace", workspace),
        ("Data directory", data_dir),
    ] {
        let display = if val.trim().is_empty() { "—" } else { val };
        block = block.child(
            div()
                .w_full()
                .px(theme.space(8.0))
                .py(theme.space(6.0))
                .flex()
                .items_center()
                .justify_between()
                .gap(theme.space(12.0))
                .border_b_1()
                .border_color(theme.mockup_border)
                .child(
                    div()
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_muted)
                        .child(label),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_right()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(display.to_string()),
                ),
        );
    }
    block
}

fn render_setting_row(
    field: &SettingField,
    index: usize,
    selected: bool,
    editing: bool,
    capturing_keybind: Option<&'static str>,
    selection_anchor: usize,
    busy: bool,
    filtering: bool,
    dropdown_open: bool,
    dropdown_scroll_handle: &gpui::ScrollHandle,
    model_catalog: &[super::ModelEntry],
    providers: &ProvidersState,
    selected_provider: Option<&str>,
    originals: &HashMap<String, String>,
    provider_drafts: &HashMap<String, ProviderDraft>,
    tool_policy_drafts: &HashMap<String, ToolPolicyMode>,
    skill_drafts: &HashMap<String, bool>,
    provider_delete_confirmation: Option<&str>,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: SettingsHandler,
) -> Div {
    let dirty = !matches!(
        field,
        SettingField::Info { .. }
            | SettingField::Provider { .. }
            | SettingField::ToolPolicy { .. }
            | SettingField::Skill { .. }
    ) && field.display() != originals.get(field.key()).cloned().unwrap_or_default();

    let dropdown_options = if dropdown_open {
        dropdown_options_for_field(field, model_catalog, providers, selected_provider)
    } else {
        Vec::new()
    };

    let control: AnyElement = match field {
        SettingField::Text {
            key,
            value,
            cursor,
            required,
            ..
        } => {
            if is_dropdown_text_key(key) && !(selected && editing) {
                let trigger_id = format!("settings_dropdown_{key}");
                let trigger_debug = trigger_id.clone();
                let handler = settings_click_handler(
                    &on_action,
                    SettingsInteraction::ToggleDropdown((*key).to_string()),
                );
                let display_text = if value.is_empty() {
                    if *required {
                        "Select…".to_string()
                    } else {
                        "not set".to_string()
                    }
                } else {
                    model_catalog
                        .iter()
                        .find(|m| m.id == *value)
                        .filter(|m| !m.display_name.trim().is_empty())
                        .map(|m| m.display_name.clone())
                        .unwrap_or_else(|| value.clone())
                };
                div()
                    .id(SharedString::from(trigger_id))
                    .debug_selector(move || trigger_debug.clone())
                    .h(px(28.0))
                    .max_w(px(240.0))
                    .px(px(10.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_pill)
                    .border_1()
                    .border_color(if dropdown_open {
                        theme.accent_blue
                    } else {
                        theme.mockup_border_strong
                    })
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .when(!busy, |this| {
                        this.cursor_pointer()
                            .hover(|s| s.bg(theme.mockup_pill_hover))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |event, window, cx| {
                                cx.stop_propagation();
                                handler(event, window, cx);
                            })
                    })
                    .child(
                        div()
                            .text_size(px(MockupTypeScale::HINT_SIZE))
                            .text_color(if value.is_empty() {
                                theme.mockup_text_dim
                            } else {
                                theme.mockup_text_bright
                            })
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(display_text),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(if dropdown_open { "⌃" } else { "⌄" }),
                    )
                    .into_any_element()
            } else if selected && editing {
                div()
                    .min_w(px(170.0))
                    .max_w(px(260.0))
                    .px(theme.space(8.0))
                    .py(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.accent_blue)
                    .child(
                        crate::ui::modals::text_input::input_content(
                            value,
                            *cursor,
                            selection_anchor,
                            if *required { "required" } else { "not set" },
                            false,
                            !busy,
                            theme,
                        )
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(px(MockupTypeScale::HINT_SIZE)),
                    )
                    .into_any_element()
            } else {
                div()
                    .px(theme.space(8.0))
                    .py(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.mockup_dock_border)
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(if value.is_empty() {
                        theme.mockup_text_dim
                    } else {
                        theme.mockup_text_bright
                    })
                    .child(if value.is_empty() {
                        if *required {
                            "required".to_string()
                        } else {
                            "not set".to_string()
                        }
                    } else {
                        value.clone()
                    })
                    .into_any_element()
            }
        }
        SettingField::Number {
            value,
            cursor,
            min,
            max,
            ..
        } => {
            if selected && editing {
                div()
                    .min_w(px(90.0))
                    .px(theme.space(8.0))
                    .py(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.accent_blue)
                    .child(
                        crate::ui::modals::text_input::input_content(
                            value,
                            *cursor,
                            selection_anchor,
                            &format!("{min}–{max}"),
                            false,
                            !busy,
                            theme,
                        )
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(px(MockupTypeScale::HINT_SIZE)),
                    )
                    .into_any_element()
            } else {
                div()
                    .px(theme.space(8.0))
                    .py(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_dock)
                    .border_1()
                    .border_color(theme.mockup_dock_border)
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(if value.is_empty() {
                        theme.mockup_text_dim
                    } else {
                        theme.mockup_text_bright
                    })
                    .child(if value.is_empty() {
                        format!("{min}–{max}")
                    } else {
                        value.clone()
                    })
                    .into_any_element()
            }
        }
        SettingField::Choice {
            key,
            options,
            value,
            ..
        } => {
            if is_toggle_choice(options) {
                let checked = value.as_deref() == Some("enabled");
                let next_val = if checked { "disabled" } else { "enabled" }.to_string();
                let handler = settings_click_handler(
                    &on_action,
                    SettingsInteraction::SetChoice(index, next_val),
                );
                let toggle_id = format!("settings_switch_{key}");
                render_toggle_switch(toggle_id.clone(), toggle_id, checked, busy, theme, handler)
                    .into_any_element()
            } else if !options.is_empty()
                && options.len() <= 4
                && options.iter().map(|s| s.len()).sum::<usize>() <= 32
            {
                let pairs: Vec<(String, String)> =
                    options.iter().map(|o| (o.clone(), o.clone())).collect();
                render_segmented_pills(
                    &format!("settings_seg_{key}"),
                    &pairs,
                    value.as_deref(),
                    busy,
                    theme,
                    |opt| {
                        settings_click_handler(
                            &on_action,
                            SettingsInteraction::SetChoice(index, opt.to_string()),
                        )
                    },
                )
                .into_any_element()
            } else {
                let trigger_id = format!("settings_dropdown_{key}");
                let trigger_debug = trigger_id.clone();
                let handler = settings_click_handler(
                    &on_action,
                    SettingsInteraction::ToggleDropdown((*key).to_string()),
                );
                let current = value.as_deref().unwrap_or("not set").to_string();
                div()
                    .id(SharedString::from(trigger_id))
                    .debug_selector(move || trigger_debug.clone())
                    .h(px(28.0))
                    .px(theme.space(10.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_pill)
                    .border_1()
                    .border_color(if dropdown_open {
                        theme.accent_blue
                    } else {
                        theme.mockup_border_strong
                    })
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .when(!busy, |this| {
                        this.cursor_pointer()
                            .hover(|s| s.bg(theme.mockup_pill_hover))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(move |event, window, cx| {
                                cx.stop_propagation();
                                handler(event, window, cx);
                            })
                    })
                    .child(
                        div()
                            .text_size(px(MockupTypeScale::HINT_SIZE))
                            .text_color(if value.is_none() {
                                theme.mockup_text_dim
                            } else {
                                theme.mockup_text_bright
                            })
                            .child(current),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(if dropdown_open { "⌃" } else { "⌄" }),
                    )
                    .into_any_element()
            }
        }
        SettingField::Toggle { key, value, .. } => {
            let handler =
                settings_click_handler(&on_action, SettingsInteraction::ToggleBool(index));
            let switch_id = format!("settings_switch_{key}");
            render_toggle_switch(switch_id.clone(), switch_id, *value, busy, theme, handler)
                .into_any_element()
        }
        SettingField::Keybind { value, .. } => {
            let capturing = capturing_keybind == Some(field.key());
            let current = value
                .as_deref()
                .map(shortcuts::display_keystroke)
                .unwrap_or_else(|| "Unbound".to_string());
            div()
                .px(theme.space(9.0))
                .py(theme.space(4.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(theme.mockup_pill)
                .border_1()
                .border_color(if capturing {
                    theme.accent_blue
                } else {
                    theme.mockup_border_strong
                })
                .font_family(theme.font_mono()[0].clone())
                .text_size(px(MockupTypeScale::HINT_SIZE))
                .text_color(if capturing || value.is_none() {
                    theme.accent_blue
                } else {
                    theme.mockup_text_bright
                })
                .child(if capturing {
                    "Press keys…".to_string()
                } else {
                    current
                })
                .into_any_element()
        }
        SettingField::Action { value, .. } => div()
            .px(theme.space(10.0))
            .py(theme.space(4.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .bg(theme.mockup_pill)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .text_size(px(MockupTypeScale::HINT_SIZE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.accent_blue)
            .child(value.clone())
            .into_any_element(),
        SettingField::Info { value, .. } => div()
            .px(theme.space(8.0))
            .py(theme.space(3.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .bg(theme.mockup_dock)
            .font_family(theme.font_mono()[0].clone())
            .text_size(px(MockupTypeScale::HINT_SIZE))
            .text_color(if value.is_empty() {
                theme.mockup_text_dim
            } else {
                theme.mockup_text_bright
            })
            .child(if value.is_empty() {
                "Read-only".to_string()
            } else {
                value.clone()
            })
            .into_any_element(),
        SettingField::Provider { provider, .. } => {
            let mut row = div().flex().flex_row().items_center().gap(theme.space(8.0));
            let draft = provider_drafts.get(&provider.id);
            let editing_endpoint = draft
                .map(|draft| draft.kind == ProviderDraftKind::Endpoint)
                .unwrap_or(false);
            if selected
                && editing
                && ((!editing_endpoint && provider.credential_writable) || editing_endpoint)
            {
                row = row.child(
                    div()
                        .min_w(px(190.0))
                        .px(theme.space(8.0))
                        .py(theme.space(4.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(theme.mockup_dock)
                        .border_1()
                        .border_color(theme.accent_blue)
                        .child(
                            crate::ui::modals::text_input::input_content(
                                draft.map(|draft| draft.value.as_str()).unwrap_or_default(),
                                draft.map(|draft| draft.cursor).unwrap_or_default(),
                                selection_anchor,
                                if editing_endpoint {
                                    "https://proxy.example/v1 · empty resets"
                                } else {
                                    "Paste API key or token"
                                },
                                !editing_endpoint,
                                !busy,
                                theme,
                            )
                            .font_family(theme.font_mono()[0].clone())
                            .text_size(px(MockupTypeScale::HINT_SIZE)),
                        ),
                );
            } else {
                row = row.child(
                    div()
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(if provider.credential_configured {
                            theme.mockup_text_bright
                        } else {
                            theme.mockup_text_dim
                        })
                        .child(provider_status(provider)),
                );
            }
            if provider.endpoint_writable
                || provider.endpoint_source == Some(ProviderEndpointSource::ModelConfig)
            {
                let provider_id = provider.id.clone();
                let handler = settings_click_handler(
                    &on_action,
                    SettingsInteraction::EditProviderEndpoint(provider_id.clone()),
                );
                let selector = format!("settings_provider_endpoint_{provider_id}");
                let debug_selector = selector.clone();
                let mut endpoint = div()
                    .id(SharedString::from(selector))
                    .debug_selector(move || debug_selector.clone())
                    .px(theme.space(7.0))
                    .py(theme.space(3.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_pill)
                    .border_1()
                    .border_color(theme.mockup_border_strong)
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.accent_blue)
                    .cursor_pointer()
                    .child(
                        if provider.endpoint_source == Some(ProviderEndpointSource::ModelConfig) {
                            "Model setting"
                        } else {
                            "Endpoint"
                        },
                    )
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    });
                if busy {
                    endpoint = endpoint.opacity(0.5);
                }
                row = row.child(endpoint);
            }
            if provider.credential_source == ProviderCredentialSource::CredentialsFile {
                let confirming = provider_delete_confirmation == Some(provider.id.as_str());
                let provider_id = provider.id.clone();
                let handler = settings_click_handler(
                    &on_action,
                    SettingsInteraction::RequestProviderDelete(provider_id.clone()),
                );
                let selector = format!("settings_provider_remove_{provider_id}");
                let debug_selector = selector.clone();
                let mut remove = div()
                    .id(SharedString::from(selector))
                    .debug_selector(move || debug_selector.clone())
                    .px(theme.space(7.0))
                    .py(theme.space(3.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .border_1()
                    .border_color(if confirming {
                        theme.rose_fg()
                    } else {
                        theme.mockup_border_strong
                    })
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(if confirming {
                        theme.rose_fg()
                    } else {
                        theme.mockup_text_dim
                    })
                    .cursor_pointer()
                    .child(if confirming { "Confirm" } else { "Remove" })
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        handler(event, window, cx);
                    });
                if busy {
                    remove = remove.opacity(0.5);
                }
                row = row.child(remove);
            }
            row.into_any_element()
        }
        SettingField::ToolPolicy { name, policy, .. } => {
            if !policy.writable {
                div()
                    .px(theme.space(8.0))
                    .py(theme.space(3.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_dock)
                    .text_size(px(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("Fixed · deny")
                    .into_any_element()
            } else {
                let draft = tool_policy_drafts.get(name).copied();
                let current_mode = draft.unwrap_or(if policy.is_default {
                    ToolPolicyMode::Default
                } else {
                    policy.mode
                });
                let active_str = tool_policy_mode_label(current_mode);
                let pairs = vec![
                    ("allow".to_string(), "Allow".to_string()),
                    ("ask".to_string(), "Ask".to_string()),
                    ("deny".to_string(), "Deny".to_string()),
                    ("default".to_string(), "Default".to_string()),
                ];
                let tool_name = name.clone();
                render_segmented_pills(
                    &format!("settings_tool_seg_{name}"),
                    &pairs,
                    Some(active_str),
                    busy,
                    theme,
                    |val| {
                        let mode = match val {
                            "allow" => ToolPolicyMode::Allow,
                            "ask" => ToolPolicyMode::Ask,
                            "deny" => ToolPolicyMode::Deny,
                            _ => ToolPolicyMode::Default,
                        };
                        settings_click_handler(
                            &on_action,
                            SettingsInteraction::SetToolPolicy(tool_name.clone(), mode),
                        )
                    },
                )
                .into_any_element()
            }
        }
        SettingField::Skill {
            name,
            enabled,
            gate,
            ..
        } => {
            let draft = skill_drafts.get(name).copied();
            let state = draft.unwrap_or(*enabled);
            let switch_handler = settings_click_handler(
                &on_action,
                SettingsInteraction::ToggleSkill(name.clone(), !state),
            );
            let switch_id = format!("settings_skill_switch_{name}");
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(8.0))
                .child(
                    div()
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(gate.clone()),
                )
                .child(render_toggle_switch(
                    switch_id.clone(),
                    switch_id,
                    state,
                    busy,
                    theme,
                    switch_handler,
                ))
                .into_any_element()
        }
    };

    let interaction = match field {
        SettingField::Action { key, .. } => SettingsInteraction::Activate(key),
        SettingField::Provider { .. } => SettingsInteraction::SelectRow(index),
        _ if filtering => SettingsInteraction::RevealSetting(field.key()),
        _ => SettingsInteraction::SelectRow(index),
    };
    let handler = settings_click_handler(&on_action, interaction);
    let row_selector = match field {
        SettingField::Action { key, .. } => format!(
            "settings_action_{}",
            key.strip_prefix("desktop.action.").unwrap_or(key)
        ),
        SettingField::Info { key, .. } => format!(
            "settings_info_{}",
            key.strip_prefix("desktop.info.").unwrap_or(key)
        ),
        SettingField::Provider { provider, .. } => format!("settings_provider_{}", provider.id),
        SettingField::ToolPolicy { name, .. } => format!("settings_tool_policy_{}", name),
        SettingField::Skill { name, .. } => format!("settings_skill_{}", name),
        SettingField::Toggle { key, .. } => format!(
            "settings_toggle_{}",
            key.strip_prefix("retention.").unwrap_or(key)
        ),
        _ => format!("settings_row_{index}"),
    };
    let descriptor = setting_descriptor(field.key());
    let description = match field {
        SettingField::Info { description, .. } => description.clone(),
        SettingField::Provider { provider, .. } => provider_description(provider),
        SettingField::ToolPolicy {
            risk_class,
            description,
            ..
        } => {
            format!("{risk_class} · {description}")
        }
        SettingField::Skill { description, .. } => description.clone(),
        _ => descriptor.description.to_string(),
    };

    let mut label_row = div()
        .flex()
        .items_center()
        .gap(theme.space(6.0))
        .child(
            div()
                .text_size(px(MockupTypeScale::BASE_SIZE))
                .when(selected, |this| this.font_weight(FontWeight::MEDIUM))
                .text_color(if selected {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text
                })
                .child(field.label().to_string()),
        );
    if dirty {
        label_row =
            label_row.child(div().w(px(5.0)).h(px(5.0)).rounded_full().bg(theme.accent_blue));
    }

    let mut row = div()
        .id(SharedString::from(format!("settings_row_{index}")))
        .debug_selector(move || row_selector.clone())
        .w_full()
        .min_h(px(52.0))
        .py(theme.space(10.0))
        .px(theme.space(8.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .border_b_1()
        .border_color(theme.mockup_border)
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(theme.space(16.0))
        .when(selected, |this| this.bg(theme.mockup_row_hover))
        .when(!selected && !busy, |this| {
            this.hover(|this| this.bg(theme.mockup_row_hover))
        })
        .when(!busy, |this| {
            this.cursor_pointer()
                .on_click(move |event, window, cx| handler(event, window, cx))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.space(2.0))
                .child(label_row)
                .child(
                    div()
                        .text_size(px(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child(if filtering {
                            format!("{} · {}", descriptor.section.title(), description)
                        } else {
                            description
                        }),
                ),
        )
        .child(div().flex_shrink_0().flex().items_center().child(control));

    if selected {
        row = modal_press(row, "settings_selected_press", motion);
    }

    let mut wrapper = div().w_full().flex().flex_col().child(row);
    if dropdown_open && !dropdown_options.is_empty() {
        let current_val = match field {
            SettingField::Text { value, .. } => (!value.is_empty()).then_some(value.as_str()),
            SettingField::Choice { value, .. } => value.as_deref(),
            _ => None,
        };
        wrapper = wrapper.child(render_dropdown_menu(
            field.key(),
            current_val,
            &dropdown_options,
            dropdown_scroll_handle,
            busy,
            theme,
            &on_action,
        ));
    }
    wrapper
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn sample_view() -> ConfigGetResponse {
        serde_json::from_value(serde_json::json!({
            "path": "~/.hex/config.yaml",
            "workspace": "/ws",
            "dataDir": "/ws/.hex/data",
            "config": {
                "model": {
                    "cloudProvider": "gemini",
                    "cloudModelId": "gemini-3.8-flash",
                    "localModelId": "llama3.2",
                    "reasoningEffort": "low",
                    "profile": "cloud"
                },
                "runtime": { "maxTurns": 90 },
                "webSearch": { "provider": "brave" },
                "cloud": { "baseUrl": "" },
                "learning": { "autoReflect": "off" },
                "retention": {
                    "workspaceTtl": "7d",
                    "casTtl": "30d",
                    "autoVacuum": false
                },
                "notifications": {
                    "approvals": true,
                    "alerts": false
                }
            },
            "options": {
                "model.reasoningEffort": ["none", "low", "medium", "high"],
                "model.profile": ["cloud", "local", "hybrid", "antigravity_hybrid"],
                "retention.workspaceTtl": ["24h", "72h", "7d", "14d", "30d"],
                "retention.casTtl": ["24h", "7d", "14d", "30d", "90d"]
            },
            "revision": "sha256:sample"
        }))
        .expect("valid view")
    }

    #[test]
    fn test_load_failure_retains_detail() {
        let mut modal = SettingsModal::loading();
        modal.mark_load_failed("config/get failed: permission denied");
        assert!(modal.load_failed);
        assert_eq!(modal.error.as_deref(), Some("config/get failed: permission denied"));
    }

    #[test]
    fn test_apply_view_tracks_revision_and_save_rebases_it() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        assert_eq!(modal.revision.as_deref(), Some("sha256:sample"));

        let saved = hex_protocol::models::ConfigSetResponse {
            path: "~/.hex/config.yaml".to_string(),
            workspace: "/ws".to_string(),
            data_dir: "/ws/.hex/data".to_string(),
            config: sample_view().config,
            options: sample_view().options,
            schema: None,
            revision: Some("sha256:saved".to_string()),
            changed: vec!["model.reasoningEffort".to_string()],
        };
        modal.apply_saved(&saved);
        assert_eq!(modal.revision.as_deref(), Some("sha256:saved"));
        assert!(!modal.busy);

        modal.mark_load_failed("reload failed");
        assert_eq!(modal.revision, None);
    }

    #[test]
    fn harness_default_rows_show_and_persist_backend_defaults() {
        let mut preferences = DesktopPreferences::default();
        preferences.harness_defaults.insert(
            "codex".to_string(),
            crate::preferences::HarnessDefaults {
                model: Some("gpt-5-codex".to_string()),
                mode: Some("on-request".to_string()),
            },
        );
        let mut modal = SettingsModal::loading_with_preferences(preferences);
        let model_row = modal
            .fields
            .iter()
            .find(|field| field.key() == "desktop.harness.codex.model")
            .expect("codex model row");
        assert_eq!(model_row.display(), "gpt-5-codex");
        let mode_row = modal
            .fields
            .iter()
            .find(|field| field.key() == "desktop.harness.codex.mode")
            .expect("codex mode row");
        assert_eq!(mode_row.display(), "on-request");
        // Unset backends render an empty row rather than a stale value.
        let gemini = modal
            .fields
            .iter()
            .find(|field| field.key() == "desktop.harness.gemini.model")
            .expect("gemini model row");
        assert_eq!(gemini.display(), "");

        let set_text = |modal: &mut SettingsModal, key: &str, text: &str| {
            for field in &mut modal.fields {
                if let SettingField::Text {
                    key: field_key,
                    value,
                    cursor,
                    ..
                } = field
                {
                    if *field_key == key {
                        *value = text.to_string();
                        *cursor = value.len();
                    }
                }
            }
        };
        set_text(&mut modal, "desktop.harness.codex.mode", "never");
        let changed = modal.changed_desktop_preferences().expect("dirty");
        assert_eq!(
            changed.harness_defaults["codex"].mode.as_deref(),
            Some("never")
        );
        assert_eq!(
            changed.harness_defaults["codex"].model.as_deref(),
            Some("gpt-5-codex"),
            "editing the mode keeps the model default"
        );

        // Clearing both values drops the backend's entry entirely.
        set_text(&mut modal, "desktop.harness.codex.mode", "");
        set_text(&mut modal, "desktop.harness.codex.model", "");
        let changed = modal.changed_desktop_preferences().expect("dirty");
        assert!(!changed.harness_defaults.contains_key("codex"));
    }

    #[test]
    fn test_apply_view_builds_fields_and_dirty_tracking() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let keyboard_count = ShortcutId::ALL
            .into_iter()
            .filter(|id| id.available())
            .count();
        assert_eq!(modal.fields.len(), 62 + keyboard_count);
        assert_eq!(SettingsSection::ALL.len(), 16);
        assert_eq!(modal.fields[2].key(), "model.localModelId");
        assert_eq!(modal.fields[11].key(), "retention.workspaceTtl");
        assert_eq!(modal.fields[12].key(), "retention.casTtl");
        assert_eq!(modal.fields[13].key(), "retention.autoVacuum");
        assert_eq!(modal.fields[14].key(), "notifications.approvals");
        assert_eq!(modal.fields[15].key(), "notifications.alerts");
        assert_eq!(modal.fields[18].key(), "desktop.text_size");
        assert_eq!(modal.fields[19].key(), "desktop.follow_agent_palette");
        assert_eq!(modal.fields[20].key(), "desktop.motion");
        assert_eq!(modal.fields[21].key(), "desktop.sidebar");
        assert_eq!(modal.fields[22].key(), "desktop.context.warning");
        assert_eq!(modal.fields[23].key(), "desktop.context.critical");
        assert_eq!(modal.fields[24].key(), "desktop.context.limit");
        let channel = modal
            .fields
            .iter()
            .position(|field| field.key() == "desktop.updates.channel")
            .unwrap();
        let telemetry = modal
            .fields
            .iter()
            .position(|field| field.key() == "desktop.privacy.telemetry")
            .unwrap();
        assert_eq!(telemetry, channel + 1);
        assert_eq!(modal.fields[25].key(), "desktop.keybind.command_palette");
        assert_eq!(modal.dirty_count(), 0);

        // Choice cycling from the set value; dirty count follows.
        let effort_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "model.reasoningEffort")
            .unwrap();
        modal.selected = effort_idx;
        assert!(modal.cycle_choice(1));
        assert_eq!(modal.dirty_count(), 1);
        let updates = modal.dirty_updates();
        assert_eq!(
            updates,
            serde_json::json!({ "model": { "reasoningEffort": "medium" } })
        );

        // Cycle wraps within the backend-supplied vocabulary.
        let field = &modal.fields[effort_idx];
        let SettingField::Choice { options, value, .. } = field else {
            panic!("choice field");
        };
        assert_eq!(options.join(","), "none,low,medium,high");
        assert_eq!(value.as_deref(), Some("medium"));
    }

    #[test]
    fn test_retention_fields_render_and_toggle_sends_bool() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());

        let ws_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "retention.workspaceTtl")
            .unwrap();
        assert_eq!(modal.fields[ws_idx].display(), "7d");
        let cas_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "retention.casTtl")
            .unwrap();
        assert_eq!(modal.fields[cas_idx].display(), "30d");
        let vacuum_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "retention.autoVacuum")
            .unwrap();
        assert_eq!(modal.fields[vacuum_idx].display(), "disabled");
        assert_eq!(modal.fields[vacuum_idx].label(), "Auto vacuum");
        assert_eq!(modal.dirty_count(), 0);

        // Enter toggles the bool and dirty tracking exposes a JSON boolean.
        modal.selected = vacuum_idx;
        modal.handle_key("enter");
        assert_eq!(modal.fields[vacuum_idx].display(), "enabled");
        assert_eq!(modal.dirty_count(), 1);
        assert_eq!(
            modal.dirty_updates(),
            serde_json::json!({ "retention": { "autoVacuum": true } })
        );
        modal.handle_key("enter");
        assert_eq!(modal.fields[vacuum_idx].display(), "disabled");
        assert_eq!(modal.dirty_count(), 0);

        // Arrows also toggle; left/right behave identically.
        modal.handle_key("right");
        assert_eq!(modal.fields[vacuum_idx].display(), "enabled");
        modal.handle_key("left");
        assert_eq!(modal.fields[vacuum_idx].display(), "disabled");

        // TTL choices cycle within the backend vocabulary.
        modal.selected = ws_idx;
        modal.handle_key("left");
        assert_eq!(modal.fields[ws_idx].display(), "72h");
        modal.handle_key("right");
        assert_eq!(modal.fields[ws_idx].display(), "7d");
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_notification_delivery_toggles_send_bool_updates() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());

        let approvals_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "notifications.approvals")
            .unwrap();
        assert_eq!(modal.fields[approvals_idx].display(), "enabled");
        let alerts_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "notifications.alerts")
            .unwrap();
        assert_eq!(modal.fields[alerts_idx].display(), "disabled");
        assert_eq!(modal.dirty_count(), 0);

        modal.selected = alerts_idx;
        modal.handle_key("enter");
        assert_eq!(modal.dirty_updates(), serde_json::json!({
            "notifications": { "alerts": true }
        }));
        assert_eq!(modal.dirty_count(), 1);
        // Backend rows never leak into desktop preference changes.
        assert!(modal.changed_desktop_preferences().is_none());
    }

    #[test]
    fn test_settings_actions_activate_without_dirtying_settings() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());

        for (section, key) in [
            (SettingsSection::Model, "desktop.action.models"),
            (SettingsSection::Sessions, "desktop.action.sessions"),
            (SettingsSection::Cloud, "desktop.action.cloud"),
        ] {
            let index = modal
                .fields
                .iter()
                .position(|field| field.key() == key)
                .unwrap();
            modal.select_row(index);
            assert_eq!(modal.active_section, section);
            assert_eq!(modal.selected_action(), Some(key));
            assert_eq!(
                modal.handle_key("enter"),
                Some(SettingsAction::Activate(key))
            );
            assert_eq!(modal.dirty_count(), 0);
            assert_eq!(modal.desktop_dirty_count(), 0);
            assert_eq!(modal.dirty_updates(), serde_json::json!({}));
            assert!(modal.changed_desktop_preferences().is_none());
        }
    }

    #[test]
    fn test_settings_actions_are_searchable_and_deep_linkable() {
        let mut modal = SettingsModal::loading();
        assert!(modal.request_setting("desktop.action.sessions"));
        assert_eq!(modal.active_section, SettingsSection::Sessions);
        assert_eq!(modal.selected_action(), Some("desktop.action.sessions"));
        assert_eq!(modal.dirty_count(), 0);

        modal.focus_search();
        modal.select_all_text();
        modal.push_char("Manage sessions");
        let index = modal
            .fields
            .iter()
            .position(|field| field.key() == "desktop.action.sessions")
            .unwrap();
        assert_eq!(modal.search_results(), vec![index]);
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::Activate("desktop.action.sessions"))
        );
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_tool_inventory_is_live_searchable_and_read_only() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.select_section(SettingsSection::Tools);
        assert_eq!(modal.tools, InventoryState::Loading);
        assert_eq!(
            modal.selected_action(),
            Some("desktop.action.extensions")
        );

        modal.set_tools(vec![
            ToolDefinition {
                name: "write_file".to_string(),
                description: "Write a file".to_string(),
                parameters: serde_json::Value::Null,
                risk_class: Some("R3".to_string()),
            },
            ToolDefinition {
                name: "read_file".to_string(),
                description: "Read files from the workspace".to_string(),
                parameters: serde_json::Value::Null,
                risk_class: None,
            },
        ]);
        let info = modal
            .fields
            .iter()
            .filter(|field| {
                field.key() == "desktop.info.tools"
                    && matches!(field, SettingField::Info { .. })
            })
            .collect::<Vec<_>>();
        assert_eq!(info.len(), 2);
        assert_eq!(info[0].label(), "read_file");
        assert_eq!(info[0].display(), "risk: unspecified");
        assert_eq!(info[1].label(), "write_file");
        assert_eq!(info[1].display(), "risk: R3");
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
        assert!(modal.changed_desktop_preferences().is_none());

        modal.focus_search();
        modal.select_all_text();
        modal.push_char("read files");
        let read_file_index = modal
            .fields
            .iter()
            .position(|field| field.label() == "read_file")
            .unwrap();
        assert_eq!(modal.search_results(), vec![read_file_index]);
        assert_eq!(modal.handle_key("enter"), None);
        assert!(!modal.searching);
        assert!(!modal.editing);
        assert_eq!(modal.active_section, SettingsSection::Tools);

        modal.apply_view(&sample_view());
        assert_eq!(
            modal
                .fields
                .iter()
                .filter(|field| {
                    field.key() == "desktop.info.tools"
                        && matches!(field, SettingField::Info { .. })
                })
                .count(),
            2
        );
        modal.set_tools(Vec::new());
        assert_eq!(modal.tools, InventoryState::Empty);
        modal.set_tools_error("tools/list failed: permission denied");
        assert_eq!(
            modal.tools,
            InventoryState::Unavailable("tools/list failed: permission denied".to_string())
        );
        assert_eq!(modal.dirty_count(), 0);
    }

    fn sample_tool_policy() -> ToolsPolicyResponse {
        ToolsPolicyResponse {
            tools: vec![
                ToolPolicyEntry {
                    definition: ToolDefinition {
                        name: "write_file".to_string(),
                        description: "Write a workspace file".to_string(),
                        parameters: serde_json::Value::Null,
                        risk_class: Some("R3".to_string()),
                    },
                    policy_mode: ToolPolicyMode::Ask,
                    policy_default: true,
                    policy_writable: true,
                },
                ToolPolicyEntry {
                    definition: ToolDefinition {
                        name: "git_push_remote".to_string(),
                        description: "Push commits to a remote".to_string(),
                        parameters: serde_json::Value::Null,
                        risk_class: Some("R3".to_string()),
                    },
                    policy_mode: ToolPolicyMode::Allow,
                    policy_default: false,
                    policy_writable: true,
                },
                ToolPolicyEntry {
                    definition: ToolDefinition {
                        name: "run_shell".to_string(),
                        description: "Run an unrestricted shell command".to_string(),
                        parameters: serde_json::Value::Null,
                        risk_class: Some("R4".to_string()),
                    },
                    policy_mode: ToolPolicyMode::Deny,
                    policy_default: false,
                    policy_writable: false,
                },
            ],
            revision: "sha256:policy-v1".to_string(),
        }
    }

    #[test]
    fn test_tool_policy_cycles_applies_and_preserves_failed_drafts() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_tool_policy(sample_tool_policy());
        assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v1"));
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
        assert!(modal.changed_desktop_preferences().is_none());

        let write_index = modal
            .fields
            .iter()
            .position(|field| field.label() == "write_file")
            .unwrap();
        assert_eq!(modal.fields[write_index].display(), "default (ask)");
        let git_index = modal
            .fields
            .iter()
            .position(|field| field.label() == "git_push_remote")
            .unwrap();
        assert_eq!(modal.fields[git_index].display(), "allow");
        let fixed_index = modal
            .fields
            .iter()
            .position(|field| field.label() == "run_shell")
            .unwrap();
        assert_eq!(modal.fields[fixed_index].display(), "deny · fixed");

        modal.select_row(fixed_index);
        assert!(!modal.cycle_tool_policy(1));
        assert!(!modal.cycle_tool_policy(-1));
        assert_eq!(modal.handle_key("enter"), None);
        assert!(!modal.busy);
        assert!(modal.tool_policy_drafts.is_empty());

        modal.select_row(write_index);
        assert!(modal.cycle_tool_policy(1));
        assert_eq!(
            modal.tool_policy_drafts.get("write_file"),
            Some(&ToolPolicyMode::Allow)
        );
        assert!(modal.cycle_tool_policy(-1));
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::SaveToolPolicy(
                "write_file".to_string(),
                ToolPolicyMode::Default,
            ))
        );
        assert!(modal.busy);
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.desktop_dirty_count(), 0);

        modal.fail_tool_policy("revision conflict");
        assert!(!modal.busy);
        assert!(modal.error.as_deref().unwrap().contains("revision conflict"));
        assert_eq!(
            modal.tool_policy_drafts.get("write_file"),
            Some(&ToolPolicyMode::Default)
        );

        assert!(modal.cycle_tool_policy(-1));
        assert_eq!(
            modal.tool_policy_drafts.get("write_file"),
            Some(&ToolPolicyMode::Deny)
        );
        let mut response = sample_tool_policy();
        response.tools[0].policy_mode = ToolPolicyMode::Deny;
        response.tools[0].policy_default = false;
        response.revision = "sha256:policy-v2".to_string();
        modal.apply_tool_policy(
            ToolPolicyMutationResponse {
                tools: response.tools,
                revision: response.revision,
                changed: vec!["write_file".to_string()],
            },
            "write_file".to_string(),
        );
        assert!(!modal.busy);
        assert!(modal.tool_policy_drafts.is_empty());
        assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v2"));
        assert_eq!(modal.fields[modal.selected].label(), "write_file");
        assert_eq!(modal.fields[modal.selected].display(), "deny");
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    }

    #[test]
    fn test_tool_policy_is_searchable_deep_linkable_and_survives_config_refresh() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_tool_policy(sample_tool_policy());
        assert!(modal.request_setting("desktop.info.tools"));
        assert_eq!(modal.active_section, SettingsSection::Tools);
        assert!(matches!(
            modal.fields.get(modal.selected),
            Some(SettingField::ToolPolicy { .. })
        ));

        modal.focus_search();
        modal.select_all_text();
        modal.push_char("R4");
        let fixed_index = modal
            .fields
            .iter()
            .position(|field| field.label() == "run_shell")
            .unwrap();
        assert_eq!(modal.search_results(), vec![fixed_index]);
        assert_eq!(modal.handle_key("enter"), None);
        assert!(!modal.searching);
        assert_eq!(modal.selected, fixed_index);

        let write_index = modal
            .fields
            .iter()
            .position(|field| field.label() == "write_file")
            .unwrap();
        modal.select_row(write_index);
        assert!(modal.cycle_tool_policy(1));
        modal.apply_view(&sample_view());
        assert_eq!(
            modal
                .fields
                .iter()
                .filter(|field| matches!(field, SettingField::ToolPolicy { .. }))
                .count(),
            3
        );
        assert_eq!(
            modal.tool_policy_drafts.get("write_file"),
            Some(&ToolPolicyMode::Allow)
        );
        assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v1"));
        modal.mark_load_failed("config reload failed");
        assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v1"));
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    }

    fn sample_provider(
        id: &str,
        name: &str,
        source: ProviderCredentialSource,
        writable: bool,
    ) -> ProviderDescriptor {
        ProviderDescriptor {
            id: id.to_string(),
            name: name.to_string(),
            category: "featured".to_string(),
            requires_api_key: writable,
            credential_env_var: writable.then(|| format!("{}_API_KEY", id.to_uppercase())),
            credential_configured: !matches!(source, ProviderCredentialSource::None),
            credential_source: source,
            credential_writable: writable,
            base_url_env_var: writable.then(|| format!("{}_BASE_URL", id.to_uppercase())),
            default_base_url: format!("https://{id}.invalid/v1"),
            effective_base_url: Some(format!("https://{id}.invalid/v1")),
            endpoint_source: Some(ProviderEndpointSource::Default),
            endpoint_env_var: None,
            endpoint_writable: writable,
            signup_url: Some(format!("https://{id}.invalid/keys")),
            description: format!("{name} test provider"),
        }
    }

    #[test]
    fn test_provider_credentials_are_masked_searchable_and_outside_config_saves() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_providers(ProvidersListResponse {
            storage: ProviderCredentialStorage {
                path: "/tmp/credentials.env".to_string(),
                scope: "config_dir".to_string(),
            },
            providers: vec![
                sample_provider(
                    "anthropic",
                    "Anthropic",
                    ProviderCredentialSource::None,
                    true,
                ),
                sample_provider(
                    "openai",
                    "OpenAI",
                    ProviderCredentialSource::CredentialsFile,
                    true,
                ),
                sample_provider(
                    "bedrock",
                    "Bedrock",
                    ProviderCredentialSource::NotSupported,
                    false,
                ),
            ],
        });
        modal.select_section(SettingsSection::Providers);
        assert_eq!(modal.section_indices().len(), 3);
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
        assert!(modal.changed_desktop_preferences().is_none());

        modal.focus_search();
        modal.select_all_text();
        modal.push_char("ANTHROPIC_API_KEY");
        let anthropic_index = modal
            .fields
            .iter()
            .position(|field| field.label() == "Anthropic")
            .unwrap();
        assert_eq!(modal.search_results(), vec![anthropic_index]);
        modal.handle_key("enter");
        assert!(!modal.searching);
        assert!(modal.editing);
        assert_eq!(modal.active_section, SettingsSection::Providers);
        assert_eq!(modal.selected, anthropic_index);

        modal.push_char("sk-test-only");
        modal.select_all_text();
        assert_eq!(modal.selected_text().as_deref(), Some("sk-test-only"));
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::SaveProviderCredential(
                "anthropic".to_string(),
                "sk-test-only".to_string(),
            ))
        );
        assert!(modal.busy);

        modal.fail_provider_credential("save failed");
        assert!(modal.editing);
        modal.cancel_edit();
        modal.select_row(anthropic_index);
        modal.push_char("sk-cancelled");
        modal.cancel_edit();
        assert!(!modal.editing);
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_provider_credential_validation_and_confirmed_removal() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_providers(ProvidersListResponse {
            storage: ProviderCredentialStorage {
                path: "/tmp/credentials.env".to_string(),
                scope: "config_dir".to_string(),
            },
            providers: vec![sample_provider(
                "openai",
                "OpenAI",
                ProviderCredentialSource::CredentialsFile,
                true,
            )],
        });
        let index = modal
            .fields
            .iter()
            .position(|field| field.label() == "OpenAI")
            .unwrap();
        modal.select_row(index);
        modal.push_char("has space");
        assert_eq!(modal.handle_key("enter"), None);
        assert!(modal.error.as_deref().unwrap().contains("whitespace"));
        assert!(!modal.busy);
        modal.cancel_edit();

        assert_eq!(modal.request_provider_delete("openai"), None);
        assert_eq!(
            modal.provider_delete_confirmation.as_deref(),
            Some("openai")
        );
        assert_eq!(
            modal.request_provider_delete("openai"),
            Some(SettingsAction::DeleteProviderCredential(
                "openai".to_string()
            ))
        );
        assert!(modal.busy);
    }

    #[test]
    fn test_provider_mutation_updates_status_and_clears_the_secret_draft() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_providers(ProvidersListResponse {
            storage: ProviderCredentialStorage {
                path: "/tmp/credentials.env".to_string(),
                scope: "config_dir".to_string(),
            },
            providers: vec![sample_provider(
                "anthropic",
                "Anthropic",
                ProviderCredentialSource::None,
                true,
            )],
        });
        let index = modal
            .fields
            .iter()
            .position(|field| field.label() == "Anthropic")
            .unwrap();
        modal.select_row(index);
        modal.push_char("sk-test-only");
        let mut provider = sample_provider(
            "anthropic",
            "Anthropic",
            ProviderCredentialSource::CredentialsFile,
            true,
        );
        provider.credential_configured = true;
        assert!(modal.apply_provider_credential(provider, true, false));
        assert!(!modal.editing);
        assert!(!modal.busy);
        assert!(modal.provider_drafts.is_empty());
        assert_eq!(
            modal.fields[index].display(),
            "Configured · credentials file"
        );
        assert!(modal
            .status
            .as_deref()
            .unwrap()
            .contains("credential saved"));
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_provider_endpoint_edit_validation_reset_and_refresh_preservation() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let response = ProvidersListResponse {
            storage: ProviderCredentialStorage {
                path: "/tmp/credentials.env".to_string(),
                scope: "config_dir".to_string(),
            },
            providers: vec![
                sample_provider(
                    "anthropic",
                    "Anthropic",
                    ProviderCredentialSource::None,
                    true,
                ),
                sample_provider("openai", "OpenAI", ProviderCredentialSource::None, true),
            ],
        };
        modal.set_providers(response.clone());
        modal.select_section(SettingsSection::Providers);
        assert!(modal.request_provider_endpoint_edit("anthropic"));
        assert_eq!(modal.fields[modal.selected].label(), "Anthropic");
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("https://anthropic.invalid/v1")
        );

        modal.select_all_text();
        modal.push_char("https://user:pass@proxy.invalid/v1");
        assert_eq!(modal.handle_key("enter"), None);
        assert!(modal.error.as_deref().unwrap().contains("user information"));
        assert!(!modal.busy);

        modal.select_all_text();
        modal.push_char("https://proxy.invalid/v1");
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::SaveProviderEndpoint(
                "anthropic".to_string(),
                "https://proxy.invalid/v1".to_string(),
            ))
        );
        assert!(modal.busy);
        modal.fail_provider_endpoint("endpoint write denied");
        assert!(modal.editing);
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("https://proxy.invalid/v1")
        );

        modal.set_providers(response.clone());
        assert!(modal.editing);
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("https://proxy.invalid/v1")
        );
        modal.select_all_text();
        modal.backspace();
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::SaveProviderEndpoint(
                "anthropic".to_string(),
                String::new(),
            ))
        );
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    }

    #[test]
    fn test_provider_model_endpoint_links_to_the_existing_config_field() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let mut provider = sample_provider(
            "anthropic",
            "Anthropic",
            ProviderCredentialSource::None,
            true,
        );
        provider.endpoint_source = Some(ProviderEndpointSource::ModelConfig);
        provider.endpoint_writable = false;
        provider.effective_base_url = Some("https://model-config.invalid/v1".to_string());
        modal.set_providers(ProvidersListResponse {
            storage: ProviderCredentialStorage {
                path: "/tmp/credentials.env".to_string(),
                scope: "config_dir".to_string(),
            },
            providers: vec![provider],
        });
        assert!(modal.request_provider_endpoint_edit("anthropic"));
        assert_eq!(modal.active_section, SettingsSection::Model);
        assert!(modal.editing);
        assert!(matches!(
            modal.fields.get(modal.selected),
            Some(SettingField::Text { key, .. }) if *key == "model.cloudBaseUrl"
        ));
        assert!(modal.provider_drafts.is_empty());
    }

    #[test]
    fn test_skill_inventory_parses_gates_and_preserves_read_only_state() {
        let output = "Registered Skills (2):\n  • write_docs (gate: review)\n  • audit_code (gate: allow)";
        let skills = parse_skills_output(output).unwrap();
        assert_eq!(skills.len(), 2);
        assert_eq!(skills[0].name, "audit_code");
        assert_eq!(skills[0].detail, "gate: allow");
        assert_eq!(skills[1].name, "write_docs");
        assert_eq!(skills[1].detail, "gate: review");
        assert!(parse_skills_output("No skills registered in the ledger.")
            .unwrap()
            .is_empty());
        assert!(parse_skills_output("unexpected output").is_err());
        assert!(parse_skills_output("Registered Skills (1):").is_err());

        let mut truncated = String::from("Registered Skills (21):\n");
        for index in 0..20 {
            truncated.push_str(&format!("  • skill_{index:02} (gate: allow)\n"));
        }
        let skills = parse_skills_output(&truncated).unwrap();
        assert_eq!(skills.len(), 21);
        assert_eq!(skills.last().unwrap().name, "Additional skills not shown");
        assert_eq!(skills.last().unwrap().detail, "21 registered");

        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_skills_output(output);
        modal.select_section(SettingsSection::Skills);
        let selected_label = modal.fields[modal.selected].label().to_string();
        modal.set_tools(vec![ToolDefinition {
            name: "read_file".to_string(),
            description: "Read files".to_string(),
            parameters: serde_json::Value::Null,
            risk_class: Some("R1".to_string()),
        }]);
        assert_eq!(modal.fields[modal.selected].label(), selected_label);
        assert_eq!(modal.active_section, SettingsSection::Skills);
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
        assert!(modal.changed_desktop_preferences().is_none());

        modal.focus_search();
        modal.select_all_text();
        modal.push_char("audit_code");
        assert_eq!(
            modal.search_results(),
            vec![
                modal
                    .fields
                    .iter()
                    .position(|field| field.label() == "audit_code")
                    .unwrap()
            ]
        );
        assert_eq!(modal.handle_key("enter"), None);
        assert!(!modal.editing);
        assert_eq!(modal.active_section, SettingsSection::Skills);

        modal.apply_view(&sample_view());
        assert!(matches!(&modal.skills, InventoryState::Ready(_)));
        modal.set_skills_output("No skills registered in the ledger.");
        assert_eq!(modal.skills, InventoryState::Empty);
        modal.set_skills_error("/skills failed: permission denied");
        assert_eq!(
            modal.skills,
            InventoryState::Unavailable("/skills failed: permission denied".to_string())
        );
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_gc_preview_renders_read_only_info_row() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let base_len = modal.fields.len();
        assert!(modal
            .fields
            .iter()
            .all(|field| field.key() != "desktop.info.gcPreview"));

        modal.busy = true;
        modal.set_gc_preview(GcPreviewResponse {
            total_bytes_reclaimed: 4096,
            total_reclaimed_human: "4.0 KB".to_string(),
            workspaces_deleted: 1,
            snapshots_deleted: 2,
            cas_blobs_deleted: 3,
            duration_ms: 12,
            ..Default::default()
        });
        assert!(!modal.busy);
        assert_eq!(modal.error, None);
        assert_eq!(modal.fields.len(), base_len + 1);
        assert!(matches!(
            modal.fields.last(),
            Some(SettingField::Info {
                key: "desktop.info.gcPreview",
                value,
                description,
                ..
            }) if value == "4.0 KB"
                && description
                    .contains("Would prune 1 workspaces, 2 snapshots, and 3 CAS blobs in 12 ms.")
                && description.contains("Nothing was deleted.")
        ));
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
        assert!(modal.changed_desktop_preferences().is_none());

        // The action row routes through Activate and never dirties the view.
        let action_index = modal
            .fields
            .iter()
            .position(|field| field.key() == "desktop.action.gcPreview")
            .unwrap();
        modal.selected = action_index;
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::Activate("desktop.action.gcPreview"))
        );
        assert_eq!(modal.dirty_count(), 0);

        // The preview row joins Retention section navigation.
        modal.select_section(SettingsSection::Retention);
        assert!(modal.section_indices().contains(&(modal.fields.len() - 1)));

        modal.set_gc_preview(GcPreviewResponse {
            errors: vec!["snapshot missing".to_string()],
            ..Default::default()
        });
        assert!(matches!(
            modal.fields.last(),
            Some(SettingField::Info { description, .. }) if description.contains("1 error(s)")
        ));
    }

    #[test]
    fn test_storage_breakdown_and_two_step_clean_arming() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        assert!(!modal.gc_confirm_armed);
        assert!(!modal.clean_confirm_armed);

        modal.set_storage_breakdown(StorageBreakdownResponse {
            total_hex_human: "2.40 GB".to_string(),
            total_build_cache_human: "13.00 GB".to_string(),
            disk_free_human: "222.00 GB".to_string(),
            build_caches: vec![hex_protocol::models::BuildCacheEntry {
                id: "target".to_string(),
                size_human: "13.00 GB".to_string(),
                git_tracked_files: 0,
                safe_to_clean: true,
                ..Default::default()
            }],
            ..Default::default()
        });
        assert!(modal
            .fields
            .iter()
            .any(|f| matches!(f, SettingField::Info { key: "desktop.info.storageBreakdown", value, .. } if value.contains("13.00 GB caches"))));

        modal.arm_gc_run(GcPreviewResponse {
            dry_run: true,
            total_reclaimed_human: "120.0 MB".to_string(),
            workspaces_deleted: 2,
            ..Default::default()
        });
        assert!(modal.gc_confirm_armed);

        modal.set_clean_preview(CleanArtifactsResponse {
            dry_run: true,
            targets_cleaned: vec!["target".to_string()],
            files_removed: 404_013,
            logical_reclaimed_human: "68.40 GB".to_string(),
            ..Default::default()
        });
        assert!(modal.clean_confirm_armed);

        // Switching sections resets destructive confirmations cleanly.
        modal.select_section(SettingsSection::Model);
        assert!(!modal.gc_confirm_armed);
        assert!(!modal.clean_confirm_armed);
    }

    #[test]
    fn test_skill_status_rows_toggle_and_dispatch_runtime_command() {
        let output = "Registered Skills (3):\n  • audit_code (gate: ALLOW, status: active)\n  • offline_pack (gate: ALLOW, status: disabled)\n  • quarantine_me (gate: QUARANTINE, status: quarantined)";
        let skills = parse_skills_output(output).unwrap();
        assert_eq!(skills[0].name, "audit_code");
        assert_eq!(skills[0].status.as_deref(), Some("active"));
        assert_eq!(skills[1].name, "offline_pack");
        assert_eq!(skills[1].status.as_deref(), Some("disabled"));

        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_skills_output(output);
        modal.select_section(SettingsSection::Skills);

        // Active skills render as enabled Skill rows; quarantined stays Info.
        let enabled_index = modal
            .fields
            .iter()
            .position(|field| matches!(field, SettingField::Skill { enabled: true, .. }))
            .unwrap();
        let disabled_index = modal
            .fields
            .iter()
            .position(|field| matches!(field, SettingField::Skill { enabled: false, .. }))
            .unwrap();
        assert!(matches!(
            modal.fields.get(disabled_index),
            Some(SettingField::Skill { name, .. }) if name == "offline_pack"
        ));
        let quarantined_index = modal
            .fields
            .iter()
            .position(|field| {
                matches!(field, SettingField::Info { label, .. } if label == "quarantine_me")
            })
            .unwrap();
        assert!(quarantined_index > disabled_index);

        // Enter without a draft is a no-op; a peek flip commits on Enter.
        modal.select_row(enabled_index);
        assert_eq!(modal.handle_key("enter"), None);
        assert!(modal.skill_drafts.is_empty());
        modal.handle_key("right");
        assert_eq!(modal.skill_drafts.get("audit_code"), Some(&false));
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::ToggleSkill("audit_code".to_string(), false))
        );
        assert!(modal.busy);
        // The draft survives dispatch so a failed toggle keeps the intent…
        assert_eq!(modal.skill_drafts.get("audit_code"), Some(&false));
        modal.fail_skill_toggle("/skill failed: ledger unavailable");
        assert!(!modal.busy);
        assert_eq!(modal.skill_drafts.get("audit_code"), Some(&false));
        // …and a successful apply clears it while the refresh runs.
        modal.apply_skill_toggle("audit_code", "Skill audit_code disabled.");
        assert!(modal.skill_drafts.is_empty());
        assert!(modal.busy);
        // The inventory refresh that chat.rs issues next clears the busy gate.
        modal.busy = false;

        // Disabled skills toggle the other way.
        modal.select_row(disabled_index);
        modal.handle_key("left");
        assert_eq!(modal.skill_drafts.get("offline_pack"), Some(&true));
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::ToggleSkill(
                "offline_pack".to_string(),
                true
            ))
        );

        // Skill toggles never leak into the config dirty diff.
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));

        // Refreshing the inventory rebuilds rows and preserves the selection.
        modal.set_skills_output(output);
        assert!(matches!(
            modal.fields.get(modal.selected),
            Some(SettingField::Skill { name, .. }) if name == "offline_pack"
        ));
    }

    #[test]
    fn test_visual_notification_preferences_save_locally() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        for key in [
            "desktop.notifications.approval_badges",
            "desktop.notifications.update_badges",
            "desktop.notifications.update_banners",
        ] {
            let index = modal
                .fields
                .iter()
                .position(|field| field.key() == key)
                .unwrap();
            assert_eq!(modal.fields[index].display(), "enabled");
            modal.select_row(index);
            assert_eq!(modal.fields[index].display(), "disabled");
        }

        assert_eq!(modal.desktop_dirty_count(), 3);
        assert_eq!(modal.dirty_count(), 3);
        assert!(modal.dirty_updates().as_object().unwrap().is_empty());
        let preferences = modal.changed_desktop_preferences().unwrap();
        assert!(!preferences.approval_badges);
        assert!(!preferences.update_badges);
        assert!(!preferences.update_banners);
    }

    #[test]
    fn test_update_channel_and_telemetry_preferences_save_locally() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());

        let channel = modal
            .fields
            .iter()
            .position(|field| field.key() == "desktop.updates.channel")
            .unwrap();
        assert_eq!(modal.fields[channel].display(), "stable");
        modal.select_row(channel);
        assert_eq!(modal.fields[channel].display(), "beta");

        let telemetry = modal
            .fields
            .iter()
            .position(|field| field.key() == "desktop.privacy.telemetry")
            .unwrap();
        assert_eq!(modal.fields[telemetry].display(), "disabled");
        modal.select_row(telemetry);
        assert_eq!(modal.fields[telemetry].display(), "enabled");

        assert_eq!(modal.desktop_dirty_count(), 2);
        assert!(modal.dirty_updates().as_object().unwrap().is_empty());
        let preferences = modal.changed_desktop_preferences().unwrap();
        assert_eq!(preferences.update_channel, "beta");
        assert!(preferences.telemetry_opt_in);
    }

    #[test]
    fn test_context_budget_preferences_save_locally() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        for (key, expected) in [
            ("desktop.context.warning", "70%"),
            ("desktop.context.critical", "90%"),
            ("desktop.context.limit", "128k"),
        ] {
            let index = modal
                .fields
                .iter()
                .position(|field| field.key() == key)
                .unwrap();
            assert_eq!(modal.fields[index].display(), expected);
            modal.select_row(index);
        }

        assert_eq!(modal.desktop_dirty_count(), 3);
        assert!(modal.dirty_updates().as_object().unwrap().is_empty());
        let preferences = modal.changed_desktop_preferences().unwrap();
        assert_eq!(preferences.context_warning_percent, 80);
        assert_eq!(preferences.context_critical_percent, 95);
        assert_eq!(preferences.context_limit_tokens, 200_000);
    }

    #[test]
    fn test_keybind_capture_clear_reset_and_conflict_validation() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let index = modal
            .fields
            .iter()
            .position(|field| field.key() == ShortcutId::CommandPalette.setting_key())
            .unwrap();
        let original = modal.fields[index].display();

        modal.select_row(index);
        assert_eq!(
            modal.capturing_keybind(),
            Some(ShortcutId::CommandPalette.setting_key())
        );
        modal.capture_keystroke("cmd");
        assert!(modal.capturing_keybind().is_some());
        modal.capture_keystroke("escape");
        assert!(modal.capturing_keybind().is_none());
        assert_eq!(modal.fields[index].display(), original);

        modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
        modal.capture_keystroke("cmd-alt-p");
        assert!(modal.capturing_keybind().is_none());
        assert_eq!(modal.dirty_count(), 1);
        assert_eq!(modal.validation_error(), None);
        let preferences = modal.changed_desktop_preferences().unwrap();
        assert_eq!(
            preferences.keybindings[ShortcutId::CommandPalette.id()],
            shortcuts::canonical_keystroke("cmd-alt-p").unwrap()
        );
        assert!(modal.dirty_updates().as_object().unwrap().is_empty());

        modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
        modal.capture_keystroke("secondary-c");
        assert!(modal.validation_error().unwrap().contains("Copy"));

        modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
        modal.capture_keystroke("backspace");
        let preferences = modal.changed_desktop_preferences().unwrap();
        assert_eq!(preferences.keybindings[ShortcutId::CommandPalette.id()], "");
        assert_eq!(modal.validation_error(), None);

        modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
        modal.capture_keystroke("secondary-r");
        assert!(modal.changed_desktop_preferences().is_none());
        assert_eq!(modal.fields[index].display(), original);
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_keybind_reset_removes_a_persisted_override() {
        let preferences = DesktopPreferences {
            keybindings: BTreeMap::from([(
                ShortcutId::CommandPalette.id().to_string(),
                "cmd-alt-p".to_string(),
            )]),
            ..DesktopPreferences::default()
        };
        let mut modal = SettingsModal::loading_with_preferences(preferences);
        modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
        modal.capture_keystroke("secondary-r");

        let preferences = modal.changed_desktop_preferences().unwrap();
        assert!(!preferences
            .keybindings
            .contains_key(ShortcutId::CommandPalette.id()));
        assert_eq!(modal.dirty_count(), 1);
    }

    #[test]
    fn test_explicitly_unbound_shortcut_stays_unbound_when_reloaded() {
        let preferences = DesktopPreferences {
            keybindings: BTreeMap::from([(
                ShortcutId::CommandPalette.id().to_string(),
                String::new(),
            )]),
            ..DesktopPreferences::default()
        };
        let mut modal = SettingsModal::loading_with_preferences(preferences);
        let palette_index = modal
            .fields
            .iter()
            .position(|field| field.key() == ShortcutId::CommandPalette.setting_key())
            .unwrap();
        assert!(matches!(
            &modal.fields[palette_index],
            SettingField::Keybind { value: None, .. }
        ));
        assert_eq!(modal.fields[palette_index].display(), "Unbound");
        assert_eq!(modal.desktop_dirty_count(), 0);

        modal.begin_keybind_capture(ShortcutId::NewChat.setting_key());
        modal.capture_keystroke("cmd-alt-p");
        let preferences = modal.changed_desktop_preferences().unwrap();
        assert_eq!(preferences.keybindings[ShortcutId::CommandPalette.id()], "");

        let modal = SettingsModal::loading_with_preferences(preferences);
        assert!(matches!(
            &modal.fields[palette_index],
            SettingField::Keybind { value: None, .. }
        ));
        assert_eq!(modal.desktop_dirty_count(), 0);
    }

    #[test]
    fn test_split_navigation_scopes_rows_to_the_active_section() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());

        assert_eq!(modal.active_section, SettingsSection::Appearance);
        assert_eq!(modal.active_group(), SettingsNavGroup::General);
        assert_eq!(modal.section_indices(), vec![16, 17, 18, 19]);
        modal.handle_key("down");
        assert_eq!(modal.selected, 17);

        modal.handle_key("pageup");
        assert_eq!(modal.active_group(), SettingsNavGroup::Shortcuts);
        assert_eq!(modal.active_section, SettingsSection::Keyboard);
        assert_eq!(modal.section_indices().first(), Some(&25));

        modal.handle_key("pageup");
        assert_eq!(modal.active_group(), SettingsNavGroup::Cloud);
        assert_eq!(modal.active_section, SettingsSection::Cloud);

        modal.select_group(SettingsNavGroup::Models);
        assert_eq!(modal.active_section, SettingsSection::Model);
        assert_eq!(modal.section_indices(), vec![0, 1, 2, 3, 4, 5, 6, 39]);
        modal.handle_key("down");
        assert_eq!(modal.selected, 1);

        modal.select_section(SettingsSection::Runtime);
        assert_eq!(modal.active_section, SettingsSection::Runtime);
        assert_eq!(modal.active_group(), SettingsNavGroup::Agent);
        assert_eq!(modal.section_indices(), vec![7]);
        assert_eq!(modal.selected, 7);

        modal.select_row(0);
        assert_eq!(modal.active_section, SettingsSection::Model);
        assert_eq!(modal.active_group(), SettingsNavGroup::Models);
        assert_eq!(modal.selected, 0);
    }

    #[test]
    fn test_max_turns_serializes_as_an_integer() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let max_turns_idx = modal
            .fields
            .iter()
            .position(|field| field.key() == "runtime.maxTurns")
            .unwrap();

        modal.select_row(max_turns_idx);
        modal.select_all_text();
        modal.push_char("120");
        modal.handle_key("enter");

        assert_eq!(modal.validation_error(), None);
        assert_eq!(
            modal.dirty_updates(),
            serde_json::json!({ "runtime": { "maxTurns": 120 } })
        );
        assert!(modal.dirty_updates()["runtime"]["maxTurns"].is_number());
    }

    #[test]
    fn test_invalid_max_turns_blocks_save() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let max_turns_idx = modal
            .fields
            .iter()
            .position(|field| field.key() == "runtime.maxTurns")
            .unwrap();

        modal.select_row(max_turns_idx);
        modal.select_all_text();
        modal.push_char("0");
        modal.handle_key("enter");
        modal.selected = modal.fields.len();

        assert!(modal.validation_error().unwrap().contains("1 and 1000"));
        assert_eq!(modal.handle_key("enter"), None);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    }

    #[test]
    fn test_text_editing_commit_and_cancel() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let provider_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "model.cloudProvider")
            .unwrap();
        modal.selected = provider_idx;

        modal.handle_key("enter"); // start editing (field prefilled)
        assert!(modal.editing);
        // Editing appends to the prefilled value; clear it first.
        for _ in 0..6 {
            modal.backspace();
        }
        modal.push_char("a");
        modal.push_char("n");
        modal.push_char("t");
        assert_eq!(modal.dirty_count(), 1);
        modal.handle_key("enter"); // commit
        assert!(!modal.editing);
        let updates = modal.dirty_updates();
        assert_eq!(updates["model"]["cloudProvider"], "ant");

        // Esc cancels the in-flight edit back to the pre-edit value.
        modal.handle_key("enter"); // start editing again
        modal.push_char("x");
        modal.cancel_edit();
        assert_eq!(modal.dirty_count(), 1); // only the committed edit remains
        assert_eq!(modal.fields[provider_idx].display(), "ant");
    }

    #[test]
    fn test_text_cursor_editing_and_grapheme_deletion() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        let provider_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "model.cloudProvider")
            .unwrap();
        modal.selected = provider_idx;
        modal.handle_key("enter");

        modal.handle_key("left");
        modal.handle_key("left");
        modal.push_char("x");
        assert_eq!(modal.fields[provider_idx].display(), "gemixni");
        modal.backspace();
        assert_eq!(modal.fields[provider_idx].display(), "gemini");
        modal.delete();
        assert_eq!(modal.fields[provider_idx].display(), "gemii");

        modal.handle_key("home");
        modal.push_char("a");
        modal.handle_key("end");
        modal.push_char("z");
        assert_eq!(modal.fields[provider_idx].display(), "agemiiz");
        modal.cancel_edit();
        assert_eq!(modal.fields[provider_idx].display(), "gemini");
        let SettingField::Text { cursor, .. } = &modal.fields[provider_idx] else {
            panic!("text field");
        };
        assert_eq!(*cursor, "gemini".len());

        let value = "e\u{301}👩\u{200d}💻x".to_string();
        modal.fields[provider_idx] = SettingField::Text {
            key: "model.cloudProvider",
            label: "Provider",
            cursor: value.len(),
            value,
            required: true,
        };
        modal.handle_key("enter");
        modal.handle_key("left");
        modal.push_char("!");
        assert_eq!(modal.fields[provider_idx].display(), "e\u{301}👩\u{200d}💻!x");
        modal.backspace();
        modal.handle_key("left");
        modal.delete();
        assert_eq!(modal.fields[provider_idx].display(), "e\u{301}x");
    }

    #[test]
    fn test_row_navigation_commits_text_and_preserves_choice_cycling() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.select_section(SettingsSection::Model);
        modal.handle_key("enter");
        modal.push_char("x");
        modal.handle_key("down");
        assert!(!modal.editing);
        assert_eq!(modal.selected, 1);
        assert_eq!(modal.fields[0].display(), "geminix");
        assert_eq!(modal.fields[1].display(), "gemini-3.8-flash");

        let effort_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "model.reasoningEffort")
            .unwrap();
        modal.selected = effort_idx;
        modal.handle_key("left");
        assert_eq!(modal.fields[effort_idx].display(), "none");
        modal.handle_key("right");
        assert_eq!(modal.fields[effort_idx].display(), "low");
    }

    #[test]
    fn test_search_ranks_matches_and_reveals_across_sections() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());

        modal.focus_search();
        modal.push_char("model.cloud");
        assert_eq!(modal.search_results(), vec![0, 1, 6]);
        assert_eq!(modal.selected, 0);

        modal.select_all_text();
        modal.push_char("Model ID");
        let results = modal.search_results();
        assert_eq!(&results[..2], &[1, 2], "the model fields rank first");
        // Per-backend default rows also describe a "model id".
        assert!(results[2..]
            .iter()
            .all(|index| modal.fields[*index].key().starts_with("desktop.harness.")));
        modal.handle_key("enter");
        assert!(!modal.searching);
        assert!(modal.search_query.is_empty());
        assert_eq!(modal.active_section, SettingsSection::Model);
        assert_eq!(modal.selected, 1);
        assert!(modal.editing);

        modal.focus_search();
        modal.push_char("learn");
        assert_eq!(modal.search_results(), vec![10]);
        assert_eq!(modal.selected, 10);
        modal.handle_key("enter");
        assert_eq!(modal.active_section, SettingsSection::Learning);
        assert_eq!(modal.selected, 10);
        assert!(!modal.editing);
        assert_eq!(modal.fields[10].display(), "off");
    }

    #[test]
    fn test_search_editing_and_empty_results_do_not_change_settings() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());

        modal.handle_key("/");
        assert!(modal.searching);
        modal.push_char("maxx");
        assert_eq!(modal.search_results(), Vec::<usize>::new());
        assert_eq!(modal.selected, modal.fields.len());
        modal.backspace();
        assert_eq!(modal.search_query, "max");
        assert_eq!(modal.search_results(), vec![7]);
        modal.handle_key("home");
        modal.handle_key("shift-right");
        assert_eq!(modal.selected_text().as_deref(), Some("m"));
        modal.push_char("M");
        assert_eq!(modal.search_query, "Max");
        assert_eq!(modal.search_results(), vec![7]);
        assert_eq!(modal.fields[7].display(), "90");

        modal.cancel_search();
        assert!(!modal.searching);
        assert!(modal.search_query.is_empty());
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_pending_setting_deep_link_is_applied_after_load() {
        let mut modal = SettingsModal::loading();
        assert!(modal.request_setting("runtime.maxTurns"));
        assert_eq!(modal.pending_setting.as_deref(), Some("runtime.maxTurns"));
        assert!(!modal.request_setting("runtime.unknown"));

        modal.apply_view(&sample_view());
        assert!(modal.pending_setting.is_none());
        assert_eq!(modal.active_section, SettingsSection::Runtime);
        assert_eq!(modal.selected, 7);
        assert!(modal.editing);
        assert_eq!(modal.fields[7].display(), "90");
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_desktop_settings_stay_out_of_acp_updates() {
        let preferences = DesktopPreferences {
            sidebar_collapsed: true,
            motion: MotionPreference::Reduced,
            theme: ThemePreset::Midnight,
            density: InterfaceDensity::Compact,
            ..DesktopPreferences::default()
        };
        let mut modal = SettingsModal::loading_with_preferences(preferences);
        assert_eq!(modal.selected, modal.fields.len());
        assert_eq!(modal.handle_key("enter"), None);
        assert_eq!(modal.dirty_count(), 0);
        for key in [
            "desktop.theme",
            "desktop.density",
            "desktop.motion",
            "desktop.sidebar",
        ] {
            let index = modal
                .fields
                .iter()
                .position(|field| field.key() == key)
                .unwrap();
            modal.select_row(index);
        }
        let changed = modal
            .changed_desktop_preferences()
            .expect("desktop changes");
        assert_eq!(changed.theme, ThemePreset::Mono);
        assert_eq!(changed.density, InterfaceDensity::Comfortable);
        assert_eq!(changed.motion, MotionPreference::Full);
        assert!(!changed.sidebar_collapsed);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
        assert_eq!(modal.desktop_dirty_count(), 4);

        modal.apply_view(&sample_view());
        assert_eq!(modal.fields[16].display(), "mono");
        assert_eq!(modal.fields[17].display(), "comfortable");
        assert_eq!(modal.fields[18].display(), "standard");
        assert_eq!(modal.fields[19].display(), "enabled");
        assert_eq!(modal.fields[20].display(), "full");
        assert_eq!(modal.fields[21].display(), "expanded");
        assert_eq!(modal.desktop_dirty_count(), 4);

        modal.desktop_preferences = changed;
        modal.apply_desktop_saved();
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert_eq!(modal.dirty_count(), 0);
    }

    #[test]
    fn test_save_row_requires_changes_and_is_last() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        assert_eq!(modal.selected, 16);
        // Navigate to the Save row (last index) with nothing changed.
        modal.selected = modal.fields.len();
        assert_eq!(modal.handle_key("enter"), None);

        // One committed change makes Save fire.
        let effort_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "model.reasoningEffort")
            .unwrap();
        modal.selected = effort_idx;
        assert!(modal.cycle_choice(1));
        modal.selected = modal.fields.len();
        assert_eq!(modal.handle_key("enter"), Some(SettingsAction::Save));
    }

    #[test]
    fn test_model_dropdown_selection_and_discard() {
        let mut modal = SettingsModal::loading();
        modal.apply_view(&sample_view());
        modal.set_model_catalog(vec![
            super::super::ModelEntry::new("claude-sonnet-4-6", "Claude Sonnet 4.6", "anthropic", false),
            super::super::ModelEntry::new("qwen3-coder:30b", "Qwen 3 Coder 30B", "ollama", true),
        ]);

        modal.toggle_dropdown("model.cloudModelId");
        assert_eq!(modal.open_dropdown.as_deref(), Some("model.cloudModelId"));

        modal.select_dropdown_option("model.cloudModelId", "claude-sonnet-4-6");
        assert!(modal.open_dropdown.is_none());
        assert_eq!(modal.dirty_count(), 1);
        assert_eq!(
            modal.dirty_updates(),
            serde_json::json!({ "model": { "cloudModelId": "claude-sonnet-4-6" } })
        );

        // Selecting __custom__ opens inline text editing for arbitrary model ids.
        modal.toggle_dropdown("model.localModelId");
        modal.select_dropdown_option("model.localModelId", "__custom__");
        assert!(modal.editing);
        assert!(modal.open_dropdown.is_none());

        // Discard restores both desktop and runtime fields.
        let theme_idx = modal
            .fields
            .iter()
            .position(|f| f.key() == "desktop.theme")
            .unwrap();
        modal.set_choice(theme_idx, "midnight".to_string());
        assert_eq!(modal.dirty_count(), 2);
        modal.discard();
        assert_eq!(modal.dirty_count(), 0);
        assert!(!modal.editing);
    }

    #[test]
    fn agent_nav_group_exposes_agents_section_and_local_settings() {
        let sections = SettingsNavGroup::Agent.sections();
        assert!(sections.contains(&SettingsSection::Agents));
        assert!(SettingsSection::Agents.is_local());
        assert!(SettingsNavGroup::Agent.has_local_settings());
        let modal = SettingsModal::loading();
        assert!(modal
            .fields
            .iter()
            .any(|field| field.key() == "desktop.action.agent.claude-native"));
        assert!(!modal
            .fields
            .iter()
            .any(|field| field.key() == "desktop.action.agent.claude-acp"));
    }

    #[test]
    fn configuration_doc_matches_section_and_descriptor_counts() {
        let doc_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/configuration.md");
        let doc = std::fs::read_to_string(&doc_path).expect("read docs/configuration.md");
        let expected_sections = format!("**{} sections**", SettingsSection::ALL.len());
        let expected_descriptors = format!("**{} setting descriptors**", SETTING_DESCRIPTORS.len());
        assert!(
            doc.contains(&expected_sections),
            "docs/configuration.md must document {expected_sections}"
        );
        assert!(
            doc.contains(&expected_descriptors),
            "docs/configuration.md must document {expected_descriptors}"
        );
        for section in SettingsSection::ALL {
            assert!(
                doc.to_lowercase().contains(&section.title().to_lowercase()),
                "docs/configuration.md missing settings section {:?}",
                section.title()
            );
        }
    }
}
