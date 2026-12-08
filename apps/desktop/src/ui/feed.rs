//! Mockup conversation feed for HEX Desktop (parity plan §2.4 / §6 P4).
//!
//! Mirrors the DesktopSession mockup's feed: a 560px column (gap 20,
//! padding-top 10, padding-bottom 6) that bottoms out at the newest turn,
//! inside a full-height area with a 28px canvas fade across its top edge.
//! Scrolling is a GPUI `list` anchored to `ListAlignment::Bottom`, so short
//! conversations hug the composer and long ones scroll internally.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::prelude::FluentBuilder;
use gpui::*;

use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::icon_svg;
use crate::ui::message::{ActionBarHandlers, AssistantMessageView, UserMessageCard};
use crate::ui::motion;
use crate::ui::payload::ScrollablePayload;
use crate::ui::planning::{ClarifyCard, PlanActionHandler, PlanArtifactCard};
use crate::ui::tool_card::{tool_icon, ToolCallCard};

/// Vertical gap between feed items (mockup `gap:20px`).
pub const FEED_GAP: f32 = 20.0;
/// Feed area top padding (mockup `padding-top:10px`).
pub const FEED_PAD_TOP: f32 = 10.0;
/// Feed column bottom padding (mockup `padding-bottom:6px`).
pub const FEED_PAD_BOTTOM: f32 = 6.0;
/// Height of the canvas fade across the feed's top edge (mockup mask fade).
pub const FEED_FADE_HEIGHT: f32 = 28.0;
/// Adaptive maximum feed column width (`760px`), shrinking fluidly on narrower viewports.
pub const FEED_COLUMN_WIDTH: f32 = 760.0;
/// Minimum horizontal canvas gutter retained in narrow windows.
pub const FEED_GUTTER: f32 = 24.0;

/// Painted bounds of the feed fade overlay, recorded for tests. Production
/// never sets this global, so the paint listener is a no-op read.
#[derive(Debug, Clone, Default)]
pub struct FeedPaintProbe(pub Arc<Mutex<Vec<Bounds<Pixels>>>>);

impl Global for FeedPaintProbe {}

/// The two gradient stops backing the top fade: opaque canvas at the edge
/// blending to fully transparent at [`FEED_FADE_HEIGHT`].
pub fn feed_fade_stops(canvas: Rgba) -> (Hsla, Hsla) {
    let base: Hsla = canvas.into();
    (base, base.alpha(0.0))
}

/// Project context surfaced in an empty conversation feed so starter prompts
/// and next actions adapt to whether a repository/workspace is active.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmptyStateContext {
    pub has_project: bool,
    pub project_name: String,
    pub git_branch: String,
    pub diff_stats: Option<(usize, usize)>,
}

/// Re-opens the decision modal for an in-feed approval card (by approval id).
pub type ApprovalReviewHandler = Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>;

/// Interactive callbacks for the feed: contextual empty-state quick-action
/// chips and the in-feed approval "Review" button.
#[derive(Clone, Default)]
pub struct EmptyStateActions {
    /// Reopens an approval's decision modal from its feed card.
    pub on_review_approval: Option<ApprovalReviewHandler>,
    /// Approval ids whose decision modal is still waiting (active or queued);
    /// only these cards get a Review button.
    pub reviewable_approvals: Rc<HashSet<String>>,
    pub on_starter_prompt: Option<Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>>,
    pub on_add_project: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    pub on_retry_connect: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
}

/// Items rendered within the conversation feed.
#[derive(Debug, Clone, PartialEq)]
pub enum MessageItem {
    User(UserMessageCard),
    Assistant(AssistantMessageView),
    SystemNotice(String),
    Approval(ApprovalCard),
    Clarify(ClarifyCard),
    PlanArtifact(PlanArtifactCard),
}

/// Operator decision state of an approval surfaced in the feed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalCardState {
    /// Awaiting the operator's decision (the modal holds the controls).
    Pending,
    /// Runtime confirmed the approval.
    Approved,
    /// Runtime confirmed the denial.
    Denied,
}

