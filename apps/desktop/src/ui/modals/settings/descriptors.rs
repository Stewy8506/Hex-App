//! Static section navigation and setting descriptor catalog for [`super::SettingsModal`].

use crate::shortcuts::ShortcutId;

/// One titled card on a settings page. Every setting belongs to exactly one
/// card, and every card to exactly one [`SettingsPage`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsSection {
    Interface,
    Updates,
    Privacy,
    Theme,
    TextLayout,
    Model,
    Reasoning,
    Context,
    Keyboard,
    InApp,
    Notifications,
    Agents,
    AgentDefaults,
    Capabilities,
    Providers,
    Extensions,
    Tools,
    Skills,
    Runtime,
    WebSearch,
    Sessions,
    Retention,
    Storage,
    Cleanup,
    DangerZone,
    Cloud,
    About,
}

impl SettingsSection {
    pub const ALL: [Self; 27] = [
        Self::Interface,
        Self::Updates,
        Self::Privacy,
        Self::Theme,
        Self::TextLayout,
        Self::Model,
        Self::Reasoning,
        Self::Context,
        Self::Keyboard,
        Self::InApp,
        Self::Notifications,
        Self::Agents,
        Self::AgentDefaults,
        Self::Capabilities,
        Self::Providers,
        Self::Extensions,
        Self::Tools,
        Self::Skills,
        Self::Runtime,
        Self::WebSearch,
        Self::Sessions,
        Self::Retention,
        Self::Storage,
        Self::Cleanup,
        Self::DangerZone,
        Self::Cloud,
        Self::About,
    ];

    /// Card heading.
    pub fn title(self) -> &'static str {
        match self {
            Self::Interface => "Interface",
            Self::Updates => "Updates",
            Self::Privacy => "Privacy",
            Self::Theme => "Theme",
            Self::TextLayout => "Text & layout",
            Self::Model => "Default model",
            Self::Reasoning => "Reasoning",
            Self::Context => "Context window",
            Self::Keyboard => "Shortcuts",
            Self::InApp => "In-app",
            Self::Notifications => "Webhooks",
            Self::Agents => "Backends",
            Self::AgentDefaults => "Defaults per agent",
            Self::Capabilities => "Capabilities",
            Self::Providers => "Connections",
            Self::Extensions => "Extensions",
            Self::Tools => "Tool approvals",
            Self::Skills => "Skills",
            Self::Runtime => "Runs",
            Self::WebSearch => "Web",
            Self::Sessions => "Sessions",
            Self::Retention => "Retention",
            Self::Storage => "Storage",
            Self::Cleanup => "Cleanup",
            Self::DangerZone => "Danger zone",
            Self::Cloud => "Account",
            Self::About => "HEX Desktop",
        }
    }

    /// Short note shown beside the card heading.
    pub fn description(self) -> &'static str {
        match self {
            Self::Theme => "Applies instantly on this device",
            Self::Context => "When the context gauge warns",
            Self::Keyboard => "Click a shortcut to record a new one",
            Self::Notifications => "Telegram or Discord channels from your HEX config",
            Self::AgentDefaults => "Model and mode new chats start with",
            Self::Capabilities => "What the active agent supports",
            Self::Providers => "Keys are write-only and stay on this device",
            Self::Tools => "Live policy from the runtime",
            Self::Retention => "A workspace config overrides these values",
            Self::DangerZone => "These delete data",
            _ => "",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Interface => "interface",
            Self::Updates => "updates",
            Self::Privacy => "privacy",
            Self::Theme => "theme",
            Self::TextLayout => "text_layout",
            Self::Model => "models",
            Self::Reasoning => "reasoning",
            Self::Context => "context",
            Self::Keyboard => "keyboard",
            Self::InApp => "in_app",
            Self::Notifications => "notifications",
            Self::Agents => "agents",
            Self::AgentDefaults => "agent_defaults",
            Self::Capabilities => "capabilities",
            Self::Providers => "providers",
            Self::Extensions => "extensions",
            Self::Tools => "tools",
            Self::Skills => "skills",
            Self::Runtime => "runtime",
            Self::WebSearch => "web_search",
            Self::Sessions => "sessions",
            Self::Retention => "retention",
            Self::Storage => "storage",
            Self::Cleanup => "cleanup",
            Self::DangerZone => "danger_zone",
            Self::Cloud => "cloud",
            Self::About => "about",
        }
    }

    /// Cards whose settings live on this device and show while the runtime is offline.
    pub fn is_local(self) -> bool {
        matches!(
            self,
            Self::Interface
                | Self::Updates
                | Self::Privacy
                | Self::Theme
                | Self::TextLayout
                | Self::Context
                | Self::Keyboard
                | Self::InApp
                | Self::Agents
                | Self::AgentDefaults
                | Self::Capabilities
                | Self::About
        )
    }

    pub const fn page(self) -> SettingsPage {
        SettingsPage::from_section(self)
    }

    /// Kept for callers that think in terms of the old navigation groups.
    pub const fn group(self) -> SettingsPage {
        self.page()
    }
}

