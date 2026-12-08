use super::*;
use crate::ui::motion::MotionPreference;
use core::prelude::v1::test;

fn sample_view() -> ConfigGetResponse {
    serde_json::from_value(serde_json::json!({
        "path": "~/.hex/config.yaml",
        "workspace": "/ws",
        "dataDir": "/ws/.hex/data",
        "config": {
            "model": {
                "cloudProvider": "gemini",
                "cloudModelId": "gemini-3.8-flash",
                "localModelId": "llama3.2",
                "reasoningEffort": "low",
                "profile": "cloud"
            },
            "runtime": { "maxTurns": 90 },
            "webSearch": { "provider": "brave" },
            "cloud": { "baseUrl": "" },
            "learning": { "autoReflect": "off" },
            "retention": {
                "workspaceTtl": "7d",
                "casTtl": "30d",
                "autoVacuum": false
            },
            "notifications": {
                "approvals": true,
                "alerts": false
            }
        },
        "options": {
            "model.reasoningEffort": ["none", "low", "medium", "high"],
            "model.profile": ["cloud", "local", "hybrid", "antigravity_hybrid"],
            "retention.workspaceTtl": ["24h", "72h", "7d", "14d", "30d"],
            "retention.casTtl": ["24h", "7d", "14d", "30d", "90d"]
        },
        "revision": "sha256:sample"
    }))
    .expect("valid view")
}

#[test]
fn test_load_failure_retains_detail() {
    let mut modal = SettingsModal::loading();
    modal.mark_load_failed("config/get failed: permission denied");
    assert!(modal.load_failed);
    assert_eq!(
        modal.error.as_deref(),
        Some("config/get failed: permission denied")
    );
}

#[test]
fn test_apply_view_tracks_revision_and_save_rebases_it() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    assert_eq!(modal.revision.as_deref(), Some("sha256:sample"));

    let saved = hex_protocol::models::ConfigSetResponse {
        path: "~/.hex/config.yaml".to_string(),
        workspace: "/ws".to_string(),
        data_dir: "/ws/.hex/data".to_string(),
        config: sample_view().config,
        options: sample_view().options,
        schema: None,
        revision: Some("sha256:saved".to_string()),
        changed: vec!["model.reasoningEffort".to_string()],
    };
    modal.apply_saved(&saved);
    assert_eq!(modal.revision.as_deref(), Some("sha256:saved"));
    assert!(!modal.busy);

    modal.mark_load_failed("reload failed");
    assert_eq!(modal.revision, None);
}

#[test]
fn harness_default_rows_show_and_persist_backend_defaults() {
    let mut preferences = DesktopPreferences::default();
    preferences.harness_defaults.insert(
        "codex".to_string(),
        crate::preferences::HarnessDefaults {
            model: Some("gpt-5-codex".to_string()),
            mode: Some("on-request".to_string()),
            ..Default::default()
        },
    );
    let mut modal = SettingsModal::loading_with_preferences(preferences);
    let model_row = modal
        .fields
        .iter()
        .find(|field| field.key() == "desktop.harness.codex.model")
        .expect("codex model row");
    assert_eq!(model_row.display(), "gpt-5-codex");
    let mode_row = modal
        .fields
        .iter()
        .find(|field| field.key() == "desktop.harness.codex.mode")
        .expect("codex mode row");
    assert_eq!(mode_row.display(), "on-request");
    // Unset backends render an empty row rather than a stale value.
    let gemini = modal
        .fields
        .iter()
        .find(|field| field.key() == "desktop.harness.gemini.model")
        .expect("gemini model row");
    assert_eq!(gemini.display(), "");

    let set_text = |modal: &mut SettingsModal, key: &str, text: &str| {
        for field in &mut modal.fields {
            if let SettingField::Text {
                key: field_key,
                value,
                cursor,
                ..
            } = field
            {
                if *field_key == key {
                    *value = text.to_string();
                    *cursor = value.len();
                }
            }
        }
    };
    set_text(&mut modal, "desktop.harness.codex.mode", "never");
    let changed = modal.changed_desktop_preferences().expect("dirty");
    assert_eq!(
        changed.harness_defaults["codex"].mode.as_deref(),
        Some("never")
    );
    assert_eq!(
        changed.harness_defaults["codex"].model.as_deref(),
        Some("gpt-5-codex"),
        "editing the mode keeps the model default"
    );

    // Clearing both values drops the backend's entry entirely.
    set_text(&mut modal, "desktop.harness.codex.mode", "");
    set_text(&mut modal, "desktop.harness.codex.model", "");
    let changed = modal.changed_desktop_preferences().expect("dirty");
    assert!(!changed.harness_defaults.contains_key("codex"));
}

#[test]
fn test_apply_view_builds_fields_and_dirty_tracking() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let keyboard_count = ShortcutId::ALL
        .into_iter()
        .filter(|id| id.available())
        .count();
    assert_eq!(modal.fields.len(), 64 + keyboard_count);
    assert_eq!(SettingsSection::ALL.len(), 27);
    assert_eq!(modal.fields[2].key(), "model.localModelId");
    assert_eq!(modal.fields[11].key(), "retention.workspaceTtl");
    assert_eq!(modal.fields[12].key(), "retention.casTtl");
    assert_eq!(modal.fields[13].key(), "retention.autoVacuum");
    assert_eq!(modal.fields[14].key(), "notifications.approvals");
    assert_eq!(modal.fields[15].key(), "notifications.alerts");
    assert_eq!(modal.fields[18].key(), "desktop.text_size");
    assert_eq!(modal.fields[19].key(), "desktop.appearance.monospace_code");
    assert_eq!(modal.fields[20].key(), "desktop.follow_agent_palette");
    assert_eq!(modal.fields[21].key(), "desktop.motion");
    assert_eq!(modal.fields[22].key(), "desktop.motion.follow_system");
    assert_eq!(modal.fields[23].key(), "desktop.sidebar");
    assert_eq!(modal.fields[24].key(), "desktop.context.warning");
    assert_eq!(modal.fields[25].key(), "desktop.context.critical");
    assert_eq!(modal.fields[26].key(), "desktop.context.limit");
    let channel = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.updates.channel")
        .unwrap();
    let telemetry = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.privacy.telemetry")
        .unwrap();
    assert_eq!(telemetry, channel + 1);
    assert_eq!(modal.fields[27].key(), "desktop.keybind.command_palette");
    assert_eq!(modal.dirty_count(), 0);

    // Choice cycling from the set value; dirty count follows.
    let effort_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "model.reasoningEffort")
        .unwrap();
    modal.selected = effort_idx;
    assert!(modal.cycle_choice(1));
    assert_eq!(modal.dirty_count(), 1);
    let updates = modal.dirty_updates();
    assert_eq!(
        updates,
        serde_json::json!({ "model": { "reasoningEffort": "medium" } })
    );

    // Cycle wraps within the backend-supplied vocabulary.
    let field = &modal.fields[effort_idx];
    let SettingField::Choice { options, value, .. } = field else {
        panic!("choice field");
    };
    assert_eq!(options.join(","), "none,low,medium,high");
    assert_eq!(value.as_deref(), Some("medium"));
}

