//! ACP session config-option normalization.
//!
//! Ported from T3 Code (`packages/provider-acp/src/server/sessionConfig.ts`):
//! model and collaboration-mode options feed the model controls, everything
//! else becomes a bounded, de-duplicated select or boolean descriptor, and the
//! modes API synthesizes a mode descriptor only when no config option covers it.

use std::collections::HashSet;

use serde_json::Value;

/// Id of the synthetic mode descriptor sourced from `session/new` modes.
pub const ACP_SESSION_MODE_OPTION_ID: &str = "_t3/session-mode";
/// Encodes a valid empty ACP choice as a non-empty id; map back before applying.
pub const ACP_EMPTY_OPTION_VALUE: &str = "_t3/empty";

const MAX_OPTION_DESCRIPTORS: usize = 16;
const MAX_OPTION_CHOICES: usize = 64;
const MAX_TEXT_LENGTH: usize = 256;
const MAX_DESCRIPTION_LENGTH: usize = 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigOptionKind {
    Select,
    Boolean,
}

/// What the option controls when it is an agent-native control.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigOptionRole {
    Mode,
    Reasoning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigOptionChoice {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigOptionRow {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    pub current: String,
    pub choices: Vec<ConfigOptionChoice>,
    pub kind: ConfigOptionKind,
    pub role: Option<ConfigOptionRole>,
}

impl ConfigOptionRow {
    pub fn is_boolean(&self) -> bool {
        self.kind == ConfigOptionKind::Boolean
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigOptionMode {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
}

/// Modes advertised for a session, used when no config option covers them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigOptionModeState {
    pub current_mode_id: String,
    pub available_modes: Vec<ConfigOptionMode>,
}

fn bounded_text(value: Option<&str>, maximum_length: usize) -> String {
    value
        .unwrap_or_default()
        .trim()
        .chars()
        .take(maximum_length)
        .collect()
}

fn bounded_opaque_value(value: &str, maximum_length: usize) -> Option<String> {
    if !value.is_empty() && value == value.trim() && value.chars().count() <= maximum_length {
        Some(value.to_string())
    } else {
        None
    }
}

fn literal_empty_option_value() -> String {
    // Longer than MAX_TEXT_LENGTH, so no advertised value is ever offered under this id.
    let mut value = format!("{ACP_EMPTY_OPTION_VALUE}/");
    value.extend(std::iter::repeat_n('_', MAX_TEXT_LENGTH + 1 - value.len()));
    value
}

fn choice_id(value: &str) -> Option<String> {
    if value.is_empty() {
        Some(ACP_EMPTY_OPTION_VALUE.to_string())
    } else if value == ACP_EMPTY_OPTION_VALUE {
        Some(literal_empty_option_value())
    } else {
        bounded_opaque_value(value, MAX_TEXT_LENGTH)
    }
}

fn value_to_string(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

#[derive(Debug, Clone)]
struct ChoiceCandidate {
    value: String,
    name: String,
    description: Option<String>,
}

fn flatten_select_choices(options: &Value, out: &mut Vec<ChoiceCandidate>) {
    let Some(items) = options.as_array() else {
        return;
    };
    for item in items {
        match item {
            Value::String(text) => out.push(ChoiceCandidate {
                value: text.clone(),
                name: text.clone(),
                description: None,
            }),
            Value::Object(map) => {
                if let Some(value) = map.get("value").and_then(value_to_string) {
                    let name = map
                        .get("name")
                        .and_then(value_to_string)
                        .unwrap_or_else(|| value.clone());
                    out.push(ChoiceCandidate {
                        value,
                        name,
                        description: map
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    });
                } else if let Some(nested) = map.get("options") {
                    flatten_select_choices(nested, out);
                }
            }
            _ => {}
        }
    }
}

fn select_choices(candidates: Vec<ChoiceCandidate>) -> Vec<ConfigOptionChoice> {
    let mut seen = HashSet::new();
    let mut choices = Vec::new();
    for candidate in candidates {
        let Some(id) = choice_id(&candidate.value) else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = bounded_text(Some(&candidate.name), MAX_TEXT_LENGTH);
        let label = if label.is_empty() {
            if candidate.value.is_empty() {
                id.clone()
            } else {
                candidate.value.clone()
            }
        } else {
            label
        };
        let description = bounded_text(candidate.description.as_deref(), MAX_DESCRIPTION_LENGTH);
        choices.push(ConfigOptionChoice {
            value: id,
            label,
            description: (!description.is_empty()).then_some(description),
        });
        if choices.len() == MAX_OPTION_CHOICES {
            break;
        }
    }
    choices
}

fn looks_like_config_option(value: &Value) -> bool {
    if value.get("id").is_none() && value.get("configId").is_none() {
        return false;
    }
    value.get("options").is_some()
        || value.get("choices").is_some()
        || value.get("currentValue").is_some()
        || value.get("type").is_some()
        || value.get("category").is_some()
}

fn config_option_entries<'a>(value: &'a Value, out: &mut Vec<&'a Value>) {
    match value {
        Value::Array(items) => {
            for item in items {
                config_option_entries(item, out);
            }
        }
        Value::Object(map) => {
            if looks_like_config_option(value) {
                out.push(value);
                return;
            }
            for key in ["configOptions", "config_options", "options", "items"] {
                if let Some(inner) = map.get(key) {
                    config_option_entries(inner, out);
                }
            }
        }
        _ => {}
    }
}

/// Builds the bounded option descriptors for a session's ACP config options.
pub fn provider_option_descriptors(
    config_options: Option<&Value>,
    mode_state: Option<&ConfigOptionModeState>,
) -> Vec<ConfigOptionRow> {
    let mut entries = Vec::new();
    if let Some(value) = config_options {
        config_option_entries(value, &mut entries);
    }

    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut mirrored_mode_choice_sets: Vec<HashSet<String>> = Vec::new();
    let mut has_mode_category = false;

    for entry in entries {
        let Some(map) = entry.as_object() else {
            continue;
        };
        let category = map
            .get("category")
            .and_then(Value::as_str)
            .unwrap_or_default();
        // Model and collaboration-mode choices use the model and interaction controls.
        if category == "model" || category == "collaboration_mode" {
            continue;
        }
        let Some(id) = map
            .get("id")
            .and_then(value_to_string)
            .or_else(|| map.get("configId").and_then(value_to_string))
            .and_then(|id| bounded_opaque_value(&id, MAX_TEXT_LENGTH))
        else {
            continue;
        };
        if !seen.insert(id.clone()) {
            continue;
        }
        let label = bounded_text(
            map.get("name")
                .and_then(Value::as_str)
                .or_else(|| map.get("label").and_then(Value::as_str)),
            MAX_TEXT_LENGTH,
        );
        let label = if label.is_empty() { id.clone() } else { label };
        let description = bounded_text(
            map.get("description").and_then(Value::as_str),
            MAX_DESCRIPTION_LENGTH,
        );
        let description = (!description.is_empty()).then_some(description);
        let schema_type = map.get("type").and_then(Value::as_str).unwrap_or_default();

        if schema_type == "boolean" || schema_type == "bool" {
            if category == "mode" {
                has_mode_category = true;
            }
            rows.push(ConfigOptionRow {
                id,
                label,
                description,
                current: map
                    .get("currentValue")
                    .and_then(value_to_string)
                    .unwrap_or_default(),
                choices: Vec::new(),
                kind: ConfigOptionKind::Boolean,
                role: (category == "mode").then_some(ConfigOptionRole::Mode),
            });
            if rows.len() == MAX_OPTION_DESCRIPTORS {
                return rows;
            }
            continue;
        }

        let mut candidates = Vec::new();
        if let Some(options) = map.get("options").or_else(|| map.get("choices")) {
            flatten_select_choices(options, &mut candidates);
        }
        let choices = select_choices(candidates);
        if choices.is_empty() {
            seen.remove(&id);
            continue;
        }
        if category == "mode" {
            has_mode_category = true;
        }
        let is_thought_level =
            category == "thought_level" || (category == "thinking" && schema_type == "select");
        if is_thought_level {
            mirrored_mode_choice_sets.push(choices.iter().map(|c| c.value.clone()).collect());
        }
        let current = map
            .get("currentValue")
            .and_then(value_to_string)
            .and_then(|value| choice_id(&value))
            .filter(|value| choices.iter().any(|choice| &choice.value == value));
        rows.push(ConfigOptionRow {
            id,
            label,
            description,
            current: current.unwrap_or_default(),
            choices,
            kind: ConfigOptionKind::Select,
            role: if is_thought_level {
                Some(ConfigOptionRole::Reasoning)
            } else if category == "mode" {
                Some(ConfigOptionRole::Mode)
            } else {
                None
            },
        });
        if rows.len() == MAX_OPTION_DESCRIPTORS {
            return rows;
        }
    }

    if let Some(mode_state) = mode_state {
        if !has_mode_category {
            let candidates = mode_state
                .available_modes
                .iter()
                .map(|mode| ChoiceCandidate {
                    value: mode.id.clone(),
                    name: mode.name.clone(),
                    description: mode.description.clone(),
                })
                .collect();
            let choices = select_choices(candidates);
            let current = choice_id(&mode_state.current_mode_id)
                .filter(|value| choices.iter().any(|choice| &choice.value == value));
            // Some agents duplicate modes in config options; show each control once.
            let duplicates_known_mode_descriptor = mirrored_mode_choice_sets.iter().any(|known| {
                known.len() == choices.len()
                    && choices.iter().all(|choice| known.contains(&choice.value))
            });
            if choices.len() > 1
                && !duplicates_known_mode_descriptor
                && !seen.contains(ACP_SESSION_MODE_OPTION_ID)
            {
                rows.push(ConfigOptionRow {
                    id: ACP_SESSION_MODE_OPTION_ID.to_string(),
                    label: "Mode".to_string(),
                    description: Some("Session mode advertised by the ACP agent.".to_string()),
                    current: current.unwrap_or_default(),
                    choices,
                    kind: ConfigOptionKind::Select,
                    role: Some(ConfigOptionRole::Mode),
                });
            }
        }
    }

    rows.truncate(MAX_OPTION_DESCRIPTORS);
    rows
}

/// Finds the ACP model select option (first in category order wins) and its choices.
pub fn model_config_choices(config_options: &Value) -> Option<(String, Vec<ConfigOptionChoice>)> {
    let mut entries = Vec::new();
    config_option_entries(config_options, &mut entries);
    for entry in entries {
        let Some(map) = entry.as_object() else {
            continue;
        };
        if map.get("category").and_then(Value::as_str) != Some("model")
            || map.get("type").and_then(Value::as_str) != Some("select")
        {
            continue;
        }
        let Some(id) = map.get("id").and_then(value_to_string) else {
            continue;
        };
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        let Some(options) = map.get("options") else {
            continue;
        };
        let mut candidates = Vec::new();
        flatten_select_choices(options, &mut candidates);
        let choices = select_choices(candidates);
        if !choices.is_empty() {
            return Some((id.to_string(), choices));
        }
    }
    None
}

/// Maps an encoded descriptor value back to the value the ACP wire expects.
pub fn decode_config_choice_value(value: &str) -> String {
    if value == ACP_EMPTY_OPTION_VALUE {
        String::new()
    } else if value == literal_empty_option_value() {
        ACP_EMPTY_OPTION_VALUE.to_string()
    } else {
        value.to_string()
    }
}

/// Patches `currentValue` (or `value`) for `config_id` anywhere in a config-option tree.
pub fn apply_config_value_to_options(opts: &mut Value, config_id: &str, value: &str) -> bool {
    match opts {
        Value::Array(items) => {
            let mut changed = false;
            for item in items {
                changed |= apply_config_value_to_options(item, config_id, value);
            }
            changed
        }
        Value::Object(map) => {
            let id = map
                .get("id")
                .and_then(Value::as_str)
                .or_else(|| map.get("configId").and_then(Value::as_str))
                .or_else(|| map.get("name").and_then(Value::as_str));
            let mut changed = false;
            if id == Some(config_id) {
                let val = Value::String(decode_config_choice_value(value));
                if map.contains_key("currentValue") {
                    map.insert("currentValue".to_string(), val);
                    changed = true;
                } else if map.contains_key("value") {
                    map.insert("value".to_string(), val);
                    changed = true;
                } else {
                    map.insert("currentValue".to_string(), val);
                    changed = true;
                }
            }
            for key in ["configOptions", "config_options", "options", "items"] {
                if let Some(inner) = map.get_mut(key) {
                    changed |= apply_config_value_to_options(inner, config_id, value);
                }
            }
            changed
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn descriptors(config_options: Value) -> Vec<ConfigOptionRow> {
        provider_option_descriptors(Some(&config_options), None)
    }

    #[test]
    fn maps_non_model_selects_and_excludes_model_and_collaboration_categories() {
        let rows = descriptors(json!([
            {"id":"model","name":"Model","category":"model","type":"select","currentValue":"gpt-5.6-sol",
             "options":[{"value":"gpt-5.6-sol","name":"GPT-5.6-Sol"}]},
            {"id":"collaboration_mode","name":"Collaboration mode","category":"collaboration_mode","type":"select",
             "currentValue":"default","options":[{"value":"default","name":"Default"},{"value":"plan","name":"Plan"}]},
            {"id":"reasoning_effort","name":"Reasoning effort","category":"thought_level","type":"select",
             "currentValue":"medium","options":[{"value":"low","name":"Low"},
                {"value":"medium","name":"Medium","description":"Balanced"}]},
            {"id":"permission_mode","name":"Permission mode","category":"mode","type":"select",
             "currentValue":"default","options":[{"value":"default","name":"Default"},{"value":"bypass","name":"Bypass"}]}
        ]));
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "reasoning_effort");
        assert_eq!(rows[0].role, Some(ConfigOptionRole::Reasoning));
        assert_eq!(rows[0].current, "medium");
        assert_eq!(rows[0].choices[1].description.as_deref(), Some("Balanced"));
        assert_eq!(rows[1].id, "permission_mode");
        assert_eq!(rows[1].role, Some(ConfigOptionRole::Mode));
    }

    #[test]
    fn flattens_grouped_choices_and_drops_empty_or_duplicate_values() {
        let rows = descriptors(json!([
            {"id":"sandbox","name":"Sandbox","type":"select","currentValue":"workspace","options":[
                {"groupId":"standard","name":"Standard","options":[
                    {"value":"workspace","name":"Workspace"},
                    {"value":" ","name":"Blank"}
                ]},
                {"groupId":"extra","name":"Extra","options":[
                    {"value":"workspace","name":"Duplicate"},
                    {"value":"full","name":"Full"}
                ]}
            ]}
        ]));
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0]
                .choices
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            vec!["workspace", "full"]
        );
        assert_eq!(rows[0].current, "workspace");
    }

    #[test]
    fn synthesizes_mode_descriptor_without_a_mode_config_option() {
        let mode_state = ConfigOptionModeState {
            current_mode_id: "safe".into(),
            available_modes: vec![
                ConfigOptionMode {
                    id: "safe".into(),
                    name: "Safe".into(),
                    description: None,
                },
                ConfigOptionMode {
                    id: "yolo".into(),
                    name: "YOLO".into(),
                    description: Some("No approvals".into()),
                },
            ],
        };
        let rows = provider_option_descriptors(Some(&json!([])), Some(&mode_state));
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, ACP_SESSION_MODE_OPTION_ID);
        assert_eq!(rows[0].label, "Mode");
        assert_eq!(rows[0].current, "safe");
        assert_eq!(
            rows[0].choices[1].description.as_deref(),
            Some("No approvals")
        );
        assert_eq!(rows[0].role, Some(ConfigOptionRole::Mode));
    }

    #[test]
    fn suppresses_synthetic_mode_when_modes_duplicate_thought_level_choices() {
        let mode_state = ConfigOptionModeState {
            current_mode_id: "medium".into(),
            available_modes: vec![
                ConfigOptionMode {
                    id: "off".into(),
                    name: "Thinking: off".into(),
                    description: None,
                },
                ConfigOptionMode {
                    id: "medium".into(),
                    name: "Thinking: medium".into(),
                    description: None,
                },
            ],
        };
        let rows = provider_option_descriptors(
            Some(&json!([
                {"id":"thinking","name":"Thinking","category":"thought_level","type":"select",
                 "currentValue":"medium","options":[{"value":"off","name":"Thinking: off"},
                    {"value":"medium","name":"Thinking: medium"}]}
            ])),
            Some(&mode_state),
        );
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, "thinking");
    }

    #[test]
    fn unrelated_select_does_not_hide_the_modes_api() {
        let mode_state = ConfigOptionModeState {
            current_mode_id: "safe".into(),
            available_modes: vec![
                ConfigOptionMode {
                    id: "safe".into(),
                    name: "Safe".into(),
                    description: None,
                },
                ConfigOptionMode {
                    id: "yolo".into(),
                    name: "YOLO".into(),
                    description: None,
                },
            ],
        };
        let rows = provider_option_descriptors(
            Some(&json!([
                {"id":"unrelated","name":"Unrelated","type":"select","currentValue":"safe",
                 "options":[{"value":"safe","name":"Safe"},{"value":"yolo","name":"YOLO"}]}
            ])),
            Some(&mode_state),
        );
        assert_eq!(
            rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(),
            vec!["unrelated", ACP_SESSION_MODE_OPTION_ID]
        );
    }

    #[test]
    fn keeps_an_empty_choice_distinct_from_a_literal_empty_value() {
        let rows = descriptors(json!([
            {"id":"setting","name":"Setting","type":"select","currentValue":"_t3/empty","options":[
                {"value":"","name":"Auto"},
                {"value":"_t3/empty","name":"_t3/empty"},
                {"value":"_t3/empty/literal","name":"_t3/empty/literal"}
            ]}
        ]));
        let literal = literal_empty_option_value();
        assert_eq!(
            rows[0]
                .choices
                .iter()
                .map(|choice| choice.value.as_str())
                .collect::<Vec<_>>(),
            vec![
                ACP_EMPTY_OPTION_VALUE,
                literal.as_str(),
                "_t3/empty/literal"
            ]
        );
        assert_eq!(rows[0].current, literal);
    }

    #[test]
    fn preserves_canonical_values_and_omits_values_the_wire_would_mutate() {
        let exact_value = "value:with:opaque-markers";
        let rows = descriptors(json!([
            {"id":"opaque","name":"Opaque","type":"select","currentValue":exact_value,"options":[
                {"value":exact_value,"name":"Exact"},
                {"value":" value with spaces ","name":"Would be trimmed"},
                {"value":"x".repeat(257),"name":"Too long"}
            ]}
        ]));
        assert_eq!(rows[0].current, exact_value);
        assert_eq!(rows[0].choices.len(), 1);
        assert_eq!(rows[0].choices[0].value, exact_value);
    }

    #[test]
    fn boolean_options_are_typed_and_bounded() {
        let rows = descriptors(json!([
            {"id":"auto_apply","name":"Auto apply","type":"boolean","currentValue":false}
        ]));
        assert_eq!(rows.len(), 1);
        assert!(rows[0].is_boolean());
        assert_eq!(rows[0].current, "false");
        assert!(rows[0].choices.is_empty());
    }

    #[test]
    fn model_config_choices_find_the_first_select_model_option() {
        let options = json!([
            {"id":"other","name":"Other","type":"select","currentValue":"a",
             "options":[{"value":"a","name":"A"}]},
            {"id":"model","name":"Model","category":"model","type":"select","currentValue":"gpt-5",
             "options":[{"value":"gpt-5","name":"GPT-5"},{"value":"gpt-5-mini","name":"GPT-5 Mini"}]},
            {"id":"model-2","name":"Second model","category":"model","type":"select","currentValue":"x",
             "options":[{"value":"x","name":"X"}]}
        ]);
        let (id, choices) = model_config_choices(&options).expect("model option");
        assert_eq!(id, "model");
        assert_eq!(choices.len(), 2);
        assert_eq!(choices[1].value, "gpt-5-mini");
        assert_eq!(model_config_choices(&json!([])), None);
    }
}