/// Heading a page sits under in the settings navigation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsNavHeading {
    Agents,
    Data,
    Connections,
}

impl SettingsNavHeading {
    pub const fn title(self) -> &'static str {
        match self {
            Self::Agents => "Agents",
            Self::Data => "Data",
            Self::Connections => "Connections",
        }
    }
}

/// One page of the settings panel: a navigation entry whose cards scroll as
/// one column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsPage {
    General,
    Appearance,
    Models,
    Keybindings,
    Notifications,
    Agents,
    Providers,
    Tools,
    Behaviour,
    Sessions,
    Maintenance,
    Cloud,
    About,
}

/// Old name for [`SettingsPage`].
pub type SettingsNavGroup = SettingsPage;

impl SettingsPage {
    pub const ALL: [Self; 13] = [
        Self::General,
        Self::Appearance,
        Self::Models,
        Self::Keybindings,
        Self::Notifications,
        Self::Agents,
        Self::Providers,
        Self::Tools,
        Self::Behaviour,
        Self::Sessions,
        Self::Maintenance,
        Self::Cloud,
        Self::About,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::General => "general",
            Self::Appearance => "appearance",
            Self::Models => "models",
            Self::Keybindings => "keybindings",
            Self::Notifications => "notifications",
            Self::Agents => "agents",
            Self::Providers => "providers",
            Self::Tools => "tools",
            Self::Behaviour => "behaviour",
            Self::Sessions => "sessions",
            Self::Maintenance => "maintenance",
            Self::Cloud => "cloud",
            Self::About => "about",
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Appearance => "Appearance",
            Self::Models => "Models",
            Self::Keybindings => "Keybindings",
            Self::Notifications => "Notifications",
            Self::Agents => "Agents",
            Self::Providers => "Providers",
            Self::Tools => "Tools & skills",
            Self::Behaviour => "Behaviour",
            Self::Sessions => "Sessions",
            Self::Maintenance => "Maintenance",
            Self::Cloud => "HEX Cloud",
            Self::About => "About",
        }
    }

    /// Icon name from the shared icon set.
    pub const fn icon(self) -> &'static str {
        match self {
            Self::General => "sliders",
            Self::Appearance => "palette",
            Self::Models => "sparkles",
            Self::Keybindings => "keyboard",
            Self::Notifications => "bell",
            Self::Agents => "bot",
            Self::Providers => "key",
            Self::Tools => "wrench",
            Self::Behaviour => "workflow",
            Self::Sessions => "chat",
            Self::Maintenance => "trash",
            Self::Cloud => "cloud",
            Self::About => "info",
        }
    }

    /// The heading this page is listed under; `None` for the top-level pages.
    pub const fn heading(self) -> Option<SettingsNavHeading> {
        match self {
            Self::Agents | Self::Providers | Self::Tools | Self::Behaviour => {
                Some(SettingsNavHeading::Agents)
            }
            Self::Sessions | Self::Maintenance => Some(SettingsNavHeading::Data),
            Self::Cloud => Some(SettingsNavHeading::Connections),
            _ => None,
        }
    }

    /// Kept as a one-line summary for search results and tooltips.
    pub const fn description(self) -> &'static str {
        match self {
            Self::General => "Sidebar, motion, updates, and privacy.",
            Self::Appearance => "Theme, text size, and density.",
            Self::Models => "Default model, reasoning, and context window.",
            Self::Keybindings => "Keyboard shortcuts across the workspace.",
            Self::Notifications => "Badges, banners, and webhooks.",
            Self::Agents => "Installed agent backends and their defaults.",
            Self::Providers => "API keys and endpoints.",
            Self::Tools => "Tool approvals, skills, and extensions.",
            Self::Behaviour => "Run limits, learning, and web search.",
            Self::Sessions => "Saved sessions and how long data is kept.",
            Self::Maintenance => "Disk usage and cleanup.",
            Self::Cloud => "HEX Cloud sign-in and enrolled devices.",
            Self::About => "Version and local paths.",
        }
    }

    /// Cards on this page, top to bottom.
    pub const fn sections(self) -> &'static [SettingsSection] {
        match self {
            Self::General => &[
                SettingsSection::Interface,
                SettingsSection::Updates,
                SettingsSection::Privacy,
            ],
            Self::Appearance => &[SettingsSection::Theme, SettingsSection::TextLayout],
            Self::Models => &[
                SettingsSection::Model,
                SettingsSection::Reasoning,
                SettingsSection::Context,
            ],
            Self::Keybindings => &[SettingsSection::Keyboard],
            Self::Notifications => &[SettingsSection::InApp, SettingsSection::Notifications],
            Self::Agents => &[
                SettingsSection::Agents,
                SettingsSection::AgentDefaults,
                SettingsSection::Capabilities,
            ],
            Self::Providers => &[SettingsSection::Providers],
            Self::Tools => &[
                SettingsSection::Extensions,
                SettingsSection::Tools,
                SettingsSection::Skills,
            ],
            Self::Behaviour => &[SettingsSection::Runtime, SettingsSection::WebSearch],
            Self::Sessions => &[SettingsSection::Sessions, SettingsSection::Retention],
            Self::Maintenance => &[
                SettingsSection::Storage,
                SettingsSection::Cleanup,
                SettingsSection::DangerZone,
            ],
            Self::Cloud => &[SettingsSection::Cloud],
            Self::About => &[SettingsSection::About],
        }
    }

    pub const fn default_section(self) -> SettingsSection {
        self.sections()[0]
    }

    pub const fn from_section(section: SettingsSection) -> Self {
        match section {
            SettingsSection::Interface | SettingsSection::Updates | SettingsSection::Privacy => {
                Self::General
            }
            SettingsSection::Theme | SettingsSection::TextLayout => Self::Appearance,
            SettingsSection::Model | SettingsSection::Reasoning | SettingsSection::Context => {
                Self::Models
            }
            SettingsSection::Keyboard => Self::Keybindings,
            SettingsSection::InApp | SettingsSection::Notifications => Self::Notifications,
            SettingsSection::Agents
            | SettingsSection::AgentDefaults
            | SettingsSection::Capabilities => Self::Agents,
            SettingsSection::Providers => Self::Providers,
            SettingsSection::Extensions | SettingsSection::Tools | SettingsSection::Skills => {
                Self::Tools
            }
            SettingsSection::Runtime | SettingsSection::WebSearch => Self::Behaviour,
            SettingsSection::Sessions | SettingsSection::Retention => Self::Sessions,
            SettingsSection::Storage | SettingsSection::Cleanup | SettingsSection::DangerZone => {
                Self::Maintenance
            }
            SettingsSection::Cloud => Self::Cloud,
            SettingsSection::About => Self::About,
        }
    }

    /// Pages that keep working while the runtime is offline.
    pub const fn has_local_settings(self) -> bool {
        matches!(
            self,
            Self::General
                | Self::Appearance
                | Self::Models
                | Self::Keybindings
                | Self::Notifications
                | Self::Agents
                | Self::Sessions
                | Self::Maintenance
                | Self::About
        )
    }

    pub(super) fn adjacent(self, delta: isize) -> Self {
        let current = Self::ALL.iter().position(|page| *page == self).unwrap_or(0) as isize;
        Self::ALL[(current + delta).rem_euclid(Self::ALL.len() as isize) as usize]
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
    section: SettingsSection,
    key: &'static str,
    label: &'static str,
    description: &'static str,
) -> SettingDescriptor {
    SettingDescriptor {
        section,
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
        section: SettingsSection::Reasoning,
        key: "model.reasoningEffort",
        label: "Reasoning effort",
        description: "How much reasoning the model should use.",
        kind: SettingKind::Choice {
            fallback: &["none", "minimal", "low", "medium", "high", "xhigh", "max"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Reasoning,
        key: "model.profile",
        label: "Execution profile",
        description: "Where HEX runs tools and model requests.",
        kind: SettingKind::Choice {
            fallback: &["cloud", "local", "offline", "hybrid", "antigravity_hybrid"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Reasoning,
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
        section: SettingsSection::Runtime,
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
        section: SettingsSection::Theme,
        key: "desktop.theme",
        label: "Theme",
        description: "Base color palette applied to this desktop app (overridden while Follow agent palette is active).",
        kind: SettingKind::Choice {
            fallback: &["hermes", "midnight", "mono", "forest", "ember", "rose", "ocean", "dusk"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::TextLayout,
        key: "desktop.density",
        label: "Interface density",
        description: "Spacing used by navigation, messages, and controls.",
        kind: SettingKind::Choice {
            fallback: &["comfortable", "compact"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::TextLayout,
        key: "desktop.text_size",
        label: "Text size",
        description: "Interface text scaling across navigation, chat, and controls.",
        kind: SettingKind::Choice {
            fallback: &["standard", "large", "extra_large"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::TextLayout,
        key: "desktop.appearance.monospace_code",
        label: "Monospace code",
        description: "Render code blocks and inline code in Fragment Mono. Turn off to use the interface sans font.",
        kind: SettingKind::Choice {
            fallback: &["enabled", "disabled"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Theme,
        key: "desktop.follow_agent_palette",
        label: "Follow agent palette",
        description: "Apply the active coding agent's signature palette (Claude warm obsidian, Codex emerald accent). Turn off to enforce the Theme preset everywhere.",
        kind: SettingKind::Choice {
            fallback: &["enabled", "disabled"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Interface,
        key: "desktop.motion",
        label: "Motion",
        description: "Animation policy for spatial transitions and ambient effects.",
        kind: SettingKind::Choice {
            fallback: &["system", "reduced", "full"],
        },
    },
    SettingDescriptor {
        section: SettingsSection::Interface,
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
        SettingsSection::InApp,
        "desktop.notifications.approval_badges",
        "Approval badges",
        "Show pending approval counts on the header bell and in the sidebar.",
    ),
    notification_setting(
        SettingsSection::InApp,
        "desktop.notifications.update_badges",
        "Update badges",
        "Include available updates in the header notification badge.",
    ),
    notification_setting(
        SettingsSection::InApp,
        "desktop.notifications.update_banners",
        "Update banners",
        "Show optional update banners above the conversation. Required updates stay visible.",
    ),
    SettingDescriptor {
        section: SettingsSection::Updates,
        key: "desktop.updates.channel",
        label: "Update channel",
        description: "Check the stable, beta, or nightly signed release channel.",
        kind: SettingKind::Choice {
            fallback: &["stable", "beta", "nightly"],
        },
    },
    notification_setting(
        SettingsSection::Privacy,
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
        section: SettingsSection::Storage,
        key: "desktop.action.storageScan",
        label: "Inspect disk & build caches",
        description: "Measure .hex/data storage, free disk space, and git-untracked build caches (such as target/).",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Cleanup,
        key: "desktop.action.gcPreview",
        label: "Preview cleanup sweep",
        description: "Run a read-only dry-run sweep that reports what a retention cleanup would reclaim. Nothing is deleted.",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::DangerZone,
        key: "desktop.action.gcRun",
        label: "Run HEX retention cleanup",
        description: "Prune expired task workspaces, CoW snapshots, and unreferenced CAS blobs now (two-step confirm).",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::DangerZone,
        key: "desktop.action.cleanArtifacts",
        label: "Clean project build caches",
        description: "Dry-run then safely remove git-untracked derived build caches (such as Cargo target/).",
        kind: SettingKind::Action,
    },
    SettingDescriptor {
        section: SettingsSection::Storage,
        key: "desktop.info.storageBreakdown",
        label: "Storage & cache inventory",
        description: "Disk usage across .hex/data and derived project build caches.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Cleanup,
        key: "desktop.info.gcPreview",
        label: "Cleanup preview",
        description: "Last retention sweep report for this runtime's data directory.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::DangerZone,
        key: "desktop.info.cleanArtifacts",
        label: "Build cache cleanup",
        description: "Dry-run inspection or cleanup report for derived project build caches.",
        kind: SettingKind::Info,
    },
    SettingDescriptor {
        section: SettingsSection::Extensions,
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
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.gemini.model",
        label: "Gemini CLI — default model",
        description: "Model id passed to Gemini CLI for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.gemini.mode",
        label: "Gemini CLI — default mode",
        description: "Mode or approval policy passed to Gemini CLI for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.kiro.model",
        label: "Kiro — default model",
        description: "Model id passed to Kiro for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.kiro.mode",
        label: "Kiro — default mode",
        description: "Mode or approval policy passed to Kiro for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.opencode.model",
        label: "OpenCode — default model",
        description: "Model id passed to OpenCode for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.opencode.mode",
        label: "OpenCode — default mode",
        description: "Mode or approval policy passed to OpenCode for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.uvx-agent.model",
        label: "Python ACP agent (uvx) — default model",
        description: "Model id passed to Python ACP agent (uvx) for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.uvx-agent.mode",
        label: "Python ACP agent (uvx) — default mode",
        description: "Mode or approval policy passed to Python ACP agent (uvx) for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.codex.model",
        label: "Codex — default model",
        description: "Model id passed to Codex for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.codex.mode",
        label: "Codex — default mode",
        description: "Mode or approval policy passed to Codex for new sessions; empty uses the agent's own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
        key: "desktop.harness.claude-native.model",
        label: "Claude Code — default model",
        description: "Model id passed to Claude Code for new sessions; empty uses its own default.",
        kind: SettingKind::Text { required: false },
    },
    SettingDescriptor {
        section: SettingsSection::AgentDefaults,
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
