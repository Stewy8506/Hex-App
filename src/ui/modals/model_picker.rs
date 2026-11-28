//! Model picker modal overlay backed by the live backend catalog (B32).
//!
//! Entries come from `session/models` — the models the configured providers
//! actually serve. No hardcoded catalog, no invented context limits or tiers:
//! - Searchable list grouped by provider
//! - Honest Local / Cloud origin tag per entry
//! - Selection checkmark and keyboard navigation (Up, Down, Enter, Esc)

use std::collections::HashSet;
use std::rc::Rc;

use gpui::*;
use serde::{Deserialize, Serialize};

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace as text_backspace, delete as text_delete, input_content, insert_text, move_horizontal,
    move_to as text_move_to, move_to_edge, select_all, selected_text,
};
use crate::ui::modals::{modal_press, ModalMotion};
use crate::ui::model_pill::{
    format_reasoning_effort_label, model_display_parts, render_model_brand_icon,
};

pub const MODEL_PICKER_ROW_HEIGHT: f32 = 34.0;
pub const MODEL_PICKER_HEADER_HEIGHT: f32 = 26.0;
pub const MODEL_PICKER_LIST_HEIGHT: f32 = 340.0;
pub const REASONING_EFFORT_OPTIONS: [(&str, &str); 7] = [
    ("none", "None"),
    ("minimal", "Minimal"),
    ("low", "Low"),
    ("medium", "Medium"),
    ("high", "High"),
    ("xhigh", "XHigh"),
    ("max", "Max"),
];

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelPickerRow {
    Provider(String),
    Model(usize),
}

pub type ModelSelectHandler =
    Rc<dyn Fn(String, String, &ClickEvent, &mut Window, &mut App)>;
pub type ModelRetryHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
pub type ModelFavoriteHandler = Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>;
pub type ModelEffortMenuHandler = Rc<dyn Fn(String, &ClickEvent, &mut Window, &mut App)>;
pub type ModelEffortSelectHandler =
    Rc<dyn Fn(String, String, String, &ClickEvent, &mut Window, &mut App)>;

