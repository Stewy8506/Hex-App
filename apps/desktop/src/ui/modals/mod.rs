//! Modal dialogs and overlay views for HEX Desktop.
//!
//! Provides elevated overlay cards with a spring-animated backdrop scrim and
//! shared press feedback (`modal_press`, `render_modal_container`):
//! - Tool Approval (`approval.rs`): 3-way radio selection and 15-minute lease toggle.
//! - Command Palette (`palette.rs`): Fuzzy search across actions, settings, and sessions.
//! - Model Picker (`model_picker.rs`): Provider-grouped live model catalog.
//! - Account (`account.rs`): Cloud sign-in, registration, and device revocation.
//! - Session Actions & Search (`session_actions.rs`): Rename, pin, archive, delete, and search.
//! - Settings (`settings/`): 16-section runtime, tool/skill/provider, and local preference editor.
//! - Shared Input & Buttons (`text_input.rs`): Grapheme-aware modal input and button helpers.
//! - About (`render_about`): Application identity and version dialog.

pub mod account;
pub mod agent_picker;
pub mod approval;
pub mod branch_picker;
pub mod changes;
pub mod checkpoints;
pub mod create_project;
pub mod extensions;
pub mod model_picker;
pub mod palette;
pub mod processes;
pub mod project_picker;
pub mod quick_ask;
pub mod session_actions;
pub mod settings;
pub mod text_input;
pub mod worktrees;

pub use account::{AccountAction, AccountHandler, AccountInteraction, AccountModal, AccountMode};
pub use agent_picker::{
    AgentPickerHandler, AgentPickerInteraction, AgentPickerModal, AgentPickerRow,
};
pub use approval::{ToolApprovalChoice, ToolApprovalModal, ToolApprovalResult};
pub use branch_picker::{BranchAction, BranchActionHandler, BranchPickerModal};
pub use changes::{ChangesHandler, ChangesInteraction, ChangesKey, ChangesModal};
pub use checkpoints::{
    CheckpointsHandler, CheckpointsInteraction, CheckpointsKey, CheckpointsModal,
};
pub use create_project::{CreateProjectAction, CreateProjectActionHandler, CreateProjectModal};
pub use extensions::{
    ExtensionsHandler, ExtensionsInteraction, ExtensionsModal, ExtensionsTab, EXTENSIONS_CARD_WIDTH,
};
pub use model_picker::{
    ModelEntry, ModelPickerActions, ModelPickerModal, ModelRetryHandler, ModelSelectHandler,
};
pub use palette::{CommandPaletteModal, PaletteAction, PaletteItem};
pub use processes::{
    ProcessEntry, ProcessState, ProcessesHandler, ProcessesInteraction, ProcessesKey,
    ProcessesModal,
};
pub use project_picker::{
    ProjectAction, ProjectActionHandler, ProjectPickerModal, ProjectPickerRow, PROJECT_PICKER_WIDTH,
};
pub use quick_ask::{
    QuickAskAnswer, QuickAskHandler, QuickAskInteraction, QuickAskKey, QuickAskModal, QuickAskPhase,
};
pub use session_actions::{
    SessionActionHandler, SessionActionInteraction, SessionActionModal, SessionActionOutcome,
    SessionSearchModal,
};
pub use settings::{
    SettingsAction, SettingsHandler, SettingsInteraction, SettingsModal, SettingsNavGroup,
    SettingsPage, SettingsSection,
};
pub use worktrees::{WorktreesHandler, WorktreesInteraction, WorktreesKey, WorktreesModal};

use crate::theme::HermesTheme;
use crate::ui::motion::{MotionSystem, SpringKey, SNAPPY};
use gpui::prelude::FluentBuilder;
use gpui::*;

