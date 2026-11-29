//! Native extension discovery and lifecycle manager.

use gpui::prelude::FluentBuilder;
use gpui::*;
use hex_protocol::models::{
    ExtensionDetail, ExtensionDetailResponse, ExtensionSearchResponse, ExtensionSummary,
    ExtensionUpdateItem, ExtensionsListResponse, MarketplaceEntry, SkillListEntry, ToolDefinition,
};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace, delete, input_content, insert_text, move_horizontal, move_to, move_to_edge,
    select_all, selected_range, selected_text, text_field,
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
    Discover,
}

impl ExtensionsTab {
    pub const ALL: [Self; 4] = [
        Self::Extensions,
        Self::Skills,
        Self::Connectors,
        Self::Discover,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Extensions => "Extensions",
            Self::Skills => "Skills",
            Self::Connectors => "Connectors",
            Self::Discover => "Discover",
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
    Back,
    SetTab(ExtensionsTab),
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
    pub runtime_skills: Vec<SkillListEntry>,
    pub runtime_tools: Vec<ToolDefinition>,
    credential_draft: Option<CredentialDraft>,
}

impl Default for ExtensionsModal {
    fn default() -> Self {
        Self {
            extensions: Vec::new(),
            revision: String::new(),
            active_tab: ExtensionsTab::Extensions,
            category: "All".to_string(),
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
            runtime_skills: Vec::new(),
            runtime_tools: Vec::new(),
            credential_draft: None,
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
            && self.runtime_skills == other.runtime_skills
            && self.runtime_tools == other.runtime_tools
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
        match self.active_tab {
            ExtensionsTab::Discover => self.filtered_marketplace().len(),
            ExtensionsTab::Skills if !self.runtime_skills.is_empty() => self.filtered_skills().len(),
            ExtensionsTab::Connectors => {
                self.filtered_extensions().len() + self.filtered_tools().len()
            }
            ExtensionsTab::Extensions | ExtensionsTab::Skills => self.filtered_extensions().len(),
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
        self.searching || self.editing_credential()
    }

    pub fn text_selection(&self) -> Option<(Zeroizing<String>, usize, usize)> {
        if let Some(draft) = &self.credential_draft {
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
        if let Some(draft) = &mut self.credential_draft {
            select_all(&draft.value, &mut draft.cursor, &mut draft.anchor);
            return;
        }
        if self.searching {
            select_all(&self.query, &mut self.cursor, &mut self.anchor);
        }
    }

    pub fn select_text_range(&mut self, range: std::ops::Range<usize>) {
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
                ExtensionsTab::Discover => false,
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
            "All" => true,
            "New & noteworthy" => true,
            "Featured" => extension.category.eq_ignore_ascii_case("featured"),
            "Work Suite" => extension.category.eq_ignore_ascii_case("work suite"),
            "Tools & Automation" => extension
                .category
                .eq_ignore_ascii_case("tools & automation"),
            "Visual Design" => extension.category.eq_ignore_ascii_case("visual design"),
            "Security & Testing" => extension
                .category
                .eq_ignore_ascii_case("security & testing"),
            "Database & Analytics" => extension
                .category
                .eq_ignore_ascii_case("database & analytics"),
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
                self.detail = None;
                self.selected_id = None;
                self.selected = 0;
                self.searching = false;
                self.credential_draft = None;
                if tab == ExtensionsTab::Discover && !self.discovery_loaded {
                    self.busy = true;
                    self.clear_feedback();
                    return Some(ExtensionsInteraction::Search);
                }
                None
            }
            ExtensionsInteraction::SetCategory(category) => {
                self.category = category;
                self.selected = 0;
                None
            }
            ExtensionsInteraction::FocusSearch => {
                self.searching = true;
                None
            }
            ExtensionsInteraction::ClearSearch => {
                self.query.clear();
                self.cursor = 0;
                self.anchor = 0;
                self.selected = 0;
                self.searching = true;
                if self.active_tab == ExtensionsTab::Discover {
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
            if let Some(draft) = self.credential_draft.as_mut() {
                draft.value.clear();
                draft.cursor = 0;
                draft.anchor = 0;
                self.credential_draft = None;
            } else if self.confirm_uninstall.is_some() {
                self.confirm_uninstall = None;
            } else if self.detail.is_some() {
                self.detail = None;
                self.selected_id = None;
            } else if self.searching {
                self.searching = false;
                self.query.clear();
                self.cursor = 0;
                self.anchor = 0;
                self.selected = 0;
            } else {
                return Some(ExtensionsInteraction::Close);
            }
            return None;
        }
        if self.busy {
            return None;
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
                if self.active_tab == ExtensionsTab::Discover {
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
            "left" | "arrowleft" | "right" | "arrowright" if self.detail.is_some() => {
                self.detail = None;
                self.selected_id = None;
                None
            }
            "enter" => {
                if self.active_tab == ExtensionsTab::Discover {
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
        let columns = if viewport_width < 720.0 {
            1
        } else if viewport_width < 1040.0 {
            2
        } else {
            3
        };
        let mut root = div()
            .w_full()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.render_header(theme, motion, on_action.clone(), show_close));

        if self.detail.is_some() || self.detail_loading {
            root = root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .scroll_y("extensions_body_scroll")
                    .child(self.render_detail(theme, motion, on_action)),
            );
        } else {
            root = root
                .child(self.render_tabs(theme, motion, on_action.clone()))
                .child(self.render_toolbar(theme, motion, on_action.clone()));
            let mut body = div().flex_1().min_h_0().scroll_y("extensions_body_scroll");
            match self.active_tab {
                ExtensionsTab::Discover => {
                    body = body
                        .child(self.render_update_inventory(theme, motion, on_action.clone()))
                        .child(self.render_marketplace(theme, motion, columns, on_action));
                }
                ExtensionsTab::Skills if !self.runtime_skills.is_empty() => {
                    body = body.child(self.render_skills_grid(theme, motion, columns, on_action));
                }
                ExtensionsTab::Connectors => {
                    body =
                        body.child(self.render_connectors_view(theme, motion, columns, on_action));
                }
                ExtensionsTab::Extensions | ExtensionsTab::Skills => {
                    body = body
                        .child(self.render_categories(theme, motion, on_action.clone()))
                        .child(self.render_grid(theme, motion, columns, on_action));
                }
            }
            root = root.child(body);
        }
        root.child(self.render_feedback(theme))
    }

    fn render_header(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
        show_close: bool,
    ) -> Div {
        div()
            .px(px(28.0))
            .py(px(16.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .gap(px(16.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .min_w_0()
                    .child(extension_mark(theme, 32.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .child("Extensions"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(theme.mockup_text_muted)
                                    .truncate()
                                    .child("Skills, MCP connectors, and extensions"),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .flex_none()
                    .child(secondary_button(
                        theme,
                        motion,
                        "Add local folder",
                        "extensions_add",
                        !self.busy,
                        ExtensionsInteraction::AddLocal,
                        on_action.clone(),
                    ))
                    .child(icon_button(
                        theme,
                        motion,
                        "refresh",
                        "extensions_refresh",
                        !self.busy,
                        ExtensionsInteraction::Refresh,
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

    fn render_tabs(
        &self,
        theme: &HermesTheme,
        _motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let skills_count = if self.runtime_skills.is_empty() {
            self.extensions
                .iter()
                .filter(|item| item.skill_count > 0)
                .count()
        } else {
            self.runtime_skills.len()
        };
        let connectors_count = self
            .extensions
            .iter()
            .filter(|item| item.server_count > 0)
            .count()
            + self.runtime_tools.len();
        let counts = [
            self.extensions.len(),
            skills_count,
            connectors_count,
            self.marketplace.len(),
        ];
        div()
            .px(px(28.0))
            .h(px(46.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(22.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .children(
                ExtensionsTab::ALL
                    .into_iter()
                    .enumerate()
                    .map(|(index, tab)| {
                        let active = self.active_tab == tab;
                        let tab_id = format!("extensions_tab_{tab:?}");
                        div()
                            .id(SharedString::from(tab_id.clone()))
                            .debug_selector(move || tab_id)
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .border_b_2()
                            .border_color(if active {
                                theme.accent_blue()
                            } else {
                                rgba(0x00000000)
                            })
                            .text_color(if active {
                                theme.mockup_text_bright
                            } else {
                                theme.mockup_text_dim
                            })
                            .cursor_pointer()
                            .on_click({
                                let on_action = on_action.clone();
                                move |event, window, cx| {
                                    on_action(ExtensionsInteraction::SetTab(tab), event, window, cx)
                                }
                            })
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::NORMAL
                                    })
                                    .child(tab.label()),
                            )
                            .child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(6.0))
                                    .bg(theme.mockup_chip)
                                    .text_size(px(10.5))
                                    .text_color(theme.mockup_text_muted)
                                    .child(counts[index].to_string()),
                            )
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child(format!("{} installed", self.extensions.len())),
            )
    }

    fn render_toolbar(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        let (value, cursor, anchor) = self.text_selection_for_search();
        let placeholder = match self.active_tab {
            ExtensionsTab::Discover => "Search MCP registry & configured sources…",
            ExtensionsTab::Skills => "Filter built-in & extension skills…",
            ExtensionsTab::Connectors => "Filter MCP servers & built-in tools…",
            ExtensionsTab::Extensions => "Filter installed extensions…",
        };
        div()
            .px(px(28.0))
            .pt(px(16.0))
            .pb(px(10.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .id("extensions_search")
                    .debug_selector(|| "extensions_search".to_string())
                    .flex_1()
                    .min_w_0()
                    .h(px(36.0))
                    .px(px(12.0))
                    .rounded(px(8.0))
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
                    .gap(px(8.0))
                    .text_size(px(12.5))
                    .cursor_text()
                    .on_click({
                        let on_action = on_action.clone();
                        move |event, window, cx| {
                            on_action(ExtensionsInteraction::FocusSearch, event, window, cx)
                        }
                    })
                    .child(icon_svg("search", 14.0).text_color(theme.mockup_text_dim))
                    .child(input_content(
                        &value,
                        cursor,
                        anchor,
                        placeholder,
                        false,
                        self.searching,
                        theme,
                    ))
                    .when(!value.is_empty(), |bar| {
                        bar.child(
                            div()
                                .id("extensions_search_clear")
                                .size(px(20.0))
                                .rounded(px(5.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(|style| style.bg(theme.mockup_hover))
                                .on_click({
                                    let on_action = on_action.clone();
                                    move |event, window, cx| {
                                        cx.stop_propagation();
                                        on_action(ExtensionsInteraction::ClearSearch, event, window, cx);
                                    }
                                })
                                .child(icon_svg("x", 11.0).text_color(theme.mockup_text_dim)),
                        )
                    }),
            )
            .when(self.active_tab == ExtensionsTab::Discover, |toolbar| {
                toolbar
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
                    .child(primary_button(
                        theme,
                        motion,
                        if self.busy { "Searching…" } else { "Search" },
                        "extensions_marketplace_search",
                        !self.busy,
                        ExtensionsInteraction::Search,
                        on_action.clone(),
                    ))
            })
            .when(self.active_tab != ExtensionsTab::Discover, |toolbar| {
                toolbar.child(secondary_button(
                    theme,
                    motion,
                    "Add Extension",
                    "extensions_toolbar_add",
                    !self.busy,
                    ExtensionsInteraction::AddLocal,
                    on_action,
                ))
            })
    }

    fn text_selection_for_search(&self) -> (String, usize, usize) {
        if self.editing_credential() {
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
            "All",
            "New & noteworthy",
            "Featured",
            "IM",
            "Work Suite",
            "Productivity",
            "Coding",
            "Visual Design",
            "Content Creation",
            "Tools & Automation",
            "Database & Analytics",
            "Security & Testing",
        ];
        div()
            .px(px(28.0))
            .pt(px(6.0))
            .pb(px(12.0))
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .children(categories.into_iter().map(|category| {
                let active = self.category == category;
                div()
                    .id(SharedString::from(format!(
                        "extensions_category_{}",
                        category.replace(' ', "_")
                    )))
                    .px(px(12.0))
                    .py(px(7.0))
                    .rounded(px(7.0))
                    .bg(if active {
                        theme.mockup_seg_active
                    } else {
                        theme.mockup_chip
                    })
                    .border_1()
                    .border_color(if active {
                        theme.mockup_accent_border
                    } else {
                        theme.mockup_border
                    })
                    .text_color(if active {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text_muted
                    })
                    .text_size(px(11.5))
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
            .child(div().flex_1())
    }

    fn render_update_inventory(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Div {
        if self.updates.is_empty() {
            return div().px(px(28.0)).pb(px(10.0)).child(
                div().text_size(px(11.5)).text_color(theme.mockup_text_dim).child(
                    "Official MCP Registry & configured Git sources · Remote installs require explicit approval",
                ),
            );
        }
        div()
            .px(px(28.0))
            .pb(px(12.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Available updates"),
            )
            .children(self.updates.iter().map(|update| {
                div()
                    .p(px(12.0))
                    .rounded(px(9.0))
                    .bg(theme.mockup_body)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .child(div().flex_1().text_size(px(11.5)).child(format!(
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

    fn render_marketplace(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        columns: usize,
        on_action: ExtensionsHandler,
    ) -> Div {
        let entries = self.filtered_marketplace();
        if entries.is_empty() {
            return div()
                .px(px(28.0))
                .py(px(56.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(extension_mark(theme, 42.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child(if self.busy {
                    "Fetching marketplace extensions…"
                } else if self.discovery_loaded {
                    "No matching extensions found"
                } else {
                    "Discover extensions"
                }))
                .child(div().text_size(px(12.5)).text_color(theme.mockup_text_muted).child(
                    "Search the Official MCP Registry and configured Git sources.",
                ))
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
        let mut grid = div()
            .px(px(28.0))
            .pb(px(28.0))
            .flex()
            .flex_col()
            .gap(px(12.0));
        for row in entries.chunks(columns) {
            let mut cards = div().flex().flex_row().gap(px(12.0));
            for entry in row {
                let highlighted = entries
                    .get(self.selected)
                    .is_some_and(|current| current.id == entry.id);
                cards = cards.child(self.render_marketplace_card(
                    entry,
                    highlighted,
                    theme,
                    motion,
                    on_action.clone(),
                ));
            }
            for _ in row.len()..columns {
                cards = cards.child(div().flex_1());
            }
            grid = grid.child(cards);
        }
        if self.next_cursor.is_some() {
            grid = grid.child(div().pt(px(6.0)).flex().justify_center().child(secondary_button(
                theme,
                motion,
                if self.busy { "Loading…" } else { "Load more" },
                "extensions_load_more",
                !self.busy,
                ExtensionsInteraction::LoadMore,
                on_action,
            )));
        }
        grid
    }

    fn render_marketplace_card(
        &self,
        entry: &MarketplaceEntry,
        highlighted: bool,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        on_action: ExtensionsHandler,
    ) -> Stateful<Div> {
        let installed = self
            .extensions
            .iter()
            .any(|extension| extension.id == entry.id);
        let source_label = match entry.source.kind.as_str() {
            "mcp-registry" => "MCP Registry",
            "git" => "Git",
            other => other,
        };
        let card_id = format!("marketplace_card_{}", safe_id(&entry.id));
        div()
            .id(SharedString::from(card_id.clone()))
            .debug_selector(move || card_id)
            .flex_1()
            .min_w_0()
            .min_h(px(164.0))
            .p(px(16.0))
            .rounded(px(12.0))
            .bg(if highlighted {
                theme.mockup_hover
            } else {
                theme.mockup_surface
            })
            .border_1()
            .border_color(if highlighted {
                theme.mockup_accent_border
            } else {
                theme.mockup_border
            })
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(11.0))
                    .child(marketplace_avatar(theme, entry))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .truncate()
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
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
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.5))
                    .text_color(theme.mockup_text_muted)
                    .line_clamp(3)
                    .child(entry.description.clone()),
            )
            .when_some(entry.unavailable_reason.clone(), |view, reason| {
                view.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme.warning_amber())
                        .truncate()
                        .child(reason),
                )
            })
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_row()
                            .flex_wrap()
                            .gap(px(5.0))
                            .children(entry.permissions.iter().take(2).map(|permission| {
                                div()
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(5.0))
                                    .bg(theme.mockup_chip)
                                    .text_size(px(9.5))
                                    .text_color(theme.mockup_text_dim)
                                    .child(permission.clone())
                            })),
                    )
                    .child(if installed {
                        secondary_button(
                            theme,
                            motion,
                            "Installed",
                            "extensions_marketplace_installed",
                            false,
                            ExtensionsInteraction::Search,
                            on_action,
                        )
                    } else if entry.installable {
                        primary_button(
                            theme,
                            motion,
                            "Install",
                            "extensions_marketplace_install",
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
                            ExtensionsInteraction::Search,
                            on_action,
                        )
                    }),
            )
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
            let discover_count = self.marketplace.len();
            let discover_label: &'static str = if discover_count > 0 {
                "Browse Marketplace"
            } else {
                "Discover Extensions"
            };
            return div()
                .px(px(28.0))
                .py(px(56.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(extension_mark(theme, 42.0))
                .child(div().text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).child("No installed extensions"))
                .child(div().text_size(px(12.5)).text_color(theme.mockup_text_muted).child("Browse the Discover tab for MCP connectors or add a local extension folder."))
                .child(
                    div()
                        .pt(px(4.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(primary_button(
                            theme,
                            motion,
                            discover_label,
                            "extensions_empty_discover",
                            !self.busy,
                            ExtensionsInteraction::SetTab(ExtensionsTab::Discover),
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
            .px(px(28.0))
            .pb(px(28.0))
            .flex()
            .flex_col()
            .gap(px(12.0));
        for row in extensions.chunks(columns) {
            let mut cards = div().flex().flex_row().gap(px(12.0)).items_start();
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
                cards = cards.child(div().flex_1());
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
        let builtin_count = self
            .runtime_skills
            .iter()
            .filter(|skill| skill.extension_id.is_none())
            .count();
        let extension_skill_count = self.runtime_skills.len().saturating_sub(builtin_count);
        let subtitle = format!(
            "{builtin_count} built-in · {extension_skill_count} from extensions · Loaded into Hex Harness"
        );
        if skills.is_empty() {
            return div()
                .px(px(28.0))
                .py(px(56.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(extension_mark(theme, 42.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No matching skills"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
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
        let mut grid = div()
            .px(px(28.0))
            .pb(px(28.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .pb(px(2.0))
                    .text_size(px(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child(subtitle),
            );
        for row in skills.chunks(columns) {
            let mut cards = div().flex().flex_row().gap(px(12.0)).items_start();
            for skill in row {
                let highlighted = skills
                    .get(self.selected)
                    .is_some_and(|current| current.id == skill.id);
                cards = cards.child(self.render_skill_card(
                    skill,
                    highlighted,
                    theme,
                    on_action.clone(),
                ));
            }
            for _ in row.len()..columns {
                cards = cards.child(div().flex_1());
            }
            grid = grid.child(cards);
        }
        grid
    }

    fn render_skill_card(
        &self,
        skill: &SkillListEntry,
        highlighted: bool,
        theme: &HermesTheme,
        on_action: ExtensionsHandler,
    ) -> Stateful<Div> {
        let is_builtin = skill.extension_id.is_none();
        let subtitle = if let Some(extension_id) = &skill.extension_id {
            format!("Extension · {extension_id}")
        } else {
            "Built-in · Hex Harness".to_string()
        };
        let mut card = div()
            .id(SharedString::from(format!(
                "runtime_skill_card_{}",
                safe_id(&skill.id)
            )))
            .debug_selector(|| format!("runtime_skill_card_{}", safe_id(&skill.id)))
            .flex_1()
            .min_w_0()
            .min_h(px(142.0))
            .p(px(16.0))
            .rounded(px(12.0))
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
            .gap(px(10.0));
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
        card.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(11.0))
                .child(initials_avatar(theme, &skill.id, &skill.name, "SK"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_bright)
                                .truncate()
                                .child(skill.name.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(theme.mockup_text_dim)
                                .truncate()
                                .child(subtitle),
                        ),
                )
                .child(origin_chip(
                    theme,
                    if is_builtin { "Built-in" } else { "Extension" },
                    is_builtin,
                )),
        )
        .child(
            div()
                .text_size(px(11.5))
                .line_height(px(16.5))
                .text_color(theme.mockup_text_muted)
                .line_clamp(3)
                .child(if skill.description.trim().is_empty() {
                    "Preinstalled Hex Harness workflow skill.".to_string()
                } else {
                    skill.description.clone()
                }),
        )
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(status_chip(theme, &skill.status))
                .child(meta_chip(theme, &skill.risk_class)),
        )
    }

    fn render_connectors_view(
        &self,
        theme: &HermesTheme,
        motion: Option<ModalMotion<'_>>,
        columns: usize,
        on_action: ExtensionsHandler,
    ) -> Div {
        let extensions = self.filtered_extensions();
        let tools = self.filtered_tools();
        if extensions.is_empty() && tools.is_empty() {
            let discover_count = self.marketplace.len();
            let discover_label: &'static str = if discover_count > 0 {
                "Browse Marketplace"
            } else {
                "Discover Extensions"
            };
            return div()
                .px(px(28.0))
                .py(px(56.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(12.0))
                .child(extension_mark(theme, 42.0))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child("No connectors or tools available"),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(theme.mockup_text_muted)
                        .child("Connect to a runtime or browse Discover for MCP connectors."),
                )
                .child(primary_button(
                    theme,
                    motion,
                    discover_label,
                    "extensions_connectors_discover",
                    !self.busy,
                    ExtensionsInteraction::SetTab(ExtensionsTab::Discover),
                    on_action,
                ));
        }

        let mut container = div().pb(px(24.0)).flex().flex_col().gap(px(16.0));
        if !extensions.is_empty() {
            container = container
                .child(
                    div()
                        .px(px(28.0))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.mockup_text_dim)
                        .child(format!("Installed MCP Extensions ({})", extensions.len())),
                )
                .child(self.render_grid(theme, motion, columns, on_action));
        }

        if !tools.is_empty() {
            let mcp_count = tools.iter().filter(|tool| is_mcp_tool(&tool.name)).count();
            let builtin_count = tools.len().saturating_sub(mcp_count);
            let mut grid = div()
                .px(px(28.0))
                .pb(px(12.0))
                .flex()
                .flex_col()
                .gap(px(12.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.mockup_text_dim)
                                .child(format!(
                                    "Live Harness Tools ({builtin_count} built-in · {mcp_count} MCP)"
                                )),
                        ),
                );
            let extension_offset = extensions.len();
            let mut index = 0usize;
            for row in tools.chunks(columns) {
                let mut cards = div().flex().flex_row().gap(px(12.0)).items_start();
                for tool in row {
                    let highlighted = self.selected == extension_offset + index;
                    cards = cards.child(self.render_tool_card(tool, highlighted, theme));
                    index += 1;
                }
                for _ in row.len()..columns {
                    cards = cards.child(div().flex_1());
                }
                grid = grid.child(cards);
            }
            container = container.child(grid);
        }
        container
    }

    fn render_tool_card(
        &self,
        tool: &ToolDefinition,
        highlighted: bool,
        theme: &HermesTheme,
    ) -> Stateful<Div> {
        let is_mcp = is_mcp_tool(&tool.name);
        div()
            .id(SharedString::from(format!(
                "runtime_tool_card_{}",
                safe_id(&tool.name)
            )))
            .debug_selector(|| format!("runtime_tool_card_{}", safe_id(&tool.name)))
            .flex_1()
            .min_w_0()
            .min_h(px(132.0))
            .p(px(16.0))
            .rounded(px(12.0))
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
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(11.0))
                    .child(initials_avatar(theme, &tool.name, &tool.name, "TL"))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .truncate()
                                    .child(tool.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
                                    .text_color(theme.mockup_text_dim)
                                    .truncate()
                                    .child(if is_mcp {
                                        "MCP Connector Tool"
                                    } else {
                                        "Built-in Harness Tool"
                                    }),
                            ),
                    )
                    .child(origin_chip(
                        theme,
                        if is_mcp { "MCP" } else { "Built-in" },
                        !is_mcp,
                    )),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.5))
                    .text_color(theme.mockup_text_muted)
                    .line_clamp(3)
                    .child(if tool.description.trim().is_empty() {
                        "Registered Harness runtime tool.".to_string()
                    } else {
                        tool.description.clone()
                    }),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(status_chip(theme, "active"))
                    .when_some(tool.risk_class.clone(), |view, risk| {
                        view.child(meta_chip(theme, &risk))
                    }),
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
            .p(px(16.0))
            .rounded(px(12.0))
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
            .gap(px(11.0))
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
                    .gap(px(11.0))
                    .child(extension_avatar(theme, extension))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .truncate()
                                    .child(extension.name.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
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
                            .rounded(px(13.0))
                            .bg(rgba(0x8fbf9318))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_svg("check", 13.0).text_color(theme.sage_fg()))
                    } else {
                        div()
                            .id(SharedString::from(format!(
                                "extension_toggle_{}",
                                safe_id(&extension.id)
                            )))
                            .size(px(25.0))
                            .rounded(px(7.0))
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
                            .child(icon_svg("plus", 13.0).text_color(theme.mockup_text_muted))
                    }),
            )
            .child(
                div()
                    .h(px(34.0))
                    .overflow_hidden()
                    .text_size(px(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child(extension.description.clone()),
            )
            .child(
                div()
                    .mt_auto()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .child(status_chip(theme, &extension.status))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(theme.mockup_text_dim)
                            .child(format!(
                                "{} skills · {} connectors",
                                extension.skill_count, extension.server_count
                            )),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .text_size(px(10.0))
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
            .px(px(28.0))
            .py(px(22.0))
            .flex()
            .flex_col()
            .gap(px(18.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(px(16.0))
                    .child(extension_avatar(theme, summary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_row()
                                    .items_center()
                                    .gap(px(9.0))
                                    .child(
                                        div()
                                            .text_size(px(20.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(theme.mockup_text_bright)
                                            .child(summary.name.clone()),
                                    )
                                    .child(status_chip(theme, &summary.status)),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(theme.mockup_text_muted)
                                    .child(summary.description.clone()),
                            )
                            .child(
                                div()
                                    .text_size(px(10.5))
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
                    .gap(px(10.0))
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
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(theme.rose_bg)
                    .border_1()
                    .border_color(theme.rose_fg)
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Uninstall this extension?"),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .text_color(theme.mockup_text_muted)
                            .child(
                                "Its MCP servers stop, skills are disabled, files are quarantined, and keychain credentials are deleted.",
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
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
            .gap(px(9.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Declarative themes"),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(
                        "Themes apply only to native GPUI color tokens. No scripts, HTML, or remote styles are executed.",
                    ),
            );
        let themes = detail.manifest.get("themes").and_then(|value| value.as_array());
        let Some(themes) = themes.filter(|themes| !themes.is_empty()) else {
            return section.child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child("This extension does not provide themes."),
            );
        };
        if !detail.summary.enabled {
            return section.child(
                div()
                    .text_size(px(11.5))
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
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(div().text_size(px(12.0)).child(name.to_string()))
                            .child(
                                div()
                                    .text_size(px(10.5))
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
            .gap(px(12.0))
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
        let mut section = div().flex().flex_col().gap(px(9.0))
            .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).child("Credentials"))
            .child(div().text_size(px(11.0)).text_color(theme.mockup_text_dim).child("Stored only in the OS keychain. Values are write-only and cannot be displayed or copied."));
        if detail.secrets.is_empty() {
            return section.child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.mockup_text_muted)
                    .child("This extension does not declare credentials."),
            );
        }
        for secret in &detail.secrets {
            let editing = self.credential_draft.as_ref().is_some_and(|draft| {
                draft.key == secret.key && draft.extension_id == detail.summary.id
            });
            let mut row = div()
                .p(px(12.0))
                .rounded(px(9.0))
                .bg(theme.mockup_body)
                .border_1()
                .border_color(theme.mockup_border)
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(9.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .child(if secret.label.is_empty() {
                                            secret.key.clone()
                                        } else {
                                            secret.label.clone()
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(10.5))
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
                                .text_size(px(10.5))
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
                            .gap(px(8.0))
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
                        .gap(px(8.0))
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
            .px(px(28.0))
            .py(px(10.0))
            .border_t_1()
            .border_color(theme.mockup_border)
            .flex()
            .flex_col()
            .gap(px(4.0))
            .when_some(self.error.clone(), |view, error| {
                view.child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme.rose_fg)
                        .child(error),
                )
            })
            .when_some(self.status.clone(), |view, status| {
                view.child(
                    div()
                        .text_size(px(11.5))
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

fn extension_mark(theme: &HermesTheme, size: f32) -> Div {
    div()
        .size(px(size))
        .rounded(px(size * 0.28))
        .bg(theme.mockup_accent_chip_bg)
        .border_1()
        .border_color(theme.mockup_accent_border)
        .flex()
        .items_center()
        .justify_center()
        .child(icon_svg("extensions", size * 0.52).text_color(theme.accent_blue()))
}

fn initials_avatar(theme: &HermesTheme, id: &str, name: &str, fallback: &str) -> Div {
    let colors = [
        rgb(0x7aa7ff),
        rgb(0x8fbf93),
        rgb(0xc49af0),
        rgb(0xe0a76d),
        rgb(0x6fc7c9),
    ];
    let hash = id.bytes().fold(0usize, |acc, byte| {
        acc.wrapping_mul(31).wrapping_add(byte as usize)
    });
    let initials: String = name
        .split(|ch: char| ch.is_whitespace() || matches!(ch, '-' | '_' | '/' | '.' | ':'))
        .filter(|part| !part.is_empty())
        .take(2)
        .filter_map(|word| word.chars().next())
        .flat_map(char::to_uppercase)
        .collect();
    div()
        .size(px(40.0))
        .flex_none()
        .rounded(px(10.0))
        .bg(rgba(0xffffff08))
        .border_1()
        .border_color(theme.mockup_border_strong)
        .flex()
        .items_center()
        .justify_center()
        .text_color(colors[hash % colors.len()])
        .text_size(px(14.0))
        .font_weight(FontWeight::SEMIBOLD)
        .child(if initials.is_empty() {
            fallback.to_string()
        } else {
            initials
        })
}

fn extension_avatar(theme: &HermesTheme, extension: &ExtensionSummary) -> Div {
    initials_avatar(theme, &extension.id, &extension.name, "EX")
}

fn marketplace_avatar(theme: &HermesTheme, entry: &MarketplaceEntry) -> Div {
    initials_avatar(theme, &entry.id, &entry.name, "MC")
}

fn is_mcp_tool(name: &str) -> bool {
    name.starts_with("mcp_") || name.contains("__") || name.contains(':')
}

fn origin_chip(theme: &HermesTheme, label: &str, builtin: bool) -> Div {
    div()
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .bg(if builtin {
            rgba(0x6e9eff18)
        } else {
            rgba(0xffffff08)
        })
        .border_1()
        .border_color(if builtin {
            theme.mockup_accent_border
        } else {
            theme.mockup_border
        })
        .text_size(px(9.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if builtin {
            theme.accent_blue()
        } else {
            theme.mockup_text_muted
        })
        .child(label.to_string())
}

fn meta_chip(theme: &HermesTheme, label: &str) -> Div {
    div()
        .px(px(6.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .bg(theme.mockup_chip)
        .text_size(px(9.5))
        .text_color(theme.mockup_text_dim)
        .child(label.to_string())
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
        .px(px(7.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .bg(rgba(0xffffff08))
        .text_size(px(9.5))
        .text_color(color)
        .child(label.to_string())
}

fn info_section(theme: &HermesTheme, title: &str, items: Vec<String>) -> Div {
    div()
        .p(px(14.0))
        .rounded(px(10.0))
        .bg(theme.mockup_body)
        .border_1()
        .border_color(theme.mockup_border)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_string()),
        )
        .when(items.is_empty(), |view| {
            view.child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.mockup_text_dim)
                    .child("None"),
            )
        })
        .children(items.into_iter().map(|item| {
            div()
                .text_size(px(11.5))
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
        .rounded(px(8.0))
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
        .px(px(14.0))
        .rounded(px(8.0))
        .bg(theme.accent_blue())
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(0x0a101d))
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
        .px(px(12.0))
        .rounded(px(8.0))
        .bg(theme.mockup_chip)
        .border_1()
        .border_color(theme.mockup_border_strong)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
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
        .px(px(12.0))
        .rounded(px(8.0))
        .bg(theme.rose_bg)
        .border_1()
        .border_color(theme.rose_fg)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(11.5))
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
        modal.category = "Database & Analytics".to_string();
        assert_eq!(modal.filtered_extensions()[0].id, "com.test.mcp");
        modal.category = "All".to_string();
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
            category: "Developer Tools".to_string(),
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
        }
    }

    #[test]
    fn discover_loads_once_deduplicates_and_never_enables_on_install() {
        let mut modal = ExtensionsModal::new();
        let action =
            modal.handle_interaction(ExtensionsInteraction::SetTab(ExtensionsTab::Discover));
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

    #[test]
    fn candidate_requires_an_explicit_approval_action() {
        let candidate = summary("com.test", "Test", "Productivity");
        assert!(matches!(
            lifecycle_action(&candidate),
            ExtensionsInteraction::ApproveAndEnable(id) if id == "com.test"
        ));
        let mut modal = ExtensionsModal::new();
        modal.extensions = vec![candidate];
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
            },
            SkillListEntry {
                id: "builtin:systematic-debugging".to_string(),
                name: "systematic-debugging".to_string(),
                description: "Built-in debugging skill".to_string(),
                status: "active".to_string(),
                risk_class: "R0".to_string(),
                bundle_sha256: None,
                extension_id: None,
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
}
