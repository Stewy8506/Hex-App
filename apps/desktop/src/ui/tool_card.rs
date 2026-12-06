//! Tool call cards in the mockup token language (parity plan P5, derived
//! surfaces — tool cards are not in DesktopSession.dc.html, so they are styled
//! from the same token language: `#171717` surface, `#222` border, radius 14,
//! mono input/output blocks on `#101010`).
//!
//! Status indicators: running turns use the mockup's `.sp` braille spinner,
//! success paints the derived `check.svg` in sage, failure paints `x.svg` in
//! rose — never the ⏳✓✗ glyphs (D21).

use std::rc::Rc;

use gpui::*;
use hex_protocol::models::{ExtensionCardField, ExtensionCardFieldType, ExtensionStructuredCard};

use crate::theme::{HermesTheme, MockupTypeScale};
use crate::ui::diff_view::DiffView;
use crate::ui::icon_svg;
use crate::ui::motion::{self, RevealMotion, RevealValues};
use crate::ui::payload::{
    copy_button, preview_notice, preview_text, ScrollablePayload, TextCopyHandler,
    PAYLOAD_MAX_HEIGHT, PAYLOAD_MAX_LINES,
};

pub type ToolFoldClickHandler = Rc<dyn Fn(&str, &ClickEvent, &mut Window, &mut App)>;

/// Tool card corner radius (derived token language, plan P5).
pub const TOOL_CARD_RADIUS: f32 = 10.0;
/// Tool card body text size (compact Qoder-style mono blocks).
pub const TOOL_BODY_SIZE: f32 = 11.5;
pub const TOOL_BODY_LINE_HEIGHT: f32 = 17.0;
/// Tool header label size.
pub const TOOL_NAME_SIZE: f32 = 12.0;
/// Fold label / duration size (compact metadata scale).
pub const TOOL_META_SIZE: f32 = 11.0;
/// Inner mono-block horizontal padding.
pub const TOOL_BLOCK_PADDING_X: f32 = 10.0;
pub const TOOL_BLOCK_PADDING_Y: f32 = 6.0;

/// Upper bound on the tool output retained per card (`256 KiB`). The fold only
/// ever renders [`PAYLOAD_MAX_LINES`] lines, so uncapped payloads are pure
/// retention cost for the life of the session.
const TOOL_OUTPUT_RETENTION_BYTES: usize = 256 * 1024;
/// Upper bound on the tool arguments retained per card (`128 KiB`).
const TOOL_INPUT_RETENTION_BYTES: usize = 128 * 1024;

/// Clips `text` to `limit` bytes on a char boundary, keeping a visible marker so
/// a truncated copy is distinguishable from the full payload.
fn bound_payload(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_string();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut bounded = String::with_capacity(end + 48);
    bounded.push_str(&text[..end]);
    bounded.push_str("\n… [");
    bounded.push_str(&(text.len() - end).to_string());
    bounded.push_str(" bytes truncated]");
    bounded
}

/// Builds the render-time preview pair for a bounded payload, pretty-printing
/// JSON objects/arrays so single-line tool inputs read cleanly.
fn payload_preview(text: &str) -> (SharedString, bool) {
    let trimmed = text.trim();
    let formatted =
        if (trimmed.starts_with('{') || trimmed.starts_with('[')) && trimmed.len() <= 64 * 1024 {
            serde_json::from_str::<serde_json::Value>(trimmed)
                .ok()
                .and_then(|val| serde_json::to_string_pretty(&val).ok())
        } else {
            None
        };
    let source = formatted.as_deref().unwrap_or(text);
    let (preview, truncated) = preview_text(source, PAYLOAD_MAX_LINES);
    (SharedString::from(preview), truncated)
}

const INTERNAL_GATEWAY_KEYS: &[&str] = &[
    "_replayed",
    "_replayed_from_call_id",
    "_call_id",
    "_duration_ms",
    "_result_sha256",
    "_truncated",
    "_truncated_bytes",
];

fn strip_gateway_metadata(obj: &mut serde_json::Map<String, serde_json::Value>) {
    for key in INTERNAL_GATEWAY_KEYS {
        obj.remove(*key);
    }
}

fn non_empty_str<'a>(
    obj: &'a serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Option<&'a str> {
    obj.get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
}