#[test]
fn test_retention_fields_render_and_toggle_sends_bool() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());

    let ws_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "retention.workspaceTtl")
        .unwrap();
    assert_eq!(modal.fields[ws_idx].display(), "7d");
    let cas_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "retention.casTtl")
        .unwrap();
    assert_eq!(modal.fields[cas_idx].display(), "30d");
    let vacuum_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "retention.autoVacuum")
        .unwrap();
    assert_eq!(modal.fields[vacuum_idx].display(), "disabled");
    assert_eq!(modal.fields[vacuum_idx].label(), "Auto vacuum");
    assert_eq!(modal.dirty_count(), 0);

    // Enter toggles the bool and dirty tracking exposes a JSON boolean.
    modal.selected = vacuum_idx;
    modal.handle_key("enter");
    assert_eq!(modal.fields[vacuum_idx].display(), "enabled");
    assert_eq!(modal.dirty_count(), 1);
    assert_eq!(
        modal.dirty_updates(),
        serde_json::json!({ "retention": { "autoVacuum": true } })
    );
    modal.handle_key("enter");
    assert_eq!(modal.fields[vacuum_idx].display(), "disabled");
    assert_eq!(modal.dirty_count(), 0);

    // Arrows also toggle; left/right behave identically.
    modal.handle_key("right");
    assert_eq!(modal.fields[vacuum_idx].display(), "enabled");
    modal.handle_key("left");
    assert_eq!(modal.fields[vacuum_idx].display(), "disabled");

    // TTL choices cycle within the backend vocabulary.
    modal.selected = ws_idx;
    modal.handle_key("left");
    assert_eq!(modal.fields[ws_idx].display(), "72h");
    modal.handle_key("right");
    assert_eq!(modal.fields[ws_idx].display(), "7d");
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_notification_delivery_toggles_send_bool_updates() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());

    let approvals_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "notifications.approvals")
        .unwrap();
    assert_eq!(modal.fields[approvals_idx].display(), "enabled");
    let alerts_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "notifications.alerts")
        .unwrap();
    assert_eq!(modal.fields[alerts_idx].display(), "disabled");
    assert_eq!(modal.dirty_count(), 0);

    modal.selected = alerts_idx;
    modal.handle_key("enter");
    assert_eq!(
        modal.dirty_updates(),
        serde_json::json!({
            "notifications": { "alerts": true }
        })
    );
    assert_eq!(modal.dirty_count(), 1);
    // Backend rows never leak into desktop preference changes.
    assert!(modal.changed_desktop_preferences().is_none());
}

#[test]
fn test_settings_actions_activate_without_dirtying_settings() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());

    for (section, key) in [
        (SettingsSection::Model, "desktop.action.models"),
        (SettingsSection::Sessions, "desktop.action.sessions"),
        (SettingsSection::Cloud, "desktop.action.cloud"),
    ] {
        let index = modal
            .fields
            .iter()
            .position(|field| field.key() == key)
            .unwrap();
        modal.select_row(index);
        assert_eq!(modal.active_section, section);
        assert_eq!(modal.selected_action(), Some(key));
        assert_eq!(
            modal.handle_key("enter"),
            Some(SettingsAction::Activate(key))
        );
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
        assert!(modal.changed_desktop_preferences().is_none());
    }
}

#[test]
fn test_settings_actions_are_searchable_and_deep_linkable() {
    let mut modal = SettingsModal::loading();
    assert!(modal.request_setting("desktop.action.sessions"));
    assert_eq!(modal.active_section, SettingsSection::Sessions);
    assert_eq!(modal.selected_action(), Some("desktop.action.sessions"));
    assert_eq!(modal.dirty_count(), 0);

    modal.focus_search();
    modal.select_all_text();
    modal.push_char("Manage sessions");
    let index = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.action.sessions")
        .unwrap();
    assert_eq!(modal.search_results(), vec![index]);
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::Activate("desktop.action.sessions"))
    );
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_tool_inventory_is_live_searchable_and_read_only() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.select_group(SettingsPage::Tools);
    assert_eq!(modal.tools, InventoryState::Loading);
    assert_eq!(modal.selected_action(), Some("desktop.action.extensions"));

    modal.set_tools(vec![
        ToolDefinition {
            name: "write_file".to_string(),
            description: "Write a file".to_string(),
            parameters: serde_json::Value::Null,
            risk_class: Some("R3".to_string()),
        },
        ToolDefinition {
            name: "read_file".to_string(),
            description: "Read files from the workspace".to_string(),
            parameters: serde_json::Value::Null,
            risk_class: None,
        },
    ]);
    let info = modal
        .fields
        .iter()
        .filter(|field| {
            field.key() == "desktop.info.tools" && matches!(field, SettingField::Info { .. })
        })
        .collect::<Vec<_>>();
    assert_eq!(info.len(), 2);
    assert_eq!(info[0].label(), "read_file");
    assert_eq!(info[0].display(), "risk: unspecified");
    assert_eq!(info[1].label(), "write_file");
    assert_eq!(info[1].display(), "risk: R3");
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    assert!(modal.changed_desktop_preferences().is_none());

    modal.focus_search();
    modal.select_all_text();
    modal.push_char("read files");
    let read_file_index = modal
        .fields
        .iter()
        .position(|field| field.label() == "read_file")
        .unwrap();
    assert_eq!(modal.search_results(), vec![read_file_index]);
    assert_eq!(modal.handle_key("enter"), None);
    assert!(!modal.searching);
    assert!(!modal.editing);
    assert_eq!(modal.active_section, SettingsSection::Tools);

    modal.apply_view(&sample_view());
    assert_eq!(
        modal
            .fields
            .iter()
            .filter(|field| {
                field.key() == "desktop.info.tools" && matches!(field, SettingField::Info { .. })
            })
            .count(),
        2
    );
    modal.set_tools(Vec::new());
    assert_eq!(modal.tools, InventoryState::Empty);
    modal.set_tools_error("tools/list failed: permission denied");
    assert_eq!(
        modal.tools,
        InventoryState::Unavailable("tools/list failed: permission denied".to_string())
    );
    assert_eq!(modal.dirty_count(), 0);
}

fn sample_tool_policy() -> ToolsPolicyResponse {
    ToolsPolicyResponse {
        tools: vec![
            ToolPolicyEntry {
                definition: ToolDefinition {
                    name: "write_file".to_string(),
                    description: "Write a workspace file".to_string(),
                    parameters: serde_json::Value::Null,
                    risk_class: Some("R3".to_string()),
                },
                policy_mode: ToolPolicyMode::Ask,
                policy_default: true,
                policy_writable: true,
            },
            ToolPolicyEntry {
                definition: ToolDefinition {
                    name: "git_push_remote".to_string(),
                    description: "Push commits to a remote".to_string(),
                    parameters: serde_json::Value::Null,
                    risk_class: Some("R3".to_string()),
                },
                policy_mode: ToolPolicyMode::Allow,
                policy_default: false,
                policy_writable: true,
            },
            ToolPolicyEntry {
                definition: ToolDefinition {
                    name: "run_shell".to_string(),
                    description: "Run an unrestricted shell command".to_string(),
                    parameters: serde_json::Value::Null,
                    risk_class: Some("R4".to_string()),
                },
                policy_mode: ToolPolicyMode::Deny,
                policy_default: false,
                policy_writable: false,
            },
        ],
        revision: "sha256:policy-v1".to_string(),
    }
}

#[test]
fn test_tool_policy_cycles_applies_and_preserves_failed_drafts() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_tool_policy(sample_tool_policy());
    assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v1"));
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    assert!(modal.changed_desktop_preferences().is_none());

    let write_index = modal
        .fields
        .iter()
        .position(|field| field.label() == "write_file")
        .unwrap();
    assert_eq!(modal.fields[write_index].display(), "default (ask)");
    let git_index = modal
        .fields
        .iter()
        .position(|field| field.label() == "git_push_remote")
        .unwrap();
    assert_eq!(modal.fields[git_index].display(), "allow");
    let fixed_index = modal
        .fields
        .iter()
        .position(|field| field.label() == "run_shell")
        .unwrap();
    assert_eq!(modal.fields[fixed_index].display(), "deny · fixed");

    modal.select_row(fixed_index);
    assert!(!modal.cycle_tool_policy(1));
    assert!(!modal.cycle_tool_policy(-1));
    assert_eq!(modal.handle_key("enter"), None);
    assert!(!modal.busy);
    assert!(modal.tool_policy_drafts.is_empty());

    modal.select_row(write_index);
    assert!(modal.cycle_tool_policy(1));
    assert_eq!(
        modal.tool_policy_drafts.get("write_file"),
        Some(&ToolPolicyMode::Allow)
    );
    assert!(modal.cycle_tool_policy(-1));
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::SaveToolPolicy(
            "write_file".to_string(),
            ToolPolicyMode::Default,
        ))
    );
    assert!(modal.busy);
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.desktop_dirty_count(), 0);

    modal.fail_tool_policy("revision conflict");
    assert!(!modal.busy);
    assert!(modal
        .error
        .as_deref()
        .unwrap()
        .contains("revision conflict"));
    assert_eq!(
        modal.tool_policy_drafts.get("write_file"),
        Some(&ToolPolicyMode::Default)
    );

    assert!(modal.cycle_tool_policy(-1));
    assert_eq!(
        modal.tool_policy_drafts.get("write_file"),
        Some(&ToolPolicyMode::Deny)
    );
    let mut response = sample_tool_policy();
    response.tools[0].policy_mode = ToolPolicyMode::Deny;
    response.tools[0].policy_default = false;
    response.revision = "sha256:policy-v2".to_string();
    modal.apply_tool_policy(
        ToolPolicyMutationResponse {
            tools: response.tools,
            revision: response.revision,
            changed: vec!["write_file".to_string()],
        },
        "write_file".to_string(),
    );
    assert!(!modal.busy);
    assert!(modal.tool_policy_drafts.is_empty());
    assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v2"));
    assert_eq!(modal.fields[modal.selected].label(), "write_file");
    assert_eq!(modal.fields[modal.selected].display(), "deny");
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
}