impl ApprovalCardState {
    pub fn label(&self) -> &'static str {
        match self {
            ApprovalCardState::Pending => "Needs your decision",
            ApprovalCardState::Approved => "Approved",
            ApprovalCardState::Denied => "Denied",
        }
    }

    pub fn color(&self, theme: &HermesTheme) -> Hsla {
        match self {
            ApprovalCardState::Pending => theme.warning_amber().into(),
            ApprovalCardState::Approved => theme.sage_fg().into(),
            ApprovalCardState::Denied => theme.rose_fg().into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ApprovalVisual {
    pub from_state: ApprovalCardState,
    pub state: ApprovalCardState,
    pub from_color: Hsla,
}

impl ApprovalVisual {
    pub fn color(&self, theme: &HermesTheme, progress: f32) -> Hsla {
        motion::lerp_hsla(self.from_color, self.state.color(theme), progress)
    }
}

/// An in-feed mirror of a tool approval request. The interactive decision
/// controls stay in the approval modal; the card keeps the stream honest
/// about what was asked and how it resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalCard {
    pub approval_id: String,
    pub tool_name: String,
    /// Bounded parameters / command summary from the runtime.
    pub summary: String,
    pub risk_level: String,
    pub state: ApprovalCardState,
}

impl ApprovalCard {
    pub fn new(
        approval_id: impl Into<String>,
        tool_name: impl Into<String>,
        summary: impl Into<String>,
        risk_level: impl Into<String>,
    ) -> Self {
        Self {
            approval_id: approval_id.into(),
            tool_name: tool_name.into(),
            summary: summary.into(),
            risk_level: risk_level.into(),
            state: ApprovalCardState::Pending,
        }
    }

    /// Renders the approval card in the mockup token language (derived —
    /// approvals-as-feed-cards are not in the mockup): `#171717` surface,
    /// `#262626` border, amber risk accent while pending.
    pub fn render(&self, theme: &HermesTheme) -> Div {
        self.render_card(theme, self.static_label(theme), None)
    }

    /// Like [`render`], with a Review button while the decision is pending.
    pub fn render_with_review(
        &self,
        theme: &HermesTheme,
        on_review: Option<ApprovalReviewHandler>,
    ) -> Div {
        self.render_card(theme, self.static_label(theme), on_review)
    }

    pub fn render_motion(
        &self,
        theme: &HermesTheme,
        visual: ApprovalVisual,
        progress: f32,
        on_review: Option<ApprovalReviewHandler>,
    ) -> Div {
        let progress = progress.clamp(0.0, 1.0);
        let label = if visual.from_state == visual.state {
            self.static_label(theme)
        } else {
            div()
                .relative()
                .w(px(140.0))
                .h(px(16.0))
                .flex_none()
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .whitespace_nowrap()
                        .text_size(theme.font(crate::ui::tool_card::TOOL_META_SIZE))
                        .text_color(visual.color(theme, progress))
                        .opacity(progress)
                        .child(visual.state.label()),
                )
                .child(
                    div()
                        .absolute()
                        .right_0()
                        .whitespace_nowrap()
                        .text_size(theme.font(crate::ui::tool_card::TOOL_META_SIZE))
                        .text_color(visual.color(theme, progress))
                        .opacity(1.0 - progress)
                        .child(visual.from_state.label()),
                )
        };
        self.render_card(theme, label, on_review)
    }

    fn static_label(&self, theme: &HermesTheme) -> Div {
        div()
            .text_size(theme.font(crate::ui::tool_card::TOOL_META_SIZE))
            .text_color(self.state.color(theme))
            .child(self.state.label())
    }

    fn render_card(
        &self,
        theme: &HermesTheme,
        label: Div,
        on_review: Option<ApprovalReviewHandler>,
    ) -> Div {
        let critical = self.risk_level.trim().eq_ignore_ascii_case("r4")
            || self.risk_level.to_ascii_lowercase().contains("critical");
        let risk_color = if critical {
            theme.rose_fg()
        } else {
            theme.warning_amber()
        };
        let risk_text = risk_badge_label(&self.risk_level);
        let pending = self.state == ApprovalCardState::Pending;
        let card_border: Rgba = if pending {
            theme.warning_border()
        } else {
            theme.mockup_border
        };
        let card_bg = if pending {
            theme.mockup_surface_raised
        } else {
            theme.mockup_surface
        };
        let risk_selector = format!("approval_risk_{}", self.approval_id);
        let mut card = div()
            .w_full()
            .flex()
            .flex_col()
            .rounded(px(crate::ui::tool_card::TOOL_CARD_RADIUS))
            .border_1()
            .border_color(card_border)
            .bg(card_bg)
            .overflow_hidden();
        if pending {
            card = card.border_l(px(3.0));
        }
        card = card
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .px(theme.space(16.0))
                    .py(theme.space(8.0))
                    .child(
                        icon_svg(tool_icon(&self.tool_name), 14.0)
                            .text_color(theme.mockup_text_muted),
                    )
                    .child(
                        div()
                            .font_family(theme.font_sans()[0].clone())
                            .text_size(theme.font(crate::ui::tool_card::TOOL_NAME_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child(self.tool_name.clone()),
                    )
                    .child(
                        div()
                            .id(SharedString::from(risk_selector.clone()))
                            .debug_selector(move || risk_selector)
                            .flex_none()
                            .px(theme.space(6.0))
                            .py(theme.space(2.0))
                            .rounded(px(crate::theme::RadiusTokens::SM))
                            .border_1()
                            .border_color(risk_color)
                            .text_size(theme.font(crate::ui::tool_card::TOOL_META_SIZE))
                            .text_color(risk_color)
                            .child(risk_text),
                    )
                    .child(div().flex_1())
                    .child(label)
                    .when_some(on_review.filter(|_| pending), |row, handler| {
                        let approval_id = self.approval_id.clone();
                        let selector = format!("approval_review_{}", self.approval_id);
                        row.child(
                            div()
                                .id(SharedString::from(selector.clone()))
                                .debug_selector(move || selector.clone())
                                .flex_none()
                                .cursor_pointer()
                                .px(theme.space(10.0))
                                .py(theme.space(3.0))
                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                .bg(theme.mockup_chip)
                                .hover(|s| s.bg(theme.mockup_hover))
                                .text_size(theme.font(crate::ui::tool_card::TOOL_META_SIZE))
                                .text_color(theme.mockup_text)
                                .tooltip(crate::ui::pill::text_tooltip("Open the decision dialog"))
                                .on_click(move |event, window, cx| {
                                    handler(approval_id.clone(), event, window, cx)
                                })
                                .child("Review"),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .max_h(px(140.0))
                    .scroll_y(&format!("approval_{}_summary_scroll", self.approval_id))
                    .font_family(theme.font_sans()[0].clone())
                    .text_size(theme.font(crate::ui::tool_card::TOOL_BODY_SIZE))
                    .line_height(px(crate::ui::tool_card::TOOL_BODY_LINE_HEIGHT))
                    .px(theme.space(16.0))
                    .pb(theme.space(10.0))
                    .whitespace_normal()
                    .text_color(theme.mockup_text_muted)
                    .child(self.summary.clone()),
            );
        card
    }
}

/// Plain-language risk badge for an approval: `R3` reads "High risk · R3"
/// so the grade means something without knowing the scale.
pub fn risk_badge_label(raw: &str) -> String {
    let code = raw.trim().to_ascii_uppercase();
    let words = match code.as_str() {
        "R0" | "R1" => Some("Low risk"),
        "R2" => Some("Medium risk"),
        "R3" => Some("High risk"),
        "R4" => Some("Critical"),
        "" => return "Risk".to_string(),
        _ if code.contains("CRITICAL") => return "Critical".to_string(),
        _ => None,
    };
    match words {
        Some(words) => format!("{words} · {code}"),
        None => code,
    }
}

/// Optional in-conversation find highlights applied to rendered feed rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeedFindHighlight {
    pub active_row: Option<usize>,
    pub matched_rows: HashSet<usize>,
}

/// Message feed state shared with `ChatView`; rendering happens through
/// [`MessageFeed::render_scrolled`] (session screen) or [`MessageFeed::render`]
/// (static shell path).
#[derive(Debug, Clone, PartialEq)]
pub struct MessageFeed {
    /// Rows are reference-counted so list adapters and transition snapshots
    /// share them cheaply instead of deep-cloning content per visible row.
    pub messages: Vec<Rc<MessageItem>>,
    pub auto_scroll_bottom: bool,
    pub is_streaming: bool,
    /// Transport is dialing a new session; the feed shows a connecting spinner.
    pub is_connecting: bool,
    /// Set while the supervised reconnect with backoff is in progress; the
    /// feed shows an inline reconnect notice instead of failing silently.
    pub reconnect_notice: Option<String>,
    /// Project state surfaced in the empty feed state when no messages exist yet.
    pub empty_context: EmptyStateContext,
    /// Active find-in-conversation row highlights.
    pub find_highlight: Option<FeedFindHighlight>,
    pending_entrances: HashSet<usize>,
    revision: u64,
}

impl Default for MessageFeed {
    fn default() -> Self {
        Self::new()
    }
}

impl MessageFeed {
    pub fn new() -> Self {
        Self {
            messages: Vec::new(),
            auto_scroll_bottom: true,
            is_streaming: false,
            is_connecting: false,
            reconnect_notice: None,
            empty_context: EmptyStateContext::default(),
            find_highlight: None,
            pending_entrances: HashSet::new(),
            revision: 0,
        }
    }

    pub fn with_messages(messages: impl IntoIterator<Item = impl Into<Rc<MessageItem>>>) -> Self {
        Self {
            messages: messages.into_iter().map(Into::into).collect(),
            auto_scroll_bottom: true,
            is_streaming: false,
            is_connecting: false,
            reconnect_notice: None,
            empty_context: EmptyStateContext::default(),
            find_highlight: None,
            pending_entrances: HashSet::new(),
            revision: 0,
        }
    }

    /// Clones the feed for an outgoing transition without replaying row entrances.
    pub fn snapshot_without_entrances(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.pending_entrances.clear();
        snapshot
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn mark_changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Mutable access to a row; clones it first only when a snapshot (e.g. an
    /// outgoing session transition) still shares the same item.
    pub fn get_mut_item(&mut self, index: usize) -> Option<&mut MessageItem> {
        self.messages.get_mut(index).map(Rc::make_mut)
    }

    pub fn last_mut_item(&mut self) -> Option<&mut MessageItem> {
        self.messages.last_mut().map(Rc::make_mut)
    }

    pub fn iter_items(&self) -> impl DoubleEndedIterator<Item = &MessageItem> {
        self.messages.iter().map(Rc::as_ref)
    }

    pub fn streaming_row_index(&self) -> Option<usize> {
        self.messages.iter().rposition(|item| {
            matches!(
                item.as_ref(),
                MessageItem::Assistant(assistant) if assistant.is_streaming
            )
        })
    }

    fn mark_entrance(&mut self) {
        self.mark_changed();
        self.pending_entrances
            .insert(self.messages.len().saturating_sub(1));
    }

    /// Removes a row while preserving entrance markers for shifted rows.
    pub fn remove_message_at(&mut self, index: usize) -> Rc<MessageItem> {
        let removed = self.messages.remove(index);
        self.mark_changed();
        let mut shifted = HashSet::with_capacity(self.pending_entrances.len());
        for pending in self.pending_entrances.drain() {
            if pending < index {
                shifted.insert(pending);
            } else if pending > index {
                shifted.insert(pending - 1);
            }
        }
        self.pending_entrances = shifted;
        removed
    }

    /// Sets the inline reconnect/error notice shown above the feed content.
    pub fn set_reconnect_notice(&mut self, notice: Option<String>) {
        self.reconnect_notice = notice;
    }

    /// Marks the feed as dialing a session (connecting spinner state).
    pub fn set_connecting(&mut self, connecting: bool) {
        self.is_connecting = connecting;
    }

    pub fn len(&self) -> usize {
        self.messages.len()
    }

    pub fn is_empty(&self) -> bool {
        self.messages.is_empty()
    }

    /// Monotonic suffix so messages created in the same millisecond never
    /// share an id; per-message actions (edit, copy) locate cards by id.
    fn next_message_id() -> String {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        format!(
            "msg_{}_{}",
            chrono::Utc::now().timestamp_millis(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        )
    }

    pub fn add_user_message(&mut self, content: impl Into<String>) -> String {
        let id = Self::next_message_id();
        let card = UserMessageCard::new(id.clone(), content);
        self.messages.push(Rc::new(MessageItem::User(card)));
        self.mark_entrance();
        self.auto_scroll_bottom = true;
        id
    }

    /// Adds a user message carrying attached file names (chip display).
    pub fn add_user_message_with_attachments(
        &mut self,
        content: impl Into<String>,
        attachments: Vec<String>,
    ) -> String {
        let id = Self::next_message_id();
        let card = UserMessageCard::new(id.clone(), content).with_attachments(attachments);
        self.messages.push(Rc::new(MessageItem::User(card)));
        self.mark_entrance();
        self.auto_scroll_bottom = true;
        id
    }

    pub fn add_assistant_message(&mut self, content: impl Into<String>) -> String {
        let id = Self::next_message_id();
        let view = AssistantMessageView::new(id.clone(), content);
        self.messages.push(Rc::new(MessageItem::Assistant(view)));
        self.mark_entrance();
        self.auto_scroll_bottom = true;
        id
    }

    pub fn add_system_notice(&mut self, notice: impl Into<String>) {
        self.messages
            .push(Rc::new(MessageItem::SystemNotice(notice.into())));
        self.mark_entrance();
    }

    pub fn start_assistant_streaming(&mut self) -> String {
        let id = Self::next_message_id();
        let view = AssistantMessageView::new(id.clone(), "").with_streaming(true);
        self.messages.push(Rc::new(MessageItem::Assistant(view)));
        self.mark_entrance();
        self.is_streaming = true;
        self.auto_scroll_bottom = true;
        id
    }

    pub fn append_streaming_chunk(&mut self, chunk: &str) {
        if let Some(MessageItem::Assistant(assistant)) = self.last_mut_item() {
            assistant.content.push_str(chunk);
            self.mark_changed();
            self.auto_scroll_bottom = true;
        }
    }

    pub fn finish_streaming(&mut self) {
        if let Some(MessageItem::Assistant(assistant)) = self.last_mut_item() {
            assistant.finish_work(None);
        }
        self.is_streaming = false;
        self.mark_changed();
    }

    pub fn add_tool_call(&mut self, tool: ToolCallCard) {
        if let Some(MessageItem::Assistant(assistant)) = self.last_mut_item() {
            assistant.push_tool_call(tool);
            self.mark_changed();
        } else {
            let mut view = AssistantMessageView::new(Self::next_message_id(), "")
                .with_streaming(true)
                .with_tool_call(tool);
            view.work_expanded = true;
            self.messages.push(Rc::new(MessageItem::Assistant(view)));
            self.mark_entrance();
        }
    }

    pub fn update_tool_result(
        &mut self,
        call_id: &str,
        output: &str,
        is_error: bool,
        diff: Option<&str>,
    ) {
        let target = self.messages.iter().rposition(|msg| {
            matches!(
                msg.as_ref(),
                MessageItem::Assistant(assistant)
                    if assistant.tool_calls.iter().any(|t| t.call_id == call_id)
            )
        });
        let Some(index) = target else { return };
        if let Some(MessageItem::Assistant(assistant)) = self.get_mut_item(index) {
            for tool in &mut assistant.tool_calls {
                if tool.call_id == call_id {
                    tool.set_output(output, is_error);
                    if let Some(patch) = diff {
                        tool.diff = Some(crate::ui::diff_view::DiffView::from_patch(patch));
                    }
                    self.mark_changed();
                    return;
                }
            }
        }
    }

    /// Appends an approval card to the feed (approvals surface in the stream
    /// as well as the decision modal).
    pub fn add_approval_card(&mut self, card: ApprovalCard) {
        self.messages.push(Rc::new(MessageItem::Approval(card)));
        self.mark_entrance();
        self.auto_scroll_bottom = true;
    }

    pub fn add_clarify_card(&mut self, card: ClarifyCard) {
        self.messages.push(Rc::new(MessageItem::Clarify(card)));
        self.mark_entrance();
        self.auto_scroll_bottom = true;
    }

    pub fn add_plan_artifact(&mut self, card: PlanArtifactCard) {
        self.messages.push(Rc::new(MessageItem::PlanArtifact(card)));
        self.mark_entrance();
        self.auto_scroll_bottom = true;
    }

    /// Marks every card matching `approval_id` with the confirmed outcome.
    /// Returns true when at least one card was updated.
    pub fn update_approval_state(&mut self, approval_id: &str, state: ApprovalCardState) -> bool {
        let mut updated = false;
        for index in 0..self.messages.len() {
            let matches = matches!(
                self.messages[index].as_ref(),
                MessageItem::Approval(card) if card.approval_id == approval_id
            );
            if matches {
                if let Some(MessageItem::Approval(card)) = self.get_mut_item(index) {
                    card.state = state;
                }
                updated = true;
            }
        }
        if updated {
            self.mark_changed();
        }
        updated
    }

    pub fn clear(&mut self) {
        self.messages.clear();
        self.pending_entrances.clear();
        self.is_streaming = false;
        self.mark_changed();
    }

    /// Renders the full feed area: the 560px bottom-anchored scroll column,
    /// the 28px top fade, and the notice / empty / connecting states.
    ///
    /// `bars` carries per-assistant click handlers keyed by message id;
    /// `token_count` is the honest gauge total ("24.5k tokens") or `None`
    /// while unknown (hidden).
    pub fn render_scrolled(
        &mut self,
        theme: &HermesTheme,
        list_state: &ListState,
        bars: HashMap<String, ActionBarHandlers>,
        token_count: Option<String>,
        cx: &mut App,
        motion_owner: EntityId,
        approval_visuals: &HashMap<String, ApprovalVisual>,
        plan_handler: Option<PlanActionHandler>,
    ) -> Div {
        let messages = self.messages.clone();
        let item_at: Rc<dyn Fn(usize, &App) -> Option<Rc<MessageItem>>> =
            Rc::new(move |ix, _| messages.get(ix).cloned());
        let handlers_for: Rc<dyn Fn(&str, &App) -> ActionBarHandlers> =
            Rc::new(move |id, _| bars.get(id).cloned().unwrap_or_default());
        self.render_scrolled_inner(
            theme,
            list_state,
            item_at,
            handlers_for,
            token_count,
            cx,
            motion_owner,
            approval_visuals,
            plan_handler,
            &EmptyStateActions::default(),
        )
    }

    /// Zero-history-clone scrolled renderer used by `ChatView`: only visible
    /// list items read and materialize handlers as GPUI lays them out.
    pub fn render_scrolled_lazy(
        &mut self,
        theme: &HermesTheme,
        list_state: &ListState,
        item_at: Rc<dyn Fn(usize, &App) -> Option<Rc<MessageItem>>>,
        handlers_for: Rc<dyn Fn(&str, &App) -> ActionBarHandlers>,
        token_count: Option<String>,
        cx: &mut App,
        motion_owner: EntityId,
        approval_visuals: &HashMap<String, ApprovalVisual>,
        plan_handler: Option<PlanActionHandler>,
    ) -> Div {
        self.render_scrolled_inner(
            theme,
            list_state,
            item_at,
            handlers_for,
            token_count,
            cx,
            motion_owner,
            approval_visuals,
            plan_handler,
            &EmptyStateActions::default(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render_scrolled_lazy_with_empty(
        &mut self,
        theme: &HermesTheme,
        list_state: &ListState,
        item_at: Rc<dyn Fn(usize, &App) -> Option<Rc<MessageItem>>>,
        handlers_for: Rc<dyn Fn(&str, &App) -> ActionBarHandlers>,
        token_count: Option<String>,
        cx: &mut App,
        motion_owner: EntityId,
        approval_visuals: &HashMap<String, ApprovalVisual>,
        plan_handler: Option<PlanActionHandler>,
        empty_actions: &EmptyStateActions,
    ) -> Div {
        self.render_scrolled_inner(
            theme,
            list_state,
            item_at,
            handlers_for,
            token_count,
            cx,
            motion_owner,
            approval_visuals,
            plan_handler,
            empty_actions,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_scrolled_inner(
        &mut self,
        theme: &HermesTheme,
        list_state: &ListState,
        item_at: Rc<dyn Fn(usize, &App) -> Option<Rc<MessageItem>>>,
        handlers_for: Rc<dyn Fn(&str, &App) -> ActionBarHandlers>,
        token_count: Option<String>,
        cx: &mut App,
        motion_owner: EntityId,
        approval_visuals: &HashMap<String, ApprovalVisual>,
        plan_handler: Option<PlanActionHandler>,
        empty_actions: &EmptyStateActions,
    ) -> Div {
        let pending_entrances = std::mem::take(&mut self.pending_entrances);
        let entrance_policy = motion::MotionSystem::policy(cx);
        let approval_visuals = approval_visuals.clone();
        let plan_handler = plan_handler.clone();
        let review_handler = empty_actions.on_review_approval.clone();
        let reviewable = Rc::clone(&empty_actions.reviewable_approvals);
        let review_for = move |approval_id: &str| -> Option<ApprovalReviewHandler> {
            reviewable
                .contains(approval_id)
                .then(|| review_handler.clone())
                .flatten()
        };
        let mut root = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden();

        // Reconnect notice: inline above the feed while the supervised
        // reconnect with backoff is in progress or failed.
        if let Some(notice) = &self.reconnect_notice {
            let mut banner = div()
                .rounded(px(crate::theme::RadiusTokens::CHIP))
                .bg(theme.mockup_diff_del_bg)
                .px_3()
                .py(theme.space(6.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(10.0))
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(theme.rose_fg())
                .child(notice.clone());
            if let Some(on_retry) = &empty_actions.on_retry_connect {
                let on_retry = on_retry.clone();
                banner = banner.child(
                    div()
                        .id("feed_reconnect_retry")
                        .debug_selector(|| "feed_reconnect_retry".to_string())
                        .px(theme.space(8.0))
                        .py(theme.space(2.0))
                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                        .bg(theme.mockup_pill)
                        .border_1()
                        .border_color(theme.mockup_border_strong)
                        .text_color(theme.mockup_text)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme.mockup_pill_hover))
                        .on_click(move |event, window, cx| on_retry(event, window, cx))
                        .child("Retry now"),
                );
            }
            root = root.child(div().w_full().flex().justify_center().pb_2().child(banner));
        }

        let count = self.messages.len();
        let list_theme = theme.clone();
        let token_count = token_count.clone();
        let find_highlight = self.find_highlight.clone();

        let area = div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .items_center()
            .px(theme.space(FEED_GUTTER))
            .pt(theme.space(FEED_PAD_TOP))
            .on_children_prepainted(|children, _window, cx| {
                if let Some(probe) = cx.try_global::<FeedPaintProbe>() {
                    if let Some(fade) = children.last() {
                        probe.0.lock().unwrap().push(*fade);
                    }
                }
            });

        let mut column = div()
            .debug_selector(|| "feed_column".to_string())
            .w_full()
            .max_w(px(FEED_COLUMN_WIDTH))
            .min_w_0()
            .h_full()
            .flex()
            .flex_col();

        if self.messages.is_empty() && !self.is_connecting {
            column = column.child(render_empty_state(
                theme,
                &self.empty_context,
                empty_actions,
            ));
        } else if self.is_connecting {
            let spinner_el: AnyElement = if motion::MotionSystem::is_reduced(cx) {
                div()
                    .font_family(theme.font_sans()[0].clone())
                    .text_size(theme.font(MockupTypeScale::SPINNER_SIZE))
                    .text_color(theme.accent_blue())
                    .child(motion::spinner_frame(Duration::ZERO).to_string())
                    .into_any_element()
            } else {
                div()
                    .font_family(theme.font_sans()[0].clone())
                    .text_size(theme.font(MockupTypeScale::SPINNER_SIZE))
                    .text_color(theme.accent_blue())
                    .with_animation(
                        "feed_connect_spin",
                        Animation::new(motion::SPIN_PERIOD).repeat(),
                        |el, phase| {
                            let elapsed =
                                Duration::from_secs_f32(phase * motion::SPIN_PERIOD.as_secs_f32());
                            el.child(motion::spinner_frame(elapsed).to_string())
                        },
                    )
                    .into_any_element()
            };
            column = column.child(
                div()
                    .debug_selector(|| "feed_loading_skeleton".to_string())
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(theme.space(12.0))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(460.0))
                            .flex()
                            .flex_col()
                            .gap(theme.space(8.0))
                            .child(
                                div()
                                    .ml_auto()
                                    .w(px(180.0))
                                    .h(px(28.0))
                                    .rounded(px(crate::theme::RadiusTokens::PANEL))
                                    .bg(theme.mockup_surface),
                            )
                            .child(
                                div()
                                    .w(px(340.0))
                                    .h(px(14.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .bg(theme.mockup_surface),
                            )
                            .child(
                                div()
                                    .w(px(260.0))
                                    .h(px(14.0))
                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                    .bg(theme.mockup_surface),
                            ),
                    )
                    .child(spinner_el)
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .text_color(theme.mockup_text_muted)
                            .child("Connecting to session…"),
                    ),
            );
        } else {
            let list = list(list_state.clone(), move |ix, window, cx| {
                let theme = list_theme.clone();
                let current = item_at(ix, cx);
                let current = current.as_deref();
                let entrance_id = match current {
                    Some(MessageItem::User(card)) => format!("user_{}", card.id),
                    Some(MessageItem::Assistant(view)) => format!("assistant_{}", view.id),
                    Some(MessageItem::SystemNotice(notice)) => {
                        format!("notice_{}_{ix}", motion::slot(notice.as_str()))
                    }
                    Some(MessageItem::Approval(card)) => format!("approval_{}", card.approval_id),
                    Some(MessageItem::Clarify(card)) => {
                        format!("clarify_{}", card.request.clarify_id)
                    }
                    Some(MessageItem::PlanArtifact(card)) => {
                        format!("plan_{}", card.instance_id())
                    }
                    None => format!("empty_{ix}"),
                };
                let item: Div = match current {
                    Some(MessageItem::User(card)) => {
                        let handlers = handlers_for(&card.id, cx);
                        let mut row = card.render_with_handlers(
                            &theme,
                            handlers.copy_payload.as_ref(),
                            handlers.edit_prompt.as_ref(),
                            handlers.on_error.as_ref(),
                        );
                        if let Some(on_ctx) = handlers.context_menu.clone() {
                            row =
                                row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                    cx.stop_propagation();
                                    on_ctx(event.position, window, cx);
                                });
                        }
                        row
                    }
                    Some(MessageItem::Assistant(view)) => {
                        let handlers = handlers_for(&view.id, cx);
                        let mut row = view.render_with_action_bar_motion(
                            &theme,
                            Some(&handlers),
                            token_count.clone(),
                            window,
                            cx,
                            motion_owner,
                        );
                        if let Some(on_ctx) = handlers.context_menu.clone() {
                            row =
                                row.on_mouse_down(MouseButton::Right, move |event, window, cx| {
                                    cx.stop_propagation();
                                    on_ctx(event.position, window, cx);
                                });
                        }
                        row
                    }
                    Some(MessageItem::SystemNotice(notice)) => div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .line_height(px(MockupTypeScale::CHIP_LINE_HEIGHT))
                        .text_color(theme.mockup_text_dim)
                        .child(notice.clone()),
                    Some(MessageItem::Approval(card)) => {
                        if let Some(visual) = approval_visuals.get(&card.approval_id) {
                            let key = motion::SpringKey::for_slot(
                                motion_owner,
                                "approval_state",
                                motion::slot(&card.approval_id),
                            );
                            card.render_motion(
                                &theme,
                                *visual,
                                motion::MotionSystem::value_or(cx, key, 1.0),
                                review_for(&card.approval_id),
                            )
                        } else {
                            card.render_with_review(&theme, review_for(&card.approval_id))
                        }
                    }
                    Some(MessageItem::Clarify(card)) => card.render(&theme),
                    Some(MessageItem::PlanArtifact(card)) => {
                        card.render(&theme, plan_handler.as_ref())
                    }
                    None => div(),
                };
                let item: AnyElement = if pending_entrances.contains(&ix) {
                    let policy = entrance_policy;
                    let reduced = policy.is_reduced();
                    let preset = policy.preset(motion::MotionKind::Opacity, motion::SMOOTH);
                    let duration = policy.duration(
                        motion::MotionKind::Opacity,
                        std::time::Duration::from_secs_f32(motion::SMOOTH.duration),
                    );
                    let anim_theme = theme.clone();
                    item.with_animation(
                        ElementId::Name(SharedString::from(format!("feed_entrance_{entrance_id}"))),
                        Animation::new(duration),
                        move |element, phase| {
                            let progress = motion::spring_easing(preset, phase);
                            if reduced {
                                element.opacity(progress)
                            } else {
                                element
                                    .opacity(progress)
                                    .mt(anim_theme.space(motion::REVEAL_RISE * (1.0 - progress)))
                            }
                        },
                    )
                    .into_any_element()
                } else {
                    item.into_any_element()
                };
                let item: AnyElement = if let Some(highlight) = &find_highlight {
                    if highlight.active_row == Some(ix) {
                        div()
                            .debug_selector(|| "feed_find_active_match".to_string())
                            .w_full()
                            .rounded(px(crate::theme::RadiusTokens::CHIP))
                            .border_l_2()
                            .border_color(theme.accent_blue())
                            .bg(gpui::Hsla::from(theme.accent_blue()).opacity(0.08))
                            .pl(theme.space(10.0))
                            .py(theme.space(4.0))
                            .child(item)
                            .into_any_element()
                    } else if highlight.matched_rows.contains(&ix) {
                        div()
                            .debug_selector(move || format!("feed_find_match_{ix}"))
                            .w_full()
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .border_l_2()
                            .border_color(gpui::Hsla::from(theme.accent_blue()).opacity(0.45))
                            .pl(theme.space(10.0))
                            .child(item)
                            .into_any_element()
                    } else {
                        item
                    }
                } else {
                    item
                };
                if ix + 1 >= count {
                    div()
                        .pb(theme.space(FEED_FADE_HEIGHT + 8.0))
                        .child(item)
                        .into_any_element()
                } else {
                    div()
                        .pb(theme.space(FEED_GAP))
                        .child(item)
                        .into_any_element()
                }
            });
            column = column.child(list.flex_1());
        }

        let area = area
            .child(column)
            .child(bottom_fade_overlay(theme))
            .child(fade_overlay(theme));

        root.child(area)
    }

    /// Legacy static render (no list, no handlers) used by the shell's
    /// non-session surfaces.
    pub fn render(&self, theme: &HermesTheme) -> Div {
        self.render_inner(theme)
    }

    fn render_inner(&self, theme: &HermesTheme) -> Div {
        let mut feed_container = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space(FEED_GAP))
            .p_4()
            .overflow_y_hidden();

        if let Some(notice) = &self.reconnect_notice {
            feed_container = feed_container.child(
                div().w_full().flex().justify_center().child(
                    div()
                        .rounded(px(crate::theme::RadiusTokens::CHIP))
                        .bg(theme.mockup_diff_del_bg)
                        .px_3()
                        .py(theme.space(6.0))
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.rose_fg())
                        .child(notice.clone()),
                ),
            );
        }

        if self.messages.is_empty() {
            if self.is_connecting {
                return feed_container.child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .justify_center()
                        .gap(theme.space(10.0))
                        .child(
                            div()
                                .font_family(theme.font_sans()[0].clone())
                                .text_size(theme.font(MockupTypeScale::SPINNER_SIZE))
                                .text_color(theme.accent_blue())
                                .child(motion::spinner_frame(Duration::ZERO).to_string()),
                        )
                        .child(
                            div()
                                .text_size(theme.font(13.0))
                                .text_color(theme.mockup_text_muted)
                                .child("Connecting to session…"),
                        ),
                );
            }
            return feed_container.child(render_empty_state(
                theme,
                &self.empty_context,
                &EmptyStateActions::default(),
            ));
        }

        for item in self.iter_items() {
            match item {
                MessageItem::User(card) => {
                    feed_container = feed_container.child(card.render(theme));
                }
                MessageItem::Assistant(view) => {
                    feed_container = feed_container.child(view.render(theme));
                }
                MessageItem::SystemNotice(notice) => {
                    feed_container = feed_container.child(
                        div()
                            .w_full()
                            .flex()
                            .justify_center()
                            .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                            .line_height(px(MockupTypeScale::CHIP_LINE_HEIGHT))
                            .text_color(theme.mockup_text_dim)
                            .child(notice.clone()),
                    );
                }
                MessageItem::Approval(card) => {
                    feed_container = feed_container.child(card.render(theme));
                }
                MessageItem::Clarify(card) => {
                    feed_container = feed_container.child(card.render(theme));
                }
                MessageItem::PlanArtifact(card) => {
                    feed_container = feed_container.child(card.render(theme, None));
                }
            }
        }

        feed_container
    }
}

/// The 28px canvas-to-transparent fade painted across the feed's top edge.
/// Painted last so it sits above the scrolling content; it has no hitbox, so
/// clicks and scroll wheel pass through to the feed.
pub fn fade_overlay(theme: &HermesTheme) -> Div {
    let (opaque, transparent) = feed_fade_stops(theme.mockup_canvas);
    div()
        .absolute()
        .top_0()
        .left_0()
        .right_0()
        .h(px(FEED_FADE_HEIGHT))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(opaque, 0.0),
            linear_color_stop(transparent, 1.0),
        ))
}

/// Bottom-edge canvas fade gradient so scrolled chat content dissolves smoothly
/// into the composer/context area instead of hard-clipping.
pub fn bottom_fade_overlay(theme: &HermesTheme) -> Div {
    let (opaque, transparent) = feed_fade_stops(theme.mockup_canvas);
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(FEED_FADE_HEIGHT + 8.0))
        .bg(linear_gradient(
            180.0,
            linear_color_stop(transparent, 0.0),
            linear_color_stop(opaque, 1.0),
        ))
}

/// Resolves project-aware empty-state headline, subtitle, and suggested next actions.
pub fn empty_state_copy_and_suggestions(
    ctx: &EmptyStateContext,
) -> (String, String, Vec<(&'static str, Option<&'static str>)>) {
    if ctx.has_project {
        let project = if ctx.project_name.trim().is_empty() {
            "this project".to_string()
        } else {
            ctx.project_name.trim().to_string()
        };
        let branch = ctx.git_branch.trim();
        let has_branch = !branch.is_empty() && branch != "…" && branch != "no git";
        let subtitle = match (has_branch, ctx.diff_stats) {
            (true, Some((adds, dels))) if adds + dels > 0 => format!(
                "On branch {branch} · +{adds} \u{2212}{dels} uncommitted — pick a starting point or ask below."
            ),
            (true, _) => format!(
                "On branch {branch} — ask for a plan, inspect files, or run checks."
            ),
            (false, _) => "Ask for a plan, investigate a change, or hand off a concrete task.".to_string(),
        };
        let first_action = if ctx.diff_stats.is_some_and(|(a, d)| a + d > 0) {
            (
                "Review local changes",
                Some("Inspect the current uncommitted git diff, highlight risks, and check for missing tests."),
            )
        } else {
            (
                "Map this codebase",
                Some("Explore this repository's structure, key modules, and entry points."),
            )
        };
        let suggestions = vec![
            first_action,
            (
                "Draft an implementation plan",
                Some("Help me design a step-by-step plan before making edits."),
            ),
            (
                "Run checks & summarize",
                Some("Run the project's test suite or build checks and summarize any failures."),
            ),
        ];
        (format!("Work in {project}"), subtitle, suggestions)
    } else {
        (
            "No project selected".to_string(),
            "Open a folder to ground commands and edits, or start a standalone conversation."
                .to_string(),
            vec![
                ("Open project folder", None),
                (
                    "Draft a plan",
                    Some("Help me break down a problem into concrete implementation steps."),
                ),
                (
                    "Debug an error",
                    Some("Help me diagnose an error or stack trace."),
                ),
            ],
        )
    }
}

/// Renders the contextual empty feed screen with next-action starter chips.
pub fn render_empty_state(
    theme: &HermesTheme,
    ctx: &EmptyStateContext,
    actions: &EmptyStateActions,
) -> Div {
    let (heading, subtitle, suggestions) = empty_state_copy_and_suggestions(ctx);
    let mut chips = div()
        .w_full()
        .max_w(px(480.0))
        .pt(theme.space(8.0))
        .flex()
        .flex_wrap()
        .justify_center()
        .gap(theme.space(8.0));
    for (idx, (label, prompt)) in suggestions.into_iter().enumerate() {
        let mut chip = div()
            .id(("empty_action_chip", idx))
            .px(theme.space(12.0))
            .py(theme.space(7.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .text_size(theme.font(12.5))
            .text_color(theme.mockup_text_muted)
            .cursor_pointer()
            .hover(|s| {
                s.bg(theme.mockup_row_hover)
                    .border_color(theme.mockup_border_strong)
                    .text_color(theme.mockup_text)
            })
            .child(label);
        if let Some(prompt_text) = prompt {
            if let Some(on_prompt) = &actions.on_starter_prompt {
                let on_prompt = on_prompt.clone();
                let owned = prompt_text.to_string();
                chip = chip.on_click(move |event, window, cx| {
                    on_prompt(owned.clone(), event, window, cx);
                });
            }
        } else if let Some(on_add) = &actions.on_add_project {
            let on_add = on_add.clone();
            chip = chip.on_click(move |event, window, cx| on_add(event, window, cx));
        }
        chips = chips.child(chip);
    }

    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(theme.space(10.0))
        .child(
            div()
                .text_size(theme.font(19.0))
                .line_height(theme.line_height(26.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.mockup_text_bright)
                .child(heading),
        )
        .child(
            div()
                .max_w(px(420.0))
                .text_center()
                .text_size(theme.font(14.0))
                .line_height(theme.line_height(21.0))
                .text_color(theme.mockup_text_dim)
                .child(subtitle),
        )
        .child(chips)
}

#[cfg(test)]
mod tests {
    #[core::prelude::v1::test]
    fn risk_badge_reads_in_plain_language() {
        assert_eq!(super::risk_badge_label("r3"), "High risk · R3");
        assert_eq!(super::risk_badge_label("R4"), "Critical · R4");
        assert_eq!(super::risk_badge_label(""), "Risk");
        assert_eq!(super::risk_badge_label("custom"), "CUSTOM");
    }

    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_feed_streaming_and_append() {
        let mut feed = MessageFeed::new();
        assert!(feed.is_empty());

        let user_id = feed.add_user_message("Hello, HEX!");
        assert_eq!(feed.len(), 1);
        assert!(user_id.starts_with("msg_"));

        let assistant_id = feed.start_assistant_streaming();
        assert_eq!(feed.len(), 2);
        assert!(feed.is_streaming);

        feed.append_streaming_chunk("I am ready ");
        feed.append_streaming_chunk("to assist you.");
        feed.finish_streaming();

        assert!(!feed.is_streaming);
        if let MessageItem::Assistant(assistant) = feed.messages[1].as_ref() {
            assert_eq!(assistant.id, assistant_id);
            assert_eq!(assistant.content, "I am ready to assist you.");
            assert!(!assistant.is_streaming);
        } else {
            panic!("Expected Assistant message");
        }
    }

    #[test]
    fn streaming_revision_tracks_only_the_active_row() {
        let mut feed = MessageFeed::new();
        feed.add_user_message("Hello");
        let initial_revision = feed.revision();
        feed.start_assistant_streaming();
        assert_eq!(feed.streaming_row_index(), Some(1));
        let streaming_revision = feed.revision();
        assert!(streaming_revision > initial_revision);

        feed.append_streaming_chunk("First");
        assert!(feed.revision() > streaming_revision);
        assert_eq!(feed.streaming_row_index(), Some(1));

        feed.finish_streaming();
        assert_eq!(feed.streaming_row_index(), None);
    }

    #[test]
    fn test_removing_a_placeholder_shifts_pending_entrances() {
        let mut feed = MessageFeed::new();
        feed.add_user_message("Hello");
        feed.start_assistant_streaming();
        feed.add_system_notice("No response");
        assert_eq!(feed.pending_entrances, HashSet::from([0, 1, 2]));

        feed.remove_message_at(1);

        assert_eq!(feed.len(), 2);
        assert_eq!(feed.pending_entrances, HashSet::from([0, 1]));
        assert!(matches!(
            feed.messages[1].as_ref(),
            MessageItem::SystemNotice(_)
        ));
    }

    #[test]
    fn test_only_new_feed_rows_request_an_entrance() {
        let mut feed = MessageFeed::new();
        feed.add_user_message("Hello");
        feed.start_assistant_streaming();
        assert_eq!(feed.pending_entrances, HashSet::from([0, 1]));

        feed.append_streaming_chunk("first");
        feed.append_streaming_chunk(" second");
        feed.finish_streaming();
        assert_eq!(feed.pending_entrances, HashSet::from([0, 1]));

        let restored = MessageFeed::with_messages(feed.messages.clone());
        assert!(restored.pending_entrances.is_empty());

        feed.pending_entrances.clear();
        feed.append_streaming_chunk(" third");
        assert!(feed.pending_entrances.is_empty());
    }

    #[test]
    fn test_crossfade_snapshot_does_not_replay_entrances() {
        let mut feed = MessageFeed::new();
        feed.add_user_message("Hello");
        feed.start_assistant_streaming();
        assert_eq!(feed.pending_entrances, HashSet::from([0, 1]));

        let snapshot = feed.snapshot_without_entrances();

        assert!(snapshot.pending_entrances.is_empty());
        assert_eq!(snapshot.messages, feed.messages);
        assert_eq!(feed.pending_entrances, HashSet::from([0, 1]));
    }

    #[test]
    fn test_feed_fade_stops_run_canvas_to_transparent() {
        let canvas = gpui::rgb(0x141414);
        let (opaque, transparent) = feed_fade_stops(canvas);
        let opaque_rgb: gpui::Rgba = gpui::Rgba::from(opaque);
        let transparent_rgb: gpui::Rgba = gpui::Rgba::from(transparent);
        assert_eq!((opaque_rgb.r * 255.0).round() as u8, 0x14);
        assert_eq!((opaque_rgb.g * 255.0).round() as u8, 0x14);
        assert_eq!((opaque_rgb.b * 255.0).round() as u8, 0x14);
        assert!((opaque.a - 1.0).abs() < 1e-4);
        assert!(transparent.a.abs() < 1e-4);
        // Same hue, only alpha differs.
        assert_eq!(opaque_rgb.r, transparent_rgb.r);
        assert_eq!(opaque_rgb.g, transparent_rgb.g);
        assert_eq!(opaque_rgb.b, transparent_rgb.b);
    }

    #[test]
    fn empty_state_copy_adapts_to_project_and_diff_state() {
        let no_proj = EmptyStateContext::default();
        let (h, _, actions) = empty_state_copy_and_suggestions(&no_proj);
        assert_eq!(h, "No project selected");
        assert_eq!(actions[0].0, "Open project folder");
        assert!(actions[0].1.is_none());

        let dirty_proj = EmptyStateContext {
            has_project: true,
            project_name: "Hex-App".into(),
            git_branch: "main".into(),
            diff_stats: Some((24, 5)),
        };
        let (h2, s2, actions2) = empty_state_copy_and_suggestions(&dirty_proj);
        assert_eq!(h2, "Work in Hex-App");
        assert!(s2.contains("On branch main"));
        assert!(s2.contains("+24"));
        assert_eq!(actions2[0].0, "Review local changes");
    }
}