fn format_list_entries(items: &[serde_json::Value]) -> Option<String> {
    if items.is_empty() {
        return Some("(none)".to_string());
    }
    if items.iter().all(|v| v.is_string()) {
        let joined = items
            .iter()
            .filter_map(|v| v.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        return Some(joined);
    }
    let mut lines = Vec::with_capacity(items.len());
    for item in items {
        let obj = item.as_object()?;
        let path = non_empty_str(obj, "path")
            .or_else(|| non_empty_str(obj, "file"))
            .or_else(|| non_empty_str(obj, "name"));
        let line = obj.get("line").and_then(|v| v.as_u64());
        let text = non_empty_str(obj, "text")
            .or_else(|| non_empty_str(obj, "content"))
            .or_else(|| non_empty_str(obj, "snippet"));
        match (path, line, text) {
            (Some(p), Some(l), Some(t)) => lines.push(format!("{p}:{l}: {}", t.trim_end())),
            (Some(p), Some(l), None) => lines.push(format!("{p}:{l}")),
            (Some(p), None, Some(t)) => lines.push(format!("{p}: {}", t.trim_end())),
            (Some(p), None, None) => lines.push(p.to_string()),
            _ => return None,
        }
    }
    Some(lines.join("\n"))
}

/// Formats tool output for human reading like Qoder: extracts decoded
/// file content, terminal stdout/stderr, directory listings, or clean errors
/// instead of dumping escaped raw JSON + internal gateway metadata.
fn format_tool_output_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') || trimmed.len() > 64 * 1024 {
        return None;
    }
    let mut obj = match serde_json::from_str::<serde_json::Value>(trimmed).ok()? {
        serde_json::Value::Object(map) => map,
        _ => return None,
    };

    let exit_code = obj.get("exit_code").and_then(|v| v.as_i64());

    if let Some(serde_json::Value::String(content)) = obj.get("content") {
        let trimmed_content = content.trim_end_matches('\n');
        if trimmed_content.is_empty() {
            return Some("(empty file)".to_string());
        }
        return Some(trimmed_content.to_string());
    }

    let has_stream_key =
        obj.contains_key("stdout") || obj.contains_key("stderr") || obj.contains_key("output");
    if has_stream_key {
        let out = non_empty_str(&obj, "stdout")
            .or_else(|| non_empty_str(&obj, "output"))
            .map(|s| s.trim_end_matches('\n'));
        let err = non_empty_str(&obj, "stderr").map(|s| s.trim_end_matches('\n'));
        let err_msg = non_empty_str(&obj, "error");
        let mut parts: Vec<String> = Vec::new();
        if let Some(o) = out {
            parts.push(o.to_string());
        }
        if let Some(e) = err {
            if parts.is_empty() {
                parts.push(e.to_string());
            } else {
                parts.push(format!("[stderr]\n{e}"));
            }
        }
        if parts.is_empty() {
            if let Some(msg) = err_msg {
                parts.push(msg.to_string());
            }
        }
        if let Some(code) = exit_code.filter(|&c| c != 0) {
            parts.push(format!("[exit code {code}]"));
        }
        if parts.is_empty() {
            return Some("(no output)".to_string());
        }
        return Some(parts.join("\n"));
    }

    for list_key in ["entries", "files", "lines", "matches", "results"] {
        if let Some(serde_json::Value::Array(items)) = obj.get(list_key) {
            if let Some(formatted) = format_list_entries(items) {
                return Some(formatted);
            }
        }
    }

    if let Some(err) = non_empty_str(&obj, "error") {
        return match exit_code.filter(|&c| c != 0) {
            Some(code) => Some(format!("{err}\n[exit code {code}]")),
            None => Some(err.to_string()),
        };
    }
    if let Some(txt) = non_empty_str(&obj, "text") {
        return Some(txt.trim_end_matches('\n').to_string());
    }

    strip_gateway_metadata(&mut obj);
    if obj.get("ok").and_then(|v| v.as_bool()) == Some(true) && obj.len() > 1 {
        obj.remove("ok");
    }
    if obj.is_empty() {
        return Some("Done".to_string());
    }
    serde_json::to_string_pretty(&serde_json::Value::Object(obj)).ok()
}

fn tool_output_preview(text: &str) -> (SharedString, bool) {
    let formatted = format_tool_output_text(text);
    let source = formatted.as_deref().unwrap_or(text);
    let (preview, truncated) = preview_text(source, PAYLOAD_MAX_LINES);
    (SharedString::from(preview), truncated)
}

fn extract_error_summary(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.starts_with('{') {
        if let Ok(serde_json::Value::Object(obj)) =
            serde_json::from_str::<serde_json::Value>(trimmed)
        {
            if let Some(err) =
                non_empty_str(&obj, "error").or_else(|| non_empty_str(&obj, "stderr"))
            {
                if let Some(first) = err.lines().map(str::trim).find(|l| !l.is_empty()) {
                    return Some(first.to_string());
                }
            }
        }
    }
    text.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .map(str::to_string)
}

/// Execution status of a tool invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolStatus {
    /// In flight / executing (braille spinner, accent).
    Running,
    /// Executed successfully with exit code 0 (sage check).
    Success,
    /// Failed or returned non-zero error (rose cross).
    Failed,
}

impl ToolStatus {
    /// The tinted SVG status icon: sage `check` on success, rose `x` on
    /// failure; running shows the braille spinner instead (no icon).
    pub fn icon_name(&self) -> Option<&'static str> {
        match self {
            ToolStatus::Running => None,
            ToolStatus::Success => Some("check"),
            ToolStatus::Failed => Some("x"),
        }
    }

    pub fn color(&self, theme: &HermesTheme) -> Rgba {
        match self {
            ToolStatus::Running => theme.accent_blue(),
            ToolStatus::Success => theme.sage_fg(),
            ToolStatus::Failed => theme.rose_fg(),
        }
    }
}

