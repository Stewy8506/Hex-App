//! UI components, overlays, and two-tier motion engine for HEX Desktop.
//!
//! Includes the root [`AppShell`], collapsible [`SidebarView`], [`MessageFeed`],
//! [`PromptComposer`], Markdown/diff/tool/reasoning renderers, [`motion`], and
//! [`modals`].

pub mod home;
pub mod composer;
pub mod diff_view;
pub mod feed;
pub mod find;
pub mod interaction;
pub mod markdown;
pub mod mermaid;
pub mod message;
pub mod modals;
pub mod model_pill;
pub mod motion;
pub mod notebooks;
pub mod payload;
pub mod pill;
pub mod planning;
pub mod reasoning;
pub mod right_sidebar;
pub mod selectable_text;
pub mod session_list;
pub mod shell;
pub mod sidebar;
pub mod tasks;
pub mod teams;
pub mod tex;
pub mod token_gauge;
pub mod tool_card;

pub use composer::{
    context_bar, context_label, glow_card, PromptComposer, SESSION_PLACEHOLDER,
};
pub use diff_view::{line_background, line_foreground, line_prefix, DiffView};
pub use feed::{
    ApprovalCard, ApprovalCardState, EmptyStateActions, EmptyStateContext, MessageFeed, MessageItem,
};
pub use message::{AssistantMessageView, UserMessageCard, WorkStep};
pub use modals::{
    render_modal_container, ActiveModal, ChangesInteraction, ChangesKey, ChangesModal,
    CheckpointsInteraction, CheckpointsKey, CheckpointsModal, CommandPaletteModal, ModelEntry,
    ModelPickerModal, PaletteAction, PaletteItem, ToolApprovalChoice, ToolApprovalModal,
    ToolApprovalResult,
};
pub use model_pill::{provider_dot_color, render_agent_brand_icon, ModelSelectorPill, SendButton};
pub use pill::{mockup_icon_button, mockup_pill, mockup_pill_chevron};
pub use planning::{
    is_planning_tool, render_todo_stack, render_todo_stack_collapsible, ClarificationHandlers,
    ClarifyCard, ClarifyOutcome, PlanAction, PlanActionHandler, PlanArtifactCard, PlanningState,
};
pub use reasoning::{format_reasoning_elapsed, ThinkingDisclosure};
pub use right_sidebar::{
    RightSidebarData, RightSidebarHandlers, RightSidebarSection, RightSidebarView,
    RIGHT_SIDEBAR_BREAKPOINT_WIDTH, RIGHT_SIDEBAR_MAX_WIDTH, RIGHT_SIDEBAR_MIN_WIDTH,
    RIGHT_SIDEBAR_WIDTH,
};
pub use selectable_text::{
    copy_image_bytes_to_clipboard, copy_image_file_to_clipboard, SelectableText,
    TextSelectionGlobal,
};
pub use session_list::{
    classify_session_date, format_relative_time, SessionGroupCategory, SessionItem,
    SessionListView,
};
pub use shell::AppShell;
pub use sidebar::{ProviderState, ProviderStatus, SidebarView};
pub use token_gauge::{
    format_token_number, render_ascii_progress_bar, GaugeThreshold, TokenGaugeWidget,
};
pub use tool_card::{tool_icon, ToolCallCard, ToolStatus};

/// Renders a bundled stroke SVG icon at the given pixel size, defaulting to the
/// canonical muted token (`DEFAULT_ICON_TINT`, matching `mockup_text_muted`).
/// Callers may override via `.text_color(...)` or use [`icon_svg_themed`].
pub fn icon_svg(name: &str, size: f32) -> gpui::Svg {
    use gpui::{px, svg, Styled};
    // GPUI only paints an SVG when the style has a text color (it maps to
    // `stroke="currentColor"` in the mockups).
    svg()
        .path(format!("icons/{name}.svg"))
        .w(px(size))
        .h(px(size))
        .flex_none()
        .text_color(crate::theme::DEFAULT_ICON_TINT)
}

/// Renders a bundled stroke SVG icon tinted with the active theme's `mockup_text_muted`.
pub fn icon_svg_themed(
    name: &str,
    size: f32,
    theme: &crate::theme::HermesTheme,
) -> gpui::Svg {
    use gpui::Styled;
    icon_svg(name, size).text_color(theme.mockup_text_muted)
}

/// Renders a bundled monochrome brand SVG from `assets/brands/{name}.svg`,
/// tinted via `text_color` on the returned `Svg` element.
pub fn brand_icon_svg(name: &str, size: f32) -> gpui::Svg {
    use gpui::{px, svg, Styled};
    svg()
        .path(format!("brands/{name}.svg"))
        .w(px(size))
        .h(px(size))
        .flex_none()
        .text_color(crate::theme::DEFAULT_ICON_TINT)
}

/// Renders a bundled monochrome brand SVG tinted with the active theme's `mockup_text_muted`.
pub fn brand_icon_svg_themed(
    name: &str,
    size: f32,
    theme: &crate::theme::HermesTheme,
) -> gpui::Svg {
    use gpui::Styled;
    brand_icon_svg(name, size).text_color(theme.mockup_text_muted)
}
