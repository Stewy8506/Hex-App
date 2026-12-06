//! Model picker modal overlay backed by the live backend catalog (B32).
//!
//! Entries come from `session/models` — the models the configured providers
//! actually serve. No hardcoded catalog, no invented context limits or tiers:
//! - Searchable list grouped by provider
//! - Honest Local / Cloud origin tag per entry
//! - Selection checkmark and keyboard navigation (Up, Down, Enter, Esc)

use std::collections::HashSet;
use std::rc::Rc;

use gpui::prelude::FluentBuilder;
use gpui::*;
use serde::{Deserialize, Serialize};

use crate::theme::{HermesTheme, MockupTypeScale, SpaceTokens};
use crate::ui::icon_svg;
use crate::ui::modals::settings::{ConfigOptionKind, ConfigOptionRow};
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text,
    move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};
use crate::ui::model_pill::{
    clean_model_display_label, model_display_parts, render_model_brand_icon,
};

pub const MODEL_PICKER_CARD_WIDTH: f32 = 340.0;
pub const MODEL_PICKER_ROW_HEIGHT: f32 = 34.0;
pub const MODEL_PICKER_HEADER_HEIGHT: f32 = 26.0;
pub const MODEL_PICKER_LIST_HEIGHT: f32 = 340.0;
pub const EFFORT_CARD_WIDTH: f32 = 264.0;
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

/// Active popover stage when opening the model selector from the composer pill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ModelPickerStage {
    /// Stage 1: Compact Codex-style effort slider + `<model name> >` switcher trigger.
    Effort,
    /// Stage 2: Searchable full model catalog list.
    #[default]
    Models,
    /// Stage 3: Session config options reported by the active ACP agent.
    Config,
}

/// Model entry representation in the picker dialog.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelEntry {
    pub id: String,
    pub display_name: String,
    pub provider: String,
    pub is_local: bool,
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
        }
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
pub type ModelStageSwitchHandler = Rc<dyn Fn(ModelPickerStage, &ClickEvent, &mut Window, &mut App)>;
pub type ModelEffortSelectHandler =
    Rc<dyn Fn(String, String, String, &ClickEvent, &mut Window, &mut App)>;
pub type ModelEffortHoverHandler = Rc<dyn Fn(Option<usize>, &mut Window, &mut App)>;
pub type ModelEffortDragStartHandler = Rc<dyn Fn(&MouseDownEvent, &mut Window, &mut App)>;

/// Optional interactive callbacks for the model/effort popover.
#[derive(Clone, Default)]
pub struct ModelPickerActions {
    pub on_select: Option<ModelSelectHandler>,
    pub on_retry: Option<ModelRetryHandler>,
    pub on_refresh: Option<ModelRetryHandler>,
    pub on_toggle_favorite: Option<ModelFavoriteHandler>,
    pub on_switch_stage: Option<ModelStageSwitchHandler>,
    pub on_select_effort: Option<ModelEffortSelectHandler>,
    pub on_hover_effort: Option<ModelEffortHoverHandler>,
    pub on_effort_drag_start: Option<ModelEffortDragStartHandler>,
    pub effort_track_bounds: Option<Rc<std::cell::Cell<Option<Bounds<Pixels>>>>>,
    pub drag_effort_t: Option<f32>,
    pub max_list_height: Option<f32>,
    pub input_focus_handle: Option<FocusHandle>,
}

/// Model Picker popover state and rendering.
#[derive(Debug, Clone)]
pub struct ModelPickerModal {
    pub models: Vec<ModelEntry>,
    pub selected_model_id: String,
    pub selected_provider: String,
    pub highlighted_index: usize,
    pub search_query: String,
    pub search_cursor: usize,
    pub search_anchor: usize,
    pub status: ModelPickerStatus,
    pub request_id: u64,
    pub session_id: Option<String>,
    pub warning: Option<String>,
    pub favorite_models: HashSet<String>,
    pub reasoning_effort: String,
    pub hovered_effort: Option<usize>,
    pub custom_base_url: String,
    pub stage: ModelPickerStage,
    /// Session config options shown in the Config stage.
    pub config_rows: Vec<ConfigOptionRow>,
    pub config_highlight: usize,
    pending_config: Option<(String, String)>,
    pub is_refreshing: bool,
    scroll_handle: UniformListScrollHandle,
}

impl PartialEq for ModelPickerModal {
    fn eq(&self, other: &Self) -> bool {
        self.models == other.models
            && self.selected_model_id == other.selected_model_id
            && self.selected_provider == other.selected_provider
            && self.highlighted_index == other.highlighted_index
            && self.search_query == other.search_query
            && self.search_cursor == other.search_cursor
            && self.search_anchor == other.search_anchor
            && self.status == other.status
            && self.request_id == other.request_id
            && self.session_id == other.session_id
            && self.warning == other.warning
            && self.favorite_models == other.favorite_models
            && self.reasoning_effort == other.reasoning_effort
            && self.hovered_effort == other.hovered_effort
            && self.custom_base_url == other.custom_base_url
            && self.stage == other.stage
            && self.config_rows == other.config_rows
            && self.config_highlight == other.config_highlight
            && self.pending_config == other.pending_config
            && self.is_refreshing == other.is_refreshing
    }
}

impl ModelPickerModal {
    /// Create a picker over the live backend catalog, highlighting the active model.
    pub fn new(
        current_model: impl Into<String>,
        current_provider: impl Into<String>,
        models: Vec<ModelEntry>,
    ) -> Self {
        let selected_model_id = current_model.into();
        let selected_provider = current_provider.into();
        let highlighted_index = models
            .iter()
            .position(|m| {
                m.id == selected_model_id
                    && (selected_provider.trim().is_empty()
                        || m.provider.trim() == selected_provider.trim())
            })
            .unwrap_or(0);
        let picker = Self {
            models,
            selected_model_id,
            selected_provider,
            highlighted_index,
            search_query: String::new(),
            search_cursor: 0,
            search_anchor: 0,
            status: ModelPickerStatus::Ready,
            request_id: 0,
            session_id: None,
            warning: None,
            favorite_models: HashSet::new(),
            reasoning_effort: String::new(),
            hovered_effort: None,
            custom_base_url: String::new(),
            stage: ModelPickerStage::Models,
            config_rows: Vec::new(),
            config_highlight: 0,
            pending_config: None,
            is_refreshing: false,
            scroll_handle: UniformListScrollHandle::new(),
        };
        picker.scroll_highlighted_into_view();
        picker
    }