/// Returns a descriptive icon for a recognized tool name.
pub fn tool_icon(name: &str) -> &'static str {
    match name {
        "run_command" | "execute_command" | "bash" | "shell" => "bolt",
        "write_file" | "edit_file" | "patch" => "pencil",
        "read_file" | "list_directory" | "find_files" => "notebooks",
        "web_search" | "browser" => "search",
        "web_extract" | "fetch_url" | "read_url" => "browser",
        "delegate" | "subagent" => "team",
        _ => "settings",
    }
}

/// Returns the subtle inline category icon shown next to a compact timeline verb.
pub fn tool_timeline_icon(name: &str) -> &'static str {
    match name {
        "run_command" | "execute_command" | "bash" | "shell" => "terminal",
        "write_file" | "edit_file" | "patch" => "pencil",
        "read_file" => "files",
        "list_directory" | "find_files" | "list_dir" => "folder",
        "web_search" => "search",
        "web_extract" | "fetch_url" | "read_url" | "browser" => "browser",
        "delegate" | "subagent" => "team",
        _ => "settings",
    }
}

/// Returns a concise human action verb matching the timeline mockup
/// (`Terminal command ran`, `Searched web`, `Read file`, etc.).
pub fn tool_action_label(name: &str, running: bool, failed: bool) -> String {
    match (name, running, failed) {
        ("run_command" | "execute_command" | "bash" | "shell", true, _) => {
            "Running terminal command".to_string()
        }
        ("run_command" | "execute_command" | "bash" | "shell", false, true) => {
            "Terminal command failed".to_string()
        }
        ("run_command" | "execute_command" | "bash" | "shell", false, false) => {
            "Terminal command ran".to_string()
        }
        ("web_search", true, _) => "Searching web".to_string(),
        ("web_search", false, _) => "Searched web".to_string(),
        ("web_extract" | "fetch_url" | "read_url", true, _) => "Extracting page".to_string(),
        ("web_extract" | "fetch_url" | "read_url", false, _) => "Extracted page".to_string(),
        ("read_file", true, _) => "Reading file".to_string(),
        ("read_file", false, _) => "Read file".to_string(),
        ("write_file", true, _) => "Writing file".to_string(),
        ("write_file", false, _) => "Wrote file".to_string(),
        ("edit_file" | "patch", true, _) => "Editing file".to_string(),
        ("edit_file" | "patch", false, _) => "Edited file".to_string(),
        ("list_directory" | "find_files" | "list_dir", true, _) => "Listing files".to_string(),
        ("list_directory" | "find_files" | "list_dir", false, _) => "Listed files".to_string(),
        _ => name.replace('_', " "),
    }
}

/// Formats millisecond execution durations concisely for compact timeline rows.
pub fn format_duration(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms}ms")
    } else if ms < 60_000 {
        format!("{:.1}s", ms as f64 / 1000.0)
    } else {
        let total_secs = ms / 1000;
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        if secs == 0 {
            format!("{mins}m")
        } else {
            format!("{mins}m {secs}s")
        }
    }
}

/// Extracts a clean single-line argument summary (`cmd`, `query`, `url`, `path`, …)
/// for compact timeline rows.
pub fn tool_summary_preview(arguments_json: &str) -> String {
    let trimmed = arguments_json.trim();
    if trimmed.is_empty() || trimmed == "{}" {
        return String::new();
    }
    let single_line = if let Ok(serde_json::Value::Object(map)) =
        serde_json::from_str::<serde_json::Value>(trimmed)
    {
        let preferred_keys = [
            "CommandLine",
            "command",
            "cmd",
            "query",
            "url",
            "Path",
            "path",
            "file_path",
            "pattern",
            "Prompt",
            "prompt",
        ];
        preferred_keys
            .iter()
            .find_map(|k| map.get(*k).and_then(|v| v.as_str()))
            .map(str::to_string)
            .or_else(|| map.values().find_map(|v| v.as_str()).map(str::to_string))
            .unwrap_or_else(|| trimmed.to_string())
    } else {
        trimmed.to_string()
    };
    let collapsed = single_line
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let max_chars = 110;
    match collapsed.char_indices().nth(max_chars) {
        Some((end, _)) => {
            let mut s = String::with_capacity(end + '…'.len_utf8());
            s.push_str(&collapsed[..end]);
            s.push('…');
            s
        }
        None => collapsed,
    }
}

/// Resolves an extension card's bound field values from its arguments JSON so
/// parsing happens once per card instead of once per repaint.
fn structured_rows_for(
    arguments_json: &str,
    card: &ExtensionStructuredCard,
) -> Vec<(String, String)> {
    let Ok(arguments) = serde_json::from_str::<serde_json::Value>(arguments_json) else {
        return Vec::new();
    };
    card.fields
        .iter()
        .filter_map(|field| {
            structured_field_text(&arguments, field).map(|text| (field.label.clone(), text))
        })
        .collect()
}