#[test]
fn test_tool_policy_is_searchable_deep_linkable_and_survives_config_refresh() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_tool_policy(sample_tool_policy());
    assert!(modal.request_setting("desktop.info.tools"));
    assert_eq!(modal.active_section, SettingsSection::Tools);
    assert!(matches!(
        modal.fields.get(modal.selected),
        Some(SettingField::ToolPolicy { .. })
    ));

    modal.focus_search();
    modal.select_all_text();
    modal.push_char("R4");
    let fixed_index = modal
        .fields
        .iter()
        .position(|field| field.label() == "run_shell")
        .unwrap();
    assert_eq!(modal.search_results(), vec![fixed_index]);
    assert_eq!(modal.handle_key("enter"), None);
    assert!(!modal.searching);
    assert_eq!(modal.selected, fixed_index);

    let write_index = modal
        .fields
        .iter()
        .position(|field| field.label() == "write_file")
        .unwrap();
    modal.select_row(write_index);
    assert!(modal.cycle_tool_policy(1));
    modal.apply_view(&sample_view());
    assert_eq!(
        modal
            .fields
            .iter()
            .filter(|field| matches!(field, SettingField::ToolPolicy { .. }))
            .count(),
        3
    );
    assert_eq!(
        modal.tool_policy_drafts.get("write_file"),
        Some(&ToolPolicyMode::Allow)
    );
    assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v1"));
    modal.mark_load_failed("config reload failed");
    assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v1"));
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
}

fn sample_provider(
    id: &str,
    name: &str,
    source: ProviderCredentialSource,
    writable: bool,
) -> ProviderDescriptor {
    ProviderDescriptor {
        id: id.to_string(),
        name: name.to_string(),
        category: "featured".to_string(),
        requires_api_key: writable,
        credential_env_var: writable.then(|| format!("{}_API_KEY", id.to_uppercase())),
        credential_configured: !matches!(source, ProviderCredentialSource::None),
        credential_source: source,
        credential_writable: writable,
        base_url_env_var: writable.then(|| format!("{}_BASE_URL", id.to_uppercase())),
        default_base_url: format!("https://{id}.invalid/v1"),
        effective_base_url: Some(format!("https://{id}.invalid/v1")),
        endpoint_source: Some(ProviderEndpointSource::Default),
        endpoint_env_var: None,
        endpoint_writable: writable,
        signup_url: Some(format!("https://{id}.invalid/keys")),
        description: format!("{name} test provider"),
    }
}

#[test]
fn test_provider_credentials_are_masked_searchable_and_outside_config_saves() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_providers(ProvidersListResponse {
        storage: ProviderCredentialStorage {
            path: "/tmp/credentials.env".to_string(),
            scope: "config_dir".to_string(),
        },
        providers: vec![
            sample_provider(
                "anthropic",
                "Anthropic",
                ProviderCredentialSource::None,
                true,
            ),
            sample_provider(
                "openai",
                "OpenAI",
                ProviderCredentialSource::CredentialsFile,
                true,
            ),
            sample_provider(
                "bedrock",
                "Bedrock",
                ProviderCredentialSource::NotSupported,
                false,
            ),
        ],
    });
    modal.select_section(SettingsSection::Providers);
    assert_eq!(modal.section_indices().len(), 3);
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    assert!(modal.changed_desktop_preferences().is_none());

    modal.focus_search();
    modal.select_all_text();
    modal.push_char("ANTHROPIC_API_KEY");
    let anthropic_index = modal
        .fields
        .iter()
        .position(|field| field.label() == "Anthropic")
        .unwrap();
    assert_eq!(modal.search_results(), vec![anthropic_index]);
    modal.handle_key("enter");
    assert!(!modal.searching);
    assert!(modal.editing);
    assert_eq!(modal.active_section, SettingsSection::Providers);
    assert_eq!(modal.selected, anthropic_index);

    modal.push_char("sk-test-only");
    modal.select_all_text();
    assert_eq!(modal.selected_text().as_deref(), Some("sk-test-only"));
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::SaveProviderCredential(
            "anthropic".to_string(),
            "sk-test-only".to_string(),
        ))
    );
    assert!(modal.busy);

    modal.fail_provider_credential("save failed");
    assert!(modal.editing);
    modal.cancel_edit();
    modal.select_row(anthropic_index);
    modal.push_char("sk-cancelled");
    modal.cancel_edit();
    assert!(!modal.editing);
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_provider_credential_validation_and_confirmed_removal() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_providers(ProvidersListResponse {
        storage: ProviderCredentialStorage {
            path: "/tmp/credentials.env".to_string(),
            scope: "config_dir".to_string(),
        },
        providers: vec![sample_provider(
            "openai",
            "OpenAI",
            ProviderCredentialSource::CredentialsFile,
            true,
        )],
    });
    let index = modal
        .fields
        .iter()
        .position(|field| field.label() == "OpenAI")
        .unwrap();
    modal.select_row(index);
    modal.push_char("has space");
    assert_eq!(modal.handle_key("enter"), None);
    assert!(modal.error.as_deref().unwrap().contains("whitespace"));
    assert!(!modal.busy);
    modal.cancel_edit();

    assert_eq!(modal.request_provider_delete("openai"), None);
    assert_eq!(
        modal.provider_delete_confirmation.as_deref(),
        Some("openai")
    );
    assert_eq!(
        modal.request_provider_delete("openai"),
        Some(SettingsAction::DeleteProviderCredential(
            "openai".to_string()
        ))
    );
    assert!(modal.busy);
}