/// Optional interactive callbacks for the Hermes/Qoder model popover.
#[derive(Clone, Default)]
pub struct ModelPickerActions {
    pub on_select: Option<ModelSelectHandler>,
    pub on_retry: Option<ModelRetryHandler>,
    pub on_refresh: Option<ModelRetryHandler>,
    pub on_toggle_favorite: Option<ModelFavoriteHandler>,
    pub on_toggle_effort_menu: Option<ModelEffortMenuHandler>,
    pub on_select_effort: Option<ModelEffortSelectHandler>,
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
    pub custom_base_url: String,
    pub effort_menu_target: Option<String>,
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
            && self.custom_base_url == other.custom_base_url
            && self.effort_menu_target == other.effort_menu_target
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
            custom_base_url: String::new(),
            effort_menu_target: None,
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
            custom_base_url: String::new(),
            effort_menu_target: None,
            is_refreshing: true,
            scroll_handle: UniformListScrollHandle::new(),
        }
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

    pub fn toggle_effort_menu(&mut self, model_id: &str) {
        if self.effort_menu_target.as_deref() == Some(model_id) {
            self.effort_menu_target = None;
        } else {
            self.effort_menu_target = Some(model_id.to_string());
        }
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

    /// Handle keyboard input (Up, Down, Home, End, Enter).
    pub fn handle_key(&mut self, key: &str) -> Option<String> {
        match key.to_lowercase().as_str() {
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
            "right" | "arrowright" => {
                if let Some(model) = self.highlighted_model().map(|m| m.id.clone()) {
                    self.effort_menu_target = Some(model);
                }
                None
            }
            "left" | "arrowleft" => {
                self.effort_menu_target = None;
                None
            }
            "enter" => self.select_highlighted(),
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

    /// Render the compact Hermes/Qoder-style model selector popover + optional
    /// inline Reasoning Effort submenu.
    pub fn render_with_actions(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        actions: ModelPickerActions,
    ) -> Div {
        let filtered = self
            .filtered_models()
            .into_iter()
            .cloned()
            .collect::<Vec<_>>();

        let mut header = div()
            .flex()
            .items_center()
            .px_3()
            .py(px(9.0))
            .border_b_1()
            .border_color(theme.mockup_border)
            .gap_2p5()
            .child(icon_svg("search", 13.0).text_color(theme.mockup_text_dim))
            .child(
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
                .text_size(px(13.0)),
            );
        if let Some(on_refresh) = actions.on_refresh.clone() {
            let mut refresh_btn = div()
                .id("model_picker_refresh")
                .cursor_pointer()
                .size(px(22.0))
                .rounded(px(5.0))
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
                .rounded(px(4.0))
                .bg(theme.mockup_hover)
                .border_1()
                .border_color(theme.mockup_border)
                .text_size(px(10.0))
                .font_family(theme.typography.font_mono[0].clone())
                .text_color(theme.mockup_text_dim)
                .child("Esc"),
        );

        let mut card = div()
            .w(px(360.0))
            .max_w_full()
            .max_h(px(440.0))
            .flex()
            .flex_col()
            .bg(theme.mockup_surface)
            .child(header);

        if let Some(warning) = &self.warning {
            card = card.child(
                div()
                    .px_3()
                    .py_1p5()
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .text_size(px(11.0))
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
            ),
            ModelPickerStatus::Error(message) => {
                let on_retry = actions.on_retry.clone();
                let mut retry = div()
                    .id("model_picker_retry")
                    .debug_selector(|| "model_picker_retry".to_string())
                    .cursor_pointer()
                    .px_3()
                    .py_1p5()
                    .rounded(px(6.0))
                    .bg(theme.mockup_hover)
                    .border_1()
                    .border_color(theme.mockup_border_strong)
                    .text_size(px(12.0))
                    .text_color(theme.mockup_text_bright)
                    .child("Try again");
                if let Some(cb) = on_retry {
                    retry = retry.on_click(move |event, window, cx| cb(event, window, cx));
                }
                render_picker_message("Could not load models", message.clone(), Some(retry), theme)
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
            ),
            ModelPickerStatus::Ready => self.render_list(filtered.clone(), theme, motion, &actions),
        };

        card = card.child(body);

        if let Some(target_id) = &self.effort_menu_target {
            if let Some(target_model) = filtered.iter().find(|m| &m.id == target_id) {
                let submenu = render_effort_submenu(
                    target_model,
                    &self.reasoning_effort,
                    theme,
                    actions.on_select_effort.clone(),
                );
                return div()
                    .flex()
                    .flex_row()
                    .items_end()
                    .gap(px(8.0))
                    .child(card)
                    .child(submenu);
            }
        }

        card
    }

    fn render_list(
        &self,
        models: Vec<ModelEntry>,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        actions: &ModelPickerActions,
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
            .h(px(MODEL_PICKER_LIST_HEIGHT))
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
        .text_size(px(10.5))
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
    reasoning_effort: &str,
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
    let effort_badge = if is_selected {
        format_reasoning_effort_label(reasoning_effort)
    } else {
        None
    };

    let mut star_btn = div()
        .id(SharedString::from(format!("model_star_{index}")))
        .debug_selector(move || format!("model_star_{index}"))
        .w(px(20.0))
        .h(px(22.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme.mockup_seg_active))
        .child(
            icon_svg("star", 12.0).text_color(if is_favorite {
                rgb(0xf59e0b)
            } else {
                theme.mockup_text_dim
            }),
        );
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
        .child(render_model_brand_icon(&model.provider, &model.id, theme, 13.0))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(13.0))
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
                .text_size(px(11.5))
                .text_color(theme.mockup_text_dim)
                .child(variant_label.join(" · ")),
        );
    }
    if has_free {
        left = left.child(
            div()
                .flex_none()
                .px_1p5()
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(theme.sage_bg())
                .border_1()
                .border_color(theme.mockup_border)
                .text_size(px(9.5))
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
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(theme.mockup_hover)
                .border_1()
                .border_color(theme.mockup_border)
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.mockup_text_dim)
                .child("LATEST"),
        );
    }

    let mut right = div().flex().items_center().gap_1p5().flex_none();
    if let Some(effort) = effort_badge {
        right = right.child(
            div()
                .px_1p5()
                .py(px(1.0))
                .rounded(px(4.0))
                .border_1()
                .border_color(theme.mockup_border_strong)
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.mockup_text_muted)
                .child(effort.to_ascii_uppercase()),
        );
    } else if model.is_local {
        right = right.child(
            div()
                .px_1p5()
                .py(px(1.0))
                .rounded(px(4.0))
                .bg(theme.sage_bg())
                .text_size(px(9.5))
                .text_color(theme.sage_fg())
                .child("LOCAL"),
        );
    }

    let mut chevron_btn = div()
        .id(SharedString::from(format!("model_effort_{index}")))
        .debug_selector(move || format!("model_effort_{index}"))
        .w(px(20.0))
        .h(px(22.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .hover(|s| s.bg(theme.mockup_seg_active))
        .child(icon_svg("chevron-right", 12.0).text_color(theme.mockup_text_dim));
    if let Some(on_effort_menu) = actions.on_toggle_effort_menu.clone() {
        let effort_model_id = model.id.clone();
        chevron_btn = chevron_btn.on_click(move |event, window, cx| {
            cx.stop_propagation();
            on_effort_menu(effort_model_id.clone(), event, window, cx);
        });
    }
    right = right.child(chevron_btn);

    let mut row = div()
        .h_full()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .px_2()
        .rounded(px(6.0))
        .bg(if is_highlighted {
            theme.mockup_hover
        } else {
            gpui::rgba(0x00000000)
        })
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

fn render_effort_submenu(
    model: &ModelEntry,
    active_effort: &str,
    theme: &HermesTheme,
    on_select_effort: Option<ModelEffortSelectHandler>,
) -> Div {
    let norm_active = active_effort.trim().to_ascii_lowercase();
    let mut panel = div()
        .debug_selector(|| "model_effort_submenu".to_string())
        .w(px(164.0))
        .flex()
        .flex_col()
        .p_1p5()
        .gap(px(2.0))
        .rounded(px(10.0))
        .bg(theme.mockup_surface)
        .border_1()
        .border_color(theme.mockup_border_strong)
        .shadow_lg()
        .child(
            div()
                .px_2()
                .py_1()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.mockup_text_dim)
                .child("REASONING EFFORT"),
        );

    for (value, label) in REASONING_EFFORT_OPTIONS {
        let is_active = norm_active == value;
        let model_id = model.id.clone();
        let provider = model.provider.clone();
        let val = value.to_string();
        let mut row = div()
            .id(SharedString::from(format!("effort_opt_{}", if value.is_empty() { "auto" } else { value })))
            .w_full()
            .px_2()
            .py(px(6.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .cursor_pointer()
            .bg(if is_active {
                theme.mockup_hover
            } else {
                gpui::rgba(0x00000000)
            })
            .hover(|s| s.bg(theme.mockup_hover))
            .child(
                div()
                    .text_size(px(12.5))
                    .text_color(if is_active {
                        theme.mockup_text_bright
                    } else {
                        theme.mockup_text_base
                    })
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(theme.accent_blue())
                    .child(if is_active { "✓" } else { "" }),
            );
        if let Some(cb) = on_select_effort.clone() {
            row = row.on_click(move |event, window, cx| {
                cb(model_id.clone(), provider.clone(), val.clone(), event, window, cx);
            });
        }
        panel = panel.child(row);
    }
    panel
}

fn render_picker_message(
    title: impl Into<String>,
    detail: String,
    action: Option<Stateful<Div>>,
    theme: &HermesTheme,
) -> Div {
    let title = title.into();
    let mut message = div()
        .h(px(MODEL_PICKER_LIST_HEIGHT))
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
                .text_size(px(13.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.mockup_text_bright)
                .child(title),
        )
        .child(
            div()
                .max_w_full()
                .text_size(px(11.5))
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
        assert_eq!(picker.highlighted_model().unwrap().display_label(), "Qwen (Ollama)");
    }

    #[test]
    fn test_model_picker_keeps_provider_pair_for_duplicate_ids() {
        let models = vec![
            ModelEntry::new("shared-id", "Cloud Shared", "OpenAI", false),
            ModelEntry::new("shared-id", "Local Shared", "Local", true),
        ];
        let picker = ModelPickerModal::new("shared-id", "Local", models.clone());
        assert_eq!(picker.highlighted_index, 1);
        assert_eq!(picker.highlighted_model().unwrap().display_label(), "Local Shared");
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
            ModelEntry::new("gpt-6-luna", "gpt-6-luna (Custom OpenAI-Compatible Endpoint)", "custom", false),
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
        picker.handle_key("right");
        assert_eq!(picker.effort_menu_target.as_deref(), Some("gpt-6-luna"));
        picker.handle_key("left");
        assert_eq!(picker.effort_menu_target, None);
    }

    #[test]
    fn reasoning_effort_options_match_backend_values() {
        let values: Vec<&str> = REASONING_EFFORT_OPTIONS.iter().map(|(v, _)| *v).collect();
        assert_eq!(
            values,
            vec!["none", "minimal", "low", "medium", "high", "xhigh", "max"]
        );
        for (value, label) in REASONING_EFFORT_OPTIONS {
            assert_eq!(format_reasoning_effort_label(value), Some(label));
        }
    }
}