fn structured_field_text(
    arguments: &serde_json::Value,
    field: &ExtensionCardField,
) -> Option<String> {
    if field.path.split('.').any(|part| {
        let lower = part.to_ascii_lowercase();
        [
            "token",
            "secret",
            "password",
            "passphrase",
            "credential",
            "authorization",
            "auth",
            "api_key",
            "api-key",
            "apikey",
            "private_key",
            "pwd",
            "cookie",
            "key",
        ]
        .iter()
        .any(|sensitive| lower.contains(sensitive))
    }) {
        return None;
    }
    let mut value = Some(arguments);
    for part in field.path.split('.') {
        value = value
            .and_then(|current| current.as_object())
            .and_then(|object| object.get(part));
    }
    let text = match (field.field_type, value) {
        (ExtensionCardFieldType::Text, Some(serde_json::Value::String(value))) => value.clone(),
        (ExtensionCardFieldType::Number, Some(serde_json::Value::Number(value))) => {
            value.to_string()
        }
        (ExtensionCardFieldType::Boolean, Some(serde_json::Value::Bool(value))) => {
            value.to_string()
        }
        _ => return None,
    };
    Some(text.chars().take(240).collect())
}

/// Tool call card component.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallCard {
    pub call_id: String,
    pub tool_name: String,
    pub arguments_json: String,
    /// Memoized timeline summary of `arguments_json`; arguments never change
    /// after construction, so the JSON is parsed once instead of per frame.
    summary_preview: String,
    /// Memoized fold preview for `arguments_json` (`SharedString` = refcount).
    input_preview: Option<(SharedString, bool)>,
    /// Memoized fold preview for `output_text`.
    output_preview: Option<(SharedString, bool)>,
    /// Field rows resolved once from `arguments_json` + `presentation`.
    structured_rows: Vec<(String, String)>,
    pub output_text: Option<String>,
    pub diff: Option<DiffView>,
    pub status: ToolStatus,
    pub duration_ms: Option<u64>,
    pub details_expanded: bool,
    pub input_expanded: bool,
    pub output_expanded: bool,
    pub presentation: Option<ExtensionStructuredCard>,
}

impl ToolCallCard {
    pub fn new(
        call_id: impl Into<String>,
        tool_name: impl Into<String>,
        arguments_json: impl Into<String>,
    ) -> Self {
        let arguments_json: String = arguments_json.into();
        let arguments_json = bound_payload(&arguments_json, TOOL_INPUT_RETENTION_BYTES);
        let summary_preview = tool_summary_preview(&arguments_json);
        let input_preview = Some(payload_preview(&arguments_json));
        Self {
            call_id: call_id.into(),
            tool_name: tool_name.into(),
            arguments_json,
            summary_preview,
            input_preview,
            output_preview: None,
            structured_rows: Vec::new(),
            output_text: None,
            diff: None,
            status: ToolStatus::Running,
            duration_ms: None,
            details_expanded: false,
            input_expanded: false,
            output_expanded: true,
            presentation: None,
        }
    }

    /// Compact single-line argument summary used by the work timeline.
    pub fn summary_preview(&self) -> &str {
        &self.summary_preview
    }

    /// Concise single-line result/outcome preview for compact timeline rows:
    /// prefers diff stats (`+A -D`) when edits exist, first error line on failure,
    /// then argument summary.
    pub fn compact_result_summary(&self) -> String {
        if let Some(diff) = &self.diff {
            let adds = diff.total_additions();
            let dels = diff.total_deletions();
            if self.summary_preview.is_empty() {
                return format!("+{adds} \u{2212}{dels}");
            }
            return format!("{} (+{adds} \u{2212}{dels})", self.summary_preview);
        }
        if self.status == ToolStatus::Failed {
            if let Some(err_line) = self.output_text.as_deref().and_then(extract_error_summary) {
                let truncated: String = err_line.chars().take(72).collect();
                if err_line.chars().count() > 72 {
                    return format!("{truncated}…");
                }
                return truncated;
            }
        }
        self.summary_preview.clone()
    }

    pub fn with_presentation(mut self, presentation: ExtensionStructuredCard) -> Self {
        self.set_presentation(Some(presentation));
        self
    }

    /// Attaches an extension card layout and resolves its bound field values,
    /// so the arguments JSON is parsed here rather than on every repaint.
    pub fn set_presentation(&mut self, presentation: Option<ExtensionStructuredCard>) {
        self.structured_rows = presentation
            .as_ref()
            .map(|card| structured_rows_for(&self.arguments_json, card))
            .unwrap_or_default();
        self.presentation = presentation;
    }

    /// Records a tool result, bounding the retained payload and memoizing its
    /// fold preview.
    pub fn set_output(&mut self, output: &str, is_error: bool) {
        let bounded = bound_payload(output, TOOL_OUTPUT_RETENTION_BYTES);
        self.output_preview = Some(tool_output_preview(&bounded));
        self.output_text = Some(bounded);
        self.status = if is_error {
            ToolStatus::Failed
        } else {
            ToolStatus::Success
        };
    }

    pub fn with_details_expanded(mut self, expanded: bool) -> Self {
        self.details_expanded = expanded;
        self
    }

    pub fn toggle_details(&mut self) {
        self.details_expanded = !self.details_expanded;
    }

