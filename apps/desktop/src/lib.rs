#![recursion_limit = "1024"]
//! HEX Desktop (`hex-desktop`): native GPU-accelerated desktop cockpit for HEX Agent.
//!
//! Built on Zed's GPUI (`0.2.2`) and `hex-protocol`, this crate provides:
//! - [`acp_bridge`]: Async JSON-RPC 2.0 ACP transport, event coalescing, and reconnect recovery.
//! - [`chat`]: Root [`ChatView`] entity, multiline input handling, and application boot (`init_app`, `open_chat_window`).
//! - [`preferences`]: Atomic local `preferences.json` persistence (`DesktopPreferences`).
//! - [`shortcuts`] & [`menu`]: Customizable global keybindings and native macOS application menus.
//! - [`theme`], [`fonts`], [`window`], & [`platform`]: Design tokens, embedded TTF fonts, window bounds, and OS drag integration.
//! - [`ui`]: Modular views, Markdown/diff/tool cards, two-tier spring [`ui::motion`] engine, and [`ui::modals`] overlays.

pub mod acp_bridge;
pub mod assets;
pub mod browser_host;
pub mod chat;
pub mod diagnostics;
pub mod drafts;
pub mod fonts;
pub mod git_checkpoints;
pub mod git_review;
pub mod harness;
pub mod menu;
pub mod model_cache;
pub mod platform;
pub mod preferences;
pub mod prompt_queue;
pub mod review;
pub mod session_fork;
pub mod shortcuts;
pub mod syntax_highlight;
pub mod terminal;
pub mod theme;
pub mod turn_recovery;
pub mod ui;
pub mod window;
pub mod workbench;
pub mod workspace_files;

pub use acp_bridge::{AcpBridge, AcpEvent};
pub use chat::{init_app, open_chat_window, open_chat_window_with_notice, ChatView};
pub use harness::{HarnessRegistry, HexAdapter};
pub use menu::{application_menus, init_menus};
pub use shortcuts::{desktop_keybindings, init_shortcuts};

pub use theme::{
    contrast_ratio, relative_luminance, BorderTokens, ElevationTokens, HermesTheme, IconSizeTokens,
    InterfaceDensity, MockupTypeScale, SpaceTokens, ThemePreset, TypographyTokens,
};
pub use ui::feed::{ApprovalCard, ApprovalCardState};
pub use ui::{
    classify_session_date, format_reasoning_elapsed, format_relative_time, format_token_number,
    line_background, line_foreground, line_prefix, provider_dot_color, render_ascii_progress_bar,
    render_modal_container, ActiveModal, AppShell, AssistantMessageView, CommandPaletteModal,
    DiffView, GaugeThreshold, MessageFeed, MessageItem, ModelEntry, ModelPickerModal,
    ModelSelectorPill, PaletteAction, PaletteItem, PromptComposer, ProviderState, ProviderStatus,
    SendButton, SessionGroupCategory, SessionItem, SessionListView, SidebarView,
    ThinkingDisclosure, TokenGaugeWidget, ToolApprovalChoice, ToolApprovalModal,
    ToolApprovalResult, ToolCallCard, ToolStatus, UserMessageCard,
};
pub use window::WindowConfig;

pub mod git_worktrees;
