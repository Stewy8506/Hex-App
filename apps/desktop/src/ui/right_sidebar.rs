//! Collapsible right session-context sidebar for HEX Desktop.
//!
//! Renders up to eight live, self-hiding sections in vertical order:
//! 1. `Context usage` (tokens consumed against the window, threshold colored)
//! 2. `Environment` (diff `+N / -M`, `Local` vs `Cloud`, git branch; no commit/push)
//! 3. `Background processes` (runtime PTYs with live status; opens the tail view)
//! 4. `Subagents` (hidden unless at least one subagent was sanctioned in chat)
//! 5. `Skills & Tools` (skills and tools used during the chat)
//! 6. `Websites` (all websites visited or returned by web tools)
//! 7. `Artifacts` (created documents: plans and `write_file` outputs)
//! 8. `Sources` (user-uploaded attachments: images, documents, files)
//!
//! Empty sections are never rendered.

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use hex_protocol::models::SubagentInfo;
use serde_json::Value;

use crate::theme::HermesTheme;
use crate::ui::feed::{MessageFeed, MessageItem};
use crate::ui::icon_svg;
use crate::ui::token_gauge::format_token_number;
use crate::ui::tool_card::{tool_icon, ToolCallCard, ToolStatus};

pub const RIGHT_SIDEBAR_WIDTH: f32 = 264.0;
pub const RIGHT_SIDEBAR_MIN_WIDTH: f32 = 220.0;
pub const RIGHT_SIDEBAR_MAX_WIDTH: f32 = 380.0;
pub const RIGHT_SIDEBAR_BREAKPOINT_WIDTH: f32 = 1040.0;
pub const RIGHT_SIDEBAR_FOLD_LIMIT: usize = 5;