    pub fn with_output(mut self, output: impl Into<String>) -> Self {
        let output: String = output.into();
        self.set_output(&output, false);
        self
    }

    pub fn with_error(mut self, error: impl Into<String>) -> Self {
        let error: String = error.into();
        self.set_output(&error, true);
        self
    }

    pub fn with_diff(mut self, diff: DiffView) -> Self {
        self.diff = Some(diff);
        self
    }

    pub fn with_duration(mut self, duration_ms: u64) -> Self {
        self.duration_ms = Some(duration_ms);
        self
    }

    pub fn toggle_input(&mut self) {
        self.input_expanded = !self.input_expanded;
    }

    pub fn toggle_output(&mut self) {
        self.output_expanded = !self.output_expanded;
    }

    /// The status indicator element: braille spinner for running turns, or
    /// the tinted status SVG.
    fn render_status(&self, theme: &HermesTheme, reduced: bool) -> AnyElement {
        match self.status {
            ToolStatus::Running => {
                let spinner = div()
                    .font_family(theme.font_sans()[0].clone())
                    .text_size(theme.font(MockupTypeScale::SPINNER_SIZE))
                    .text_color(theme.accent_blue());
                if reduced {
                    spinner
                        .child(motion::spinner_frame(motion::SPIN_PERIOD).to_string())
                        .into_any_element()
                } else {
                    let id = SharedString::from(format!("tool_spin_{}", self.call_id));
                    spinner
                        .with_animation(
                            id,
                            Animation::new(motion::SPIN_PERIOD).repeat(),
                            |el, phase| {
                                let elapsed = motion::SPIN_PERIOD.mul_f32(phase);
                                el.child(motion::spinner_frame(elapsed).to_string())
                            },
                        )
                        .into_any_element()
                }
            }
            ToolStatus::Success => div()
                .child(icon_svg("check", 14.0).text_color(theme.sage_fg()))
                .into_any_element(),
            ToolStatus::Failed => div()
                .child(icon_svg("x", 14.0).text_color(theme.rose_fg()))
                .into_any_element(),
        }
    }

