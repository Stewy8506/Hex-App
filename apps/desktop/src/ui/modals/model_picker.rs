//! Model picker popover backed by the live backend catalog (B32).
//!
//! Entries come from `session/models` — the models the configured providers
//! actually serve. No hardcoded catalog, no invented context limits or tiers.
//! One card, three columns:
//! - a provider rail (Favorites, then one icon per provider),
//! - the active provider's models, searchable across every provider,
//! - the reasoning levels for the chosen model (or one footer option's choices),
//!
//! with the agent's other session options (speed, permission mode) in a footer.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use serde::{Deserialize, Serialize};

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::settings::{ConfigOptionKind, ConfigOptionRole, ConfigOptionRow};
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text,
    move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};
use crate::ui::model_pill::{
    model_display_parts, render_agent_brand_icon, render_model_brand_icon,
};

/// Provider rail on the left of the picker.
pub const MODEL_PICKER_RAIL_WIDTH: f32 = 48.0;
/// Model list column.
pub const MODEL_PICKER_LIST_WIDTH: f32 = 318.0;
/// Reasoning / option column on the right.
pub const MODEL_PICKER_SIDE_WIDTH: f32 = 196.0;
/// Full card width with all three columns.
pub const MODEL_PICKER_CARD_WIDTH: f32 =
    MODEL_PICKER_RAIL_WIDTH + MODEL_PICKER_LIST_WIDTH + MODEL_PICKER_SIDE_WIDTH;
pub const MODEL_PICKER_ROW_HEIGHT: f32 = 34.0;
pub const MODEL_PICKER_HEADER_HEIGHT: f32 = 44.0;
pub const MODEL_PICKER_FOOTER_HEIGHT: f32 = 42.0;
pub const MODEL_PICKER_LIST_HEIGHT: f32 = 300.0;
pub const REASONING_EFFORT_OPTIONS: [(&str, &str); 7] = [
    ("none", "None"),
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "XHigh"),
    ("max", "Max"),
];

/// Compact tick labels aligned beneath each scrubber segment.
pub fn reasoning_effort_short_label(value: &str) -> &'static str {
    match value {
        "none" => "None",
        "minimal" => "Min",
        "low" => "Low",
        "medium" => "Med",
        "high" => "High",
        "xhigh" => "XHigh",
        "max" => "Max",
        _ => "Med",
    }
}

/// Concise behavioral summary displayed for the active or hovered effort level.
pub fn reasoning_effort_description(value: &str) -> &'static str {
    match value {
        "none" => "Direct response without reasoning tokens",
        "minimal" => "Fastest pass with minimal thinking",
        "low" => "Light reasoning for straightforward tasks",
        "medium" => "Balanced reasoning depth and speed",
        "high" => "Thorough analysis for complex problems",
        "xhigh" => "Deep extended reasoning for hard tasks",
        "max" => "Maximum reasoning budget per turn",
        _ => "Balanced reasoning depth and speed",
    }
}

/// Which column of models the picker lists while the search box is empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerRail {
    /// Starred models from every provider.
    Favorites,
    /// One agent's models, by harness instance id.
    Agent(String),
}

/// What the right-hand column shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum PickerSide {
    /// Reasoning levels for the chosen model.
    #[default]
    Reasoning,
    /// The choices of one session option from the footer, by option id.
    Option(String),
}

/// A click inside the picker that changes its state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerInteraction {
    /// A model row was clicked.
    Pick(ModelEntry),
    Rail(PickerRail),
    Side(PickerSide),
    Effort(String),
    Config {
        id: String,
        value: String,
    },
}

/// What the owner must do after a key press or click in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickerEffect {
    /// Only the picker's own state changed.
    None,
    /// Switch to this agent's model and close the picker.
    Select {
        agent: String,
        model_id: String,
        provider: String,
    },
    /// Store this built-in reasoning effort.
    Effort(String),
    /// Store this reasoning effort as `agent`'s default for new chats.
    AgentEffort { agent: String, value: String },
    /// Set this session config option.
    Config { id: String, value: String },
}

/// The reasoning levels the right-hand column offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReasoningLevels {
    /// Set when the levels come from an agent's session option.
    pub config_id: Option<String>,
    /// Set when the levels come from the model's own catalog entry: the agent
    /// that stores the choice.
    pub agent: Option<String>,
    /// `(value, label)` pairs, lowest first.
    pub choices: Vec<(String, String)>,
    pub current: String,
}

/// Model entry representation in the picker dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub display_name: String,
    pub provider: String,
    pub is_local: bool,
    /// Harness instance id of the agent that serves this model.
    #[serde(default = "default_agent_id")]
    pub agent: String,
    /// Reasoning effort ids the model takes, lowest first (empty for HEX
    /// models, whose levels are built in).
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
    /// Usage cost relative to the agent's base rate, e.g. `0.40x` (Qoder credits).
    #[serde(default)]
    pub cost: Option<String>,
}

/// Instance id of the built-in HEX Agent.
pub const HEX_AGENT_ID: &str = "hex";

fn default_agent_id() -> String {
    HEX_AGENT_ID.to_string()
}

/// Fallback name for an agent id when the harness list doesn't name it.
pub fn agent_display_name(id: &str) -> String {
    match id {
        HEX_AGENT_ID => "HEX Agent".to_string(),
        "claude-native" => "Claude Code".to_string(),
        "codex" => "Codex".to_string(),
        "qoder" => "Qoder".to_string(),
        "opencode" => "OpenCode".to_string(),
        "gemini" => "Gemini CLI".to_string(),
        "kiro" => "Kiro".to_string(),
        other => other.to_string(),
    }
}

impl ModelEntry {
    pub fn new(
        id: impl Into<String>,
        display_name: impl Into<String>,
        provider: impl Into<String>,
        is_local: bool,
    ) -> Self {
        Self {
            id: id.into(),
            display_name: display_name.into(),
            provider: provider.into(),
            is_local,
            agent: default_agent_id(),
            efforts: Vec::new(),
            default_effort: None,
            cost: None,
        }
    }

    /// Show this usage multiplier on the model's row.
    pub fn with_cost(mut self, cost: Option<String>) -> Self {
        self.cost = cost;
        self
    }

    /// Give this entry its own reasoning levels.
    pub fn with_efforts(mut self, efforts: Vec<String>, default_effort: Option<String>) -> Self {
        self.efforts = efforts;
        self.default_effort = default_effort;
        self
    }

    /// Tag this entry with the agent that serves it.
    pub fn with_agent(mut self, agent: impl Into<String>) -> Self {
        self.agent = agent.into();
        self
    }

    pub fn from_catalog(m: &hex_protocol::models::CatalogModel) -> Self {
        Self::new(
            m.id.clone(),
            m.display_name.clone(),
            m.provider.clone(),
            m.is_local,
        )
    }

    pub fn display_label(&self) -> String {
        model_display_name(&self.id, &self.provider, std::slice::from_ref(self))
    }

    /// Check if model matches a search query (matches both raw id and formatted full name/tags).
    pub fn matches(&self, query: &str) -> bool {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            return true;
        }

        let parts = model_display_parts(&self.display_label());
        let formatted_tags = parts.tags.join(" ").to_lowercase();
        self.id.to_lowercase().contains(&q)
            || self.display_name.to_lowercase().contains(&q)
            || self.provider.to_lowercase().contains(&q)
            || parts.name.to_lowercase().contains(&q)
            || formatted_tags.contains(&q)
    }
}