/// Active modal state within the application cockpit.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum ActiveModal {
    /// No modal currently displayed.
    #[default]
    None,
    /// Privileged tool approval request dialog.
    Approval(ToolApprovalModal),
    /// Global command palette (Cmd+K).
    Palette(CommandPaletteModal),
    /// Git branch switcher & creator opened from the Home dock.
    BranchPicker(BranchPickerModal),
    /// Working-tree review and in-app commit surface.
    Changes(ChangesModal),
    /// Spotlight-style quick ask overlay answered by a throwaway session.
    QuickAsk(QuickAskModal),
    /// Background process supervisor: list, tail, and stop runtime PTY sessions.
    Processes(ProcessesModal),
    /// Workspace checkpoint browser and restore surface.
    Checkpoints(CheckpointsModal),
    /// Git worktree manager for parallel agent sessions.
    Worktrees(WorktreesModal),
    /// Model selector dialog.
    ModelPicker(ModelPickerModal),
    /// Native extension discovery and lifecycle manager.
    Extensions(ExtensionsModal),
    /// Cloud account sign in / device management.
    Account(AccountModal),
    /// Per-session actions (rename / pin / archive / delete).
    SessionAction(SessionActionModal),
    /// Live chat search over the session list.
    SessionSearch(SessionSearchModal),
    /// Editable settings backed by ACP config/get + config/set (DX3).
    Settings(SettingsModal),
    /// Application identity and version information.
    About,
    /// Agent / harness switcher modal.
    AgentPicker(AgentPickerModal),
    /// Project switcher popover opened from the Home dock and sidebar.
    ProjectPicker(ProjectPickerModal),
    /// Create-project form (name + source folder) opened from the picker.
    CreateProject(CreateProjectModal),
    /// Confirmation before closing a tab/window or quitting while a turn runs.
    ConfirmClose(CloseConfirmModal),
    /// Searchable keyboard shortcuts cheat sheet (`Cmd+/`).
    Shortcuts(ShortcutsModal),
}

/// Searchable keyboard shortcuts reference sheet (`Cmd+/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutsModal {
    pub query: String,
    pub rows: Vec<crate::shortcuts::ShortcutHelpRow>,
}

impl ShortcutsModal {
    pub fn new(rows: Vec<crate::shortcuts::ShortcutHelpRow>) -> Self {
        Self {
            query: String::new(),
            rows,
        }
    }

    pub fn push_char(&mut self, text: &str) {
        self.query.push_str(text);
    }

    pub fn backspace(&mut self) {
        self.query.pop();
    }

    pub fn filtered_rows(&self) -> Vec<&crate::shortcuts::ShortcutHelpRow> {
        let needle = self.query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return self.rows.iter().collect();
        }
        self.rows
            .iter()
            .filter(|row| {
                row.label.to_ascii_lowercase().contains(&needle)
                    || row.category.to_ascii_lowercase().contains(&needle)
                    || row.keys.to_ascii_lowercase().contains(&needle)
            })
            .collect()
    }
}

/// Target action guarded by [`CloseConfirmModal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloseConfirmTarget {
    /// Close the tab at the given index.
    CloseTab(usize),
    /// Close the active window.
    CloseWindow,
    /// Quit the application.
    Quit,
}

/// Confirmation state shown before dropping running turns or pending approvals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloseConfirmModal {
    pub target: CloseConfirmTarget,
    pub running_count: usize,
    pub pending_approvals: usize,
    /// 0 = Cancel ("Keep Running"), 1 = Stop & Proceed.
    pub selected: usize,
}

impl CloseConfirmModal {
    pub fn new(target: CloseConfirmTarget, running_count: usize, pending_approvals: usize) -> Self {
        Self {
            target,
            running_count,
            pending_approvals,
            selected: 0,
        }
    }

    pub fn title(&self) -> &'static str {
        match self.target {
            CloseConfirmTarget::CloseTab(_) => "Stop active turn and close tab?",
            CloseConfirmTarget::CloseWindow => "Stop active work and close window?",
            CloseConfirmTarget::Quit => "Stop active work and quit HEX?",
        }
    }

    pub fn proceed_label(&self) -> &'static str {
        match self.target {
            CloseConfirmTarget::CloseTab(_) => "Stop & Close Tab",
            CloseConfirmTarget::CloseWindow => "Stop & Close Window",
            CloseConfirmTarget::Quit => "Stop & Quit",
        }
    }
}

impl ActiveModal {
    /// Returns true if any modal is currently active/open.
    pub fn is_open(&self) -> bool {
        !matches!(self, ActiveModal::None)
    }

