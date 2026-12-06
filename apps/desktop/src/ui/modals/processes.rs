//! Background process surface: lists the runtime's PTY-supervised processes,
//! tails their output, and stops one with an explicit two-step confirmation.
//!
//! Process state lives in the Harness runtime, so every action is a gateway
//! `tools/call` (`list_processes`, `read_terminal`, `kill_process`) whose JSON
//! payload is parsed here.

use gpui::prelude::FluentBuilder;
use gpui::*;
use serde_json::Value;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::{modal_press, ModalMotion};
use crate::ui::payload::{tail_text, ScrollablePayload};

const ROW_HEIGHT: f32 = 46.0;
const LIST_MAX_HEIGHT: f32 = 300.0;
const OUTPUT_MAX_HEIGHT: f32 = 240.0;

/// Character window requested for the output tail of the selected process.
pub const PROCESS_OUTPUT_TAIL_CHARS: usize = 4000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessState {
    Running,
    Completed,
    Failed,
    Killed,
}

impl ProcessState {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "running" => Self::Running,
            "failed" => Self::Failed,
            "killed" => Self::Killed,
            _ => Self::Completed,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Killed => "stopped",
        }
    }

    pub fn running(self) -> bool {
        matches!(self, Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcessEntry {
    pub id: String,
    pub command: String,
    pub cwd: String,
    pub pid: Option<u32>,
    pub state: ProcessState,
    pub uptime_secs: f64,
    pub exit_code: Option<i32>,
    pub pty: bool,
    pub output_chars: usize,
}

impl ProcessEntry {
    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            id: value.get("id")?.as_str()?.to_string(),
            command: value
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            cwd: value
                .get("cwd")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            pid: value
                .get("pid")
                .and_then(Value::as_u64)
                .filter(|pid| *pid > 0)
                .map(|pid| pid as u32),
            state: ProcessState::parse(value.get("status").and_then(Value::as_str).unwrap_or("")),
            uptime_secs: value.get("uptime").and_then(Value::as_f64).unwrap_or(0.0),
            exit_code: value
                .get("exit_code")
                .and_then(Value::as_i64)
                .map(|code| code as i32),
            pty: value
                .get("pty_enabled")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            output_chars: value
                .get("total_output_chars")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize,
        })
    }

    /// One-line lifecycle summary: `pid 4821 · 12s · pty`.
    pub fn meta_line(&self) -> String {
        let mut parts = Vec::new();
        if let Some(pid) = self.pid {
            parts.push(format!("pid {pid}"));
        }
        match self.state {
            ProcessState::Running => parts.push(uptime_label(self.uptime_secs)),
            _ => {
                if let Some(code) = self.exit_code {
                    parts.push(format!("exit {code}"));
                }
                parts.push(uptime_label(self.uptime_secs));
            }
        }
        if self.pty {
            parts.push("pty".to_string());
        }
        parts.join(" · ")
    }
}

fn uptime_label(secs: f64) -> String {
    let secs = secs.max(0.0).round() as u64;
    if secs < 60 {
        format!("{secs}s")
    } else if secs < 3600 {
        format!("{}m {:02}s", secs / 60, secs % 60)
    } else {
        format!("{}h {:02}m", secs / 3600, (secs % 3600) / 60)
    }
}

/// Error text carried by a gateway payload (`{"ok": false, "error": ...}`).
pub fn gateway_error_text(text: &str) -> String {
    serde_json::from_str::<Value>(text.trim())
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                "The runtime rejected the request.".to_string()
            } else {
                trimmed.to_string()
            }
        })
}

/// Parses the `list_processes` gateway result into process entries.
pub fn parse_process_list(text: &str) -> Result<Vec<ProcessEntry>, String> {
    let value: Value = serde_json::from_str(text.trim())
        .map_err(|err| format!("Invalid process list payload: {err}"))?;
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(gateway_error_text(text));
    }
    let Some(processes) = value.get("processes").and_then(Value::as_array) else {
        return Err("Process list payload is missing 'processes'.".to_string());
    };
    Ok(processes
        .iter()
        .filter_map(ProcessEntry::from_json)
        .collect())
}

/// Extracts the output slice from a `read_terminal` gateway result.
pub fn parse_terminal_output(text: &str) -> Result<String, String> {
    let value: Value = serde_json::from_str(text.trim())
        .map_err(|err| format!("Invalid terminal payload: {err}"))?;
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(gateway_error_text(text));
    }
    value
        .get("output")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Terminal payload is missing 'output'.".to_string())
}