    pub fn loading(
        current_model: impl Into<String>,
        current_provider: impl Into<String>,
        request_id: u64,
        session_id: Option<String>,
    ) -> Self {
        Self {
            models: Vec::new(),
            selected_model_id: current_model.into(),
            selected_provider: current_provider.into(),
            highlighted_index: 0,
            search_query: String::new(),
            search_cursor: 0,
            search_anchor: 0,
            status: ModelPickerStatus::Loading,
            request_id,
            session_id,
            warning: None,
            favorite_models: HashSet::new(),
            reasoning_effort: String::new(),
            hovered_effort: None,
            custom_base_url: String::new(),
            stage: ModelPickerStage::Models,
            config_rows: Vec::new(),
            config_highlight: 0,
            pending_config: None,
            is_refreshing: true,
            scroll_handle: UniformListScrollHandle::new(),
        }
    }

    pub fn with_stage(mut self, stage: ModelPickerStage) -> Self {
        self.stage = stage;
        self
    }

    pub fn set_stage(&mut self, stage: ModelPickerStage) {
        self.stage = stage;
        self.hovered_effort = None;
        if stage == ModelPickerStage::Models {
            self.recompute_highlight();
        }
    }

    /// Replaces the session config options shown in the Config stage.
    pub fn set_config_rows(&mut self, rows: Vec<ConfigOptionRow>) {
        self.config_rows = rows;
        self.config_highlight = self
            .config_highlight
            .min(self.config_rows.len().saturating_sub(1));
    }

    /// Drains a config change requested from the Config stage.
    pub fn take_pending_config(&mut self) -> Option<(String, String)> {
        self.pending_config.take()
    }

    fn config_values(row: &ConfigOptionRow) -> Vec<String> {
        if row.kind == ConfigOptionKind::Boolean {
            vec!["true".to_string(), "false".to_string()]
        } else {
            row.choices
                .iter()
                .map(|choice| choice.value.clone())
                .collect()
        }
    }

    fn cycle_config_choice(&mut self, delta: isize) {
        let Some(row) = self.config_rows.get_mut(self.config_highlight) else {
            return;
        };
        let values = Self::config_values(row);
        if values.is_empty() {
            return;
        }
        let current = values
            .iter()
            .position(|value| value == &row.current)
            .unwrap_or(0);
        let next = (current as isize + delta).rem_euclid(values.len() as isize) as usize;
        row.current = values[next].clone();
    }

    fn apply_highlighted_config(&mut self) {
        let Some(row) = self.config_rows.get(self.config_highlight) else {
            return;
        };
        self.pending_config = Some((row.id.clone(), row.current.clone()));
    }

    /// Resolve the current reasoning effort index in `REASONING_EFFORT_OPTIONS`.
    pub fn active_effort_index(&self) -> usize {
        let norm = self.reasoning_effort.trim().to_ascii_lowercase();
        REASONING_EFFORT_OPTIONS
            .iter()
            .position(|(v, _)| *v == norm)
            .unwrap_or(3)
    }

    /// Step the reasoning effort via keyboard navigation and return the newly chosen effort value.
    pub fn step_effort(&mut self, key: &str) -> Option<String> {
        let current = self.active_effort_index();
        let next = match key.to_ascii_lowercase().as_str() {
            "left" | "arrowleft" => current.saturating_sub(1),
            "right" | "arrowright" => (current + 1).min(REASONING_EFFORT_OPTIONS.len() - 1),
            "home" => 0,
            "end" => REASONING_EFFORT_OPTIONS.len() - 1,
            _ => return None,
        };
        if next == current {
            return None;
        }
        let value = REASONING_EFFORT_OPTIONS[next].0.to_string();
        self.reasoning_effort = value.clone();
        self.hovered_effort = None;
        Some(value)
    }

    pub fn with_preferences(
        mut self,
        favorites: HashSet<String>,
        reasoning_effort: impl Into<String>,
        custom_base_url: impl Into<String>,
    ) -> Self {
        self.favorite_models = favorites;
        self.reasoning_effort = reasoning_effort.into();
        self.custom_base_url = custom_base_url.into();
        self.recompute_highlight();
        self
    }

    fn recompute_highlight(&mut self) {
        self.highlighted_index = self
            .filtered_models()
            .iter()
            .position(|model| {
                model.id == self.selected_model_id
                    && (self.selected_provider.trim().is_empty()
                        || model.provider.trim() == self.selected_provider.trim())
            })
            .unwrap_or(0);
        self.scroll_highlighted_into_view();
    }

    pub fn is_favorite(&self, model_id: &str) -> bool {
        self.favorite_models.contains(model_id)
    }

    pub fn toggle_favorite(&mut self, model_id: &str) -> bool {
        let added = if self.favorite_models.contains(model_id) {
            self.favorite_models.remove(model_id);
            false
        } else {
            self.favorite_models.insert(model_id.to_string());
            true
        };
        self.recompute_highlight();
        added
    }