pub fn model_display_name(model_id: &str, provider: &str, models: &[ModelEntry]) -> String {
    let model_id = model_id.trim();
    if model_id.is_empty() {
        return String::new();
    }

    models
        .iter()
        .find(|model| {
            model.id == model_id
                && (provider.trim().is_empty() || model.provider.trim() == provider.trim())
        })
        .map(|model| {
            let label = model.display_name.trim();
            if label.is_empty() {
                model.id.clone()
            } else {
                label.to_string()
            }
        })
        .unwrap_or_else(|| model_id.to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelPickerStatus {
    Loading,
    Ready,
    Error(String),
    Notice {
        title: String,
        message: String,
        retry_label: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelPickerRow {
    Provider(String),
    Model(usize),
}

pub type ModelSelectHandler = Rc<dyn Fn(String, String, &ClickEvent, &mut Window, &mut App)>;
pub type ModelRetryHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub type ModelFavoriteHandler = Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>;
pub type ModelPickerInteractHandler = Rc<dyn Fn(PickerInteraction, &mut Window, &mut App)>;

/// Optional interactive callbacks for the model picker popover.
#[derive(Clone, Default)]
pub struct ModelPickerActions {
    pub on_select: Option<ModelSelectHandler>,
    pub on_retry: Option<ModelRetryHandler>,
    pub on_refresh: Option<ModelRetryHandler>,
    pub on_toggle_favorite: Option<ModelFavoriteHandler>,
    pub on_interact: Option<ModelPickerInteractHandler>,
    pub max_list_height: Option<f32>,
    pub input_focus_handle: Option<FocusHandle>,
}

/// One coding agent (harness instance) in the picker's rail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerAgent {
    /// Harness instance id (`hex`, `claude-native`, `codex`, `opencode`, …).
    pub id: String,
    pub name: String,
    /// The agent's launch command resolves on this machine.
    pub installed: bool,
    /// What to install when `installed` is false.
    pub install_hint: String,
    /// Set when the agent is installed but can't be picked here (for
    /// example, the open chat already runs on another agent).
    pub locked_reason: Option<String>,
    pub status: ModelPickerStatus,
    /// Partial catalog warning (some providers didn't answer).
    pub warning: Option<String>,
    /// A catalog load has been started for this agent.
    pub requested: bool,
    /// The models on show were saved by an earlier run and still need a refresh.
    pub stale: bool,
}

impl PickerAgent {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            installed: true,
            install_hint: String::new(),
            locked_reason: None,
            status: ModelPickerStatus::Loading,
            warning: None,
            requested: false,
            stale: false,
        }
    }

    /// Whether its models can be chosen right now.
    pub fn selectable(&self) -> bool {
        self.installed && self.locked_reason.is_none()
    }

    /// Tooltip for the rail tab.
    pub fn tooltip(&self) -> String {
        if !self.installed {
            if self.install_hint.is_empty() {
                format!("{} isn't installed", self.name)
            } else {
                format!("{} isn't installed. {}", self.name, self.install_hint)
            }
        } else if let Some(reason) = &self.locked_reason {
            format!("{} · {reason}", self.name)
        } else {
            self.name.clone()
        }
    }
}

/// Favourite key for a model: bare id for HEX (what older preference files
/// hold), `agent::id` for every other agent.
pub fn favorite_key(agent: &str, model_id: &str) -> String {
    if agent == HEX_AGENT_ID {
        model_id.to_string()
    } else {
        format!("{agent}::{model_id}")
    }
}

/// Model Picker popover state and rendering.
#[derive(Debug, Clone)]
pub struct ModelPickerModal {
    /// Every agent's models, each tagged with its `agent`.
    pub models: Vec<ModelEntry>,
    /// Rail order: one entry per agent.
    pub agents: Vec<PickerAgent>,
    /// The agent the current chat (or the next new chat) runs on.
    pub current_agent: String,
    pub selected_model_id: String,
    pub selected_provider: String,
    pub highlighted_index: usize,
    pub search_query: String,
    pub search_cursor: usize,
    pub search_anchor: usize,
    pub request_id: u64,
    pub session_id: Option<String>,
    pub favorite_models: HashSet<String>,
    pub reasoning_effort: String,
    /// Reasoning effort saved per agent for models that list their own levels.
    pub agent_efforts: HashMap<String, String>,
    /// Whether HEX models get HEX's built-in reasoning levels.
    pub builtin_reasoning: bool,
    pub custom_base_url: String,
    pub rail: PickerRail,
    pub side: PickerSide,
    /// Session config options reported by the current agent.
    pub config_rows: Vec<ConfigOptionRow>,
    pub is_refreshing: bool,
    scroll_handle: UniformListScrollHandle,
}

impl PartialEq for ModelPickerModal {
    fn eq(&self, other: &Self) -> bool {
        self.models == other.models
            && self.agents == other.agents
            && self.current_agent == other.current_agent
            && self.selected_model_id == other.selected_model_id
            && self.selected_provider == other.selected_provider
            && self.highlighted_index == other.highlighted_index
            && self.search_query == other.search_query
            && self.search_cursor == other.search_cursor
            && self.search_anchor == other.search_anchor
            && self.request_id == other.request_id
            && self.session_id == other.session_id
            && self.favorite_models == other.favorite_models
            && self.reasoning_effort == other.reasoning_effort
            && self.agent_efforts == other.agent_efforts
            && self.builtin_reasoning == other.builtin_reasoning
            && self.custom_base_url == other.custom_base_url
            && self.rail == other.rail
            && self.side == other.side
            && self.config_rows == other.config_rows
            && self.is_refreshing == other.is_refreshing
    }
}

impl ModelPickerModal {
    /// A ready single-agent picker over `models` (tests and simple callers).
    pub fn new(
        current_model: impl Into<String>,
        current_provider: impl Into<String>,
        models: Vec<ModelEntry>,
    ) -> Self {
        let agent = models
            .first()
            .map(|m| m.agent.clone())
            .unwrap_or_else(|| HEX_AGENT_ID.to_string());
        let mut picker = Self::for_agents(
            vec![PickerAgent::new(agent.clone(), agent_display_name(&agent))],
            agent.clone(),
            current_model,
            current_provider,
        );
        picker.set_agent_catalog(&agent, models, None);
        picker.is_refreshing = false;
        picker
    }

    /// A single-agent picker still waiting for its catalog.
    pub fn loading(
        current_model: impl Into<String>,
        current_provider: impl Into<String>,
        request_id: u64,
        session_id: Option<String>,
    ) -> Self {
        let mut picker = Self::for_agents(
            vec![PickerAgent::new(HEX_AGENT_ID, "HEX Agent")],
            HEX_AGENT_ID,
            current_model,
            current_provider,
        );
        picker.request_id = request_id;
        picker.session_id = session_id;
        picker
    }

    /// A picker over several agents, opened on `current_agent`'s tab.
    pub fn for_agents(
        agents: Vec<PickerAgent>,
        current_agent: impl Into<String>,
        current_model: impl Into<String>,
        current_provider: impl Into<String>,
    ) -> Self {
        let current_agent = current_agent.into();
        Self {
            models: Vec::new(),
            agents,
            rail: PickerRail::Agent(current_agent.clone()),
            current_agent,
            selected_model_id: current_model.into(),
            selected_provider: current_provider.into(),
            highlighted_index: 0,
            search_query: String::new(),
            search_cursor: 0,
            search_anchor: 0,
            request_id: 0,
            session_id: None,
            favorite_models: HashSet::new(),
            reasoning_effort: String::new(),
            agent_efforts: HashMap::new(),
            builtin_reasoning: false,
            custom_base_url: String::new(),
            side: PickerSide::Reasoning,
            config_rows: Vec::new(),
            is_refreshing: true,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    /// Replaces the session config options shown in the footer and side column.
    pub fn set_config_rows(&mut self, rows: Vec<ConfigOptionRow>) {
        self.config_rows = rows;
        if let PickerSide::Option(id) = &self.side {
            if !self.config_rows.iter().any(|row| &row.id == id) {
                self.side = PickerSide::Reasoning;
            }
        }
    }

    /// Resolve the current reasoning effort index in `REASONING_EFFORT_OPTIONS`.
    pub fn active_effort_index(&self) -> usize {
        let norm = self.reasoning_effort.trim().to_ascii_lowercase();
        REASONING_EFFORT_OPTIONS
            .iter()
            .position(|(v, _)| *v == norm)
            .unwrap_or(3)
    }

    pub fn with_preferences(
        mut self,
        favorites: HashSet<String>,
        reasoning_effort: impl Into<String>,
        custom_base_url: impl Into<String>,
    ) -> Self {
        self.favorite_models = favorites;
        self.reasoning_effort = reasoning_effort.into();
        self.builtin_reasoning = true;
        self.custom_base_url = custom_base_url.into();
        self.recompute_highlight();
        self
    }

    /// Reasoning efforts saved per agent (`harness_defaults[agent].effort`).
    pub fn with_agent_efforts(mut self, efforts: HashMap<String, String>) -> Self {
        self.agent_efforts = efforts;
        self
    }

    /// Keep a previous picker's tab when it still exists.
    pub fn with_rail(mut self, rail: PickerRail) -> Self {
        if self.rails().contains(&rail) {
            self.rail = rail;
        }
        self.recompute_highlight();
        self
    }

    pub fn agent(&self, id: &str) -> Option<&PickerAgent> {
        self.agents.iter().find(|agent| agent.id == id)
    }

    fn agent_mut(&mut self, id: &str) -> &mut PickerAgent {
        if let Some(index) = self.agents.iter().position(|agent| agent.id == id) {
            return &mut self.agents[index];
        }
        self.agents
            .push(PickerAgent::new(id.to_string(), agent_display_name(id)));
        let last = self.agents.len() - 1;
        &mut self.agents[last]
    }

    /// The agent whose tab is showing (the current agent on Favorites).
    fn rail_agent(&self) -> &str {
        match &self.rail {
            PickerRail::Agent(id) => id,
            PickerRail::Favorites => &self.current_agent,
        }
    }

    /// Status of the tab being shown. Favorites is always ready.
    pub fn status(&self) -> ModelPickerStatus {
        match &self.rail {
            PickerRail::Favorites => ModelPickerStatus::Ready,
            PickerRail::Agent(id) => self
                .agent(id)
                .map(|agent| agent.status.clone())
                .unwrap_or(ModelPickerStatus::Loading),
        }
    }

    pub fn warning(&self) -> Option<&str> {
        self.agent(self.rail_agent())
            .and_then(|agent| agent.warning.as_deref())
    }

    fn is_selected(&self, model: &ModelEntry) -> bool {
        model.agent == self.current_agent
            && model.id == self.selected_model_id
            && (self.selected_provider.trim().is_empty()
                || model.agent != HEX_AGENT_ID
                || model.provider.trim() == self.selected_provider.trim())
    }

    fn model_selectable(&self, model: &ModelEntry) -> bool {
        self.agent(&model.agent)
            .is_none_or(|agent| agent.selectable())
    }

    /// Every rail tab: Favorites, then one per agent.
    pub fn rails(&self) -> Vec<PickerRail> {
        std::iter::once(PickerRail::Favorites)
            .chain(
                self.agents
                    .iter()
                    .map(|agent| PickerRail::Agent(agent.id.clone())),
            )
            .collect()
    }

    fn recompute_highlight(&mut self) {
        self.highlighted_index = self
            .filtered_models()
            .iter()
            .position(|model| self.is_selected(model))
            .unwrap_or(0);
        self.scroll_highlighted_into_view();
    }

    pub fn favorite_key_of(model: &ModelEntry) -> String {
        favorite_key(&model.agent, &model.id)
    }

    pub fn is_favorite(&self, key: &str) -> bool {
        self.favorite_models.contains(key)
    }

    /// Toggle a favourite by its [`favorite_key`]; returns whether it was added.
    pub fn toggle_favorite(&mut self, key: &str) -> bool {
        let added = if self.favorite_models.contains(key) {
            self.favorite_models.remove(key);
            false
        } else {
            self.favorite_models.insert(key.to_string());
            true
        };
        let total = self.filtered_models().len();
        self.highlighted_index = self.highlighted_index.min(total.saturating_sub(1));
        added
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.status(), ModelPickerStatus::Loading)
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.status(), ModelPickerStatus::Ready)
    }

    pub fn error(&self) -> Option<String> {
        match self.status() {
            ModelPickerStatus::Error(message) => Some(message),
            ModelPickerStatus::Notice { message, .. } => Some(message),
            _ => None,
        }
    }

    /// Whether `agent` already has a loaded catalog.
    pub fn agent_ready(&self, agent: &str) -> bool {
        self.agent(agent)
            .is_some_and(|a| a.status == ModelPickerStatus::Ready)
    }

    /// Ready with models confirmed by this run (not just saved ones).
    pub fn agent_fresh(&self, agent: &str) -> bool {
        self.agent(agent)
            .is_some_and(|a| a.status == ModelPickerStatus::Ready && !a.stale)
    }

    /// Record that `agent`'s catalog is being loaded.
    pub fn mark_requested(&mut self, agent: &str) {
        self.agent_mut(agent).requested = true;
    }

    /// Agents whose catalogs should start loading now, marked as requested:
    /// the tab on screen, every agent while searching, and on Favorites every
    /// agent that holds a favourite. Agents load lazily so opening the picker
    /// doesn't launch every installed CLI at once.
    pub fn take_agents_to_load(&mut self) -> Vec<String> {
        let searching = self.is_searching();
        let rail = self.rail.clone();
        let favorites = self.favorite_models.clone();
        let mut load = Vec::new();
        for agent in &mut self.agents {
            let wanted = searching
                || match &rail {
                    PickerRail::Agent(id) => *id == agent.id,
                    PickerRail::Favorites => {
                        let prefix = format!("{}::", agent.id);
                        agent.id == HEX_AGENT_ID
                            || favorites.iter().any(|key| key.starts_with(&prefix))
                    }
                };
            if wanted
                && agent.installed
                && !agent.requested
                && (agent.status == ModelPickerStatus::Loading || agent.stale)
            {
                agent.requested = true;
                load.push(agent.id.clone());
            }
        }
        load
    }

    /// Replace one agent's models; each entry is tagged with `agent`.
    pub fn set_agent_catalog(
        &mut self,
        agent: &str,
        models: Vec<ModelEntry>,
        warning: Option<String>,
    ) {
        self.models.retain(|m| m.agent != agent);
        self.models.extend(models.into_iter().map(|mut m| {
            m.agent = agent.to_string();
            m
        }));
        let entry = self.agent_mut(agent);
        entry.status = ModelPickerStatus::Ready;
        entry.warning = warning;
        entry.stale = false;
        self.recompute_highlight();
    }

    /// Show models saved by an earlier run at once; the agent still refreshes
    /// them when its tab opens.
    pub fn set_agent_catalog_cached(&mut self, agent: &str, models: Vec<ModelEntry>) {
        self.set_agent_catalog(agent, models, None);
        self.agent_mut(agent).stale = true;
    }

    /// A refresh failed. Saved models stay on show, with a warning; without
    /// any, the failure is the tab's message.
    pub fn set_agent_refresh_failed(&mut self, agent: &str, message: impl Into<String>) {
        let message = message.into();
        let has_saved = self.agent(agent).is_some_and(|a| a.stale)
            && self.models.iter().any(|m| m.agent == agent);
        if !has_saved {
            self.set_agent_error(agent, message);
            return;
        }
        // Still stale: the next picker tries again, this one doesn't.
        let entry = self.agent_mut(agent);
        entry.requested = true;
        entry.warning = Some(format!("Showing saved models. Couldn't refresh: {message}"));
        self.is_refreshing = false;
    }

    pub fn set_agent_error(&mut self, agent: &str, message: impl Into<String>) {
        self.models.retain(|m| m.agent != agent);
        let entry = self.agent_mut(agent);
        entry.status = ModelPickerStatus::Error(message.into());
        entry.warning = None;
        entry.stale = false;
        self.recompute_highlight();
    }

    pub fn set_agent_notice(
        &mut self,
        agent: &str,
        title: impl Into<String>,
        message: impl Into<String>,
        retry_label: impl Into<String>,
    ) {
        self.models.retain(|m| m.agent != agent);
        let entry = self.agent_mut(agent);
        entry.status = ModelPickerStatus::Notice {
            title: title.into(),
            message: message.into(),
            retry_label: retry_label.into(),
        };
        entry.warning = None;
        entry.stale = false;
        self.recompute_highlight();
    }

    /// Fill the current agent's catalog and record which model is active.
    pub fn set_catalog(
        &mut self,
        models: Vec<ModelEntry>,
        active_model: impl Into<String>,
        active_provider: impl Into<String>,
        warning: Option<String>,
    ) {
        let active_model = active_model.into();
        let active_provider = active_provider.into();
        if !active_model.trim().is_empty() {
            self.selected_model_id = active_model;
            self.selected_provider = active_provider;
        }
        self.is_refreshing = false;
        let agent = self.current_agent.clone();
        self.set_agent_catalog(&agent, models, warning);
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.is_refreshing = false;
        let agent = self.current_agent.clone();
        self.set_agent_error(&agent, message);
    }

    pub fn set_notice(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        retry_label: impl Into<String>,
    ) {
        self.is_refreshing = false;
        let agent = self.current_agent.clone();
        self.set_agent_notice(&agent, title, message, retry_label);
    }

    fn search_changed(&mut self) {
        self.highlighted_index = 0;
        if self.search_query.trim().is_empty() {
            self.recompute_highlight();
        } else {
            self.scroll_to_top();
        }
    }

    /// Set search filter query.
    pub fn set_search(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
        self.search_cursor = self.search_query.len();
        self.search_anchor = self.search_cursor;
        self.search_changed();
    }

    pub fn push_search_char(&mut self, text: &str) {
        insert_text(
            &mut self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
            text,
        );
        self.search_changed();
    }

    pub fn backspace_search(&mut self) {
        if text_backspace(
            &mut self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
        ) {
            self.search_changed();
        }
    }

    pub fn delete_search(&mut self) {
        if text_delete(
            &mut self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
        ) {
            self.search_changed();
        }
    }

    pub fn move_search_cursor(&mut self, delta: isize, selecting: bool) {
        move_horizontal(
            &self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
            delta,
            selecting,
        );
    }

    pub fn move_search_cursor_to(&mut self, offset: usize, selecting: bool) {
        text_move_to(
            &self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
            offset,
            selecting,
        );
    }

    pub fn move_search_cursor_to_edge(&mut self, end: bool, selecting: bool) {
        move_to_edge(
            &self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
            end,
            selecting,
        );
    }

    pub fn select_all_search(&mut self) {
        select_all(
            &self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
        );
    }

    pub fn selected_search_text(&self) -> String {
        selected_text(&self.search_query, self.search_cursor, self.search_anchor)
    }

    fn is_searching(&self) -> bool {
        !self.search_query.trim().is_empty()
    }

    /// The models the list shows: search matches from every agent while
    /// searching, otherwise the active tab's models.
    pub fn filtered_models(&self) -> Vec<&ModelEntry> {
        if self.is_searching() {
            let query = self.search_query.trim().to_lowercase();
            return self
                .models
                .iter()
                .filter(|m| {
                    m.matches(&self.search_query)
                        || self
                            .agent(&m.agent)
                            .is_some_and(|a| a.name.to_lowercase().contains(&query))
                })
                .collect();
        }
        match &self.rail {
            PickerRail::Favorites => self
                .models
                .iter()
                .filter(|m| self.favorite_models.contains(&Self::favorite_key_of(m)))
                .collect(),
            PickerRail::Agent(agent) => self.models.iter().filter(|m| &m.agent == agent).collect(),
        }
    }

    fn rows(&self) -> Vec<ModelPickerRow> {
        let filtered = self
            .filtered_models()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        self.rows_for_entries(&filtered)
    }

    /// Group heading for a model: its provider inside one agent's tab, its
    /// agent (and provider, when the agent serves several) across agents.
    fn group_label(&self, model: &ModelEntry, across_agents: bool) -> String {
        let provider = provider_group_label(&model.provider, &self.custom_base_url);
        if !across_agents {
            return provider;
        }
        let agent = self
            .agent(&model.agent)
            .map(|a| a.name.clone())
            .unwrap_or_else(|| model.agent.clone());
        let multi_provider = self
            .models
            .iter()
            .any(|m| m.agent == model.agent && m.provider.trim() != model.provider.trim());
        if multi_provider && provider != agent {
            format!("{agent} · {provider}")
        } else {
            agent
        }
    }

    /// Headings appear only when the list mixes several groups.
    fn rows_for_entries(&self, models: &[ModelEntry]) -> Vec<ModelPickerRow> {
        let across_agents = self.is_searching() || self.rail == PickerRail::Favorites;
        let labels: Vec<String> = models
            .iter()
            .map(|m| self.group_label(m, across_agents))
            .collect();
        let grouped = labels.iter().any(|label| Some(label) != labels.first());
        let mut rows = Vec::with_capacity(models.len() + 4);
        let mut current: Option<&str> = None;
        for (index, label) in labels.iter().enumerate() {
            if grouped && current != Some(label.as_str()) {
                current = Some(label.as_str());
                rows.push(ModelPickerRow::Provider(label.clone()));
            }
            rows.push(ModelPickerRow::Model(index));
        }
        rows
    }

    fn highlighted_row_index(&self) -> Option<usize> {
        self.rows().iter().position(
            |row| matches!(row, ModelPickerRow::Model(index) if *index == self.highlighted_index),
        )
    }

    fn scroll_highlighted_into_view(&self) {
        if let Some(index) = self.highlighted_row_index() {
            self.scroll_handle
                .scroll_to_item(index, ScrollStrategy::Center);
        }
    }

    fn scroll_to_top(&self) {
        self.scroll_handle
            .scroll_to_item_strict(0, ScrollStrategy::Top);
    }

    fn can_navigate(&self) -> bool {
        self.is_ready() || self.is_searching()
    }

    /// Move selection highlight up.
    pub fn move_up(&mut self) {
        let total = self.filtered_models().len();
        if self.can_navigate() && total > 0 {
            self.highlighted_index = if self.highlighted_index == 0 {
                total - 1
            } else {
                self.highlighted_index - 1
            };
            self.scroll_highlighted_into_view();
        }
    }

    /// Move selection highlight down.
    pub fn move_down(&mut self) {
        let total = self.filtered_models().len();
        if self.can_navigate() && total > 0 {
            self.highlighted_index = (self.highlighted_index + 1) % total;
            self.scroll_highlighted_into_view();
        }
    }

    fn move_to(&mut self, index: usize) {
        let total = self.filtered_models().len();
        if self.can_navigate() && total > 0 {
            self.highlighted_index = index.min(total - 1);
            self.scroll_highlighted_into_view();
        }
    }

    /// Step to the previous or next rail tab.
    pub fn move_rail(&mut self, delta: isize) {
        let rails = self.rails();
        let current = rails.iter().position(|r| r == &self.rail).unwrap_or(0) as isize;
        let next = (current + delta).rem_euclid(rails.len() as isize) as usize;
        self.rail = rails[next].clone();
        self.recompute_highlight();
    }

    /// Retrieve the currently highlighted model entry.
    pub fn highlighted_model(&self) -> Option<&ModelEntry> {
        let filtered = self.filtered_models();
        filtered.get(self.highlighted_index).copied()
    }

    /// Pick `model` if its agent allows it.
    fn pick(&mut self, model: ModelEntry) -> PickerEffect {
        if !self.model_selectable(&model) {
            return PickerEffect::None;
        }
        self.selected_model_id = model.id.clone();
        self.selected_provider = model.provider.clone();
        self.current_agent = model.agent.clone();
        PickerEffect::Select {
            agent: model.agent,
            model_id: model.id,
            provider: model.provider,
        }
    }

    /// Select the currently highlighted model and return its ID.
    pub fn select_highlighted(&mut self) -> Option<String> {
        match self.select_effect() {
            PickerEffect::Select { model_id, .. } => Some(model_id),
            _ => None,
        }
    }

    fn select_effect(&mut self) -> PickerEffect {
        if !self.can_navigate() {
            return PickerEffect::None;
        }
        match self.highlighted_model().cloned() {
            Some(model) => self.pick(model),
            None => PickerEffect::None,
        }
    }

    /// The model the reasoning column describes: the highlighted row, or the
    /// current model when its tab has nothing to highlight.
    pub fn focused_model(&self) -> Option<&ModelEntry> {
        self.highlighted_model().or_else(|| {
            (self.rail_agent() == self.current_agent)
                .then(|| self.models.iter().find(|model| self.is_selected(model)))
                .flatten()
        })
    }

    /// The reasoning levels for the right-hand column, if the focused model has any.
    pub fn reasoning_levels(&self) -> Option<ReasoningLevels> {
        let focused = self.focused_model();
        let agent = focused
            .map(|model| model.agent.as_str())
            .unwrap_or_else(|| self.rail_agent());
        // A live session's own reasoning option wins for its agent.
        if agent == self.current_agent {
            if let Some(row) = self
                .config_rows
                .iter()
                .find(|row| row.role == Some(ConfigOptionRole::Reasoning))
            {
                return Some(ReasoningLevels {
                    config_id: Some(row.id.clone()),
                    agent: None,
                    choices: config_choices(row),
                    current: row.current.clone(),
                });
            }
        }
        if agent == HEX_AGENT_ID {
            return self.builtin_reasoning.then(|| ReasoningLevels {
                config_id: None,
                agent: None,
                choices: REASONING_EFFORT_OPTIONS
                    .iter()
                    .map(|(value, _)| (value.to_string(), effort_label(value)))
                    .collect(),
                current: REASONING_EFFORT_OPTIONS[self.active_effort_index()]
                    .0
                    .to_string(),
            });
        }
        let model = focused.filter(|model| !model.efforts.is_empty())?;
        let saved = self
            .agent_efforts
            .get(&model.agent)
            .filter(|value| model.efforts.contains(value));
        let current = saved
            .or(model.default_effort.as_ref())
            .or(model.efforts.first())
            .cloned()
            .unwrap_or_default();
        Some(ReasoningLevels {
            config_id: None,
            agent: Some(model.agent.clone()),
            choices: model
                .efforts
                .iter()
                .map(|value| (value.clone(), effort_label(value)))
                .collect(),
            current,
        })
    }

    /// Session options for the footer: everything but the model and reasoning.
    pub fn footer_rows(&self) -> Vec<&ConfigOptionRow> {
        self.config_rows
            .iter()
            .filter(|row| row.role != Some(ConfigOptionRole::Reasoning) && row.id != "model")
            .collect()
    }

    fn effort_effect(levels: &ReasoningLevels, value: String) -> PickerEffect {
        match (&levels.config_id, &levels.agent) {
            (Some(id), _) => PickerEffect::Config {
                id: id.clone(),
                value,
            },
            (None, Some(agent)) => PickerEffect::AgentEffort {
                agent: agent.clone(),
                value,
            },
            (None, None) => PickerEffect::Effort(value),
        }
    }

    /// Step the reasoning level up or down (Tab / Shift-Tab).
    pub fn step_reasoning(&mut self, delta: isize) -> PickerEffect {
        let Some(levels) = self.reasoning_levels() else {
            return PickerEffect::None;
        };
        let current = levels
            .choices
            .iter()
            .position(|(value, _)| *value == levels.current)
            .unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, levels.choices.len() as isize - 1) as usize;
        if next as isize == current {
            return PickerEffect::None;
        }
        let value = levels.choices[next].0.clone();
        self.interact(PickerInteraction::Effort(value))
    }

    /// Apply a click inside the picker and report what the owner must do.
    pub fn interact(&mut self, interaction: PickerInteraction) -> PickerEffect {
        match interaction {
            PickerInteraction::Pick(model) => self.pick(model),
            PickerInteraction::Rail(rail) => {
                self.rail = rail;
                self.search_query.clear();
                self.search_cursor = 0;
                self.search_anchor = 0;
                self.recompute_highlight();
                PickerEffect::None
            }
            PickerInteraction::Side(side) => {
                self.side = if self.side == side {
                    PickerSide::Reasoning
                } else {
                    side
                };
                PickerEffect::None
            }
            PickerInteraction::Effort(value) => {
                let Some(levels) = self.reasoning_levels() else {
                    return PickerEffect::None;
                };
                match (&levels.config_id, &levels.agent) {
                    (Some(id), _) => self.set_config_current(&id.clone(), &value),
                    (None, Some(agent)) => {
                        self.agent_efforts.insert(agent.clone(), value.clone());
                    }
                    (None, None) => self.reasoning_effort = value.clone(),
                }
                Self::effort_effect(&levels, value)
            }
            PickerInteraction::Config { id, value } => {
                self.set_config_current(&id, &value);
                self.side = PickerSide::Reasoning;
                PickerEffect::Config { id, value }
            }
        }
    }

    fn set_config_current(&mut self, id: &str, value: &str) {
        if let Some(row) = self.config_rows.iter_mut().find(|row| row.id == id) {
            row.current = value.to_string();
        }
    }

    /// Handle a key while the picker is open. `None` means the key is not the
    /// picker's; `Some(effect)` means it was consumed.
    pub fn handle_key(&mut self, key: &str) -> Option<PickerEffect> {
        let lower = key.to_lowercase();
        let searching = self.is_searching();
        let effect = match lower.as_str() {
            "up" | "arrowup" => {
                self.move_up();
                PickerEffect::None
            }
            "down" | "arrowdown" => {
                self.move_down();
                PickerEffect::None
            }
            "home" => {
                self.move_to(0);
                PickerEffect::None
            }
            "end" => {
                let total = self.filtered_models().len();
                self.move_to(total.saturating_sub(1));
                PickerEffect::None
            }
            "left" | "arrowleft" if searching => {
                self.move_search_cursor(-1, false);
                PickerEffect::None
            }
            "right" | "arrowright" if searching => {
                self.move_search_cursor(1, false);
                PickerEffect::None
            }
            "left" | "arrowleft" => {
                self.move_rail(-1);
                PickerEffect::None
            }
            "right" | "arrowright" => {
                self.move_rail(1);
                PickerEffect::None
            }
            "enter" => self.select_effect(),
            "tab" => self.step_reasoning(1),
            "shift-tab" => self.step_reasoning(-1),
            other => {
                let digit = other
                    .strip_prefix("cmd-")
                    .or_else(|| other.strip_prefix("ctrl-"))
                    .and_then(|rest| rest.parse::<usize>().ok())
                    .filter(|n| (1..=9).contains(n))?;
                if !self.can_navigate() || digit > self.filtered_models().len() {
                    return Some(PickerEffect::None);
                }
                self.highlighted_index = digit - 1;
                self.select_effect()
            }
        };
        Some(effect)
    }

    /// Whether the right-hand column is shown.
    pub fn shows_side(&self) -> bool {
        match &self.side {
            // Kept while browsing models without levels so the card doesn't jump.
            PickerSide::Reasoning => self.builtin_reasoning || self.reasoning_levels().is_some(),
            PickerSide::Option(_) => true,
        }
    }

    /// Card width for the current state (narrower without the side column).
    pub fn card_width(&self) -> f32 {
        if self.shows_side() {
            MODEL_PICKER_CARD_WIDTH
        } else {
            MODEL_PICKER_RAIL_WIDTH + MODEL_PICKER_LIST_WIDTH
        }
    }

    /// Height of everything but the list: search header plus footer.
    pub fn chrome_height(&self) -> f32 {
        MODEL_PICKER_HEADER_HEIGHT
            + if !self.footer_rows().is_empty() {
                MODEL_PICKER_FOOTER_HEIGHT
            } else {
                0.0
            }
    }

    /// Short model name for the reasoning header, e.g. `Opus 5.5`.
    fn short_model_name(&self) -> String {
        let raw = match self.focused_model() {
            Some(model) => model.display_label(),
            // Another agent's empty tab: the current model isn't on show.
            None if self.rail_agent() != self.current_agent => return String::new(),
            None => model_display_name(
                &self.selected_model_id,
                &self.selected_provider,
                &self.models,
            ),
        };
        let name = model_display_parts(&raw).name;
        name.strip_prefix("Claude ").unwrap_or(&name).to_string()
    }

    /// Render the model picker popover card (legacy entrypoint forwarding to `render_with_actions`).
    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_select: ModelSelectHandler,
        on_retry: ModelRetryHandler,
    ) -> Div {
        self.render_with_actions(
            theme,
            motion,
            ModelPickerActions {
                on_select: Some(on_select),
                on_retry: Some(on_retry),
                ..Default::default()
            },
        )
    }

    /// Render the picker: provider rail, model list, reasoning column, footer.
    pub fn render_with_actions(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        actions: ModelPickerActions,
    ) -> Div {
        let list_height = actions
            .max_list_height
            .unwrap_or(MODEL_PICKER_LIST_HEIGHT)
            .clamp(140.0, MODEL_PICKER_LIST_HEIGHT);
        let mut main = div()
            .w(px(MODEL_PICKER_LIST_WIDTH))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(self.render_search(theme, &actions));
        if let Some(warning) = self.warning() {
            main = main.child(
                div()
                    .flex_none()
                    .px_3()
                    .py_1p5()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(format!("Some providers didn't answer: {warning}")),
            );
        }
        main = main.child(self.render_body(theme, motion, &actions));

        let mut columns = div()
            .w_full()
            .h(px(list_height + MODEL_PICKER_HEADER_HEIGHT))
            .flex()
            .flex_row();
        columns = columns.child(self.render_rail(theme, &actions));
        columns = columns.child(main);
        if self.shows_side() {
            columns = columns.child(self.render_side(theme, &actions));
        }

        let mut card = div()
            .debug_selector(|| "modal_card_scroll".to_string())
            .w(px(self.card_width()))
            .max_w_full()
            .flex()
            .flex_col()
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .overflow_hidden()
            .child(columns);
        if !self.footer_rows().is_empty() {
            card = card.child(self.render_footer(theme, &actions));
        }
        card
    }

    fn render_search(&self, theme: &HermesTheme, actions: &ModelPickerActions) -> Div {
        let mut search_input = div().flex_1().min_w_0().child(
            input_content(
                &self.search_query,
                self.search_cursor,
                self.search_anchor,
                "Search models…",
                false,
                true,
                theme,
            )
            .flex_1()
            .min_w_0()
            .text_size(theme.font(13.0)),
        );
        if let Some(handle) = &actions.input_focus_handle {
            search_input = search_input.track_focus(handle);
        }
        let mut header = div()
            .flex_none()
            .h(px(MODEL_PICKER_HEADER_HEIGHT))
            .mx(theme.space(8.0))
            .px(theme.space(6.0))
            .flex()
            .items_center()
            .gap_2()
            .border_b_1()
            .border_color(theme.accent_blue())
            .child(icon_svg("search", 14.0).text_color(theme.mockup_text_dim))
            .child(search_input);
        if let Some(on_refresh) = actions.on_refresh.clone() {
            header = header.child(
                div()
                    .id("model_picker_refresh")
                    .debug_selector(|| "model_picker_refresh".to_string())
                    .cursor_pointer()
                    .size(px(22.0))
                    .rounded(px(crate::theme::RadiusTokens::SM))
                    .flex()
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(theme.mockup_hover))
                    .tooltip(crate::ui::pill::text_tooltip("Refresh models"))
                    .on_click(move |event, window, cx| on_refresh(event, window, cx))
                    .child(icon_svg("refresh", 12.0).text_color(if self.is_refreshing {
                        theme.accent_blue()
                    } else {
                        theme.mockup_text_dim
                    })),
            );
        }
        header
    }

    fn render_rail(&self, theme: &HermesTheme, actions: &ModelPickerActions) -> Stateful<Div> {
        let mut rail = div()
            .id("model_picker_rail_scroll")
            .debug_selector(|| "model_picker_rail".to_string())
            .overflow_y_scroll()
            .w(px(MODEL_PICKER_RAIL_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.space(4.0))
            .py(theme.space(6.0))
            .bg(theme.mockup_canvas)
            .border_r_1()
            .border_color(theme.mockup_border);
        let searching = self.is_searching();
        for (index, tab) in self.rails().into_iter().enumerate() {
            let active = !searching && tab == self.rail;
            let (selector, tooltip, icon) = match &tab {
                PickerRail::Favorites => (
                    "model_rail_favorites".to_string(),
                    "Favorites".to_string(),
                    icon_svg("star-fill", 16.0)
                        .text_color(if active {
                            theme.mockup_text_bright
                        } else {
                            theme.mockup_text_dim
                        })
                        .into_any_element(),
                ),
                PickerRail::Agent(id) => {
                    let agent = self.agent(id);
                    let name = agent.map(|a| a.name.clone()).unwrap_or_else(|| id.clone());
                    let muted = agent.is_some_and(|a| !a.selectable());
                    (
                        format!("model_rail_{}", selector_slug(id)),
                        agent.map(PickerAgent::tooltip).unwrap_or(name.clone()),
                        render_agent_brand_icon(id, &name, theme, 18.0, muted).into_any_element(),
                    )
                }
            };
            let dimmed = match &tab {
                PickerRail::Agent(id) => self.agent(id).is_some_and(|a| !a.installed),
                PickerRail::Favorites => false,
            };
            let debug = selector.clone();
            let mut item = div()
                .id(SharedString::from(selector))
                .debug_selector(move || debug.clone())
                .relative()
                .size(px(36.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .cursor_pointer()
                .flex_none()
                .when(active, |s| s.bg(theme.mockup_seg_active))
                .when(!active, |s| s.opacity(if dimmed { 0.4 } else { 0.78 }))
                .hover(|s| s.bg(theme.mockup_hover).opacity(1.0))
                .tooltip(crate::ui::pill::text_tooltip(tooltip))
                .child(icon);
            if active {
                item = item.child(
                    div()
                        .absolute()
                        .right(px(-6.0))
                        .top(px(9.0))
                        .w(px(3.0))
                        .h(px(18.0))
                        .rounded_full()
                        .bg(theme.accent_blue()),
                );
            }
            if let Some(on_interact) = actions.on_interact.clone() {
                item = item.on_click(move |_, window, cx| {
                    on_interact(PickerInteraction::Rail(tab.clone()), window, cx);
                });
            }
            rail = rail.child(item);
            if index == 0 {
                rail = rail.child(
                    div()
                        .w(px(28.0))
                        .h(px(1.0))
                        .my(theme.space(2.0))
                        .bg(theme.mockup_border),
                );
            }
        }
        rail
    }

    fn render_body(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        actions: &ModelPickerActions,
    ) -> Div {
        let filtered = self
            .filtered_models()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        let retry_button = |label: String| {
            let mut btn = div()
                .id("model_picker_retry")
                .debug_selector(|| "model_picker_retry".to_string())
                .cursor_pointer()
                .px_3()
                .py_1p5()
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .bg(theme.mockup_hover)
                .border_1()
                .border_color(theme.mockup_border_strong)
                .text_size(theme.font(12.0))
                .text_color(theme.mockup_text_bright)
                .child(label);
            if let Some(cb) = actions.on_retry.clone() {
                btn = btn.on_click(move |event, window, cx| cb(event, window, cx));
            }
            btn
        };
        if !self.is_searching() {
            if let PickerRail::Agent(id) = &self.rail {
                if let Some(agent) = self.agent(id).filter(|a| !a.installed) {
                    return render_picker_message(
                        format!("{} isn't installed", agent.name),
                        if agent.install_hint.is_empty() {
                            "Install it, then reopen the picker.".to_string()
                        } else {
                            format!("{}, then reopen the picker.", agent.install_hint)
                        },
                        None,
                        theme,
                    );
                }
            }
        }
        let status = if self.is_searching() {
            ModelPickerStatus::Ready
        } else {
            self.status()
        };
        match &status {
            ModelPickerStatus::Loading => render_picker_message(
                "Loading models…",
                "Asking the providers set up for this session.".to_string(),
                None,
                theme,
            ),
            ModelPickerStatus::Error(message) => render_picker_message(
                "Couldn't load models",
                message.clone(),
                Some(retry_button("Try again".to_string())),
                theme,
            ),
            ModelPickerStatus::Notice {
                title,
                message,
                retry_label,
            } => render_picker_message(
                title.clone(),
                message.clone(),
                (!retry_label.is_empty()).then(|| retry_button(retry_label.clone())),
                theme,
            ),
            ModelPickerStatus::Ready if filtered.is_empty() => {
                let (title, detail) = if self.is_searching() {
                    (
                        "No models found",
                        format!("Nothing matches \"{}\".", self.search_query.trim()),
                    )
                } else if self.rail == PickerRail::Favorites {
                    (
                        "No favorites yet",
                        "Star a model to pin it here.".to_string(),
                    )
                } else {
                    (
                        "No models",
                        "The backend reported no models for this provider.".to_string(),
                    )
                };
                render_picker_message(title, detail, None, theme)
            }
            ModelPickerStatus::Ready => self.render_list(filtered, theme, motion, actions),
        }
    }

    fn render_list(
        &self,
        models: Vec<ModelEntry>,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        actions: &ModelPickerActions,
    ) -> Div {
        let pad = theme.space(6.0);
        let theme = theme.clone();
        let rows = self.rows_for_entries(&models);
        let highlighted_index = self.highlighted_index;
        let selected: Vec<bool> = models.iter().map(|m| self.is_selected(m)).collect();
        let favorite: Vec<bool> = models
            .iter()
            .map(|m| self.favorite_models.contains(&Self::favorite_key_of(m)))
            .collect();
        let locked: Vec<bool> = models.iter().map(|m| !self.model_selectable(m)).collect();
        let scroll_handle = self.scroll_handle.clone();
        let motion_owner = motion.owner;
        let actions = actions.clone();
        let list = uniform_list(
            "model_picker_rows",
            rows.len(),
            move |range, _window, cx| {
                let motion = ModalMotion {
                    owner: motion_owner,
                    cx,
                };
                range
                    .map(|row_index| match &rows[row_index] {
                        ModelPickerRow::Provider(label) => {
                            render_provider_row(label, &theme).into_any_element()
                        }
                        ModelPickerRow::Model(index) => render_model_row(
                            &models[*index],
                            *index,
                            ModelRowState {
                                selected: selected[*index],
                                highlighted: *index == highlighted_index,
                                favorite: favorite[*index],
                                locked: locked[*index],
                            },
                            &theme,
                            motion,
                            &actions,
                        )
                        .into_any_element(),
                    })
                    .collect::<Vec<_>>()
            },
        )
        .track_scroll(scroll_handle)
        .w_full()
        .h_full();

        // Headers and rows share fixed-height slots so GPUI can virtualize them.
        let mut wrap = div()
            .debug_selector(|| "model_picker_list".to_string())
            .w_full()
            .flex_1()
            .min_h_0()
            .px(pad)
            .py(pad)
            .overflow_hidden()
            .occlude()
            .child(list);
        wrap.interactivity()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation());
        wrap
    }

    fn render_side(&self, theme: &HermesTheme, actions: &ModelPickerActions) -> Div {
        let (title, trailing, option_id, choices, current, make): (
            String,
            String,
            Option<String>,
            Vec<(String, String)>,
            String,
            Box<dyn Fn(String) -> PickerInteraction>,
        ) = match &self.side {
            PickerSide::Option(id) => {
                let Some(row) = self.config_rows.iter().find(|row| &row.id == id) else {
                    return div();
                };
                let id = row.id.clone();
                (
                    row.label.clone(),
                    String::new(),
                    Some(row.id.clone()),
                    config_choices(row),
                    row.current.clone(),
                    Box::new(move |value| PickerInteraction::Config {
                        id: id.clone(),
                        value,
                    }),
                )
            }
            PickerSide::Reasoning => {
                let Some(levels) = self.reasoning_levels() else {
                    return self.render_side_frame(
                        theme,
                        "Reasoning".to_string(),
                        self.short_model_name(),
                        div()
                            .p(theme.space(16.0))
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text_dim)
                            .child("No reasoning levels for this model."),
                    );
                };
                (
                    "Reasoning".to_string(),
                    self.short_model_name(),
                    levels.config_id.clone(),
                    levels.choices,
                    levels.current,
                    Box::new(PickerInteraction::Effort),
                )
            }
        };
        let builtin = option_id.is_none();
        let side_id = match &self.side {
            PickerSide::Option(id) => selector_slug(id),
            PickerSide::Reasoning => "reasoning".to_string(),
        };

        let mut list = div()
            .flex()
            .flex_col()
            .gap(theme.space(2.0))
            .p(theme.space(6.0))
            .debug_selector(move || format!("model_picker_side_{side_id}"));
        for (value, label) in choices {
            let active = value == current;
            let selector = match &option_id {
                None => format!("effort_opt_{value}"),
                Some(id) => format!(
                    "config_pick_{}_{}",
                    selector_slug(id),
                    selector_slug(&value)
                ),
            };
            let debug = selector.clone();
            let mut row = div()
                .id(SharedString::from(selector))
                .debug_selector(move || debug.clone())
                .h(px(MODEL_PICKER_ROW_HEIGHT))
                .px(theme.space(10.0))
                .flex()
                .items_center()
                .justify_between()
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .cursor_pointer()
                .hover(|s| s.bg(theme.mockup_hover))
                .text_size(theme.font(13.0))
                .text_color(if active {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text
                })
                .child(label)
                .when(active, |row| {
                    row.child(icon_svg("check", 14.0).text_color(theme.mockup_text_bright))
                });
            if builtin {
                row = row.tooltip(crate::ui::pill::text_tooltip(reasoning_effort_description(
                    &value,
                )));
            }
            if let Some(on_interact) = actions.on_interact.clone() {
                let interaction = make(value.clone());
                row = row.on_click(move |_, window, cx| {
                    on_interact(interaction.clone(), window, cx);
                });
            }
            list = list.child(row);
        }

        self.render_side_frame(theme, title, trailing, list)
    }

    /// The side column's shell: a header with `title` and `trailing`, over `body`.
    fn render_side_frame(
        &self,
        theme: &HermesTheme,
        title: String,
        trailing: String,
        body: Div,
    ) -> Div {
        div()
            .w(px(MODEL_PICKER_SIDE_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme.mockup_border)
            .child(
                div()
                    .flex_none()
                    .h(px(MODEL_PICKER_HEADER_HEIGHT))
                    .mx(theme.space(8.0))
                    .px(theme.space(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .child(
                        div()
                            .text_size(theme.font(13.0))
                            .text_color(theme.mockup_text_muted)
                            .child(title),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text_dim)
                            .child(trailing),
                    ),
            )
            .child(
                div()
                    .id("model_picker_side_scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
    }

    fn render_footer(&self, theme: &HermesTheme, actions: &ModelPickerActions) -> Div {
        let mut segments = div().flex().items_center().gap(theme.space(6.0)).min_w_0();
        let mut menus = div()
            .ml_auto()
            .flex()
            .items_center()
            .gap(theme.space(4.0))
            .min_w_0();
        for row in self.footer_rows() {
            let choices = config_choices(row);
            let is_menu = row.role == Some(ConfigOptionRole::Mode)
                || (row.kind != ConfigOptionKind::Boolean && choices.len() > 3);
            if is_menu {
                let open = self.side == PickerSide::Option(row.id.clone());
                let label = choices
                    .iter()
                    .find(|(value, _)| *value == row.current)
                    .map(|(_, label)| label.clone())
                    .unwrap_or_else(|| row.current.clone());
                let selector = format!("picker_footer_{}", selector_slug(&row.id));
                let debug = selector.clone();
                let mut chip = div()
                    .id(SharedString::from(selector))
                    .debug_selector(move || debug.clone())
                    .h(px(26.0))
                    .px(theme.space(8.0))
                    .flex()
                    .items_center()
                    .gap(theme.space(6.0))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .cursor_pointer()
                    .text_size(theme.font(12.0))
                    .text_color(if open {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text_muted
                    })
                    .when(open, |s| s.bg(theme.mockup_seg_active))
                    .hover(|s| s.bg(theme.mockup_hover))
                    .tooltip(crate::ui::pill::text_tooltip(row.label.clone()))
                    .when(row.role == Some(ConfigOptionRole::Mode), |s| {
                        s.child(icon_svg("shield", 14.0).text_color(theme.mockup_text_dim))
                    })
                    .child(div().truncate().child(label))
                    .child(
                        icon_svg(if open { "chevron-down" } else { "chevron-up" }, 12.0)
                            .text_color(theme.mockup_text_dim),
                    );
                if let Some(on_interact) = actions.on_interact.clone() {
                    let side = PickerSide::Option(row.id.clone());
                    chip = chip.on_click(move |_, window, cx| {
                        on_interact(PickerInteraction::Side(side.clone()), window, cx);
                    });
                }
                menus = menus.child(chip);
                continue;
            }

            let options: Vec<(String, String)> = if row.kind == ConfigOptionKind::Boolean {
                vec![
                    ("false".to_string(), "Standard".to_string()),
                    ("true".to_string(), row.label.clone()),
                ]
            } else {
                choices
            };
            let mut group = div()
                .id(SharedString::from(format!(
                    "picker_option_{}",
                    selector_slug(&row.id)
                )))
                .flex()
                .items_center()
                .gap(theme.space(2.0))
                .p(theme.space(2.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .border_1()
                .border_color(theme.mockup_border);
            for (value, label) in options {
                let active = value == row.current;
                let selector = format!(
                    "config_pick_{}_{}",
                    selector_slug(&row.id),
                    selector_slug(&value)
                );
                let debug = selector.clone();
                let mut seg = div()
                    .id(SharedString::from(selector))
                    .debug_selector(move || debug.clone())
                    .h(px(22.0))
                    .px(theme.space(9.0))
                    .flex()
                    .items_center()
                    .rounded(px(crate::theme::RadiusTokens::SM))
                    .cursor_pointer()
                    .text_size(theme.font(12.0))
                    .text_color(if active {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text_dim
                    })
                    .when(active, |s| s.bg(theme.mockup_seg_active))
                    .hover(|s| s.text_color(theme.mockup_text_bright))
                    .child(label);
                if let Some(on_interact) = actions.on_interact.clone() {
                    let id = row.id.clone();
                    seg = seg.on_click(move |_, window, cx| {
                        on_interact(
                            PickerInteraction::Config {
                                id: id.clone(),
                                value: value.clone(),
                            },
                            window,
                            cx,
                        );
                    });
                }
                group = group.child(seg);
            }
            if let Some(description) = row.description.clone() {
                group = group.tooltip(crate::ui::pill::text_tooltip(description));
            }
            segments = segments.child(group);
        }

        div()
            .debug_selector(|| "model_picker_footer".to_string())
            .h(px(MODEL_PICKER_FOOTER_HEIGHT))
            .flex_none()
            .px(theme.space(8.0))
            .flex()
            .items_center()
            .gap(theme.space(6.0))
            .bg(theme.mockup_canvas)
            .border_t_1()
            .border_color(theme.mockup_border)
            .child(segments)
            .child(menus)
    }
}

/// `(value, label)` pairs for a config option; booleans become Off / On.
/// Display label for a reasoning effort id.
fn effort_label(value: &str) -> String {
    match value {
        "xhigh" => "Extra high".to_string(),
        other => REASONING_EFFORT_OPTIONS
            .iter()
            .find(|(id, _)| *id == other)
            .map(|(_, label)| label.to_string())
            .unwrap_or_else(|| other.to_string()),
    }
}

fn config_choices(row: &ConfigOptionRow) -> Vec<(String, String)> {
    if row.kind == ConfigOptionKind::Boolean {
        return vec![
            ("false".to_string(), "Off".to_string()),
            ("true".to_string(), "On".to_string()),
        ];
    }
    row.choices
        .iter()
        .map(|choice| (choice.value.clone(), choice.label.clone()))
        .collect()
}

fn selector_slug(value: &str) -> String {
    value.replace(['.', ':', '/', ' '], "_")
}

fn provider_group_label(provider: &str, custom_base_url: &str) -> String {
    let trimmed = provider.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower == "favorites" {
        return "Favorites".to_string();
    }
    if (lower == "custom" || lower == "custom_openai" || lower == "custom-openai")
        && !custom_base_url.trim().is_empty()
    {
        if let Some(host) = extract_endpoint_host(custom_base_url) {
            return host.to_ascii_uppercase();
        }
    }
    trimmed.to_string()
}

fn extract_endpoint_host(url: &str) -> Option<String> {
    let rest = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))?;
    let host_port = rest.split('/').next()?;
    let host = host_port.split(':').next()?.trim();
    (!host.is_empty()).then(|| host.to_string())
}

fn model_row_id(model: &ModelEntry) -> SharedString {
    SharedString::from(format!("model_row_{}_{}", model.id, model.provider))
}

fn render_provider_row(provider: &str, theme: &HermesTheme) -> Div {
    div()
        .h(px(MODEL_PICKER_ROW_HEIGHT))
        .w_full()
        .px(theme.space(10.0))
        .pt(theme.space(8.0))
        .flex()
        .items_center()
        .text_size(theme.font(11.5))
        .text_color(theme.mockup_text_dim)
        .child(provider.to_string())
}

#[derive(Clone, Copy)]
struct ModelRowState {
    selected: bool,
    highlighted: bool,
    favorite: bool,
    /// The model's agent can't be picked here; shown dimmed.
    locked: bool,
}

/// The credit multiplier in an agent's model blurb: `0.40x` from Qoder's
/// `Reasoning · Vision · New · 0.40x Credit`.
pub fn credit_multiplier(description: &str) -> Option<String> {
    description.split(['·', ' ']).find_map(|part| {
        let number = part.trim().strip_suffix(['x', '×'])?;
        number.parse::<f64>().ok()?;
        Some(format!("{number}x"))
    })
}

fn render_model_row(
    model: &ModelEntry,
    index: usize,
    state: ModelRowState,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    actions: &ModelPickerActions,
) -> Stateful<Div> {
    let model_id = model.id.clone();
    let model_provider = model.provider.clone();
    let parts = model_display_parts(&model.display_label());
    let has_latest = parts.tags.iter().any(|tag| tag == "Latest")
        || model.id.to_ascii_lowercase().ends_with("latest");
    let has_free = parts.tags.iter().any(|tag| tag == "Free")
        || model.id.to_ascii_lowercase().ends_with(":free");
    let variant_label: Vec<&str> = parts
        .tags
        .iter()
        .map(String::as_str)
        .filter(|tag| !matches!(*tag, "Free" | "Latest"))
        .collect();
    let group = SharedString::from(format!("model_row_group_{index}"));

    let badge = |text: &'static str, fg: Rgba, bg: Rgba| {
        div()
            .flex_none()
            .px(theme.space(4.0))
            .rounded(px(crate::theme::RadiusTokens::XS))
            .bg(bg)
            .text_size(theme.font(11.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(fg)
            .child(text)
    };

    let mut left = div()
        .flex()
        .items_center()
        .gap(theme.space(9.0))
        .min_w_0()
        .flex_1()
        // Match on the name too: agents like Qoder use opaque ids (`kmodel`).
        .child(render_model_brand_icon(
            &model.provider,
            &format!("{} {}", model.id, model.display_name),
            theme,
            15.0,
        ))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.font(13.5))
                .text_color(if state.selected || state.highlighted {
                    theme.mockup_text_bright
                } else {
                    theme.mockup_text
                })
                .child(parts.name.clone()),
        );
    if state.selected {
        left = left.child(icon_svg("check", 14.0).text_color(theme.mockup_text_muted));
    }
    if !variant_label.is_empty() {
        left = left.child(
            div()
                .flex_none()
                .text_size(theme.font(12.0))
                .text_color(theme.mockup_text_dim)
                .child(variant_label.join(" · ")),
        );
    }
    if has_free {
        left = left.child(badge("FREE", theme.sage_fg(), theme.sage_bg()));
    }
    if has_latest {
        left = left.child(badge("NEW", theme.mockup_text_dim, theme.mockup_hover));
    }
    if model.is_local {
        left = left.child(badge("LOCAL", theme.sage_fg(), theme.sage_bg()));
    }
    let mut star_btn = div()
        .id(SharedString::from(format!("model_star_{index}")))
        .debug_selector(move || format!("model_star_{index}"))
        .size(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::theme::RadiusTokens::XS))
        .cursor_pointer()
        .hover(|s| s.bg(theme.mockup_seg_active))
        .tooltip(crate::ui::pill::text_tooltip(if state.favorite {
            "Remove from favorites"
        } else {
            "Add to favorites"
        }))
        .child(if state.favorite {
            icon_svg("star-fill", 14.0).text_color(theme.warning_amber())
        } else {
            icon_svg("star", 14.0).text_color(theme.mockup_text_dim)
        });
    if !state.favorite {
        star_btn = star_btn
            .opacity(0.0)
            .group_hover(group.clone(), |s| s.opacity(1.0));
    }
    if let Some(on_toggle_fav) = actions.on_toggle_favorite.clone() {
        let fav_id = ModelPickerModal::favorite_key_of(model);
        star_btn = star_btn.on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_toggle_fav(fav_id.clone(), event, window, cx);
        });
    }

    let mut right = div()
        .flex()
        .items_center()
        .gap(theme.space(6.0))
        .flex_none()
        .child(star_btn);
    if let Some(cost) = &model.cost {
        let free = cost.trim_end_matches('x').parse::<f64>() == Ok(0.0);
        let debug = format!("model_cost_{index}");
        right = right.child(
            div()
                .id(SharedString::from(debug.clone()))
                .debug_selector(move || debug.clone())
                .text_size(theme.font(12.0))
                .text_color(if free {
                    theme.sage_fg()
                } else {
                    theme.mockup_text_dim
                })
                .child(cost.clone())
                .tooltip(crate::ui::pill::text_tooltip(format!(
                    "Uses {cost} credits per request"
                ))),
        );
    }

    let mut row = div()
        .h_full()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap_2()
        .px(theme.space(10.0))
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .when(state.highlighted, |s| s.bg(theme.mockup_hover))
        .hover(|s| s.bg(theme.mockup_hover))
        .child(left)
        .child(right);
    if state.highlighted {
        row = modal_press(row, "model_picker_selected_press", motion);
    }

    let mut item = div()
        .id(model_row_id(model))
        .debug_selector(move || format!("model_{index}"))
        .group(group)
        .h(px(MODEL_PICKER_ROW_HEIGHT))
        .w_full()
        .child(row);
    if state.locked {
        item = item.opacity(0.45);
    } else {
        item = item.cursor_pointer();
        if let Some(on_interact) = actions.on_interact.clone() {
            let picked = model.clone();
            item = item.on_click(move |_, window, cx| {
                on_interact(PickerInteraction::Pick(picked.clone()), window, cx)
            });
        } else if let Some(cb) = actions.on_select.clone() {
            item = item.on_click(move |event, window, cx| {
                cb(model_id.clone(), model_provider.clone(), event, window, cx)
            });
        }
    }
    item
}

