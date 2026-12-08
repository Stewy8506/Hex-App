//! Static section navigation and setting descriptor catalog for [`super::SettingsModal`].

use crate::shortcuts::ShortcutId;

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
    Capabilities,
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
    pub const ALL: [Self; 17] = [
        Self::Model,
        Self::Context,
        Self::Sessions,
        Self::Cloud,
        Self::Tools,
        Self::Skills,
        Self::Agents,
        Self::Providers,
        Self::Capabilities,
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
            Self::Capabilities => "Capabilities",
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
            Self::Capabilities => "See what the active harness supports.",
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
            Self::Capabilities => "capabilities",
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
                | Self::Capabilities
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
                SettingsSection::Capabilities,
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
            | SettingsSection::Providers
            | SettingsSection::Capabilities => Self::Models,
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

    pub(super) fn adjacent(self, delta: isize) -> Self {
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
pub(super) enum SettingKind {
    Text { required: bool },
    Number { min: u64, max: u64 },
    Choice { fallback: &'static [&'static str] },
    Toggle,
    Action,
    Info,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct SettingDescriptor {
    pub(super) section: SettingsSection,
    pub(crate) key: &'static str,
    pub(crate) label: &'static str,
    pub(super) description: &'static str,
    pub(super) kind: SettingKind,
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

pub(crate) const SETTING_DESCRIPTORS: [SettingDescriptor; 75] = [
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
            fallback: &["hermes", "midnight", "mono", "forest", "ember", "rose", "ocean", "dusk"],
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
        key: "desktop.appearance.monospace_code",
        label: "Monospace code",
        description: "Render code blocks and inline code in Fragment Mono. Turn off to use the interface sans font.",
        kind: SettingKind::Choice {
            fallback: &["enabled", "disabled"],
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

pub(super) fn setting_descriptor(key: &str) -> &'static SettingDescriptor {
    SETTING_DESCRIPTORS
        .iter()
        .find(|descriptor| descriptor.key == key)
        .expect("every setting field has a descriptor")
}