    pub fn same_instance(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Approval(current), Self::Approval(other)) => {
                current.request_id == other.request_id
            }
            (Self::SessionAction(current), Self::SessionAction(other)) => {
                current.session_id == other.session_id
            }
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    /// Dismiss/close the active modal.
    pub fn close(&mut self) {
        *self = ActiveModal::None;
    }
}

/// Modal card corner radius (standardized 14px panel radius).
pub const MODAL_CARD_RADIUS: f32 = crate::theme::RadiusTokens::PANEL;

/// Width for form modals (account sign-in / device list).
pub const MODAL_CARD_WIDTH_WIDE: f32 = 440.0;

/// Vertical card travel during modal entrance and exit.
pub const MODAL_CARD_RISE: f32 = 12.0;

/// Minimum space retained between a modal card and the viewport edges.
pub const MODAL_VIEWPORT_GUTTER: f32 = 16.0;

/// Motion context passed into modal builders for spring-driven button press feedback.
#[derive(Clone, Copy)]
pub struct ModalMotion<'a> {
    /// Owning view entity whose springs track button state.
    pub owner: EntityId,
    /// Active GPUI application context.
    pub cx: &'a App,
}

/// Wraps an interactive modal control with `SNAPPY` spring press feedback.
pub fn modal_press<T: InteractiveElement + Styled>(
    button: T,
    name: &'static str,
    motion: ModalMotion<'_>,
) -> T {
    let key = SpringKey::new(motion.owner, name);
    let press = MotionSystem::value_or(motion.cx, key, 0.0).clamp(0.0, 1.0);
    button
        .mt(px(press))
        .opacity(1.0 - 0.18 * press)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            MotionSystem::set_target(window, cx, key, 1.0, SNAPPY);
        })
        .on_mouse_up(MouseButton::Left, move |_, window, cx| {
            MotionSystem::set_target(window, cx, key, 0.0, SNAPPY);
        })
        .on_mouse_up_out(MouseButton::Left, move |_, window, cx| {
            MotionSystem::set_target(window, cx, key, 0.0, SNAPPY);
        })
}

/// Backdrop scrim: 70% black over the `#141414` canvas (derived — modals are
/// not in the mockup).
pub const MODAL_SCRIM: Rgba = Rgba {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 179.0 / 255.0, // 0xb3
};

/// Helper function to wrap modal content with the backdrop scrim and centered
/// card: `#171717` card with a `#262626` border (derived — modals are not in
/// the mockup).
pub fn render_modal_container(
    content: Div,
    theme: &HermesTheme,
    card_progress: f32,
    scrim_progress: f32,
    viewport_height: Pixels,
    instance: u64,
    on_dismiss: Option<std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
) -> Div {
    let card_progress = card_progress.clamp(0.0, 1.0);
    let scrim_progress = scrim_progress.clamp(0.0, 1.0);
    let mut scrim = MODAL_SCRIM;
    scrim.a *= scrim_progress;
    let gutter = px(MODAL_VIEWPORT_GUTTER);
    let max_height = (viewport_height - gutter * 2.0).max(px(1.0));

    let mut backdrop = div()
        .id(SharedString::from(format!("modal_scrim_{instance}")))
        .absolute()
        .inset_0()
        .bg(scrim);
    if let Some(on_dismiss) = on_dismiss {
        backdrop = backdrop.on_click(move |event, window, cx| on_dismiss(event, window, cx));
    }

    div()
        .absolute()
        .inset_0()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .child(backdrop)
        .child(
            div()
                .absolute()
                .inset_0()
                .p(gutter)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .mt(theme.space(MODAL_CARD_RISE * (1.0 - card_progress)))
                        .opacity(scrim_progress)
                        .max_h(max_height)
                        .max_w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .id(SharedString::from(format!("modal_card_scroll_{instance}")))
                                .debug_selector(|| "modal_card_scroll".to_string())
                                .max_h(max_height)
                                .max_w_full()
                                .overflow_y_scroll()
                                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .bg(theme.mockup_surface)
                                .border_1()
                                .border_color(theme.mockup_border_strong)
                                .rounded(px(MODAL_CARD_RADIUS))
                                .shadow(crate::theme::ElevationTokens::modal_shadow(theme))
                                .child(content),
                        ),
                ),
        )
}

