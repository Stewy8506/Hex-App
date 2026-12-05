//! Native extension discovery and lifecycle manager.

use std::collections::BTreeSet;
use std::path::PathBuf;

use gpui::prelude::FluentBuilder;
use gpui::*;
use hex_protocol::models::{
    ExtensionDetail, ExtensionDetailResponse, ExtensionSearchResponse, ExtensionSummary,
    ExtensionUpdateItem, ExtensionsListResponse, MarketplaceEntry, McpServerSaveParams,
    McpServerSummary, McpServersResponse, SkillListEntry, ToolDefinition,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace, delete, input_content, insert_text, move_horizontal, move_to, move_to_edge,
    select_all, selected_range, selected_text, text_field, ModalClickHandler,
};
use crate::ui::modals::{modal_press, ModalMotion};
use crate::ui::payload::ScrollablePayload;

pub const EXTENSIONS_CARD_WIDTH: f32 = 1120.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ExtensionsTab {
    Extensions,
    Skills,
    Connectors,
    Servers,
}

impl ExtensionsTab {
    pub const ALL: [Self; 4] = [Self::Extensions, Self::Skills, Self::Connectors, Self::Servers];

    pub fn label(self) -> &'static str {
        match self {
            Self::Extensions => "Extensions",
            Self::Skills => "Skills",
            Self::Connectors => "Connectors",
            Self::Servers => "Servers",
        }
    }
}

#[derive(Clone, PartialEq)]
pub enum ExtensionsInteraction {
    Close,
    Refresh,
    AddLocal,
    Install(String),
    InstallMarketplace(String),
    Search,
    LoadMore,
    CheckUpdates,
    Update(String),
    LockProject,
    ApplyTheme { extension_id: String, theme_id: String },
    ResetTheme,
    Select(String),
    SelectMarketplace(String),
    Back,
    SetTab(ExtensionsTab),
    ToggleInstalled,
    ToggleSection(String),
    SetCategory(String),
    FocusSearch,
    ClearSearch,
    Enable(String),
    Disable(String),
    ApproveAndEnable(String),
    RequestUninstall(String),
    ConfirmUninstall(String),
    CancelUninstall,
    BeginCredential {
        extension_id: String,
        key: String,
    },
    SaveCredential {
        extension_id: String,
        key: String,
        credential: Zeroizing<String>,
    },
    SubmitCredential,
    DeleteCredential {
        extension_id: String,
        key: String,
    },
    CancelCredential,
    McpAdd,
    McpEdit(String),
    McpRemove(String),
    McpConfirmRemove(String),
    McpCancelRemove,
    McpSetScope(String),
    McpSetTransport(String),
    McpFocusField(McpDraftField),
    McpSubmit,
    McpSave(McpServerSaveParams),
    McpCancel,
}

pub type ExtensionsHandler =
    std::rc::Rc<dyn Fn(ExtensionsInteraction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, PartialEq, Eq)]
struct CredentialDraft {
    extension_id: String,
    key: String,
    value: Zeroizing<String>,
    cursor: usize,
    anchor: usize,
}

impl std::fmt::Debug for CredentialDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CredentialDraft")
            .field("extension_id", &self.extension_id)
            .field("key", &self.key)
            .field("value", &"[redacted]")
            .finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpDraftField {
    Name,
    Target,
    Env,
}

impl McpDraftField {
    fn cycle(self, backward: bool) -> Self {
        let order = [Self::Name, Self::Target, Self::Env];
        let index = order.iter().position(|field| *field == self).unwrap_or(0);
        let next = if backward {
            (index + order.len() - 1) % order.len()
        } else {
            (index + 1) % order.len()
        };
        order[next]
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct McpDraft {
    pub editing: Option<String>,
    pub scope: String,
    pub transport: String,
    pub name: String,
    pub command: String,
    pub url: String,
    pub env: String,
    pub focus: McpDraftField,
    pub cursor: usize,
    pub anchor: usize,
}

impl std::fmt::Debug for McpDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpDraft")
            .field("editing", &self.editing)
            .field("scope", &self.scope)
            .field("transport", &self.transport)
            .field("name", &self.name)
            .field("command", &self.command)
            .field("url", &self.url)
            .field("env", &"[redacted]")
            .field("focus", &self.focus)
            .finish()
    }
}

impl Default for McpDraft {
    fn default() -> Self {
        Self {
            editing: None,
            scope: "global".to_string(),
            transport: "stdio".to_string(),
            name: String::new(),
            command: String::new(),
            url: String::new(),
            env: String::new(),
            focus: McpDraftField::Name,
            cursor: 0,
            anchor: 0,
        }
    }
}

impl McpDraft {
    pub fn for_edit(server: &McpServerSummary) -> Self {
        let scope = if server.scope == "global" { "global" } else { "project" };
        Self {
            editing: Some(server.id.clone()),
            scope: scope.to_string(),
            transport: if server.transport == "http" {
                "http".to_string()
            } else {
                "stdio".to_string()
            },
            name: server.id.clone(),
            command: join_command_line(&server.command),
            url: server.url.clone(),
            env: join_env_pairs(&server.env),
            focus: McpDraftField::Name,
            cursor: server.id.len(),
            anchor: server.id.len(),
        }
    }

    fn is_stdio(&self) -> bool {
        self.transport != "http"
    }

    fn field_value(&self, field: McpDraftField) -> &String {
        match field {
            McpDraftField::Name => &self.name,
            McpDraftField::Target => {
                if self.is_stdio() {
                    &self.command
                } else {
                    &self.url
                }
            }
            McpDraftField::Env => &self.env,
        }
    }

    pub fn focused_text(&self) -> &String {
        self.field_value(self.focus)
    }

    pub fn focus_field(&mut self, field: McpDraftField) {
        self.focus = field;
        let end = self.field_value(field).len();
        self.cursor = end;
        self.anchor = end;
    }

    fn cycle_focus(&mut self, backward: bool) {
        let next = self.focus.cycle(backward);
        self.focus_field(next);
    }

    fn edit_focused(
        &mut self,
        edit: impl FnOnce(&mut String, &mut usize, &mut usize),
    ) {
        let stdio = self.is_stdio();
        let Self {
            cursor,
            anchor,
            focus,
            name,
            command,
            url,
            env,
            ..
        } = self;
        let value = match *focus {
            McpDraftField::Name => name,
            McpDraftField::Target if stdio => command,
            McpDraftField::Target => url,
            McpDraftField::Env => env,
        };
        edit(value, cursor, anchor);
    }

    pub fn insert(&mut self, text: &str) {
        self.edit_focused(|value, cursor, anchor| {
            insert_text(value, cursor, anchor, text);
        });
    }

    pub fn backspace(&mut self) {
        self.edit_focused(|value, cursor, anchor| {
            backspace(value, cursor, anchor);
        });
    }

    pub fn delete(&mut self) {
        self.edit_focused(|value, cursor, anchor| {
            delete(value, cursor, anchor);
        });
    }

    pub fn move_horizontal(&mut self, delta: isize, selecting: bool) {
        self.edit_focused(|value, cursor, anchor| {
            move_horizontal(value, cursor, anchor, delta, selecting);
        });
    }

    pub fn move_to(&mut self, offset: usize, selecting: bool) {
        self.edit_focused(|value, cursor, anchor| {
            move_to(value, cursor, anchor, offset, selecting);
        });
    }

    pub fn move_to_edge(&mut self, end: bool, selecting: bool) {
        self.edit_focused(|value, cursor, anchor| {
            move_to_edge(value, cursor, anchor, end, selecting);
        });
    }

    pub fn select_all(&mut self) {
        self.edit_focused(|value, cursor, anchor| select_all(value, cursor, anchor));
    }

    pub fn select_range(&mut self, range: std::ops::Range<usize>) {
        self.edit_focused(|value, cursor, anchor| {
            move_to(value, cursor, anchor, range.start, false);
            move_to(value, cursor, anchor, range.end, true);
        });
    }

    pub fn replace_range(&mut self, range: std::ops::Range<usize>, text: &str) {
        self.edit_focused(|value, cursor, anchor| {
            let range = selected_range(value, range.start, range.end);
            value.replace_range(range.clone(), text);
            *cursor = range.start + text.len();
            *anchor = *cursor;
        });
    }

    pub fn validate(&self) -> Result<McpServerSaveParams, String> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Give the server a name.".to_string());
        }
        if name.contains(':') || name.chars().any(char::is_whitespace) {
            return Err("Server names cannot contain spaces or ':'.".to_string());
        }
        let mut params = McpServerSaveParams {
            id: name.to_string(),
            scope: self.scope.clone(),
            transport: if self.is_stdio() {
                "stdio".to_string()
            } else {
                "http".to_string()
            },
            command: Vec::new(),
            url: String::new(),
            env: std::collections::BTreeMap::new(),
            cwd: None,
            previous_id: self.editing.clone(),
        };
        if self.is_stdio() {
            params.command = split_command_line(&self.command);
            if params.command.is_empty() {
                return Err("Enter the command that launches the server.".to_string());
            }
        } else {
            let url = self.url.trim();
            if url.is_empty() {
                return Err("Enter the server URL.".to_string());
            }
            if !(url.starts_with("http://") || url.starts_with("https://")) {
                return Err("Server URLs must start with http:// or https://.".to_string());
            }
            let scheme_len = if url.starts_with("https://") {
                "https://".len()
            } else {
                "http://".len()
            };
            let rest = &url[scheme_len..];
            let authority_end = rest
                .find(|ch| ch == '/' || ch == '?' || ch == '#')
                .unwrap_or(rest.len());
            if rest[..authority_end].contains('@') {
                return Err("URL userinfo is rejected; pass auth through headers.".to_string());
            }
            params.url = url.to_string();
        }
        params.env = parse_env_pairs(&self.env)?;
        Ok(params)
    }
}

pub fn split_command_line(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut has_token = false;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        match quote {
            Some(active) if ch == '\\' && active == '"' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                has_token = true;
            }
            Some(active) if ch == active => {
                quote = None;
                has_token = true;
            }
            Some(_) => current.push(ch),
            None if ch == '"' || ch == '\'' => {
                quote = Some(ch);
                has_token = true;
            }
            None if ch == '\\' => {
                if let Some(next) = chars.next() {
                    current.push(next);
                }
                has_token = true;
            }
            None if ch.is_whitespace() => {
                if has_token {
                    parts.push(std::mem::take(&mut current));
                    has_token = false;
                }
            }
            None => {
                current.push(ch);
                has_token = true;
            }
        }
    }
    if has_token {
        parts.push(current);
    }
    parts
}