#[test]
fn test_provider_mutation_updates_status_and_clears_the_secret_draft() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_providers(ProvidersListResponse {
        storage: ProviderCredentialStorage {
            path: "/tmp/credentials.env".to_string(),
            scope: "config_dir".to_string(),
        },
        providers: vec![sample_provider(
            "anthropic",
            "Anthropic",
            ProviderCredentialSource::None,
            true,
        )],
    });
    let index = modal
        .fields
        .iter()
        .position(|field| field.label() == "Anthropic")
        .unwrap();
    modal.select_row(index);
    modal.push_char("sk-test-only");
    let mut provider = sample_provider(
        "anthropic",
        "Anthropic",
        ProviderCredentialSource::CredentialsFile,
        true,
    );
    provider.credential_configured = true;
    assert!(modal.apply_provider_credential(provider, true, false));
    assert!(!modal.editing);
    assert!(!modal.busy);
    assert!(modal.provider_drafts.is_empty());
    assert_eq!(
        modal.fields[index].display(),
        "Configured · credentials file"
    );
    assert!(modal
        .status
        .as_deref()
        .unwrap()
        .contains("credential saved"));
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_provider_endpoint_edit_validation_reset_and_refresh_preservation() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let response = ProvidersListResponse {
        storage: ProviderCredentialStorage {
            path: "/tmp/credentials.env".to_string(),
            scope: "config_dir".to_string(),
        },
        providers: vec![
            sample_provider(
                "anthropic",
                "Anthropic",
                ProviderCredentialSource::None,
                true,
            ),
            sample_provider("openai", "OpenAI", ProviderCredentialSource::None, true),
        ],
    };
    modal.set_providers(response.clone());
    modal.select_section(SettingsSection::Providers);
    assert!(modal.request_provider_endpoint_edit("anthropic"));
    assert_eq!(modal.fields[modal.selected].label(), "Anthropic");
    assert_eq!(
        modal.text_selection().map(|(value, _, _)| value).as_deref(),
        Some("https://anthropic.invalid/v1")
    );

    modal.select_all_text();
    modal.push_char("https://user:pass@proxy.invalid/v1");
    assert_eq!(modal.handle_key("enter"), None);
    assert!(modal.error.as_deref().unwrap().contains("user information"));
    assert!(!modal.busy);

    modal.select_all_text();
    modal.push_char("https://proxy.invalid/v1");
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::SaveProviderEndpoint(
            "anthropic".to_string(),
            "https://proxy.invalid/v1".to_string(),
        ))
    );
    assert!(modal.busy);
    modal.fail_provider_endpoint("endpoint write denied");
    assert!(modal.editing);
    assert_eq!(
        modal.text_selection().map(|(value, _, _)| value).as_deref(),
        Some("https://proxy.invalid/v1")
    );

    modal.set_providers(response.clone());
    assert!(modal.editing);
    assert_eq!(
        modal.text_selection().map(|(value, _, _)| value).as_deref(),
        Some("https://proxy.invalid/v1")
    );
    modal.select_all_text();
    modal.backspace();
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::SaveProviderEndpoint(
            "anthropic".to_string(),
            String::new(),
        ))
    );
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
}

#[test]
fn test_provider_model_endpoint_links_to_the_existing_config_field() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let mut provider = sample_provider(
        "anthropic",
        "Anthropic",
        ProviderCredentialSource::None,
        true,
    );
    provider.endpoint_source = Some(ProviderEndpointSource::ModelConfig);
    provider.endpoint_writable = false;
    provider.effective_base_url = Some("https://model-config.invalid/v1".to_string());
    modal.set_providers(ProvidersListResponse {
        storage: ProviderCredentialStorage {
            path: "/tmp/credentials.env".to_string(),
            scope: "config_dir".to_string(),
        },
        providers: vec![provider],
    });
    assert!(modal.request_provider_endpoint_edit("anthropic"));
    assert_eq!(modal.active_section, SettingsSection::Model);
    assert!(modal.editing);
    assert!(matches!(
        modal.fields.get(modal.selected),
        Some(SettingField::Text { key, .. }) if *key == "model.cloudBaseUrl"
    ));
    assert!(modal.provider_drafts.is_empty());
}

#[test]
fn test_skill_inventory_parses_gates_and_preserves_read_only_state() {
    let output =
        "Registered Skills (2):\n  • write_docs (gate: review)\n  • audit_code (gate: allow)";
    let skills = parse_skills_output(output).unwrap();
    assert_eq!(skills.len(), 2);
    assert_eq!(skills[0].name, "audit_code");
    assert_eq!(skills[0].detail, "gate: allow");
    assert_eq!(skills[1].name, "write_docs");
    assert_eq!(skills[1].detail, "gate: review");
    assert!(parse_skills_output("No skills registered in the ledger.")
        .unwrap()
        .is_empty());
    assert!(parse_skills_output("unexpected output").is_err());
    assert!(parse_skills_output("Registered Skills (1):").is_err());

    let mut truncated = String::from("Registered Skills (21):\n");
    for index in 0..20 {
        truncated.push_str(&format!("  • skill_{index:02} (gate: allow)\n"));
    }
    let skills = parse_skills_output(&truncated).unwrap();
    assert_eq!(skills.len(), 21);
    assert_eq!(skills.last().unwrap().name, "Additional skills not shown");
    assert_eq!(skills.last().unwrap().detail, "21 registered");

    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_skills_output(output);
    modal.select_section(SettingsSection::Skills);
    let selected_label = modal.fields[modal.selected].label().to_string();
    modal.set_tools(vec![ToolDefinition {
        name: "read_file".to_string(),
        description: "Read files".to_string(),
        parameters: serde_json::Value::Null,
        risk_class: Some("R1".to_string()),
    }]);
    assert_eq!(modal.fields[modal.selected].label(), selected_label);
    assert_eq!(modal.active_section, SettingsSection::Skills);
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    assert!(modal.changed_desktop_preferences().is_none());

    modal.focus_search();
    modal.select_all_text();
    modal.push_char("audit_code");
    assert_eq!(
        modal.search_results(),
        vec![modal
            .fields
            .iter()
            .position(|field| field.label() == "audit_code")
            .unwrap()]
    );
    assert_eq!(modal.handle_key("enter"), None);
    assert!(!modal.editing);
    assert_eq!(modal.active_section, SettingsSection::Skills);

    modal.apply_view(&sample_view());
    assert!(matches!(&modal.skills, InventoryState::Ready(_)));
    modal.set_skills_output("No skills registered in the ledger.");
    assert_eq!(modal.skills, InventoryState::Empty);
    modal.set_skills_error("/skills failed: permission denied");
    assert_eq!(
        modal.skills,
        InventoryState::Unavailable("/skills failed: permission denied".to_string())
    );
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_gc_preview_renders_read_only_info_row() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let base_len = modal.fields.len();
    assert!(modal
        .fields
        .iter()
        .all(|field| field.key() != "desktop.info.gcPreview"));

    modal.busy = true;
    modal.set_gc_preview(GcPreviewResponse {
        total_bytes_reclaimed: 4096,
        total_reclaimed_human: "4.0 KB".to_string(),
        workspaces_deleted: 1,
        snapshots_deleted: 2,
        cas_blobs_deleted: 3,
        duration_ms: 12,
        ..Default::default()
    });
    assert!(!modal.busy);
    assert_eq!(modal.error, None);
    assert_eq!(modal.fields.len(), base_len + 1);
    assert!(matches!(
        modal.fields.last(),
        Some(SettingField::Info {
            key: "desktop.info.gcPreview",
            value,
            description,
            ..
        }) if value == "4.0 KB"
            && description
                .contains("Would prune 1 workspaces, 2 snapshots, and 3 CAS blobs in 12 ms.")
            && description.contains("Nothing was deleted.")
    ));
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    assert!(modal.changed_desktop_preferences().is_none());

    // The action row routes through Activate and never dirties the view.
    let action_index = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.action.gcPreview")
        .unwrap();
    modal.selected = action_index;
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::Activate("desktop.action.gcPreview"))
    );
    assert_eq!(modal.dirty_count(), 0);

    // The preview row joins the Cleanup card on the Maintenance page.
    modal.select_section(SettingsSection::Cleanup);
    assert!(modal.section_indices().contains(&(modal.fields.len() - 1)));

    modal.set_gc_preview(GcPreviewResponse {
        errors: vec!["snapshot missing".to_string()],
        ..Default::default()
    });
    assert!(matches!(
        modal.fields.last(),
        Some(SettingField::Info { description, .. }) if description.contains("1 error(s)")
    ));
}