const SECTION_PAD_X: f32 = 12.0;
const SECTION_PAD_Y: f32 = 14.0;
const ROW_PAD_X: f32 = 0.0;
const ROW_PAD_Y: f32 = 5.0;
const ROW_RADIUS: f32 = crate::theme::RadiusTokens::ROW;
const BADGE_SIZE: f32 = 22.0;
const BADGE_RADIUS: f32 = crate::theme::RadiusTokens::CONTROL;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RightSidebarSection {
    Subagents,
    SkillsAndTools,
    Websites,
    Artifacts,
    Sources,
    Processes,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightSubagentStatus {
    Running,
    Completed,
    Failed,
    Interrupted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightProcessStatus {
    Running,
    Completed,
    Failed,
    Killed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightProcessEntry {
    pub id: String,
    pub command: String,
    pub status: RightProcessStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightContextStatus {
    Normal,
    Warning,
    Critical,
}

impl RightContextStatus {
    pub fn for_usage(
        used_tokens: usize,
        max_tokens: usize,
        warning_percent: u8,
        critical_percent: u8,
    ) -> Self {
        let max_tokens = max_tokens.max(1);
        let percentage = used_tokens as f64 / max_tokens as f64 * 100.0;
        if percentage >= critical_percent as f64 {
            Self::Critical
        } else if percentage >= warning_percent as f64 {
            Self::Warning
        } else {
            Self::Normal
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightContextInfo {
    pub used_tokens: usize,
    pub max_tokens: usize,
    /// Output tokens of the most recent completed turn.
    pub last_output_tokens: usize,
    pub status: RightContextStatus,
}

impl RightContextInfo {
    pub fn percentage(&self) -> f64 {
        (self.used_tokens as f64 / self.max_tokens.max(1) as f64 * 100.0).clamp(0.0, 100.0)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightFileKind {
    Image,
    Markdown,
    Document,
    Code,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightEnvironmentInfo {
    pub is_cloud: bool,
    pub branch: Option<String>,
    /// `Some((additions, deletions))` when inside a git repo, `None` otherwise.
    pub diff_stats: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightSubagentEntry {
    pub id: String,
    pub role: String,
    pub goal: String,
    pub status: RightSubagentStatus,
    pub elapsed_seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightSkillOrToolEntry {
    pub name: String,
    pub is_skill: bool,
    pub icon_name: String,
    pub count: usize,
    pub running: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightWebsiteEntry {
    pub url: String,
    pub display_label: String,
    pub is_github: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightArtifactEntry {
    pub title: String,
    pub path: String,
    pub kind: RightFileKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightSourceEntry {
    pub label: String,
    pub path: String,
    pub kind: RightFileKind,
}

/// A git worktree of the active project shown in the context rail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RightWorktreeInfo {
    pub path: String,
    pub branch: String,
    pub is_current: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RightSidebarData {
    pub context: Option<RightContextInfo>,
    pub environment: Option<RightEnvironmentInfo>,
    pub worktrees: Vec<RightWorktreeInfo>,
    pub processes: Vec<RightProcessEntry>,
    pub subagents: Vec<RightSubagentEntry>,
    pub skills_and_tools: Vec<RightSkillOrToolEntry>,
    pub websites: Vec<RightWebsiteEntry>,
    pub artifacts: Vec<RightArtifactEntry>,
    pub sources: Vec<RightSourceEntry>,
}

impl RightSidebarData {
    pub fn is_empty(&self) -> bool {
        self.context.is_none()
            && self.environment.is_none()
            && self.worktrees.is_empty()
            && self.processes.is_empty()
            && self.subagents.is_empty()
            && self.skills_and_tools.is_empty()
            && self.websites.is_empty()
            && self.artifacts.is_empty()
            && self.sources.is_empty()
    }

    /// Environment is supporting context. The rail earns permanent screen
    /// space only after the turn has produced something to inspect.
    pub fn has_activity(&self) -> bool {
        self.context.is_some()
            || !self.processes.is_empty()
            || !self.subagents.is_empty()
            || !self.skills_and_tools.is_empty()
            || !self.websites.is_empty()
            || !self.artifacts.is_empty()
            || !self.sources.is_empty()
    }

    pub fn extract(
        feed: &MessageFeed,
        has_environment_context: bool,
        is_cloud: bool,
        git_branch: &str,
        git_diff_stats: Option<(usize, usize)>,
        acp_subagents: &[SubagentInfo],
        now_epoch: f64,
    ) -> Self {
        let environment = if has_environment_context {
            let trimmed_branch = git_branch.trim();
            let branch =
                if trimmed_branch.is_empty() || trimmed_branch == "…" || trimmed_branch == "no git"
                {
                    None
                } else {
                    Some(trimmed_branch.to_string())
                };
            Some(RightEnvironmentInfo {
                is_cloud,
                branch,
                diff_stats: git_diff_stats,
            })
        } else {
            None
        };

        let mut subagent_map: HashMap<String, usize> = HashMap::new();
        let mut subagents: Vec<RightSubagentEntry> = Vec::new();
        for sa in acp_subagents {
            let status = if sa.interrupted {
                RightSubagentStatus::Interrupted
            } else if sa.is_running() {
                RightSubagentStatus::Running
            } else if sa.result.as_ref().is_some_and(|r| r.error.is_some())
                || sa.status.eq_ignore_ascii_case("failed")
                || sa.status.eq_ignore_ascii_case("error")
            {
                RightSubagentStatus::Failed
            } else {
                RightSubagentStatus::Completed
            };
            let elapsed = if sa.started_at > 0.0 {
                Some(sa.elapsed_seconds(now_epoch))
            } else {
                None
            };
            subagent_map.insert(sa.subagent_id.clone(), subagents.len());
            subagents.push(RightSubagentEntry {
                id: sa.subagent_id.clone(),
                role: if sa.role.trim().is_empty() {
                    "general".to_string()
                } else {
                    sa.role.clone()
                },
                goal: sa.goal.clone(),
                status,
                elapsed_seconds: elapsed,
            });
        }

        let mut skill_tool_index: HashMap<(bool, String), usize> = HashMap::new();
        let mut skills_and_tools: Vec<RightSkillOrToolEntry> = Vec::new();
        let mut seen_urls: HashSet<String> = HashSet::new();
        let mut websites: Vec<RightWebsiteEntry> = Vec::new();
        let mut seen_artifacts: HashSet<String> = HashSet::new();
        let mut artifacts: Vec<RightArtifactEntry> = Vec::new();
        let mut seen_sources: HashSet<String> = HashSet::new();
        let mut sources: Vec<RightSourceEntry> = Vec::new();

        for item in feed.iter_items() {
            match item {
                MessageItem::User(user) => {
                    for path in &user.attachments {
                        let trimmed = path.trim();
                        if trimmed.is_empty() || !seen_sources.insert(trimmed.to_string()) {
                            continue;
                        }
                        sources.push(RightSourceEntry {
                            label: file_basename(trimmed),
                            path: trimmed.to_string(),
                            kind: classify_file_kind(trimmed),
                        });
                    }
                }
                MessageItem::PlanArtifact(card) => {
                    let key = if card.plan.path.trim().is_empty() {
                        card.plan.title.clone()
                    } else {
                        card.plan.path.clone()
                    };
                    if seen_artifacts.insert(key) {
                        let title = if !card.plan.title.trim().is_empty() {
                            card.plan.title.clone()
                        } else {
                            file_basename(&card.plan.path)
                        };
                        artifacts.push(RightArtifactEntry {
                            title,
                            path: card.plan.path.clone(),
                            kind: RightFileKind::Markdown,
                        });
                    }
                }
                MessageItem::Assistant(assistant) => {
                    for tc in &assistant.tool_calls {
                        collect_tool_call_telemetry(
                            tc,
                            &mut subagent_map,
                            &mut subagents,
                            &mut skill_tool_index,
                            &mut skills_and_tools,
                            &mut seen_urls,
                            &mut websites,
                            &mut seen_artifacts,
                            &mut artifacts,
                        );
                    }
                }
                MessageItem::SystemNotice(_)
                | MessageItem::Approval(_)
                | MessageItem::Clarify(_) => {}
            }
        }

        Self {
            context: None,
            environment,
            worktrees: Vec::new(),
            processes: Vec::new(),
            subagents,
            skills_and_tools,
            websites,
            artifacts,
            sources,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_tool_call_telemetry(
    tc: &ToolCallCard,
    subagent_map: &mut HashMap<String, usize>,
    subagents: &mut Vec<RightSubagentEntry>,
    skill_tool_index: &mut HashMap<(bool, String), usize>,
    skills_and_tools: &mut Vec<RightSkillOrToolEntry>,
    seen_urls: &mut HashSet<String>,
    websites: &mut Vec<RightWebsiteEntry>,
    seen_artifacts: &mut HashSet<String>,
    artifacts: &mut Vec<RightArtifactEntry>,
) {
    let args = serde_json::from_str::<Value>(&tc.arguments_json).ok();
    let is_running = matches!(tc.status, ToolStatus::Running);

    // 1. Subagents (immediate feed fallback / enrichment alongside session/subagents)
    if tc.tool_name == "delegate" {
        let role = args
            .as_ref()
            .and_then(|v| v.get("role"))
            .and_then(Value::as_str)
            .unwrap_or("general")
            .to_string();
        let goal = args
            .as_ref()
            .and_then(|v| v.get("goal"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let parsed_id = tc
            .output_text
            .as_deref()
            .and_then(|out| serde_json::from_str::<Value>(out).ok())
            .and_then(|v| {
                v.get("subagent_id")
                    .or_else(|| v.get("subagentId"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| tc.call_id.clone());

        let status = match tc.status {
            ToolStatus::Running => RightSubagentStatus::Running,
            ToolStatus::Success => RightSubagentStatus::Completed,
            ToolStatus::Failed => RightSubagentStatus::Failed,
        };

        if let Some(&idx) = subagent_map.get(&parsed_id) {
            if subagents[idx].goal.is_empty() && !goal.is_empty() {
                subagents[idx].goal = goal;
            }
        } else if !subagent_map.contains_key(&tc.call_id) {
            subagent_map.insert(parsed_id.clone(), subagents.len());
            subagents.push(RightSubagentEntry {
                id: parsed_id,
                role,
                goal,
                status,
                elapsed_seconds: tc.duration_ms.map(|ms| ms / 1000),
            });
        }
    }

    // 2. Skills & Tools (only activated skills and special/MCP/extension tools,
    // skipping routine built-in file, shell, search, planning, and subagent tools)
    if let Some(skill_name) = detect_skill_invocation(&tc.tool_name, args.as_ref()) {
        record_skill_or_tool(
            skill_tool_index,
            skills_and_tools,
            skill_name,
            true,
            "sparkles".to_string(),
            is_running,
        );
    } else if !is_routine_builtin_tool(&tc.tool_name) {
        record_skill_or_tool(
            skill_tool_index,
            skills_and_tools,
            tc.tool_name.clone(),
            false,
            tool_icon(&tc.tool_name).to_string(),
            is_running,
        );
    }

    // 3. Websites (web_extract, browser, web_search args + output URLs)
    if let Some(ref val) = args {
        if matches!(
            tc.tool_name.as_str(),
            "web_extract" | "browser" | "web_search"
        ) || tc.tool_name.contains("browser")
            || tc.tool_name.contains("web")
        {
            if let Some(url) = val.get("url").and_then(Value::as_str) {
                push_website(seen_urls, websites, url);
            }
        }
    }
    if matches!(
        tc.tool_name.as_str(),
        "web_search" | "web_extract" | "browser"
    ) || tc.tool_name.contains("browser")
    {
        if let Some(ref out) = tc.output_text {
            extract_urls_from_text(out, seen_urls, websites);
        }
    }

    // 4. Artifacts (documents created via write_file)
    if matches!(tc.tool_name.as_str(), "write_file" | "write_plan") {
        if let Some(path) = args
            .as_ref()
            .and_then(|v| {
                v.get("path")
                    .or_else(|| v.get("file_path"))
                    .or_else(|| v.get("Path"))
            })
            .and_then(Value::as_str)
        {
            let trimmed = path.trim();
            if !trimmed.is_empty() && seen_artifacts.insert(trimmed.to_string()) {
                artifacts.push(RightArtifactEntry {
                    title: file_basename(trimmed),
                    path: trimmed.to_string(),
                    kind: classify_file_kind(trimmed),
                });
            }
        }
    }
}

fn record_skill_or_tool(
    index: &mut HashMap<(bool, String), usize>,
    entries: &mut Vec<RightSkillOrToolEntry>,
    name: String,
    is_skill: bool,
    icon_name: String,
    running: bool,
) {
    let key = (is_skill, name.clone());
    if let Some(&pos) = index.get(&key) {
        entries[pos].count += 1;
        if running {
            entries[pos].running = true;
        }
    } else {
        index.insert(key, entries.len());
        entries.push(RightSkillOrToolEntry {
            name,
            is_skill,
            icon_name,
            count: 1,
            running,
        });
    }
}

fn is_routine_builtin_tool(tool_name: &str) -> bool {
    matches!(
        tool_name,
        "read_file"
            | "list_files"
            | "search_files"
            | "write_file"
            | "patch"
            | "edit_file"
            | "terminal"
            | "bash"
            | "run_command"
            | "run_tests"
            | "process"
            | "start_process"
            | "read_terminal"
            | "kill_process"
            | "list_processes"
            | "web_search"
            | "web_extract"
            | "todo"
            | "write_plan"
            | "clarify"
            | "memory"
            | "session_search"
            | "delegate"
            | "subagent_status"
            | "subagent_wait"
            | "ask_peer"
            | "lsp_diagnostics"
            | "lsp_definition"
            | "lsp_references"
            | "lsp_hover"
            | "git_push_remote"
            | "modify_system_policy"
    )
}

fn detect_skill_invocation(tool_name: &str, args: Option<&Value>) -> Option<String> {
    if let Some(rest) = tool_name.strip_prefix("skill:") {
        if !rest.is_empty() {
            return Some(rest.to_string());
        }
    }
    if matches!(tool_name, "use_skill" | "load_skill" | "skill") {
        if let Some(name) = args.and_then(|v| {
            v.get("skill")
                .or_else(|| v.get("name"))
                .or_else(|| v.get("skill_name"))
                .and_then(Value::as_str)
        }) {
            if !name.trim().is_empty() {
                return Some(name.trim().to_string());
            }
        }
    }
    if tool_name == "read_file" {
        if let Some(path) = args.and_then(|v| {
            v.get("path")
                .or_else(|| v.get("file_path"))
                .or_else(|| v.get("Path"))
                .and_then(Value::as_str)
        }) {
            let normalized = path.replace('\\', "/");
            if normalized.ends_with("/SKILL.md") || normalized == "SKILL.md" {
                let p = Path::new(&normalized);
                if let Some(parent) = p
                    .parent()
                    .and_then(|d| d.file_name())
                    .and_then(|s| s.to_str())
                {
                    if !parent.is_empty() {
                        return Some(parent.to_string());
                    }
                }
            }
        }
    }
    None
}

fn extract_urls_from_text(
    text: &str,
    seen: &mut HashSet<String>,
    websites: &mut Vec<RightWebsiteEntry>,
) {
    for token in text.split_whitespace() {
        let mut candidate = token.trim_matches(|c: char| {
            matches!(
                c,
                '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';'
            )
        });
        if let Some(idx) = candidate
            .find("http://")
            .or_else(|| candidate.find("https://"))
        {
            candidate = &candidate[idx..];
            if let Some(end) = candidate.find(['"', '\'', ')', ']', '>', ',', ';']) {
                candidate = &candidate[..end];
            }
            let candidate = candidate.trim_end_matches('.');
            push_website(seen, websites, candidate);
        }
    }
}

fn push_website(seen: &mut HashSet<String>, websites: &mut Vec<RightWebsiteEntry>, raw_url: &str) {
    let trimmed = raw_url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return;
    }
    let stripped = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    if stripped.is_empty() {
        return;
    }
    let normalized = trimmed.trim_end_matches('/').to_string();
    if !seen.insert(normalized) {
        return;
    }
    let host = stripped.split('/').next().unwrap_or("");
    let is_github = host.eq_ignore_ascii_case("github.com")
        || host.to_ascii_lowercase().ends_with(".github.com");
    websites.push(RightWebsiteEntry {
        url: trimmed.to_string(),
        display_label: stripped.trim_end_matches('/').to_string(),
        is_github,
    });
}

fn file_basename(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .map(str::to_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| path.to_string())
}

pub fn classify_file_kind(path: &str) -> RightFileKind {
    let ext = Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "webp" | "gif" | "svg" | "bmp" | "heic" => RightFileKind::Image,
        "md" | "mdx" | "markdown" => RightFileKind::Markdown,
        "txt" | "pdf" | "doc" | "docx" | "csv" | "rtf" => RightFileKind::Document,
        _ => RightFileKind::Code,
    }
}

#[derive(Clone, Default)]
pub struct RightSidebarHandlers {
    pub on_open_url: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    pub on_open_path: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    pub on_toggle_section: Option<Rc<dyn Fn(RightSidebarSection, &mut Window, &mut App)>>,
    pub on_select_subagent: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    /// Opens the process supervisor with the clicked process selected.
    pub on_select_process: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    /// Opens the working-tree review / commit modal.
    pub on_review_changes: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    /// Switches the workspace to a worktree path.
    pub on_select_worktree: Option<Rc<dyn Fn(&str, &mut Window, &mut App)>>,
    /// Opens the worktree manager.
    pub on_manage_worktrees: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RightSidebarView {
    pub expanded_sections: HashSet<RightSidebarSection>,
}

impl RightSidebarView {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn toggle_section_expanded(&mut self, section: RightSidebarSection) {
        if !self.expanded_sections.remove(&section) {
            self.expanded_sections.insert(section);
        }
    }

    pub fn render_with_width(
        &self,
        theme: &HermesTheme,
        data: &RightSidebarData,
        handlers: &RightSidebarHandlers,
        width: f32,
    ) -> Div {
        let mut root = div()
            .debug_selector(|| "right_sidebar".to_string())
            .w(px(width))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme.mockup_canvas);

        let mut scroll = div()
            .id("right_sidebar_scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .px(theme.space(SECTION_PAD_X))
            .py(theme.space(SECTION_PAD_Y))
            .flex()
            .flex_col()
            .gap(theme.space(18.0));

        // 1. Context usage (window consumption; hidden until the runtime reports it)
        if let Some(context) = &data.context {
            scroll = scroll.child(render_context_usage_section(theme, context));
        }

        // 2. Environment (branch, diff stats, review entry point)
        if let Some(env) = &data.environment {
            scroll = scroll.child(render_environment_section(theme, env, handlers));
        }

        // 2b. Worktrees (parallel agent workspaces)
        if !data.worktrees.is_empty() {
            scroll = scroll.child(render_worktrees_section(theme, &data.worktrees, handlers));
        }

        // 3. Background processes (runtime PTYs; hidden if empty)
        if !data.processes.is_empty() {
            let expanded = self
                .expanded_sections
                .contains(&RightSidebarSection::Processes);
            scroll = scroll.child(render_processes_section(
                theme,
                &data.processes,
                expanded,
                handlers,
            ));
        }

        // 4. Subagents (hidden if empty)
        if !data.subagents.is_empty() {
            let expanded = self
                .expanded_sections
                .contains(&RightSidebarSection::Subagents);
            scroll = scroll.child(render_subagents_section(
                theme,
                &data.subagents,
                expanded,
                handlers,
            ));
        }

        // 5. Skills & Tools (hidden if empty)
        if !data.skills_and_tools.is_empty() {
            let expanded = self
                .expanded_sections
                .contains(&RightSidebarSection::SkillsAndTools);
            scroll = scroll.child(render_skills_tools_section(
                theme,
                &data.skills_and_tools,
                expanded,
                handlers,
            ));
        }

        // 6. Websites (hidden if empty)
        if !data.websites.is_empty() {
            let expanded = self
                .expanded_sections
                .contains(&RightSidebarSection::Websites);
            scroll = scroll.child(render_websites_section(
                theme,
                &data.websites,
                expanded,
                handlers,
            ));
        }

        // 7. Artifacts (created documents; hidden if empty)
        if !data.artifacts.is_empty() {
            let expanded = self
                .expanded_sections
                .contains(&RightSidebarSection::Artifacts);
            scroll = scroll.child(render_artifacts_section(
                theme,
                &data.artifacts,
                expanded,
                handlers,
            ));
        }

        // 8. Sources (user uploaded files; hidden if empty)
        if !data.sources.is_empty() {
            let expanded = self
                .expanded_sections
                .contains(&RightSidebarSection::Sources);
            scroll = scroll.child(render_sources_section(
                theme,
                &data.sources,
                expanded,
                handlers,
            ));
        }

        root = root.child(scroll);
        root
    }
}

fn section_header(theme: &HermesTheme, title: &str) -> Div {
    div()
        .px(theme.space(ROW_PAD_X))
        .pb(theme.space(4.0))
        .text_size(theme.font(12.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme.mockup_text_muted)
        .child(SharedString::from(title.to_string()))
}

fn compact_row(theme: &HermesTheme) -> Div {
    div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(9.0))
        .px(theme.space(ROW_PAD_X))
        .py(theme.space(ROW_PAD_Y))
        .rounded(px(ROW_RADIUS))
        .hover(|s| s.bg(theme.mockup_row_hover))
}

fn icon_badge(theme: &HermesTheme, icon_name: &str, tint: Rgba) -> Div {
    div()
        .w(px(BADGE_SIZE))
        .h(px(BADGE_SIZE))
        .rounded(px(BADGE_RADIUS))
        .bg(theme.mockup_chip)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(div().text_color(tint).child(icon_svg(icon_name, 14.0)))
}

fn file_kind_badge(theme: &HermesTheme, kind: RightFileKind) -> Div {
    match kind {
        RightFileKind::Markdown => div()
            .w(px(BADGE_SIZE))
            .h(px(BADGE_SIZE))
            .rounded(px(BADGE_RADIUS))
            .bg(theme.mockup_accent_chip_bg)
            .border_1()
            .border_color(theme.mockup_accent_border)
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .text_size(theme.font(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(theme.accent_blue)
            .child("M↓"),
        RightFileKind::Image => icon_badge(theme, "design", theme.accent_blue),
        RightFileKind::Document | RightFileKind::Code => {
            icon_badge(theme, "files", theme.mockup_text_muted)
        }
    }
}

fn show_more_row(
    theme: &HermesTheme,
    section: RightSidebarSection,
    total_count: usize,
    expanded: bool,
    handlers: &RightSidebarHandlers,
) -> Option<Stateful<Div>> {
    if total_count <= RIGHT_SIDEBAR_FOLD_LIMIT {
        return None;
    }
    let remaining = total_count - RIGHT_SIDEBAR_FOLD_LIMIT;
    let label = if expanded {
        "Show less".to_string()
    } else {
        format!("Show more ({remaining})")
    };
    let toggle = handlers.on_toggle_section.clone();
    Some(
        div()
            .id(("right_sidebar_fold", section as usize))
            .cursor_pointer()
            .px(theme.space(ROW_PAD_X))
            .py(theme.space(4.0))
            .rounded(px(ROW_RADIUS))
            .hover(|s| s.bg(theme.mockup_row_hover))
            .text_size(theme.font(12.0))
            .text_color(theme.mockup_text_dim)
            .on_click(move |_, window, cx| {
                if let Some(cb) = &toggle {
                    cb(section, window, cx);
                }
            })
            .child(label),
    )
}

fn render_context_usage_section(theme: &HermesTheme, info: &RightContextInfo) -> Div {
    let fraction = (info.used_tokens as f64 / info.max_tokens.max(1) as f64).clamp(0.0, 1.0) as f32;
    let emphasis = match info.status {
        RightContextStatus::Normal => theme.mockup_text_dim,
        RightContextStatus::Warning => theme.warning_amber(),
        RightContextStatus::Critical => theme.rose_fg(),
    };
    let fill = match info.status {
        RightContextStatus::Normal => theme.mockup_text_muted,
        RightContextStatus::Warning => theme.warning_amber(),
        RightContextStatus::Critical => theme.rose_fg(),
    };
    let mut detail = div()
        .w_full()
        .px(theme.space(ROW_PAD_X))
        .py(theme.space(ROW_PAD_Y))
        .flex()
        .flex_col()
        .gap(theme.space(6.0))
        .child(
            div()
                .w_full()
                .h(px(4.0))
                .rounded(px(crate::theme::RadiusTokens::INDICATOR))
                .bg(theme.mockup_track)
                .child(
                    div()
                        .h_full()
                        .w(relative(fraction))
                        .rounded(px(crate::theme::RadiusTokens::INDICATOR))
                        .bg(fill),
                ),
        )
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .text_size(theme.font(11.5))
                .child(
                    div()
                        .text_color(theme.mockup_text)
                        .child(SharedString::from(format!(
                            "{} / {}",
                            format_token_number(info.used_tokens),
                            format_token_number(info.max_tokens)
                        ))),
                )
                .child(div().text_color(emphasis).child(SharedString::from(format!(
                    "{}%",
                    info.percentage().round() as u32
                )))),
        );
    if info.last_output_tokens > 0 {
        detail = detail.child(
            div()
                .text_size(theme.font(11.5))
                .text_color(theme.mockup_text_dim)
                .child(SharedString::from(format!(
                    "Last reply · {} tokens",
                    format_token_number(info.last_output_tokens)
                ))),
        );
    }
    div()
        .debug_selector(|| "right_sidebar_context".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Context usage"))
        .child(detail)
}

fn render_environment_section(
    theme: &HermesTheme,
    env: &RightEnvironmentInfo,
    handlers: &RightSidebarHandlers,
) -> Div {
    let mut section = div()
        .debug_selector(|| "right_sidebar_environment".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Environment"));

    if let Some((additions, deletions)) = env.diff_stats {
        let mut row = compact_row(theme)
            .id("right_sidebar_review")
            .debug_selector(|| "right_sidebar_review".to_string())
            .child(icon_badge(theme, "git-branch", theme.mockup_text_muted));
        if additions == 0 && deletions == 0 {
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(12.5))
                    .text_color(theme.mockup_text)
                    .child("No changes"),
            );
        } else {
            row = row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(theme.font(12.0))
                    .child(
                        div()
                            .text_color(theme.sage_fg())
                            .child(format!("+{additions}")),
                    )
                    .child(
                        div()
                            .text_color(theme.rose_fg())
                            .child(format!("-{deletions}")),
                    ),
            );
        }
        if let Some(review) = &handlers.on_review_changes {
            let review = review.clone();
            row = row
                .cursor_pointer()
                .child(
                    div()
                        .flex_none()
                        .text_size(theme.font(11.0))
                        .text_color(theme.mockup_text_dim)
                        .child("Review"),
                )
                .on_click(move |_, window, cx| review(window, cx));
        }
        section = section.child(row);
    }

    section = section.child(
        compact_row(theme)
            .child(icon_badge(
                theme,
                if env.is_cloud { "cloud" } else { "device" },
                theme.mockup_text_muted,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(12.5))
                    .text_color(theme.mockup_text)
                    .child(if env.is_cloud { "Cloud" } else { "Local" }),
            ),
    );

    if let Some(branch) = &env.branch {
        section = section.child(
            compact_row(theme)
                .child(icon_badge(theme, "git-branch", theme.mockup_text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text)
                        .child(branch.clone()),
                ),
        );
    }

    section
}

fn subagent_orb_color(theme: &HermesTheme, role: &str) -> Rgba {
    theme.agent_role_color(role)
}

fn process_status_badge(theme: &HermesTheme, status: RightProcessStatus) -> Div {
    let ring = match status {
        RightProcessStatus::Running => theme.warning_amber,
        RightProcessStatus::Completed => theme.sage_fg(),
        RightProcessStatus::Failed => theme.rose_fg(),
        RightProcessStatus::Killed => theme.mockup_text_dim,
    };
    let size = if status == RightProcessStatus::Running {
        14.0
    } else {
        15.0
    };
    let inner = match status {
        RightProcessStatus::Running => div()
            .w(px(5.0))
            .h(px(5.0))
            .rounded_full()
            .bg(theme.warning_amber),
        RightProcessStatus::Completed => div()
            .text_color(theme.sage_fg())
            .child(icon_svg("check", 12.0)),
        RightProcessStatus::Failed => div().text_color(theme.rose_fg()).child(icon_svg("x", 12.0)),
        RightProcessStatus::Killed => div()
            .text_color(theme.mockup_text_dim)
            .child(icon_svg("x", 12.0)),
    };
    div()
        .w(px(size))
        .h(px(size))
        .rounded_full()
        .border_1()
        .border_color(ring)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(inner)
}

fn render_worktrees_section(
    theme: &HermesTheme,
    worktrees: &[RightWorktreeInfo],
    handlers: &RightSidebarHandlers,
) -> Div {
    let manage = handlers.on_manage_worktrees.clone();
    let mut section = div()
        .debug_selector(|| "right_sidebar_worktrees".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .child(section_header(theme, "Worktrees"))
                .when(manage.is_some(), |row| {
                    row.child(
                        div()
                            .id("right_worktrees_manage")
                            .debug_selector(|| "right_worktrees_manage".to_string())
                            .cursor_pointer()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text_dim)
                            .hover(|style| style.text_color(theme.mockup_text))
                            .child("Manage")
                            .when_some(manage, |button, manage| {
                                button.on_click(move |_, window, cx| manage(window, cx))
                            }),
                    )
                }),
        );

    for worktree in worktrees {
        let on_select = handlers.on_select_worktree.clone();
        let path = worktree.path.clone();
        let selector = format!("right_worktree_{}", worktree.path.replace(['/', ' '], "_"));
        let debug_selector = selector.clone();
        let mut row = compact_row(theme)
            .id(SharedString::from(selector))
            .debug_selector(move || debug_selector.clone())
            .when(worktree.is_current, |row| row.bg(theme.mockup_row_hover))
            .child(icon_badge(
                theme,
                "git-branch",
                if worktree.is_current {
                    theme.accent_blue()
                } else {
                    theme.mockup_text_muted
                },
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(12.5))
                    .text_color(if worktree.is_current {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text
                    })
                    .child(worktree.branch.clone()),
            );
        if worktree.is_current {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(theme.font(11.0))
                    .text_color(theme.sage_fg())
                    .child("current"),
            );
        } else if let Some(on_select) = on_select {
            let on_select = on_select.clone();
            row = row
                .cursor_pointer()
                .on_click(move |_, window, cx| on_select(path.as_str(), window, cx));
        }
        section = section.child(row);
    }
    section
}

fn render_processes_section(
    theme: &HermesTheme,
    entries: &[RightProcessEntry],
    expanded: bool,
    handlers: &RightSidebarHandlers,
) -> Div {
    let mut section = div()
        .debug_selector(|| "right_sidebar_processes".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Background processes"));

    let visible_count = if expanded {
        entries.len()
    } else {
        entries.len().min(RIGHT_SIDEBAR_FOLD_LIMIT)
    };

    for (idx, entry) in entries.iter().take(visible_count).enumerate() {
        let on_select = handlers.on_select_process.clone();
        let id_owned = entry.id.clone();
        section = section.child(
            compact_row(theme)
                .id(("right_sidebar_process", idx))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    if let Some(cb) = &on_select {
                        cb(&id_owned, window, cx);
                    }
                })
                .child(icon_badge(theme, "terminal", theme.mockup_text_muted))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(theme.font_mono()[0].clone())
                        .text_size(theme.font(12.0))
                        .text_color(theme.mockup_text)
                        .child(SharedString::from(entry.command.clone())),
                )
                .child(process_status_badge(theme, entry.status)),
        );
    }

    if let Some(fold) = show_more_row(
        theme,
        RightSidebarSection::Processes,
        entries.len(),
        expanded,
        handlers,
    ) {
        section = section.child(fold);
    }
    section
}

fn render_subagents_section(
    theme: &HermesTheme,
    entries: &[RightSubagentEntry],
    expanded: bool,
    handlers: &RightSidebarHandlers,
) -> Div {
    let mut section = div()
        .debug_selector(|| "right_sidebar_subagents".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Subagents"));

    let visible_count = if expanded {
        entries.len()
    } else {
        entries.len().min(RIGHT_SIDEBAR_FOLD_LIMIT)
    };

    for (idx, entry) in entries.iter().take(visible_count).enumerate() {
        let label = if entry.goal.trim().is_empty() {
            entry.role.clone()
        } else {
            format!("{} · {}", entry.role, entry.goal.trim())
        };
        let status_badge = match entry.status {
            RightSubagentStatus::Running => div()
                .w(px(14.0))
                .h(px(14.0))
                .rounded_full()
                .border_1()
                .border_color(theme.accent_blue)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .w(px(5.0))
                        .h(px(5.0))
                        .rounded_full()
                        .bg(theme.accent_blue),
                ),
            RightSubagentStatus::Completed => div()
                .w(px(15.0))
                .h(px(15.0))
                .rounded_full()
                .border_1()
                .border_color(theme.sage_fg())
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_color(theme.sage_fg())
                        .child(icon_svg("check", 12.0)),
                ),
            RightSubagentStatus::Failed | RightSubagentStatus::Interrupted => div()
                .w(px(15.0))
                .h(px(15.0))
                .rounded_full()
                .border_1()
                .border_color(theme.rose_fg())
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(div().text_color(theme.rose_fg()).child(icon_svg("x", 12.0))),
        };

        let on_select = handlers.on_select_subagent.clone();
        let id_owned = entry.id.clone();
        let mut row = compact_row(theme)
            .id(("right_sidebar_subagent", idx))
            .child(
                div()
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded_full()
                    .flex_none()
                    .bg(subagent_orb_color(theme, &entry.role)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(12.5))
                    .text_color(theme.mockup_text)
                    .child(label),
            )
            .child(status_badge);
        if let Some(cb) = on_select {
            row = row
                .cursor_pointer()
                .on_click(move |_, window, cx| cb(&id_owned, window, cx));
        }
        section = section.child(row);
    }

    if let Some(fold) = show_more_row(
        theme,
        RightSidebarSection::Subagents,
        entries.len(),
        expanded,
        handlers,
    ) {
        section = section.child(fold);
    }
    section
}

fn render_skills_tools_section(
    theme: &HermesTheme,
    entries: &[RightSkillOrToolEntry],
    expanded: bool,
    handlers: &RightSidebarHandlers,
) -> Div {
    let mut section = div()
        .debug_selector(|| "right_sidebar_skills_tools".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Skills & Tools"));

    let visible_count = if expanded {
        entries.len()
    } else {
        entries.len().min(RIGHT_SIDEBAR_FOLD_LIMIT)
    };

    for entry in entries.iter().take(visible_count) {
        let tint = if entry.is_skill {
            theme.accent_blue
        } else {
            theme.mockup_text_muted
        };
        let mut row = compact_row(theme)
            .child(icon_badge(theme, &entry.icon_name, tint))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(12.5))
                    .text_color(theme.mockup_text)
                    .child(entry.name.clone()),
            );
        if entry.running {
            row = row.child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .rounded_full()
                    .bg(theme.accent_blue)
                    .flex_none(),
            );
        } else if entry.count > 1 {
            row = row.child(
                div()
                    .flex_none()
                    .font_family(theme.font_mono()[0].clone())
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(format!("×{}", entry.count)),
            );
        }
        section = section.child(row);
    }

    if let Some(fold) = show_more_row(
        theme,
        RightSidebarSection::SkillsAndTools,
        entries.len(),
        expanded,
        handlers,
    ) {
        section = section.child(fold);
    }
    section
}

fn render_websites_section(
    theme: &HermesTheme,
    entries: &[RightWebsiteEntry],
    expanded: bool,
    handlers: &RightSidebarHandlers,
) -> Div {
    let mut section = div()
        .debug_selector(|| "right_sidebar_websites".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Websites"));

    let visible_count = if expanded {
        entries.len()
    } else {
        entries.len().min(RIGHT_SIDEBAR_FOLD_LIMIT)
    };

    for (idx, entry) in entries.iter().take(visible_count).enumerate() {
        let on_open = handlers.on_open_url.clone();
        let url_owned = entry.url.clone();
        let badge = icon_badge(
            theme,
            if entry.is_github {
                "git-branch"
            } else {
                "browser"
            },
            theme.mockup_text_muted,
        );
        section = section.child(
            compact_row(theme)
                .id(("right_sidebar_website", idx))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    if let Some(cb) = &on_open {
                        cb(&url_owned, window, cx);
                    }
                })
                .child(badge)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text)
                        .child(entry.display_label.clone()),
                ),
        );
    }

    if let Some(fold) = show_more_row(
        theme,
        RightSidebarSection::Websites,
        entries.len(),
        expanded,
        handlers,
    ) {
        section = section.child(fold);
    }
    section
}

fn render_artifacts_section(
    theme: &HermesTheme,
    entries: &[RightArtifactEntry],
    expanded: bool,
    handlers: &RightSidebarHandlers,
) -> Div {
    let mut section = div()
        .debug_selector(|| "right_sidebar_artifacts".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Artifacts"));

    let visible_count = if expanded {
        entries.len()
    } else {
        entries.len().min(RIGHT_SIDEBAR_FOLD_LIMIT)
    };

    for (idx, entry) in entries.iter().take(visible_count).enumerate() {
        let on_open = handlers.on_open_path.clone();
        let path_owned = entry.path.clone();
        section = section.child(
            compact_row(theme)
                .id(("right_sidebar_artifact", idx))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    if let Some(cb) = &on_open {
                        cb(&path_owned, window, cx);
                    }
                })
                .child(file_kind_badge(theme, entry.kind))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text)
                        .child(entry.title.clone()),
                ),
        );
    }

    if let Some(fold) = show_more_row(
        theme,
        RightSidebarSection::Artifacts,
        entries.len(),
        expanded,
        handlers,
    ) {
        section = section.child(fold);
    }
    section
}

fn render_sources_section(
    theme: &HermesTheme,
    entries: &[RightSourceEntry],
    expanded: bool,
    handlers: &RightSidebarHandlers,
) -> Div {
    let mut section = div()
        .debug_selector(|| "right_sidebar_sources".to_string())
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(2.0))
        .child(section_header(theme, "Sources"));

    let visible_count = if expanded {
        entries.len()
    } else {
        entries.len().min(RIGHT_SIDEBAR_FOLD_LIMIT)
    };

    for (idx, entry) in entries.iter().take(visible_count).enumerate() {
        let on_open = handlers.on_open_path.clone();
        let path_owned = entry.path.clone();
        section = section.child(
            compact_row(theme)
                .id(("right_sidebar_source", idx))
                .cursor_pointer()
                .on_click(move |_, window, cx| {
                    if let Some(cb) = &on_open {
                        cb(&path_owned, window, cx);
                    }
                })
                .child(file_kind_badge(theme, entry.kind))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text)
                        .child(entry.label.clone()),
                ),
        );
    }

    if let Some(fold) = show_more_row(
        theme,
        RightSidebarSection::Sources,
        entries.len(),
        expanded,
        handlers,
    ) {
        section = section.child(fold);
    }
    section
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::message::AssistantMessageView;
    use crate::ui::planning::PlanArtifactCard;
    use core::prelude::v1::test;
    use hex_protocol::models::PlanArtifact;

    #[test]
    fn empty_feed_without_workspace_hides_all_sections() {
        let feed = MessageFeed::new();
        let data = RightSidebarData::extract(&feed, false, false, "no git", None, &[], 0.0);
        assert!(data.is_empty());
        assert!(data.environment.is_none());
        assert!(data.subagents.is_empty());
        assert!(data.skills_and_tools.is_empty());
        assert!(data.websites.is_empty());
        assert!(data.artifacts.is_empty());
        assert!(data.sources.is_empty());
    }

    #[test]
    fn extracts_all_six_sections_and_splits_artifacts_from_sources() {
        let mut feed = MessageFeed::new();
        feed.add_user_message_with_attachments(
            "Check this image and doc",
            vec![
                "/tmp/screenshot.png".to_string(),
                "/tmp/spec.pdf".to_string(),
            ],
        );

        feed.add_plan_artifact(PlanArtifactCard::new(PlanArtifact {
            path: ".hex/plans/sidebar.md".to_string(),
            title: "SIDEBAR.md".to_string(),
            markdown: None,
        }));

        let mut assistant = AssistantMessageView::new("a1", "");
        assistant.push_tool_call(ToolCallCard::new(
            "c1",
            "read_file",
            r#"{"path":"/skills/design-taste-frontend/SKILL.md"}"#,
        ));
        assistant.push_tool_call(
            ToolCallCard::new("c2", "web_search", r#"{"query":"gpui"}"#)
                .with_output(r#"{"results":[{"url":"https://gpui.rs/docs"}]}"#),
        );
        assistant.push_tool_call(ToolCallCard::new(
            "c3",
            "web_extract",
            r#"{"url":"https://github.com/zed-industries/zed"}"#,
        ));
        assistant.push_tool_call(ToolCallCard::new(
            "c4",
            "write_file",
            r#"{"path":"docs/README.md"}"#,
        ));
        assistant.push_tool_call(ToolCallCard::new(
            "c5",
            "delegate",
            r#"{"role":"coder","goal":"Implement right sidebar"}"#,
        ));
        assistant.push_tool_call(ToolCallCard::new(
            "c6",
            "browser-use:browser-use",
            r#"{"action":"navigate","url":"https://example.com"}"#,
        ));
        feed.messages
            .push(Rc::new(MessageItem::Assistant(assistant)));

        let data = RightSidebarData::extract(&feed, true, false, "main", Some((42, 7)), &[], 100.0);

        let env = data.environment.as_ref().expect("env");
        assert!(!env.is_cloud);
        assert_eq!(env.branch.as_deref(), Some("main"));
        assert_eq!(env.diff_stats, Some((42, 7)));

        assert_eq!(data.subagents.len(), 1);
        assert_eq!(data.subagents[0].role, "coder");

        assert!(data
            .skills_and_tools
            .iter()
            .any(|e| e.is_skill && e.name == "design-taste-frontend"));
        assert!(data
            .skills_and_tools
            .iter()
            .any(|e| !e.is_skill && e.name == "browser-use:browser-use"));
        assert!(!data.skills_and_tools.iter().any(|e| matches!(
            e.name.as_str(),
            "read_file" | "web_search" | "web_extract" | "write_file" | "delegate"
        )));

        assert_eq!(data.websites.len(), 3);
        assert_eq!(data.websites[0].display_label, "gpui.rs/docs");
        assert!(data.websites[1].is_github);

        // Artifacts = created documents (plan + write_file)
        assert_eq!(data.artifacts.len(), 2);
        assert_eq!(data.artifacts[0].title, "SIDEBAR.md");
        assert_eq!(data.artifacts[1].title, "README.md");

        // Sources = user uploaded attachments
        assert_eq!(data.sources.len(), 2);
        assert_eq!(data.sources[0].label, "screenshot.png");
        assert_eq!(data.sources[0].kind, RightFileKind::Image);
        assert_eq!(data.sources[1].label, "spec.pdf");
        assert_eq!(data.sources[1].kind, RightFileKind::Document);
    }

    #[test]
    fn background_processes_keep_the_rail_alive() {
        let mut data = RightSidebarData::default();
        assert!(data.is_empty());
        assert!(!data.has_activity());

        data.processes.push(RightProcessEntry {
            id: "proc-1".to_string(),
            command: "sleep 45; tail -c 2000 log".to_string(),
            status: RightProcessStatus::Running,
        });

        assert!(!data.is_empty());
        assert!(data.has_activity());
        assert_eq!(data.processes.len(), 1);
    }

    #[test]
    fn context_usage_keeps_the_rail_alive_and_bands_by_threshold() {
        let mut data = RightSidebarData::default();
        assert!(data.is_empty());

        data.context = Some(RightContextInfo {
            used_tokens: 46_000,
            max_tokens: 128_000,
            last_output_tokens: 1_200,
            status: RightContextStatus::for_usage(46_000, 128_000, 70, 90),
        });

        assert!(!data.is_empty());
        assert!(data.has_activity());
        let context = data.context.as_ref().unwrap();
        assert_eq!(context.status, RightContextStatus::Normal);
        assert!((context.percentage() - 35.9375).abs() < 1e-4);
        assert_eq!(
            RightContextStatus::for_usage(90_000, 128_000, 70, 90),
            RightContextStatus::Warning
        );
        assert_eq!(
            RightContextStatus::for_usage(120_000, 128_000, 70, 90),
            RightContextStatus::Critical
        );
        assert_eq!(
            RightContextStatus::for_usage(80_000, 100_000, 80, 95),
            RightContextStatus::Warning
        );
    }

    #[test]
    fn worktrees_render_in_the_context_rail() {
        let theme = HermesTheme::default();
        let worktrees = vec![
            RightWorktreeInfo {
                path: "/repo".into(),
                branch: "main".into(),
                is_current: true,
            },
            RightWorktreeInfo {
                path: "/repo-feature".into(),
                branch: "feature/x".into(),
                is_current: false,
            },
        ];
        let _ = render_worktrees_section(&theme, &worktrees, &RightSidebarHandlers::default());
        let data = RightSidebarData {
            worktrees,
            ..RightSidebarData::default()
        };
        assert!(!data.is_empty());
        assert!(!data.has_activity(), "worktrees are context, not activity");
    }
}
