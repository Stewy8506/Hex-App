//! Cloud tasks destination: queue encrypted work, watch status, cancel runs.

use std::rc::Rc;

use gpui::prelude::{FluentBuilder, InteractiveElement, Styled};
use gpui::*;
use hex_protocol::models::{CloudTaskSubmitParams, CloudTaskSummary};

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace as text_backspace, button, delete as text_delete, insert_text, move_horizontal,
    move_to_edge, select_all, text_field, ButtonTone, ModalClickHandler,
};

pub const PRIORITIES: [(&str, &str); 3] = [
    ("interactive", "Interactive"),
    ("standard", "Standard"),
    ("batch", "Batch"),
];
pub const WALL_PRESETS: [(u32, &str); 4] =
    [(300, "5m"), (900, "15m"), (1800, "30m"), (3600, "60m")];
pub const TOKEN_PRESETS: [(u32, &str); 4] = [
    (50_000, "50k"),
    (200_000, "200k"),
    (500_000, "500k"),
    (1_000_000, "1M"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskField {
    Payload,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskAction {
    Refresh,
    OpenAccount,
    BeginSubmit,
    CancelDraft,
    Submit,
    SetPriority(String),
    SetWall(u32),
    SetTokens(u32),
    ToggleNetwork,
    CancelTask(String),
    ConfirmCancel,
    DismissCancel,
}

pub type TaskActionHandler = Rc<dyn Fn(TaskAction, &ClickEvent, &mut Window, &mut App)>;
pub type TaskFieldHandler = Rc<dyn Fn(TaskField, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloudTaskDraft {
    pub payload_ref: String,
    pub priority: String,
    pub wall_seconds: u32,
    pub max_tokens: u32,
    pub allow_network: bool,
    pub cursor: usize,
    pub anchor: usize,
}

impl Default for CloudTaskDraft {
    fn default() -> Self {
        Self {
            payload_ref: String::new(),
            priority: "standard".to_string(),
            wall_seconds: 900,
            max_tokens: 200_000,
            allow_network: false,
            cursor: 0,
            anchor: 0,
        }
    }
}

impl CloudTaskDraft {
    fn payload_valid(&self) -> bool {
        let reference = self.payload_ref.trim();
        let Some(body) = reference
            .strip_prefix("r2://")
            .or_else(|| reference.strip_prefix("s3://"))
        else {
            return false;
        };
        // Require a bucket/object shape: `r2://bucket/key` with no whitespace
        // in either segment.
        let (bucket, object) = match body.split_once('/') {
            Some(parts) => parts,
            None => return false,
        };
        !bucket.is_empty() && !object.is_empty() && !reference.chars().any(char::is_whitespace)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CloudTasksView {
    pub tasks: Vec<CloudTaskSummary>,
    pub loaded: bool,
    pub busy: bool,
    pub pending_foreground: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub signed_in: bool,
    pub account_key: Option<String>,
    pub draft: Option<CloudTaskDraft>,
    pub draft_id: u64,
    next_draft_id: u64,
    pub confirm_cancel: Option<String>,
}

impl Default for CloudTasksView {
    fn default() -> Self {
        Self::new()
    }
}

impl CloudTasksView {
    pub fn new() -> Self {
        Self {
            tasks: Vec::new(),
            loaded: false,
            busy: false,
            pending_foreground: false,
            error: None,
            status: None,
            signed_in: false,
            account_key: None,
            draft: None,
            draft_id: 0,
            next_draft_id: 0,
            confirm_cancel: None,
        }
    }

    pub fn set_signed_in(&mut self, signed_in: bool) {
        self.signed_in = signed_in;
        if !signed_in {
            self.draft = None;
            self.confirm_cancel = None;
        }
    }

    /// Updates the current cloud account identity; returns true when the
    /// account changed so the caller can invalidate in-flight RPCs.
    pub fn set_account(&mut self, account: Option<String>) -> bool {
        let changed = self.account_key != account;
        if changed {
            self.account_key = account.clone();
            self.tasks.clear();
            self.loaded = false;
            self.busy = false;
            self.pending_foreground = false;
            self.error = None;
            self.status = None;
            self.draft = None;
            self.confirm_cancel = None;
        }
        self.set_signed_in(account.is_some());
        changed
    }

    pub fn clear_feedback(&mut self) {
        self.error = None;
        self.status = None;
    }

    pub fn begin_load(&mut self) {
        self.busy = true;
        self.pending_foreground = true;
        self.error = None;
    }

    pub fn finish_load(&mut self, tasks: Vec<CloudTaskSummary>) {
        self.tasks = tasks;
        self.loaded = true;
        self.busy = false;
        self.pending_foreground = false;
        self.error = None;
    }

    /// Applies a background poll without clearing foreground submit/cancel
    /// busy or error state.
    pub fn finish_quiet_load(&mut self, tasks: Vec<CloudTaskSummary>) {
        self.tasks = tasks;
        self.loaded = true;
        if !self.pending_foreground {
            self.busy = false;
            self.error = None;
        }
    }

    pub fn fail(&mut self, message: String) {
        self.busy = false;
        self.pending_foreground = false;
        self.error = Some(message);
        self.status = None;
    }

    pub fn open_draft(&mut self) {
        if self.busy || !self.signed_in {
            return;
        }
        self.confirm_cancel = None;
        self.error = None;
        self.status = None;
        self.next_draft_id = self.next_draft_id.wrapping_add(1);
        self.draft_id = self.next_draft_id;
        self.draft = Some(CloudTaskDraft::default());
    }

    pub fn close_draft(&mut self) -> bool {
        if self.busy {
            return false;
        }
        let had_draft = self.draft.take().is_some();
        if had_draft {
            self.error = None;
        }
        had_draft
    }

    pub fn begin_submit(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.busy = true;
        self.pending_foreground = true;
        self.error = None;
        self.status = Some("Queuing cloud task…".to_string());
        true
    }

    pub fn finish_submit(&mut self, task: CloudTaskSummary) {
        self.busy = false;
        self.pending_foreground = false;
        self.draft = None;
        self.error = None;
        self.status = Some(format!("Queued {}.", task.task_id));
        self.upsert_task(task);
    }

    /// Reconciles a completed submit even if Tasks was hidden while the RPC
    /// ran: clears `draft` only when `submitted_draft_id` still matches so a
    /// replacement draft is preserved.
    pub fn finish_submit_for_draft(
        &mut self,
        submitted_draft_id: u64,
        task: CloudTaskSummary,
        update_feedback: bool,
    ) {
        if self.draft.is_some() && self.draft_id == submitted_draft_id {
            self.draft = None;
        }
        if update_feedback {
            self.busy = false;
            self.pending_foreground = false;
            self.error = None;
            self.status = Some(format!("Queued {}.", task.task_id));
        }
        self.upsert_task(task);
    }

    pub fn begin_cancel(&mut self, task_id: &str) {
        self.busy = true;
        self.pending_foreground = true;
        self.error = None;
        self.status = Some(format!("Requesting cancellation for {task_id}…"));
    }

    pub fn finish_cancel(&mut self, task: CloudTaskSummary) {
        self.busy = false;
        self.pending_foreground = false;
        self.error = None;
        self.status = Some(if task.cancel_requested {
            format!("Cancellation requested for {}.", task.task_id)
        } else {
            format!("{} finished before cancellation.", task.task_id)
        });
        self.upsert_task(task);
    }

    pub fn upsert_task(&mut self, task: CloudTaskSummary) {
        if let Some(existing) = self
            .tasks
            .iter_mut()
            .find(|row| row.task_id == task.task_id)
        {
            *existing = task;
        } else {
            self.tasks.insert(0, task);
        }
    }

    pub fn request_cancel(&mut self, task_id: String) {
        if self.busy {
            return;
        }
        self.confirm_cancel = Some(task_id);
    }

    pub fn dismiss_confirm(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.confirm_cancel.take().is_some()
    }

    pub fn set_priority(&mut self, priority: &str) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            draft.priority = priority.to_string();
        }
    }

    pub fn set_wall(&mut self, seconds: u32) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            draft.wall_seconds = seconds;
        }
    }

    pub fn set_tokens(&mut self, tokens: u32) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            draft.max_tokens = tokens;
        }
    }

    pub fn toggle_network(&mut self) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            draft.allow_network = !draft.allow_network;
        }
    }

    pub fn insert_text(&mut self, text: &str) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            insert_text(
                &mut draft.payload_ref,
                &mut draft.cursor,
                &mut draft.anchor,
                text,
            );
        }
    }

    pub fn backspace(&mut self) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            text_backspace(&mut draft.payload_ref, &mut draft.cursor, &mut draft.anchor);
        }
    }

    pub fn delete(&mut self) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            text_delete(&mut draft.payload_ref, &mut draft.cursor, &mut draft.anchor);
        }
    }

    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            move_horizontal(
                &draft.payload_ref,
                &mut draft.cursor,
                &mut draft.anchor,
                delta,
                selecting,
            );
        }
    }

    pub fn move_cursor_to_edge(&mut self, end: bool, selecting: bool) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            move_to_edge(
                &draft.payload_ref,
                &mut draft.cursor,
                &mut draft.anchor,
                end,
                selecting,
            );
        }
    }

    pub fn select_all_draft(&mut self) {
        if self.busy {
            return;
        }
        if let Some(draft) = &mut self.draft {
            select_all(&draft.payload_ref, &mut draft.cursor, &mut draft.anchor);
        }
    }

    pub fn focus(&mut self) {
        if let Some(draft) = &mut self.draft {
            draft.cursor = draft.cursor.min(draft.payload_ref.len());
            draft.anchor = draft.anchor.min(draft.payload_ref.len());
        }
        self.confirm_cancel = None;
    }

    pub fn handle_key(&mut self, key: &str, text: Option<&str>) -> bool {
        self.handle_key_with_modifiers(key, text, false, false)
    }

    pub fn handle_key_with_modifiers(
        &mut self,
        key: &str,
        text: Option<&str>,
        shift: bool,
        platform: bool,
    ) -> bool {
        if self.draft.is_none() {
            return true;
        }
        if platform && key == "a" {
            self.select_all_draft();
            return true;
        }
        if platform {
            return false;
        }
        match key {
            "backspace" => self.backspace(),
            "delete" => self.delete(),
            "left" | "arrowleft" => self.move_cursor(-1, shift),
            "right" | "arrowright" => self.move_cursor(1, shift),
            "home" => self.move_cursor_to_edge(false, shift),
            "end" => self.move_cursor_to_edge(true, shift),
            "tab" | "enter" | "escape" => {}
            _ => {
                if let Some(text) = text {
                    self.insert_text(text);
                }
            }
        }
        true
    }

    pub fn draft_params(&self) -> Result<CloudTaskSubmitParams, String> {
        let draft = self
            .draft
            .as_ref()
            .ok_or_else(|| "Open a task draft first.".to_string())?;
        let reference = draft.payload_ref.trim();
        if reference.is_empty() {
            return Err("Payload reference must be an r2:// or s3:// object reference.".into());
        }
        if !draft.payload_valid() {
            return Err(
                "Payload reference must be r2://bucket/object or s3://bucket/object.".into(),
            );
        }
        if reference.contains('\0') {
            return Err("Payload reference cannot contain NUL characters.".into());
        }
        let mut params = CloudTaskSubmitParams::new(reference.to_string());
        params.priority = draft.priority.clone();
        params.max_wall_seconds = draft.wall_seconds;
        params.max_tokens = draft.max_tokens;
        params.allow_network = draft.allow_network;
        Ok(params)
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        on_action: TaskActionHandler,
        on_field: TaskFieldHandler,
    ) -> Div {
        let mut content = div()
            .id("cloud_tasks_scroll")
            .size_full()
            .overflow_y_scroll()
            .bg(theme.mockup_canvas)
            .p(theme.space(28.0))
            .flex()
            .flex_col()
            .gap(theme.space(20.0))
            .child(self.render_header(theme))
            .child(self.render_actions(theme, &on_action));

        if !self.signed_in {
            content = content.child(self.render_signed_out(theme, &on_action));
        } else {
            if let Some(draft) = &self.draft {
                content = content.child(self.render_draft(draft, theme, &on_action, &on_field));
            }
            if let Some(error) = &self.error {
                content = content.child(
                    div()
                        .p(theme.space(12.0))
                        .rounded(px(crate::theme::RadiusTokens::ROW))
                        .border_1()
                        .border_color(theme.rose_fg())
                        .text_color(theme.rose_fg())
                        .text_size(theme.font(13.0))
                        .child(error.clone()),
                );
            }
            if let Some(status) = &self.status {
                content = content.child(
                    div()
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text_muted)
                        .child(status.clone()),
                );
            }
            content = content.child(self.render_queue(theme, &on_action));
        }

        div().size_full().child(content)
    }

    fn render_header(&self, theme: &HermesTheme) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(theme.space(6.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(theme.space(10.0))
                    .child(div().text_color(theme.accent_blue).child(icon_svg("bolt", 16.0)))
                    .child(
                        div()
                            .text_size(theme.font(24.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.mockup_text)
                            .child("Cloud Tasks"),
                    ),
            )
            .child(
                div()
                    .text_size(theme.font(13.0))
                    .text_color(theme.mockup_text_muted)
                    .child(
                        "Queue long-running work on HEX cloud. Payloads stay in encrypted object storage; this desktop only handles references, limits, and status.",
                    ),
            )
    }

    fn render_actions(&self, theme: &HermesTheme, on_action: &TaskActionHandler) -> Div {
        let refresh = on_action.clone();
        let new_task = on_action.clone();
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(8.0))
            .child(button(
                "Refresh",
                ButtonTone::Neutral,
                self.signed_in && !self.busy,
                false,
                theme,
                Rc::new(move |event, window, cx| refresh(TaskAction::Refresh, event, window, cx)),
            ))
            .child(button(
                "New task",
                ButtonTone::Accent,
                self.signed_in && !self.busy && self.draft.is_none(),
                false,
                theme,
                Rc::new(move |event, window, cx| {
                    new_task(TaskAction::BeginSubmit, event, window, cx)
                }),
            ))
    }

    fn render_signed_out(&self, theme: &HermesTheme, on_action: &TaskActionHandler) -> Div {
        let on_action = on_action.clone();
        div()
            .p(theme.space(20.0))
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Sign in to use cloud tasks"),
            )
            .child(
                div()
                    .text_size(theme.font(13.0))
                    .text_color(theme.mockup_text_muted)
                    .child(
                        "Cloud tasks run on HEX cloud workers. Sign in from Account to queue work and follow status here.",
                    ),
            )
            .child(div().flex().justify_end().child(button(
                "Open Account",
                ButtonTone::Accent,
                !self.busy,
                false,
                theme,
                Rc::new(move |event, window, cx| {
                    on_action(TaskAction::OpenAccount, event, window, cx)
                }),
            )))
    }

    fn render_draft(
        &self,
        draft: &CloudTaskDraft,
        theme: &HermesTheme,
        on_action: &TaskActionHandler,
        on_field: &TaskFieldHandler,
    ) -> Div {
        let on_field = on_field.clone();
        let field = text_field(
            "Payload reference",
            &draft.payload_ref,
            draft.cursor,
            draft.anchor,
            "r2://bucket/object or s3://bucket/object",
            false,
            !self.busy,
            self.busy,
            theme,
            Some(Rc::new(move |event, window, cx| {
                on_field(TaskField::Payload, event, window, cx)
            })),
        );
        div()
            .p(theme.space(16.0))
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(12.0))
            .child(
                div()
                    .text_size(theme.font(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text)
                    .child("Queue a task"),
            )
            .child(field)
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(
                        "Only encrypted payload references are accepted; the queue never receives plaintext prompts.",
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(8.0))
                    .child(self.preset_label(theme, "Priority"))
                    .child(div().flex().flex_row().gap(theme.space(6.0)).children(
                        PRIORITIES.iter().map(|(slug, label)| {
                            preset_chip(
                                theme,
                                format!("tasks_priority_{slug}"),
                                label,
                                draft.priority == *slug,
                                !self.busy,
                                Some(action_handler(on_action, TaskAction::SetPriority(slug.to_string()))),
                            )
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(8.0))
                    .child(self.preset_label(theme, "Wall clock budget"))
                    .child(div().flex().flex_row().gap(theme.space(6.0)).children(
                        WALL_PRESETS.iter().map(|(seconds, label)| {
                            preset_chip(
                                theme,
                                format!("tasks_wall_{seconds}"),
                                label,
                                draft.wall_seconds == *seconds,
                                !self.busy,
                                Some(action_handler(on_action, TaskAction::SetWall(*seconds))),
                            )
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(8.0))
                    .child(self.preset_label(theme, "Token budget"))
                    .child(div().flex().flex_row().gap(theme.space(6.0)).children(
                        TOKEN_PRESETS.iter().map(|(tokens, label)| {
                            preset_chip(
                                theme,
                                format!("tasks_tokens_{tokens}"),
                                label,
                                draft.max_tokens == *tokens,
                                !self.busy,
                                Some(action_handler(on_action, TaskAction::SetTokens(*tokens))),
                            )
                        }),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(8.0))
                    .child(self.preset_label(theme, "Network"))
                    .child(div().flex().flex_row().gap(theme.space(6.0)).child(preset_chip(
                        theme,
                        "tasks_network_toggle".to_string(),
                        if draft.allow_network { "Network allowed" } else { "Network blocked" },
                        draft.allow_network,
                        !self.busy,
                        Some(action_handler(on_action, TaskAction::ToggleNetwork)),
                    ))),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(theme.space(8.0))
                    .child(button(
                        "Discard",
                        ButtonTone::Neutral,
                        !self.busy,
                        false,
                        theme,
                        action_handler(on_action, TaskAction::CancelDraft),
                    ))
                    .child(button(
                        "Queue task",
                        ButtonTone::Accent,
                        !self.busy && draft.payload_valid(),
                        false,
                        theme,
                        action_handler(on_action, TaskAction::Submit),
                    )),
            )
    }

    fn preset_label(&self, theme: &HermesTheme, label: &str) -> Div {
        div()
            .text_size(theme.font(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.mockup_text_muted)
            .child(label.to_string())
    }

    fn render_queue(&self, theme: &HermesTheme, on_action: &TaskActionHandler) -> Div {
        div()
            .p(theme.space(16.0))
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(theme.font(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Queue"),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_muted)
                            .child(format!("{} cloud tasks", self.tasks.len())),
                    ),
            )
            .when(self.tasks.is_empty(), |empty| {
                empty.child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(theme.mockup_text_muted)
                        .child(if self.busy || !self.loaded {
                            "Loading cloud tasks…"
                        } else {
                            "No cloud tasks yet. Queue one with an encrypted payload reference."
                        }),
                )
            })
            .children(
                self.tasks
                    .iter()
                    .map(|task| self.render_task(task, theme, on_action)),
            )
    }

    fn render_task(
        &self,
        task: &CloudTaskSummary,
        theme: &HermesTheme,
        on_action: &TaskActionHandler,
    ) -> Stateful<Div> {
        let row_id = format!("task_row_{}", safe_id(&task.task_id));
        let confirming = self.confirm_cancel.as_deref() == Some(task.task_id.as_str());
        let mut line = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(10.0))
            .min_w_0()
            .child(self.chip(&task.status, status_color(&task.status, theme), theme))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .font_family(theme.font_sans()[0].clone())
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .child(task.task_id.clone()),
                    )
                    .child(self.chip(&task.priority, theme.mockup_text_muted, theme))
                    .child(self.chip(
                        &format!("{} / {} tok", task.tokens_used, task.max_tokens),
                        theme.mockup_text_muted,
                        theme,
                    ))
                    .when(task.attempts > 1, |row| {
                        row.child(self.chip(
                            &format!("attempt {}", task.attempts),
                            theme.warning_amber(),
                            theme,
                        ))
                    })
                    .when(task.allow_network, |row| {
                        row.child(self.chip("network", theme.warning_amber(), theme))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(relative_age(task.updated_at)),
            );
        if cancellable(&task.status) && !task.cancel_requested && !confirming {
            line = line.child(mini_button(
                theme,
                format!("task_cancel_{}", safe_id(&task.task_id)),
                "Cancel",
                MiniTone::Destructive,
                !self.busy,
                Some(action_handler(
                    on_action,
                    TaskAction::CancelTask(task.task_id.clone()),
                )),
            ));
        } else if task.cancel_requested {
            line = line.child(self.chip("cancel requested", theme.warning_amber(), theme));
        }

        let mut content = div()
            .id(SharedString::from(row_id.clone()))
            .debug_selector(move || row_id.clone())
            .flex()
            .flex_col()
            .gap(theme.space(4.0))
            .py(theme.space(8.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(line);

        if let Some(result) = &task.encrypted_result_ref {
            content = content.child(self.detail_line(
                theme,
                format!("result {result}"),
                theme.mockup_text_dim,
            ));
        }
        if let Some(error) = &task.error_code {
            content =
                content.child(self.detail_line(theme, format!("error {error}"), theme.rose_fg()));
        }
        if confirming {
            let confirm = on_action.clone();
            let dismiss = on_action.clone();
            content = content.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .py(theme.space(4.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text_muted)
                            .child("Cancel this cloud task?"),
                    )
                    .child(mini_button(
                        theme,
                        "task_dismiss_cancel".to_string(),
                        "Keep",
                        MiniTone::Neutral,
                        !self.busy,
                        Some(Rc::new(move |event, window, cx| {
                            dismiss(TaskAction::DismissCancel, event, window, cx)
                        })),
                    ))
                    .child(mini_button(
                        theme,
                        format!("task_confirm_cancel_{}", safe_id(&task.task_id)),
                        "Confirm cancel",
                        MiniTone::Destructive,
                        !self.busy,
                        Some(Rc::new(move |event, window, cx| {
                            confirm(TaskAction::ConfirmCancel, event, window, cx)
                        })),
                    )),
            );
        }
        content
    }

    fn detail_line(&self, theme: &HermesTheme, text: String, color: Rgba) -> Div {
        div()
            .min_w_0()
            .overflow_hidden()
            .text_ellipsis()
            .font_family(theme.font_sans()[0].clone())
            .text_size(theme.font(11.0))
            .text_color(color)
            .child(text)
    }

    fn chip(&self, label: &str, color: Rgba, theme: &HermesTheme) -> Div {
        div()
            .flex_none()
            .px(theme.space(8.0))
            .py(theme.space(4.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .bg(theme.mockup_chip)
            .text_size(theme.font(11.0))
            .text_color(color)
            .child(label.to_string())
    }
}

fn action_handler(on_action: &TaskActionHandler, action: TaskAction) -> ModalClickHandler {
    let on_action = on_action.clone();
    Rc::new(move |event, window, cx| on_action(action.clone(), event, window, cx))
}

#[derive(Clone, Copy)]
enum MiniTone {
    Neutral,
    Destructive,
}

fn mini_button(
    theme: &HermesTheme,
    id: String,
    label: &str,
    tone: MiniTone,
    enabled: bool,
    on_click: Option<ModalClickHandler>,
) -> Stateful<Div> {
    let (background, foreground, border) = match tone {
        MiniTone::Neutral => (
            theme.mockup_chip,
            theme.mockup_text,
            theme.mockup_border_strong,
        ),
        MiniTone::Destructive => (theme.mockup_chip, theme.rose_fg(), theme.rose_fg()),
    };
    let debug_id = id.clone();
    let mut element = div()
        .id(SharedString::from(id))
        .debug_selector(move || debug_id.clone())
        .flex_none()
        .h(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .px(theme.space(10.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(background)
        .text_color(foreground)
        .border_1()
        .border_color(border)
        .text_size(theme.font(11.0))
        .font_weight(FontWeight::MEDIUM)
        .opacity(if enabled { 1.0 } else { 0.45 })
        .child(label.to_string());
    if enabled {
        if let Some(on_click) = on_click {
            element = element.cursor_pointer().hover(|this| this.opacity(0.88));
            element
                .interactivity()
                .on_click(move |event, window, cx| on_click(event, window, cx));
        }
    }
    element
}

fn preset_chip(
    theme: &HermesTheme,
    id: String,
    label: &str,
    active: bool,
    enabled: bool,
    on_click: Option<ModalClickHandler>,
) -> Stateful<Div> {
    let debug_id = id.clone();
    let mut element = div()
        .id(SharedString::from(id))
        .debug_selector(move || debug_id.clone())
        .flex_none()
        .px(theme.space(9.0))
        .py(theme.space(5.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(if active {
            theme.mockup_accent_chip_bg
        } else {
            theme.mockup_chip
        })
        .text_color(if active {
            theme.accent_blue()
        } else {
            theme.mockup_text_muted
        })
        .text_size(theme.font(11.0))
        .font_weight(FontWeight::MEDIUM)
        .opacity(if enabled { 1.0 } else { 0.55 })
        .child(label.to_string());
    if enabled {
        if let Some(on_click) = on_click {
            element = element.cursor_pointer().hover(|this| this.opacity(0.88));
            element
                .interactivity()
                .on_click(move |event, window, cx| on_click(event, window, cx));
        }
    }
    element
}

fn cancellable(status: &str) -> bool {
    matches!(
        status,
        "QUEUED" | "PLANNING" | "SPECULATING" | "RUNNING" | "VERIFYING"
    )
}

/// True while any listed task can still change state; the page polls the
/// queue only while this holds.
pub fn any_active(tasks: &[CloudTaskSummary]) -> bool {
    tasks.iter().any(|task| cancellable(&task.status))
}

fn status_color(status: &str, theme: &HermesTheme) -> Rgba {
    match status {
        "COMPLETED" => theme.sage_fg(),
        "FAILED" | "QUARANTINED" => theme.rose_fg(),
        "CANCELLED" => theme.mockup_text_dim,
        "QUEUED" => theme.mockup_text_muted,
        _ => theme.accent_blue,
    }
}

fn relative_age(updated_at: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    let age = now.saturating_sub(updated_at);
    if age < 60 {
        format!("{age}s ago")
    } else if age < 3_600 {
        format!("{}m ago", age / 60)
    } else if age < 86_400 {
        format!("{}h ago", age / 3_600)
    } else {
        format!("{}d ago", age / 86_400)
    }
}

fn safe_id(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{cancellable, relative_age, safe_id, status_color, CloudTaskDraft, CloudTasksView};
    use hex_protocol::models::CloudTaskSummary;

    fn task(id: &str, status: &str) -> CloudTaskSummary {
        CloudTaskSummary {
            task_id: id.to_string(),
            status: status.to_string(),
            priority: "standard".into(),
            attempts: 1,
            tokens_used: 0,
            created_at: 0,
            updated_at: 0,
            cancel_requested: false,
            encrypted_payload_ref: "r2://bucket/object".into(),
            encrypted_result_ref: None,
            error_code: None,
            max_wall_seconds: 900,
            max_tokens: 200_000,
            allow_network: false,
        }
    }

    #[test]
    fn draft_requires_an_encrypted_object_reference() {
        let mut view = CloudTasksView::new();
        assert!(view.draft_params().is_err());
        view.set_signed_in(true);
        view.open_draft();
        assert!(view.draft_params().is_err());
        view.insert_text("https://example.com/payload");
        assert!(view.draft_params().is_err());
        view.close_draft();
        view.open_draft();
        view.insert_text("r2://hex/task.bin");
        let params = view.draft_params().expect("valid reference");
        assert_eq!(params.encrypted_payload_ref, "r2://hex/task.bin");
        assert_eq!(params.priority, "standard");
        assert_eq!(params.max_wall_seconds, 900);
        assert_eq!(params.max_tokens, 200_000);
        assert!(!params.allow_network);
    }

    #[test]
    fn payload_references_require_a_bucket_and_object() {
        let mut view = CloudTasksView::new();
        view.set_signed_in(true);
        view.open_draft();
        for reference in [
            "r2://hex",
            "s3://",
            "r2://hex/ object.bin",
            "r2://hex/a b.bin",
        ] {
            view.close_draft();
            view.open_draft();
            view.insert_text(reference);
            let error = view
                .draft_params()
                .expect_err("bare bucket or spaced object must be rejected");
            assert!(error.contains("bucket/object"), "{error}");
        }
    }

    #[test]
    fn presets_and_network_toggle_update_the_draft() {
        let mut view = CloudTasksView::new();
        view.set_signed_in(true);
        view.open_draft();
        view.set_priority("batch");
        view.set_wall(1800);
        view.set_tokens(500_000);
        view.toggle_network();
        view.insert_text("r2://hex/task.bin");
        let params = view.draft_params().expect("draft open");
        assert_eq!(params.priority, "batch");
        assert_eq!(params.max_wall_seconds, 1800);
        assert_eq!(params.max_tokens, 500_000);
        assert!(params.allow_network);
    }

    #[test]
    fn busy_state_blocks_edits_and_submits() {
        let mut view = CloudTasksView::new();
        view.set_signed_in(true);
        view.open_draft();
        view.insert_text("r2://hex/task.bin");
        assert!(view.begin_submit());
        assert!(view.draft.is_some());
        view.insert_text("more");
        assert_eq!(
            view.draft.as_ref().unwrap().payload_ref,
            "r2://hex/task.bin"
        );
        assert!(!view.close_draft());
        view.finish_submit(task("tsk_1", "QUEUED"));
        assert!(view.draft.is_none());
        assert_eq!(view.tasks.len(), 1);
    }

    #[test]
    fn cancel_updates_the_matching_row() {
        let mut view = CloudTasksView::new();
        view.set_signed_in(true);
        view.finish_load(vec![task("tsk_1", "RUNNING"), task("tsk_2", "QUEUED")]);
        assert!(cancellable(&view.tasks[0].status));
        view.request_cancel("tsk_1".into());
        assert!(view.dismiss_confirm());
        view.request_cancel("tsk_2".into());
        assert_eq!(view.confirm_cancel.as_deref(), Some("tsk_2"));
        let mut cancelled = task("tsk_2", "CANCELLED");
        cancelled.cancel_requested = true;
        view.begin_cancel("tsk_2");
        view.finish_cancel(cancelled);
        assert_eq!(view.tasks.len(), 2);
        assert_eq!(view.tasks[1].status, "CANCELLED");
        assert!(view.tasks[1].cancel_requested);
    }

    #[test]
    fn signing_out_closes_the_draft() {
        let mut view = CloudTasksView::new();
        view.set_signed_in(true);
        view.open_draft();
        view.set_signed_in(false);
        assert!(view.draft.is_none());
        assert!(!view.signed_in);
    }

    #[test]
    fn default_draft_matches_queue_defaults() {
        let draft = CloudTaskDraft::default();
        assert_eq!(draft.priority, "standard");
        assert_eq!(draft.wall_seconds, 900);
        assert_eq!(draft.max_tokens, 200_000);
        assert!(!draft.allow_network);
    }

    #[test]
    fn status_colors_and_ids_are_stable() {
        let theme = crate::theme::HermesTheme::default();
        assert_eq!(status_color("COMPLETED", &theme), theme.sage_fg());
        assert_eq!(status_color("FAILED", &theme), theme.rose_fg());
        assert_eq!(status_color("RUNNING", &theme), theme.accent_blue);
        assert_eq!(safe_id("tsk/1 beta"), "tsk_1_beta");
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        assert_eq!(relative_age(now), "0s ago");
    }

    #[test]
    fn quiet_load_preserves_pending_submit_busy_and_error() {
        let mut view = CloudTasksView::new();
        view.set_account(Some("a@example.com".to_string()));
        view.open_draft();
        assert!(view.begin_submit());
        view.finish_quiet_load(vec![task("tsk_1", "RUNNING")]);
        assert!(view.busy);
        assert!(view.pending_foreground);
        assert!(view.draft.is_some());
        assert_eq!(view.tasks.len(), 1);
    }

    #[test]
    fn account_change_clears_previous_account_tasks_and_drafts() {
        let mut view = CloudTasksView::new();
        assert!(view.set_account(Some("a@example.com".to_string())));
        view.finish_load(vec![task("tsk_a", "COMPLETED")]);
        view.open_draft();
        assert!(!view.set_account(Some("a@example.com".to_string())));
        assert_eq!(view.tasks.len(), 1);
        assert!(view.draft.is_some());

        assert!(view.set_account(Some("b@example.com".to_string())));
        assert!(view.tasks.is_empty());
        assert!(!view.loaded);
        assert!(view.draft.is_none());
    }
}