/// Largest size of the floating settings panel.
pub const SETTINGS_PANEL_MAX_WIDTH: f32 = 1120.0;
pub const SETTINGS_PANEL_MAX_HEIGHT: f32 = 820.0;
/// Space kept between the settings panel and the window edges.
pub const SETTINGS_PANEL_MARGIN: f32 = 32.0;

/// One side of the floating settings panel for a window side of `extent`.
fn settings_panel_extent(extent: Pixels, max: f32) -> Pixels {
    // Small windows trade margin for panel space.
    let margin = if extent < px(640.0) {
        MODAL_VIEWPORT_GUTTER
    } else {
        SETTINGS_PANEL_MARGIN
    };
    (extent - px(margin * 2.0)).min(px(max)).max(px(1.0))
}

/// Width of the floating settings panel in a window `viewport_width` wide.
pub fn settings_panel_width(viewport_width: Pixels) -> Pixels {
    settings_panel_extent(viewport_width, SETTINGS_PANEL_MAX_WIDTH)
}

/// Size of the floating settings panel for a window of `viewport` size.
pub fn settings_panel_size(viewport: Size<Pixels>) -> Size<Pixels> {
    size(
        settings_panel_width(viewport.width),
        settings_panel_extent(viewport.height, SETTINGS_PANEL_MAX_HEIGHT),
    )
}

/// Floating settings panel: a fixed-size rounded card centred over a dim
/// scrim. Clicking the scrim runs `on_dismiss`; while the panel fades out
/// after closing (`interactive == false`) input falls through to the
/// workspace beneath.
pub fn render_settings_panel_container(
    content: Div,
    theme: &HermesTheme,
    card_progress: f32,
    scrim_progress: f32,
    viewport: Size<Pixels>,
    instance: u64,
    interactive: bool,
    on_dismiss: std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
) -> Div {
    let card_progress = card_progress.clamp(0.0, 1.0);
    let scrim_progress = scrim_progress.clamp(0.0, 1.0);
    let mut scrim = MODAL_SCRIM;
    scrim.a *= scrim_progress * 0.75;
    let panel_size = settings_panel_size(viewport);

    let mut backdrop = div()
        .id(SharedString::from(format!("settings_scrim_{instance}")))
        .debug_selector(|| "settings_scrim".to_string())
        .absolute()
        .inset_0()
        .bg(scrim);
    let mut panel = div()
        .id(SharedString::from(format!("settings_page_{instance}")))
        .debug_selector(|| "settings_page".to_string())
        .w(panel_size.width)
        .h(panel_size.height)
        .mt(theme.space(MODAL_CARD_RISE * (1.0 - card_progress)))
        .opacity(scrim_progress)
        .rounded(px(MODAL_CARD_RADIUS))
        .bg(theme.mockup_canvas)
        .border_1()
        .border_color(theme.mockup_border_strong)
        .shadow(crate::theme::ElevationTokens::modal_shadow(theme))
        .overflow_hidden();
    let mut root = div().absolute().inset_0();
    if interactive {
        backdrop = backdrop.on_click(move |event, window, cx| on_dismiss(event, window, cx));
        panel = panel
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation());
        root = root.on_scroll_wheel(|_, _, cx| cx.stop_propagation());
    }
    root.when(interactive, |this| this.child(backdrop)).child(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .child(panel.child(content)),
    )
}

/// Popover geometry anchored right above `anchor_bounds` (typically `model_pill_button`).
pub fn popover_geometry(
    viewport_size: Size<Pixels>,
    left_inset: f32,
    anchor_bounds: Option<Bounds<Pixels>>,
    card_width: f32,
) -> (f32, f32, f32) {
    let gutter = MODAL_VIEWPORT_GUTTER;
    let vp_w = f32::from(viewport_size.width);
    let vp_h = f32::from(viewport_size.height);

    let (bottom_offset, right_offset) = if let Some(anchor) = anchor_bounds {
        let bottom = (vp_h - f32::from(anchor.top()) + 6.0).max(gutter);
        let max_right = (vp_w - left_inset - gutter - card_width).max(gutter);
        let right = (vp_w - f32::from(anchor.right())).clamp(gutter, max_right);
        (bottom, right)
    } else {
        let right = ((vp_w - left_inset - 560.0).max(0.0) * 0.5 + gutter).max(gutter);
        (114.0, right)
    };
    let max_height = (vp_h - bottom_offset - gutter).max(180.0);
    (bottom_offset, right_offset, max_height)
}