#[test]
fn test_storage_breakdown_and_two_step_clean_arming() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    assert!(!modal.gc_confirm_armed);
    assert!(!modal.clean_confirm_armed);

    modal.set_storage_breakdown(StorageBreakdownResponse {
        total_hex_human: "2.40 GB".to_string(),
        total_build_cache_human: "13.00 GB".to_string(),
        disk_free_human: "222.00 GB".to_string(),
        build_caches: vec![hex_protocol::models::BuildCacheEntry {
            id: "target".to_string(),
            size_human: "13.00 GB".to_string(),
            git_tracked_files: 0,
            safe_to_clean: true,
            ..Default::default()
        }],
        ..Default::default()
    });
    assert!(modal
        .fields
        .iter()
        .any(|f| matches!(f, SettingField::Info { key: "desktop.info.storageBreakdown", value, .. } if value.contains("13.00 GB caches"))));

    modal.arm_gc_run(GcPreviewResponse {
        dry_run: true,
        total_reclaimed_human: "120.0 MB".to_string(),
        workspaces_deleted: 2,
        ..Default::default()
    });
    assert!(modal.gc_confirm_armed);

    modal.set_clean_preview(CleanArtifactsResponse {
        dry_run: true,
        targets_cleaned: vec!["target".to_string()],
        files_removed: 404_013,
        logical_reclaimed_human: "68.40 GB".to_string(),
        ..Default::default()
    });
    assert!(modal.clean_confirm_armed);

    // Switching sections resets destructive confirmations cleanly.
    modal.select_section(SettingsSection::Model);
    assert!(!modal.gc_confirm_armed);
    assert!(!modal.clean_confirm_armed);
}

#[test]
fn test_skill_status_rows_toggle_and_dispatch_runtime_command() {
    let output = "Registered Skills (3):\n  • audit_code (gate: ALLOW, status: active)\n  • offline_pack (gate: ALLOW, status: disabled)\n  • quarantine_me (gate: QUARANTINE, status: quarantined)";
    let skills = parse_skills_output(output).unwrap();
    assert_eq!(skills[0].name, "audit_code");
    assert_eq!(skills[0].status.as_deref(), Some("active"));
    assert_eq!(skills[1].name, "offline_pack");
    assert_eq!(skills[1].status.as_deref(), Some("disabled"));

    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_skills_output(output);
    modal.select_section(SettingsSection::Skills);

    // Active skills render as enabled Skill rows; quarantined stays Info.
    let enabled_index = modal
        .fields
        .iter()
        .position(|field| matches!(field, SettingField::Skill { enabled: true, .. }))
        .unwrap();
    let disabled_index = modal
        .fields
        .iter()
        .position(|field| matches!(field, SettingField::Skill { enabled: false, .. }))
        .unwrap();
    assert!(matches!(
        modal.fields.get(disabled_index),
        Some(SettingField::Skill { name, .. }) if name == "offline_pack"
    ));
    let quarantined_index = modal
        .fields
        .iter()
        .position(
            |field| matches!(field, SettingField::Info { label, .. } if label == "quarantine_me"),
        )
        .unwrap();
    assert!(quarantined_index > disabled_index);

    // Enter without a draft is a no-op; a peek flip commits on Enter.
    modal.select_row(enabled_index);
    assert_eq!(modal.handle_key("enter"), None);
    assert!(modal.skill_drafts.is_empty());
    modal.handle_key("right");
    assert_eq!(modal.skill_drafts.get("audit_code"), Some(&false));
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::ToggleSkill("audit_code".to_string(), false))
    );
    assert!(modal.busy);
    // The draft survives dispatch so a failed toggle keeps the intent…
    assert_eq!(modal.skill_drafts.get("audit_code"), Some(&false));
    modal.fail_skill_toggle("/skill failed: ledger unavailable");
    assert!(!modal.busy);
    assert_eq!(modal.skill_drafts.get("audit_code"), Some(&false));
    // …and a successful apply clears it while the refresh runs.
    modal.apply_skill_toggle("audit_code", "Skill audit_code disabled.");
    assert!(modal.skill_drafts.is_empty());
    assert!(modal.busy);
    // The inventory refresh that chat.rs issues next clears the busy gate.
    modal.busy = false;

    // Disabled skills toggle the other way.
    modal.select_row(disabled_index);
    modal.handle_key("left");
    assert_eq!(modal.skill_drafts.get("offline_pack"), Some(&true));
    assert_eq!(
        modal.handle_key("enter"),
        Some(SettingsAction::ToggleSkill(
            "offline_pack".to_string(),
            true
        ))
    );

    // Skill toggles never leak into the config dirty diff.
    assert_eq!(modal.dirty_count(), 0);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));

    // Refreshing the inventory rebuilds rows and preserves the selection.
    modal.set_skills_output(output);
    assert!(matches!(
        modal.fields.get(modal.selected),
        Some(SettingField::Skill { name, .. }) if name == "offline_pack"
    ));
}

#[test]
fn test_visual_notification_preferences_save_locally() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    for key in [
        "desktop.notifications.approval_badges",
        "desktop.notifications.update_badges",
        "desktop.notifications.update_banners",
    ] {
        let index = modal
            .fields
            .iter()
            .position(|field| field.key() == key)
            .unwrap();
        assert_eq!(modal.fields[index].display(), "enabled");
        modal.select_row(index);
        assert_eq!(modal.fields[index].display(), "disabled");
    }

    assert_eq!(modal.desktop_dirty_count(), 3);
    assert_eq!(modal.dirty_count(), 3);
    assert!(modal.dirty_updates().as_object().unwrap().is_empty());
    let preferences = modal.changed_desktop_preferences().unwrap();
    assert!(!preferences.approval_badges);
    assert!(!preferences.update_badges);
    assert!(!preferences.update_banners);
}

#[test]
fn test_update_channel_and_telemetry_preferences_save_locally() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());

    let channel = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.updates.channel")
        .unwrap();
    assert_eq!(modal.fields[channel].display(), "stable");
    modal.select_row(channel);
    assert_eq!(modal.fields[channel].display(), "beta");

    let telemetry = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.privacy.telemetry")
        .unwrap();
    assert_eq!(modal.fields[telemetry].display(), "disabled");
    modal.select_row(telemetry);
    assert_eq!(modal.fields[telemetry].display(), "enabled");

    assert_eq!(modal.desktop_dirty_count(), 2);
    assert!(modal.dirty_updates().as_object().unwrap().is_empty());
    let preferences = modal.changed_desktop_preferences().unwrap();
    assert_eq!(preferences.update_channel, "beta");
    assert!(preferences.telemetry_opt_in);
}

#[test]
fn test_context_budget_preferences_save_locally() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    for (key, expected) in [
        ("desktop.context.warning", "70%"),
        ("desktop.context.critical", "90%"),
        ("desktop.context.limit", "128k"),
    ] {
        let index = modal
            .fields
            .iter()
            .position(|field| field.key() == key)
            .unwrap();
        assert_eq!(modal.fields[index].display(), expected);
        modal.select_row(index);
    }

    assert_eq!(modal.desktop_dirty_count(), 3);
    assert!(modal.dirty_updates().as_object().unwrap().is_empty());
    let preferences = modal.changed_desktop_preferences().unwrap();
    assert_eq!(preferences.context_warning_percent, 80);
    assert_eq!(preferences.context_critical_percent, 95);
    assert_eq!(preferences.context_limit_tokens, 200_000);
}