/// Verifies that a gateway action (`kill_process`) succeeded.
pub fn parse_tool_ack(text: &str) -> Result<(), String> {
    let value: Value =
        serde_json::from_str(text.trim()).map_err(|err| format!("Invalid tool payload: {err}"))?;
    if value.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(gateway_error_text(text));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessesInteraction {
    Select(usize),
    Refresh,
    /// Arms the two-step stop confirmation for the given running process.
    Arm(String),
    /// Stops the process with the given runtime id.
    Kill(String),
    Close,
}

pub type ProcessesHandler =
    std::rc::Rc<dyn Fn(ProcessesInteraction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcessesKey {
    Ignored,
    Dismiss,
    SelectionChanged,
    Refresh,
    /// Enter / k: arm the stop confirmation for the highlighted running
    /// process, or confirm it once armed via [`ProcessesModal::activate_kill`].
    Activate,
}

#[derive(Debug, Clone)]
pub struct ProcessesModal {
    pub processes: Vec<ProcessEntry>,
    pub selected: usize,
    pub loading: bool,
    pub busy: bool,
    pub error: Option<String>,
    /// Runtime id armed by the first stop activation.
    pub confirm: Option<String>,
    pub output: Option<String>,
    pub output_for: Option<String>,
    pub output_loading: bool,
    scroll_handle: UniformListScrollHandle,
}

impl PartialEq for ProcessesModal {
    fn eq(&self, other: &Self) -> bool {
        self.processes == other.processes
            && self.selected == other.selected
            && self.loading == other.loading
            && self.busy == other.busy
            && self.error == other.error
            && self.confirm == other.confirm
            && self.output == other.output
            && self.output_for == other.output_for
            && self.output_loading == other.output_loading
    }
}

impl Default for ProcessesModal {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcessesModal {
    pub fn new() -> Self {
        Self {
            processes: Vec::new(),
            selected: 0,
            loading: true,
            busy: false,
            error: None,
            confirm: None,
            output: None,
            output_for: None,
            output_loading: false,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    pub fn set_processes(&mut self, processes: Vec<ProcessEntry>) {
        let previous = self.selected_process().map(|entry| entry.id.clone());
        self.processes = processes;
        self.loading = false;
        if self.processes.is_empty() {
            self.selected = 0;
        } else {
            let kept = previous
                .as_deref()
                .and_then(|id| self.processes.iter().position(|entry| entry.id == id))
                .unwrap_or(0);
            self.selected = kept.min(self.processes.len() - 1);
        }
        if self.selected_process().map(|entry| &entry.id) != previous.as_ref() {
            self.output = None;
            self.output_for = None;
            self.output_loading = false;
        }
        if self.confirm.as_ref().is_some_and(|id| {
            !self
                .processes
                .iter()
                .any(|entry| &entry.id == id && entry.state.running())
        }) {
            self.confirm = None;
        }
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.error = Some(error.into());
        self.loading = false;
        self.busy = false;
    }

    pub fn clear_error(&mut self) {
        self.error = None;
    }

    pub fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
        if busy {
            self.error = None;
        }
    }

    pub fn selected_process(&self) -> Option<&ProcessEntry> {
        self.processes.get(self.selected)
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.processes.len();
        if count == 0 {
            return;
        }
        let next = (self.selected as isize + delta).rem_euclid(count as isize) as usize;
        if next != self.selected {
            self.selected = next;
            self.confirm = None;
            self.output = None;
            self.output_for = None;
            self.output_loading = false;
            self.scroll_handle
                .scroll_to_item(next, ScrollStrategy::Center);
        }
    }

    pub fn select(&mut self, index: usize) {
        if index < self.processes.len() && index != self.selected {
            self.selected = index;
            self.confirm = None;
            self.output = None;
            self.output_for = None;
            self.output_loading = false;
        }
    }

    /// First activation arms the stop for the highlighted running process; the
    /// second returns its runtime id so the caller can issue the kill.
    pub fn activate_kill(&mut self) -> Option<String> {
        if self.busy {
            return None;
        }
        let entry = self.selected_process()?;
        if !entry.state.running() {
            return None;
        }
        let id = entry.id.clone();
        if self.confirm.as_deref() == Some(id.as_str()) {
            self.confirm = None;
            Some(id)
        } else {
            self.confirm = Some(id);
            None
        }
    }

    pub fn begin_output_load(&mut self) {
        self.output = None;
        self.output_loading = true;
    }

    pub fn set_output(&mut self, id: &str, output: String) {
        if self.selected_process().map(|entry| entry.id.as_str()) == Some(id) {
            self.output_for = Some(id.to_string());
            self.output = Some(output);
            self.output_loading = false;
        }
    }

    pub fn set_output_error(&mut self, id: &str, error: impl Into<String>) {
        if self.selected_process().map(|entry| entry.id.as_str()) == Some(id) {
            self.output_for = Some(id.to_string());
            self.output = Some(format!("Failed to read output: {}", error.into()));
            self.output_loading = false;
        }
    }

    pub fn handle_key(&mut self, key: &str) -> ProcessesKey {
        match key {
            "escape" => ProcessesKey::Dismiss,
            "up" | "arrowup" => {
                self.move_selection(-1);
                ProcessesKey::SelectionChanged
            }
            "down" | "arrowdown" => {
                self.move_selection(1);
                ProcessesKey::SelectionChanged
            }
            "r" => ProcessesKey::Refresh,
            "enter" | "k" => ProcessesKey::Activate,
            _ => ProcessesKey::Ignored,
        }
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: ProcessesHandler,
        close_focus_handle: Option<&gpui::FocusHandle>,
    ) -> Div {
        let header = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(10.0))
            .px(theme.space(18.0))
            .py(theme.space(14.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(icon_svg("terminal", 16.0).text_color(theme.mockup_text_dim))
            .child(
                div()
                    .text_size(theme.font(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child("Background Processes"),
            )
            .child(
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child("PTY sessions supervised by the runtime"),
            )
            .child(div().flex_1())
            .child({
                let close = on_action.clone();
                let mut close_btn = div()
                    .id("processes_close")
                    .debug_selector(|| "processes_close".to_string())
                    .tooltip(crate::ui::pill::text_tooltip("Close"))
                    .cursor_pointer()
                    .p(theme.space(4.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .hover(|style| style.bg(theme.mockup_row_hover))
                    .on_click(move |event, window, cx| {
                        close(ProcessesInteraction::Close, event, window, cx);
                    });
                if let Some(handle) = close_focus_handle {
                    close_btn = close_btn.track_focus(handle);
                }
                modal_press(
                    close_btn.child(icon_svg("x", 14.0).text_color(theme.mockup_text_dim)),
                    "processes_close",
                    motion,
                )
            });

        let body = if self.loading {
            div()
                .w_full()
                .h(px(LIST_MAX_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(13.0))
                .text_color(theme.mockup_text_dim)
                .child("Listing background processes…")
        } else if self.processes.is_empty() {
            div()
                .w_full()
                .h(px(LIST_MAX_HEIGHT))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(theme.space(4.0))
                .child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(theme.mockup_text_dim)
                        .child("No background processes"),
                )
                .child(
                    div()
                        .text_size(theme.font(11.5))
                        .text_color(theme.mockup_text_dim)
                        .child("Processes the agent starts appear here."),
                )
        } else {
            let processes = self.processes.clone();
            let selected = self.selected;
            let confirm = self.confirm.clone();
            let busy = self.busy;
            let theme_rows = theme.clone();
            let rows_action = on_action.clone();
            let scroll_handle = self.scroll_handle.clone();
            let row_count = processes.len();
            let list = uniform_list("processes_rows", row_count, move |range, _window, cx| {
                let motion = ModalMotion {
                    owner: motion.owner,
                    cx,
                };
                range
                    .map(|index| {
                        let entry = &processes[index];
                        render_process_row(
                            index,
                            entry,
                            index == selected,
                            confirm.as_deref() == Some(entry.id.as_str()),
                            busy,
                            &theme_rows,
                            motion,
                            rows_action.clone(),
                        )
                        .into_any_element()
                    })
                    .collect::<Vec<_>>()
            })
            .track_scroll(scroll_handle)
            .w_full()
            .h_full();
            let height = (row_count as f32 * ROW_HEIGHT).clamp(ROW_HEIGHT, LIST_MAX_HEIGHT);
            div()
                .debug_selector(|| "processes_list".to_string())
                .w_full()
                .h(px(height))
                .overflow_hidden()
                .child(list)
        };

        let detail = self.selected_process().map(|entry| {
            let short_id: String = entry.id.chars().take(12).collect();
            let title = div()
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space(8.0))
                .px(theme.space(18.0))
                .py(theme.space(8.0))
                .child(
                    div()
                        .text_size(theme.font(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.mockup_text)
                        .child("Output"),
                )
                .child(
                    div()
                        .font_family(theme.font_sans()[0].clone())
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .child(short_id.clone()),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .child(if entry.state.running() {
                            "Live tail"
                        } else {
                            "Final output"
                        }),
                );

            let content = if self.output_loading {
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child("Reading output…")
            } else if let Some(output) = self.output.as_deref() {
                if output.is_empty() {
                    div()
                        .text_size(theme.font(11.5))
                        .text_color(theme.mockup_text_dim)
                        .child("No output yet.")
                } else {
                    let (tail, truncated) = tail_text(output, 400);
                    div()
                        .w_full()
                        .child(
                            div()
                                .debug_selector(|| "processes_output".to_string())
                                .w_full()
                                .max_h(px(OUTPUT_MAX_HEIGHT))
                                .scroll_both(&format!("processes_output_scroll_{short_id}"))
                                .font_family(theme.font_sans()[0].clone())
                                .text_size(theme.font(11.0))
                                .line_height(px(16.0))
                                .whitespace_nowrap()
                                .text_color(theme.mockup_text_muted)
                                .child(SharedString::from(tail)),
                        )
                        .when(truncated, |block| {
                            block.child(
                                div()
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_dim)
                                    .child("Showing the last 400 lines of this slice."),
                            )
                        })
                }
            } else {
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child("Select the process to load its output.")
            };

            div()
                .w_full()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(theme.mockup_border)
                .child(title)
                .child(
                    div()
                        .w_full()
                        .px(theme.space(18.0))
                        .pb(theme.space(10.0))
                        .child(content),
                )
        });

        let error_banner = self.error.as_ref().map(|error| {
            div()
                .w_full()
                .px(theme.space(18.0))
                .py(theme.space(8.0))
                .border_t_1()
                .border_color(theme.mockup_border)
                .bg(theme.rose_bg)
                .text_size(theme.font(12.0))
                .text_color(theme.rose_fg)
                .child(error.clone())
        });

        let selected_running = self
            .selected_process()
            .is_some_and(|entry| entry.state.running());
        let armed = self
            .confirm
            .as_deref()
            .is_some_and(|id| self.selected_process().is_some_and(|entry| entry.id == id));
        let refresh_enabled = !self.busy;
        let refresh_button = {
            let refresh = on_action.clone();
            modal_press(
                div()
                    .id("processes_refresh")
                    .debug_selector(|| "processes_refresh".to_string())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme.space(6.0))
                    .h(px(34.0))
                    .px(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(theme.mockup_pill)
                    .text_size(theme.font(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if refresh_enabled {
                        theme.mockup_text
                    } else {
                        theme.mockup_text_dim
                    })
                    .when(refresh_enabled, |button| button.cursor_pointer())
                    .on_click(move |event, window, cx| {
                        refresh(ProcessesInteraction::Refresh, event, window, cx);
                    })
                    .child(icon_svg("refresh", 14.0).text_color(theme.mockup_text_dim))
                    .child("Refresh"),
                "processes_refresh",
                motion,
            )
        };
        let kill_id = self
            .selected_process()
            .filter(|_| selected_running)
            .map(|entry| entry.id.clone());
        let kill_button = {
            let kill = on_action;
            let enabled = !self.busy && kill_id.is_some();
            modal_press(
                div()
                    .id("processes_kill")
                    .debug_selector(|| "processes_kill".to_string())
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(theme.space(6.0))
                    .h(px(34.0))
                    .px(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .bg(if armed {
                        theme.rose_bg
                    } else if enabled {
                        theme.mockup_accent_chip_bg
                    } else {
                        theme.mockup_pill
                    })
                    .text_size(theme.font(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if armed {
                        theme.rose_fg()
                    } else if enabled {
                        theme.mockup_text
                    } else {
                        theme.mockup_text_dim
                    })
                    .when(enabled, |button| button.cursor_pointer())
                    .on_click(move |event, window, cx| {
                        if let Some(id) = kill_id.as_deref() {
                            // Mirror the keyboard flow: the first click arms
                            // the two-step confirmation, the second stops.
                            if armed {
                                kill(
                                    ProcessesInteraction::Kill(id.to_string()),
                                    event,
                                    window,
                                    cx,
                                );
                            } else {
                                kill(ProcessesInteraction::Arm(id.to_string()), event, window, cx);
                            }
                        }
                    })
                    .child(icon_svg("trash", 14.0).text_color(if armed {
                        theme.rose_fg()
                    } else if enabled {
                        theme.mockup_text
                    } else {
                        theme.mockup_text_dim
                    }))
                    .child(if self.busy {
                        "Stopping…"
                    } else if armed {
                        "Confirm stop"
                    } else {
                        "Stop"
                    }),
                "processes_kill",
                motion,
            )
        };

        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .gap(theme.space(10.0))
            .px(theme.space(18.0))
            .py(theme.space(12.0))
            .border_t_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(if selected_running {
                        "Enter stops the highlighted process · r refreshes"
                    } else {
                        "Enter only stops running processes · r refreshes"
                    }),
            )
            .child(refresh_button)
            .child(kill_button);

        div()
            .debug_selector(|| "processes_root".to_string())
            .w(px(720.0))
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .child(header)
            .child(body)
            .children(detail)
            .children(error_banner)
            .child(footer)
    }
}

fn status_color(state: ProcessState, theme: &HermesTheme) -> Rgba {
    match state {
        ProcessState::Running => theme.accent_blue(),
        ProcessState::Completed => theme.sage_fg(),
        ProcessState::Failed => theme.rose_fg(),
        ProcessState::Killed => theme.warning_amber(),
    }
}

fn render_process_row(
    index: usize,
    entry: &ProcessEntry,
    selected: bool,
    confirming: bool,
    busy: bool,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    on_action: ProcessesHandler,
) -> Stateful<Div> {
    let theme_row = theme.clone();
    let dot = status_color(entry.state, theme);
    let label_color = status_color(entry.state, theme);
    let row = div()
        .id(SharedString::from(format!("process_row_{index}")))
        .debug_selector(move || format!("process_row_{index}"))
        .h(px(ROW_HEIGHT))
        .w_full()
        .flex()
        .items_center()
        .gap(theme.space(10.0))
        .px(theme.space(14.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(if selected {
            theme_row.mockup_accent_chip_bg
        } else {
            theme_row.transparent()
        })
        .hover(|style| style.bg(theme_row.mockup_row_hover))
        .when(!busy, |row| row.cursor_pointer())
        .child(
            div()
                .flex_none()
                .size(px(7.0))
                .rounded(px(crate::theme::RadiusTokens::XS))
                .bg(dot),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(theme.space(2.0))
                .child(
                    div()
                        .truncate()
                        .font_family(theme.font_sans()[0].clone())
                        .text_size(theme.font(12.0))
                        .text_color(if confirming {
                            theme.rose_fg()
                        } else {
                            theme.mockup_text
                        })
                        .child(if confirming {
                            format!("Stop “{}”? Press Enter again to confirm", entry.command)
                        } else {
                            entry.command.clone()
                        }),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .child(entry.meta_line()),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(theme.font(11.0))
                .text_color(if confirming {
                    theme.rose_fg()
                } else {
                    label_color
                })
                .child(if confirming {
                    "Confirm".to_string()
                } else {
                    entry.state.label().to_string()
                }),
        );

    let id_for_click = entry.id.clone();
    if confirming {
        let restore = on_action;
        modal_press(row, "process_row", motion).on_click(move |event, window, cx| {
            restore(
                ProcessesInteraction::Kill(id_for_click.clone()),
                event,
                window,
                cx,
            );
        })
    } else {
        let select = on_action;
        modal_press(row, "process_row", motion).on_click(move |event, window, cx| {
            select(ProcessesInteraction::Select(index), event, window, cx);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn list_payload() -> String {
        serde_json::json!({
            "ok": true,
            "count": 2,
            "processes": [
                {
                    "id": "proc_1",
                    "command": "npm run dev",
                    "cwd": "/workspace",
                    "pid": 4821,
                    "status": "running",
                    "started_at": 1.0,
                    "finished_at": null,
                    "uptime": 12.4,
                    "exit_code": null,
                    "pty_enabled": true,
                    "total_output_chars": 9120
                },
                {
                    "id": "proc_2",
                    "command": "pytest -q",
                    "cwd": "/workspace/tests",
                    "pid": 4830,
                    "status": "failed",
                    "started_at": 1.0,
                    "finished_at": 3.0,
                    "uptime": 45.0,
                    "exit_code": 1,
                    "pty_enabled": false,
                    "total_output_chars": 120
                }
            ]
        })
        .to_string()
    }

    #[test]
    fn parses_process_list_payloads() {
        let entries = parse_process_list(&list_payload()).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].id, "proc_1");
        assert_eq!(entries[0].state, ProcessState::Running);
        assert_eq!(entries[0].pid, Some(4821));
        assert!(entries[0].pty);
        assert_eq!(entries[0].output_chars, 9120);
        assert_eq!(entries[1].state, ProcessState::Failed);
        assert_eq!(entries[1].exit_code, Some(1));
        assert_eq!(entries[0].meta_line(), "pid 4821 · 12s · pty");
        assert_eq!(entries[1].meta_line(), "pid 4830 · exit 1 · 45s");
    }

    #[test]
    fn surfaces_gateway_denials() {
        let denial = serde_json::json!({
            "ok": false,
            "error": "Denied by gateway policy: kill_process is R2"
        })
        .to_string();
        assert!(parse_process_list(&denial)
            .unwrap_err()
            .contains("gateway policy"));
        let approval = serde_json::json!({
            "ok": false,
            "error": "Tool 'kill_process' requires owner approval before execution",
            "approvalId": "apr_1"
        })
        .to_string();
        assert!(parse_tool_ack(&approval)
            .unwrap_err()
            .contains("owner approval"));
    }

    #[test]
    fn parses_terminal_slices_and_acks() {
        let read = serde_json::json!({
            "ok": true,
            "process_id": "proc_1",
            "status": "running",
            "output": "compiled\nwatching\n",
            "offset": 9000,
            "limit": 4000,
            "total_chars": 9120,
            "has_more": false,
            "exit_code": null
        })
        .to_string();
        assert_eq!(
            parse_terminal_output(&read).unwrap(),
            "compiled\nwatching\n"
        );
        assert!(parse_tool_ack(&serde_json::json!({"ok": true}).to_string()).is_ok());
    }

    #[test]
    fn stopping_requires_two_activations_and_only_for_running_processes() {
        let mut modal = ProcessesModal::new();
        modal.set_processes(parse_process_list(&list_payload()).unwrap());
        assert_eq!(modal.activate_kill(), None);
        assert_eq!(modal.confirm.as_deref(), Some("proc_1"));
        assert_eq!(modal.activate_kill(), Some("proc_1".to_string()));
        assert_eq!(modal.confirm, None);

        modal.select(1);
        assert_eq!(
            modal.selected_process().unwrap().state,
            ProcessState::Failed
        );
        assert_eq!(modal.activate_kill(), None);
        assert_eq!(modal.confirm, None);
    }

    #[test]
    fn moving_the_highlight_disarms_and_clears_output() {
        let mut modal = ProcessesModal::new();
        modal.set_processes(parse_process_list(&list_payload()).unwrap());
        modal.begin_output_load();
        modal.set_output("proc_1", "hello".to_string());
        assert_eq!(modal.output.as_deref(), Some("hello"));
        assert_eq!(modal.handle_key("down"), ProcessesKey::SelectionChanged);
        assert_eq!(modal.selected, 1);
        assert_eq!(modal.confirm, None);
        assert!(modal.output.is_none());
        assert_eq!(modal.handle_key("r"), ProcessesKey::Refresh);
        assert_eq!(modal.handle_key("enter"), ProcessesKey::Activate);
        assert_eq!(modal.handle_key("escape"), ProcessesKey::Dismiss);
    }

    #[test]
    fn output_for_a_previous_selection_is_ignored() {
        let mut modal = ProcessesModal::new();
        modal.set_processes(parse_process_list(&list_payload()).unwrap());
        modal.set_output("proc_2", "stale".to_string());
        assert!(modal.output.is_none());
        modal.begin_output_load();
        modal.set_output("proc_1", "fresh".to_string());
        assert_eq!(modal.output.as_deref(), Some("fresh"));
        assert_eq!(modal.output_for.as_deref(), Some("proc_1"));
    }

    #[test]
    fn refresh_preserves_selection_by_runtime_id() {
        let mut modal = ProcessesModal::new();
        modal.set_processes(parse_process_list(&list_payload()).unwrap());
        modal.select(1);
        modal.set_processes(parse_process_list(&list_payload()).unwrap());
        assert_eq!(modal.selected, 1);
        modal.set_processes(vec![parse_process_list(&list_payload()).unwrap()[0].clone()]);
        assert_eq!(modal.selected, 0);
        assert!(!modal.loading);
    }
}