/// Anchored popover container positioned directly above the composer's model trigger.
pub fn render_popover_container(
    content: Div,
    card_progress: f32,
    scrim_progress: f32,
    bottom_offset: f32,
    right_offset: f32,
    instance: u64,
    on_dismiss: Option<std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
) -> Div {
    let card_progress = card_progress.clamp(0.0, 1.0);
    let scrim_progress = scrim_progress.clamp(0.0, 1.0);

    let mut backdrop = div()
        .id(SharedString::from(format!("popover_backdrop_{instance}")))
        .absolute()
        .inset_0()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation());
    if let Some(on_dismiss) = on_dismiss {
        backdrop = backdrop.on_click(move |event, window, cx| on_dismiss(event, window, cx));
    }

    div()
        .absolute()
        .inset_0()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .child(backdrop)
        .child(
            div()
                .id(SharedString::from(format!("popover_card_{instance}")))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .absolute()
                .bottom(px(bottom_offset - 6.0 * (1.0 - card_progress)))
                .right(px(right_offset))
                .opacity(scrim_progress)
                .child(content),
        )
}

/// Top-left popover geometry anchored directly below `anchor_bounds` (sidebar switcher).
pub fn top_left_popover_geometry(
    viewport_size: Size<Pixels>,
    anchor_bounds: Option<Bounds<Pixels>>,
    card_width: f32,
) -> (f32, f32, f32) {
    let gutter = MODAL_VIEWPORT_GUTTER;
    let vp_w = f32::from(viewport_size.width);
    let vp_h = f32::from(viewport_size.height);

    let (top_offset, left_offset) = if let Some(anchor) = anchor_bounds {
        let top = (f32::from(anchor.bottom()) + 6.0).clamp(gutter, (vp_h - 140.0).max(gutter));
        let max_left = (vp_w - card_width - gutter).max(gutter);
        let left = f32::from(anchor.left()).clamp(gutter, max_left);
        (top, left)
    } else {
        (96.0, 56.0)
    };
    let max_height = (vp_h - top_offset - gutter).max(180.0);
    (top_offset, left_offset, max_height)
}

/// Anchored dropdown popover positioned directly beneath a top-left trigger.
pub fn render_top_popover_container(
    content: Div,
    card_progress: f32,
    scrim_progress: f32,
    top_offset: f32,
    left_offset: f32,
    instance: u64,
    on_dismiss: Option<std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
) -> Div {
    let card_progress = card_progress.clamp(0.0, 1.0);
    let scrim_progress = scrim_progress.clamp(0.0, 1.0);

    let mut backdrop = div()
        .id(SharedString::from(format!(
            "top_popover_backdrop_{instance}"
        )))
        .debug_selector(|| "top_popover_backdrop".to_string())
        .absolute()
        .inset_0()
        .occlude()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation());
    if let Some(on_dismiss) = on_dismiss {
        backdrop = backdrop.on_click(move |event, window, cx| on_dismiss(event, window, cx));
    }

    div()
        .absolute()
        .inset_0()
        .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
        .child(backdrop)
        .child(
            div()
                .id(SharedString::from(format!("top_popover_card_{instance}")))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(|_, _, cx| cx.stop_propagation())
                .on_scroll_wheel(|_, _, cx| cx.stop_propagation())
                .absolute()
                .top(px(top_offset - 6.0 * (1.0 - card_progress)))
                .left(px(left_offset))
                .opacity(scrim_progress)
                .child(content),
        )
}