#[test]
fn test_keybind_capture_clear_reset_and_conflict_validation() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let index = modal
        .fields
        .iter()
        .position(|field| field.key() == ShortcutId::CommandPalette.setting_key())
        .unwrap();
    let original = modal.fields[index].display();

    modal.select_row(index);
    assert_eq!(
        modal.capturing_keybind(),
        Some(ShortcutId::CommandPalette.setting_key())
    );
    modal.capture_keystroke("cmd");
    assert!(modal.capturing_keybind().is_some());
    modal.capture_keystroke("escape");
    assert!(modal.capturing_keybind().is_none());
    assert_eq!(modal.fields[index].display(), original);

    modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
    modal.capture_keystroke("cmd-alt-p");
    assert!(modal.capturing_keybind().is_none());
    assert_eq!(modal.dirty_count(), 1);
    assert_eq!(modal.validation_error(), None);
    let preferences = modal.changed_desktop_preferences().unwrap();
    assert_eq!(
        preferences.keybindings[ShortcutId::CommandPalette.id()],
        shortcuts::canonical_keystroke("cmd-alt-p").unwrap()
    );
    assert!(modal.dirty_updates().as_object().unwrap().is_empty());

    modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
    modal.capture_keystroke("secondary-c");
    assert!(modal.validation_error().unwrap().contains("Copy"));

    modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
    modal.capture_keystroke("backspace");
    let preferences = modal.changed_desktop_preferences().unwrap();
    assert_eq!(preferences.keybindings[ShortcutId::CommandPalette.id()], "");
    assert_eq!(modal.validation_error(), None);

    modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
    modal.capture_keystroke("secondary-r");
    assert!(modal.changed_desktop_preferences().is_none());
    assert_eq!(modal.fields[index].display(), original);
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_keybind_reset_removes_a_persisted_override() {
    let preferences = DesktopPreferences {
        keybindings: BTreeMap::from([(
            ShortcutId::CommandPalette.id().to_string(),
            "cmd-alt-p".to_string(),
        )]),
        ..DesktopPreferences::default()
    };
    let mut modal = SettingsModal::loading_with_preferences(preferences);
    modal.begin_keybind_capture(ShortcutId::CommandPalette.setting_key());
    modal.capture_keystroke("secondary-r");

    let preferences = modal.changed_desktop_preferences().unwrap();
    assert!(!preferences
        .keybindings
        .contains_key(ShortcutId::CommandPalette.id()));
    assert_eq!(modal.dirty_count(), 1);
}

#[test]
fn test_explicitly_unbound_shortcut_stays_unbound_when_reloaded() {
    let preferences = DesktopPreferences {
        keybindings: BTreeMap::from([(ShortcutId::CommandPalette.id().to_string(), String::new())]),
        ..DesktopPreferences::default()
    };
    let mut modal = SettingsModal::loading_with_preferences(preferences);
    let palette_index = modal
        .fields
        .iter()
        .position(|field| field.key() == ShortcutId::CommandPalette.setting_key())
        .unwrap();
    assert!(matches!(
        &modal.fields[palette_index],
        SettingField::Keybind { value: None, .. }
    ));
    assert_eq!(modal.fields[palette_index].display(), "Unbound");
    assert_eq!(modal.desktop_dirty_count(), 0);

    modal.begin_keybind_capture(ShortcutId::NewChat.setting_key());
    modal.capture_keystroke("cmd-alt-p");
    let preferences = modal.changed_desktop_preferences().unwrap();
    assert_eq!(preferences.keybindings[ShortcutId::CommandPalette.id()], "");

    let modal = SettingsModal::loading_with_preferences(preferences);
    assert!(matches!(
        &modal.fields[palette_index],
        SettingField::Keybind { value: None, .. }
    ));
    assert_eq!(modal.desktop_dirty_count(), 0);
}

#[test]
fn test_split_navigation_scopes_rows_to_the_active_page() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let page_of = |modal: &SettingsModal, index: usize| {
        setting_descriptor(modal.fields[index].key()).section.page()
    };
    // Rows of a page are listed card by card, in the page's card order.
    let assert_page_rows = |modal: &SettingsModal, page: SettingsPage| {
        let rows = modal.section_indices();
        assert!(!rows.is_empty(), "{page:?} has rows");
        assert!(rows.iter().all(|index| page_of(modal, *index) == page));
        let card_order = rows
            .iter()
            .map(|index| {
                let section = setting_descriptor(modal.fields[*index].key()).section;
                page.sections().iter().position(|s| *s == section).unwrap()
            })
            .collect::<Vec<_>>();
        assert!(card_order.windows(2).all(|pair| pair[0] <= pair[1]));
    };

    assert_eq!(modal.active_section, SettingsSection::Interface);
    assert_eq!(modal.active_group(), SettingsPage::General);
    assert_page_rows(&modal, SettingsPage::General);
    let rows = modal.section_indices();
    modal.selected = rows[0];
    modal.handle_key("down");
    assert_eq!(modal.selected, rows[1]);

    modal.handle_key("pageup");
    assert_eq!(modal.active_group(), SettingsPage::About);
    modal.handle_key("pageup");
    assert_eq!(modal.active_group(), SettingsPage::Cloud);
    assert_eq!(modal.active_section, SettingsSection::Cloud);

    modal.select_group(SettingsPage::Models);
    assert_eq!(modal.active_section, SettingsSection::Model);
    assert_page_rows(&modal, SettingsPage::Models);
    assert_eq!(modal.selected, modal.section_indices()[0]);

    modal.select_section(SettingsSection::Runtime);
    assert_eq!(modal.active_section, SettingsSection::Runtime);
    assert_eq!(modal.active_group(), SettingsPage::Behaviour);
    let first_runtime = modal
        .fields
        .iter()
        .position(|field| setting_descriptor(field.key()).section == SettingsSection::Runtime)
        .unwrap();
    assert_eq!(modal.selected, first_runtime);

    modal.select_row(0);
    assert_eq!(
        modal.active_section,
        setting_descriptor(modal.fields[0].key()).section
    );
    assert_eq!(modal.active_group(), page_of(&modal, 0));
    assert_eq!(modal.selected, 0);
}

#[test]
fn restore_defaults_resets_only_the_active_page() {
    let mut modal = SettingsModal::loading();
    modal.select_group(SettingsPage::Appearance);
    assert!(!modal.can_restore_defaults());
    let density = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.density")
        .unwrap();
    let motion = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.motion")
        .unwrap();
    // Picking a value moves to that setting's page, so finish on Appearance.
    modal.set_choice(motion, "off".to_string());
    modal.set_choice(density, "compact".to_string());
    assert_eq!(modal.active_group(), SettingsPage::Appearance);
    assert!(modal.can_restore_defaults());

    assert!(modal.restore_page_defaults());
    assert!(!modal.can_restore_defaults());
    assert_ne!(modal.fields[density].display(), "compact");
    // Motion lives on General, so it keeps its value.
    assert_eq!(modal.fields[motion].display(), "off");
}

#[test]
fn test_max_turns_serializes_as_an_integer() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let max_turns_idx = modal
        .fields
        .iter()
        .position(|field| field.key() == "runtime.maxTurns")
        .unwrap();

    modal.select_row(max_turns_idx);
    modal.select_all_text();
    modal.push_char("120");
    modal.handle_key("enter");

    assert_eq!(modal.validation_error(), None);
    assert_eq!(
        modal.dirty_updates(),
        serde_json::json!({ "runtime": { "maxTurns": 120 } })
    );
    assert!(modal.dirty_updates()["runtime"]["maxTurns"].is_number());
}

#[test]
fn test_invalid_max_turns_blocks_save() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let max_turns_idx = modal
        .fields
        .iter()
        .position(|field| field.key() == "runtime.maxTurns")
        .unwrap();

    modal.select_row(max_turns_idx);
    modal.select_all_text();
    modal.push_char("0");
    modal.handle_key("enter");
    modal.selected = modal.fields.len();

    assert!(modal.validation_error().unwrap().contains("1 and 1000"));
    assert_eq!(modal.handle_key("enter"), None);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
}

#[test]
fn test_text_editing_commit_and_cancel() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let provider_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "model.cloudProvider")
        .unwrap();
    modal.selected = provider_idx;

    modal.handle_key("enter"); // start editing (field prefilled)
    assert!(modal.editing);
    // Editing appends to the prefilled value; clear it first.
    for _ in 0..6 {
        modal.backspace();
    }
    modal.push_char("a");
    modal.push_char("n");
    modal.push_char("t");
    assert_eq!(modal.dirty_count(), 1);
    modal.handle_key("enter"); // commit
    assert!(!modal.editing);
    let updates = modal.dirty_updates();
    assert_eq!(updates["model"]["cloudProvider"], "ant");

    // Esc cancels the in-flight edit back to the pre-edit value.
    modal.handle_key("enter"); // start editing again
    modal.push_char("x");
    modal.cancel_edit();
    assert_eq!(modal.dirty_count(), 1); // only the committed edit remains
    assert_eq!(modal.fields[provider_idx].display(), "ant");
}