pub fn join_command_line(parts: &[String]) -> String {
    parts
        .iter()
        .map(|part| {
            if part.is_empty()
                || part
                    .chars()
                    .any(|ch| ch.is_whitespace() || ch == '"' || ch == '\'' || ch == '\\')
            {
                format!("\"{}\"", part.replace('\\', "\\\\").replace('"', "\\\""))
            } else {
                part.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn parse_env_pairs(line: &str) -> Result<std::collections::BTreeMap<String, String>, String> {
    let mut pairs = std::collections::BTreeMap::new();
    for entry in split_env_line(line) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let Some((key, value)) = entry.split_once('=') else {
            return Err(format!("Expected KEY=VALUE but found “{entry}”."));
        };
        let key = key.trim();
        let mut value = value.trim().to_string();
        if key.is_empty() {
            return Err("Environment keys cannot be empty.".to_string());
        }
        if !key
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
        {
            return Err(format!(
                "“{key}” is not a valid key; use letters, digits, ‘_’ or ‘-’."
            ));
        }
        if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            value = unescape_double_quoted(&value[1..value.len() - 1]);
        } else if value.len() >= 2 && value.starts_with('\'') && value.ends_with('\'') {
            value = value[1..value.len() - 1].to_string();
        }
        if value.is_empty() {
            return Err(format!("“{key}” needs a value."));
        }
        pairs.insert(key.to_string(), value);
    }
    Ok(pairs)
}

fn unescape_double_quoted(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Splits `KEY=VALUE` pairs on commas that are not inside quotes so values
/// like `https://a,https://b` survive the round trip.
fn split_env_line(line: &str) -> Vec<String> {
    let mut entries = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        match quote {
            Some(active) => {
                if ch == '\\' && active == '"' {
                    current.push(ch);
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                } else {
                    if ch == active {
                        quote = None;
                    }
                    current.push(ch);
                }
            }
            None => match ch {
                '"' | '\''
                    if current
                        .split_once('=')
                        .is_some_and(|(_, val)| val.trim().is_empty()) =>
                {
                    quote = Some(ch);
                    current.push(ch);
                }
                ',' => entries.push(std::mem::take(&mut current)),
                _ => current.push(ch),
            },
        }
    }
    entries.push(current);
    entries
}

pub fn join_env_pairs(pairs: &std::collections::BTreeMap<String, String>) -> String {
    pairs
        .iter()
        .map(|(key, value)| {
            if value.contains([',', '"', '\'', '\\']) || value != value.trim() {
                format!(
                    "{key}=\"{}\"",
                    value.replace('\\', "\\\\").replace('"', "\\\"")
                )
            } else {
                format!("{key}={value}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Debug, Clone)]
pub struct ExtensionsModal {
    pub extensions: Vec<ExtensionSummary>,
    pub revision: String,
    pub active_tab: ExtensionsTab,
    pub category: String,
    pub query: String,
    pub cursor: usize,
    pub anchor: usize,
    pub searching: bool,
    pub selected: usize,
    pub selected_id: Option<String>,
    pub detail: Option<ExtensionDetail>,
    pub detail_loading: bool,
    pub busy: bool,
    pub error: Option<String>,
    pub status: Option<String>,
    pub confirm_uninstall: Option<String>,
    pub marketplace: Vec<MarketplaceEntry>,
    pub next_cursor: Option<String>,
    pub updates: Vec<ExtensionUpdateItem>,
    pub discovery_loaded: bool,
    pub show_installed: bool,
    pub expanded_sections: BTreeSet<String>,
    pub selected_marketplace_id: Option<String>,
    pub runtime_skills: Vec<SkillListEntry>,
    pub runtime_tools: Vec<ToolDefinition>,
    pub mcp_servers: Vec<McpServerSummary>,
    pub mcp_config_path: String,
    pub mcp_project_config_path: String,
    pub mcp_revision: String,
    pub mcp_error: Option<String>,
    pub mcp_loaded: bool,
    pub confirm_mcp_remove: Option<String>,
    credential_draft: Option<CredentialDraft>,
    mcp_draft: Option<McpDraft>,
}

impl Default for ExtensionsModal {
    fn default() -> Self {
        Self {
            extensions: Vec::new(),
            revision: String::new(),
            active_tab: ExtensionsTab::Extensions,
            category: "New & noteworthy".to_string(),
            query: String::new(),
            cursor: 0,
            anchor: 0,
            searching: false,
            selected: 0,
            selected_id: None,
            detail: None,
            detail_loading: false,
            busy: false,
            error: None,
            status: None,
            confirm_uninstall: None,
            marketplace: Vec::new(),
            next_cursor: None,
            updates: Vec::new(),
            discovery_loaded: false,
            show_installed: false,
            expanded_sections: BTreeSet::new(),
            selected_marketplace_id: None,
            runtime_skills: Vec::new(),
            runtime_tools: Vec::new(),
            mcp_servers: Vec::new(),
            mcp_config_path: String::new(),
            mcp_project_config_path: String::new(),
            mcp_revision: String::new(),
            mcp_error: None,
            mcp_loaded: false,
            confirm_mcp_remove: None,
            credential_draft: None,
            mcp_draft: None,
        }
    }
}

impl PartialEq for ExtensionsModal {
    fn eq(&self, other: &Self) -> bool {
        self.extensions == other.extensions
            && self.revision == other.revision
            && self.active_tab == other.active_tab
            && self.category == other.category
            && self.query == other.query
            && self.cursor == other.cursor
            && self.anchor == other.anchor
            && self.searching == other.searching
            && self.selected == other.selected
            && self.selected_id == other.selected_id
            && self.detail == other.detail
            && self.detail_loading == other.detail_loading
            && self.busy == other.busy
            && self.error == other.error
            && self.status == other.status
            && self.confirm_uninstall == other.confirm_uninstall
            && self.marketplace == other.marketplace
            && self.next_cursor == other.next_cursor
            && self.updates == other.updates
            && self.discovery_loaded == other.discovery_loaded
            && self.show_installed == other.show_installed
            && self.expanded_sections == other.expanded_sections
            && self.selected_marketplace_id == other.selected_marketplace_id
            && self.runtime_skills == other.runtime_skills
            && self.runtime_tools == other.runtime_tools
            && self.mcp_servers == other.mcp_servers
            && self.mcp_config_path == other.mcp_config_path
            && self.mcp_project_config_path == other.mcp_project_config_path
            && self.mcp_revision == other.mcp_revision
            && self.mcp_error == other.mcp_error
            && self.mcp_loaded == other.mcp_loaded
            && self.confirm_mcp_remove == other.confirm_mcp_remove
            && self.mcp_draft == other.mcp_draft
            && self.credential_draft.as_ref().map(|draft| {
                (
                    &draft.extension_id,
                    &draft.key,
                    draft.value.len(),
                    draft.cursor,
                    draft.anchor,
                )
            }) == other.credential_draft.as_ref().map(|draft| {
                (
                    &draft.extension_id,
                    &draft.key,
                    draft.value.len(),
                    draft.cursor,
                    draft.anchor,
                )
            })
    }
}

impl ExtensionsModal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn apply_list(&mut self, response: ExtensionsListResponse) {
        let selected_id = self.selected_id.clone();
        self.extensions = response.extensions;
        self.revision = response.revision;
        self.busy = false;
        self.error = None;
        if let Some(detail) = &mut self.detail {
            if let Some(summary) = self
                .extensions
                .iter()
                .find(|extension| extension.id == detail.summary.id)
            {
                detail.summary = summary.clone();
            } else {
                self.detail = None;
                self.selected_id = None;
                self.credential_draft = None;
            }
        }
        if selected_id
            .as_ref()
            .is_some_and(|id| !self.extensions.iter().any(|extension| &extension.id == id))
        {
            self.selected_id = None;
            self.detail = None;
            self.detail_loading = false;
            self.credential_draft = None;
            self.confirm_uninstall = None;
        }
        self.clamp_selection();
    }

    pub fn apply_detail(&mut self, response: ExtensionDetailResponse) {
        self.revision = response.revision;
        self.selected_id = Some(response.extension.summary.id.clone());
        self.detail = Some(response.extension);
        self.detail_loading = false;
        self.busy = false;
        self.error = None;
        self.confirm_uninstall = None;
    }

    pub fn apply_search(&mut self, mut response: ExtensionSearchResponse, append: bool) {
        if append {
            for entry in response.entries.drain(..) {
                if !self
                    .marketplace
                    .iter()
                    .any(|current| current.id == entry.id)
                {
                    self.marketplace.push(entry);
                }
            }
        } else {
            self.marketplace = response.entries;
            self.selected = 0;
        }
        self.next_cursor = response.next_cursor;
        self.discovery_loaded = true;
        self.busy = false;
        self.error = None;
    }

    pub fn apply_updates(&mut self, updates: Vec<ExtensionUpdateItem>, revision: String) {
        self.updates = updates;
        self.revision = revision;
        self.busy = false;
        self.error = None;
        let count = self.updates.len();
        self.status = Some(if count == 0 {
            "All marketplace extensions are up to date.".to_string()
        } else {
            format!("{count} update(s) available. Updates require reapproval.")
        });
    }

    pub fn apply_mcp_servers(&mut self, response: McpServersResponse) {
        // An identical inventory must not disturb interactive state (armed
        // removals, open drafts, selection). The revision hash covers only the
        // global config file, so the rows are compared as well before the
        // short-circuit is trusted.
        if self.mcp_loaded
            && response.revision == self.mcp_revision
            && response.servers == self.mcp_servers
            && response.config_path == self.mcp_config_path
            && response.project_config_path == self.mcp_project_config_path
        {
            return;
        }
        self.mcp_servers = response.servers;
        self.mcp_config_path = response.config_path;
        self.mcp_project_config_path = response.project_config_path;
        self.mcp_revision = response.revision;
        self.mcp_error = None;
        self.mcp_loaded = true;
        if self
            .confirm_mcp_remove
            .as_ref()
            .is_some_and(|id| !self.mcp_servers.iter().any(|server| &server.id == id))
        {
            self.confirm_mcp_remove = None;
        }
        if self
            .mcp_draft
            .as_ref()
            .and_then(|draft| draft.editing.as_ref())
            .is_some_and(|id| !self.mcp_servers.iter().any(|server| &server.id == id))
        {
            self.mcp_draft = None;
        }
        self.clamp_selection();
    }

    pub fn apply_mcp_error(&mut self, message: impl Into<String>) {
        self.mcp_error = Some(message.into());
        self.mcp_loaded = true;
    }

    pub fn finish_mcp_save(&mut self, response: McpServersResponse) {
        let saved = self
            .mcp_draft
            .as_ref()
            .map(|draft| draft.name.trim().to_string())
            .filter(|name| !name.is_empty());
        self.apply_mcp_servers(response);
        self.mcp_draft = None;
        self.busy = false;
        self.status = Some(match saved {
            Some(name) => format!("Saved MCP server {name}. Live tools appear for new turns."),
            None => "Saved MCP server.".to_string(),
        });
    }

    pub fn finish_mcp_remove(&mut self, id: &str, response: McpServersResponse) {
        self.apply_mcp_servers(response);
        self.confirm_mcp_remove = None;
        self.busy = false;
        self.status = Some(format!("Removed MCP server {id}."));
    }

    pub fn editing_mcp_server(&self) -> bool {
        self.mcp_draft.is_some()
    }

    pub fn begin_mcp_add(&mut self) {
        self.mcp_draft = Some(McpDraft::default());
        self.confirm_mcp_remove = None;
        self.searching = false;
        self.query.clear();
        self.cursor = 0;
        self.anchor = 0;
        self.clear_feedback();
    }

    fn begin_mcp_edit(&mut self, id: &str) {
        let Some(server) = self.mcp_servers.iter().find(|server| server.id == id).cloned() else {
            return;
        };
        self.mcp_draft = Some(McpDraft::for_edit(&server));
        self.confirm_mcp_remove = None;
        self.searching = false;
        self.clear_feedback();
    }

    fn mcp_draft_mut(&mut self) -> Option<&mut McpDraft> {
        self.mcp_draft.as_mut()
    }

    pub fn filtered_mcp_servers(&self) -> Vec<&McpServerSummary> {
        let query = self.query.trim().to_ascii_lowercase();
        let mut servers: Vec<&McpServerSummary> = self
            .mcp_servers
            .iter()
            .filter(|server| {
                query.is_empty()
                    || server.id.to_ascii_lowercase().contains(&query)
                    || server.url.to_ascii_lowercase().contains(&query)
                    || server
                        .command
                        .iter()
                        .any(|part| part.to_ascii_lowercase().contains(&query))
                    || server
                        .tools
                        .iter()
                        .any(|tool| tool.to_ascii_lowercase().contains(&query))
            })
            .collect();
        servers.sort_by(|left, right| {
            left.id
                .to_ascii_lowercase()
                .cmp(&right.id.to_ascii_lowercase())
        });
        servers
    }

    fn filtered_marketplace(&self) -> Vec<&MarketplaceEntry> {
        let query = self.query.trim().to_ascii_lowercase();
        self.marketplace
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.name.to_ascii_lowercase().contains(&query)
                    || entry.description.to_ascii_lowercase().contains(&query)
                    || entry.author.to_ascii_lowercase().contains(&query)
                    || entry.id.to_ascii_lowercase().contains(&query)
            })
            .collect()
    }

    pub fn apply_skills(&mut self, skills: Vec<SkillListEntry>) {
        self.runtime_skills = skills;
        self.clamp_selection();
    }

    pub fn apply_tools(&mut self, tools: Vec<ToolDefinition>) {
        self.runtime_tools = tools;
        self.clamp_selection();
    }

    pub fn filtered_skills(&self) -> Vec<&SkillListEntry> {
        let query = self.query.trim().to_ascii_lowercase();
        let mut skills: Vec<&SkillListEntry> = self
            .runtime_skills
            .iter()
            .filter(|skill| {
                query.is_empty()
                    || skill.name.to_ascii_lowercase().contains(&query)
                    || skill.description.to_ascii_lowercase().contains(&query)
                    || skill.id.to_ascii_lowercase().contains(&query)
                    || skill
                        .extension_id
                        .as_ref()
                        .is_some_and(|id| id.to_ascii_lowercase().contains(&query))
            })
            .collect();
        skills.sort_by(|left, right| {
            let left_builtin = left.extension_id.is_none();
            let right_builtin = right.extension_id.is_none();
            right_builtin
                .cmp(&left_builtin)
                .then_with(|| left.name.to_ascii_lowercase().cmp(&right.name.to_ascii_lowercase()))
        });
        skills
    }

    pub fn filtered_tools(&self) -> Vec<&ToolDefinition> {
        let query = self.query.trim().to_ascii_lowercase();
        let mut tools: Vec<&ToolDefinition> = self
            .runtime_tools
            .iter()
            .filter(|tool| {
                query.is_empty()
                    || tool.name.to_ascii_lowercase().contains(&query)
                    || tool.description.to_ascii_lowercase().contains(&query)
            })
            .collect();
        tools.sort_by(|left, right| {
            left.name
                .to_ascii_lowercase()
                .cmp(&right.name.to_ascii_lowercase())
        });
        tools
    }

    fn visible_count(&self) -> usize {
        if self.show_installed {
            return self.filtered_extensions().len();
        }
        match self.active_tab {
            ExtensionsTab::Extensions => self.filtered_marketplace().len(),
            ExtensionsTab::Skills if !self.runtime_skills.is_empty() => self.filtered_skills().len(),
            ExtensionsTab::Connectors => {
                self.filtered_marketplace().len() + self.filtered_tools().len()
            }
            ExtensionsTab::Servers => self.filtered_mcp_servers().len(),
            ExtensionsTab::Skills => self.filtered_extensions().len(),
        }
    }

    pub fn set_detail_loading(&mut self, extension_id: String) {
        self.selected_id = Some(extension_id);
        self.detail = None;
        self.detail_loading = true;
        self.credential_draft = None;
        self.confirm_uninstall = None;
    }

    pub fn set_error(&mut self, error: impl Into<String>) {
        self.busy = false;
        self.detail_loading = false;
        self.status = None;
        self.error = Some(error.into());
    }

    pub fn set_status(&mut self, status: impl Into<String>) {
        self.status = Some(status.into());
    }

    pub fn clear_feedback(&mut self) {
        self.error = None;
        self.status = None;
    }

    pub fn editing_credential(&self) -> bool {
        self.credential_draft.is_some()
    }

    pub fn accepts_text_edit(&self) -> bool {
        self.searching || self.editing_credential() || self.editing_mcp_server()
    }

    pub fn text_selection(&self) -> Option<(Zeroizing<String>, usize, usize)> {
        if let Some(draft) = &self.mcp_draft {
            Some((draft.focused_text().clone().into(), draft.cursor, draft.anchor))
        } else if let Some(draft) = &self.credential_draft {
            Some((draft.value.clone(), draft.cursor, draft.anchor))
        } else if self.searching {
            Some((self.query.clone().into(), self.cursor, self.anchor))
        } else {
            None
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        if self.editing_credential() {
            return None;
        }
        self.text_selection()
            .map(|(value, cursor, anchor)| selected_text(&value, cursor, anchor))
    }

    pub fn push_char(&mut self, text: &str) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.insert(text);
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            insert_text(&mut draft.value, &mut draft.cursor, &mut draft.anchor, text);
            return;
        }
        if self.searching {
            insert_text(&mut self.query, &mut self.cursor, &mut self.anchor, text);
            self.selected = 0;
        }
    }

    pub fn backspace(&mut self) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.backspace();
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            backspace(&mut draft.value, &mut draft.cursor, &mut draft.anchor);
            return;
        }
        if self.searching {
            backspace(&mut self.query, &mut self.cursor, &mut self.anchor);
            self.selected = 0;
        }
    }

    pub fn delete(&mut self) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.delete();
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            delete(&mut draft.value, &mut draft.cursor, &mut draft.anchor);
            return;
        }
        if self.searching {
            delete(&mut self.query, &mut self.cursor, &mut self.anchor);
            self.selected = 0;
        }
    }

    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.move_horizontal(delta, selecting);
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            move_horizontal(
                &draft.value,
                &mut draft.cursor,
                &mut draft.anchor,
                delta,
                selecting,
            );
            return;
        }
        if self.searching {
            move_horizontal(
                &self.query,
                &mut self.cursor,
                &mut self.anchor,
                delta,
                selecting,
            );
        }
    }

    pub fn move_cursor_to(&mut self, offset: usize, selecting: bool) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.move_to(offset, selecting);
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            move_to(
                &draft.value,
                &mut draft.cursor,
                &mut draft.anchor,
                offset,
                selecting,
            );
            return;
        }
        if self.searching {
            move_to(
                &self.query,
                &mut self.cursor,
                &mut self.anchor,
                offset,
                selecting,
            );
        }
    }

    pub fn move_cursor_to_edge(&mut self, end: bool, selecting: bool) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.move_to_edge(end, selecting);
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            move_to_edge(
                &draft.value,
                &mut draft.cursor,
                &mut draft.anchor,
                end,
                selecting,
            );
            return;
        }
        if self.searching {
            move_to_edge(
                &self.query,
                &mut self.cursor,
                &mut self.anchor,
                end,
                selecting,
            );
        }
    }

    pub fn select_all_text(&mut self) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.select_all();
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            select_all(&draft.value, &mut draft.cursor, &mut draft.anchor);
            return;
        }
        if self.searching {
            select_all(&self.query, &mut self.cursor, &mut self.anchor);
        }
    }

    pub fn select_text_range(&mut self, range: std::ops::Range<usize>) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.select_range(range);
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            move_to(
                &draft.value,
                &mut draft.cursor,
                &mut draft.anchor,
                range.start,
                false,
            );
            move_to(
                &draft.value,
                &mut draft.cursor,
                &mut draft.anchor,
                range.end,
                true,
            );
            return;
        }
        if self.searching {
            move_to(
                &self.query,
                &mut self.cursor,
                &mut self.anchor,
                range.start,
                false,
            );
            move_to(
                &self.query,
                &mut self.cursor,
                &mut self.anchor,
                range.end,
                true,
            );
        }
    }

    pub fn replace_text_range(&mut self, range: std::ops::Range<usize>, text: &str) {
        if let Some(draft) = &mut self.mcp_draft {
            draft.replace_range(range, text);
            return;
        }
        if let Some(draft) = &mut self.credential_draft {
            let range = selected_range(&draft.value, range.start, range.end);
            draft.value.replace_range(range.clone(), text);
            draft.cursor = range.start + text.len();
            draft.anchor = draft.cursor;
            return;
        }
        if self.searching {
            let range = selected_range(&self.query, range.start, range.end);
            self.query.replace_range(range.clone(), text);
            self.cursor = range.start + text.len();
            self.anchor = self.cursor;
            self.selected = 0;
        }
    }

    pub fn filtered_extensions(&self) -> Vec<&ExtensionSummary> {
        let query = self.query.trim().to_ascii_lowercase();
        let mut extensions: Vec<&ExtensionSummary> = self
            .extensions
            .iter()
            .filter(|extension| match self.active_tab {
                ExtensionsTab::Extensions => true,
                ExtensionsTab::Skills => extension.skill_count > 0,
                ExtensionsTab::Connectors => extension.server_count > 0,
                ExtensionsTab::Servers => false,
            })
            .filter(|extension| {
                query.is_empty()
                    || extension.name.to_ascii_lowercase().contains(&query)
                    || extension.description.to_ascii_lowercase().contains(&query)
                    || extension.author.to_ascii_lowercase().contains(&query)
                    || extension.id.to_ascii_lowercase().contains(&query)
            })
            .filter(|extension| self.category_matches(extension))
            .collect();
        if self.category == "New & noteworthy" {
            extensions.sort_by(|left, right| right.installed_at.cmp(&left.installed_at));
        } else {
            extensions.sort_by(|left, right| {
                left.name
                    .to_ascii_lowercase()
                    .cmp(&right.name.to_ascii_lowercase())
            });
        }
        extensions
    }

    fn category_matches(&self, extension: &ExtensionSummary) -> bool {
        match self.category.as_str() {
            "All" | "New & noteworthy" | "Featured" => true,
            "Database & Analytics" | "Databases" => {
                let c = extension.category.to_ascii_lowercase();
                c == "database & analytics" || c == "databases"
            }
            "Security & Testing" | "Testing" => {
                let c = extension.category.to_ascii_lowercase();
                c == "security & testing" || c == "testing"
            }
            "Work Suite" | "Tools & Automation" => {
                let c = extension.category.to_ascii_lowercase();
                c == "work suite" || c == "tools & automation"
            }
            "Visual Design" | "Design" => {
                let c = extension.category.to_ascii_lowercase();
                c == "visual design" || c == "design"
            }
            other => extension.category.eq_ignore_ascii_case(other),
        }
    }

    fn clamp_selection(&mut self) {
        let count = self.visible_count();
        self.selected = if count == 0 {
            0
        } else {
            self.selected.min(count - 1)
        };
    }

    pub fn move_selection(&mut self, delta: isize) {
        let count = self.visible_count();
        if count == 0 {
            self.selected = 0;
            return;
        }
        self.selected = if delta < 0 {
            if self.selected == 0 {
                count - 1
            } else {
                self.selected - 1
            }
        } else {
            (self.selected + 1) % count
        };
    }

    pub fn handle_interaction(
        &mut self,
        interaction: ExtensionsInteraction,
    ) -> Option<ExtensionsInteraction> {
        match interaction {
            ExtensionsInteraction::Close
            | ExtensionsInteraction::Refresh
            | ExtensionsInteraction::AddLocal
            | ExtensionsInteraction::Install(_)
            | ExtensionsInteraction::InstallMarketplace(_)
            | ExtensionsInteraction::Search
            | ExtensionsInteraction::LoadMore
            | ExtensionsInteraction::CheckUpdates
            | ExtensionsInteraction::Update(_)
            | ExtensionsInteraction::LockProject
            | ExtensionsInteraction::ApplyTheme { .. }
            | ExtensionsInteraction::ResetTheme
            | ExtensionsInteraction::Select(_)
            | ExtensionsInteraction::Back
            | ExtensionsInteraction::Enable(_)
            | ExtensionsInteraction::Disable(_)
            | ExtensionsInteraction::ApproveAndEnable(_)
            | ExtensionsInteraction::RequestUninstall(_)
            | ExtensionsInteraction::ConfirmUninstall(_)
            | ExtensionsInteraction::DeleteCredential { .. } => Some(interaction),
            ExtensionsInteraction::CancelCredential => {
                if let Some(draft) = self.credential_draft.as_mut() {
                    draft.value.clear();
                    draft.cursor = 0;
                    draft.anchor = 0;
                }
                self.credential_draft = None;
                None
            }
            ExtensionsInteraction::SetTab(tab) => {
                self.active_tab = tab;
                self.show_installed = false;
                self.detail = None;
                self.selected_id = None;
                self.selected_marketplace_id = None;
                self.selected = 0;
                self.searching = false;
                self.credential_draft = None;
                self.mcp_draft = None;
                self.confirm_mcp_remove = None;
                if matches!(tab, ExtensionsTab::Extensions | ExtensionsTab::Connectors)
                    && !self.discovery_loaded
                {
                    self.busy = true;
                    self.clear_feedback();
                    return Some(ExtensionsInteraction::Search);
                }
                if tab == ExtensionsTab::Servers && !self.mcp_loaded {
                    self.busy = true;
                    self.clear_feedback();
                    return Some(ExtensionsInteraction::Refresh);
                }
                None
            }
            ExtensionsInteraction::McpAdd => {
                self.begin_mcp_add();
                None
            }
            ExtensionsInteraction::McpEdit(id) => {
                self.begin_mcp_edit(&id);
                None
            }
            ExtensionsInteraction::McpRemove(id) => {
                self.confirm_mcp_remove = Some(id);
                self.clear_feedback();
                None
            }
            ExtensionsInteraction::McpConfirmRemove(id) => {
                if self.confirm_mcp_remove.as_deref() != Some(id.as_str()) {
                    return None;
                }
                self.confirm_mcp_remove = None;
                self.busy = true;
                self.clear_feedback();
                Some(ExtensionsInteraction::McpConfirmRemove(id))
            }
            ExtensionsInteraction::McpCancelRemove => {
                self.confirm_mcp_remove = None;
                None
            }
            ExtensionsInteraction::McpSetScope(scope) => {
                if scope == "project" && self.mcp_project_config_path.is_empty() {
                    return None;
                }
                if let Some(draft) = self.mcp_draft_mut() {
                    draft.scope = scope;
                }
                None
            }
            ExtensionsInteraction::McpSetTransport(transport) => {
                if let Some(draft) = self.mcp_draft_mut() {
                    draft.transport = transport;
                    draft.focus_field(McpDraftField::Target);
                }
                None
            }
            ExtensionsInteraction::McpFocusField(field) => {
                if let Some(draft) = self.mcp_draft_mut() {
                    draft.focus_field(field);
                }
                None
            }
            ExtensionsInteraction::McpSubmit => {
                let params = match self.mcp_draft.as_ref().map(McpDraft::validate) {
                    Some(Ok(params)) => params,
                    Some(Err(message)) => {
                        self.set_error(message);
                        return None;
                    }
                    None => return None,
                };
                // The server id is its name: saving under an existing name
                // would silently overwrite that server unless it is the one
                // being edited (or renamed away from).
                let duplicates = self.mcp_servers.iter().any(|server| {
                    server.id == params.id
                        && params.previous_id.as_deref() != Some(server.id.as_str())
                });
                if duplicates {
                    self.set_error(format!(
                        "A server named “{}” already exists; pick another name.",
                        params.id
                    ));
                    return None;
                }
                self.busy = true;
                self.clear_feedback();
                Some(ExtensionsInteraction::McpSave(params))
            }
            ExtensionsInteraction::McpCancel => {
                self.mcp_draft = None;
                self.clear_feedback();
                None
            }
            ExtensionsInteraction::McpSave(_) => Some(interaction),
            ExtensionsInteraction::ToggleInstalled => {
                self.show_installed = !self.show_installed;
                self.detail = None;
                self.selected_id = None;
                self.selected_marketplace_id = None;
                self.selected = 0;
                self.mcp_draft = None;
                self.confirm_mcp_remove = None;
                self.clear_feedback();
                None
            }
            ExtensionsInteraction::ToggleSection(section) => {
                if !self.expanded_sections.remove(&section) {
                    self.expanded_sections.insert(section);
                }
                None
            }
            ExtensionsInteraction::SelectMarketplace(id) => {
                self.selected_marketplace_id = Some(id);
                self.detail = None;
                self.selected_id = None;
                self.clear_feedback();
                None
            }
            ExtensionsInteraction::SetCategory(category) => {
                self.category = category;
                self.selected = 0;
                None
            }
            ExtensionsInteraction::FocusSearch => {
                if self.editing_mcp_server() {
                    return None;
                }
                self.searching = true;
                None
            }
            ExtensionsInteraction::ClearSearch => {
                self.query.clear();
                self.cursor = 0;
                self.anchor = 0;
                self.selected = 0;
                self.searching = true;
                if !self.show_installed
                    && matches!(
                        self.active_tab,
                        ExtensionsTab::Extensions | ExtensionsTab::Connectors
                    )
                {
                    Some(ExtensionsInteraction::Search)
                } else {
                    None
                }
            }
            ExtensionsInteraction::CancelUninstall => {
                self.confirm_uninstall = None;
                None
            }
            ExtensionsInteraction::BeginCredential { extension_id, key } => {
                self.credential_draft = Some(CredentialDraft {
                    extension_id,
                    key,
                    value: Zeroizing::new(String::new()),
                    cursor: 0,
                    anchor: 0,
                });
                self.clear_feedback();
                None
            }
            ExtensionsInteraction::SubmitCredential => {
                let draft = self.credential_draft.as_ref()?;
                let extension_id = draft.extension_id.clone();
                let key = draft.key.clone();
                if draft.value.is_empty() {
                    return None;
                }
                let save = ExtensionsInteraction::SaveCredential {
                    extension_id,
                    key,
                    credential: draft.value.clone(),
                };
                self.handle_interaction(save)
            }
            ExtensionsInteraction::SaveCredential {
                extension_id, key, ..
            } => {
                let draft = self.credential_draft.as_mut()?;
                if draft.extension_id != extension_id || draft.key != key || draft.value.is_empty()
                {
                    return None;
                }
                let credential = std::mem::take(&mut draft.value);
                draft.cursor = 0;
                draft.anchor = 0;
                self.credential_draft = None;
                self.busy = true;
                self.clear_feedback();
                Some(ExtensionsInteraction::SaveCredential {
                    extension_id,
                    key,
                    credential,
                })
            }
        }
    }

    pub fn handle_key(&mut self, key: &str) -> Option<ExtensionsInteraction> {
        if key == "escape" {
            if self.mcp_draft.is_some() {
                self.mcp_draft = None;
            } else if let Some(draft) = self.credential_draft.as_mut() {
                draft.value.clear();
                draft.cursor = 0;
                draft.anchor = 0;
                self.credential_draft = None;
            } else if self.confirm_mcp_remove.is_some() {
                self.confirm_mcp_remove = None;
            } else if self.confirm_uninstall.is_some() {
                self.confirm_uninstall = None;
            } else if self.detail.is_some() {
                self.detail = None;
                self.selected_id = None;
            } else if self.selected_marketplace_id.is_some() {
                self.selected_marketplace_id = None;
            } else if self.searching {
                self.searching = false;
                self.query.clear();
                self.cursor = 0;
                self.anchor = 0;
                self.selected = 0;
            } else if self.show_installed {
                self.show_installed = false;
                self.selected = 0;
            } else {
                return Some(ExtensionsInteraction::Close);
            }
            return None;
        }
        if self.busy {
            return None;
        }
        if self.editing_mcp_server() {
            return match key {
                "enter" => Some(ExtensionsInteraction::McpSubmit),
                "tab" => {
                    if let Some(draft) = self.mcp_draft_mut() {
                        draft.cycle_focus(false);
                    }
                    None
                }
                "shift-tab" => {
                    if let Some(draft) = self.mcp_draft_mut() {
                        draft.cycle_focus(true);
                    }
                    None
                }
                _ => None,
            };
        }
        if self.editing_credential() {
            return if key == "enter" {
                Some(ExtensionsInteraction::SubmitCredential)
            } else {
                None
            };
        }
        if self.searching {
            return if key == "enter" {
                self.searching = false;
                if !self.show_installed
                    && matches!(
                        self.active_tab,
                        ExtensionsTab::Extensions | ExtensionsTab::Connectors
                    )
                {
                    Some(ExtensionsInteraction::Search)
                } else {
                    None
                }
            } else {
                None
            };
        }
        if let Some(extension_id) = self.confirm_uninstall.clone() {
            return match key {
                "enter" => Some(ExtensionsInteraction::ConfirmUninstall(extension_id)),
                _ => None,
            };
        }
        match key {
            "tab" | "shift-tab" => {
                let current = ExtensionsTab::ALL
                    .iter()
                    .position(|tab| *tab == self.active_tab)
                    .unwrap_or(0);
                let next = if key == "tab" {
                    (current + 1) % ExtensionsTab::ALL.len()
                } else {
                    (current + ExtensionsTab::ALL.len() - 1) % ExtensionsTab::ALL.len()
                };
                self.handle_interaction(ExtensionsInteraction::SetTab(ExtensionsTab::ALL[next]));
                None
            }
            "/" => {
                self.searching = true;
                None
            }
            "up" | "arrowup" => {
                self.move_selection(-1);
                None
            }
            "down" | "arrowdown" => {
                self.move_selection(1);
                None
            }
            "left" | "arrowleft" | "right" | "arrowright"
                if self.detail.is_some() || self.selected_marketplace_id.is_some() =>
            {
                self.detail = None;
                self.selected_id = None;
                self.selected_marketplace_id = None;
                None
            }
            "enter" => {
                if self.show_installed {
                    let extension = self
                        .filtered_extensions()
                        .get(self.selected)
                        .map(|item| item.id.clone())?;
                    Some(ExtensionsInteraction::Select(extension))
                } else if matches!(
                    self.active_tab,
                    ExtensionsTab::Extensions | ExtensionsTab::Connectors
                ) {
                    let entries = self.filtered_marketplace();
                    let entry = entries.get(self.selected)?;
                    if !entry.installable {
                        return None;
                    }
                    Some(ExtensionsInteraction::InstallMarketplace(entry.id.clone()))
                } else if self.active_tab == ExtensionsTab::Skills
                    && !self.runtime_skills.is_empty()
                {
                    let skills = self.filtered_skills();
                    let skill = skills.get(self.selected)?;
                    skill
                        .extension_id
                        .clone()
                        .map(ExtensionsInteraction::Select)
                } else {
                    let extension = self
                        .filtered_extensions()
                        .get(self.selected)
                        .map(|item| item.id.clone())?;
                    Some(ExtensionsInteraction::Select(extension))
                }
            }
            _ => None,
        }
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        viewport_width: f32,
        on_action: ExtensionsHandler,
    ) -> Div {
        div()
            .w(px(EXTENSIONS_CARD_WIDTH))
            .max_w_full()
            .h(px(740.0))
            .max_h_full()
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .text_color(theme.mockup_text)
            .child(self.render_layout(theme, Some(motion), viewport_width, on_action, true))
    }

    /// Renders Extensions as a full main-pane workspace page (reached from the sidebar).
    pub fn render_workspace(
        &self,
        theme: &HermesTheme,
        viewport_width: f32,
        on_action: ExtensionsHandler,
    ) -> Div {
        div()
            .w_full()
            .h_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(theme.mockup_canvas)
            .text_color(theme.mockup_text)
            .child(self.render_layout(theme, None, viewport_width, on_action, false))
    }

    fn render_layout(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        viewport_width: f32,
        on_action: ExtensionsHandler,
        show_close: bool,
    ) -> Div {
        let columns = if viewport_width < 680.0 {
            1
        } else if viewport_width < 1040.0 {
            2
        } else {
            3
        };
        let mut root = div()
            .w_full()
            .min_w_0()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(self.render_top_bar(theme, motion, on_action.clone(), show_close));

        if self.detail.is_some() || self.detail_loading {
            root = root.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .scroll_y("extensions_body_scroll")
                    .child(self.render_detail(theme, motion, on_action)),
            );
        } else if let Some(marketplace_id) = &self.selected_marketplace_id {
            root = root.child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex_1()
                    .min_h_0()
                    .scroll_y("extensions_body_scroll")
                    .child(self.render_marketplace_detail(
                        marketplace_id,
                        theme,
                        motion,
                        on_action,
                    )),
            );
        } else {
            let mut body = div()
                .w_full()
                .min_w_0()
                .flex_1()
                .min_h_0()
                .scroll_y("extensions_body_scroll");
            if self.show_installed {
                body = body
                    .child(self.render_update_inventory(theme, motion, on_action.clone()))
                    .child(self.render_installed_view(theme, motion, columns, on_action));
            } else {
                match self.active_tab {
                    ExtensionsTab::Extensions => {
                        body = body
                            .child(self.render_hero(theme, viewport_width))
                            .child(self.render_categories(theme, motion, on_action.clone()))
                            .child(self.render_marketplace_sections(
                                theme,
                                motion,
                                columns,
                                on_action,
                            ));
                    }
                    ExtensionsTab::Skills => {
                        body = body.child(self.render_skills_grid(
                            theme,
                            motion,
                            columns,
                            on_action,
                        ));
                    }
                    ExtensionsTab::Connectors => {
                        body = body.child(self.render_connectors_view(
                            theme,
                            motion,
                            columns,
                            on_action,
                        ));
                    }
                    ExtensionsTab::Servers => {
                        body = body.child(self.render_servers_view(theme, motion, on_action));
                    }
                }
            }
            root = root.child(body);
        }
        root.child(self.render_feedback(theme))
    }

    fn render_top_bar(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
        show_close: bool,
    ) -> Div {
        let (value, cursor, anchor) = self.text_selection_for_search();
        let placeholder = match (self.show_installed, self.active_tab) {
            (true, _) => "Filter installed extensions…",
            (false, ExtensionsTab::Skills) => "Search skills…",
            (false, ExtensionsTab::Connectors) => "Search connectors & tools…",
            (false, ExtensionsTab::Servers) => "Search MCP servers…",
            (false, ExtensionsTab::Extensions) => "Search names, descriptions",
        };
        div()
            .w_full()
            .min_w_0()
            .h(px(52.0))
            .px(theme.space(28.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(14.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(20.0))
                    .h_full()
                    .flex_none()
                    .children(ExtensionsTab::ALL.into_iter().map(|tab| {
                        let active = !self.show_installed && self.active_tab == tab;
                        let tab_id = format!("extensions_tab_{tab:?}");
                        div()
                            .id(SharedString::from(tab_id.clone()))
                            .debug_selector(move || tab_id)
                            .h_full()
                            .flex()
                            .items_center()
                            .border_b_2()
                            .border_color(if active {
                                theme.accent_blue()
                            } else {
                                theme.transparent()
                            })
                            .text_color(if active {
                                theme.mockup_text_bright
                            } else {
                                theme.mockup_text_dim
                            })
                            .hover(|style| style.text_color(theme.mockup_text_bright))
                            .cursor_pointer()
                            .on_click({
                                let on_action = on_action.clone();
                                move |event, window, cx| {
                                    on_action(
                                        ExtensionsInteraction::SetTab(tab),
                                        event,
                                        window,
                                        cx,
                                    )
                                }
                            })
                            .child(
                                div()
                                    .text_size(theme.font(13.0))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .child(tab.label()),
                            )
                    })),
            )
            .child(div().flex_1().min_w(px(8.0)))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .min_w_0()
                    .child(icon_button(
                        theme,
                        motion,
                        "refresh",
                        "extensions_refresh",
                        !self.busy,
                        ExtensionsInteraction::Refresh,
                        on_action.clone(),
                    ))
                    .child(
                        div()
                            .id("extensions_search")
                            .debug_selector(|| "extensions_search".to_string())
                            .w(px(220.0))
                            .min_w(px(120.0))
                            .h(px(32.0))
                            .px(theme.space(10.0))
                            .rounded(px(crate::theme::RadiusTokens::ROW))
                            .bg(theme.mockup_surface)
                            .border_1()
                            .border_color(if self.searching {
                                theme.accent_blue()
                            } else {
                                theme.mockup_border
                            })
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(7.0))
                            .text_size(theme.font(12.0))
                            .cursor_text()
                            .on_click({
                                let on_action = on_action.clone();
                                move |event, window, cx| {
                                    on_action(
                                        ExtensionsInteraction::FocusSearch,
                                        event,
                                        window,
                                        cx,
                                    )
                                }
                            })
                            .child(icon_svg("search", 14.0).text_color(theme.mockup_text_dim))
                            .child(
                                div().flex_1().min_w_0().overflow_hidden().child(input_content(
                                    &value,
                                    cursor,
                                    anchor,
                                    placeholder,
                                    false,
                                    self.searching,
                                    theme,
                                )),
                            )
                            .when(!value.is_empty(), |bar| {
                                bar.child(
                                    div()
                                        .id("extensions_search_clear")
                                        .size(px(18.0))
                                        .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .tooltip(crate::ui::pill::text_tooltip("Clear search"))
                                        .hover(|style| style.bg(theme.mockup_hover))
                                        .on_click({
                                            let on_action = on_action.clone();
                                            move |event, window, cx| {
                                                cx.stop_propagation();
                                                on_action(
                                                    ExtensionsInteraction::ClearSearch,
                                                    event,
                                                    window,
                                                    cx,
                                                );
                                            }
                                        })
                                        .child(
                                            icon_svg("x", 12.0)
                                                .text_color(theme.mockup_text_dim),
                                        ),
                                )
                            }),
                    )
                    .when(
                        self.active_tab != ExtensionsTab::Servers || self.show_installed,
                        |row| {
                            row.child(
                                div()
                                    .id("extensions_installed_toggle")
                                    .debug_selector(|| "extensions_installed_toggle".to_string())
                                    .h(px(32.0))
                                    .px(theme.space(11.0))
                                    .rounded(px(crate::theme::RadiusTokens::ROW))
                                    .bg(if self.show_installed {
                                        theme.mockup_seg_active
                                    } else {
                                        theme.mockup_chip
                                    })
                                    .border_1()
                                    .border_color(if self.show_installed {
                                        theme.accent_blue()
                                    } else {
                                        theme.mockup_border
                                    })
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(theme.space(6.0))
                                    .flex_none()
                                    .cursor_pointer()
                                    .hover(|style| style.bg(theme.mockup_pill_hover))
                                    .on_click({
                                        let on_action = on_action.clone();
                                        move |event, window, cx| {
                                            on_action(
                                                ExtensionsInteraction::ToggleInstalled,
                                                event,
                                                window,
                                                cx,
                                            )
                                        }
                                    })
                                    .child(
                                        div()
                                            .text_size(theme.font(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if self.show_installed {
                                                theme.mockup_text_bright
                                            } else {
                                                theme.mockup_text
                                            })
                                            .child("Installed"),
                                    )
                                    .child(
                                        div()
                                            .text_size(theme.font(11.5))
                                            .text_color(theme.mockup_text_dim)
                                            .child(self.extensions.len().to_string()),
                                    ),
                            )
                        },
                    )
                    .child(primary_button(
                        theme,
                        motion,
                        "Add extension",
                        "extensions_add",
                        !self.busy,
                        ExtensionsInteraction::AddLocal,
                        on_action.clone(),
                    ))
                    .when(show_close, |row| {
                        row.child(icon_button(
                            theme,
                            motion,
                            "x",
                            "extensions_close",
                            true,
                            ExtensionsInteraction::Close,
                            on_action,
                        ))
                    }),
            )
    }

    fn render_hero(&self, theme: &HermesTheme, viewport_width: f32) -> Stateful<Div> {
        let mut hero = div()
            .id("extensions_hero")
            .debug_selector(|| "extensions_hero".to_string())
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .pt(theme.space(22.0))
            .pb(theme.space(14.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(theme.space(20.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(theme.space(6.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(9.0))
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(theme.font(22.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .child("Discover"),
                            )
                            .child(render_logo_badge(
                                theme,
                                None,
                                Some("hex"),
                                "hex",
                                "Hex",
                                22.0,
                                false,
                            ))
                            .child(
                                div()
                                    .text_size(theme.font(22.0))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme.accent_blue())
                                    .child("Hex Extensions"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(theme.font(17.5))
                            .line_height(px(23.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.mockup_text)
                            .child("Extensions, skills and connectors\nfor every agent"),
                    ),
            );
        if viewport_width >= 780.0 {
            hero = hero.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(10.0))
                    .pr(theme.space(8.0))
                    .child(floating_hero_tile(theme, "hex", 38.0, 0.0, 0.95))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(theme.space(8.0))
                            .child(floating_hero_tile(theme, "github", 32.0, -4.0, 0.85))
                            .child(floating_hero_tile(theme, "postgres", 30.0, 3.0, 0.78)),
                    )
                    .child(floating_hero_tile(theme, "figma", 34.0, 4.0, 0.85)),
            );
        }
        hero
    }

    fn text_selection_for_search(&self) -> (String, usize, usize) {
        if self.editing_credential() || self.editing_mcp_server() {
            (String::new(), 0, 0)
        } else {
            (self.query.clone(), self.cursor, self.anchor)
        }
    }

    fn render_categories(
        &self,
        theme: &HermesTheme,
        _motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let categories = [
            "New & noteworthy",
            "Featured",
            "Version control",
            "Databases",
            "Testing",
            "Deploy",
            "Docs",
            "Messaging",
            "Design",
            "Tools & Automation",
        ];
        div()
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .pt(theme.space(4.0))
            .pb(theme.space(16.0))
            .flex()
            .flex_wrap()
            .gap(theme.space(7.0))
            .children(categories.into_iter().map(|category| {
                let active = self.category == category;
                div()
                    .id(SharedString::from(format!(
                        "extensions_category_{}",
                        safe_id(category)
                    )))
                    .debug_selector(move || format!("extensions_category_{}", safe_id(category)))
                    .px(theme.space(12.0))
                    .py(theme.space(6.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(if active {
                        theme.mockup_seg_active
                    } else {
                        theme.mockup_surface
                    })
                    .border_1()
                    .border_color(if active {
                        theme.mockup_border_strong
                    } else {
                        theme.mockup_border
                    })
                    .text_color(if active {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text_muted
                    })
                    .hover(|style| style.bg(theme.mockup_hover).text_color(theme.mockup_text_bright))
                    .text_size(theme.font(12.0))
                    .font_weight(if active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .cursor_pointer()
                    .on_click({
                        let on_action = on_action.clone();
                        move |event, window, cx| {
                            on_action(
                                ExtensionsInteraction::SetCategory(category.to_string()),
                                event,
                                window,
                                cx,
                            )
                        }
                    })
                    .child(category)
            }))
    }

    fn render_update_inventory(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        if self.updates.is_empty() {
            return div();
        }
        div()
            .px(theme.space(28.0))
            .pb(theme.space(12.0))
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .text_size(theme.font(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Available updates"),
            )
            .children(self.updates.iter().map(|update| {
                div()
                    .p(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_body)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(12.0))
                    .child(div().flex_1().text_size(theme.font(11.5)).child(format!(
                        "{} · {} → {}",
                        update.id, update.current_version, update.latest_version
                    )))
                    .child(secondary_button(
                        theme,
                        motion,
                        "Update",
                        "extensions_update",
                        !self.busy,
                        ExtensionsInteraction::Update(update.id.clone()),
                        on_action.clone(),
                    ))
            }))
    }

    fn render_marketplace_sections(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        columns: usize,
        on_action: ExtensionsHandler,
    ) -> Div {
        let entries = self.filtered_marketplace();
        if entries.is_empty() {
            return div()
                .w_full()
                .min_w_0()
                .px(theme.space(28.0))
                .py(theme.space(48.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space(12.0))
                .child(render_logo_badge(
                    theme,
                    None,
                    Some("hex"),
                    "hex",
                    "Hex",
                    40.0,
                    false,
                ))
                .child(
                    div()
                        .text_size(theme.font(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(if self.busy {
                            "Fetching marketplace extensions…"
                        } else if self.discovery_loaded {
                            "No matching extensions found"
                        } else {
                            "Discover Hex Extensions"
                        }),
                )
                .child(
                    div()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_muted)
                        .child("Explore curated extensions, MCP connectors, and Git sources."),
                )
                .child(primary_button(
                    theme,
                    motion,
                    if self.busy { "Searching…" } else { "Load marketplace" },
                    "extensions_empty_search",
                    !self.busy,
                    ExtensionsInteraction::Search,
                    on_action,
                ));
        }

        let mut container = div()
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .pb(theme.space(28.0))
            .flex()
            .flex_col()
            .gap(theme.space(22.0));

        let query_active = !self.query.trim().is_empty();
        if query_active {
            container = container.child(self.render_marketplace_section(
                "Search results",
                &entries,
                true,
                columns,
                theme,
                on_action.clone(),
            ));
        } else if self.category == "New & noteworthy" {
            let mut new_items: Vec<&MarketplaceEntry> = entries
                .iter()
                .copied()
                .filter(|entry| {
                    entry.section.as_deref() == Some("New & noteworthy")
                        || (!entry.featured && entry.section.is_none())
                })
                .collect();
            if new_items.is_empty() {
                new_items = entries.iter().copied().take(6).collect();
            }
            if !new_items.is_empty() {
                container = container.child(self.render_marketplace_section(
                    "New & noteworthy",
                    &new_items,
                    false,
                    columns,
                    theme,
                    on_action.clone(),
                ));
            }
            let featured: Vec<&MarketplaceEntry> = entries
                .iter()
                .copied()
                .filter(|entry| entry.featured || entry.section.as_deref() == Some("Featured"))
                .collect();
            if !featured.is_empty() {
                container = container.child(self.render_marketplace_section(
                    "Featured",
                    &featured,
                    false,
                    columns,
                    theme,
                    on_action.clone(),
                ));
            }
            for section_name in [
                "Version control",
                "Databases",
                "Testing",
                "Deploy",
                "Docs",
                "Messaging",
                "Design",
                "Tools & Automation",
            ] {
                let matching: Vec<&MarketplaceEntry> = entries
                    .iter()
                    .copied()
                    .filter(|entry| entry.category.eq_ignore_ascii_case(section_name))
                    .collect();
                if !matching.is_empty() {
                    container = container.child(self.render_marketplace_section(
                        section_name,
                        &matching,
                        false,
                        columns,
                        theme,
                        on_action.clone(),
                    ));
                }
            }
        } else if self.category == "Featured" {
            let featured: Vec<&MarketplaceEntry> = entries
                .iter()
                .copied()
                .filter(|entry| entry.featured || entry.verified)
                .collect();
            let list = if featured.is_empty() { entries } else { featured };
            container = container.child(self.render_marketplace_section(
                "Featured",
                &list,
                true,
                columns,
                theme,
                on_action.clone(),
            ));
        } else {
            let filtered: Vec<&MarketplaceEntry> = entries
                .iter()
                .copied()
                .filter(|entry| entry.category.eq_ignore_ascii_case(&self.category))
                .collect();
            container = container.child(self.render_marketplace_section(
                &self.category,
                &filtered,
                true,
                columns,
                theme,
                on_action.clone(),
            ));
        }

        if self.next_cursor.is_some() {
            container = container.child(div().pt(theme.space(4.0)).flex().justify_center().child(
                secondary_button(
                    theme,
                    motion,
                    if self.busy { "Loading…" } else { "Load more" },
                    "extensions_load_more",
                    !self.busy,
                    ExtensionsInteraction::LoadMore,
                    on_action,
                ),
            ));
        }
        container
    }

    fn render_marketplace_section(
        &self,
        title: &str,
        entries: &[&MarketplaceEntry],
        always_expanded: bool,
        columns: usize,
        theme: &HermesTheme,
        on_action: ExtensionsHandler,
    ) -> Div {
        let expanded = always_expanded || self.expanded_sections.contains(title);
        let limit = if expanded { entries.len() } else { 6.min(entries.len()) };
        let visible = &entries[..limit];
        let hidden = &entries[limit..];

        let mut section = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .child(
                div()
                    .text_size(theme.font(13.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child(title.to_string()),
            );

        for row in visible.chunks(columns) {
            let mut row_div = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .gap(theme.space(14.0))
                .items_center();
            for entry in row {
                row_div = row_div.child(self.render_marketplace_tile(
                    entry,
                    theme,
                    on_action.clone(),
                ));
            }
            for _ in row.len()..columns {
                row_div = row_div.child(div().flex_1().min_w_0());
            }
            section = section.child(row_div);
        }

        if !always_expanded && entries.len() > 6 {
            let section_key = title.to_string();
            let toggle_id = format!("extensions_view_more_{}", safe_id(title));
            let mut footer = div()
                .id(SharedString::from(toggle_id.clone()))
                .debug_selector(move || toggle_id)
                .pt(theme.space(2.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(8.0))
                .cursor_pointer()
                .on_click({
                    let on_action = on_action.clone();
                    move |event, window, cx| {
                        on_action(
                            ExtensionsInteraction::ToggleSection(section_key.clone()),
                            event,
                            window,
                            cx,
                        )
                    }
                });
            if !expanded {
                footer = footer.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(theme.space(3.0))
                        .children(hidden.iter().take(3).map(|entry| {
                            render_logo_badge(
                                theme,
                                entry.icon_path.as_deref(),
                                entry.icon_slug.as_deref(),
                                &entry.id,
                                &entry.category,
                                16.0,
                                false,
                            )
                        })),
                );
            }
            footer = footer.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(4.0))
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text_muted)
                    .hover(|style| style.text_color(theme.mockup_text_bright))
                    .child(if expanded { "View less" } else { "View more" })
                    .child(
                        icon_svg(
                            if expanded { "chevron-up" } else { "chevron-down" },
                            12.0,
                        )
                        .text_color(theme.mockup_text_dim),
                    ),
            );
            section = section.child(footer);
        }
        section
    }

    fn render_marketplace_tile(
        &self,
        entry: &MarketplaceEntry,
        theme: &HermesTheme,
        on_action: ExtensionsHandler,
    ) -> Stateful<Div> {
        let installed = self
            .extensions
            .iter()
            .any(|extension| extension.id == entry.id);
        let select_id = entry.id.clone();
        let install_id = entry.id.clone();
        let tile_id = format!("marketplace_card_{}", safe_id(&entry.id));

        div()
            .id(SharedString::from(tile_id.clone()))
            .debug_selector(move || tile_id)
            .flex_1()
            .min_w_0()
            .p(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .hover(|style| style.bg(theme.mockup_row_hover))
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(12.0))
            .cursor_pointer()
            .on_click({
                let on_action = on_action.clone();
                move |event, window, cx| {
                    if installed {
                        on_action(
                            ExtensionsInteraction::Select(select_id.clone()),
                            event,
                            window,
                            cx,
                        );
                    } else {
                        on_action(
                            ExtensionsInteraction::SelectMarketplace(select_id.clone()),
                            event,
                            window,
                            cx,
                        );
                    }
                }
            })
            .child(render_logo_badge(
                theme,
                entry.icon_path.as_deref(),
                entry.icon_slug.as_deref(),
                &entry.id,
                &entry.category,
                40.0,
                true,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(theme.space(2.0))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(5.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(theme.font(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .truncate()
                                    .child(entry.name.clone()),
                            )
                            .when(entry.verified, |row| row.child(verified_seal(theme))),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(theme.font(11.5))
                            .line_height(px(16.0))
                            .text_color(theme.mockup_text_muted)
                            .line_clamp(1)
                            .child(entry.description.clone()),
                    ),
            )
            .child(if installed {
                div()
                    .id(SharedString::from(format!(
                        "marketplace_installed_{}",
                        safe_id(&entry.id)
                    )))
                    .size(px(28.0))
                    .flex_none()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg("check", 14.0).text_color(theme.accent_blue()))
            } else if entry.installable {
                div()
                    .id(SharedString::from(format!(
                        "marketplace_install_{}",
                        safe_id(&entry.id)
                    )))
                    .size(px(28.0))
                    .flex_none()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .border_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(!self.busy, |btn| {
                        btn.cursor_pointer()
                            .hover(|style| {
                                style
                                    .bg(theme.mockup_pill_hover)
                                    .border_color(theme.accent_blue())
                            })
                            .on_click({
                                let on_action = on_action.clone();
                                move |event, window, cx| {
                                    cx.stop_propagation();
                                    on_action(
                                        ExtensionsInteraction::InstallMarketplace(
                                            install_id.clone(),
                                        ),
                                        event,
                                        window,
                                        cx,
                                    );
                                }
                            })
                    })
                    .when(self.busy, |btn| btn.opacity(0.45))
                    .child(icon_svg("plus", 14.0).text_color(theme.mockup_text_muted))
            } else {
                div()
                    .id(SharedString::from(format!(
                        "marketplace_unavailable_{}",
                        safe_id(&entry.id)
                    )))
                    .size(px(28.0))
                    .flex_none()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .border_1()
                    .border_color(theme.mockup_border)
                    .opacity(0.35)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg("plus", 14.0).text_color(theme.mockup_text_dim))
            })
    }

    fn render_marketplace_detail(
        &self,
        marketplace_id: &str,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let Some(entry) = self
            .marketplace
            .iter()
            .find(|item| item.id == marketplace_id)
        else {
            return div()
                .px(theme.space(28.0))
                .py(theme.space(40.0))
                .flex()
                .flex_col()
                .gap(theme.space(12.0))
                .child("Marketplace entry is no longer loaded.")
                .child(secondary_button(
                    theme,
                    motion,
                    "Back",
                    "extensions_marketplace_back",
                    true,
                    ExtensionsInteraction::Back,
                    on_action,
                ));
        };
        let installed = self
            .extensions
            .iter()
            .any(|extension| extension.id == entry.id);
        let source_label = match entry.source.kind.as_str() {
            "mcp-registry" => "Official MCP Registry",
            "git" => "Git Extension Source",
            other => other,
        };
        div()
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .py(theme.space(22.0))
            .flex()
            .flex_col()
            .gap(theme.space(18.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(12.0))
                    .child(secondary_button(
                        theme,
                        motion,
                        "Back",
                        "extensions_marketplace_back",
                        true,
                        ExtensionsInteraction::Back,
                        on_action.clone(),
                    ))
                    .child(render_logo_badge(
                        theme,
                        entry.icon_path.as_deref(),
                        entry.icon_slug.as_deref(),
                        &entry.id,
                        &entry.category,
                        42.0,
                        true,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space(2.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(theme.space(6.0))
                                    .child(
                                        div()
                                            .text_size(theme.font(16.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.mockup_text_bright)
                                            .truncate()
                                            .child(entry.name.clone()),
                                    )
                                    .when(entry.verified, |row| row.child(verified_seal(theme))),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(11.5))
                                    .text_color(theme.mockup_text_dim)
                                    .truncate()
                                    .child(format!(
                                        "{} · v{} · {}",
                                        if entry.author.is_empty() {
                                            "Marketplace"
                                        } else {
                                            &entry.author
                                        },
                                        entry.version,
                                        source_label
                                    )),
                            ),
                    )
                    .child(if installed {
                        secondary_button(
                            theme,
                            motion,
                            "Manage",
                            "extensions_marketplace_manage",
                            true,
                            ExtensionsInteraction::Select(entry.id.clone()),
                            on_action,
                        )
                    } else if entry.installable {
                        primary_button(
                            theme,
                            motion,
                            if self.busy { "Installing…" } else { "Install" },
                            "extensions_marketplace_detail_install",
                            !self.busy,
                            ExtensionsInteraction::InstallMarketplace(entry.id.clone()),
                            on_action,
                        )
                    } else {
                        secondary_button(
                            theme,
                            motion,
                            "Unavailable",
                            "extensions_marketplace_unavailable",
                            false,
                            ExtensionsInteraction::Back,
                            on_action,
                        )
                    }),
            )
            .child(
                div()
                    .text_size(theme.font(13.0))
                    .line_height(px(19.0))
                    .text_color(theme.mockup_text)
                    .child(entry.description.clone()),
            )
            .when_some(entry.unavailable_reason.clone(), |view, reason| {
                view.child(
                    div()
                        .p(theme.space(12.0))
                        .rounded(px(crate::theme::RadiusTokens::ROW))
                        .bg(theme.mockup_surface)
                        .border_1()
                        .border_color(theme.mockup_border)
                        .text_size(theme.font(12.0))
                        .text_color(theme.warning_amber())
                        .child(reason),
                )
            })
            .child(info_section(
                theme,
                "Metadata & Permissions",
                vec![
                    format!("ID: {}", entry.id),
                    format!("Category: {}", entry.category),
                    format!(
                        "Permissions: {}",
                        if entry.permissions.is_empty() {
                            "None".to_string()
                        } else {
                            entry.permissions.join(", ")
                        }
                    ),
                    format!(
                        "Homepage: {}",
                        if entry.homepage.is_empty() {
                            "Not provided"
                        } else {
                            &entry.homepage
                        }
                    ),
                ],
            ))
    }

    fn render_installed_view(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        columns: usize,
        on_action: ExtensionsHandler,
    ) -> Div {
        let header = div()
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .pt(theme.space(20.0))
            .pb(theme.space(12.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(theme.space(12.0))
            .flex_wrap()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(2.0))
                    .child(
                        div()
                            .text_size(theme.font(16.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.mockup_text_bright)
                            .child(format!("Installed Extensions ({})", self.extensions.len())),
                    )
                    .child(
                        div()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text_muted)
                            .child("Local and remote extensions stay disabled until approved."),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(secondary_button(
                        theme,
                        motion,
                        "Check updates",
                        "extensions_check_updates",
                        !self.busy,
                        ExtensionsInteraction::CheckUpdates,
                        on_action.clone(),
                    ))
                    .child(secondary_button(
                        theme,
                        motion,
                        "Lock project",
                        "extensions_lock_project",
                        !self.busy,
                        ExtensionsInteraction::LockProject,
                        on_action.clone(),
                    ))
                    .child(secondary_button(
                        theme,
                        motion,
                        "Back to Discover",
                        "extensions_installed_back",
                        true,
                        ExtensionsInteraction::ToggleInstalled,
                        on_action.clone(),
                    )),
            );

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
            .child(self.render_grid(theme, motion, columns, on_action))
    }

    fn render_grid(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        columns: usize,
        on_action: ExtensionsHandler,
    ) -> Div {
        let extensions = self.filtered_extensions();
        if extensions.is_empty() {
            return div()
                .w_full()
                .min_w_0()
                .px(theme.space(28.0))
                .py(theme.space(56.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space(12.0))
                .child(render_logo_badge(
                    theme,
                    None,
                    Some("hex"),
                    "hex",
                    "Hex",
                    42.0,
                    false,
                ))
                .child(
                    div()
                        .text_size(theme.font(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No installed extensions"),
                )
                .child(
                    div()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_muted)
                        .child("Explore Extensions & Connectors in Discover or add a local folder."),
                )
                .child(
                    div()
                        .pt(theme.space(4.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(theme.space(10.0))
                        .child(primary_button(
                            theme,
                            motion,
                            "Browse Extensions",
                            "extensions_empty_discover",
                            !self.busy,
                            ExtensionsInteraction::SetTab(ExtensionsTab::Extensions),
                            on_action.clone(),
                        ))
                        .child(secondary_button(
                            theme,
                            motion,
                            "Add local folder",
                            "extensions_empty_add",
                            !self.busy,
                            ExtensionsInteraction::AddLocal,
                            on_action,
                        )),
                );
        }
        let mut grid = div()
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .pb(theme.space(28.0))
            .flex()
            .flex_col()
            .gap(theme.space(12.0));
        for row in extensions.chunks(columns) {
            let mut cards = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .gap(theme.space(12.0))
                .items_start();
            for extension in row {
                let selected = extensions
                    .get(self.selected)
                    .is_some_and(|item| item.id == extension.id);
                cards = cards.child(self.render_card(
                    extension,
                    selected,
                    selected,
                    theme,
                    on_action.clone(),
                ));
            }
            for _ in row.len()..columns {
                cards = cards.child(div().flex_1().min_w_0());
            }
            grid = grid.child(cards);
        }
        grid
    }

    fn render_skills_grid(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        columns: usize,
        on_action: ExtensionsHandler,
    ) -> Div {
        let skills = self.filtered_skills();
        if skills.is_empty() {
            return div()
                .w_full()
                .min_w_0()
                .px(theme.space(28.0))
                .py(theme.space(56.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space(12.0))
                .child(render_logo_badge(
                    theme,
                    None,
                    Some("skill"),
                    "skill",
                    "skill",
                    42.0,
                    false,
                ))
                .child(
                    div()
                        .text_size(theme.font(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No matching skills"),
                )
                .child(
                    div()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_muted)
                        .child("Clear the filter to see all built-in and extension skills."),
                )
                .when(!self.query.is_empty(), |view| {
                    view.child(secondary_button(
                        theme,
                        motion,
                        "Clear search",
                        "extensions_skills_clear_search",
                        true,
                        ExtensionsInteraction::ClearSearch,
                        on_action,
                    ))
                });
        }
        let builtin_count = self
            .runtime_skills
            .iter()
            .filter(|skill| skill.extension_id.is_none())
            .count();
        let extension_skill_count = self.runtime_skills.len().saturating_sub(builtin_count);
        let mut grid = div()
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .pt(theme.space(20.0))
            .pb(theme.space(28.0))
            .flex()
            .flex_col()
            .gap(theme.space(12.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(theme.font(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.mockup_text_bright)
                            .child("Skills"),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.5))
                            .text_color(theme.mockup_text_dim)
                            .child(format!(
                                "{builtin_count} built-in · {extension_skill_count} from extensions"
                            )),
                    ),
            );
        for row in skills.chunks(columns) {
            let mut cards = div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_row()
                .gap(theme.space(14.0))
                .items_center();
            for skill in row {
                cards = cards.child(self.render_skill_card(skill, false, theme, on_action.clone()));
            }
            for _ in row.len()..columns {
                cards = cards.child(div().flex_1().min_w_0());
            }
            grid = grid.child(cards);
        }
        grid
    }

    fn render_skill_card(
        &self,
        skill: &SkillListEntry,
        _highlighted: bool,
        theme: &HermesTheme,
        on_action: ExtensionsHandler,
    ) -> Stateful<Div> {
        let is_builtin = skill.extension_id.is_none();
        let slug = skill
            .icon_slug
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                infer_logo_slug(
                    &skill.id,
                    &skill.name,
                    skill.category.as_deref().unwrap_or("skill"),
                )
            });
        let mut card = div()
            .id(SharedString::from(format!(
                "runtime_skill_card_{}",
                safe_id(&skill.id)
            )))
            .debug_selector(|| format!("runtime_skill_card_{}", safe_id(&skill.id)))
            .flex_1()
            .min_w_0()
            .p(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .hover(|style| style.bg(theme.mockup_row_hover))
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(12.0));
        if let Some(extension_id) = skill.extension_id.clone() {
            card = card.cursor_pointer().on_click(move |event, window, cx| {
                on_action(
                    ExtensionsInteraction::Select(extension_id.clone()),
                    event,
                    window,
                    cx,
                )
            });
        }
        card.child(render_logo_badge(
            theme,
            None,
            Some(slug),
            &skill.id,
            skill.category.as_deref().unwrap_or("skill"),
            40.0,
            true,
        ))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .flex()
                .flex_col()
                .gap(theme.space(2.0))
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(theme.space(5.0))
                        .child(
                            div()
                                .min_w_0()
                                .text_size(theme.font(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .truncate()
                                .child(skill.name.clone()),
                        )
                        .when(is_builtin || skill.verified, |row| {
                            row.child(verified_seal(theme))
                        }),
                )
                .child(
                    div()
                        .w_full()
                        .text_size(theme.font(11.5))
                        .line_height(px(16.0))
                        .text_color(theme.mockup_text_muted)
                        .line_clamp(1)
                        .child(if skill.description.trim().is_empty() {
                            "Preinstalled Hex Harness workflow skill.".to_string()
                        } else {
                            skill.description.clone()
                        }),
                ),
        )
        .child(
            div()
                .size(px(28.0))
                .flex_none()
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg("check", 14.0).text_color(if is_builtin {
                    theme.accent_blue()
                } else {
                    theme.sage_fg()
                })),
        )
    }

    fn render_connectors_view(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        columns: usize,
        on_action: ExtensionsHandler,
    ) -> Div {
        let market_connectors = self.filtered_marketplace();
        let extensions = self.filtered_extensions();
        let tools = self.filtered_tools();
        if market_connectors.is_empty() && extensions.is_empty() && tools.is_empty() {
            return div()
                .w_full()
                .min_w_0()
                .px(theme.space(28.0))
                .py(theme.space(56.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space(12.0))
                .child(render_logo_badge(
                    theme,
                    None,
                    Some("mcp"),
                    "mcp",
                    "mcp",
                    42.0,
                    false,
                ))
                .child(
                    div()
                        .text_size(theme.font(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No connectors or tools available"),
                )
                .child(
                    div()
                        .text_size(theme.font(12.5))
                        .text_color(theme.mockup_text_muted)
                        .child("Connect to a runtime or browse Discover for MCP connectors."),
                )
                .child(primary_button(
                    theme,
                    motion,
                    "Browse Extensions",
                    "extensions_connectors_discover",
                    !self.busy,
                    ExtensionsInteraction::SetTab(ExtensionsTab::Extensions),
                    on_action,
                ));
        }

        let mut container = div()
            .w_full()
            .min_w_0()
            .pt(theme.space(20.0))
            .pb(theme.space(28.0))
            .flex()
            .flex_col()
            .gap(theme.space(22.0));

        if !market_connectors.is_empty() {
            container = container.child(
                div().w_full().min_w_0().px(theme.space(28.0)).child(
                    self.render_marketplace_section(
                        "MCP Connectors",
                        &market_connectors,
                        false,
                        columns,
                        theme,
                        on_action.clone(),
                    ),
                ),
            );
        }

        if !tools.is_empty() {
            let mcp_count = tools.iter().filter(|tool| is_mcp_tool(&tool.name)).count();
            let builtin_count = tools.len().saturating_sub(mcp_count);
            let mut grid = div()
                .w_full()
                .min_w_0()
                .px(theme.space(28.0))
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
                                .text_size(theme.font(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .child("Live Harness Tools"),
                        )
                        .child(
                            div()
                                .text_size(theme.font(11.5))
                                .text_color(theme.mockup_text_dim)
                                .child(format!("{builtin_count} built-in · {mcp_count} MCP")),
                        ),
                );
            for row in tools.chunks(columns) {
                let mut cards = div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .gap(theme.space(14.0))
                    .items_center();
                for tool in row {
                    cards = cards.child(self.render_tool_card(tool, false, theme));
                }
                for _ in row.len()..columns {
                    cards = cards.child(div().flex_1().min_w_0());
                }
                grid = grid.child(cards);
            }
            container = container.child(grid);
        }

        if !extensions.is_empty() {
            container = container
                .child(
                    div()
                        .px(theme.space(28.0))
                        .text_size(theme.font(13.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.mockup_text_bright)
                        .child(format!("Installed MCP Extensions ({})", extensions.len())),
                )
                .child(self.render_grid(theme, motion, columns, on_action));
        }

        container
    }

    fn render_servers_view(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let live = self
            .mcp_servers
            .iter()
            .filter(|server| server.registered)
            .count();
        let total = self.mcp_servers.len();
        let tools: usize = self.mcp_servers.iter().map(|server| server.tool_count).sum();
        let mut container = div()
            .w_full()
            .min_w_0()
            .px(theme.space(28.0))
            .pt(theme.space(20.0))
            .pb(theme.space(28.0))
            .flex()
            .flex_col()
            .gap(theme.space(14.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .gap(theme.space(12.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(theme.space(3.0))
                            .child(
                                div()
                                    .text_size(theme.font(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .child("Standalone MCP servers"),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(11.5))
                                    .text_color(theme.mockup_text_dim)
                                    .child(format!(
                                        "{total} configured · {live} live · {tools} tool(s)"
                                    )),
                            ),
                    )
                    .child(primary_button(
                        theme,
                        motion,
                        "Add Server",
                        "mcp_add_server",
                        !self.busy && !self.editing_mcp_server(),
                        ExtensionsInteraction::McpAdd,
                        on_action.clone(),
                    )),
            )
            .child(
                div()
                    .text_size(theme.font(11.5))
                    .line_height(px(16.0))
                    .text_color(theme.mockup_text_muted)
                    .child("Servers listed here come from config.yaml. Extension-owned connectors live in Discover. ENV and header values are stored as plaintext in the config file."),
            );

        if let Some(error) = self.mcp_error.clone() {
            container = container.child(
                div()
                    .p(theme.space(12.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.mockup_body)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .text_size(theme.font(11.5))
                    .text_color(theme.rose_fg)
                    .child(error),
            );
        }

        if self.editing_mcp_server() {
            container = container.child(self.render_mcp_form(theme, motion, on_action.clone()));
        }

        let servers = self.filtered_mcp_servers();
        if servers.is_empty() {
            if !self.editing_mcp_server() {
                let filtering = !self.query.trim().is_empty();
                let mut empty = div()
                    .w_full()
                    .py(theme.space(40.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(theme.space(10.0))
                    .child(render_logo_badge(
                        theme,
                        None,
                        Some("mcp"),
                        "mcp",
                        "mcp",
                        38.0,
                        false,
                    ))
                    .child(
                        div()
                            .text_size(theme.font(14.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.mockup_text_bright)
                            .child(if filtering {
                                "No servers match this filter"
                            } else {
                                "No MCP servers configured"
                            }),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.5))
                            .text_color(theme.mockup_text_muted)
                            .child(if filtering {
                                "Clear the search to see the full list."
                            } else {
                                "Add a stdio or HTTP server to expose its tools in every chat."
                            }),
                    );
                if !filtering {
                    empty = empty.child(primary_button(
                        theme,
                        motion,
                        "Add Server",
                        "mcp_add_server_empty",
                        !self.busy,
                        ExtensionsInteraction::McpAdd,
                        on_action.clone(),
                    ));
                }
                container = container.child(empty);
            }
        } else {
            let mut rows = div().w_full().min_w_0().flex().flex_col().gap(theme.space(8.0));
            for server in servers {
                rows = rows.child(self.render_mcp_row(server, theme, motion, on_action.clone()));
            }
            container = container.child(rows);
        }

        let mut paths = div().w_full().flex().flex_col().gap(theme.space(2.0)).child(
            div()
                .text_size(theme.font(11.0))
                .text_color(theme.mockup_text_dim)
                .child(format!("Global config · {}", self.mcp_config_path)),
        );
        if !self.mcp_project_config_path.is_empty() {
            paths = paths.child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(format!("Project config · {}", self.mcp_project_config_path)),
            );
        }
        container.child(paths)
    }

    fn render_mcp_form(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let Some(draft) = &self.mcp_draft else {
            return div();
        };
        let stdio = draft.is_stdio();
        let title = match &draft.editing {
            Some(id) => format!("Edit {id}"),
            None => "Add MCP server".to_string(),
        };
        let selection = |field: McpDraftField| {
            if draft.focus == field {
                (draft.cursor, draft.anchor)
            } else {
                let end = draft.field_value(field).len();
                (end, end)
            }
        };
        let scope_caption = if draft.scope == "project" {
            if self.mcp_project_config_path.is_empty() {
                "No workspace config is available in this session.".to_string()
            } else {
                format!("Writes to {}", self.mcp_project_config_path)
            }
        } else {
            format!("Writes to {}", self.mcp_config_path)
        };
        let project_scope_enabled = !self.mcp_project_config_path.is_empty() && !self.busy;
        let transport_group = mcp_segmented(
            theme,
            "Transport",
            &[("stdio", "Stdio"), ("http", "HTTP")],
            &draft.transport,
            !self.busy,
            "mcp_transport",
            |value| ExtensionsInteraction::McpSetTransport(value.to_string()),
            &on_action,
        );
        let scope_group = mcp_segmented(
            theme,
            "Scope",
            &[("global", "Global"), ("project", "Project")],
            &draft.scope,
            !self.busy,
            "mcp_scope",
            |value| ExtensionsInteraction::McpSetScope(value.to_string()),
            &on_action,
        );
        let scope_group = if project_scope_enabled || draft.scope == "project" {
            scope_group
        } else {
            scope_group.opacity(0.7)
        };

        let (name_cursor, name_anchor) = selection(McpDraftField::Name);
        let name_field = text_field(
            "Name",
            &draft.name,
            name_cursor,
            name_anchor,
            "e.g. local-docs",
            false,
            draft.focus == McpDraftField::Name && !self.busy,
            self.busy,
            theme,
            Some(field_click(
                &on_action,
                ExtensionsInteraction::McpFocusField(McpDraftField::Name),
            )),
        );
        let (target_cursor, target_anchor) = selection(McpDraftField::Target);
        let target_field = if stdio {
            text_field(
                "Command",
                &draft.command,
                target_cursor,
                target_anchor,
                "npx -y @modelcontextprotocol/server-filesystem ~/docs",
                false,
                draft.focus == McpDraftField::Target && !self.busy,
                self.busy,
                theme,
                Some(field_click(
                    &on_action,
                    ExtensionsInteraction::McpFocusField(McpDraftField::Target),
                )),
            )
        } else {
            text_field(
                "Server URL",
                &draft.url,
                target_cursor,
                target_anchor,
                "https://example.com/mcp",
                false,
                draft.focus == McpDraftField::Target && !self.busy,
                self.busy,
                theme,
                Some(field_click(
                    &on_action,
                    ExtensionsInteraction::McpFocusField(McpDraftField::Target),
                )),
            )
        };
        let (env_cursor, env_anchor) = selection(McpDraftField::Env);
        let env_field = text_field(
            if stdio { "Environment" } else { "Headers" },
            &draft.env,
            env_cursor,
            env_anchor,
            "KEY=VALUE, KEY2=VALUE2",
            false,
            draft.focus == McpDraftField::Env && !self.busy,
            self.busy,
            theme,
            Some(field_click(
                &on_action,
                ExtensionsInteraction::McpFocusField(McpDraftField::Env),
            )),
        );

        div()
            .w_full()
            .min_w_0()
            .p(theme.space(16.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(theme.mockup_body)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .flex()
            .flex_col()
            .gap(theme.space(12.0))
            .child(
                div()
                    .text_size(theme.font(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_end()
                    .gap(theme.space(20.0))
                    .child(transport_group)
                    .child(scope_group),
            )
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(scope_caption),
            )
            .child(name_field)
            .child(target_field)
            .child(env_field)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(primary_button(
                        theme,
                        motion,
                        "Save Server",
                        "mcp_save_server",
                        !self.busy && !draft.name.trim().is_empty(),
                        ExtensionsInteraction::McpSubmit,
                        on_action.clone(),
                    ))
                    .child(secondary_button(
                        theme,
                        motion,
                        "Cancel",
                        "mcp_cancel_edit",
                        !self.busy,
                        ExtensionsInteraction::McpCancel,
                        on_action.clone(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(if stdio {
                                "Saved to config.yaml and registered on the live runtime."
                            } else {
                                "URL userinfo is rejected; pass auth through headers."
                            }),
                    ),
            )
    }

    fn render_mcp_row(
        &self,
        server: &McpServerSummary,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Stateful<Div> {
        let id = server.id.clone();
        let confirming = self.confirm_mcp_remove.as_deref() == Some(server.id.as_str());
        let editing = self
            .mcp_draft
            .as_ref()
            .and_then(|draft| draft.editing.as_deref())
            == Some(server.id.as_str());
        let target = if server.transport == "http" {
            server.url.clone()
        } else {
            join_command_line(&server.command)
        };
        let transport = if server.transport == "http" { "HTTP" } else { "Stdio" };
        let scope = mcp_scope_label(&server.scope);
        let mut row = div()
            .id(SharedString::from(format!(
                "mcp_server_row_{}",
                safe_id(&server.id)
            )))
            .debug_selector(|| format!("mcp_server_row_{}", safe_id(&server.id)))
            .w_full()
            .min_w_0()
            .p(theme.space(12.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(if editing {
                theme.mockup_hover
            } else {
                theme.mockup_body
            })
            .border_1()
            .border_color(if editing {
                theme.mockup_accent_border
            } else {
                theme.mockup_border
            })
            .flex()
            .flex_col()
            .gap(theme.space(8.0))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(10.0))
                    .child(render_logo_badge(
                        theme,
                        None,
                        Some(infer_logo_slug(&server.id, &server.id, "mcp")),
                        &server.id,
                        "mcp",
                        32.0,
                        true,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space(2.0))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(theme.space(6.0))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(theme.font(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.mockup_text_bright)
                                            .child(server.id.clone()),
                                    )
                                    .child(mcp_chip(theme, transport, theme.accent_blue()))
                                    .child(mcp_chip(theme, &scope, theme.mockup_text_muted)),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_dim)
                                    .child(target),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(theme.font(11.0))
                            .text_color(if server.error.is_some() {
                                theme.rose_fg
                            } else if server.registered {
                                theme.sage_fg()
                            } else {
                                theme.mockup_text_dim
                            })
                            .child(if server.error.is_some() {
                                "Failed to register".to_string()
                            } else if server.registered {
                                format!("Live · {} tool(s)", server.tool_count)
                            } else {
                                "Not registered".to_string()
                            }),
                    ),
            );

        if !server.tools.is_empty() {
            let mut names = server.tools.iter().take(4).cloned().collect::<Vec<_>>().join(" · ");
            if server.tools.len() > 4 {
                names.push_str(&format!(" +{}", server.tools.len() - 4));
            }
            row = row.child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_muted)
                    .child(names),
            );
        }
        if let Some(error) = server.error.clone() {
            row = row.child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(theme.font(11.0))
                    .text_color(theme.rose_fg)
                    .child(error),
            );
        }

        if confirming {
            row = row.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme.font(11.0))
                            .text_color(theme.rose_fg)
                            .child("Remove this server from config and unregister its tools?"),
                    )
                    .child(danger_button(
                        theme,
                        motion,
                        "Remove",
                        "mcp_confirm_remove",
                        !self.busy,
                        ExtensionsInteraction::McpConfirmRemove(id.clone()),
                        on_action.clone(),
                    ))
                    .child(secondary_button(
                        theme,
                        motion,
                        "Cancel",
                        "mcp_cancel_remove",
                        !self.busy,
                        ExtensionsInteraction::McpCancelRemove,
                        on_action.clone(),
                    )),
            );
        } else {
            row = row.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(8.0))
                    .child(div().flex_1())
                    .child(secondary_button(
                        theme,
                        motion,
                        "Edit",
                        "mcp_edit_server",
                        !self.busy && !self.editing_mcp_server(),
                        ExtensionsInteraction::McpEdit(id.clone()),
                        on_action.clone(),
                    ))
                    .child(danger_button(
                        theme,
                        motion,
                        "Remove",
                        "mcp_remove_server",
                        !self.busy && !self.editing_mcp_server(),
                        ExtensionsInteraction::McpRemove(id.clone()),
                        on_action.clone(),
                    )),
            );
        }
        row
    }

    fn render_tool_card(
        &self,
        tool: &ToolDefinition,
        _highlighted: bool,
        theme: &HermesTheme,
    ) -> Stateful<Div> {
        let is_mcp = is_mcp_tool(&tool.name);
        let slug = infer_logo_slug(&tool.name, &tool.name, &tool.description);
        div()
            .id(SharedString::from(format!(
                "runtime_tool_card_{}",
                safe_id(&tool.name)
            )))
            .debug_selector(|| format!("runtime_tool_card_{}", safe_id(&tool.name)))
            .flex_1()
            .min_w_0()
            .p(theme.space(10.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .hover(|style| style.bg(theme.mockup_row_hover))
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(12.0))
            .child(render_logo_badge(
                theme,
                None,
                Some(slug),
                &tool.name,
                if is_mcp { "mcp" } else { "terminal" },
                40.0,
                true,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .gap(theme.space(2.0))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(theme.space(5.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(theme.font(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .truncate()
                                    .child(tool.name.clone()),
                            )
                            .when(!is_mcp, |row| row.child(verified_seal(theme))),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(theme.font(11.5))
                            .line_height(px(16.0))
                            .text_color(theme.mockup_text_muted)
                            .line_clamp(1)
                            .child(if tool.description.trim().is_empty() {
                                "Registered Harness runtime tool.".to_string()
                            } else {
                                tool.description.clone()
                            }),
                    ),
            )
            .child(
                div()
                    .size(px(28.0))
                    .flex_none()
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg("check", 14.0).text_color(theme.accent_blue())),
            )
    }

    fn render_card(
        &self,
        extension: &ExtensionSummary,
        selected: bool,
        highlighted: bool,
        theme: &HermesTheme,
        on_action: ExtensionsHandler,
    ) -> Stateful<Div> {
        let action = lifecycle_action(extension);
        let select_id = extension.id.clone();
        div()
            .id(SharedString::from(format!(
                "extension_card_{}",
                safe_id(&extension.id)
            )))
            .flex_1()
            .min_w_0()
            .min_h(px(148.0))
            .p(theme.space(16.0))
            .rounded(px(crate::theme::RadiusTokens::ROW))
            .bg(if highlighted {
                theme.mockup_hover
            } else {
                theme.mockup_body
            })
            .border_1()
            .border_color(if highlighted {
                theme.mockup_accent_border
            } else {
                theme.mockup_border
            })
            .flex()
            .flex_col()
            .gap(theme.space(11.0))
            .cursor_pointer()
            .on_click({
                let on_action = on_action.clone();
                move |event, window, cx| {
                    on_action(
                        ExtensionsInteraction::Select(select_id.clone()),
                        event,
                        window,
                        cx,
                    )
                }
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(11.0))
                    .child(extension_avatar(theme, extension))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space(3.0))
                            .child(
                                div()
                                    .text_size(theme.font(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .truncate()
                                    .child(extension.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_dim)
                                    .truncate()
                                    .child(format!(
                                        "{} · v{}",
                                        if extension.author.is_empty() {
                                            "Local extension"
                                        } else {
                                            &extension.author
                                        },
                                        extension.version
                                    )),
                            ),
                    )
                    .child(if extension.enabled {
                        div()
                            .id(SharedString::from(format!(
                                "extension_active_{}",
                                safe_id(&extension.id)
                            )))
                            .size(px(25.0))
                            .rounded(px(crate::theme::RadiusTokens::PANEL))
                            .bg(theme.sage_bg())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_svg("check", 14.0).text_color(theme.sage_fg()))
                    } else {
                        div()
                            .id(SharedString::from(format!(
                                "extension_toggle_{}",
                                safe_id(&extension.id)
                            )))
                            .size(px(25.0))
                            .rounded(px(crate::theme::RadiusTokens::CONTROL))
                            .bg(theme.mockup_chip)
                            .border_1()
                            .border_color(theme.mockup_border_strong)
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!self.busy, |view| {
                                view.cursor_pointer().opacity(1.0).on_click({
                                    let on_action = on_action.clone();
                                    let action = action.clone();
                                    move |event, window, cx| {
                                        cx.stop_propagation();
                                        on_action(action.clone(), event, window, cx);
                                    }
                                })
                            })
                            .when(self.busy, |view| view.opacity(0.45))
                            .child(icon_svg("plus", 14.0).text_color(theme.mockup_text_muted))
                    }),
            )
            .child(
                div()
                    .h(px(34.0))
                    .overflow_hidden()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child(extension.description.clone()),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(7.0))
                    .child(status_chip(theme, &extension.status))
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(theme.mockup_text_dim)
                            .child(format!(
                                "{} skills · {} connectors",
                                extension.skill_count, extension.server_count
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(theme.font(11.0))
                            .text_color(if selected {
                                theme.accent_blue()
                            } else {
                                theme.mockup_text_dim
                            })
                            .child(if selected { "Selected" } else { "Details" }),
                    ),
            )
    }

    fn render_detail(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        if self.detail_loading {
            return div()
                .min_h(px(330.0))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.mockup_text_muted)
                .child("Loading extension details…");
        }
        let Some(detail) = &self.detail else {
            return div()
                .min_h(px(260.0))
                .flex()
                .items_center()
                .justify_center()
                .child("Extension details are unavailable.");
        };
        let summary = &detail.summary;
        let id = summary.id.clone();
        let primary_action = if summary.enabled {
            secondary_button(
                theme,
                motion,
                "Disable",
                "extensions_disable",
                !self.busy,
                ExtensionsInteraction::Disable(id.clone()),
                on_action.clone(),
            )
        } else if summary.status == "candidate" {
            primary_button(
                theme,
                motion,
                "Approve & Enable",
                "extensions_approve",
                !self.busy,
                ExtensionsInteraction::ApproveAndEnable(id.clone()),
                on_action.clone(),
            )
        } else {
            primary_button(
                theme,
                motion,
                "Enable",
                "extensions_enable",
                !self.busy,
                ExtensionsInteraction::Enable(id.clone()),
                on_action.clone(),
            )
        };
        let mut content = div()
            .px(theme.space(28.0))
            .py(theme.space(22.0))
            .flex()
            .flex_col()
            .gap(theme.space(18.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(theme.space(16.0))
                    .child(extension_avatar(theme, summary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space(6.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(theme.space(9.0))
                                    .child(
                                        div()
                                            .text_size(theme.font(20.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.mockup_text_bright)
                                            .child(summary.name.clone()),
                                    )
                                    .child(status_chip(theme, &summary.status)),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(12.5))
                                    .text_color(theme.mockup_text_muted)
                                    .child(summary.description.clone()),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(11.0))
                                    .font_family(theme.font_mono()[0].clone())
                                    .text_color(theme.mockup_text_dim)
                                    .child(format!(
                                        "{} · v{} · {}",
                                        summary.id, summary.version, summary.manifest_sha256
                                    )),
                            ),
                    )
                    .child(secondary_button(
                        theme,
                        motion,
                        "Back",
                        "extensions_back",
                        true,
                        ExtensionsInteraction::Back,
                        on_action.clone(),
                    )),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(10.0))
                    .child(primary_action)
                    .when(
                        self.confirm_uninstall.as_deref() != Some(summary.id.as_str()),
                        |row| {
                            row.child(danger_button(
                                theme,
                                motion,
                                "Uninstall",
                                "extensions_uninstall",
                                !self.busy,
                                ExtensionsInteraction::RequestUninstall(id.clone()),
                                on_action.clone(),
                            ))
                        },
                    ),
            );

        if self.confirm_uninstall.as_deref() == Some(summary.id.as_str()) {
            content = content.child(
                div()
                    .p(theme.space(14.0))
                    .rounded(px(crate::theme::RadiusTokens::ROW))
                    .bg(theme.rose_bg)
                    .border_1()
                    .border_color(theme.rose_fg)
                    .flex()
                    .flex_col()
                    .gap(theme.space(10.0))
                    .child(
                        div()
                            .text_size(theme.font(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Uninstall this extension?"),
                    )
                    .child(
                        div()
                            .text_size(theme.font(11.5))
                            .text_color(theme.mockup_text_muted)
                            .child(
                                "Its MCP servers stop, skills are disabled, files are quarantined, and keychain credentials are deleted.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(theme.space(8.0))
                            .child(danger_button(
                                theme,
                                motion,
                                "Confirm Uninstall",
                                "extensions_uninstall_confirm",
                                !self.busy,
                                ExtensionsInteraction::ConfirmUninstall(id),
                                on_action.clone(),
                            ))
                            .child(secondary_button(
                                theme,
                                motion,
                                "Cancel",
                                "extensions_uninstall_cancel",
                                true,
                                ExtensionsInteraction::CancelUninstall,
                                on_action.clone(),
                            )),
                    ),
            );
        }

        content
            .child(info_section(
                theme,
                "Permissions",
                detail.summary.permissions.to_vec(),
            ))
            .child(self.render_inventory(theme, detail, motion, on_action.clone()))
            .child(self.render_themes(theme, detail, motion, on_action))
    }

    fn render_themes(
        &self,
        theme: &HermesTheme,
        detail: &ExtensionDetail,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let mut section = div()
            .flex()
            .flex_col()
            .gap(theme.space(9.0))
            .child(
                div()
                    .text_size(theme.font(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Declarative themes"),
            )
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(
                        "Themes apply only to native GPUI color tokens. No scripts, HTML, or remote styles are executed.",
                    ),
            );
        let themes = detail.manifest.get("themes").and_then(|value| value.as_array());
        let Some(themes) = themes.filter(|themes| !themes.is_empty()) else {
            return section.child(
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child("This extension does not provide themes."),
            );
        };
        if !detail.summary.enabled {
            return section.child(
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child("Approve and enable this extension before applying its themes."),
            );
        }
        const BUTTON_NAMES: [&str; 8] = [
            "extensions_theme_0",
            "extensions_theme_1",
            "extensions_theme_2",
            "extensions_theme_3",
            "extensions_theme_4",
            "extensions_theme_5",
            "extensions_theme_6",
            "extensions_theme_7",
        ];
        for (index, item) in themes.iter().take(BUTTON_NAMES.len()).enumerate() {
            let Some((id, name)) = item
                .get("id")
                .and_then(|value| value.as_str())
                .zip(item.get("name").and_then(|value| value.as_str()))
            else {
                continue;
            };
            section = section.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space(2.0))
                            .child(div().text_size(theme.font(12.0)).child(name.to_string()))
                            .child(
                                div()
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_dim)
                                    .child(
                                        item.get("description")
                                            .and_then(|value| value.as_str())
                                            .unwrap_or_default()
                                            .to_string(),
                                    ),
                            ),
                    )
                    .child(secondary_button(
                        theme,
                        motion,
                        "Apply Theme",
                        BUTTON_NAMES[index],
                        true,
                        ExtensionsInteraction::ApplyTheme {
                            extension_id: detail.summary.id.clone(),
                            theme_id: id.to_string(),
                        },
                        on_action.clone(),
                    )),
            );
        }
        section.child(secondary_button(
            theme,
            motion,
            "Reset to App Theme",
            "extensions_theme_reset",
            true,
            ExtensionsInteraction::ResetTheme,
            on_action,
        ))
    }

    fn render_inventory(
        &self,
        theme: &HermesTheme,
        detail: &ExtensionDetail,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(theme.space(12.0))
            .child(info_section(
                theme,
                "Skills",
                detail
                    .skills
                    .iter()
                    .map(|skill| {
                        format!("{} · {} · {}", skill.name, skill.status, skill.risk_class)
                    })
                    .collect(),
            ))
            .child(info_section(
                theme,
                "MCP connectors",
                detail
                    .servers
                    .iter()
                    .map(|server| {
                        format!(
                            "{} · {} · {}",
                            server.name,
                            server.transport,
                            if server.registered {
                                "registered"
                            } else {
                                "not registered"
                            }
                        )
                    })
                    .collect(),
            ))
            .child(info_section(
                theme,
                "Health",
                vec![format!(
                    "{} · {} MCP server(s)",
                    detail.health.status,
                    detail.health.servers.len()
                )],
            ))
            .child(self.render_secrets(theme, detail, motion, on_action))
    }

    fn render_secrets(
        &self,
        theme: &HermesTheme,
        detail: &ExtensionDetail,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let mut section = div().flex().flex_col().gap(theme.space(9.0))
            .child(div().text_size(theme.font(12.0)).font_weight(FontWeight::SEMIBOLD).child("Credentials"))
            .child(div().text_size(theme.font(11.0)).text_color(theme.mockup_text_dim).child("Stored only in the OS keychain. Values are write-only and cannot be displayed or copied."));
        if detail.secrets.is_empty() {
            return section.child(
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child("This extension does not declare credentials."),
            );
        }
        for secret in &detail.secrets {
            let editing = self.credential_draft.as_ref().is_some_and(|draft| {
                draft.key == secret.key && draft.extension_id == detail.summary.id
            });
            let mut row = div()
                .p(theme.space(12.0))
                .rounded(px(crate::theme::RadiusTokens::ROW))
                .bg(theme.mockup_body)
                .border_1()
                .border_color(theme.mockup_border)
                .flex()
                .flex_col()
                .gap(theme.space(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(theme.space(9.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(theme.space(2.0))
                                .child(
                                    div()
                                        .text_size(theme.font(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(if secret.label.is_empty() {
                                            secret.key.clone()
                                        } else {
                                            secret.label.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(theme.font(11.0))
                                        .text_color(theme.mockup_text_dim)
                                        .child(format!(
                                            "{} · {}",
                                            secret.key,
                                            if secret.required {
                                                "required"
                                            } else {
                                                "optional"
                                            }
                                        )),
                                ),
                        )
                        .child(
                            div()
                                .text_size(theme.font(11.0))
                                .text_color(if secret.configured {
                                    theme.sage_fg()
                                } else {
                                    theme.warning_amber()
                                })
                                .child(if secret.configured {
                                    "Configured"
                                } else {
                                    "Not configured"
                                }),
                        ),
                );
            if editing {
                let draft = self.credential_draft.as_ref().expect("editing credential");
                row = row
                    .child(text_field(
                        "New credential",
                        &draft.value,
                        draft.cursor,
                        draft.anchor,
                        "Enter a new value",
                        true,
                        true,
                        false,
                        theme,
                        None,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(theme.space(8.0))
                            .child(primary_button(
                                theme,
                                motion,
                                "Save Credential",
                                "extensions_credential_save",
                                !draft.value.is_empty() && !self.busy,
                                ExtensionsInteraction::SubmitCredential,
                                on_action.clone(),
                            ))
                            .child(secondary_button(
                                theme,
                                motion,
                                "Cancel",
                                "extensions_credential_cancel",
                                true,
                                ExtensionsInteraction::CancelCredential,
                                on_action.clone(),
                            )),
                    );
            } else {
                row = row.child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(theme.space(8.0))
                        .child(secondary_button(
                            theme,
                            motion,
                            "Set Credential",
                            "extensions_credential_set",
                            !self.busy,
                            ExtensionsInteraction::BeginCredential {
                                extension_id: detail.summary.id.clone(),
                                key: secret.key.clone(),
                            },
                            on_action.clone(),
                        ))
                        .when(secret.configured, |row| {
                            row.child(danger_button(
                                theme,
                                motion,
                                "Delete",
                                "extensions_credential_delete",
                                !self.busy,
                                ExtensionsInteraction::DeleteCredential {
                                    extension_id: detail.summary.id.clone(),
                                    key: secret.key.clone(),
                                },
                                on_action.clone(),
                            ))
                        }),
                );
            }
            section = section.child(row);
        }
        section
    }

    fn render_feedback(&self, theme: &HermesTheme) -> Div {
        if self.error.is_none() && self.status.is_none() {
            return div();
        }
        div()
            .px(theme.space(28.0))
            .py(theme.space(10.0))
            .border_t_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(theme.space(4.0))
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .text_size(theme.font(11.5))
                        .text_color(theme.rose_fg)
                        .child(error),
                )
            })
            .when_some(self.status.clone(), |view, status| {
                view.child(
                    div()
                        .text_size(theme.font(11.5))
                        .text_color(theme.accent_blue())
                        .child(status),
                )
            })
    }
}

fn lifecycle_action(extension: &ExtensionSummary) -> ExtensionsInteraction {
    let id = extension.id.clone();
    if extension.enabled {
        ExtensionsInteraction::Disable(id)
    } else if extension.status == "candidate" {
        ExtensionsInteraction::ApproveAndEnable(id)
    } else {
        ExtensionsInteraction::Enable(id)
    }
}

fn safe_id(value: &str) -> String {
    value
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '_' })
        .collect()
}

fn infer_logo_slug(id: &str, name: &str, category: &str) -> &'static str {
    let text = format!("{id} {name} {category}").to_ascii_lowercase();
    if text.contains("github") {
        "github"
    } else if text.contains("claude") {
        "claude"
    } else if text.contains("anthropic") {
        "anthropic"
    } else if text.contains("codex") || text.contains("openai") || text.contains("chatgpt") {
        "openai"
    } else if text.contains("gemini") {
        "gemini"
    } else if text.contains("cursor") {
        "cursor"
    } else if text.contains("raycast") {
        "raycast"
    } else if text.contains("xlsx")
        || text.contains("excel")
        || text.contains("spreadsheet")
        || text.contains("sheets")
    {
        "excel"
    } else if text.contains("pdf") || text.contains("acrobat") {
        "pdf"
    } else if text.contains("obsidian") || text.contains("note-taking") {
        "obsidian"
    } else if text.contains("drive") || text.contains("gdrive") {
        "googledrive"
    } else if text.contains("gmail") || text.contains("email") {
        "gmail"
    } else if text.contains("calendar") || text.contains("gcal") {
        "googlecalendar"
    } else if text.contains("youtube") {
        "youtube"
    } else if text.contains("spotify") {
        "spotify"
    } else if text.contains("smart-home") || text.contains("homeassistant") || text.contains("home-assistant") {
        "homeassistant"
    } else if text.contains("python") || text.contains("pytest") {
        "python"
    } else if text.contains("rust") || text.contains("cargo") {
        "rust"
    } else if text.contains("gitlab") {
        "gitlab"
    } else if text.contains("linear") {
        "linear"
    } else if text.contains("jira") || text.contains("atlassian") {
        "jira"
    } else if text.contains("slack") {
        "slack"
    } else if text.contains("discord") {
        "discord"
    } else if text.contains("telegram") {
        "telegram"
    } else if text.contains("notion") {
        "notion"
    } else if text.contains("figma") {
        "figma"
    } else if text.contains("blender") {
        "blender"
    } else if text.contains("postgres") {
        "postgres"
    } else if text.contains("sqlite") {
        "sqlite"
    } else if text.contains("redis") {
        "redis"
    } else if text.contains("supabase") {
        "supabase"
    } else if text.contains("playwright") {
        "playwright"
    } else if text.contains("sentry") {
        "sentry"
    } else if text.contains("docker") {
        "docker"
    } else if text.contains("kubernetes") || text.contains("k8s") {
        "kubernetes"
    } else if text.contains("cloudflare") {
        "cloudflare"
    } else if text.contains("vercel") {
        "vercel"
    } else if text.contains("aws") {
        "aws"
    } else if text.contains("stripe") {
        "stripe"
    } else if text.contains("context7") {
        "context7"
    } else if text.contains("huggingface") {
        "huggingface"
    } else if text.contains("bash") || text.contains("shell") || text.contains("terminal") {
        "terminal"
    } else if text.contains("browser") || text.contains("web") || text.contains("fetch") {
        "browser"
    } else if text.contains("filesystem") || text.contains("file-system") {
        "filesystem"
    } else if text.contains("memory") || text.contains("knowledge-graph") {
        "memory"
    } else if text.contains("file") || text.contains("glob") || text.contains("grep") || text.contains("read") || text.contains("write") {
        "files"
    } else if text.contains("test") || text.contains("debug") || text.contains("tdd") {
        "testing"
    } else if text.contains("design") || text.contains("ui") || text.contains("frontend") {
        "design"
    } else if text.contains("database") || text.contains("sql") || text.contains("data") {
        "database"
    } else if text.contains("apple")
        || text.contains("mac")
        || text.contains("swift")
        || text.contains("findmy")
        || text.contains("airtag")
        || text.contains("icloud")
    {
        "apple"
    } else if text.contains("doc") || text.contains("note") || text.contains("research") {
        "docs"
    } else if text.contains("messag") || text.contains("email") || text.contains("chat") {
        "messaging"
    } else if text.contains("media") || text.contains("creative") || text.contains("video") {
        "media"
    } else if text.contains("security") || text.contains("audit") {
        "security"
    } else if text.contains("mcp") {
        "mcp"
    } else if text.contains("hex") {
        "hex"
    } else {
        "skill"
    }
}

fn fallback_icon_for_slug(slug: &str) -> &'static str {
    match slug {
        "github" | "gitlab" => "git-branch",
        "terminal" => "terminal",
        "browser" | "playwright" => "browser",
        "files" => "files",
        "design" | "figma" | "blender" => "design",
        "messaging" | "slack" | "discord" | "telegram" => "chat",
        "docs" | "notion" | "context7" => "notebooks",
        "testing" | "sentry" | "security" => "bolt",
        _ => "extensions",
    }
}

pub(crate) fn render_logo_badge(
    theme: &HermesTheme,
    icon_path: Option<&str>,
    icon_slug: Option<&str>,
    id: &str,
    category: &str,
    size: f32,
    framed: bool,
) -> Div {
    let slug = icon_slug
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| infer_logo_slug(id, id, category));
    let fallback_icon = fallback_icon_for_slug(slug);
    let accent = theme.accent_blue();
    let asset_path = format!("extension-logos/{slug}.svg");
    let valid_local_path = icon_path
        .map(str::trim)
        .filter(|p| !p.is_empty() && std::path::Path::new(p).is_file());
    let source: ImageSource = match valid_local_path {
        Some(path) => ImageSource::from(PathBuf::from(path)),
        None => ImageSource::from(asset_path.clone()),
    };
    let img_size = if framed && valid_local_path.is_none() {
        (size * 0.58).round()
    } else {
        size
    };
    let fallback_bg = theme.accent_tint_subtle();
    let image = img(source)
        .size(px(img_size))
        .rounded(px(if framed && valid_local_path.is_none() {
            4.0
        } else {
            (size * 0.24).max(3.0)
        }))
        .object_fit(ObjectFit::Contain)
        .with_fallback(move || {
            div()
                .size(px(size))
                .rounded(px((size * 0.24).max(3.0)))
                .bg(fallback_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(fallback_icon, size * 0.54).text_color(accent))
                .into_any_element()
        });

    let copy_path: PathBuf = match valid_local_path {
        Some(path) => PathBuf::from(path),
        None => PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join(&asset_path),
    };
    let mut box_div = div()
        .size(px(size))
        .flex_none()
        .rounded(px((size * 0.24).max(3.0)))
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .on_mouse_down(MouseButton::Right, move |_, _, cx| {
            crate::ui::copy_image_file_to_clipboard(&copy_path, cx);
        })
        .child(image);
    if framed {
        box_div = box_div
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border);
    }
    box_div
}

fn floating_hero_tile(
    theme: &HermesTheme,
    slug: &str,
    size: f32,
    _angle_deg: f32,
    opacity: f32,
) -> Div {
    div()
        .size(px(size))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(theme.mockup_surface)
        .border_1()
        .border_color(theme.mockup_border_strong)
        .opacity(opacity)
        .flex()
        .items_center()
        .justify_center()
        .child(render_logo_badge(
            theme,
            None,
            Some(slug),
            slug,
            slug,
            size - 8.0,
            false,
        ))
}

fn verified_seal(theme: &HermesTheme) -> Div {
    div()
        .size(px(14.0))
        .flex_none()
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(theme.accent_tint_soft())
        .flex()
        .items_center()
        .justify_center()
        .child(icon_svg("check", 12.0).text_color(theme.accent_blue()))
}

fn extension_avatar(theme: &HermesTheme, extension: &ExtensionSummary) -> Div {
    let slug = extension
        .icon_slug
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| infer_logo_slug(&extension.id, &extension.name, &extension.category));
    render_logo_badge(
        theme,
        extension.icon_path.as_deref(),
        Some(slug),
        &extension.id,
        &extension.category,
        40.0,
        true,
    )
}

fn is_mcp_tool(name: &str) -> bool {
    name.starts_with("mcp_") || name.contains("__") || name.contains(':')
}

fn mcp_chip(theme: &HermesTheme, label: &str, color: Rgba) -> Div {
    div()
        .px(theme.space(7.0))
        .py(theme.space(2.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(theme.subtle_surface_tint())
        .text_size(theme.font(11.0))
        .text_color(color)
        .child(label.to_string())
}

fn mcp_scope_label(scope: &str) -> String {
    match scope {
        "global" => "Global".to_string(),
        "project" => "Project".to_string(),
        "both" => "Global + Project".to_string(),
        other => other.to_string(),
    }
}

fn field_click(on_action: &ExtensionsHandler, action: ExtensionsInteraction) -> ModalClickHandler {
    let on_action = on_action.clone();
    std::rc::Rc::new(move |event, window, cx| on_action(action.clone(), event, window, cx))
}

fn mcp_segmented<F>(
    theme: &HermesTheme,
    label: &'static str,
    options: &[(&'static str, &'static str)],
    selected: &str,
    enabled: bool,
    id_prefix: &'static str,
    action_of: F,
    on_action: &ExtensionsHandler,
) -> Div
where
    F: Fn(&str) -> ExtensionsInteraction + Clone + 'static,
{
    let chips = options
        .iter()
        .map(|(value, option_label)| {
            let value = *value;
            let option_label = *option_label;
            let active = value == selected;
            let action_of = action_of.clone();
            let on_action = on_action.clone();
            div()
                .id(SharedString::from(format!("{id_prefix}_{value}")))
                .debug_selector(move || format!("{id_prefix}_{value}"))
                .h(px(30.0))
                .px(theme.space(12.0))
                .rounded(px(crate::theme::RadiusTokens::ROW))
                .bg(if active {
                    theme.mockup_seg_active
                } else {
                    theme.mockup_chip
                })
                .border_1()
                .border_color(if active {
                    theme.accent_blue()
                } else {
                    theme.mockup_border
                })
                .flex()
                .items_center()
                .justify_center()
                .text_size(theme.font(11.5))
                .text_color(if active {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text
                })
                .when(enabled, |chip| {
                    chip.cursor_pointer()
                        .hover(|style| style.bg(theme.mockup_pill_hover))
                        .on_click(move |event, window, cx| {
                            on_action(action_of(value), event, window, cx)
                        })
                })
                .when(!enabled, |chip| chip.opacity(0.5))
                .child(option_label)
        })
        .collect::<Vec<_>>();
    div()
        .flex()
        .flex_col()
        .gap(theme.space(5.0))
        .child(
            div()
                .text_size(theme.font(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.mockup_text_muted)
                .child(label),
        )
        .child(div().flex().flex_row().gap(theme.space(6.0)).children(chips))
}

fn status_chip(theme: &HermesTheme, status: &str) -> Div {
    let (label, color) = match status {
        "active" => ("Active", theme.sage_fg()),
        "candidate" => ("Needs approval", theme.warning_amber()),
        "quarantined" => ("Quarantined", theme.rose_fg()),
        "disabled" => ("Disabled", theme.mockup_text_dim),
        "pinned" => ("Pinned", theme.accent_blue()),
        _ => (status, theme.mockup_text_dim),
    };
    div()
        .px(theme.space(7.0))
        .py(theme.space(3.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(theme.subtle_surface_tint())
        .text_size(theme.font(11.0))
        .text_color(color)
        .child(label.to_string())
}

fn info_section(theme: &HermesTheme, title: &str, items: Vec<String>) -> Div {
    div()
        .p(theme.space(14.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(theme.mockup_body)
        .border_1()
        .border_color(theme.mockup_border)
        .flex()
        .flex_col()
        .gap(theme.space(8.0))
        .child(
            div()
                .text_size(theme.font(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_string()),
        )
        .when(items.is_empty(), |view| {
            view.child(
                div()
                    .text_size(theme.font(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child("None"),
            )
        })
        .children(items.into_iter().map(|item| {
            div()
                .text_size(theme.font(11.5))
                .text_color(theme.mockup_text_muted)
                .child(item)
        }))
}

fn with_button_feedback(button: Stateful<Div>, name: &'static str, motion: Option<ModalMotion<'_>>) -> Stateful<Div> {
    if let Some(motion) = motion {
        modal_press(button, name, motion)
    } else {
        button
    }
}

fn icon_button(
    theme: &HermesTheme,
    motion: Option<ModalMotion<'_>>,
    icon: &'static str,
    name: &'static str,
    enabled: bool,
    action: ExtensionsInteraction,
    on_action: ExtensionsHandler,
) -> Stateful<Div> {
    let button = div()
        .id(SharedString::from(name))
        .size(px(30.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(theme.mockup_chip)
        .border_1()
        .border_color(theme.mockup_border)
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |view| {
            view.cursor_pointer()
                .hover(|style| style.bg(theme.mockup_pill_hover))
                .on_click(move |event, window, cx| on_action(action.clone(), event, window, cx))
        })
        .when(!enabled, |view| view.opacity(0.45))
        .child(icon_svg(icon, 14.0).text_color(theme.mockup_text_muted));
    with_button_feedback(button, name, motion)
}

fn primary_button(
    theme: &HermesTheme,
    motion: Option<ModalMotion<'_>>,
    label: &'static str,
    name: &'static str,
    enabled: bool,
    action: ExtensionsInteraction,
    on_action: ExtensionsHandler,
) -> Stateful<Div> {
    let button = div()
        .id(SharedString::from(name))
        .debug_selector(|| name.to_string())
        .h(px(34.0))
        .px(theme.space(14.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(theme.accent_blue())
        .flex()
        .items_center()
        .justify_center()
        .text_size(theme.font(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.accent_contrast_fg())
        .when(enabled, |view| {
            view.cursor_pointer()
                .hover(|style| style.opacity(0.90))
                .on_click(move |event, window, cx| on_action(action.clone(), event, window, cx))
        })
        .when(!enabled, |view| view.opacity(0.45))
        .child(label);
    with_button_feedback(button, name, motion)
}

fn secondary_button(
    theme: &HermesTheme,
    motion: Option<ModalMotion<'_>>,
    label: &'static str,
    name: &'static str,
    enabled: bool,
    action: ExtensionsInteraction,
    on_action: ExtensionsHandler,
) -> Stateful<Div> {
    let button = div()
        .id(SharedString::from(name))
        .debug_selector(|| name.to_string())
        .h(px(34.0))
        .px(theme.space(12.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(theme.mockup_chip)
        .border_1()
        .border_color(theme.mockup_border_strong)
        .flex()
        .items_center()
        .justify_center()
        .text_size(theme.font(11.5))
        .text_color(theme.mockup_text)
        .when(enabled, |view| {
            view.cursor_pointer()
                .hover(|style| style.bg(theme.mockup_pill_hover))
                .on_click(move |event, window, cx| on_action(action.clone(), event, window, cx))
        })
        .when(!enabled, |view| view.opacity(0.45))
        .child(label);
    with_button_feedback(button, name, motion)
}

fn danger_button(
    theme: &HermesTheme,
    motion: Option<ModalMotion<'_>>,
    label: &'static str,
    name: &'static str,
    enabled: bool,
    action: ExtensionsInteraction,
    on_action: ExtensionsHandler,
) -> Stateful<Div> {
    let button = div()
        .id(SharedString::from(name))
        .debug_selector(|| name.to_string())
        .h(px(34.0))
        .px(theme.space(12.0))
        .rounded(px(crate::theme::RadiusTokens::ROW))
        .bg(theme.rose_bg)
        .border_1()
        .border_color(theme.rose_fg)
        .flex()
        .items_center()
        .justify_center()
        .text_size(theme.font(11.5))
        .text_color(theme.rose_fg)
        .when(enabled, |view| {
            view.cursor_pointer()
                .hover(|style| style.opacity(0.90))
                .on_click(move |event, window, cx| on_action(action.clone(), event, window, cx))
        })
        .when(!enabled, |view| view.opacity(0.45))
        .child(label);
    with_button_feedback(button, name, motion)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn summary(id: &str, name: &str, category: &str) -> ExtensionSummary {
        ExtensionSummary {
            id: id.to_string(),
            name: name.to_string(),
            description: "Test extension".to_string(),
            version: "1.0.0".to_string(),
            category: category.to_string(),
            author: "HEX".to_string(),
            homepage: String::new(),
            license: "MIT".to_string(),
            permissions: vec!["mcp".to_string()],
            enabled: false,
            status: "candidate".to_string(),
            source_kind: "local".to_string(),
            source_ref: "/tmp/test".to_string(),
            manifest_sha256: "sha256:test".to_string(),
            skill_count: 1,
            server_count: 1,
            secret_count: 1,
            installed_at: "2026-11-29T00:00:00Z".to_string(),
            updated_at: "2026-11-29T00:00:00Z".to_string(),
            icon_url: None,
            icon_path: None,
            icon_slug: None,
            verified: false,
        }
    }

    #[test]
    fn filters_search_tabs_and_categories() {
        let mut modal = ExtensionsModal::new();
        modal.extensions = vec![
            summary("com.test.skills", "Writing Skills", "Productivity"),
            summary("com.test.mcp", "Database MCP", "Database & Analytics"),
        ];
        modal.query = "writing".to_string();
        assert_eq!(modal.filtered_extensions().len(), 1);
        modal.query.clear();
        modal.category = "Databases".to_string();
        assert_eq!(modal.filtered_extensions()[0].id, "com.test.mcp");
        modal.category = "New & noteworthy".to_string();
        modal.active_tab = ExtensionsTab::Connectors;
        assert_eq!(modal.filtered_extensions().len(), 2);
    }

    fn marketplace_entry(id: &str, installable: bool) -> MarketplaceEntry {
        MarketplaceEntry {
            id: id.to_string(),
            name: "Remote Weather".to_string(),
            description: "Remote HTTPS MCP connector".to_string(),
            version: "1.2.3".to_string(),
            author: "Example".to_string(),
            homepage: String::new(),
            category: "Tools & Automation".to_string(),
            permissions: vec!["mcp:http".to_string()],
            source: hex_protocol::models::ExtensionSource {
                kind: "mcp-registry".to_string(),
                registry_url: Some("https://registry.modelcontextprotocol.io".to_string()),
                server_name: Some("io.example/weather".to_string()),
                version: Some("1.2.3".to_string()),
                ..Default::default()
            },
            installable,
            unavailable_reason: (!installable)
                .then(|| "Package execution is not enabled.".to_string()),
            updated_at: None,
            icon_url: None,
            icon_path: None,
            icon_slug: None,
            verified: true,
            featured: true,
            section: Some("Featured".to_string()),
        }
    }

    #[test]
    fn discover_loads_once_deduplicates_and_never_enables_on_install() {
        let mut modal = ExtensionsModal::new();
        assert!(!modal.show_installed);
        let action =
            modal.handle_interaction(ExtensionsInteraction::SetTab(ExtensionsTab::Extensions));
        assert!(matches!(action, Some(ExtensionsInteraction::Search)));
        assert!(modal.busy);
        let response = ExtensionSearchResponse {
            entries: vec![marketplace_entry("io.example.weather", true)],
            next_cursor: Some("opaque".to_string()),
            sources: Vec::new(),
            revision: "rev-1".to_string(),
        };
        modal.apply_search(response.clone(), false);
        modal.apply_search(response, true);
        assert_eq!(modal.marketplace.len(), 1);
        assert_eq!(modal.filtered_marketplace().len(), 1);
        assert!(matches!(
            modal.handle_key("enter"),
            Some(ExtensionsInteraction::InstallMarketplace(id)) if id == "io.example.weather"
        ));
        assert!(!modal
            .extensions
            .iter()
            .any(|extension| extension.id == "io.example.weather"));
        modal.marketplace[0].installable = false;
        assert!(modal.handle_key("enter").is_none());
    }

    #[test]
    fn credential_draft_is_masked_and_not_copyable() {
        let mut modal = ExtensionsModal::new();
        modal.handle_interaction(ExtensionsInteraction::BeginCredential {
            extension_id: "com.test".to_string(),
            key: "api_key".to_string(),
        });
        modal.push_char("super-secret-value");
        assert!(modal.editing_credential());
        assert_eq!(modal.selected_text(), None);
        let debug = format!("{modal:?}");
        assert!(!debug.contains("super-secret-value"));
        let action = modal
            .handle_key("enter")
            .and_then(|action| modal.handle_interaction(action))
            .expect("save action");
        let ExtensionsInteraction::SaveCredential { credential, .. } = action else {
            panic!("wrong action");
        };
        assert_eq!(credential.as_str(), "super-secret-value");
        assert!(!modal.editing_credential());
    }

    fn mcp_server(id: &str, scope: &str, registered: bool) -> McpServerSummary {
        McpServerSummary {
            id: id.to_string(),
            transport: "stdio".to_string(),
            command: vec!["npx".to_string(), "-y".to_string(), "@scope/pkg".to_string()],
            url: String::new(),
            env: std::collections::BTreeMap::from([(
                "API_KEY".to_string(),
                "secret".to_string(),
            )]),
            cwd: None,
            scope: scope.to_string(),
            registered,
            tool_count: if registered { 2 } else { 0 },
            tools: if registered {
                vec![
                    "local_docs__search".to_string(),
                    "local_docs__read".to_string(),
                ]
            } else {
                Vec::new()
            },
            error: None,
        }
    }

    fn mcp_listing(servers: Vec<McpServerSummary>) -> McpServersResponse {
        McpServersResponse {
            servers,
            revision: "rev-mcp".to_string(),
            config_path: "/home/u/.hex/config.yaml".to_string(),
            project_config_path: "/work/.hex/config.yaml".to_string(),
            workspace: "/work".to_string(),
        }
    }

    #[test]
    fn mcp_command_line_and_env_round_trip() {
        let parts = split_command_line("npx -y \"@scope/pkg with space\" --flag='a b'");
        assert_eq!(
            parts,
            vec!["npx", "-y", "@scope/pkg with space", "--flag=a b"]
        );
        let joined = join_command_line(&parts);
        assert_eq!(split_command_line(&joined), parts);

        let env = parse_env_pairs("API_KEY=abc, REGION=us-east-1").unwrap();
        assert_eq!(env.get("API_KEY").map(String::as_str), Some("abc"));
        assert_eq!(join_env_pairs(&env), "API_KEY=abc, REGION=us-east-1");
        assert!(parse_env_pairs("NOVALUE").is_err());
        assert!(parse_env_pairs("EMPTY=").is_err());

        // Header names may carry hyphens; values may carry commas when quoted.
        let headers = parse_env_pairs("X-Api-Key=hunter2, ALLOW='a,b'").unwrap();
        assert_eq!(headers.get("X-Api-Key").map(String::as_str), Some("hunter2"));
        assert_eq!(headers.get("ALLOW").map(String::as_str), Some("a,b"));
        assert_eq!(
            join_env_pairs(&headers),
            "ALLOW=\"a,b\", X-Api-Key=hunter2"
        );
        assert!(parse_env_pairs("bad key=1").is_err());
        let quoted = parse_env_pairs("QUOTED=\"a,b\"").unwrap();
        assert_eq!(quoted.get("QUOTED").map(String::as_str), Some("a,b"));
    }

    #[test]
    fn mcp_draft_edits_the_focused_field_and_cycles() {
        let mut modal = ExtensionsModal::new();
        modal.handle_interaction(ExtensionsInteraction::McpAdd);
        assert!(modal.editing_mcp_server());
        assert!(modal.accepts_text_edit());
        modal.push_char("local-docs");
        assert_eq!(modal.mcp_draft.as_ref().unwrap().name, "local-docs");
        modal.handle_key("tab");
        modal.push_char("npx -y docs-server");
        assert_eq!(
            modal.mcp_draft.as_ref().unwrap().command,
            "npx -y docs-server"
        );
        modal.handle_key("shift-tab");
        assert_eq!(modal.mcp_draft.as_ref().unwrap().focus, McpDraftField::Name);
        modal.mcp_draft.as_mut().unwrap().env = "TOKEN=hunter2".to_string();
        let debug = format!("{modal:?}");
        assert!(!debug.contains("hunter2"));
        modal.handle_key("escape");
        assert!(!modal.editing_mcp_server());
    }

    #[test]
    fn mcp_http_draft_rejects_url_userinfo_and_path_at_signs() {
        let mut draft = McpDraft::default();
        draft.transport = "http".to_string();
        draft.name = "remote-docs".to_string();
        draft.url = "https://user:pass@example.com/mcp".to_string();
        let error = draft.validate().expect_err("userinfo must be rejected");
        assert!(error.contains("userinfo"), "{error}");

        // An @ in the path is fine; only the authority is checked.
        draft.url = "https://example.com/@user/mcp".to_string();
        assert!(draft.validate().is_ok());

        draft.url = "https://user@example.com".to_string();
        assert!(draft.validate().is_err());

        // Short host without path/query/fragment must not panic.
        draft.url = "https://mcp.io".to_string();
        assert!(draft.validate().is_ok());

        // Long host without path/query/fragment still checks entire authority.
        draft.url = "https://very-long-subdomain.example.org@evil.test".to_string();
        assert!(draft.validate().is_err());
    }

    #[test]
    fn mcp_command_and_env_round_trip_backslashes_and_quotes() {
        let parts = vec![r"C:\tools\mcp.exe".to_string(), "--flag".to_string()];
        let joined = join_command_line(&parts);
        assert_eq!(split_command_line(&joined), parts);

        let mut env = std::collections::BTreeMap::new();
        env.insert("LABEL".to_string(), "O'Reilly".to_string());
        env.insert("REGION".to_string(), "us-east-1".to_string());
        env.insert("ENDPOINTS".to_string(), "https://a,https://b".to_string());
        env.insert("QUOTED".to_string(), r#"say "hi", ok"#.to_string());
        let joined_env = join_env_pairs(&env);
        assert_eq!(parse_env_pairs(&joined_env).expect("parses"), env);
    }

    #[test]
    fn mcp_save_and_remove_produce_network_actions() {
        let mut modal = ExtensionsModal::new();
        modal.apply_mcp_servers(mcp_listing(vec![mcp_server("local-docs", "global", true)]));
        assert!(modal.mcp_loaded);
        modal.active_tab = ExtensionsTab::Servers;
        assert_eq!(modal.visible_count(), 1);
        assert_eq!(modal.mcp_servers[0].tool_count, 2);

        modal.handle_interaction(ExtensionsInteraction::McpEdit("local-docs".to_string()));
        let draft = modal.mcp_draft.as_ref().unwrap();
        assert_eq!(draft.editing.as_deref(), Some("local-docs"));
        assert_eq!(draft.command, "npx -y @scope/pkg");
        assert_eq!(draft.env, "API_KEY=secret");

        let action = modal
            .handle_key("enter")
            .and_then(|action| modal.handle_interaction(action))
            .expect("save action");
        let ExtensionsInteraction::McpSave(params) = action else {
            panic!("wrong action");
        };
        assert_eq!(params.id, "local-docs");
        assert_eq!(params.previous_id.as_deref(), Some("local-docs"));
        assert_eq!(params.command, vec!["npx", "-y", "@scope/pkg"]);
        assert_eq!(params.env.get("API_KEY").map(String::as_str), Some("secret"));
        assert!(modal.busy);

        modal.finish_mcp_save(mcp_listing(vec![mcp_server("local-docs", "global", true)]));
        assert!(!modal.busy);
        assert!(!modal.editing_mcp_server());
        assert!(modal
            .status
            .as_deref()
            .is_some_and(|status| status.contains("local-docs")));

        modal.handle_interaction(ExtensionsInteraction::McpAdd);
        modal.mcp_draft.as_mut().unwrap().name = "bad name".to_string();
        assert!(modal
            .handle_interaction(ExtensionsInteraction::McpSubmit)
            .is_none());
        assert!(modal
            .error
            .as_deref()
            .is_some_and(|error| error.contains("spaces")));
        assert!(modal.editing_mcp_server());

        modal.handle_interaction(ExtensionsInteraction::McpCancel);
        modal.handle_interaction(ExtensionsInteraction::McpRemove("local-docs".to_string()));
        assert_eq!(modal.confirm_mcp_remove.as_deref(), Some("local-docs"));
        let action = modal
            .handle_interaction(ExtensionsInteraction::McpConfirmRemove(
                "local-docs".to_string(),
            ))
            .expect("remove action");
        assert!(matches!(action, ExtensionsInteraction::McpConfirmRemove(id) if id == "local-docs"));
        assert!(modal.busy);
        modal.finish_mcp_remove("local-docs", mcp_listing(Vec::new()));
        assert!(modal.mcp_servers.is_empty());
        assert_eq!(modal.confirm_mcp_remove, None);
        assert!(modal
            .status
            .as_deref()
            .is_some_and(|status| status.contains("Removed")));
    }

    #[test]
    fn servers_tab_requests_mcp_inventory_once() {
        let mut modal = ExtensionsModal::new();
        assert!(matches!(
            modal.handle_interaction(ExtensionsInteraction::SetTab(ExtensionsTab::Servers)),
            Some(ExtensionsInteraction::Refresh)
        ));
        assert!(modal.busy);
        modal.apply_mcp_servers(McpServersResponse {
            servers: Vec::new(),
            revision: "rev".to_string(),
            config_path: "global.yaml".to_string(),
            project_config_path: String::new(),
            workspace: String::new(),
        });
        // The companion extension refresh clears the busy flag.
        modal.busy = false;
        assert!(modal.mcp_project_config_path.is_empty());
        assert!(modal
            .handle_interaction(ExtensionsInteraction::SetTab(ExtensionsTab::Servers))
            .is_none());
        assert_eq!(modal.active_tab, ExtensionsTab::Servers);
    }

    #[test]
    fn candidate_requires_an_explicit_approval_action() {
        let candidate = summary("com.test", "Test", "Productivity");
        assert!(matches!(
            lifecycle_action(&candidate),
            ExtensionsInteraction::ApproveAndEnable(id) if id == "com.test"
        ));
        let mut modal = ExtensionsModal::new();
        modal.extensions = vec![candidate];
        modal.handle_interaction(ExtensionsInteraction::ToggleInstalled);
        assert!(modal.show_installed);
        assert!(matches!(
            modal.handle_key("enter"),
            Some(ExtensionsInteraction::Select(id)) if id == "com.test"
        ));
        assert!(!modal.extensions[0].enabled);
        assert_eq!(modal.extensions[0].status, "candidate");
    }

    #[test]
    fn filters_runtime_skills_and_tools_with_builtin_priority() {
        let mut modal = ExtensionsModal::new();
        modal.apply_skills(vec![
            SkillListEntry {
                id: "ext:custom-skill".to_string(),
                name: "a-extension-skill".to_string(),
                description: "From custom extension".to_string(),
                status: "active".to_string(),
                risk_class: "R1".to_string(),
                bundle_sha256: None,
                extension_id: Some("com.example.ext".to_string()),
                category: Some("Extensions".to_string()),
                icon_slug: None,
                verified: false,
            },
            SkillListEntry {
                id: "builtin:systematic-debugging".to_string(),
                name: "systematic-debugging".to_string(),
                description: "Built-in debugging skill".to_string(),
                status: "active".to_string(),
                risk_class: "R0".to_string(),
                bundle_sha256: None,
                extension_id: None,
                category: Some("Engineering".to_string()),
                icon_slug: Some("testing".to_string()),
                verified: true,
            },
        ]);
        modal.apply_tools(vec![
            ToolDefinition {
                name: "bash".to_string(),
                description: "Run shell commands".to_string(),
                parameters: serde_json::json!({}),
                risk_class: Some("R2".to_string()),
            },
            ToolDefinition {
                name: "mcp_github__list_issues".to_string(),
                description: "List GitHub issues".to_string(),
                parameters: serde_json::json!({}),
                risk_class: Some("R1".to_string()),
            },
        ]);

        modal.active_tab = ExtensionsTab::Skills;
        assert_eq!(modal.visible_count(), 2);
        let skills = modal.filtered_skills();
        assert_eq!(skills[0].id, "builtin:systematic-debugging");
        assert!(modal.handle_key("enter").is_none());
        modal.selected = 1;
        assert!(matches!(
            modal.handle_key("enter"),
            Some(ExtensionsInteraction::Select(id)) if id == "com.example.ext"
        ));

        modal.active_tab = ExtensionsTab::Connectors;
        assert_eq!(modal.visible_count(), 2);
        modal.query = "bash".to_string();
        let tools = modal.filtered_tools();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].name, "bash");
        assert!(!is_mcp_tool(&tools[0].name));
        assert!(is_mcp_tool("mcp_github__list_issues"));
    }

    #[test]
    fn logo_slug_inference_and_section_toggles_work() {
        assert_eq!(infer_logo_slug("io.github.github", "GitHub", "Version control"), "github");
        assert_eq!(infer_logo_slug("org.postgres", "Postgres", "Databases"), "postgres");
        assert_eq!(infer_logo_slug("unknown.id", "Custom Helper", "Other"), "skill");

        let mut modal = ExtensionsModal::new();
        modal.handle_interaction(ExtensionsInteraction::ToggleSection("Featured".to_string()));
        assert!(modal.expanded_sections.contains("Featured"));
        modal.handle_interaction(ExtensionsInteraction::ToggleSection("Featured".to_string()));
        assert!(!modal.expanded_sections.contains("Featured"));
        modal.handle_interaction(ExtensionsInteraction::SelectMarketplace("io.example.weather".to_string()));
        assert_eq!(modal.selected_marketplace_id.as_deref(), Some("io.example.weather"));
        modal.handle_key("escape");
        assert_eq!(modal.selected_marketplace_id, None);
    }
}