/// Linearly interpolates two RGBA colors for spring-driven hover feedback.
pub fn lerp_color(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

/// Wraps an interactive modal row with a `SNAPPY` spring-animated hover
/// background: `idle` at rest, `hovered` once the pointer enters. `slot`
/// discriminates rows so each animates independently.
pub fn modal_hover<T: Styled + StatefulInteractiveElement>(
    row: T,
    name: &'static str,
    slot: u64,
    motion: ModalMotion<'_>,
    idle: Rgba,
    hovered: Rgba,
) -> T {
    let key = SpringKey::for_slot(motion.owner, name, slot);
    let t = MotionSystem::value_or(motion.cx, key, 0.0).clamp(0.0, 1.0);
    row.bg(lerp_color(idle, hovered, t))
        .on_hover(move |hovered, window, cx| {
            MotionSystem::set_target(window, cx, key, if *hovered { 1.0 } else { 0.0 }, SNAPPY);
        })
}

/// Renders the `ActiveModal::About` application version and identity card.
pub fn render_about(theme: &HermesTheme) -> Div {
    render_about_with_context(theme, None, None, None)
}

/// Renders the `ActiveModal::About` card with active project and runtime metadata.
pub fn render_about_with_context(
    theme: &HermesTheme,
    workspace: Option<&str>,
    runtime_version: Option<&str>,
    focus_handle: Option<&gpui::FocusHandle>,
) -> Div {
    let mut root = div()
        .w(px(440.0))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(theme.space(12.0))
        .px(theme.space(24.0))
        .py(theme.space(22.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(14.0))
                .child(
                    div()
                        .size(px(44.0))
                        .rounded(px(crate::theme::RadiusTokens::CARD))
                        .bg(theme.mockup_body)
                        .border_1()
                        .border_color(theme.mockup_accent_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .overflow_hidden()
                        .child(
                            img("branding/AppIcon.png")
                                .size(px(44.0))
                                .rounded(px(crate::theme::RadiusTokens::ROW)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(theme.space(2.0))
                        .child(
                            div()
                                .text_size(theme.font(20.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text)
                                .child("HEX Desktop"),
                        )
                        .child(
                            div()
                                .text_size(theme.font(13.0))
                                .text_color(theme.mockup_text_muted)
                                .child("Native GPU-accelerated workbench for HEX Agent"),
                        ),
                ),
        )
        .child(
            div()
                .mt(theme.space(4.0))
                .p(theme.space(12.0))
                .rounded(px(crate::theme::RadiusTokens::ROW))
                .bg(theme.mockup_body)
                .border_1()
                .border_color(theme.mockup_border)
                .flex()
                .flex_col()
                .gap(theme.space(6.0))
                .font_family(theme.font_sans()[0].clone())
                .text_size(theme.font(12.0))
                .text_color(theme.mockup_text_dim)
                .child(format!(
                    "Version      {} ({} · {})",
                    env!("CARGO_PKG_VERSION"),
                    env!("HEX_GIT_SHA"),
                    env!("HEX_BUILD_PROFILE")
                ))
                .child("Engine       GPUI 0.2.2 · Metal")
                .when_some(runtime_version, |c, ver| {
                    c.child(format!("Runtime      {ver}"))
                })
                .when_some(workspace, |c, ws| {
                    c.child(div().truncate().child(format!("Project      {ws}")))
                }),
        )
        .child(
            div()
                .mt(theme.space(4.0))
                .font_family(theme.font_sans()[0].clone())
                .text_size(theme.font(11.5))
                .text_color(theme.mockup_text_dim)
                .child("Press Enter or Esc to close"),
        );
    if let Some(handle) = focus_handle {
        root = root.track_focus(handle);
    }
    root
}

/// Callback for [`render_close_confirm`]: `true` to stop active work and proceed, `false` to cancel.
pub type CloseConfirmHandler = std::rc::Rc<dyn Fn(bool, &ClickEvent, &mut Window, &mut App)>;

/// Renders the [`ActiveModal::ConfirmClose`] confirmation card.
pub fn render_close_confirm(
    modal: &CloseConfirmModal,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: &CloseConfirmHandler,
    cancel_focus: &gpui::FocusHandle,
    proceed_focus: &gpui::FocusHandle,
) -> Div {
    let mut details = Vec::new();
    if modal.running_count > 0 {
        details.push(if modal.running_count == 1 {
            "1 turn is still running".to_string()
        } else {
            format!("{} turns are still running", modal.running_count)
        });
    }
    if modal.pending_approvals > 0 {
        details.push(if modal.pending_approvals == 1 {
            "1 approval is waiting for a decision".to_string()
        } else {
            format!(
                "{} approvals are waiting for a decision",
                modal.pending_approvals
            )
        });
    }
    let summary = if details.is_empty() {
        "Active work is still in progress. Drafts will be saved before stopping.".to_string()
    } else {
        format!(
            "{}. Proceeding cancels running work and saves your drafts.",
            details.join(" and ")
        )
    };

    let cancel_handler = on_action.clone();
    let proceed_handler = on_action.clone();

    let cancel_btn = modal_press(
        div()
            .id("close_confirm_cancel")
            .track_focus(cancel_focus)
            .debug_selector(|| "close_confirm_cancel".into())
            .px(theme.space(14.0))
            .py(theme.space(7.0))
            .rounded(px(crate::theme::RadiusTokens::CHIP))
            .bg(theme.mockup_pill)
            .border_1()
            .border_color(if modal.selected == 0 {
                theme.focus_ring
            } else {
                theme.mockup_border_strong
            })
            .text_size(theme.font(13.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.mockup_text)
            .cursor_pointer()
            .hover(|s| s.bg(theme.mockup_pill_hover))
            .on_click(move |event, window, cx| cancel_handler(false, event, window, cx))
            .child("Keep Running"),
        "close_confirm_cancel",
        motion,
    );

    let proceed_btn = modal_press(
        div()
            .id("close_confirm_proceed")
            .track_focus(proceed_focus)
            .debug_selector(|| "close_confirm_proceed".into())
            .px(theme.space(14.0))
            .py(theme.space(7.0))
            .rounded(px(crate::theme::RadiusTokens::CHIP))
            .bg(theme.rose_bg)
            .border_1()
            .border_color(if modal.selected == 1 {
                theme.focus_ring
            } else {
                theme.rose_fg()
            })
            .text_size(theme.font(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme.rose_fg())
            .cursor_pointer()
            .hover(|s| s.bg(theme.mockup_diff_del_bg))
            .on_click(move |event, window, cx| proceed_handler(true, event, window, cx))
            .child(modal.proceed_label()),
        "close_confirm_proceed",
        motion,
    );

    div()
        .w(px(440.0))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(theme.space(12.0))
        .px(theme.space(24.0))
        .py(theme.space(22.0))
        .child(
            div()
                .text_size(theme.font(17.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.mockup_text_bright)
                .child(modal.title()),
        )
        .child(
            div()
                .text_size(theme.font(13.5))
                .text_color(theme.mockup_text_muted)
                .child(summary),
        )
        .child(
            div()
                .mt(theme.space(4.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .gap(theme.space(10.0))
                .child(cancel_btn)
                .child(proceed_btn),
        )
}

/// Callback for dismissing [`render_shortcuts_modal`].
pub type ShortcutsCloseHandler = std::rc::Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Renders the searchable [`ActiveModal::Shortcuts`] cheat sheet.
pub fn render_shortcuts_modal(
    modal: &ShortcutsModal,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_close: &ShortcutsCloseHandler,
    close_focus_handle: Option<&gpui::FocusHandle>,
) -> Div {
    let filtered = modal.filtered_rows();
    let close_cb = on_close.clone();

    let mut list = div()
        .id("shortcuts_modal_list")
        .w_full()
        .max_h(px(360.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(theme.space(4.0));

    if filtered.is_empty() {
        list = list.child(
            div()
                .py(theme.space(24.0))
                .flex()
                .justify_center()
                .text_size(theme.font(13.0))
                .text_color(theme.mockup_text_dim)
                .child("No matching shortcuts"),
        );
    } else {
        let mut last_category: Option<&'static str> = None;
        for row in filtered {
            if last_category != Some(row.category) {
                last_category = Some(row.category);
                list = list.child(
                    div()
                        .pt(theme.space(8.0))
                        .pb(theme.space(2.0))
                        .text_size(theme.font(11.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.mockup_text_dim)
                        .child(row.category.to_ascii_uppercase()),
                );
            }
            list = list.child(
                div()
                    .w_full()
                    .px(theme.space(10.0))
                    .py(theme.space(6.0))
                    .rounded(px(crate::theme::RadiusTokens::CHIP))
                    .bg(theme.mockup_body)
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(12.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font(13.0))
                            .text_color(theme.mockup_text)
                            .child(row.label),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(theme.space(8.0))
                            .py(theme.space(2.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_pill)
                            .border_1()
                            .border_color(theme.mockup_border_strong)
                            .font_family(theme.font_sans()[0].clone())
                            .text_size(theme.font(11.5))
                            .text_color(theme.mockup_text_bright)
                            .child(row.keys.clone()),
                    ),
            );
        }
    }

    div()
        .w(px(520.0))
        .max_w_full()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(theme.space(12.0))
        .px(theme.space(22.0))
        .py(theme.space(20.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font(17.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.mockup_text_bright)
                        .child("Keyboard Shortcuts"),
                )
                .child({
                    let mut close_btn = div()
                        .id("shortcuts_modal_close")
                        .debug_selector(|| "shortcuts_modal_close".to_string())
                        .tooltip(crate::ui::pill::text_tooltip("Close"))
                        .cursor_pointer()
                        .p(theme.space(4.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .hover(|style| style.bg(theme.mockup_row_hover))
                        .on_click(move |event, window, cx| close_cb(event, window, cx));
                    if let Some(handle) = close_focus_handle {
                        close_btn = close_btn.track_focus(handle);
                    }
                    modal_press(
                        close_btn.child(
                            crate::ui::icon_svg("x", 14.0).text_color(theme.mockup_text_dim),
                        ),
                        "shortcuts_modal_close",
                        motion,
                    )
                }),
        )
        .child(
            div()
                .id("shortcuts_filter_box")
                .debug_selector(|| "shortcuts_filter_box".to_string())
                .w_full()
                .px(theme.space(10.0))
                .py(theme.space(8.0))
                .rounded(px(crate::theme::RadiusTokens::CHIP))
                .bg(theme.mockup_body)
                .border_1()
                .border_color(theme.mockup_border_strong)
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(8.0))
                .child(crate::ui::icon_svg("search", 14.0).text_color(theme.mockup_text_dim))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(13.0))
                        .text_color(if modal.query.is_empty() {
                            theme.mockup_text_dim
                        } else {
                            theme.mockup_text
                        })
                        .child(if modal.query.is_empty() {
                            "Filter shortcuts…".to_string()
                        } else {
                            modal.query.clone()
                        }),
                ),
        )
        .child(list)
        .child(
            div()
                .text_size(theme.font(11.5))
                .text_color(theme.mockup_text_dim)
                .child("Customize global bindings in Settings → Keyboard · Press Esc to close"),
        )
}

#[cfg(test)]
mod tests {
    // gpui re-exports a `test` macro that shadows the built-in attribute.
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_modal_container_tokens() {
        // Standardized panel radius (14px).
        assert_eq!(MODAL_CARD_RADIUS, crate::theme::RadiusTokens::PANEL);
        assert!((14.0..=24.0).contains(&MODAL_CARD_RADIUS));

        // Scrim: 70% black over the #141414 canvas.
        assert_eq!(MODAL_SCRIM, rgba(0x000000b3));
        let scrim = MODAL_SCRIM;
        assert_eq!(scrim.r, 0.0);
        assert_eq!(scrim.g, 0.0);
        assert_eq!(scrim.b, 0.0);
        let alpha_pct = scrim.a * 100.0;
        assert!((69.0..=72.0).contains(&alpha_pct), "got {alpha_pct}%");

        // Card surface uses the shared mockup tokens, not legacy zinc colors.
        let theme = HermesTheme::default();
        assert_eq!(theme.mockup_surface, rgb(0x171717));
        assert_eq!(theme.mockup_border_strong, rgb(0x262626));
    }
}