#[test]
fn test_text_cursor_editing_and_grapheme_deletion() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    let provider_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "model.cloudProvider")
        .unwrap();
    modal.selected = provider_idx;
    modal.handle_key("enter");

    modal.handle_key("left");
    modal.handle_key("left");
    modal.push_char("x");
    assert_eq!(modal.fields[provider_idx].display(), "gemixni");
    modal.backspace();
    assert_eq!(modal.fields[provider_idx].display(), "gemini");
    modal.delete();
    assert_eq!(modal.fields[provider_idx].display(), "gemii");

    modal.handle_key("home");
    modal.push_char("a");
    modal.handle_key("end");
    modal.push_char("z");
    assert_eq!(modal.fields[provider_idx].display(), "agemiiz");
    modal.cancel_edit();
    assert_eq!(modal.fields[provider_idx].display(), "gemini");
    let SettingField::Text { cursor, .. } = &modal.fields[provider_idx] else {
        panic!("text field");
    };
    assert_eq!(*cursor, "gemini".len());

    let value = "e\u{301}👩\u{200d}💻x".to_string();
    modal.fields[provider_idx] = SettingField::Text {
        key: "model.cloudProvider",
        label: "Provider",
        cursor: value.len(),
        value,
        required: true,
    };
    modal.handle_key("enter");
    modal.handle_key("left");
    modal.push_char("!");
    assert_eq!(
        modal.fields[provider_idx].display(),
        "e\u{301}👩\u{200d}💻!x"
    );
    modal.backspace();
    modal.handle_key("left");
    modal.delete();
    assert_eq!(modal.fields[provider_idx].display(), "e\u{301}x");
}

#[test]
fn test_row_navigation_commits_text_and_preserves_choice_cycling() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.select_section(SettingsSection::Model);
    modal.handle_key("enter");
    modal.push_char("x");
    modal.handle_key("down");
    assert!(!modal.editing);
    assert_eq!(modal.selected, 1);
    assert_eq!(modal.fields[0].display(), "geminix");
    assert_eq!(modal.fields[1].display(), "gemini-3.8-flash");

    let effort_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "model.reasoningEffort")
        .unwrap();
    modal.selected = effort_idx;
    modal.handle_key("left");
    assert_eq!(modal.fields[effort_idx].display(), "none");
    modal.handle_key("right");
    assert_eq!(modal.fields[effort_idx].display(), "low");
}

#[test]
fn test_search_ranks_matches_and_reveals_across_sections() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());

    modal.focus_search();
    modal.push_char("model.cloud");
    assert_eq!(modal.search_results(), vec![0, 1, 6]);
    assert_eq!(modal.selected, 0);

    modal.select_all_text();
    modal.push_char("Model ID");
    let results = modal.search_results();
    assert_eq!(&results[..2], &[1, 2], "the model fields rank first");
    // Per-backend default rows also describe a "model id".
    assert!(results[2..]
        .iter()
        .all(|index| modal.fields[*index].key().starts_with("desktop.harness.")));
    modal.handle_key("enter");
    assert!(!modal.searching);
    assert!(modal.search_query.is_empty());
    assert_eq!(modal.active_section, SettingsSection::Model);
    assert_eq!(modal.selected, 1);
    assert!(modal.editing);

    modal.focus_search();
    modal.push_char("learn");
    assert_eq!(modal.search_results(), vec![10]);
    assert_eq!(modal.selected, 10);
    modal.handle_key("enter");
    assert_eq!(modal.active_section, SettingsSection::Runtime);
    assert_eq!(modal.selected, 10);
    assert!(!modal.editing);
    assert_eq!(modal.fields[10].display(), "off");
}

#[test]
fn test_search_editing_and_empty_results_do_not_change_settings() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());

    modal.handle_key("/");
    assert!(modal.searching);
    modal.push_char("maxx");
    assert_eq!(modal.search_results(), Vec::<usize>::new());
    assert_eq!(modal.selected, modal.fields.len());
    modal.backspace();
    assert_eq!(modal.search_query, "max");
    assert_eq!(modal.search_results(), vec![7]);
    modal.handle_key("home");
    modal.handle_key("shift-right");
    assert_eq!(modal.selected_text().as_deref(), Some("m"));
    modal.push_char("M");
    assert_eq!(modal.search_query, "Max");
    assert_eq!(modal.search_results(), vec![7]);
    assert_eq!(modal.fields[7].display(), "90");

    modal.cancel_search();
    assert!(!modal.searching);
    assert!(modal.search_query.is_empty());
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_pending_setting_deep_link_is_applied_after_load() {
    let mut modal = SettingsModal::loading();
    assert!(modal.request_setting("runtime.maxTurns"));
    assert_eq!(modal.pending_setting.as_deref(), Some("runtime.maxTurns"));
    assert!(!modal.request_setting("runtime.unknown"));

    modal.apply_view(&sample_view());
    assert!(modal.pending_setting.is_none());
    assert_eq!(modal.active_section, SettingsSection::Runtime);
    assert_eq!(modal.selected, 7);
    assert!(modal.editing);
    assert_eq!(modal.fields[7].display(), "90");
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_desktop_settings_stay_out_of_acp_updates() {
    let preferences = DesktopPreferences {
        sidebar_collapsed: true,
        motion: MotionPreference::new(MotionLevel::Off, true),
        theme: ThemePreset::Midnight,
        density: InterfaceDensity::Compact,
        ..DesktopPreferences::default()
    };
    let mut modal = SettingsModal::loading_with_preferences(preferences);
    assert_eq!(modal.selected, modal.fields.len());
    assert_eq!(modal.handle_key("enter"), None);
    assert_eq!(modal.dirty_count(), 0);
    for key in [
        "desktop.theme",
        "desktop.density",
        "desktop.motion",
        "desktop.sidebar",
    ] {
        let index = modal
            .fields
            .iter()
            .position(|field| field.key() == key)
            .unwrap();
        modal.select_row(index);
    }
    let changed = modal
        .changed_desktop_preferences()
        .expect("desktop changes");
    assert_eq!(changed.theme, ThemePreset::Mono);
    assert_eq!(changed.density, InterfaceDensity::Comfortable);
    assert_eq!(
        changed.motion,
        MotionPreference::new(MotionLevel::Full, true)
    );
    assert!(!changed.sidebar_collapsed);
    assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    assert_eq!(modal.desktop_dirty_count(), 4);

    modal.apply_view(&sample_view());
    assert_eq!(modal.fields[16].display(), "mono");
    assert_eq!(modal.fields[17].display(), "comfortable");
    assert_eq!(modal.fields[18].display(), "standard");
    assert_eq!(modal.fields[19].display(), "enabled");
    assert_eq!(modal.fields[20].display(), "enabled");
    assert_eq!(modal.fields[21].display(), "full");
    assert_eq!(modal.fields[22].display(), "enabled");
    assert_eq!(modal.fields[23].display(), "expanded");
    assert_eq!(modal.desktop_dirty_count(), 4);

    modal.desktop_preferences = changed;
    modal.apply_desktop_saved();
    assert_eq!(modal.desktop_dirty_count(), 0);
    assert_eq!(modal.dirty_count(), 0);
}

#[test]
fn test_save_row_requires_changes_and_is_last() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    assert_eq!(modal.selected, modal.section_indices()[0]);
    // Navigate to the Save row (last index) with nothing changed.
    modal.selected = modal.fields.len();
    assert_eq!(modal.handle_key("enter"), None);

    // One committed change makes Save fire.
    let effort_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "model.reasoningEffort")
        .unwrap();
    modal.selected = effort_idx;
    assert!(modal.cycle_choice(1));
    modal.selected = modal.fields.len();
    assert_eq!(modal.handle_key("enter"), Some(SettingsAction::Save));
}