    pub fn is_loading(&self) -> bool {
        matches!(self.status, ModelPickerStatus::Loading)
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.status, ModelPickerStatus::Ready)
    }

    pub fn error(&self) -> Option<&str> {
        match &self.status {
            ModelPickerStatus::Error(message) => Some(message),
            ModelPickerStatus::Notice { message, .. } => Some(message),
            _ => None,
        }
    }

    pub fn set_catalog(
        &mut self,
        models: Vec<ModelEntry>,
        active_model: impl Into<String>,
        active_provider: impl Into<String>,
        warning: Option<String>,
    ) {
        self.models = models;
        let active_model = active_model.into();
        let active_provider = active_provider.into();
        if !active_model.trim().is_empty() {
            self.selected_model_id = active_model;
            self.selected_provider = active_provider;
        }
        self.warning = warning;
        self.status = ModelPickerStatus::Ready;
        self.is_refreshing = false;
        self.recompute_highlight();
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.models.clear();
        self.warning = None;
        self.status = ModelPickerStatus::Error(message.into());
        self.is_refreshing = false;
        self.highlighted_index = 0;
        self.scroll_to_top();
    }

    pub fn set_notice(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        retry_label: impl Into<String>,
    ) {
        self.models.clear();
        self.warning = None;
        self.status = ModelPickerStatus::Notice {
            title: title.into(),
            message: message.into(),
            retry_label: retry_label.into(),
        };
        self.is_refreshing = false;
        self.highlighted_index = 0;
        self.scroll_to_top();
    }

    /// Set search filter query.
    pub fn set_search(&mut self, query: impl Into<String>) {
        self.search_query = query.into();
        self.search_cursor = self.search_query.len();
        self.search_anchor = self.search_cursor;
        self.highlighted_index = 0;
        self.scroll_to_top();
    }

    pub fn push_search_char(&mut self, text: &str) {
        insert_text(
            &mut self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
            text,
        );
        self.highlighted_index = 0;
        self.scroll_to_top();
    }

    pub fn backspace_search(&mut self) {
        if text_backspace(
            &mut self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
        ) {
            self.highlighted_index = 0;
            self.scroll_to_top();
        }
    }

    pub fn delete_search(&mut self) {
        if text_delete(
            &mut self.search_query,
            &mut self.search_cursor,
            &mut self.search_anchor,
        ) {
            self.highlighted_index = 0;
            self.scroll_to_top();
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

    /// Return filtered models matching current query, pinning starred favorites first.
    pub fn filtered_models(&self) -> Vec<&ModelEntry> {
        let mut favs = Vec::new();
        let mut rest = Vec::new();
        for model in self.models.iter().filter(|m| m.matches(&self.search_query)) {
            if self.favorite_models.contains(&model.id) {
                favs.push(model);
            } else {
                rest.push(model);
            }
        }
        favs.extend(rest);
        favs
    }

    fn rows(&self) -> Vec<ModelPickerRow> {
        let filtered = self
            .filtered_models()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();
        self.rows_for_entries(&filtered)
    }

    fn rows_for(models: &[ModelEntry]) -> Vec<ModelPickerRow> {
        let mut rows = Vec::with_capacity(models.len() + 1);
        let mut current_provider = None;
        for (index, model) in models.iter().enumerate() {
            if current_provider.as_deref() != Some(model.provider.as_str()) {
                current_provider = Some(model.provider.clone());
                rows.push(ModelPickerRow::Provider(model.provider.clone()));
            }
            rows.push(ModelPickerRow::Model(index));
        }
        rows
    }

    fn rows_for_entries(&self, models: &[ModelEntry]) -> Vec<ModelPickerRow> {
        if self.favorite_models.is_empty() {
            return Self::rows_for(models);
        }
        let mut rows = Vec::with_capacity(models.len() + 2);
        let mut current_group: Option<String> = None;
        for (index, model) in models.iter().enumerate() {
            let group = if self.favorite_models.contains(&model.id) {
                "Favorites".to_string()
            } else {
                provider_group_label(&model.provider, &self.custom_base_url)
            };
            if current_group.as_deref() != Some(group.as_str()) {
                current_group = Some(group.clone());
                rows.push(ModelPickerRow::Provider(group));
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

    /// Move selection highlight up.
    pub fn move_up(&mut self) {
        let total = self.filtered_models().len();
        if self.is_ready() && total > 0 {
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
        if self.is_ready() && total > 0 {
            self.highlighted_index = (self.highlighted_index + 1) % total;
            self.scroll_highlighted_into_view();
        }
    }

    fn move_to(&mut self, index: usize) {
        let total = self.filtered_models().len();
        if self.is_ready() && total > 0 {
            self.highlighted_index = index.min(total - 1);
            self.scroll_highlighted_into_view();
        }
    }

    /// Retrieve the currently highlighted model entry.
    pub fn highlighted_model(&self) -> Option<&ModelEntry> {
        let filtered = self.filtered_models();
        filtered.get(self.highlighted_index).copied()
    }

    /// Select the currently highlighted model and return its ID.
    pub fn select_highlighted(&mut self) -> Option<String> {
        if !self.is_ready() {
            return None;
        }
        if let Some((id, provider)) = self
            .highlighted_model()
            .map(|model| (model.id.clone(), model.provider.clone()))
        {
            self.selected_model_id = id.clone();
            self.selected_provider = provider;
            Some(id)
        } else {
            None
        }
    }

    /// Handle keyboard input (Up, Down, Home, End, Enter, stage switch).
    pub fn handle_key(&mut self, key: &str) -> Option<String> {
        let lower = key.to_lowercase();
        if self.stage == ModelPickerStage::Config {
            match lower.as_str() {
                "up" | "arrowup" | "k" => {
                    self.config_highlight = self.config_highlight.saturating_sub(1);
                }
                "down" | "arrowdown" | "j"
                    if self.config_highlight + 1 < self.config_rows.len() =>
                {
                    self.config_highlight += 1;
                }
                "left" | "arrowleft" | "h" => self.cycle_config_choice(-1),
                "right" | "arrowright" | "l" => self.cycle_config_choice(1),
                "enter" | " " | "space" => self.apply_highlighted_config(),
                "tab" => self.set_stage(ModelPickerStage::Models),
                _ => {}
            }
            return None;
        }
        if self.stage == ModelPickerStage::Effort {
            match lower.as_str() {
                "enter" | "up" | "arrowup" | " " | "space" => {
                    self.set_stage(ModelPickerStage::Models);
                }
                _ => {}
            }
            return None;
        }
        match lower.as_str() {
            "up" | "arrowup" => {
                self.move_up();
                None
            }
            "down" | "arrowdown" => {
                self.move_down();
                None
            }
            "home" => {
                self.move_to(0);
                None
            }
            "end" => {
                let total = self.filtered_models().len();
                self.move_to(total.saturating_sub(1));
                None
            }
            "left" | "arrowleft" => {
                if self.search_query.is_empty() && self.is_ready() {
                    self.set_stage(ModelPickerStage::Effort);
                }
                None
            }
            "enter" => self.select_highlighted(),
            "tab" if !self.config_rows.is_empty() => {
                self.set_stage(ModelPickerStage::Config);
                None
            }
            _ => None,
        }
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

    /// Render the Codex-style two-stage popover:
    /// - `ModelPickerStage::Effort`: compact effort pill slider + `<model name> >` switcher.
    /// - `ModelPickerStage::Models`: searchable provider-grouped model catalog list.
    pub fn render_with_actions(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        actions: ModelPickerActions,
    ) -> Div {
        if self.stage == ModelPickerStage::Effort && self.status == ModelPickerStatus::Ready {
            return self.render_effort_card(theme, &actions);
        }
        if self.stage == ModelPickerStage::Config {
            return self.render_config_card(theme);
        }

        let filtered = self
            .filtered_models()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        let mut header = div()
            .flex()
            .items_center()
            .px_3()
            .py(theme.space(9.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .gap_2();
        if self.status == ModelPickerStatus::Ready {
            if let Some(on_switch) = actions.on_switch_stage.clone() {
                header = header.child(
                    div()
                        .id("model_picker_back_effort")
                        .debug_selector(|| "model_picker_back_effort".to_string())
                        .cursor_pointer()
                        .size(px(22.0))
                        .rounded(px(crate::theme::RadiusTokens::SM))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(theme.mockup_hover))
                        .on_click(move |event, window, cx| {
                            on_switch(ModelPickerStage::Effort, event, window, cx);
                        })
                        .child(icon_svg("arrow-left", 12.0).text_color(theme.mockup_text_dim)),
                );
            }
        }
        let mut search_input = div().flex_1().min_w_0().child(
            input_content(
                &self.search_query,
                self.search_cursor,
                self.search_anchor,
                "Filter models...",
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
        header = header
            .child(icon_svg("search", 14.0).text_color(theme.mockup_text_dim))
            .child(search_input);
        if let Some(on_refresh) = actions.on_refresh.clone() {
            let mut refresh_btn = div()
                .id("model_picker_refresh")
                .cursor_pointer()
                .size(px(22.0))
                .rounded(px(crate::theme::RadiusTokens::SM))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme.mockup_hover))
                .on_click(move |event, window, cx| on_refresh(event, window, cx))
                .child(icon_svg("refresh", 12.0).text_color(if self.is_refreshing {
                    theme.accent_blue()
                } else {
                    theme.mockup_text_dim
                }));
            if self.is_refreshing {
                refresh_btn = refresh_btn.opacity(0.75);
            }
            header = header.child(refresh_btn);
        }
        header = header.child(
            div()
                .px_1p5()
                .py_0p5()
                .rounded(px(crate::theme::RadiusTokens::XS))
                .bg(theme.mockup_hover)
                .border_1()
                .border_color(theme.mockup_border)
                .text_size(theme.font(11.0))
                .font_family(theme.typography.font_mono[0].clone())
                .text_color(theme.mockup_text_dim)
                .child("Esc"),
        );

        let list_height = actions
            .max_list_height
            .unwrap_or(MODEL_PICKER_LIST_HEIGHT)
            .clamp(140.0, MODEL_PICKER_LIST_HEIGHT);
        let mut card = div()
            .debug_selector(|| "modal_card_scroll".to_string())
            .w(px(MODEL_PICKER_CARD_WIDTH))
            .max_w_full()
            .max_h(px(list_height + 64.0))
            .flex()
            .flex_col()
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .overflow_hidden()
            .child(header);

        if let Some(warning) = &self.warning {
            card = card.child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child(format!("Partial catalog warning: {warning}")),
            );
        }

        let body = match &self.status {
            ModelPickerStatus::Loading => render_picker_message(
                "Loading model catalog…",
                "Querying the providers configured for this session.".to_string(),
                None,
                theme,
                list_height,
            ),
            ModelPickerStatus::Error(message) => {
                let on_retry = actions.on_retry.clone();
                let mut retry = div()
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
                    .child("Try again");
                if let Some(cb) = on_retry {
                    retry = retry.on_click(move |event, window, cx| cb(event, window, cx));
                }
                render_picker_message(
                    "Could not load models",
                    message.clone(),
                    Some(retry),
                    theme,
                    list_height,
                )
            }
            ModelPickerStatus::Notice {
                title,
                message,
                retry_label,
            } => {
                let on_retry = actions.on_retry.clone();
                let action_btn = if !retry_label.is_empty() {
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
                        .child(retry_label.clone());
                    if let Some(cb) = on_retry {
                        btn = btn.on_click(move |event, window, cx| cb(event, window, cx));
                    }
                    Some(btn)
                } else {
                    None
                };
                render_picker_message(
                    title.clone(),
                    message.clone(),
                    action_btn,
                    theme,
                    list_height,
                )
            }
            ModelPickerStatus::Ready if filtered.is_empty() => render_picker_message(
                "No models found",
                if self.search_query.is_empty() {
                    "The backend reported no available models.".to_string()
                } else {
                    format!("No matches for \"{}\"", self.search_query)
                },
                None,
                theme,
                list_height,
            ),
            ModelPickerStatus::Ready => {
                self.render_list(filtered, theme, motion, &actions, list_height)
            }
        };

        card.child(body)
    }

    fn render_config_card(&self, theme: &HermesTheme) -> Div {
        let mut card = div()
            .debug_selector(|| "model_picker_config".to_string())
            .w(px(MODEL_PICKER_CARD_WIDTH))
            .max_w_full()
            .rounded(px(crate::theme::RadiusTokens::SHELL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .p(theme.space(SpaceTokens::XXL))
            .flex()
            .flex_col()
            .gap(theme.space(SpaceTokens::MD));

        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.mockup_text_bright)
                        .child("Session options"),
                )
                .child(
                    div()
                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                        .text_color(theme.mockup_text_dim)
                        .child("Tab to close"),
                ),
        );

        if self.config_rows.is_empty() {
            return card.child(
                div()
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(theme.mockup_text_dim)
                    .child("This agent reports no configurable session options."),
            );
        }

        for (index, row) in self.config_rows.iter().enumerate() {
            let selected = index == self.config_highlight;
            let mut choices = div().flex().flex_wrap().gap(theme.space(SpaceTokens::XS));
            for value in Self::config_values(row) {
                let active = value == row.current;
                let choice = row.choices.iter().find(|choice| choice.value == value);
                let label = if row.kind == ConfigOptionKind::Boolean {
                    if value == "true" { "On" } else { "Off" }.to_string()
                } else {
                    choice
                        .map(|choice| choice.label.clone())
                        .unwrap_or_else(|| value.clone())
                };
                let selector = format!(
                    "config_pick_{}_{}",
                    row.id.replace(['.', ':', '/', ' '], "_"),
                    value.replace(['.', ':', '/', ' '], "_")
                );
                let debug_selector = selector.clone();
                let mut chip = div()
                    .id(gpui::SharedString::from(selector))
                    .debug_selector(move || debug_selector.clone())
                    .px(theme.space(SpaceTokens::SM))
                    .py(theme.space(SpaceTokens::XS))
                    .rounded(px(crate::theme::RadiusTokens::CHIP))
                    .border_1()
                    .border_color(if active {
                        theme.sage_fg()
                    } else {
                        theme.mockup_border
                    })
                    .bg(if active {
                        theme.mockup_pill
                    } else {
                        theme.transparent()
                    })
                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                    .text_color(if active {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text
                    })
                    .child(label);
                if let Some(description) = choice.and_then(|choice| choice.description.clone()) {
                    chip = chip.tooltip(crate::ui::pill::text_tooltip(description));
                }
                choices = choices.child(chip);
            }
            card = card.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(theme.space(SpaceTokens::XS))
                    .p(theme.space(SpaceTokens::SM))
                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                    .when(selected, |row| {
                        row.border_1()
                            .border_color(theme.accent_blue())
                            .bg(theme.mockup_row_hover)
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(theme.space(SpaceTokens::MD))
                            .child(
                                div()
                                    .text_size(theme.font(MockupTypeScale::ACTION_BAR_SIZE))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme.mockup_text)
                                    .child(row.label.clone()),
                            )
                            .child(
                                div()
                                    .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                    .text_color(theme.mockup_text_dim)
                                    .child(format!("id: {}", row.id)),
                            )
                            .when(row.role.is_some(), |line| {
                                line.child(
                                    div()
                                        .px(theme.space(SpaceTokens::SM))
                                        .py(theme.space(SpaceTokens::XS))
                                        .rounded(px(crate::theme::RadiusTokens::CHIP))
                                        .bg(theme.mockup_pill)
                                        .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                        .text_color(theme.accent_blue())
                                        .child(match row.role {
                                            Some(crate::ui::modals::settings::ConfigOptionRole::Reasoning) => {
                                                "reasoning"
                                            }
                                            Some(crate::ui::modals::settings::ConfigOptionRole::Mode) => {
                                                "mode"
                                            }
                                            None => "",
                                        }),
                                )
                            }),
                    )
                    .when(row.description.is_some(), |card| {
                        card.child(
                            div()
                                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                                .text_color(theme.mockup_text_dim)
                                .child(row.description.clone().unwrap_or_default()),
                        )
                    })
                    .child(choices),
            );
        }

        card.child(
            div()
                .text_size(theme.font(MockupTypeScale::HINT_SIZE))
                .text_color(theme.mockup_text_dim)
                .child("Up/Down select · Left/Right change · Enter apply"),
        )
    }

    fn render_effort_card(&self, theme: &HermesTheme, actions: &ModelPickerActions) -> Div {
        let active_idx = self.active_effort_index();
        let max_idx = (REASONING_EFFORT_OPTIONS.len() - 1) as f32;
        let drag_idx = actions
            .drag_effort_t
            .map(|t| (t.clamp(0.0, 1.0) * max_idx).round() as usize);
        let preview_idx = drag_idx
            .or_else(|| {
                self.hovered_effort
                    .filter(|&idx| idx < REASONING_EFFORT_OPTIONS.len())
            })
            .unwrap_or(active_idx);
        let (_, preview_label) = REASONING_EFFORT_OPTIONS[preview_idx];

        let raw_model_label = model_display_name(
            &self.selected_model_id,
            &self.selected_provider,
            &self.models,
        );
        let clean_name = clean_model_display_label(&raw_model_label);
        let model_label = if clean_name.is_empty() {
            "Choose model".to_string()
        } else {
            clean_name
        };

        let mut card = div()
            .debug_selector(|| "modal_card_scroll".to_string())
            .relative()
            .w(px(EFFORT_CARD_WIDTH))
            .max_w_full()
            .rounded(px(crate::theme::RadiusTokens::SHELL))
            .bg(theme.mockup_surface)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .shadow(crate::theme::ElevationTokens::popover_shadow(theme))
            .px(theme.space(16.0))
            .pt(theme.space(14.0))
            .pb(theme.space(14.0))
            .flex()
            .flex_col()
            .items_center()
            .gap(theme.space(12.0));

        if let Some(on_refresh) = actions.on_refresh.clone() {
            let mut refresh_btn = div()
                .id("model_picker_refresh")
                .absolute()
                .top(px(12.0))
                .right(px(12.0))
                .cursor_pointer()
                .size(px(24.0))
                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .hover(|s| s.bg(theme.mockup_hover))
                .on_click(move |event, window, cx| on_refresh(event, window, cx))
                .child(icon_svg("refresh", 14.0).text_color(if self.is_refreshing {
                    theme.accent_blue()
                } else {
                    theme.mockup_text_dim
                }));
            if self.is_refreshing {
                refresh_btn = refresh_btn.opacity(0.75);
            }
            card = card.child(refresh_btn);
        }

        let mut model_trigger = div()
            .id("model_picker_switch_model")
            .debug_selector(|| "model_picker_switch_model".to_string())
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(5.0))
            .px(theme.space(8.0))
            .py(theme.space(3.0))
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .hover(|s| s.bg(theme.mockup_hover))
            .child(render_model_brand_icon(
                &self.selected_provider,
                &self.selected_model_id,
                theme,
                13.0,
            ))
            .child(
                div()
                    .max_w(px(176.0))
                    .truncate()
                    .text_size(theme.font(13.5))
                    .text_color(theme.mockup_text_muted)
                    .child(model_label),
            )
            .child(icon_svg("chevron-right", 12.0).text_color(theme.mockup_text_dim));
        if let Some(on_switch) = actions.on_switch_stage.clone() {
            model_trigger = model_trigger.on_click(move |event, window, cx| {
                on_switch(ModelPickerStage::Models, event, window, cx);
            });
        }

        let n = REASONING_EFFORT_OPTIONS.len() as f32;
        let track_w = actions
            .effort_track_bounds
            .as_ref()
            .and_then(|cell| cell.get())
            .map(|b| f32::from(b.size.width))
            .unwrap_or(EFFORT_CARD_WIDTH - 34.0)
            .max(120.0);
        let pad = 2.0_f32;
        let knob_d = 26.0_f32;
        let first_center = (track_w * (0.5 / n)).max(pad + knob_d * 0.5);
        let last_center = (track_w * ((n - 0.5) / n)).min(track_w - pad - knob_d * 0.5);
        let t = actions
            .drag_effort_t
            .unwrap_or_else(|| active_idx as f32 / max_idx)
            .clamp(0.0, 1.0);
        let knob_center = first_center + t * (last_center - first_center);
        let knob_left = (knob_center - knob_d * 0.5).clamp(pad, track_w - pad - knob_d);
        let fill_w = if t <= 0.005 {
            0.0
        } else {
            (knob_left + knob_d - pad).min(track_w - 2.0 * pad)
        };

        let mut dots_row = div()
            .debug_selector(|| "model_effort_submenu".to_string())
            .w_full()
            .h_full()
            .flex()
            .flex_row()
            .items_center();

        for (idx, (value, _label)) in REASONING_EFFORT_OPTIONS.iter().enumerate() {
            let is_passed = idx < preview_idx && fill_w > 0.0;

            let mut stop = div()
                .id(SharedString::from(format!("effort_opt_{value}")))
                .debug_selector(move || format!("effort_opt_{value}"))
                .flex_1()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    div()
                        .size(px(4.0))
                        .rounded_full()
                        .bg(if is_passed {
                            theme.mockup_text_muted
                        } else {
                            theme.mockup_text_dim
                        })
                        .opacity(if is_passed { 1.0 } else { 0.55 }),
                );

            if let Some(on_hover) = actions.on_hover_effort.clone() {
                stop = stop.on_hover(move |hovered, window, cx| {
                    on_hover(hovered.then_some(idx), window, cx);
                });
            }
            dots_row = dots_row.child(stop);
        }

        let mut inner_stage = div().w_full().h_full().relative();
        if fill_w > 0.0 {
            inner_stage = inner_stage.child(
                div()
                    .absolute()
                    .top(px(pad))
                    .bottom(px(pad))
                    .left(px(pad))
                    .w(px(fill_w))
                    .rounded_full()
                    .bg(theme.accent_blue()),
            );
        }
        let mut dots_holder = div().w_full().h_full();
        if let Some(bounds_cell) = actions.effort_track_bounds.clone() {
            dots_holder = dots_holder.on_children_prepainted(move |children, _window, _cx| {
                if let Some(&bounds) = children.first() {
                    bounds_cell.set(Some(bounds));
                }
            });
        }
        inner_stage = inner_stage.child(dots_holder.child(dots_row)).child(
            div()
                .absolute()
                .top(px(pad))
                .left(px(knob_left))
                .size(px(knob_d))
                .rounded_full()
                .bg(theme.mockup_text_bright)
                .shadow_sm(),
        );

        let mut track_box = div()
            .id("model_effort_track")
            .w_full()
            .h(px(32.0))
            .rounded_full()
            .bg(theme.mockup_track)
            .border_1()
            .border_color(theme.mockup_border_strong)
            .cursor_pointer()
            .child(inner_stage);
        if let Some(on_drag_start) = actions.on_effort_drag_start.clone() {
            track_box = track_box.on_mouse_down(MouseButton::Left, move |event, window, cx| {
                on_drag_start(event, window, cx);
            });
        }

        card.child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .gap(theme.space(2.0))
                .child(
                    div()
                        .text_size(theme.font(17.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.accent_blue())
                        .child(preview_label),
                )
                .child(model_trigger),
        )
        .child(track_box)
    }

    fn render_list(
        &self,
        models: Vec<ModelEntry>,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        actions: &ModelPickerActions,
        list_height: f32,
    ) -> Div {
        let theme = theme.clone();
        let rows = self.rows_for_entries(&models);
        let highlighted_index = self.highlighted_index;
        let selected_model_id = self.selected_model_id.clone();
        let selected_provider = self.selected_provider.clone();
        let favorites = self.favorite_models.clone();
        let reasoning_effort = self.reasoning_effort.clone();
        let custom_base_url = self.custom_base_url.clone();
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
                        ModelPickerRow::Provider(provider) => render_provider_row(
                            &provider_group_label(provider, &custom_base_url),
                            theme.clone(),
                        )
                        .into_any_element(),
                        ModelPickerRow::Model(index) => render_model_row(
                            &models[*index],
                            *index,
                            &selected_model_id,
                            &selected_provider,
                            *index == highlighted_index,
                            favorites.contains(&models[*index].id),
                            &reasoning_effort,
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
            .h(px(list_height))
            .overflow_hidden()
            .occlude()
            .child(list);
        wrap.interactivity()
            .on_scroll_wheel(|_, _, cx| cx.stop_propagation());
        wrap
    }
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

fn render_provider_row(provider: &str, theme: HermesTheme) -> Div {
    div()
        .h(px(MODEL_PICKER_ROW_HEIGHT))
        .w_full()
        .px_3()
        .flex()
        .items_center()
        .text_size(theme.font(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.mockup_text_dim)
        .child(provider.to_uppercase())
}

fn render_model_row(
    model: &ModelEntry,
    index: usize,
    selected_model_id: &str,
    selected_provider: &str,
    is_highlighted: bool,
    is_favorite: bool,
    _reasoning_effort: &str,
    theme: &HermesTheme,
    motion: ModalMotion<'_>,
    actions: &ModelPickerActions,
) -> Stateful<Div> {
    let is_selected = model.id == selected_model_id
        && (selected_provider.trim().is_empty()
            || model.provider.trim() == selected_provider.trim());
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

    let mut star_btn = div()
        .id(SharedString::from(format!("model_star_{index}")))
        .debug_selector(move || format!("model_star_{index}"))
        .w(px(20.0))
        .h(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(crate::theme::RadiusTokens::XS))
        .cursor_pointer()
        .hover(|s| s.bg(theme.mockup_seg_active))
        .child(icon_svg("star", 12.0).text_color(if is_favorite {
            theme.warning_amber()
        } else {
            theme.mockup_text_dim
        }));
    if let Some(on_toggle_fav) = actions.on_toggle_favorite.clone() {
        let fav_id = model.id.clone();
        star_btn = star_btn.on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_toggle_fav(fav_id.clone(), event, window, cx);
        });
    }

    let mut left = div()
        .flex()
        .items_center()
        .gap_2()
        .min_w_0()
        .flex_1()
        .child(star_btn)
        .child(render_model_brand_icon(
            &model.provider,
            &model.id,
            theme,
            13.0,
        ))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme.font(13.0))
                .font_weight(if is_selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::NORMAL
                })
                .text_color(if is_selected {
                    theme.mockup_text_bright
                } else if is_highlighted {
                    theme.mockup_text
                } else {
                    theme.mockup_text_base
                })
                .child(parts.name.clone()),
        );
    if !variant_label.is_empty() {
        left = left.child(
            div()
                .flex_none()
                .text_size(theme.font(11.5))
                .text_color(theme.mockup_text_dim)
                .child(variant_label.join(" · ")),
        );
    }
    if has_free {
        left = left.child(
            div()
                .flex_none()
                .px_1p5()
                .py(theme.space(1.0))
                .rounded(px(crate::theme::RadiusTokens::XS))
                .bg(theme.sage_bg())
                .border_1()
                .border_color(theme.mockup_border)
                .text_size(theme.font(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.sage_fg())
                .child("FREE"),
        );
    }
    if has_latest {
        left = left.child(
            div()
                .flex_none()
                .px_1p5()
                .py(theme.space(1.0))
                .rounded(px(crate::theme::RadiusTokens::XS))
                .bg(theme.mockup_hover)
                .border_1()
                .border_color(theme.mockup_border)
                .text_size(theme.font(11.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.mockup_text_dim)
                .child("LATEST"),
        );
    }

    let mut right = div().flex().items_center().gap_1p5().flex_none();
    if model.is_local {
        right = right.child(
            div()
                .px_1p5()
                .py(theme.space(1.0))
                .rounded(px(crate::theme::RadiusTokens::XS))
                .bg(theme.sage_bg())
                .text_size(theme.font(11.0))
                .text_color(theme.sage_fg())
                .child("LOCAL"),
        );
    }
    if is_selected {
        right = right.child(icon_svg("check", 14.0).text_color(theme.mockup_text_bright));
    }

    let mut row = div()
        .h_full()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .rounded(px(crate::theme::RadiusTokens::CONTROL))
        .bg(if is_highlighted {
            theme.mockup_hover
        } else {
            theme.transparent()
        })
        .hover(|s| s.bg(theme.mockup_hover))
        .child(left)
        .child(right);
    if is_highlighted {
        row = modal_press(row, "model_picker_selected_press", motion);
    }

    let on_select = actions.on_select.clone();
    let mut item = div()
        .id(model_row_id(model))
        .debug_selector(move || format!("model_{index}"))
        .h(px(MODEL_PICKER_ROW_HEIGHT))
        .w_full()
        .cursor_pointer()
        .child(row);
    if let Some(cb) = on_select {
        item = item.on_click(move |event, window, cx| {
            cb(model_id.clone(), model_provider.clone(), event, window, cx)
        });
    }
    item
}

fn render_picker_message(
    title: impl Into<String>,
    detail: String,
    action: Option<Stateful<Div>>,
    theme: &HermesTheme,
    list_height: f32,
) -> Div {
    let title = title.into();
    let mut message = div()
        .h(px(list_height))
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
    use core::prelude::v1::test;

    fn catalog() -> Vec<ModelEntry> {
        vec![
            ModelEntry::new("gpt-4o", "GPT-4o", "OpenAI", false),
            ModelEntry::new("o3-mini", "o3-mini", "OpenAI", false),
            ModelEntry::new("qwen2.5-coder-32b", "Qwen (Ollama)", "Local", true),
        ]
    }

    #[test]
    fn test_model_picker_uses_backend_catalog_and_filtering() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", catalog());
        assert_eq!(picker.selected_model_id, "gpt-4o");
        assert_eq!(picker.highlighted_index, 0);
        assert_eq!(picker.models.len(), 3);

        // Filter for local
        picker.set_search("local");
        let filtered = picker.filtered_models();
        assert_eq!(filtered.len(), 1);
        assert!(filtered.iter().all(|m| m.is_local));

        // Filter for gpt
        picker.set_search("gpt");
        let filtered = picker.filtered_models();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, "gpt-4o");
    }

    #[test]
    fn test_model_picker_selection_and_shortcuts() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", catalog());
        picker.set_search("");

        // Move down
        picker.handle_key("down");
        assert_eq!(picker.highlighted_index, 1);

        // Enter to select
        let selected = picker.handle_key("enter");
        assert_eq!(selected, Some("o3-mini".to_string()));
        assert_eq!(picker.selected_model_id, "o3-mini");
    }

    #[test]
    fn test_model_picker_highlights_active_model_wherever_it_sits() {
        let picker = ModelPickerModal::new("qwen2.5-coder-32b", "Local", catalog());
        assert_eq!(picker.highlighted_index, 2);
        assert_eq!(picker.highlighted_model().unwrap().id, "qwen2.5-coder-32b");
    }

    #[test]
    fn test_model_picker_authoritative_catalog_updates_selection() {
        let mut picker = ModelPickerModal::loading("stale-model", "Old provider", 1, None);
        picker.set_catalog(catalog(), "qwen2.5-coder-32b", "Local", None);
        assert_eq!(picker.selected_model_id, "qwen2.5-coder-32b");
        assert_eq!(picker.selected_provider, "Local");
        assert_eq!(picker.highlighted_index, 2);
        assert_eq!(
            picker.highlighted_model().unwrap().display_label(),
            "Qwen (Ollama)"
        );
    }

    #[test]
    fn test_model_picker_keeps_provider_pair_for_duplicate_ids() {
        let models = vec![
            ModelEntry::new("shared-id", "Cloud Shared", "OpenAI", false),
            ModelEntry::new("shared-id", "Local Shared", "Local", true),
        ];
        let picker = ModelPickerModal::new("shared-id", "Local", models.clone());
        assert_eq!(picker.highlighted_index, 1);
        assert_eq!(
            picker.highlighted_model().unwrap().display_label(),
            "Local Shared"
        );
        assert_ne!(model_row_id(&models[0]), model_row_id(&models[1]));
    }

    #[test]
    fn test_model_picker_empty_catalog_selects_nothing() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", Vec::new());
        assert_eq!(picker.handle_key("enter"), None);
        assert_eq!(picker.selected_model_id, "gpt-4o");
    }

    #[test]
    fn loading_and_error_states_cannot_select_stale_models() {
        let mut picker = ModelPickerModal::loading("gpt-4o", "OpenAI", 7, Some("ses_1".into()));
        assert!(picker.is_loading());
        assert_eq!(picker.handle_key("enter"), None);

        picker.set_search("o3");
        picker.set_catalog(
            catalog(),
            "o3-mini",
            "OpenAI",
            Some("Local probe timed out".into()),
        );
        assert!(picker.is_ready());
        assert_eq!(picker.highlighted_model().unwrap().id, "o3-mini");
        assert_eq!(picker.warning.as_deref(), Some("Local probe timed out"));

        picker.set_error("Provider unavailable");
        assert_eq!(picker.error(), Some("Provider unavailable"));
        assert_eq!(picker.handle_key("enter"), None);
        assert!(picker.models.is_empty());
    }

    #[test]
    fn keyboard_navigation_targets_virtual_rows_and_stable_ids() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", catalog());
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

        picker.handle_key("end");
        assert_eq!(picker.highlighted_index, 2);
        assert_eq!(picker.scroll_handle.logical_scroll_top_index(), 4);
        picker.handle_key("home");
        assert_eq!(picker.highlighted_index, 0);
        assert_eq!(picker.scroll_handle.logical_scroll_top_index(), 1);

        let stable_id = model_row_id(&catalog()[0]);
        picker.set_search("o3");
        assert_eq!(
            model_row_id(picker.highlighted_model().unwrap()),
            model_row_id(&catalog()[1])
        );
        assert_ne!(stable_id, model_row_id(&catalog()[1]));
    }

    #[test]
    fn favorites_pin_to_top_and_custom_endpoint_uses_host_header() {
        let models = vec![
            ModelEntry::new(
                "gpt-6-luna",
                "gpt-6-luna (Custom OpenAI-Compatible Endpoint)",
                "custom",
                false,
            ),
            ModelEntry::new("aion-3.0", "Aion 3.0", "custom", false),
        ];
        let mut favs = HashSet::new();
        favs.insert("aion-3.0".to_string());
        let mut picker = ModelPickerModal::new("gpt-6-luna", "custom", models).with_preferences(
            favs,
            "xhigh",
            "https://api.experientiallabs.ai/v1",
        );

        let filtered = picker.filtered_models();
        assert_eq!(filtered[0].id, "aion-3.0");
        assert_eq!(
            picker.rows(),
            vec![
                ModelPickerRow::Provider("Favorites".into()),
                ModelPickerRow::Model(0),
                ModelPickerRow::Provider("API.EXPERIENTIALLABS.AI".into()),
                ModelPickerRow::Model(1),
            ]
        );
        picker.set_stage(ModelPickerStage::Effort);
        assert_eq!(picker.stage, ModelPickerStage::Effort);
        assert_eq!(picker.step_effort("left").as_deref(), Some("high"));
        assert_eq!(picker.step_effort("right").as_deref(), Some("xhigh"));
        assert_eq!(picker.step_effort("home").as_deref(), Some("none"));
        assert_eq!(picker.step_effort("end").as_deref(), Some("max"));
        picker.handle_key("enter");
        assert_eq!(picker.stage, ModelPickerStage::Models);
        picker.handle_key("left");
        assert_eq!(picker.stage, ModelPickerStage::Effort);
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

    #[test]
    fn config_stage_cycles_choices_and_reports_pending_selection() {
        let mut picker = ModelPickerModal::new("gpt-4o", "OpenAI", catalog());
        let choice = |value: &str, label: &str| crate::ui::modals::settings::ConfigOptionChoice {
            value: value.to_string(),
            label: label.to_string(),
            description: None,
        };
        picker.set_config_rows(vec![
            ConfigOptionRow {
                id: "model".into(),
                label: "Model".into(),
                description: None,
                current: "a".into(),
                choices: vec![choice("a", "A"), choice("b", "B")],
                kind: ConfigOptionKind::Select,
                role: None,
            },
            ConfigOptionRow {
                id: "auto".into(),
                label: "Auto".into(),
                description: None,
                current: "false".into(),
                choices: Vec::new(),
                kind: ConfigOptionKind::Boolean,
                role: None,
            },
        ]);

        picker.handle_key("tab");
        assert_eq!(picker.stage, ModelPickerStage::Config);

        picker.handle_key("right");
        assert_eq!(picker.config_rows[0].current, "b");
        picker.handle_key("enter");
        assert_eq!(
            picker.take_pending_config(),
            Some(("model".to_string(), "b".to_string()))
        );

        picker.handle_key("down");
        picker.handle_key("right");
        assert_eq!(picker.config_rows[1].current, "true");
        picker.handle_key("enter");
        assert_eq!(
            picker.take_pending_config(),
            Some(("auto".to_string(), "true".to_string()))
        );

        picker.handle_key("tab");
        assert_eq!(picker.stage, ModelPickerStage::Models);
    }
}