    /// Renders the tool header row.
    fn render_header(&self, theme: &HermesTheme, reduced: bool) -> Div {
        let icon = tool_icon(&self.tool_name);
        let duration_str = self.duration_ms.map(format_duration).unwrap_or_default();

        div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .px(theme.space(TOOL_BLOCK_PADDING_X))
            .py(theme.space(8.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(icon_svg(icon, 14.0).text_color(theme.mockup_text_muted))
                    .child(
                        div()
                            .font_family(theme.font_sans()[0].clone())
                            .text_size(theme.font(TOOL_NAME_SIZE))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child(
                                self.presentation.as_ref().map_or_else(
                                    || self.tool_name.clone(),
                                    |card| card.title.clone(),
                                ),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .text_size(theme.font(TOOL_META_SIZE))
                            .text_color(theme.mockup_text_dim)
                            .child(duration_str),
                    )
                    .child(self.render_status(theme, reduced)),
            )
    }

    fn render_structured_fields(&self, theme: &HermesTheme) -> Option<Div> {
        if self.presentation.is_none() || self.structured_rows.is_empty() {
            return None;
        }
        let mut rows = div()
            .w_full()
            .px(theme.space(TOOL_BLOCK_PADDING_X))
            .py(theme.space(10.0))
            .flex()
            .flex_col()
            .gap(theme.space(7.0));
        for (label, text) in &self.structured_rows {
            rows = rows.child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(theme.space(12.0))
                    .child(
                        div()
                            .w(px(120.0))
                            .flex_shrink_0()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(label.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme.font(11.5))
                            .text_color(theme.mockup_text)
                            .child(text.clone()),
                    ),
            );
        }
        Some(rows)
    }

    /// Renders one fold header (caret chevron + label).
    fn render_fold_header(
        &self,
        theme: &HermesTheme,
        fold_id: &str,
        label: &str,
        text: &str,
        expanded: bool,
        on_click: Option<&ToolFoldClickHandler>,
        on_copy: Option<&TextCopyHandler>,
        reveal: Option<(RevealMotion, &App)>,
    ) -> AnyElement {
        let progress = reveal
            .map(|(reveal, cx)| reveal.values(cx).spatial)
            .unwrap_or(f32::from(expanded));
        let caret = icon_svg("chevron-right", 12.0)
            .text_color(theme.mockup_text_dim)
            .with_transformation(Transformation::rotate(radians(
                progress.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2,
            )));
        let header = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap_1()
            .px(theme.space(TOOL_BLOCK_PADDING_X))
            .py(theme.space(4.0))
            .child(caret)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(theme.font(TOOL_META_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child(label.to_string()),
            )
            .child(copy_button(
                &format!("tool_{fold_id}_{}", self.call_id),
                text,
                on_copy,
                theme,
            ));
        if let Some(on_click) = on_click {
            let call_id = self.call_id.clone();
            let on_click = on_click.clone();
            let selector = format!("tool_{fold_id}_{call_id}");
            header
                .id(SharedString::from(format!("tool_{fold_id}_{}", call_id)))
                .debug_selector(move || selector)
                .cursor_pointer()
                .hover(|s| s.bg(theme.mockup_hover))
                .on_click(move |event, window, cx| on_click(&call_id, event, window, cx))
                .into_any_element()
        } else {
            header.into_any_element()
        }
    }

    /// Renders the tool input / parameters fold.
    fn render_input_fold(
        &self,
        theme: &HermesTheme,
        on_click: Option<&ToolFoldClickHandler>,
        on_copy: Option<&TextCopyHandler>,
        reveal: Option<(RevealMotion, &App)>,
    ) -> Div {
        let mut section = div().w_full().min_w_0().overflow_hidden().flex().flex_col();
        section = section.child(self.render_fold_header(
            theme,
            "input",
            "Input",
            &self.arguments_json,
            self.input_expanded,
            on_click,
            on_copy,
            reveal,
        ));

        let values = reveal.map(|(reveal, cx)| reveal.values(cx));
        if values.map_or(self.input_expanded, RevealValues::is_visible) {
            let body = self.render_mono_block(theme, false);
            let body = if let (Some((reveal, _)), Some(values)) = (reveal, values) {
                reveal.collapsible(body, values).into_any_element()
            } else {
                body.into_any_element()
            };
            section = section.child(body);
        }

        section
    }

    /// Renders the output / observation fold.
    fn render_output_fold(
        &self,
        theme: &HermesTheme,
        on_click: Option<&ToolFoldClickHandler>,
        on_copy: Option<&TextCopyHandler>,
        reveal: Option<(RevealMotion, &App)>,
    ) -> Option<Div> {
        let output = self.output_text.as_ref()?;
        let mut section = div().w_full().min_w_0().overflow_hidden().flex().flex_col();
        section = section.child(self.render_fold_header(
            theme,
            "output",
            "Response",
            output,
            self.output_expanded,
            on_click,
            on_copy,
            reveal,
        ));

        let values = reveal.map(|(reveal, cx)| reveal.values(cx));
        if values.map_or(self.output_expanded, RevealValues::is_visible) {
            let body = self.render_mono_block(theme, true);
            let body = if let (Some((reveal, _)), Some(values)) = (reveal, values) {
                reveal.collapsible(body, values).into_any_element()
            } else {
                body.into_any_element()
            };
            section = section.child(body);
        }

        Some(section)
    }

    /// Renders a payload block from the card's memoized fold preview.
    fn render_mono_block(&self, theme: &HermesTheme, is_output: bool) -> Stateful<Div> {
        let (preview, truncated) = if is_output {
            self.output_preview.clone().unwrap_or_default()
        } else {
            self.input_preview.clone().unwrap_or_default()
        };
        let mut block = div()
            .w_full()
            .min_w_0()
            .max_w_full()
            .max_h(px(PAYLOAD_MAX_HEIGHT))
            .scroll_both(&format!(
                "tool_{}_{}_scroll",
                self.call_id,
                if is_output { "output" } else { "input" }
            ))
            .font_family(theme.font_sans()[0].clone())
            .text_size(theme.font(TOOL_BODY_SIZE))
            .line_height(px(TOOL_BODY_LINE_HEIGHT))
            .px(theme.space(TOOL_BLOCK_PADDING_X))
            .py(theme.space(TOOL_BLOCK_PADDING_Y))
            .bg(theme.mockup_body)
            .text_color(if is_output && self.status == ToolStatus::Failed {
                theme.rose_fg()
            } else {
                theme.mockup_text_muted
            })
            .child(
                div()
                    .whitespace_nowrap()
                    .child(crate::ui::SelectableText::new(
                        format!(
                            "sel_tool_{}_{}",
                            self.call_id,
                            if is_output { "out" } else { "in" }
                        ),
                        preview,
                        None,
                        theme.selection_tint().into(),
                    )),
            );
        if truncated {
            block = block.child(preview_notice(theme));
        }
        block
    }

    /// The diff view hosted by this card, when the tool call produced a diff.
    pub fn diff_view(&self) -> Option<&DiffView> {
        self.diff.as_ref()
    }

    pub fn render(&self, theme: &HermesTheme) -> Div {
        self.render_with_fold_handlers(theme, None, None, None)
    }

    pub fn render_with_fold_handlers(
        &self,
        theme: &HermesTheme,
        on_input: Option<ToolFoldClickHandler>,
        on_output: Option<ToolFoldClickHandler>,
        on_copy: Option<TextCopyHandler>,
    ) -> Div {
        self.render_inner(theme, on_input, on_output, on_copy, None, None)
    }

    pub fn render_with_fold_handlers_motion(
        &self,
        theme: &HermesTheme,
        on_input: Option<ToolFoldClickHandler>,
        on_output: Option<ToolFoldClickHandler>,
        on_copy: Option<TextCopyHandler>,
        window: &mut Window,
        cx: &mut App,
        owner: EntityId,
    ) -> Div {
        let input =
            RevealMotion::for_identity(owner, "tool_reveal", &format!("{}:input", self.call_id));
        let output =
            RevealMotion::for_identity(owner, "tool_reveal", &format!("{}:output", self.call_id));
        input.ensure(window, cx, f32::from(self.input_expanded));
        output.ensure(window, cx, f32::from(self.output_expanded));
        self.render_inner(
            theme,
            on_input,
            on_output,
            on_copy,
            Some((input, cx)),
            Some((output, cx)),
        )
    }

    /// Renders the compact inline details drawer shown when a single timeline
    /// tool row is expanded (`Parameters`, optional `Diff`, and `Output`).
    pub fn render_details_drawer(
        &self,
        theme: &HermesTheme,
        on_input: Option<ToolFoldClickHandler>,
        on_output: Option<ToolFoldClickHandler>,
        on_copy: Option<TextCopyHandler>,
    ) -> Div {
        self.render_drawer_inner(theme, on_input, on_output, on_copy, None, None)
    }

    pub fn render_details_drawer_motion(
        &self,
        theme: &HermesTheme,
        on_input: Option<ToolFoldClickHandler>,
        on_output: Option<ToolFoldClickHandler>,
        on_copy: Option<TextCopyHandler>,
        window: &mut Window,
        cx: &mut App,
        owner: EntityId,
    ) -> Div {
        let input =
            RevealMotion::for_identity(owner, "tool_reveal", &format!("{}:input", self.call_id));
        let output =
            RevealMotion::for_identity(owner, "tool_reveal", &format!("{}:output", self.call_id));
        input.ensure(window, cx, f32::from(self.input_expanded));
        output.ensure(window, cx, f32::from(self.output_expanded));
        self.render_drawer_inner(
            theme,
            on_input,
            on_output,
            on_copy,
            Some((input, cx)),
            Some((output, cx)),
        )
    }

    fn render_drawer_inner(
        &self,
        theme: &HermesTheme,
        on_input: Option<ToolFoldClickHandler>,
        on_output: Option<ToolFoldClickHandler>,
        on_copy: Option<TextCopyHandler>,
        input_reveal: Option<(RevealMotion, &App)>,
        output_reveal: Option<(RevealMotion, &App)>,
    ) -> Div {
        let mut card = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .border_1()
            .border_color(theme.spine_border())
            .bg(theme.mockup_surface)
            .overflow_hidden()
            .child(self.render_input_fold(
                theme,
                on_input.as_ref(),
                on_copy.as_ref(),
                input_reveal,
            ));

        if let Some(diff_view) = &self.diff {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .border_t_1()
                    .border_color(theme.mockup_border)
                    .child(diff_view.render_with_copy(
                        theme,
                        on_copy.as_ref(),
                        &format!("tool_diff_{}", self.call_id),
                    )),
            );
        }

        if let Some(output_fold) =
            self.render_output_fold(theme, on_output.as_ref(), on_copy.as_ref(), output_reveal)
        {
            card = card.child(output_fold);
        }

        card
    }

    fn render_inner(
        &self,
        theme: &HermesTheme,
        on_input: Option<ToolFoldClickHandler>,
        on_output: Option<ToolFoldClickHandler>,
        on_copy: Option<TextCopyHandler>,
        input_reveal: Option<(RevealMotion, &App)>,
        output_reveal: Option<(RevealMotion, &App)>,
    ) -> Div {
        let reduced = input_reveal
            .as_ref()
            .map(|(_, cx)| motion::MotionSystem::is_reduced(cx))
            .unwrap_or(true);
        let mut card = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .rounded(px(TOOL_CARD_RADIUS))
            .border_1()
            .border_color(theme.mockup_border)
            .bg(theme.mockup_surface)
            .overflow_hidden()
            .child(self.render_header(theme, reduced));
        if let Some(fields) = self.render_structured_fields(theme) {
            card = card.child(fields);
        }
        card = card.child(self.render_input_fold(
            theme,
            on_input.as_ref(),
            on_copy.as_ref(),
            input_reveal,
        ));

        if let Some(diff_view) = &self.diff {
            card = card.child(
                div()
                    .w_full()
                    .min_w_0()
                    .border_t_1()
                    .border_color(theme.mockup_border)
                    .child(diff_view.render_with_copy(
                        theme,
                        on_copy.as_ref(),
                        &format!("tool_diff_{}", self.call_id),
                    )),
            );
        }

        if let Some(output_fold) =
            self.render_output_fold(theme, on_output.as_ref(), on_copy.as_ref(), output_reveal)
        {
            card = card.child(output_fold);
        }

        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn test_tool_icons_and_status() {
        let theme = HermesTheme::default();

        assert_eq!(tool_icon("run_command"), "bolt");
        assert_eq!(tool_icon("write_file"), "pencil");
        assert_eq!(tool_icon("read_file"), "notebooks");
        assert_eq!(tool_icon("web_search"), "search");
        assert_eq!(tool_icon("unknown_tool"), "settings");

        // D21: status glyphs are SVG icon names / spinner, never ⏳✓✗.
        assert_eq!(ToolStatus::Running.icon_name(), None);
        assert_eq!(ToolStatus::Success.icon_name(), Some("check"));
        assert_eq!(ToolStatus::Failed.icon_name(), Some("x"));
        assert_eq!(ToolStatus::Success.color(&theme), theme.sage_fg());
        assert_eq!(ToolStatus::Failed.color(&theme), theme.rose_fg());
        assert_eq!(ToolStatus::Running.color(&theme), theme.accent_blue());
    }

    #[test]
    fn test_tool_card_builder_and_toggles() {
        let mut card = ToolCallCard::new("tc_1", "run_command", r#"{"cmd":"cargo test"}"#)
            .with_output("test result: ok. 14 passed")
            .with_duration(142);

        assert_eq!(card.tool_name, "run_command");
        assert_eq!(card.status, ToolStatus::Success);
        assert_eq!(card.duration_ms, Some(142));
        assert!(!card.input_expanded);
        assert!(card.output_expanded);

        card.toggle_input();
        assert!(card.input_expanded);

        card.toggle_output();
        assert!(!card.output_expanded);
    }

    #[test]
    fn structured_fields_are_typed_bounded_and_secret_free() {
        use hex_protocol::models::{ExtensionCardField, ExtensionCardFieldType};
        let arguments = serde_json::json!({
            "document": {"path": "docs/guide.md", "pages": 12, "ready": true, "api_key": "hidden"},
            "long": "x".repeat(500),
        });
        let field = |path: &str, field_type| ExtensionCardField {
            label: "Field".into(),
            path: path.into(),
            field_type,
        };
        assert_eq!(
            structured_field_text(
                &arguments,
                &field("document.path", ExtensionCardFieldType::Text)
            )
            .as_deref(),
            Some("docs/guide.md")
        );
        assert_eq!(
            structured_field_text(
                &arguments,
                &field("document.pages", ExtensionCardFieldType::Number)
            )
            .as_deref(),
            Some("12")
        );
        assert_eq!(
            structured_field_text(
                &arguments,
                &field("document.ready", ExtensionCardFieldType::Boolean)
            )
            .as_deref(),
            Some("true")
        );
        assert!(structured_field_text(
            &arguments,
            &field("document.api_key", ExtensionCardFieldType::Text)
        )
        .is_none());
        assert!(structured_field_text(
            &arguments,
            &field("document.private-key", ExtensionCardFieldType::Text)
        )
        .is_none());
        assert!(structured_field_text(
            &arguments,
            &field("document.path", ExtensionCardFieldType::Number)
        )
        .is_none());
        assert_eq!(
            structured_field_text(&arguments, &field("long", ExtensionCardFieldType::Text))
                .unwrap()
                .chars()
                .count(),
            240
        );
    }

    #[test]
    fn structured_card_binding_cannot_style_another_owner_or_builtin_tool() {
        use hex_protocol::models::{ExtensionPresentation, ExtensionStructuredCard};
        let card = ExtensionStructuredCard {
            extension_id: "com.example.demo".into(),
            tool_name: "ext:com.example.demo:docs__read".into(),
            title: "Docs".into(),
            fields: vec![],
        };
        let mut presentation = ExtensionPresentation::default();
        presentation.structured_cards.push(card);
        assert!(presentation
            .card_for_tool("ext:com.example.demo:docs__read")
            .is_some());
        assert!(presentation.card_for_tool("ext:other:docs__read").is_none());
        assert!(presentation.card_for_tool("read_file").is_none());
    }

    #[test]
    fn test_tool_output_preview_formats_content_streams_and_strips_gateway_metadata() {
        let cargo_json = r#"{"ok": true, "path": "Cargo.toml", "content": "[workspace]\nresolver = \"2\"\nmembers = [\n    \"crates/hex-protocol\",\n    \"crates/hex-tui\",\n]\n", "size": 90, "_replayed": false, "_call_id": "cal_61b33b5501e1", "_duration_ms": 1.192, "_result_sha256": "bc2761881f27d81...", "_truncated": true}"#;
        let (cargo_preview, _) = tool_output_preview(cargo_json);
        assert_eq!(
            cargo_preview.as_ref(),
            "[workspace]\nresolver = \"2\"\nmembers = [\n    \"crates/hex-protocol\",\n    \"crates/hex-tui\",\n]"
        );

        let term_json = r#"{"ok": false, "stdout": "line 1\n", "stderr": "boom\n", "exit_code": 2, "_call_id": "cal_1"}"#;
        let (term_preview, _) = tool_output_preview(term_json);
        assert_eq!(
            term_preview.as_ref(),
            "line 1\n[stderr]\nboom\n[exit code 2]"
        );

        let list_json =
            r#"{"ok": true, "entries": ["src/main.rs", "Cargo.toml"], "_replayed": false}"#;
        let (list_preview, _) = tool_output_preview(list_json);
        assert_eq!(list_preview.as_ref(), "src/main.rs\nCargo.toml");

        let err_json = r#"{"ok": false, "error": "Denied by gateway policy: outside root", "_call_id": "cal_2"}"#;
        assert_eq!(
            extract_error_summary(err_json).as_deref(),
            Some("Denied by gateway policy: outside root")
        );
    }
}