#[test]
fn test_model_dropdown_selection_and_discard() {
    let mut modal = SettingsModal::loading();
    modal.apply_view(&sample_view());
    modal.set_model_catalog(vec![
        super::super::ModelEntry::new("claude-sonnet-4-6", "Claude Sonnet 4.6", "anthropic", false),
        super::super::ModelEntry::new("qwen3-coder:30b", "Qwen 3 Coder 30B", "ollama", true),
    ]);

    modal.toggle_dropdown("model.cloudModelId");
    assert_eq!(modal.open_dropdown.as_deref(), Some("model.cloudModelId"));

    modal.select_dropdown_option("model.cloudModelId", "claude-sonnet-4-6");
    assert!(modal.open_dropdown.is_none());
    assert_eq!(modal.dirty_count(), 1);
    assert_eq!(
        modal.dirty_updates(),
        serde_json::json!({ "model": { "cloudModelId": "claude-sonnet-4-6" } })
    );

    // Selecting __custom__ opens inline text editing for arbitrary model ids.
    modal.toggle_dropdown("model.localModelId");
    modal.select_dropdown_option("model.localModelId", "__custom__");
    assert!(modal.editing);
    assert!(modal.open_dropdown.is_none());

    // Discard restores both desktop and runtime fields.
    let theme_idx = modal
        .fields
        .iter()
        .position(|f| f.key() == "desktop.theme")
        .unwrap();
    modal.set_choice(theme_idx, "midnight".to_string());
    assert_eq!(modal.dirty_count(), 2);
    modal.discard();
    assert_eq!(modal.dirty_count(), 0);
    assert!(!modal.editing);
}

#[test]
fn agent_nav_group_exposes_agents_section_and_local_settings() {
    let sections = SettingsPage::Agents.sections();
    assert!(sections.contains(&SettingsSection::Agents));
    assert!(SettingsSection::Agents.is_local());
    assert!(SettingsPage::Agents.has_local_settings());
    let modal = SettingsModal::loading();
    assert!(modal
        .fields
        .iter()
        .any(|field| field.key() == "desktop.action.agent.claude-native"));
    assert!(!modal
        .fields
        .iter()
        .any(|field| field.key() == "desktop.action.agent.claude-acp"));
}

#[test]
fn configuration_doc_matches_section_and_descriptor_counts() {
    let doc_path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/configuration.md");
    let doc = std::fs::read_to_string(&doc_path).expect("read docs/configuration.md");
    let expected_sections = format!("**{} sections**", SettingsSection::ALL.len());
    let expected_descriptors = format!("**{} setting descriptors**", SETTING_DESCRIPTORS.len());
    assert!(
        doc.contains(&expected_sections),
        "docs/configuration.md must document {expected_sections}"
    );
    assert!(
        doc.contains(&expected_descriptors),
        "docs/configuration.md must document {expected_descriptors}"
    );
    for section in SettingsSection::ALL {
        assert!(
            doc.to_lowercase().contains(&section.title().to_lowercase()),
            "docs/configuration.md missing settings section {:?}",
            section.title()
        );
    }
}

#[test]
fn session_config_options_snapshot_is_stored() {
    let mut modal = SettingsModal::default();
    assert!(modal.session_config_options.is_null());
    let options = serde_json::json!([
        {"id":"model","value":"gpt-5","choices":["gpt-5","gpt-5-mini"]}
    ]);
    modal.set_session_config_options(options.clone());
    assert_eq!(modal.session_config_options, options);
}

#[test]
fn session_config_options_parse_into_selectable_rows() {
    let options = serde_json::json!({
        "configOptions": [
            {"id":"model","name":"Model","currentValue":"gpt-5","options":[
                {"value":"gpt-5","name":"GPT-5"},
                {"value":"gpt-5-mini","name":"GPT-5 Mini"}
            ]},
            {"id":"mode","name":"Mode","value":"agent","choices":["agent","plan"]}
        ]
    });
    let rows = super::provider_option_descriptors(Some(&options), None);
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].id, "model");
    assert_eq!(rows[0].current, "gpt-5");
    assert_eq!(rows[0].choices.len(), 2);
    assert_eq!(rows[0].choices[1].label, "GPT-5 Mini");
    assert_eq!(rows[1].id, "mode");
    assert_eq!(rows[1].choices[0].value, "agent");
}

#[test]
fn session_config_option_selection_updates_snapshot() {
    let mut modal = SettingsModal::default();
    modal.set_session_config_options(serde_json::json!({
        "configOptions": [
            {"id":"model","name":"Model","currentValue":"gpt-5","options":[
                {"value":"gpt-5","name":"GPT-5"},
                {"value":"gpt-5-mini","name":"GPT-5 Mini"}
            ]}
        ]
    }));
    modal.apply_config_option_selection("model", "gpt-5-mini");
    let rows = modal.parse_session_config_options();
    assert_eq!(rows[0].current, "gpt-5-mini");
}

#[test]
fn session_config_options_boolean_schema_is_typed() {
    let options = serde_json::json!({
        "configOptions": [
            {"id":"auto_apply","name":"Auto apply","type":"boolean","currentValue":"false"}
        ]
    });
    let rows = super::provider_option_descriptors(Some(&options), None);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].is_boolean());
    assert_eq!(rows[0].current, "false");
    assert!(rows[0].choices.is_empty());
}

#[test]
fn session_config_options_synthesize_mode_from_mode_state() {
    let mut modal = SettingsModal::default();
    modal.set_session_config_options(serde_json::json!([]));
    modal.set_session_mode_state(
        vec![
            super::ConfigOptionMode {
                id: "safe".into(),
                name: "Safe".into(),
                description: None,
            },
            super::ConfigOptionMode {
                id: "yolo".into(),
                name: "YOLO".into(),
                description: None,
            },
        ],
        "safe".to_string(),
    );
    let rows = modal.parse_session_config_options();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, super::ACP_SESSION_MODE_OPTION_ID);
    assert_eq!(rows[0].current, "safe");
}

#[test]
fn reset_setting_restores_one_default_and_focus_ring_follows_keyboard() {
    let mut modal = SettingsModal::loading();
    let density = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.density")
        .unwrap();
    assert!(!modal.can_reset(density));
    modal.set_choice(density, "compact".to_string());
    assert!(modal.can_reset(density));
    assert!(modal.reset_setting(density));
    assert_eq!(modal.fields[density].display(), "comfortable");
    assert!(!modal.can_reset(density));
    // Runtime rows never offer a device reset.
    assert!(!modal.can_reset(0));

    assert!(!modal.focus_visible);
    modal.handle_key("down");
    assert!(modal.focus_visible);
}

#[test]
fn action_results_show_on_their_page_and_saves_stay_quiet() {
    let mut modal = SettingsModal::loading();
    modal.select_group(SettingsPage::Maintenance);
    modal.set_status("Storage scan complete.");
    assert_eq!(modal.status_page, Some(SettingsPage::Maintenance));
    modal.set_quiet_status("Desktop preferences saved on this device.");
    assert_eq!(modal.status_page, None);
}

#[test]
fn space_steps_choices_and_search_counts_and_highlights_matches() {
    let mut modal = SettingsModal::loading();
    let motion = modal
        .fields
        .iter()
        .position(|field| field.key() == "desktop.motion")
        .unwrap();
    modal.selected = motion;
    let run = modal.motion_preview_run;
    assert_eq!(modal.handle_key("space"), None);
    assert_eq!(modal.fields[motion].display(), "subtle");
    // Changing the level replays the preview ball.
    assert!(modal.motion_preview_run > run);

    modal.focus_search();
    modal.push_char("motion");
    let results = modal.search_results();
    assert!(results.contains(&motion));
}

#[test]
fn backends_and_models_hide_folded_rows() {
    let mut modal = SettingsModal::loading();
    modal.select_group(SettingsPage::Agents);
    let rows = modal.section_indices();
    assert!(rows
        .iter()
        .all(|index| modal.fields[*index].key() != "desktop.action.agent.refresh"));
    // Rescan stays reachable through search.
    modal.focus_search();
    modal.push_char("rescan");
    assert!(modal
        .search_results()
        .iter()
        .any(|index| modal.fields[*index].key() == "desktop.action.agent.refresh"));
}