fn render_picker_message(
    title: impl Into<String>,
    detail: String,
    action: Option<Stateful<Div>>,
    theme: &HermesTheme,
) -> Div {
    let title = title.into();
    let mut message = div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2()
        .px_6()
        .text_center()
        .child(
            div()
                .text_size(theme.font(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.mockup_text_bright)
                .child(title),
        )
        .child(
            div()
                .max_w_full()
                .text_size(theme.font(11.5))
                .text_color(theme.mockup_text_dim)
                .child(detail),
        );
    if let Some(action) = action {
        message = message.child(action.mt_2());
    }
    message
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::modals::settings::{ConfigOptionChoice, ConfigOptionRole};
    use core::prelude::v1::test;

    fn catalog() -> Vec<ModelEntry> {
        vec![
            ModelEntry::new("gpt-4o", "GPT-4o", "OpenAI", false),
            ModelEntry::new("o3-mini", "o3-mini", "OpenAI", false),
            ModelEntry::new("qwen2.5-coder-32b", "Qwen (Ollama)", "Local", true),
        ]
    }

    fn choice(value: &str, label: &str) -> ConfigOptionChoice {
        ConfigOptionChoice {
            value: value.to_string(),
            label: label.to_string(),
            description: None,
        }
    }

    fn option(
        id: &str,
        kind: ConfigOptionKind,
        role: Option<ConfigOptionRole>,
        current: &str,
        choices: Vec<ConfigOptionChoice>,
    ) -> ConfigOptionRow {
        ConfigOptionRow {
            id: id.into(),
            label: id.into(),
            description: None,
            current: current.into(),
            choices,
            kind,
            role,
        }
    }

    fn claude_models() -> Vec<ModelEntry> {
        vec![
            ModelEntry::new("opus", "Claude Opus 5.5", "Claude Code", false).with_efforts(
                vec!["low".into(), "medium".into(), "max".into()],
                Some("medium".into()),
            ),
            ModelEntry::new("sonnet", "Claude Sonnet 5.5", "Claude Code", false),
        ]
    }

    /// HEX (two providers), Claude Code, and an uninstalled OpenCode.
    fn multi_agent(in_chat: bool) -> ModelPickerModal {
        let mut claude = PickerAgent::new("claude-native", "Claude Code");
        if in_chat {
            claude.locked_reason = Some("This chat runs on HEX Agent.".into());
        }
        let mut opencode = PickerAgent::new("opencode", "OpenCode");
        opencode.installed = false;
        opencode.install_hint = "npm i -g opencode-ai".into();
        opencode.status = ModelPickerStatus::Ready;
        let mut picker = ModelPickerModal::for_agents(
            vec![
                PickerAgent::new(HEX_AGENT_ID, "HEX Agent"),
                claude,
                opencode,
            ],
            HEX_AGENT_ID,
            "gpt-4o",
            "OpenAI",
        );
        picker.set_agent_catalog(HEX_AGENT_ID, catalog(), None);
        picker.set_agent_catalog("claude-native", claude_models(), None);
        picker
    }

    #[test]
    fn rail_lists_every_agent_and_opens_on_the_current_one() {
        let picker = multi_agent(false);
        assert_eq!(
            picker.rails(),
            vec![
                PickerRail::Favorites,
                PickerRail::Agent(HEX_AGENT_ID.into()),
                PickerRail::Agent("claude-native".into()),
                PickerRail::Agent("opencode".into()),
            ]
        );
        assert_eq!(picker.rail, PickerRail::Agent(HEX_AGENT_ID.into()));
        assert_eq!(picker.filtered_models().len(), 3);
        assert_eq!(picker.highlighted_model().unwrap().id, "gpt-4o");
        // HEX serves two providers, so its tab groups by provider.
        assert_eq!(
            picker.rows(),
            vec![
                ModelPickerRow::Provider("OpenAI".into()),
                ModelPickerRow::Model(0),
                ModelPickerRow::Model(1),
                ModelPickerRow::Provider("Local".into()),
                ModelPickerRow::Model(2),
            ]
        );
        assert!(picker.models.iter().all(|m| !m.agent.is_empty()));
    }

    #[test]
    fn agents_load_lazily_by_tab_and_search() {
        let mut picker = ModelPickerModal::for_agents(
            vec![
                PickerAgent::new(HEX_AGENT_ID, "HEX Agent"),
                PickerAgent::new("claude-native", "Claude Code"),
                PickerAgent::new("codex", "Codex"),
            ],
            HEX_AGENT_ID,
            "",
            "",
        );
        picker.mark_requested(HEX_AGENT_ID);
        assert!(picker.take_agents_to_load().is_empty());
        picker.interact(PickerInteraction::Rail(PickerRail::Agent("codex".into())));
        assert_eq!(picker.take_agents_to_load(), vec!["codex".to_string()]);
        assert!(picker.take_agents_to_load().is_empty(), "only once");
        picker.set_search("x");
        assert_eq!(
            picker.take_agents_to_load(),
            vec!["claude-native".to_string()]
        );
    }

    #[test]
    fn each_agent_loads_and_fails_on_its_own() {
        let mut picker = multi_agent(false);
        picker.set_agent_notice(
            "claude-native",
            "Claude Code needs sign-in",
            "Run login",
            "",
        );
        assert!(picker.is_ready(), "HEX tab is unaffected");
        assert_eq!(picker.models.len(), 3);
        picker.interact(PickerInteraction::Rail(PickerRail::Agent(
            "claude-native".into(),
        )));
        assert!(!picker.is_ready());
        assert_eq!(picker.error().as_deref(), Some("Run login"));
        assert_eq!(picker.handle_key("enter"), Some(PickerEffect::None));
    }

    #[test]
    fn picking_another_agents_model_reports_that_agent() {
        let mut picker = multi_agent(false);
        picker.handle_key("right");
        assert_eq!(picker.rail, PickerRail::Agent("claude-native".into()));
        assert_eq!(
            picker.rows(),
            vec![ModelPickerRow::Model(0), ModelPickerRow::Model(1)]
        );
        assert_eq!(
            picker.handle_key("cmd-2"),
            Some(PickerEffect::Select {
                agent: "claude-native".into(),
                model_id: "sonnet".into(),
                provider: "Claude Code".into(),
            })
        );
        assert_eq!(picker.current_agent, "claude-native");
    }

    #[test]
    fn other_agents_are_locked_inside_a_chat() {
        let mut picker = multi_agent(true);
        let sonnet = picker
            .models
            .iter()
            .find(|m| m.id == "sonnet")
            .cloned()
            .unwrap();
        assert_eq!(
            picker.interact(PickerInteraction::Pick(sonnet)),
            PickerEffect::None
        );
        assert_eq!(picker.current_agent, HEX_AGENT_ID);
        assert!(picker
            .agent("claude-native")
            .unwrap()
            .tooltip()
            .contains("This chat runs on"));
        // The current agent still picks normally.
        picker.handle_key("down");
        assert!(matches!(
            picker.handle_key("enter"),
            Some(PickerEffect::Select { agent, .. }) if agent == HEX_AGENT_ID
        ));
    }

    #[test]
    fn uninstalled_agents_show_but_hold_no_models() {
        let mut picker = multi_agent(false);
        picker.interact(PickerInteraction::Rail(PickerRail::Agent(
            "opencode".into(),
        )));
        assert!(picker.filtered_models().is_empty());
        let opencode = picker.agent("opencode").unwrap();
        assert!(!opencode.selectable());
        assert!(opencode.tooltip().contains("npm i -g opencode-ai"));
    }

    #[test]
    fn search_spans_every_agent_with_headings() {
        let mut picker = multi_agent(false);
        picker.set_search("o");
        let labels: Vec<_> = picker
            .rows()
            .into_iter()
            .filter_map(|row| match row {
                ModelPickerRow::Provider(label) => Some(label),
                ModelPickerRow::Model(_) => None,
            })
            .collect();
        assert_eq!(
            labels,
            vec!["HEX Agent · OpenAI", "HEX Agent · Local", "Claude Code"]
        );
        picker.set_search("claude code");
        assert_eq!(picker.filtered_models().len(), 2, "agent names match too");
        // While searching, arrows edit the query instead of switching tabs.
        picker.handle_key("left");
        assert_eq!(picker.search_cursor, "claude code".len() - 1);
        assert_eq!(picker.rail, PickerRail::Agent(HEX_AGENT_ID.into()));
    }

    #[test]
    fn number_shortcuts_pick_the_nth_visible_model() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", catalog());
        assert_eq!(
            picker.handle_key("cmd-2"),
            Some(PickerEffect::Select {
                agent: HEX_AGENT_ID.into(),
                model_id: "o3-mini".into(),
                provider: "OpenAI".into()
            })
        );
        assert_eq!(picker.handle_key("cmd-9"), Some(PickerEffect::None));
        assert_eq!(picker.handle_key("cmd-0"), None);
        assert_eq!(picker.handle_key("x"), None);
    }

    #[test]
    fn favorites_are_keyed_by_agent() {
        let mut picker = multi_agent(false);
        assert_eq!(favorite_key(HEX_AGENT_ID, "gpt-4o"), "gpt-4o");
        assert_eq!(favorite_key("claude-native", "opus"), "claude-native::opus");
        picker.toggle_favorite("qwen2.5-coder-32b");
        picker.toggle_favorite("claude-native::opus");
        picker.interact(PickerInteraction::Rail(PickerRail::Favorites));
        let ids: Vec<_> = picker
            .filtered_models()
            .iter()
            .map(|m| m.id.clone())
            .collect();
        assert_eq!(ids, vec!["qwen2.5-coder-32b", "opus"]);
        assert_eq!(
            picker.rows()[0],
            ModelPickerRow::Provider("HEX Agent · Local".into())
        );
        picker.toggle_favorite("claude-native::opus");
        picker.toggle_favorite("qwen2.5-coder-32b");
        assert!(picker.filtered_models().is_empty());
        assert_eq!(picker.highlighted_model(), None);
    }

    #[test]
    fn duplicate_ids_keep_their_provider() {
        let models = vec![
            ModelEntry::new("shared-id", "Cloud Shared", "OpenAI", false),
            ModelEntry::new("shared-id", "Local Shared", "Local", true),
        ];
        let picker = ModelPickerModal::new("shared-id", "Local", models.clone());
        assert_eq!(
            picker.highlighted_model().unwrap().display_label(),
            "Local Shared"
        );
        assert_ne!(model_row_id(&models[0]), model_row_id(&models[1]));
    }

    #[test]
    fn loading_and_error_states_cannot_select_stale_models() {
        let mut picker = ModelPickerModal::loading("gpt-4o", "OpenAI", 7, Some("ses_1".into()));
        assert!(picker.is_loading());
        assert_eq!(picker.handle_key("enter"), Some(PickerEffect::None));

        picker.set_search("o3");
        picker.set_catalog(
            catalog(),
            "o3-mini",
            "OpenAI",
            Some("Local probe timed out".into()),
        );
        assert!(picker.is_ready());
        assert_eq!(picker.highlighted_model().unwrap().id, "o3-mini");
        assert_eq!(picker.warning(), Some("Local probe timed out"));

        picker.set_search("");
        picker.set_error("Provider unavailable");
        assert_eq!(picker.error().as_deref(), Some("Provider unavailable"));
        assert_eq!(picker.handle_key("enter"), Some(PickerEffect::None));
        assert!(picker.models.is_empty());
    }

    #[test]
    fn empty_catalog_selects_nothing() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", Vec::new());
        assert_eq!(picker.handle_key("enter"), Some(PickerEffect::None));
        assert_eq!(picker.selected_model_id, "gpt-4o");
    }

    #[test]
    fn keyboard_navigation_scrolls_virtual_rows() {
        let models: Vec<_> = (0..30)
            .map(|i| ModelEntry::new(format!("m{i}"), format!("Model {i}"), "OpenAI", false))
            .collect();
        let mut picker = ModelPickerModal::new("m0", "OpenAI", models);
        picker.handle_key("end");
        assert_eq!(picker.highlighted_index, 29);
        assert_eq!(picker.scroll_handle.logical_scroll_top_index(), 29);
        picker.handle_key("home");
        assert_eq!(picker.highlighted_index, 0);
        assert_eq!(picker.scroll_handle.logical_scroll_top_index(), 0);
    }

    #[test]
    fn custom_endpoint_rail_uses_host_label() {
        assert_eq!(
            provider_group_label("custom", "https://api.example.ai/v1"),
            "API.EXAMPLE.AI"
        );
        assert_eq!(provider_group_label("OpenAI", ""), "OpenAI");
    }

    #[test]
    fn builtin_reasoning_steps_and_reports_effort() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", catalog()).with_preferences(
            HashSet::new(),
            "xhigh",
            "",
        );
        let levels = picker.reasoning_levels().unwrap();
        assert_eq!(levels.current, "xhigh");
        assert_eq!(levels.choices.len(), REASONING_EFFORT_OPTIONS.len());
        assert!(picker.shows_side());
        assert_eq!(picker.card_width(), MODEL_PICKER_CARD_WIDTH);

        assert_eq!(
            picker.handle_key("tab"),
            Some(PickerEffect::Effort("max".into()))
        );
        assert_eq!(picker.handle_key("tab"), Some(PickerEffect::None));
        assert_eq!(
            picker.handle_key("shift-tab"),
            Some(PickerEffect::Effort("xhigh".into()))
        );
        assert_eq!(
            picker.interact(PickerInteraction::Effort("low".into())),
            PickerEffect::Effort("low".into())
        );
        assert_eq!(picker.reasoning_effort, "low");
    }

    #[test]
    fn agent_options_drive_reasoning_column_and_footer() {
        let mut picker = ModelPickerModal::loading("sonnet", "Claude", 1, None);
        picker.set_config_rows(vec![
            option(
                "effort",
                ConfigOptionKind::Select,
                Some(ConfigOptionRole::Reasoning),
                "low",
                vec![choice("low", "Low"), choice("high", "High")],
            ),
            option(
                "permission",
                ConfigOptionKind::Select,
                Some(ConfigOptionRole::Mode),
                "default",
                vec![choice("default", "Ask"), choice("bypass", "Full access")],
            ),
            option("fast", ConfigOptionKind::Boolean, None, "false", Vec::new()),
            option("model", ConfigOptionKind::Select, None, "a", Vec::new()),
        ]);
        picker.set_catalog(
            vec![ModelEntry::new("sonnet", "Sonnet", "Claude", false)],
            "sonnet",
            "Claude",
            None,
        );
        let footer: Vec<_> = picker.footer_rows().iter().map(|r| r.id.clone()).collect();
        assert_eq!(footer, vec!["permission", "fast"]);
        assert_eq!(
            picker.chrome_height(),
            MODEL_PICKER_HEADER_HEIGHT + MODEL_PICKER_FOOTER_HEIGHT
        );

        assert_eq!(
            picker.handle_key("tab"),
            Some(PickerEffect::Config {
                id: "effort".into(),
                value: "high".into()
            })
        );
        assert_eq!(picker.reasoning_levels().unwrap().current, "high");

        picker.interact(PickerInteraction::Side(PickerSide::Option(
            "permission".into(),
        )));
        assert_eq!(picker.side, PickerSide::Option("permission".into()));
        assert_eq!(
            picker.interact(PickerInteraction::Config {
                id: "permission".into(),
                value: "bypass".into()
            }),
            PickerEffect::Config {
                id: "permission".into(),
                value: "bypass".into()
            }
        );
        assert_eq!(picker.side, PickerSide::Reasoning);
        assert_eq!(picker.config_rows[1].current, "bypass");

        // A second click on an open option chip closes it again.
        picker.interact(PickerInteraction::Side(PickerSide::Option("fast".into())));
        picker.interact(PickerInteraction::Side(PickerSide::Option("fast".into())));
        assert_eq!(picker.side, PickerSide::Reasoning);
    }

    #[test]
    fn reasoning_column_follows_the_highlighted_model() {
        let mut picker = multi_agent(false).with_preferences(HashSet::new(), "high", "");
        // HEX models get the built-in levels.
        let levels = picker.reasoning_levels().unwrap();
        assert_eq!(levels.choices.len(), REASONING_EFFORT_OPTIONS.len());
        assert_eq!(levels.agent, None);

        // Claude's Opus lists its own levels and starts on its default.
        picker.interact(PickerInteraction::Rail(PickerRail::Agent(
            "claude-native".into(),
        )));
        let levels = picker.reasoning_levels().unwrap();
        let values: Vec<_> = levels.choices.iter().map(|(v, _)| v.as_str()).collect();
        assert_eq!(values, ["low", "medium", "max"]);
        assert_eq!(levels.current, "medium");
        assert_eq!(picker.short_model_name(), "Opus 5.5");

        // Choosing a level saves it for that agent, not for HEX.
        assert_eq!(
            picker.handle_key("tab"),
            Some(PickerEffect::AgentEffort {
                agent: "claude-native".into(),
                value: "max".into()
            })
        );
        assert_eq!(picker.reasoning_levels().unwrap().current, "max");
        assert_eq!(picker.reasoning_effort, "high");

        // Sonnet lists no levels: the column stays, empty, so the card keeps its width.
        picker.move_down();
        assert!(picker.reasoning_levels().is_none());
        assert!(picker.shows_side());
        assert_eq!(picker.card_width(), MODEL_PICKER_CARD_WIDTH);

        // An uninstalled tab with no models has nothing to describe.
        picker.interact(PickerInteraction::Rail(PickerRail::Agent(
            "opencode".into(),
        )));
        assert!(picker.reasoning_levels().is_none());
        assert_eq!(picker.short_model_name(), "");
    }

    #[test]
    fn saved_agent_effort_outside_the_models_levels_falls_back_to_default() {
        let mut efforts = HashMap::new();
        efforts.insert("claude-native".to_string(), "xhigh".to_string());
        let mut picker = multi_agent(false)
            .with_preferences(HashSet::new(), "high", "")
            .with_agent_efforts(efforts);
        picker.interact(PickerInteraction::Rail(PickerRail::Agent(
            "claude-native".into(),
        )));
        assert_eq!(picker.reasoning_levels().unwrap().current, "medium");
    }

    #[test]
    fn saved_models_show_at_once_then_refresh_in_the_background() {
        let mut picker = multi_agent(false);
        picker.set_agent_catalog_cached(
            "qoder",
            vec![ModelEntry::new("kmodel", "Kimi", "Qoder", false)],
        );
        assert!(!picker.take_agents_to_load().contains(&"qoder".to_string()));

        // Opening its tab shows the saved list and asks for a refresh once.
        picker.interact(PickerInteraction::Rail(PickerRail::Agent("qoder".into())));
        assert_eq!(picker.filtered_models().len(), 1);
        assert_eq!(picker.take_agents_to_load(), vec!["qoder".to_string()]);
        assert!(picker.take_agents_to_load().is_empty());

        // A failed refresh keeps the saved list and says so.
        picker.set_agent_refresh_failed("qoder", "timed out");
        assert_eq!(picker.filtered_models().len(), 1);
        assert!(picker.warning().unwrap().contains("timed out"));

        // Without saved models, the failure is the tab's message.
        picker.set_agent_refresh_failed("codex", "boom");
        assert!(matches!(
            picker.agent("codex").unwrap().status,
            ModelPickerStatus::Error(_)
        ));

        // A successful refresh replaces the list and clears the flag.
        picker.set_agent_catalog_cached(
            "qoder",
            vec![ModelEntry::new("kmodel", "Kimi", "Qoder", false)],
        );
        picker.set_agent_catalog("qoder", Vec::new(), None);
        assert!(!picker.agent("qoder").unwrap().stale);
    }

    #[test]
    fn credit_multiplier_reads_qoders_model_blurb() {
        assert_eq!(
            credit_multiplier("Reasoning · Vision · New · 0.40x Credit").as_deref(),
            Some("0.40x")
        );
        assert_eq!(
            credit_multiplier("Vision · 0.00x Credit").as_deref(),
            Some("0.00x")
        );
        assert_eq!(credit_multiplier("Reasoning · Vision"), None);
        assert_eq!(credit_multiplier("x · Max"), None);
    }

    #[test]
    fn no_reasoning_means_no_side_column() {
        let picker = ModelPickerModal::new("gpt-4o", "OpenAI", catalog());
        assert!(picker.reasoning_levels().is_none());
        assert!(!picker.shows_side());
        assert_eq!(
            picker.card_width(),
            MODEL_PICKER_RAIL_WIDTH + MODEL_PICKER_LIST_WIDTH
        );
        assert_eq!(picker.chrome_height(), MODEL_PICKER_HEADER_HEIGHT);
    }

    #[test]
    fn reasoning_effort_options_match_backend_values() {
        use crate::ui::model_pill::format_reasoning_effort_label;
        let values: Vec<&str> = REASONING_EFFORT_OPTIONS.iter().map(|(v, _)| *v).collect();
        assert_eq!(
            values,
            vec!["none", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
        for (value, label) in REASONING_EFFORT_OPTIONS {
            assert_eq!(format_reasoning_effort_label(value), Some(label));
            assert!(!reasoning_effort_short_label(value).is_empty());
            assert!(!reasoning_effort_description(value).is_empty());
        }
    }
}
