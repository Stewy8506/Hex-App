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
        unavailable_reason: (!installable).then(|| "Package execution is not enabled.".to_string()),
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
    let action = modal.handle_interaction(ExtensionsInteraction::SetTab(ExtensionsTab::Extensions));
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
        command: vec![
            "npx".to_string(),
            "-y".to_string(),
            "@scope/pkg".to_string(),
        ],
        url: String::new(),
        env: std::collections::BTreeMap::from([("API_KEY".to_string(), "secret".to_string())]),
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
    assert_eq!(
        headers.get("X-Api-Key").map(String::as_str),
        Some("hunter2")
    );
    assert_eq!(headers.get("ALLOW").map(String::as_str), Some("a,b"));
    assert_eq!(join_env_pairs(&headers), "ALLOW=\"a,b\", X-Api-Key=hunter2");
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
    assert_eq!(
        params.env.get("API_KEY").map(String::as_str),
        Some("secret")
    );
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
    assert_eq!(
        infer_logo_slug("io.github.github", "GitHub", "Version control"),
        "github"
    );
    assert_eq!(
        infer_logo_slug("org.postgres", "Postgres", "Databases"),
        "postgres"
    );
    assert_eq!(
        infer_logo_slug("unknown.id", "Custom Helper", "Other"),
        "skill"
    );

    let mut modal = ExtensionsModal::new();
    modal.handle_interaction(ExtensionsInteraction::ToggleSection("Featured".to_string()));
    assert!(modal.expanded_sections.contains("Featured"));
    modal.handle_interaction(ExtensionsInteraction::ToggleSection("Featured".to_string()));
    assert!(!modal.expanded_sections.contains("Featured"));
    modal.handle_interaction(ExtensionsInteraction::SelectMarketplace(
        "io.example.weather".to_string(),
    ));
    assert_eq!(
        modal.selected_marketplace_id.as_deref(),
        Some("io.example.weather")
    );
    modal.handle_key("escape");
    assert_eq!(modal.selected_marketplace_id, None);
}
