//! F02 acceptance test: the real desktop chat vertical slice.
//!
//! Launches the real `ChatView` entry point in a GPUI test window, types through
//! the real keystroke/input-handler path, and talks to a scripted ACP model over
//! the canonical `session/update` wire shapes (tests/fixtures/acp_wire). Exercises:
//! submit → streamed completion with a tool card, copy, new chat, palette-driven
//! session switching with draft preservation, escape cancellation, and a failed
//! turn error state. Hermes reference: `components/assistant-ui/thread/` +
//! `app/chat/composer/` (Enter submits, Cmd+C copies the answer, Esc cancels).

#![recursion_limit = "512"]

// Import the built-in test attribute explicitly: `use gpui::*` also brings
// `gpui::test` into scope, which would otherwise re-expand the `#[test]`
// attribute emitted by the macro and recurse forever.
use core::prelude::v1::test;
use gpui::{EntityInputHandler, *};
use hex_desktop::acp_bridge::AcpBridge;
use hex_desktop::chat::{app_runtime, init_app, ChatView};
use hex_desktop::shortcuts::{
    About, NewWindow, OpenCheckpoints, OpenProcesses, QuickAsk, Redo, ReviewChanges, ShortcutId,
    Undo,
};
use hex_desktop::theme::{HermesTheme, InterfaceDensity, ThemePreset};
use hex_desktop::ui::composer::{GlowCardPaint, GlowCardProbe};
use hex_desktop::ui::feed::{ApprovalCard, FeedPaintProbe, MessageItem};
use hex_desktop::ui::message::AssistantMessageView;
use hex_desktop::ui::modals::approval::{ToolApprovalChoice, ToolApprovalModal};
use hex_desktop::ui::modals::model_picker::{ModelPickerModal, ModelPickerStage};
use hex_desktop::ui::modals::session_actions::{SessionActionModal, SessionActionMode};
use hex_desktop::ui::modals::settings::{
    InventoryState, ProvidersState, SettingField, SettingsModal, SettingsSection,
    SKILLS_SESSION_REQUIRED,
};
use hex_desktop::ui::modals::{ActiveModal, ModelEntry, ProcessState, QuickAskPhase};
use hex_desktop::ui::motion::{MotionLevel, MotionPolicy, MotionPreference, MotionSystem};
use hex_desktop::ui::reasoning::ThinkingDisclosure;
use hex_desktop::ui::session_list::SessionItem;
use hex_desktop::ui::sidebar::ProviderState;
use hex_desktop::ui::teams::{SetupField, TeamAction};
use hex_desktop::ui::tool_card::{ToolCallCard, ToolStatus};
use hex_desktop::ui::DiffView;
use serde_json::{json, Value};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream};
use tokio::runtime::Runtime;
use tokio::sync::{Mutex as AsyncMutex, Notify};

#[derive(Default)]
struct MockState {
    session_counter: AtomicUsize,
    list_requests: AtomicUsize,
    cancel_flag: AtomicBool,
    cancel_notify: Notify,
    cancel_requests: AtomicUsize,
    prompts: StdMutex<Vec<(String, String)>>,
    prompt_requests: StdMutex<Vec<Value>>,
    team_starts: StdMutex<Vec<(String, String)>>,
    team_task_offers: StdMutex<Vec<Value>>,
    team_claims: StdMutex<Vec<Value>>,
    team_lists: AtomicUsize,
    conflict_checks: AtomicUsize,
    vault_status_requests: AtomicUsize,
    vault_transfers: StdMutex<Vec<Value>>,
    vault_activations: StdMutex<Vec<String>>,
    sessions: StdMutex<Vec<Value>>,
    renames: StdMutex<Vec<(String, String)>>,
    tools: StdMutex<Vec<Value>>,
    tool_requests: AtomicUsize,
    tool_responses: AtomicUsize,
    tools_delay_ms: AtomicU64,
    config_error: StdMutex<Option<String>>,
    config_revision: StdMutex<String>,
    config_delay_ms: AtomicU64,
    config_sets: StdMutex<Vec<Value>>,
    tools_error: StdMutex<Option<String>>,
    tool_policy_supported: AtomicBool,
    tool_policy_requests: AtomicUsize,
    tool_policy_sets: StdMutex<Vec<Value>>,
    tool_policy_error: StdMutex<Option<String>>,
    tool_policy: StdMutex<Vec<Value>>,
    tool_policy_revision: StdMutex<String>,
    skills_output: StdMutex<String>,
    skills_error: StdMutex<Option<String>>,
    skill_requests: AtomicUsize,
    skill_session_ids: StdMutex<Vec<String>>,
    skill_toggles: StdMutex<Vec<(String, String)>>,
    skill_toggle_error: StdMutex<Option<String>>,
    providers: StdMutex<Vec<Value>>,
    gc_preview_requests: AtomicUsize,
    gc_preview_error: StdMutex<Option<String>>,
    provider_requests: AtomicUsize,
    provider_responses: AtomicUsize,
    provider_delay_ms: AtomicU64,
    provider_error: StdMutex<Option<String>>,
    provider_mutation_error: StdMutex<Option<String>>,
    provider_sets: StdMutex<Vec<Value>>,
    provider_endpoint_sets: StdMutex<Vec<Value>>,
    provider_deletes: StdMutex<Vec<Value>>,
    processes: StdMutex<Vec<Value>>,
    killed_processes: StdMutex<Vec<Value>>,
    terminal_reads: AtomicUsize,
    mcp_servers: StdMutex<Vec<Value>>,
    mcp_list_requests: AtomicUsize,
    mcp_saves: StdMutex<Vec<Value>>,
    mcp_removes: StdMutex<Vec<String>>,
    cloud_tasks: StdMutex<Vec<Value>>,
    cloud_task_lists: AtomicUsize,
    cloud_task_submits: StdMutex<Vec<Value>>,
    cloud_task_cancels: StdMutex<Vec<String>>,
}

async fn send_line(writer: &Arc<AsyncMutex<DuplexStream>>, value: Value) {
    let mut line = serde_json::to_string(&value).unwrap();
    line.push('\n');
    let mut w = writer.lock().await;
    w.write_all(line.as_bytes()).await.unwrap();
    w.flush().await.unwrap();
}

fn mock_mcp_servers_result(state: &MockState, revision: &str) -> Value {
    json!({
        "servers": state.mcp_servers.lock().unwrap().clone(),
        "revision": revision,
        "configPath": "/home/mock/.hex/config.yaml",
        "projectConfigPath": "",
        "workspace": "/workspace"
    })
}

fn mock_cloud_task(id: &str, status: &str, updated_at: u64) -> Value {
    json!({
        "taskId": id,
        "status": status,
        "priority": "standard",
        "attempts": 1,
        "tokensUsed": 1024,
        "createdAt": 1_700_000_000u64,
        "updatedAt": updated_at,
        "cancelRequested": false,
        "encryptedPayloadRef": "r2://hex/queued.bin",
        "encryptedResultRef": null,
        "errorCode": null,
        "maxWallSeconds": 900,
        "maxTokens": 200_000,
        "allowNetwork": false
    })
}

fn mock_config_result(revision: &str) -> Value {
    json!({
        "path": "~/.hex/config.yaml",
        "workspace": "/workspace",
        "dataDir": "/workspace/.hex/data",
        "config": {
            "model": {
                "cloudProvider": "anthropic",
                "cloudModelId": "claude-3-7-sonnet",
                "reasoningEffort": "medium",
                "profile": "cloud"
            },
            "runtime": { "maxTurns": 24 },
            "webSearch": { "provider": "brave" },
            "cloud": { "baseUrl": "" },
            "learning": { "autoReflect": "off" }
        },
        "options": {
            "model.reasoningEffort": ["none", "low", "medium", "high"],
            "model.profile": ["cloud", "local", "hybrid"]
        },
        "schema": {
            "version": 1,
            "fields": {
                "model.reasoningEffort": {"kind": "choice", "options": ["none", "low", "medium", "high"]},
                "runtime.maxTurns": {"kind": "int", "min": 1, "max": 1000}
            }
        },
        "revision": revision
    })
}

fn mock_team_status(team_id: &str, project_session_id: &str) -> Value {
    json!({
        "running": true,
        "team_id": team_id,
        "project_session_id": project_session_id,
        "local_device_id": "device-test",
        "mode": "TEAM_PRIMARY_HOST",
        "host_epoch": 1,
        "primary_device_record_id": "device-test",
        "committed_turn_seq": 0,
        "applied_turn_seq": 0,
        "pending_turns": 0,
        "peers": [{
            "device_record_id": "device-peer",
            "role": "developer",
            "host_eligible": true,
            "transport": "relay",
            "closed": false,
            "receiving_turn": false,
            "signing_public_key": "ed25519:peer-key"
        }],
        "connecting": [],
        "last_error": null
    })
}

fn mock_tool_policy() -> Vec<Value> {
    vec![
        json!({
            "name": "write_file",
            "description": "Write a file to the workspace",
            "parameters": {"type": "object"},
            "risk_class": "R3",
            "policy_mode": "ask",
            "policy_default": true,
            "policy_writable": true
        }),
        json!({
            "name": "read_file",
            "description": "Read files from the workspace",
            "parameters": {"type": "object"},
            "risk_class": "R1",
            "policy_mode": "allow",
            "policy_default": true,
            "policy_writable": true
        }),
        json!({
            "name": "run_shell",
            "description": "Run an unrestricted command",
            "parameters": {"type": "object"},
            "risk_class": "R4",
            "policy_mode": "deny",
            "policy_default": false,
            "policy_writable": false
        }),
    ]
}

fn current_tool_policy_revision(state: &MockState) -> String {
    let stored = state.tool_policy_revision.lock().unwrap();
    if stored.is_empty() {
        "sha256:policy-v1".to_string()
    } else {
        stored.clone()
    }
}

fn mock_processes() -> Vec<Value> {
    vec![json!({
        "id": "proc_1",
        "command": "npm run dev",
        "cwd": "/workspace",
        "pid": 4821,
        "status": "running",
        "started_at": 1.0,
        "finished_at": null,
        "uptime": 12.0,
        "exit_code": null,
        "pty_enabled": true,
        "total_output_chars": 64
    })]
}

fn mock_providers() -> Vec<Value> {
    vec![
        json!({
            "id": "anthropic",
            "name": "Anthropic",
            "category": "featured",
            "requiresApiKey": true,
            "credentialEnvVar": "ANTHROPIC_API_KEY",
            "credentialConfigured": false,
            "credentialSource": "none",
            "credentialWritable": true,
            "baseUrlEnvVar": "ANTHROPIC_BASE_URL",
            "defaultBaseUrl": "https://api.anthropic.com",
            "effectiveBaseUrl": "https://api.anthropic.com",
            "endpointSource": "default",
            "endpointEnvVar": null,
            "endpointWritable": true,
            "signupUrl": "https://console.anthropic.com/settings/keys",
            "description": "Anthropic Claude models"
        }),
        json!({
            "id": "openai",
            "name": "OpenAI",
            "category": "featured",
            "requiresApiKey": true,
            "credentialEnvVar": "OPENAI_API_KEY",
            "credentialConfigured": true,
            "credentialSource": "credentials_file",
            "credentialWritable": true,
            "baseUrlEnvVar": "OPENAI_BASE_URL",
            "defaultBaseUrl": "https://api.openai.com/v1",
            "effectiveBaseUrl": "https://openai-proxy.invalid/v1",
            "endpointSource": "credentials_file",
            "endpointEnvVar": "OPENAI_BASE_URL",
            "endpointWritable": true,
            "signupUrl": "https://platform.openai.com/api-keys",
            "description": "OpenAI models"
        }),
        json!({
            "id": "bedrock",
            "name": "Amazon Bedrock",
            "category": "cloud",
            "requiresApiKey": false,
            "credentialEnvVar": null,
            "credentialConfigured": false,
            "credentialSource": "not_supported",
            "credentialWritable": false,
            "baseUrlEnvVar": null,
            "defaultBaseUrl": "",
            "effectiveBaseUrl": "",
            "endpointSource": "default",
            "endpointEnvVar": null,
            "endpointWritable": false,
            "signupUrl": null,
            "description": "AWS-managed Bedrock credentials"
        }),
    ]
}

fn mock_providers_result(providers: Vec<Value>) -> Value {
    json!({
        "storage": {"path": "/tmp/hex-test/credentials.env", "scope": "config_dir"},
        "providers": providers
    })
}

async fn send_update(writer: &Arc<AsyncMutex<DuplexStream>>, params: Value) {
    send_line(
        writer,
        json!({"jsonrpc": "2.0", "method": "session/update", "params": params}),
    )
    .await;
}

async fn handle_request(
    method: &str,
    id: Option<Value>,
    params: Value,
    writer: Arc<AsyncMutex<DuplexStream>>,
    state: Arc<MockState>,
) {
    match method {
        "initialize" => {
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "protocolVersion": "2024-11-05",
                        "capabilities": {
                            "session": {"streaming": true, "cancel": true, "history": true},
                            "tools": {"listChanged": false},
                            "features": if state.tool_policy_supported.load(Ordering::SeqCst) {
                                vec!["settings.read", "settings.write", "tools.policy.write"]
                            } else {
                                vec!["settings.read", "settings.write"]
                            }
                        },
                        "serverInfo": {"name": "harness_core_mock", "version": "1.0.0"}
                    }
                }),
            )
            .await;
        }
        "session/new" => {
            let n = state.session_counter.fetch_add(1, Ordering::SeqCst) + 1;
            let session_id = format!("ses_test_{n}");
            let cwd = params
                .get("cwd")
                .and_then(|v| v.as_str())
                .unwrap_or("/workspace")
                .to_string();
            state.sessions.lock().unwrap().push(json!({
                "sessionId": session_id,
                "cwd": cwd,
                "model": "claude-3-7-sonnet",
                "createdAt": 1_700_000_000.0 + n as f64,
                "turns": 0,
                "archived": false,
                "pinned": false
            }));
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "sessionId": session_id,
                        "cwd": params.get("cwd").and_then(|v| v.as_str()).unwrap_or("/workspace"),
                        "model": "claude-3-7-sonnet",
                        "provider": "Anthropic"
                    }
                }),
            )
            .await;
        }
        "config/get" => {
            let error = state.config_error.lock().unwrap().clone();
            if let Some(message) = error {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32000, "message": message}
                    }),
                )
                .await;
                return;
            }
            let revision = {
                let stored = state.config_revision.lock().unwrap();
                if stored.is_empty() {
                    "sha256:mock-v1".to_string()
                } else {
                    stored.clone()
                }
            };
            let delay = state.config_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": mock_config_result(&revision)
                }),
            )
            .await;
        }
        "config/set" => {
            state.config_sets.lock().unwrap().push(params.clone());
            let current = {
                let mut stored = state.config_revision.lock().unwrap();
                if stored.is_empty() {
                    *stored = "sha256:mock-v1".to_string();
                }
                stored.clone()
            };
            if params.get("expectedRevision").and_then(Value::as_str) != Some(current.as_str()) {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {
                            "code": -32001,
                            "message": "Config changed since it was loaded; reload settings and try again.",
                            "data": {"reason": "config_revision_conflict", "actualRevision": current}
                        }
                    }),
                )
                .await;
                return;
            }
            *state.config_revision.lock().unwrap() = "sha256:mock-v2".to_string();
            let changed = params["updates"]
                .as_object()
                .unwrap()
                .iter()
                .flat_map(|(section, values)| {
                    values
                        .as_object()
                        .unwrap()
                        .keys()
                        .map(move |key| format!("{section}.{key}"))
                })
                .collect::<Vec<_>>();
            let mut result = mock_config_result("sha256:mock-v2");
            result["changed"] = json!(changed);
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id, "result": result}),
            )
            .await;
        }
        "extensions/list" => {
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "extensions": [],
                        "revision": "sha256:mock-ext",
                        "presentation": { "themes": [], "structuredCards": [] }
                    }
                }),
            )
            .await;
        }
        "skills/list" => {
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "skills": [
                            {
                                "id": "builtin:systematic-debugging",
                                "name": "systematic-debugging",
                                "description": "Root-cause debugging workflow.",
                                "status": "active",
                                "riskClass": "R0",
                                "extensionId": null
                            }
                        ],
                        "revision": "sha256:mock-skills"
                    }
                }),
            )
            .await;
        }
        "mcp/servers/list" => {
            state.mcp_list_requests.fetch_add(1, Ordering::SeqCst);
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": mock_mcp_servers_result(&state, "sha256:mock-mcp")
                }),
            )
            .await;
        }
        "mcp/servers/save" => {
            state.mcp_saves.lock().unwrap().push(params.clone());
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": mock_mcp_servers_result(&state, "sha256:mock-mcp-2")
                }),
            )
            .await;
        }
        "mcp/servers/remove" => {
            if let Some(server_id) = params.get("id").and_then(Value::as_str) {
                state
                    .mcp_removes
                    .lock()
                    .unwrap()
                    .push(server_id.to_string());
            }
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": mock_mcp_servers_result(&state, "sha256:mock-mcp-3")
                }),
            )
            .await;
        }
        "cloud/tasks/list" => {
            state.cloud_task_lists.fetch_add(1, Ordering::SeqCst);
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "tasks": state.cloud_tasks.lock().unwrap().clone() }
                }),
            )
            .await;
        }
        "cloud/tasks/submit" => {
            state
                .cloud_task_submits
                .lock()
                .unwrap()
                .push(params.clone());
            let task_id = {
                let submits = state.cloud_task_submits.lock().unwrap();
                format!("tsk_mock_{}", submits.len())
            };
            let row = json!({
                "taskId": task_id,
                "status": "QUEUED",
                "priority": params.get("priority").cloned().unwrap_or(json!("standard")),
                "attempts": 0,
                "tokensUsed": 0,
                "createdAt": 1_700_000_100u64,
                "updatedAt": 1_700_000_100u64,
                "cancelRequested": false,
                "encryptedPayloadRef": params.get("encryptedPayloadRef").cloned().unwrap_or(json!("")),
                "maxWallSeconds": params.get("maxWallSeconds").cloned().unwrap_or(json!(900)),
                "maxTokens": params.get("maxTokens").cloned().unwrap_or(json!(200_000)),
                "allowNetwork": params.get("allowNetwork").cloned().unwrap_or(json!(false))
            });
            state.cloud_tasks.lock().unwrap().insert(0, row.clone());
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id, "result": {"task": row}}),
            )
            .await;
        }
        "cloud/tasks/cancel" => {
            let task_id = params
                .get("taskId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            state
                .cloud_task_cancels
                .lock()
                .unwrap()
                .push(task_id.clone());
            let row = {
                let mut tasks = state.cloud_tasks.lock().unwrap();
                match tasks.iter_mut().find(|task| {
                    task.get("taskId").and_then(Value::as_str) == Some(task_id.as_str())
                }) {
                    Some(task) => {
                        task["cancelRequested"] = json!(true);
                        task.clone()
                    }
                    None => mock_cloud_task(&task_id, "CANCELLED", 1_700_000_200),
                }
            };
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id, "result": {"task": row}}),
            )
            .await;
        }
        "extensions/search" => {
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": {
                        "entries": [
                            {
                                "id": "io.example.weather",
                                "name": "Weather Connector",
                                "description": "Fetch live forecasts over remote MCP.",
                                "version": "1.2.0",
                                "author": "io.example",
                                "homepage": "https://example.com",
                                "category": "Connectors",
                                "permissions": ["mcp:http"],
                                "source": {
                                    "kind": "mcp-registry",
                                    "registryUrl": "https://registry.modelcontextprotocol.io",
                                    "serverName": "io.example/weather",
                                    "version": "1.2.0"
                                },
                                "installable": true,
                                "unavailableReason": "",
                                "updatedAt": "2026-11-29T00:00:00Z"
                            }
                        ],
                        "nextCursor": null,
                        "sources": [],
                        "revision": "sha256:mock-ext"
                    }
                }),
            )
            .await;
        }
        "tools/list" => {
            state.tool_requests.fetch_add(1, Ordering::SeqCst);
            let tools = state.tools.lock().unwrap().clone();
            let error = state.tools_error.lock().unwrap().clone();
            let delay = state.tools_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            let response = if let Some(message) = error {
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": {"code": -32000, "message": message}
                })
            } else {
                json!({"jsonrpc": "2.0", "id": id, "result": {"tools": tools}})
            };
            send_line(&writer, response).await;
            state.tool_responses.fetch_add(1, Ordering::SeqCst);
        }
        "tools/policy/get" => {
            state.tool_policy_requests.fetch_add(1, Ordering::SeqCst);
            let mut tools = state.tool_policy.lock().unwrap().clone();
            if tools.is_empty() {
                tools = mock_tool_policy();
                *state.tool_policy.lock().unwrap() = tools.clone();
            }
            let response = json!({
                "jsonrpc": "2.0", "id": id,
                "result": {
                    "tools": tools,
                    "revision": current_tool_policy_revision(&state)
                }
            });
            send_line(&writer, response).await;
        }
        "tools/policy/set" => {
            state.tool_policy_sets.lock().unwrap().push(params.clone());
            let error = state.tool_policy_error.lock().unwrap().clone();
            if let Some(message) = error {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32000, "message": message}
                    }),
                )
                .await;
                return;
            }
            let current_revision = current_tool_policy_revision(&state);
            if params.get("expectedRevision").and_then(Value::as_str)
                != Some(current_revision.as_str())
            {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32001, "message": "config revision conflict"}
                    }),
                )
                .await;
                return;
            }
            let mut tools = state.tool_policy.lock().unwrap().clone();
            if tools.is_empty() {
                tools = mock_tool_policy();
            }
            let mut changed = Vec::new();
            for (name, mode) in params["updates"].as_object().unwrap() {
                let tool = tools
                    .iter_mut()
                    .find(|tool| tool["name"].as_str() == Some(name.as_str()))
                    .expect("known mock tool");
                let mode = mode.as_str().unwrap();
                let effective = if mode == "default" {
                    if tool["risk_class"].as_str() == Some("R3") {
                        "ask"
                    } else if tool["risk_class"].as_str() == Some("R4") {
                        "deny"
                    } else {
                        "allow"
                    }
                } else {
                    mode
                };
                tool["policy_mode"] = json!(effective);
                tool["policy_default"] = json!(mode == "default");
                changed.push(name.clone());
            }
            let revision = if changed.is_empty() {
                current_revision
            } else {
                let current_version = current_revision
                    .strip_prefix("sha256:policy-v")
                    .and_then(|version| version.parse::<u32>().ok())
                    .unwrap_or(1);
                let next = format!("sha256:policy-v{}", current_version + 1);
                *state.tool_policy_revision.lock().unwrap() = next.clone();
                next
            };
            *state.tool_policy.lock().unwrap() = tools.clone();
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"tools": tools, "revision": revision, "changed": changed}
                }),
            )
            .await;
        }
        "tools/call" => {
            let name = params["name"].as_str().unwrap_or_default();
            let args = &params["arguments"];
            let result = match name {
                "list_processes" => {
                    let mut processes = state.processes.lock().unwrap();
                    if processes.is_empty() {
                        *processes = mock_processes();
                    }
                    json!({
                        "ok": true,
                        "processes": processes.clone(),
                        "count": processes.len()
                    })
                }
                "read_terminal" => {
                    state.terminal_reads.fetch_add(1, Ordering::SeqCst);
                    let process_id = args["process_id"].as_str().unwrap_or("proc_1");
                    let status = state
                        .processes
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|process| process["id"].as_str() == Some(process_id))
                        .and_then(|process| process["status"].as_str())
                        .unwrap_or("running")
                        .to_string();
                    json!({
                        "ok": true,
                        "process_id": process_id,
                        "status": status,
                        "output": "compiled successfully\nwatching for changes\n",
                        "offset": args["offset"].as_u64().unwrap_or(0),
                        "limit": args["limit"].as_u64().unwrap_or(4000),
                        "total_chars": 64,
                        "has_more": false,
                        "exit_code": null
                    })
                }
                "kill_process" => {
                    state.killed_processes.lock().unwrap().push(args.clone());
                    let process_id = args["process_id"].as_str().unwrap_or_default();
                    let mut processes = state.processes.lock().unwrap();
                    let mut found = false;
                    for process in processes.iter_mut() {
                        if process["id"].as_str() == Some(process_id) {
                            process["status"] = json!("killed");
                            process["exit_code"] = json!(143);
                            process["finished_at"] = json!(99.0);
                            found = true;
                        }
                    }
                    if found {
                        json!({"ok": true, "process_id": process_id, "status": "killed"})
                    } else {
                        json!({"ok": false, "error": format!("Process not found: {process_id}")})
                    }
                }
                other => json!({"ok": false, "error": format!("Unknown tool: {other}")}),
            };
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"content": [{"type": "text", "text": result.to_string()}]}
                }),
            )
            .await;
        }
        "providers/list" => {
            state.provider_requests.fetch_add(1, Ordering::SeqCst);
            let providers = state.providers.lock().unwrap().clone();
            let error = state.provider_error.lock().unwrap().clone();
            let delay = state.provider_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                tokio::time::sleep(Duration::from_millis(delay)).await;
            }
            let response = if let Some(message) = error {
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "error": {"code": -32000, "message": message}
                })
            } else {
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": mock_providers_result(providers)
                })
            };
            send_line(&writer, response).await;
            state.provider_responses.fetch_add(1, Ordering::SeqCst);
        }
        "providers/endpoint/set" => {
            state
                .provider_endpoint_sets
                .lock()
                .unwrap()
                .push(params.clone());
            let error = state.provider_mutation_error.lock().unwrap().clone();
            if let Some(message) = error {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32000, "message": message}
                    }),
                )
                .await;
                return;
            }
            let provider = {
                let mut providers = state.providers.lock().unwrap();
                let provider_id = params["provider"].as_str().unwrap();
                let provider = providers
                    .iter_mut()
                    .find(|provider| provider["id"].as_str() == Some(provider_id))
                    .expect("registered mock provider");
                let base_url = params["baseUrl"].as_str().unwrap();
                provider["effectiveBaseUrl"] = json!(if base_url.is_empty() {
                    provider["defaultBaseUrl"].clone()
                } else {
                    json!(base_url)
                });
                provider["endpointSource"] = json!(if base_url.is_empty() {
                    "default"
                } else {
                    "credentials_file"
                });
                provider["endpointEnvVar"] = if base_url.is_empty() {
                    Value::Null
                } else {
                    provider["baseUrlEnvVar"].clone()
                };
                provider.clone()
            };
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"provider": provider, "changed": true}
                }),
            )
            .await;
        }
        "providers/credentials/set" => {
            state.provider_sets.lock().unwrap().push(params.clone());
            let error = state.provider_mutation_error.lock().unwrap().clone();
            if let Some(message) = error {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32000, "message": message}
                    }),
                )
                .await;
                return;
            }
            let provider = {
                let mut providers = state.providers.lock().unwrap();
                let provider_id = params["provider"].as_str().unwrap();
                let provider = providers
                    .iter_mut()
                    .find(|provider| provider["id"].as_str() == Some(provider_id))
                    .expect("registered mock provider");
                provider["credentialConfigured"] = json!(true);
                provider["credentialSource"] = json!("credentials_file");
                provider.clone()
            };
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"provider": provider, "changed": true}
                }),
            )
            .await;
        }
        "providers/credentials/delete" => {
            state.provider_deletes.lock().unwrap().push(params.clone());
            let error = state.provider_mutation_error.lock().unwrap().clone();
            if let Some(message) = error {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32000, "message": message}
                    }),
                )
                .await;
                return;
            }
            let provider = {
                let mut providers = state.providers.lock().unwrap();
                let provider_id = params["provider"].as_str().unwrap();
                let provider = providers
                    .iter_mut()
                    .find(|provider| provider["id"].as_str() == Some(provider_id))
                    .expect("registered mock provider");
                provider["credentialConfigured"] = json!(false);
                provider["credentialSource"] = json!("none");
                provider.clone()
            };
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"provider": provider, "changed": true}
                }),
            )
            .await;
        }
        "maintenance/gcPreview" => {
            state.gc_preview_requests.fetch_add(1, Ordering::SeqCst);
            let error = state.gc_preview_error.lock().unwrap().clone();
            if let Some(message) = error {
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "error": {"code": -32000, "message": message}
                    }),
                )
                .await;
                return;
            }
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "dryRun": true,
                        "totalBytesReclaimed": 4096,
                        "totalReclaimedHuman": "4.0 KB",
                        "workspacesDeleted": 1,
                        "workspacesBytes": 2048,
                        "snapshotsDeleted": 2,
                        "snapshotsBytes": 1024,
                        "casBlobsDeleted": 3,
                        "casBytes": 1024,
                        "vacuumMode": "none",
                        "durationMs": 3,
                        "errors": []
                    }
                }),
            )
            .await;
        }
        "session/list" => {
            state.list_requests.fetch_add(1, Ordering::SeqCst);
            let sessions = state.sessions.lock().unwrap().clone();
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id, "result": {"sessions": sessions}}),
            )
            .await;
        }
        "session/rename" => {
            let session_id = params["sessionId"].as_str().unwrap().to_string();
            let title = params["title"].as_str().unwrap().to_string();
            state
                .renames
                .lock()
                .unwrap()
                .push((session_id.clone(), title.clone()));
            {
                let mut sessions = state.sessions.lock().unwrap();
                if let Some(session) = sessions
                    .iter_mut()
                    .find(|session| session["sessionId"] == session_id)
                {
                    session["title"] = json!(title);
                }
            }
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id, "result": {"sessionId": session_id, "title": title}}),
            )
            .await;
        }
        "team/start" => {
            let team_id = params["team_id"].as_str().unwrap().to_string();
            let project_session_id = params["project_session_id"].as_str().unwrap().to_string();
            state
                .team_starts
                .lock()
                .unwrap()
                .push((team_id.clone(), project_session_id.clone()));
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": mock_team_status(&team_id, &project_session_id)
                }),
            )
            .await;
        }
        "team/status" => {
            let project_session_id = params["project_session_id"]
                .as_str()
                .unwrap_or("projectalpha")
                .to_string();
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": mock_team_status("teamalpha", &project_session_id)
                }),
            )
            .await;
        }
        "team/task/offer" => {
            state.team_task_offers.lock().unwrap().push(params.clone());
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id, "result": {"accepted": true}}),
            )
            .await;
        }
        "team/task/claim" => {
            state.team_claims.lock().unwrap().push(params.clone());
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "task_id": params["task_id"].as_str().unwrap_or("task_parser"),
                        "claim_id": "claim_test",
                        "state": "claimed",
                        "claimed_by": "device-test",
                        "offered_by": "device-peer"
                    }
                }),
            )
            .await;
        }
        "team/task/list" => {
            state.team_lists.fetch_add(1, Ordering::SeqCst);
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"offers": [{
                        "event_id": "evt_parser",
                        "author_device_record_id": "device-peer",
                        "created_at": 1800000000,
                        "paths": ["src/parser.rs"],
                        "symbols": [],
                        "data": {
                            "task_id": "task_parser",
                            "goal": "Rewrite the parser",
                            "state": "open",
                            "claim_id": ""
                        }
                    }]}
                }),
            )
            .await;
        }
        "team/conflict/report" => {
            state.conflict_checks.fetch_add(1, Ordering::SeqCst);
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id, "result": {"checked": true, "conflicts": 0, "reported": []}}),
            )
            .await;
        }
        "cloud/vault/status" => {
            state.vault_status_requests.fetch_add(1, Ordering::SeqCst);
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id,
                    "result": {"providers": ["anthropic"], "keychain_available": true}}),
            )
            .await;
        }
        "cloud/vault/push" | "cloud/vault/pull" => {
            state.vault_transfers.lock().unwrap().push(params.clone());
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id,
                    "result": {"pushed": ["anthropic"], "imported": [], "peer_device_record_id": "device-peer"}}),
            )
            .await;
        }
        "cloud/vault/activate" => {
            state
                .vault_activations
                .lock()
                .unwrap()
                .push(params["provider"].as_str().unwrap_or("").to_string());
            send_line(
                &writer,
                json!({"jsonrpc": "2.0", "id": id,
                    "result": {"provider": {"name": "anthropic"}, "activated": true}}),
            )
            .await;
        }
        "session/prompt" => {
            let sid = params["sessionId"].as_str().unwrap().to_string();
            let text = params["prompt"].as_str().unwrap().to_string();
            state
                .prompts
                .lock()
                .unwrap()
                .push((sid.clone(), text.clone()));
            state.prompt_requests.lock().unwrap().push(params.clone());
            {
                let mut sessions = state.sessions.lock().unwrap();
                if let Some(session) = sessions
                    .iter_mut()
                    .find(|session| session["sessionId"] == sid)
                {
                    let turns = session["turns"].as_u64().unwrap_or(0) + 1;
                    session["turns"] = json!(turns);
                }
            }

            if text.contains("fail") {
                send_update(
                    &writer,
                    json!({"sessionId": sid, "status": "Failed", "updateType": "stream_end"}),
                )
                .await;
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {"sessionId": sid, "status": "failed", "content": [], "taskId": "tsk_fail"}
                    }),
                )
                .await;
            } else if text.contains("slow") {
                send_update(
                    &writer,
                    json!({"sessionId": sid, "delta": "Working...", "updateType": "agent_response"}),
                )
                .await;
                // Hold the turn open until the client cancels (30s ceiling so a
                // broken cancel path fails the test deadline instead of passing).
                let notified = state.cancel_notify.notified();
                if !state.cancel_flag.load(Ordering::SeqCst) {
                    let _ = tokio::time::timeout(Duration::from_secs(30), notified).await;
                }
                send_update(
                    &writer,
                    json!({"sessionId": sid, "status": "Cancelled", "updateType": "stream_end"}),
                )
                .await;
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {"sessionId": sid, "status": "cancelled", "content": [], "taskId": "tsk_slow"}
                    }),
                )
                .await;
            } else {
                // Canonical streamed turn (tests/fixtures/acp_wire/turn_streamed.jsonl).
                send_update(
                    &writer,
                    json!({"sessionId": sid, "delta": "Hello", "updateType": "agent_response"}),
                )
                .await;
                send_update(
                    &writer,
                    json!({"sessionId": sid, "delta": " world", "updateType": "agent_response"}),
                )
                .await;
                send_update(
                    &writer,
                    json!({
                        "sessionId": sid, "updateType": "tool",
                        "tool": {"callId": "tc_list_1", "toolId": "list_files", "eventType": "start",
                                 "durationMs": 0, "payload": "{\"path\": \".\"}"}
                    }),
                )
                .await;
                send_update(
                    &writer,
                    json!({
                        "sessionId": sid, "updateType": "tool",
                        "tool": {"callId": "tc_list_1", "toolId": "list_files", "eventType": "complete",
                                 "durationMs": 12, "payload": "{\"files\": [\"a.py\"]}"}
                    }),
                )
                .await;
                send_update(
                    &writer,
                    json!({"sessionId": sid, "status": "Ready", "updateType": "stream_end"}),
                )
                .await;
                send_update(
                    &writer,
                    json!({"sessionId": sid, "status": "Ready", "updateType": "status"}),
                )
                .await;
                send_line(
                    &writer,
                    json!({
                        "jsonrpc": "2.0", "id": id,
                        "result": {
                            "sessionId": sid, "status": "completed", "taskId": "tsk_ok",
                            "content": [{"type": "text", "text": "Hello world"}]
                        }
                    }),
                )
                .await;
            }
        }
        "session/command" if params["command"].as_str() == Some("/skills") => {
            let session_id = params["sessionId"].as_str().unwrap().to_string();
            state.skill_requests.fetch_add(1, Ordering::SeqCst);
            state
                .skill_session_ids
                .lock()
                .unwrap()
                .push(session_id.clone());
            let exists = state
                .sessions
                .lock()
                .unwrap()
                .iter()
                .any(|session| session["sessionId"].as_str() == Some(session_id.as_str()));
            let error = state.skills_error.lock().unwrap().clone();
            let (output, is_error) = if !exists {
                (
                    "Skill registry requires an existing session.".to_string(),
                    true,
                )
            } else if let Some(message) = error {
                (message, true)
            } else {
                (state.skills_output.lock().unwrap().clone(), false)
            };
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "sessionId": session_id,
                        "command": "/skills",
                        "output": output,
                        "isError": is_error
                    }
                }),
            )
            .await;
        }
        "session/command" if params["command"].as_str() == Some("/skill") => {
            let session_id = params["sessionId"].as_str().unwrap().to_string();
            let args = params["args"].as_str().unwrap_or_default().to_string();
            state
                .skill_toggles
                .lock()
                .unwrap()
                .push((session_id.clone(), args.clone()));
            let error = state.skill_toggle_error.lock().unwrap().clone();
            let (output, is_error) = if let Some(message) = error {
                (message, true)
            } else {
                // The toggle lands, so the mocked inventory flips its status.
                let mut next = state.skills_output.lock().unwrap().clone();
                if let Some(name) = args.strip_prefix("disable ") {
                    next = next.replace(
                        &format!("• {name} (gate: ALLOW, status: active)"),
                        &format!("• {name} (gate: ALLOW, status: disabled)"),
                    );
                } else if let Some(name) = args.strip_prefix("enable ") {
                    next = next.replace(
                        &format!("• {name} (gate: ALLOW, status: disabled)"),
                        &format!("• {name} (gate: ALLOW, status: active)"),
                    );
                }
                *state.skills_output.lock().unwrap() = next;
                (format!("Skill {} updated.", args), false)
            };
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {
                        "sessionId": session_id,
                        "command": "/skill",
                        "output": output,
                        "isError": is_error
                    }
                }),
            )
            .await;
        }
        "session/cancel" => {
            state.cancel_requests.fetch_add(1, Ordering::SeqCst);
            state.cancel_flag.store(true, Ordering::SeqCst);
            state.cancel_notify.notify_waiters();
            send_line(
                &writer,
                json!({
                    "jsonrpc": "2.0", "id": id,
                    "result": {"sessionId": params["sessionId"], "cancelled": true}
                }),
            )
            .await;
        }
        _ => {}
    }
}

async fn run_mock_server(reader: DuplexStream, writer: DuplexStream, state: Arc<MockState>) {
    let writer = Arc::new(AsyncMutex::new(writer));
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        let req: Value = serde_json::from_str(&line).unwrap();
        let method = req["method"].as_str().unwrap().to_string();
        let id = req.get("id").cloned();
        let params = req.get("params").cloned().unwrap_or(json!({}));
        let writer = writer.clone();
        let state = state.clone();
        // Handle concurrently so session/cancel lands while a slow prompt is open.
        tokio::spawn(async move { handle_request(&method, id, params, writer, state).await });
    }
}

fn snap<R>(vc: &VisualTestContext, view: &Entity<ChatView>, f: impl FnOnce(&ChatView) -> R) -> R {
    vc.read(|app| f(view.read(app)))
}

fn pump_until(
    vc: &mut VisualTestContext,
    view: &Entity<ChatView>,
    what: &str,
    mut cond: impl FnMut(&ChatView) -> bool,
) {
    // 25s was occasionally tight for full live-team flows under parallel load.
    let deadline = Instant::now() + Duration::from_secs(45);
    loop {
        vc.run_until_parked();
        if snap(vc, view, &mut cond) {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// (composer focused, modal focused)
fn focus_state(vc: &mut VisualTestContext, view: &Entity<ChatView>) -> (bool, bool) {
    vc.run_until_parked();
    vc.update(|window, app| {
        let v = view.read(app);
        (v.is_composer_focused(window), v.is_modal_focused(window))
    })
}

fn last_notice(view: &ChatView) -> Option<String> {
    view.shell
        .feed
        .messages
        .iter()
        .rev()
        .find_map(|m| match m.as_ref() {
            MessageItem::SystemNotice(n) => Some(n.clone()),
            _ => None,
        })
}

fn has_notice(view: &ChatView, prefix: &str) -> bool {
    view.shell.feed.messages.iter().any(
        |m| matches!(m.as_ref(), MessageItem::SystemNotice(notice) if notice.starts_with(prefix)),
    )
}

fn last_assistant(view: &ChatView) -> Option<&hex_desktop::ui::message::AssistantMessageView> {
    view.shell
        .feed
        .messages
        .iter()
        .rev()
        .find_map(|m| match m.as_ref() {
            MessageItem::Assistant(a) => Some(a),
            _ => None,
        })
}

fn clear_glow_probe(vc: &mut VisualTestContext) {
    vc.update(|_window, app| {
        if let Some(probe) = app.try_global::<GlowCardProbe>() {
            probe.0.lock().unwrap().clear();
        }
    });
}

/// Forces a repaint and returns distinct glow-card geometries. Animated frames
/// can repaint the same card with subpixel drift; nearby bounds are one card.
fn glow_paints(vc: &mut VisualTestContext, view: &Entity<ChatView>) -> Vec<GlowCardPaint> {
    vc.update(|_window, app| {
        view.update(app, |_, cx| cx.notify());
    });
    vc.run_until_parked();
    let paints: Vec<GlowCardPaint> = vc.read(|app| {
        app.try_global::<GlowCardProbe>()
            .map(|p| p.0.lock().unwrap().clone())
            .unwrap_or_default()
    });
    let mut distinct: Vec<GlowCardPaint> = Vec::new();
    for paint in paints {
        if !distinct.iter().any(|existing| {
            bounds_close(existing.card, paint.card) && bounds_close(existing.halo, paint.halo)
        }) {
            distinct.push(paint);
        }
    }
    distinct
}

fn bounds_close(actual: Bounds<Pixels>, expected: Bounds<Pixels>) -> bool {
    (actual.origin.x - expected.origin.x).abs() <= px(1.0)
        && (actual.origin.y - expected.origin.y).abs() <= px(1.0)
        && (actual.size.width - expected.size.width).abs() <= px(1.0)
        && (actual.size.height - expected.size.height).abs() <= px(1.0)
}

fn assert_px_close(actual: Pixels, expected: Pixels) {
    assert!(
        (actual - expected).abs() < px(0.5),
        "expected ~{expected:?}, got {actual:?}"
    );
}

/// Session content column: the 760px design width clamped by the main pane's
/// inner width (the composer wrapper carries 24px gutters on each side).
fn session_column_width(main_width: f32) -> Pixels {
    px(hex_desktop::ui::feed::FEED_COLUMN_WIDTH
        .min((main_width - 2.0 * hex_desktop::ui::feed::FEED_GUTTER).max(0.0)))
}

/// Home content column: the 760px design width clamped by the home pane.
fn home_column_width(content_width: f32) -> Pixels {
    px(hex_desktop::ui::feed::FEED_COLUMN_WIDTH.min(content_width.max(0.0)))
}

fn click_debug_element(vc: &mut VisualTestContext, selector: &'static str) {
    let bounds = vc
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("missing rendered element {selector}"));
    vc.simulate_click(bounds.center(), Modifiers::none());
    vc.run_until_parked();
}

fn click_dynamic_debug_element(vc: &mut VisualTestContext, selector: String) {
    let leaked: &'static str = Box::leak(selector.into_boxed_str());
    click_debug_element(vc, leaked);
}

fn finish_motion(vc: &mut VisualTestContext, view: &Entity<ChatView>) {
    vc.run_until_parked();
    vc.update(|window, app| {
        view.update(app, |_, cx| cx.notify());
        window.refresh();
    });
    vc.run_until_parked();
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        for _ in 0..120 {
            if !app.global::<MotionSystem>().driver_active(window_id) {
                break;
            }
            app.global_mut::<MotionSystem>()
                .tick(window_id, Duration::from_millis(16));
        }
        view.update(app, |_, cx| cx.notify());
        window.refresh();
    });
    vc.run_until_parked();
    vc.update(|_window, app| {
        view.update(app, |_, cx| cx.notify());
    });
    vc.run_until_parked();
}

#[gpui::test]
async fn test_chat_vertical_slice(cx: &mut TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();

    let (client_read, server_write) = tokio::io::duplex(64 * 1024);
    let (server_read, client_write) = tokio::io::duplex(64 * 1024);
    let state = Arc::new(MockState::default());
    rt.spawn(run_mock_server(server_read, server_write, state.clone()));

    let bridge = AcpBridge::new();
    rt.block_on(bridge.connect_streams(client_read, client_write))
        .expect("ACP handshake");
    assert!(bridge.is_connected());

    // Real entry point: same init + root view as main.rs.
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(GlowCardProbe::default());
        cx.set_global(FeedPaintProbe::default());
    });
    let workspace = std::env::temp_dir();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(bridge.clone(), rt.handle().clone(), workspace.clone(), cx)
    });
    vc.update(|_window, cx| {
        view.update(cx, |view, cx| view.start_backend(cx));
    });

    // 1. Startup connects and lists durable sessions without creating a chat.
    pump_until(vc, &view, "session list refresh", |v| {
        v.shell.active_session_id.is_none()
            && v.shell.feed.is_empty()
            && state.list_requests.load(Ordering::SeqCst) >= 1
    });
    snap(vc, &view, |v| {
        assert_eq!(state.session_counter.load(Ordering::SeqCst), 0);
        assert!(state.sessions.lock().unwrap().is_empty());
        assert_eq!(v.shell.active_session_id, None);
        assert!(v.shell.feed.is_empty());
        assert_eq!(
            v.shell.sidebar.provider_status.state,
            ProviderState::Connected
        );
        assert_eq!(v.shell.composer.model_pill.provider_name, "");
        assert_eq!(v.shell.composer.model_pill.model_name, "");
        assert_ne!(v.shell.composer.model_pill.display_label(), "ready");
        assert!(v.shell.sidebar.session_list.sessions.is_empty());
    });

    // 1b. Home and Session share the bounded 760px content column (shrinks
    // fluidly below the design width). The halo overhangs the composer card
    // by the mockup's 2px inset.
    clear_glow_probe(vc);
    let paints = glow_paints(vc, &view);
    assert_eq!(
        paints.len(),
        1,
        "Home must render exactly one glow card: {paints:?}"
    );
    assert_px_close(paints[0].card.size.width, home_column_width(1440.0));
    assert_px_close(
        paints[0].halo.size.width,
        home_column_width(1440.0) + px(4.0),
    );
    assert_px_close(
        paints[0].halo.size.height,
        paints[0].card.size.height + px(4.0),
    );

    // 2. Type through the real input system and submit with Enter.
    vc.simulate_input("Hello HEX");
    assert_eq!(
        snap(vc, &view, |v| v.composer_text().to_string()),
        "Hello HEX"
    );
    vc.simulate_keystrokes("enter");
    // A duplicate submit while session/new is in flight must not create a chat.
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "streamed turn completion", |v| {
        !v.shell.composer.is_streaming
            && last_assistant(v)
                .map(|a| {
                    a.content == "Hello world"
                        && a.tool_calls.len() == 1
                        && a.tool_calls[0].status == ToolStatus::Success
                })
                .unwrap_or(false)
    });
    pump_until(vc, &view, "persisted first-prompt title", |_| {
        state
            .renames
            .lock()
            .unwrap()
            .iter()
            .any(|(session_id, title)| session_id == "ses_test_1" && title == "Hello HEX")
    });
    snap(vc, &view, |v| {
        assert_eq!(v.shell.active_session_id.as_deref(), Some("ses_test_1"));
        assert_eq!(state.session_counter.load(Ordering::SeqCst), 1);
        assert_eq!(state.prompts.lock().unwrap().len(), 1);
        assert!(
            matches!(v.shell.feed.messages[0].as_ref(), MessageItem::User(u) if u.content == "Hello HEX")
        );
        let assistant = last_assistant(v).unwrap();
        assert!(!assistant.is_streaming);
        assert_eq!(assistant.model_name, "claude-3-7-sonnet");
        assert_eq!(assistant.tool_calls.len(), 1);
        assert_eq!(assistant.tool_calls[0].call_id, "tc_list_1");
        assert_eq!(assistant.tool_calls[0].status, ToolStatus::Success);
        assert!(assistant.tool_calls[0]
            .output_text
            .as_deref()
            .unwrap()
            .contains("a.py"));
        // Hermes-style auto title from the first prompt.
        assert_eq!(v.shell.sidebar.session_list.sessions[0].title, "Hello HEX");
        assert_eq!(v.composer_text(), "");
    });

    // 2a. Nonfunctional pane navigation segments remain hidden.
    vc.run_until_parked();
    finish_motion(vc, &view);
    for selector in [
        "segment_chat",
        "segment_files",
        "segment_browser",
        "segment_terminal",
    ] {
        assert!(
            vc.debug_bounds(selector).is_none(),
            "redundant/nonfunctional pane navigation must not render: {selector}"
        );
    }

    // 2b. Composer parity: the Session screen also renders exactly one glow
    // card, at the shared 760px column (fixes D4's missing session glow).
    clear_glow_probe(vc);
    let paints = glow_paints(vc, &view);
    assert_eq!(paints.len(), 1, "Session must render exactly one glow card");
    let session_main_default = vc
        .debug_bounds("session_main_pane")
        .expect("session main pane geometry");
    assert_px_close(
        paints[0].card.size.width,
        session_column_width(session_main_default.size.width.into()),
    );

    // 2c. Feed parity: the session feed paints the mockup's 28px canvas fade
    // across its top edge, spanning the whole feed area (D7's missing fade).
    vc.update(|_window, app| {
        if let Some(probe) = app.try_global::<FeedPaintProbe>() {
            probe.0.lock().unwrap().clear();
        }
        view.update(app, |_, cx| cx.notify());
    });
    vc.run_until_parked();
    let fade_paints = vc.read(|app| {
        app.try_global::<FeedPaintProbe>()
            .map(|p| p.0.lock().unwrap().clone())
            .unwrap_or_default()
    });
    let mut fades = Vec::new();
    for fade in fade_paints {
        if !fades.contains(&fade) {
            fades.push(fade);
        }
    }
    assert_eq!(
        fades.len(),
        1,
        "session feed must paint exactly one fade overlay"
    );
    assert_px_close(fades[0].size.height, px(28.0));
    assert!(
        fades[0].size.width >= px(hex_desktop::ui::feed::FEED_COLUMN_WIDTH),
        "fade must span the feed area, got {:?}",
        fades[0].size.width
    );
    let main_bounds = vc
        .debug_bounds("session_main_pane")
        .expect("session main pane geometry");
    let rail_bounds = vc
        .debug_bounds("persistent_icon_rail")
        .expect("icon rail geometry");
    let sidebar_bounds = vc
        .debug_bounds("animated_sidebar")
        .expect("sidebar geometry");
    let card_bounds = vc
        .debug_bounds("main_surface_card")
        .expect("main surface card geometry");
    assert_px_close(
        rail_bounds.size.width + sidebar_bounds.size.width,
        px(hex_desktop::ui::sidebar::SIDEBAR_WIDTH),
    );
    assert_px_close(
        main_bounds.size.width,
        card_bounds.size.width - px(2.0) - px(hex_desktop::ui::RIGHT_SIDEBAR_WIDTH),
    );
    assert_px_close(
        paints[0].card.origin.x,
        main_bounds.origin.x + (main_bounds.size.width - paints[0].card.size.width) / 2.0,
    );
    let toggle = vc.debug_bounds("sidebar_toggle").unwrap();
    let new_tab = vc.debug_bounds("header_new_tab").unwrap();
    assert!(
        toggle.right() < new_tab.left(),
        "sidebar toggle {:?} overlaps header actions {:?}",
        toggle,
        new_tab
    );
    assert!(toggle.left() >= px(80.0));

    // At the minimum supported width the pane still fills the window and the
    // composer, feed, and header retain safe gutters without overlapping.
    vc.simulate_resize(size(px(900.0), px(600.0)));
    finish_motion(vc, &view);
    clear_glow_probe(vc);
    let narrow = glow_paints(vc, &view);
    assert_eq!(narrow.len(), 1);
    let narrow_main = vc.debug_bounds("session_main_pane").unwrap();
    let narrow_rail = vc.debug_bounds("persistent_icon_rail").unwrap();
    let narrow_sidebar = vc.debug_bounds("animated_sidebar").unwrap();
    let narrow_card = vc.debug_bounds("main_surface_card").unwrap();
    assert_px_close(
        narrow_rail.size.width + narrow_sidebar.size.width,
        px(hex_desktop::ui::sidebar::SIDEBAR_COMPACT_WIDTH),
    );
    assert_px_close(narrow_main.size.width, narrow_card.size.width - px(2.0));
    assert_px_close(
        narrow[0].card.size.width,
        session_column_width(narrow_main.size.width.into()),
    );
    assert_px_close(
        narrow[0].card.origin.x,
        narrow_main.origin.x + (narrow_main.size.width - narrow[0].card.size.width) / 2.0,
    );
    let feed = vc.debug_bounds("feed_column").unwrap();
    assert_px_close(feed.size.width, narrow[0].card.size.width);
    assert!(feed.left() >= px(16.0));
    assert!(feed.right() <= px(884.0));

    click_debug_element(vc, "sidebar_toggle");
    finish_motion(vc, &view);
    assert_eq!(
        vc.read(|app| {
            MotionSystem::value(
                app,
                hex_desktop::ui::motion::SpringKey::new(view.entity_id(), "sidebar_width"),
            )
        }),
        0.0,
    );
    assert!(vc.debug_bounds("sidebar_toggle").unwrap().left() >= px(80.0));
    assert_px_close(
        vc.debug_bounds("session_main_pane").unwrap().size.width,
        px(900.0 - hex_desktop::ui::sidebar::SIDEBAR_RAIL_WIDTH),
    );
    click_debug_element(vc, "sidebar_toggle");
    finish_motion(vc, &view);
    assert_px_close(
        vc.debug_bounds("persistent_icon_rail").unwrap().size.width
            + vc.debug_bounds("animated_sidebar").unwrap().size.width,
        px(hex_desktop::ui::sidebar::SIDEBAR_COMPACT_WIDTH),
    );
    assert!(vc.debug_bounds("sidebar_new_chat").unwrap().top() >= px(60.0));

    // Home keeps the shared column at the minimum width (clamped by the
    // expanded left sidebar), leaves room for the window controls, and
    // provides a vertical scroll viewport.
    vc.simulate_keystrokes("secondary-n");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("home_center_scroll").is_some());
    clear_glow_probe(vc);
    let home = glow_paints(vc, &view);
    assert_eq!(home.len(), 1);
    assert_px_close(
        home[0].card.size.width,
        home_column_width(900.0 - hex_desktop::ui::sidebar::SIDEBAR_COMPACT_WIDTH - 8.0 - 2.0),
    );
    assert!(vc.debug_bounds("sidebar_toggle").unwrap().left() >= px(80.0));
    click_debug_element(vc, "continue_ses_test_1");
    pump_until(vc, &view, "return from Home to first session", |v| {
        v.shell.active_session_id.as_deref() == Some("ses_test_1")
    });
    vc.simulate_resize(size(px(1920.0), px(1080.0)));
    finish_motion(vc, &view);

    // 3. Cmd+C copies the assistant answer (composer focused, no selection).
    vc.simulate_keystrokes("secondary-c");
    assert_eq!(
        vc.read_from_clipboard().unwrap().text().unwrap(),
        "Hello world"
    );

    // 4. Cmd+N opens a local Home draft without creating a backend session.
    vc.simulate_keystrokes("secondary-n");
    snap(vc, &view, |v| {
        assert!(v.shell.feed.is_empty());
        assert_eq!(v.shell.active_session_id, None);
        assert!(v.shell.feed.is_empty());
        assert_eq!(v.shell.sidebar.session_list.sessions.len(), 1);
        assert_eq!(state.session_counter.load(Ordering::SeqCst), 1);
    });

    // 5. The first prompt in that draft creates and adopts the second session.
    vc.simulate_input("slow task");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "second session creation and streaming", |v| {
        v.shell.active_session_id.as_deref() == Some("ses_test_2")
            && v.shell.composer.is_streaming
            && last_assistant(v).map(|a| a.content.as_str()) == Some("Working...")
    });
    snap(vc, &view, |v| {
        assert_eq!(state.session_counter.load(Ordering::SeqCst), 2);
        assert_eq!(v.shell.sidebar.session_list.sessions.len(), 2);
    });

    // 6. Draft typed in session 2 must survive switching away and back.
    vc.simulate_input("draft for later");
    assert_eq!(
        snap(vc, &view, |v| v.composer_text().to_string()),
        "draft for later"
    );

    // 7. Cmd+K palette: typing routes to the query, Enter switches session.
    vc.simulate_keystrokes("secondary-k");
    assert!(snap(vc, &view, |v| matches!(
        v.shell.active_modal,
        ActiveModal::Palette(_)
    )));
    // Opening a modal moves focus off the composer onto the overlay.
    assert!(
        focus_state(vc, &view) == (false, true),
        "modal should own focus"
    );
    vc.simulate_input("Hello");
    snap(vc, &view, |v| {
        let ActiveModal::Palette(p) = &v.shell.active_modal else {
            panic!("palette should be open");
        };
        assert_eq!(p.query, "Hello");
        // Keystrokes went to the palette, not the composer editor.
        assert_eq!(v.composer_text(), "draft for later");
    });
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "palette switch to first session", |v| {
        v.shell.active_session_id.as_deref() == Some("ses_test_1")
    });
    // Closing the modal returns focus to the composer.
    assert!(
        focus_state(vc, &view) == (true, false),
        "composer should regain focus"
    );
    snap(vc, &view, |v| {
        assert_eq!(v.shell.active_modal, ActiveModal::None);
        assert_eq!(v.shell.feed.len(), 2, "feed: {:?}", v.shell.feed.messages);
        assert_eq!(last_assistant(v).unwrap().content, "Hello world");
        assert_eq!(v.composer_text(), "");
    });

    // 8. Switch back by its persisted auto-title; the draft is restored.
    vc.simulate_keystrokes("secondary-k");
    vc.simulate_input("slow task");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "palette switch back to second session", |v| {
        v.shell.active_session_id.as_deref() == Some("ses_test_2")
    });
    snap(vc, &view, |v| {
        assert_eq!(v.composer_text(), "draft for later");
        assert_eq!(last_assistant(v).unwrap().content, "Working...");
    });

    // 8b. Escape dismisses the palette without touching the draft; up/down
    //     inside the palette never move the composer caret or edit text.
    vc.simulate_keystrokes("secondary-k down up backspace escape");
    snap(vc, &view, |v| {
        assert_eq!(v.shell.active_modal, ActiveModal::None);
        assert_eq!(v.composer_text(), "draft for later");
    });
    assert!(focus_state(vc, &view) == (true, false));

    // 9. Select-all + backspace clears the draft through real editor actions.
    vc.simulate_keystrokes("secondary-a backspace");
    assert_eq!(snap(vc, &view, |v| v.composer_text().to_string()), "");

    // 10. Escape cancels the running turn; the runtime acknowledges and the feed
    //     shows the authoritative cancelled state.
    vc.simulate_keystrokes("escape");
    pump_until(vc, &view, "turn cancellation", |v| {
        !v.shell.composer.is_streaming && last_notice(v).as_deref() == Some("Turn cancelled.")
    });
    assert!(state.cancel_flag.load(Ordering::SeqCst));
    assert!(state.cancel_requests.load(Ordering::SeqCst) >= 1);

    // 10. Failed turn surfaces an honest error state and re-enables the composer.
    vc.simulate_input("fail please");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "failed turn error state", |v| {
        !v.shell.composer.is_streaming
            && last_notice(v)
                .map(|n| n.contains("failed"))
                .unwrap_or(false)
    });
    snap(vc, &view, |v| {
        assert_eq!(
            last_notice(v).unwrap(),
            "Turn ended with status \"failed\"."
        );
        assert_eq!(
            v.shell.sidebar.provider_status.state,
            ProviderState::Connected
        );
    });
    vc.simulate_input("ok");
    assert_eq!(snap(vc, &view, |v| v.composer_text().to_string()), "ok");

    // The scripted model saw exactly the prompts the UI submitted, per session.
    let prompts = state.prompts.lock().unwrap().clone();
    assert_eq!(
        prompts,
        vec![
            ("ses_test_1".to_string(), "Hello HEX".to_string()),
            ("ses_test_2".to_string(), "slow task".to_string()),
            ("ses_test_2".to_string(), "fail please".to_string()),
        ]
    );
}

/// Exercises the production Tokio configuration against a feed large enough
/// to make render-path work visible. The limit is deliberately generous: it
/// catches scheduler starvation without turning normal CI jitter into a
/// failure.
#[gpui::test]
async fn test_single_worker_runtime_keeps_long_conversation_responsive(cx: &mut TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .max_blocking_threads(1)
        .enable_io()
        .enable_time()
        .build()
        .unwrap();
    let (client_read, server_write) = tokio::io::duplex(64 * 1024);
    let (server_read, client_write) = tokio::io::duplex(64 * 1024);
    let state = Arc::new(MockState::default());
    rt.spawn(run_mock_server(server_read, server_write, state));

    let bridge = AcpBridge::new();
    rt.block_on(bridge.connect_streams(client_read, client_write))
        .expect("ACP handshake");
    cx.update(init_app);
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(bridge, rt.handle().clone(), std::env::temp_dir(), cx)
    });
    vc.update(|_window, app| view.update(app, |view, cx| view.start_backend(cx)));
    pump_until(&mut *vc, &view, "session list refresh", |view| {
        view.shell.active_session_id.is_none()
    });

    vc.simulate_input("seed conversation");
    vc.simulate_keystrokes("enter");
    pump_until(&mut *vc, &view, "seed turn completion", |view| {
        !view.shell.composer.is_streaming && last_assistant(view).is_some()
    });
    vc.update(|_window, app| {
        view.update(app, |view, _| {
            let body = "long history ".repeat(180);
            for _ in 0..250 {
                view.shell.feed.add_user_message(body.clone());
                view.shell.feed.add_assistant_message(body.clone());
            }
        });
    });

    let started = Instant::now();
    vc.simulate_input("response after long history");
    vc.simulate_keystrokes("enter");
    pump_until(&mut *vc, &view, "long-history turn completion", |view| {
        !view.shell.composer.is_streaming
            && last_assistant(view).is_some_and(|assistant| assistant.content == "Hello world")
    });
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "single-worker runtime took {:?} to complete a turn after 500 history rows",
        started.elapsed()
    );
}

fn launch_connected_chat_with_state(
    cx: &mut TestAppContext,
) -> (
    Runtime,
    Entity<ChatView>,
    &mut VisualTestContext,
    Arc<MockState>,
) {
    launch_connected_chat_with_configured_state(cx, |_| {})
}

fn launch_connected_chat_with_configured_state(
    cx: &mut TestAppContext,
    configure: impl FnOnce(&MockState),
) -> (
    Runtime,
    Entity<ChatView>,
    &mut VisualTestContext,
    Arc<MockState>,
) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    let (client_read, server_write) = tokio::io::duplex(64 * 1024);
    let (server_read, client_write) = tokio::io::duplex(64 * 1024);
    let state = Arc::new(MockState::default());
    configure(&state);
    rt.spawn(run_mock_server(server_read, server_write, state.clone()));
    let bridge = AcpBridge::new();
    rt.block_on(bridge.connect_streams(client_read, client_write))
        .expect("ACP handshake");

    cx.update(|cx| {
        init_app(cx);
        cx.set_global(GlowCardProbe::default());
        cx.set_global(FeedPaintProbe::default());
    });
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            bridge.clone(),
            rt.handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    });
    (rt, view, vc, state)
}

fn launch_connected_chat(
    cx: &mut TestAppContext,
) -> (Runtime, Entity<ChatView>, &mut VisualTestContext) {
    let (rt, view, vc, _state) = launch_connected_chat_with_state(cx);
    (rt, view, vc)
}

#[gpui::test]
async fn live_team_selection_routes_chat_prompts_to_its_project_session(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    vc.update(|_, cx| {
        view.update(cx, |view, cx| view.start_backend(cx));
    });
    pump_until(vc, &view, "session list refresh", |view| {
        view.shell.active_session_id.is_none() && state.list_requests.load(Ordering::SeqCst) >= 1
    });

    vc.simulate_input("ordinary prompt");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "ordinary prompt completion", |view| {
        !view.shell.composer.is_streaming && state.prompt_requests.lock().unwrap().len() == 1
    });
    let ordinary = state.prompt_requests.lock().unwrap()[0].clone();
    assert!(ordinary.get("project_session_id").is_none());
    assert!(ordinary.get("projectSessionId").is_none());

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.select_team_session("teamalpha", "projectalpha");
            view.open_teams(cx);
        });
    });
    vc.run_until_parked();
    assert!(snap(vc, &view, |view| view.shell.sidebar.team_active));
    finish_motion(vc, &view);
    click_debug_element(vc, "modal_button_start_session");
    pump_until(vc, &view, "Team runtime start", |_| {
        state.team_starts.lock().unwrap().len() == 1
    });
    vc.run_until_parked();

    vc.update(|_, app| {
        view.update(app, |view, cx| view.close_teams(cx));
    });
    vc.run_until_parked();
    snap(vc, &view, |view| {
        assert!(!view.shell.sidebar.team_active);
    });
    assert!(vc.debug_bounds("team_session_header").is_some());

    vc.simulate_input("team prompt");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "Team prompt completion", |view| {
        !view.shell.composer.is_streaming && state.prompt_requests.lock().unwrap().len() == 2
    });
    let requests = state.prompt_requests.lock().unwrap();
    assert_eq!(requests[1]["project_session_id"], json!("projectalpha"));
    assert!(requests[1].get("projectSessionId").is_none());
    assert_eq!(requests[1]["prompt"], json!("team prompt"));
    assert_eq!(
        state.team_starts.lock().unwrap().as_slice(),
        &[("teamalpha".to_string(), "projectalpha".to_string())]
    );
}

#[gpui::test]
async fn team_task_queue_and_vault_actions_route_through_the_bridge(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    vc.update(|_, cx| {
        view.update(cx, |view, cx| view.start_backend(cx));
    });
    pump_until(vc, &view, "session list refresh", |view| {
        view.shell.active_session_id.is_none() && state.list_requests.load(Ordering::SeqCst) >= 1
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.select_team_session("teamalpha", "projectalpha");
            view.open_teams(cx);
        });
    });
    pump_until(
        vc,
        &view,
        "team start loads queue and vault status",
        |view| {
            !view.team_workspace().busy
                && state.team_lists.load(Ordering::SeqCst) >= 1
                && state.vault_status_requests.load(Ordering::SeqCst) >= 1
        },
    );

    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.team_edit(SetupField::Task, "task_alpha");
            view.team_edit(SetupField::Goal, "Rewrite the parser");
            view.team_edit(SetupField::Providers, "anthropic, openai");
        });
    });

    vc.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.run_team_command(TeamAction::OfferTask, cx)
        });
    });
    pump_until(vc, &view, "task offer accepted", |view| {
        !view.team_workspace().busy && state.team_task_offers.lock().unwrap().len() == 1
    });

    vc.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.run_team_command(
                TeamAction::ClaimTask {
                    task_id: "task_parser".into(),
                },
                cx,
            )
        });
    });
    pump_until(vc, &view, "task claim accepted", |view| {
        !view.team_workspace().busy && state.team_claims.lock().unwrap().len() == 1
    });

    vc.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.run_team_command(
                TeamAction::VaultPush {
                    device_record_id: "device-peer".into(),
                },
                cx,
            )
        });
    });
    pump_until(vc, &view, "vault push accepted", |view| {
        !view.team_workspace().busy && state.vault_transfers.lock().unwrap().len() == 1
    });

    vc.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.run_team_command(
                TeamAction::VaultPull {
                    device_record_id: "device-peer".into(),
                },
                cx,
            )
        });
    });
    pump_until(vc, &view, "vault pull accepted", |view| {
        !view.team_workspace().busy && state.vault_transfers.lock().unwrap().len() == 2
    });

    vc.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.run_team_command(TeamAction::VaultActivate("anthropic".into()), cx)
        });
    });
    pump_until(vc, &view, "vault activate accepted", |view| {
        !view.team_workspace().busy && state.vault_activations.lock().unwrap().len() == 1
    });
    assert_eq!(
        state.vault_activations.lock().unwrap().as_slice(),
        &["anthropic".to_string()]
    );

    vc.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.run_team_command(TeamAction::CheckConflicts, cx)
        });
    });
    pump_until(vc, &view, "conflict check accepted", |view| {
        !view.team_workspace().busy && state.conflict_checks.load(Ordering::SeqCst) == 1
    });

    let offers = state.team_task_offers.lock().unwrap();
    assert_eq!(offers[0]["task_id"], json!("task_alpha"));
    assert_eq!(offers[0]["goal"], json!("Rewrite the parser"));
    assert_eq!(offers[0]["project_session_id"], json!("projectalpha"));
    let claims = state.team_claims.lock().unwrap();
    assert_eq!(claims[0]["task_id"], json!("task_parser"));
    let transfers = state.vault_transfers.lock().unwrap();
    assert_eq!(transfers[0]["peer_device_id"], json!("device-peer"));
    assert_eq!(
        transfers[0]["peer_signing_public_key"],
        json!("ed25519:peer-key")
    );
    assert_eq!(transfers[0]["providers"], json!(["anthropic", "openai"]));
    assert_eq!(transfers[1]["peer_device_id"], json!("device-peer"));
}

#[gpui::test]
async fn test_cmd_w_closes_window(cx: &mut TestAppContext) {
    let (_rt, _view, vc) = launch_connected_chat(cx);
    vc.simulate_keystrokes("secondary-w");
    vc.run_until_parked();
    assert!(cx.windows().is_empty(), "Cmd+W left the window open");
}

#[gpui::test]
async fn test_cmd_w_closes_tab_and_cmd_shift_w_closes_window(cx: &mut TestAppContext) {
    let (_rt, _view, vc) = launch_connected_chat(cx);
    // Open a second tab with Cmd+T: Cmd+W should close only the active tab, not the window.
    vc.simulate_keystrokes("secondary-t");
    vc.run_until_parked();
    vc.simulate_keystrokes("secondary-w");
    vc.run_until_parked();
    vc.read(|app| {
        assert!(
            !app.windows().is_empty(),
            "Cmd+W closed the whole window while a second tab was open"
        );
    });

    // Open a second tab again, then Cmd+Shift+W must close the entire window.
    vc.simulate_keystrokes("secondary-t");
    vc.run_until_parked();
    vc.simulate_keystrokes("secondary-shift-w");
    vc.run_until_parked();
    assert!(cx.windows().is_empty(), "Cmd+Shift+W left the window open");
}

#[gpui::test]
async fn test_about_action_opens_and_dismisses(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.dispatch_action(About);
    vc.run_until_parked();
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::About);
    });

    vc.simulate_keystrokes("escape");
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::None);
    });

    vc.simulate_input("open about in a session");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "session view", |view| {
        view.shell.active_session_id.as_deref() == Some("ses_test_1")
            && !view.shell.composer.is_streaming
    });
    vc.dispatch_action(About);
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::About);
    });
    vc.simulate_keystrokes("enter");
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::None);
    });
}

#[gpui::test]
async fn test_quick_ask_streams_outside_history_and_promotes_to_chat(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    vc.update(|_, cx| {
        view.update(cx, |view, cx| view.start_backend(cx));
    });
    pump_until(vc, &view, "session list refresh", |view| {
        view.shell.active_session_id.is_none() && state.list_requests.load(Ordering::SeqCst) >= 1
    });

    vc.dispatch_action(QuickAsk);
    vc.run_until_parked();
    snap(vc, &view, |view| {
        assert!(matches!(view.shell.active_modal, ActiveModal::QuickAsk(_)));
    });

    vc.simulate_input("summarize the plan");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "quick prompt sent", |_view| {
        state.prompts.lock().unwrap().len() == 1
    });
    // The throwaway session never enters the sidebar or the active view.
    snap(vc, &view, |view| {
        assert!(matches!(
            &view.shell.active_modal,
            ActiveModal::QuickAsk(modal)
                if modal.phase == QuickAskPhase::Live && modal.session_id.is_some()
        ));
        assert!(view.shell.active_session_id.is_none());
        assert!(view.shell.sidebar.session_list.sessions.is_empty());
    });

    vc.simulate_keystrokes("escape");
    vc.update(|_, app| {
        view.update(app, |_, cx| cx.notify());
    });
    vc.run_until_parked();
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::None);
        assert!(view.shell.active_session_id.is_none());
        assert!(view.shell.sidebar.session_list.sessions.is_empty());
    });
}

#[gpui::test]
async fn test_quick_ask_promotes_the_exchange_into_chat(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    vc.update(|_, cx| {
        view.update(cx, |view, cx| view.start_backend(cx));
    });
    pump_until(vc, &view, "session list refresh", |view| {
        view.shell.active_session_id.is_none() && state.list_requests.load(Ordering::SeqCst) >= 1
    });

    vc.dispatch_action(QuickAsk);
    vc.run_until_parked();
    vc.simulate_input("summarize the plan");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "quick session live", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::QuickAsk(modal) if modal.phase == QuickAskPhase::Live
        )
    });

    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "promoted into chat", |view| {
        view.shell.active_modal == ActiveModal::None
            && view.shell.active_session_id.is_some()
            && view
                .shell
                .sidebar
                .session_list
                .sessions
                .iter()
                .any(|session| Some(&session.id) == view.shell.active_session_id.as_ref())
    });
    pump_until(vc, &view, "promoted answer", |view| {
        last_assistant(view)
            .is_some_and(|answer| answer.content.contains("Hello world") && !answer.is_streaming)
    });
    let quick_session = state.prompts.lock().unwrap()[0].0.clone();
    snap(vc, &view, |view| {
        assert_eq!(
            view.shell.active_session_id.as_deref(),
            Some(quick_session.as_str())
        );
        assert_eq!(view.shell.sidebar.session_list.sessions.len(), 1);
    });
}

#[gpui::test]
async fn test_processes_panel_lists_output_and_stops_a_session(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    vc.update(|_, cx| {
        view.update(cx, |view, cx| view.start_backend(cx));
    });
    pump_until(vc, &view, "session list refresh", |view| {
        view.shell.active_session_id.is_none() && state.list_requests.load(Ordering::SeqCst) >= 1
    });

    vc.dispatch_action(OpenProcesses);
    pump_until(vc, &view, "process list loaded", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Processes(modal) if !modal.loading && modal.processes.len() == 1
        )
    });
    pump_until(vc, &view, "output tail loaded", |_| {
        state.terminal_reads.load(Ordering::SeqCst) >= 1
    });
    snap(vc, &view, |view| {
        let ActiveModal::Processes(modal) = &view.shell.active_modal else {
            panic!("expected the processes modal");
        };
        assert_eq!(modal.processes[0].id, "proc_1");
        assert_eq!(modal.processes[0].state, ProcessState::Running);
        assert_eq!(
            modal.output.as_deref(),
            Some("compiled successfully\nwatching for changes\n")
        );
    });

    // First activation arms the stop; moving selection would disarm it.
    vc.simulate_keystrokes("enter");
    vc.run_until_parked();
    snap(vc, &view, |view| {
        let ActiveModal::Processes(modal) = &view.shell.active_modal else {
            panic!("expected the processes modal");
        };
        assert_eq!(modal.confirm.as_deref(), Some("proc_1"));
    });
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "kill issued", |_| {
        !state.killed_processes.lock().unwrap().is_empty()
    });
    pump_until(vc, &view, "process stopped", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Processes(modal)
                if modal.processes.iter().any(|process| {
                    process.id == "proc_1" && process.state == ProcessState::Killed
                })
        )
    });
    let killed = state.killed_processes.lock().unwrap().clone();
    assert_eq!(killed[0]["process_id"].as_str(), Some("proc_1"));

    vc.simulate_keystrokes("escape");
    vc.run_until_parked();
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::None);
    });
}

#[gpui::test]
async fn test_new_window_action_opens_an_independent_cockpit(cx: &mut TestAppContext) {
    let (_rt, _view, vc) = launch_connected_chat(cx);
    assert_eq!(vc.update(|_, app| app.windows().len()), 1);
    vc.dispatch_action(NewWindow);
    vc.run_until_parked();
    assert_eq!(
        vc.update(|_, app| app.windows().len()),
        2,
        "Cmd+Shift+N should open a second window"
    );
}

#[gpui::test]
fn test_modal_pointer_actions_activate_controls(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.open_command_palette();
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert!(matches!(view.shell.active_modal, ActiveModal::Palette(_)));
    });
    let sidebar_before = snap(vc, &view, |view| view.shell.sidebar_collapsed);
    vc.simulate_input("sidebar");
    finish_motion(vc, &view);
    click_debug_element(vc, "palette_nav_sidebar");
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::None);
        assert_ne!(view.shell.sidebar_collapsed, sidebar_before);
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.open_command_palette();
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    vc.simulate_input("max turns");
    finish_motion(vc, &view);
    click_debug_element(vc, "palette_setting_runtime.maxTurns");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("setting deep link should open settings");
        };
        assert!(modal.load_failed);
    });
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.dismiss_modal();
            cx.notify();
        });
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::ModelPicker(ModelPickerModal::new(
                "gpt-4o",
                "OpenAI",
                vec![
                    ModelEntry::new("gpt-4o", "GPT-4o", "OpenAI", false),
                    ModelEntry::new("o3-mini", "o3-mini", "OpenAI", false),
                ],
            ));
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    click_debug_element(vc, "model_1");
    snap(vc, &view, |view| {
        assert_eq!(view.shell.active_modal, ActiveModal::None);
        assert_eq!(view.shell.composer.model_pill.model_name, "o3-mini");
        assert_eq!(view.shell.composer.model_pill.provider_name, "OpenAI");
        assert!(!last_notice(view).is_some_and(|notice| notice.contains("cannot switch model")));
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::Approval(ToolApprovalModal::new(
                "req_pointer",
                "bash",
                "cargo test",
                "R3",
            ));
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    click_debug_element(vc, "approval_choice_session");
    click_debug_element(vc, "approval_lease");
    snap(vc, &view, |view| {
        let ActiveModal::Approval(modal) = &view.shell.active_modal else {
            panic!("approval should remain open");
        };
        assert_eq!(modal.choice, ToolApprovalChoice::Session);
        assert!(modal.lease_15m);
    });
    click_debug_element(vc, "approval_deny");
    pump_until(vc, &view, "pointer approval decision", |view| {
        has_notice(view, "Approval decision failed")
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::SessionAction(SessionActionModal::open_menu(
                "ses_pointer",
                "Pointer session",
                false,
                false,
            ));
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    click_debug_element(vc, "session_menu_0");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("session actions should remain open");
        };
        assert_eq!(modal.mode, SessionActionMode::Rename);
        assert_eq!(modal.draft, "Pointer session");
    });
    click_debug_element(vc, "modal_field_chat_title");
    vc.simulate_input(" renamed");
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("rename should remain open while editing");
        };
        assert_eq!(modal.draft, "Pointer session renamed");
    });
    click_debug_element(vc, "modal_button_rename");
    pump_until(vc, &view, "pointer session rename", |view| {
        view.shell.active_modal == ActiveModal::None && has_notice(view, "Rename failed")
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::SessionAction(SessionActionModal::open_menu(
                "ses_pointer",
                "Pointer session",
                false,
                false,
            ));
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    click_debug_element(vc, "session_menu_4");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("delete confirmation should be open");
        };
        assert_eq!(modal.mode, SessionActionMode::DeleteConfirm);
        assert!(modal.confirm_focused);
    });
    click_debug_element(vc, "modal_button_cancel");
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("canceling delete should return to the menu");
        };
        assert_eq!(modal.mode, SessionActionMode::Menu { selected: 4 });
    });
    click_debug_element(vc, "session_menu_4");
    finish_motion(vc, &view);
    click_debug_element(vc, "modal_button_delete_forever");
    pump_until(vc, &view, "pointer session delete", |view| {
        view.shell.active_modal == ActiveModal::None
            && (has_notice(view, "Delete failed") || has_notice(view, "Delete task aborted"))
    });

    let mut settings = SettingsModal::default();
    settings.fields.insert(
        0,
        SettingField::Text {
            key: "model.cloudProvider",
            label: "Provider",
            value: "new-model".into(),
            cursor: 0,
            required: false,
        },
    );
    settings
        .originals
        .insert("model.cloudProvider".into(), "old-model".into());
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::Settings(settings);
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_row_0");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert!(modal.editing);
        assert_eq!(modal.selected, 0);
    });
    click_debug_element(vc, "settings_group_behaviour");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(
            modal.active_section,
            hex_desktop::ui::modals::SettingsSection::Runtime
        );
        assert!(!modal.editing);
    });
    click_debug_element(vc, "settings_search");
    vc.simulate_input("provider");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert!(modal.searching);
        assert_eq!(modal.search_query, "provider");
        assert_eq!(modal.selected, 0);
    });
    vc.simulate_keystrokes("escape");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert!(!modal.searching);
        assert!(modal.search_query.is_empty());
    });
    vc.simulate_keystrokes("/");
    vc.simulate_input("provider");
    click_debug_element(vc, "settings_row_0");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(
            modal.active_section,
            hex_desktop::ui::modals::SettingsSection::Model
        );
        assert!(!modal.searching);
        assert!(modal.editing);
        assert_eq!(modal.selected, 0);
    });
    // Committing the edit saves it straight away; offline, that save fails and
    // the footer offers Retry.
    vc.simulate_keystrokes("enter");
    pump_until(
        vc,
        &view,
        "automatic settings save",
        |view| matches!(&view.shell.active_modal, ActiveModal::Settings(modal) if modal.error.as_deref().is_some_and(|error| error.starts_with("Save failed"))),
    );
    click_debug_element(vc, "settings_save_row");
    pump_until(
        vc,
        &view,
        "settings retry",
        |view| matches!(&view.shell.active_modal, ActiveModal::Settings(modal) if modal.error.as_deref().is_some_and(|error| error.starts_with("Save failed"))),
    );
}

#[gpui::test]
fn test_offline_local_settings_save_locally(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    });

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should open offline");
        };
        assert!(modal.load_failed);
        assert_eq!(
            modal.tools,
            InventoryState::Unavailable(
                "Runtime offline — connect HEX to load the tool registry.".to_string()
            )
        );
        assert_eq!(
            modal.skills,
            InventoryState::Unavailable(
                "Runtime offline — connect HEX to load the skill registry.".to_string()
            )
        );
        assert_eq!(
            modal.providers,
            ProvidersState::Unavailable(
                "Runtime offline — connect HEX to load provider connections.".to_string()
            )
        );
        let keyboard_count = ShortcutId::ALL
            .into_iter()
            .filter(|id| id.available())
            .count();
        assert_eq!(modal.fields.len(), 48 + keyboard_count);
        assert!(modal
            .fields
            .iter()
            .all(|field| field.key().starts_with("desktop.")));
    });

    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_info_tools");
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("offline tool inventory should remain visible");
        };
        assert_eq!(modal.active_section, SettingsSection::Tools);
        assert!(!modal.editing);
        assert_eq!(modal.dirty_count(), 0);
    });

    click_debug_element(vc, "settings_group_general");
    click_debug_element(vc, "settings_search");
    vc.simulate_input("theme");
    click_debug_element(vc, "settings_row_label_0");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert!(!modal.searching);
        assert!(modal.search_query.is_empty());
        assert_eq!(
            modal.active_section,
            hex_desktop::ui::modals::SettingsSection::Theme
        );
    });
    click_debug_element(vc, "settings_theme_card_midnight");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        // Applied immediately, with no Save step.
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert_eq!(modal.desktop_preferences.theme, ThemePreset::Midnight);
    });
    assert!(
        vc.debug_bounds("settings_save_row").is_none(),
        "a clean change set shows no Save/Retry button"
    );

    click_debug_element(vc, "settings_row_1");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after a local save");
        };
        assert_eq!(modal.desktop_preferences.theme, ThemePreset::Midnight);
        assert_eq!(modal.desktop_preferences.density, InterfaceDensity::Compact);
        assert_eq!(modal.dirty_updates(), json!({}));
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert!(modal.error.is_none());
        assert_eq!(
            modal.status.as_deref(),
            Some("Desktop preferences saved on this device.")
        );
    });
    let theme = vc.read(|app| app.global::<HermesTheme>().clone());
    assert_eq!(theme.preset, ThemePreset::Midnight);
    assert_eq!(theme.density, InterfaceDensity::Compact);

    click_debug_element(vc, "settings_group_general");
    click_debug_element(vc, "settings_seg_desktop.motion_off");
    click_debug_element(vc, "settings_seg_desktop.sidebar_collapsed");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after a local save");
        };
        assert_eq!(
            modal.desktop_preferences.motion,
            MotionPreference::new(MotionLevel::Off, true)
        );
        assert!(modal.desktop_preferences.sidebar_collapsed);
        assert!(view.shell.sidebar_collapsed);
        assert_eq!(modal.dirty_updates(), json!({}));
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert!(modal.error.is_none());
    });
    assert!(vc.read(MotionSystem::is_reduced));

    click_debug_element(vc, "settings_group_keybindings");
    click_debug_element(vc, "settings_row_11");
    vc.simulate_keystrokes("secondary-k");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("capturing an existing shortcut must not run its action");
        };
        assert!(modal.capturing_keybind().is_none());
        assert_eq!(modal.desktop_dirty_count(), 0);
    });
    click_debug_element(vc, "settings_row_11");
    vc.simulate_keystrokes("secondary-alt-p");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("capturing a shortcut must not open the command palette");
        };
        assert!(modal.capturing_keybind().is_none());
        assert!(modal.validation_error().is_none());
        assert!(matches!(
            &modal.fields[11],
            SettingField::Keybind { value: Some(value), .. }
                if value == &hex_desktop::shortcuts::canonical_keystroke("secondary-alt-p").unwrap()
        ));
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after saving a shortcut");
        };
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert!(modal.error.is_none());
        assert_eq!(
            modal.desktop_preferences.keybindings[ShortcutId::CommandPalette.id()],
            hex_desktop::shortcuts::canonical_keystroke("secondary-alt-p").unwrap()
        );
    });

    vc.simulate_keystrokes("escape");
    vc.simulate_keystrokes("secondary-alt-p");
    snap(vc, &view, |view| {
        assert!(matches!(view.shell.active_modal, ActiveModal::Palette(_)));
    });
    vc.simulate_keystrokes("escape");
    vc.simulate_keystrokes("secondary-k");
    snap(vc, &view, |view| {
        assert!(!view.shell.active_modal.is_open());
    });
}

#[gpui::test]
fn test_settings_actions_open_existing_flows_and_preserve_dirty_edits(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    });

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    click_debug_element(vc, "settings_group_appearance");
    click_debug_element(vc, "settings_theme_card_midnight");
    click_debug_element(vc, "settings_group_models");
    // The theme change saved as soon as it was picked, so nothing blocks
    // opening another settings view.
    click_debug_element(vc, "settings_action_models");
    assert_eq!(
        vc.read(|app| app.global::<HermesTheme>().preset),
        ThemePreset::Midnight
    );
    snap(vc, &view, |view| {
        assert!(matches!(
            view.shell.active_modal,
            ActiveModal::ModelPicker(_)
        ));
    });

    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    click_debug_element(vc, "settings_group_sessions");
    click_debug_element(vc, "settings_action_sessions");
    snap(vc, &view, |view| {
        assert!(matches!(
            view.shell.active_modal,
            ActiveModal::SessionSearch(_)
        ));
    });

    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    click_debug_element(vc, "settings_group_cloud");
    click_debug_element(vc, "settings_action_cloud");
    snap(vc, &view, |view| {
        assert!(matches!(view.shell.active_modal, ActiveModal::Account(_)));
    });
}

#[gpui::test]
fn test_connected_settings_load_runtime_config_and_tool_inventory(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.tools.lock().unwrap() = vec![
        json!({
            "name": "write_file",
            "description": "Write a file to the workspace",
            "parameters": {"type": "object"},
            "risk_class": "R3"
        }),
        json!({
            "name": "read_file",
            "description": "Read files from the workspace",
            "parameters": {"type": "object"}
        }),
    ];

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "runtime settings and tool inventory", |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            return false;
        };
        !modal.load_failed
            && matches!(modal.tools, InventoryState::Ready(_))
            && modal
                .fields
                .iter()
                .any(|field| matches!(field, SettingField::Number { value, .. } if value == "24"))
    });

    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(state.tool_requests.load(Ordering::SeqCst), 1);
        assert_eq!(state.tool_policy_requests.load(Ordering::SeqCst), 0);
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), json!({}));
        let info = modal
            .fields
            .iter()
            .filter(|field| {
                field.key() == "desktop.info.tools" && matches!(field, SettingField::Info { .. })
            })
            .collect::<Vec<_>>();
        assert_eq!(info.len(), 2);
        assert_eq!(
            info[0],
            &SettingField::Info {
                key: "desktop.info.tools",
                label: "read_file".to_string(),
                value: "risk: unspecified".to_string(),
                description: "Read files from the workspace".to_string(),
            }
        );
        assert_eq!(info[1].label(), "write_file");
        assert_eq!(
            info[1],
            &SettingField::Info {
                key: "desktop.info.tools",
                label: "write_file".to_string(),
                value: "risk: R3".to_string(),
                description: "Write a file to the workspace".to_string(),
            }
        );
    });

    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_info_tools");
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("read-only tool activation should keep settings open");
        };
        assert_eq!(modal.active_section, SettingsSection::Tools);
        assert!(!modal.editing);
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.selected_action(), None);
    });
}

#[gpui::test]
fn test_connected_tool_policy_loads_and_saves_with_the_shared_revision(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_configured_state(cx, |state| {
        state.tool_policy_supported.store(true, Ordering::SeqCst);
    });

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "live tool policy", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(modal.tools, InventoryState::Ready(_))
                    && modal.revision.as_deref() == Some("sha256:policy-v1")
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(state.tool_policy_requests.load(Ordering::SeqCst), 1);
        assert_eq!(state.tool_requests.load(Ordering::SeqCst), 0);
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), json!({}));
    });

    click_debug_element(vc, "settings_group_tools");
    assert!(
        vc.debug_bounds("settings_tool_policy_write_file")
            .is_some_and(|bounds| bounds.size.width > px(0.0)),
        "writable policy row should render"
    );
    click_debug_element(vc, "settings_tool_policy_write_file");
    vc.simulate_keystrokes("right enter");
    pump_until(vc, &view, "tool policy save", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.status.as_deref() == Some("write_file tool policy updated.")
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after saving tool policy");
        };
        assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v2"));
        assert_eq!(modal.fields[modal.selected].label(), "write_file");
        assert!(matches!(
            &modal.fields[modal.selected],
            SettingField::ToolPolicy { policy, .. }
                if policy.mode == hex_protocol::models::ToolPolicyMode::Allow
                    && !policy.is_default
        ));
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), json!({}));
        assert!(modal.changed_desktop_preferences().is_none());
    });
    let requests = state.tool_policy_sets.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0],
        json!({
            "updates": {"write_file": "allow"},
            "expectedRevision": "sha256:policy-v1"
        })
    );
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);
    drop(requests);

    vc.simulate_keystrokes("secondary-z");
    assert_eq!(state.tool_policy_sets.lock().unwrap().len(), 1);
}

#[gpui::test]
fn test_tool_policy_failure_preserves_the_draft_for_retry(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_configured_state(cx, |state| {
        state.tool_policy_supported.store(true, Ordering::SeqCst);
        *state.tool_policy_error.lock().unwrap() = Some("policy write denied".to_string());
    });

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "tool policy before failed save", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(modal.tools, InventoryState::Ready(_))
                    && modal.revision.as_deref() == Some("sha256:policy-v1")
        )
    });
    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_tool_policy_write_file");
    vc.simulate_keystrokes("right enter");
    pump_until(vc, &view, "tool policy failure", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.error.as_deref().is_some_and(|error| {
                        error.starts_with("Tool policy save failed:")
                            && error.contains("policy write denied")
                    })
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after a failed policy save");
        };
        assert_eq!(modal.fields[modal.selected].label(), "write_file");
        assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v1"));
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), json!({}));
    });
    assert_eq!(state.tool_policy_sets.lock().unwrap().len(), 1);
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);

    state.tool_policy_error.lock().unwrap().take();
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "tool policy retry", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.error.is_none()
                    && modal.status.as_deref() == Some("write_file tool policy updated.")
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after retrying tool policy");
        };
        assert_eq!(modal.fields[modal.selected].label(), "write_file");
        assert!(matches!(
            &modal.fields[modal.selected],
            SettingField::ToolPolicy { policy, .. }
                if policy.mode == hex_protocol::models::ToolPolicyMode::Allow
                    && !policy.is_default
        ));
        assert_eq!(modal.revision.as_deref(), Some("sha256:policy-v2"));
        assert_eq!(modal.dirty_updates(), json!({}));
    });
    let requests = state.tool_policy_sets.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
    assert_eq!(requests[1]["updates"], json!({"write_file": "allow"}));
    assert_eq!(requests[1]["expectedRevision"], "sha256:policy-v1");
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);
}

#[gpui::test]
fn test_connected_provider_credentials_save_and_confirm_removal(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.providers.lock().unwrap() = mock_providers();

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "provider inventory", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(&modal.providers, ProvidersState::Ready(_, providers) if providers.len() == 3)
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(state.provider_requests.load(Ordering::SeqCst), 1);
        assert_eq!(modal.dirty_count(), 0);
    });

    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_group_providers");
    click_debug_element(vc, "settings_provider_anthropic");
    assert_eq!(focus_state(vc, &view), (false, true));
    vc.simulate_input("sk-test-only");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("provider editing should keep settings open");
        };
        assert!(modal.editing);
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("sk-test-only")
        );
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), json!({}));
    });

    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "provider credential save", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.status.as_deref().is_some_and(|status| {
                        status == "Anthropic credential saved in /tmp/hex-test/credentials.env."
                    })
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after saving a credential");
        };
        assert!(!modal.editing);
        assert_eq!(modal.text_selection(), None);
        assert_eq!(modal.dirty_count(), 0);
        let ProvidersState::Ready(_, providers) = &modal.providers else {
            panic!("provider inventory should remain ready");
        };
        let anthropic = providers
            .iter()
            .find(|provider| provider.id == "anthropic")
            .unwrap();
        assert!(anthropic.credential_configured);
        assert_eq!(
            anthropic.credential_source,
            hex_protocol::models::ProviderCredentialSource::CredentialsFile
        );
    });
    vc.simulate_keystrokes("secondary-z");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("credential drafts must not enter modal undo history");
        };
        assert!(!modal.editing);
        assert_eq!(modal.text_selection(), None);
    });
    let requests = state.provider_sets.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["provider"], "anthropic");
    assert_eq!(requests[0]["credential"], "sk-test-only");
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);

    click_debug_element(vc, "settings_provider_remove_anthropic");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open while confirming removal");
        };
        assert!(modal
            .status
            .as_deref()
            .unwrap()
            .contains("again to confirm"));
        assert!(!modal.editing);
    });
    assert_eq!(state.provider_deletes.lock().unwrap().len(), 0);

    click_debug_element(vc, "settings_provider_remove_anthropic");
    pump_until(vc, &view, "provider credential removal", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.status.as_deref().is_some_and(|status| {
                        status == "Anthropic credential removed from /tmp/hex-test/credentials.env."
                    })
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after removing a credential");
        };
        let ProvidersState::Ready(_, providers) = &modal.providers else {
            panic!("provider inventory should remain ready");
        };
        let anthropic = providers
            .iter()
            .find(|provider| provider.id == "anthropic")
            .unwrap();
        assert!(!anthropic.credential_configured);
        assert_eq!(
            anthropic.credential_source,
            hex_protocol::models::ProviderCredentialSource::None
        );
        assert_eq!(modal.dirty_count(), 0);
    });

    vc.simulate_keystrokes("down delete");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open while confirming keyboard removal");
        };
        assert!(modal.status.as_deref().unwrap().contains("OpenAI"));
        assert!(modal
            .status
            .as_deref()
            .unwrap()
            .contains("again to confirm"));
    });
    assert_eq!(state.provider_deletes.lock().unwrap().len(), 1);
    vc.simulate_keystrokes("delete");
    pump_until(vc, &view, "keyboard provider credential removal", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.status.as_deref().is_some_and(|status| {
                        status == "OpenAI credential removed from /tmp/hex-test/credentials.env."
                    })
        )
    });
    let requests = state.provider_deletes.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], json!({"provider": "anthropic"}));
    assert_eq!(requests[1], json!({"provider": "openai"}));
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);
}

#[gpui::test]
fn test_provider_credential_failure_preserves_the_masked_draft_for_retry(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.providers.lock().unwrap() = mock_providers();
    *state.provider_mutation_error.lock().unwrap() = Some("write denied".to_string());

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "providers before failed save", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(&modal.providers, ProvidersState::Ready(_, providers) if providers.len() == 3)
        )
    });
    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_group_providers");
    click_debug_element(vc, "settings_provider_anthropic");
    vc.simulate_input("sk-retry-only");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "provider credential failure", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal) if !modal.busy
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after a failed credential save");
        };
        assert!(modal.error.as_deref().is_some_and(|error| error
            .starts_with("Provider credential save failed:")
            && error.contains("write denied")));
        assert!(modal.editing);
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("sk-retry-only")
        );
        assert_eq!(modal.dirty_updates(), json!({}));
    });
    assert_eq!(state.provider_sets.lock().unwrap().len(), 1);
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);

    state.provider_mutation_error.lock().unwrap().take();
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "provider credential retry", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.error.is_none()
                    && modal.status.as_deref().is_some_and(|status| status.contains("credential saved"))
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after retrying a credential save");
        };
        assert!(!modal.editing);
        assert_eq!(modal.text_selection(), None);
        assert_eq!(modal.dirty_count(), 0);
    });
    assert_eq!(state.provider_sets.lock().unwrap().len(), 2);
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);
}

#[gpui::test]
fn test_provider_endpoint_save_and_model_setting_link(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.providers.lock().unwrap() = mock_providers();

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "providers before endpoint edit", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(&modal.providers, ProvidersState::Ready(_, providers) if providers.len() == 3)
        )
    });
    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_group_providers");
    let endpoint_bounds = vc
        .debug_bounds("settings_provider_endpoint_anthropic")
        .expect("rendered provider endpoint control");
    assert!(
        endpoint_bounds.size.width > px(0.0),
        "endpoint control has no width"
    );
    click_debug_element(vc, "settings_provider_endpoint_anthropic");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("endpoint editing should keep settings open");
        };
        assert!(
            modal.editing,
            "endpoint edit did not start: {:?}",
            modal.error
        );
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("https://api.anthropic.com"),
            "selected={:?}, error={:?}",
            modal.fields.get(modal.selected).map(|field| field.label()),
            modal.error
        );
        assert_eq!(modal.dirty_count(), 0);
    });
    vc.simulate_keystrokes("secondary-a");
    vc.simulate_input("https://anthropic-proxy.invalid/v1");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "provider endpoint save", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.status.as_deref() == Some(
                        "Anthropic endpoint saved in /tmp/hex-test/credentials.env."
                    )
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after saving an endpoint");
        };
        assert!(!modal.editing);
        let ProvidersState::Ready(_, providers) = &modal.providers else {
            panic!("provider inventory should remain ready");
        };
        let anthropic = providers
            .iter()
            .find(|provider| provider.id == "anthropic")
            .unwrap();
        assert_eq!(
            anthropic.effective_base_url.as_deref(),
            Some("https://anthropic-proxy.invalid/v1")
        );
        assert_eq!(modal.dirty_updates(), json!({}));
    });
    let requests = state.provider_endpoint_sets.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["provider"], "anthropic");
    assert_eq!(requests[0]["baseUrl"], "https://anthropic-proxy.invalid/v1");
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);
    drop(requests);

    vc.simulate_keystrokes("escape");
    {
        let mut providers = state.providers.lock().unwrap();
        let anthropic = providers
            .iter_mut()
            .find(|provider| provider["id"] == "anthropic")
            .unwrap();
        anthropic["endpointSource"] = json!("model_config");
        anthropic["endpointWritable"] = json!(false);
        anthropic["effectiveBaseUrl"] = json!("https://model-config.invalid/v1");
    }
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "providers with model endpoint", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(&modal.providers, ProvidersState::Ready(_, providers) if providers.len() == 3)
        )
    });
    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_group_providers");
    click_debug_element(vc, "settings_provider_endpoint_anthropic");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("model endpoint link should keep settings open");
        };
        assert_eq!(modal.active_section, SettingsSection::Model);
        assert!(modal.editing);
        assert!(matches!(
            modal.fields.get(modal.selected),
            Some(SettingField::Text { key, .. }) if *key == "model.cloudBaseUrl"
        ));
    });
}

#[gpui::test]
fn test_provider_endpoint_failure_preserves_the_draft_for_retry(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.providers.lock().unwrap() = mock_providers();
    *state.provider_mutation_error.lock().unwrap() = Some("endpoint write denied".to_string());

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "providers before endpoint failure", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(&modal.providers, ProvidersState::Ready(_, providers) if providers.len() == 3)
        )
    });
    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_group_providers");
    click_debug_element(vc, "settings_provider_endpoint_openai");
    vc.simulate_keystrokes("secondary-a");
    vc.simulate_input("https://retry-proxy.invalid/v1");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "provider endpoint failure", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal) if !modal.busy
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after a failed endpoint save");
        };
        assert!(modal
            .error
            .as_deref()
            .is_some_and(|error| error.starts_with("Provider endpoint save failed:")
                && error.contains("endpoint write denied")));
        assert!(modal.editing);
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("https://retry-proxy.invalid/v1")
        );
        assert_eq!(modal.dirty_updates(), json!({}));
    });
    assert_eq!(state.provider_endpoint_sets.lock().unwrap().len(), 1);
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);

    state.provider_mutation_error.lock().unwrap().take();
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "provider endpoint retry", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal.error.is_none()
                    && modal.status.as_deref().is_some_and(|status| status.contains("endpoint saved"))
        )
    });
    assert_eq!(state.provider_endpoint_sets.lock().unwrap().len(), 2);
    assert_eq!(state.config_sets.lock().unwrap().len(), 0);
}

#[gpui::test]
fn test_late_config_load_preserves_provider_credential_draft(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.providers.lock().unwrap() = mock_providers();
    state.config_delay_ms.store(500, Ordering::SeqCst);

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "providers before config", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(&modal.providers, ProvidersState::Ready(_, providers) if providers.len() == 3)
                    && modal.revision.is_none()
        )
    });
    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_group_providers");
    click_debug_element(vc, "settings_provider_anthropic");
    vc.simulate_input("sk-late-config");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("provider editing should keep settings open");
        };
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("sk-late-config")
        );
    });

    pump_until(vc, &view, "late config response", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal) if modal.revision.is_some()
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open after config loads");
        };
        assert!(modal.editing);
        assert_eq!(modal.active_section, SettingsSection::Providers);
        assert!(matches!(
            modal.fields.get(modal.selected),
            Some(SettingField::Provider { provider, .. }) if provider.id == "anthropic"
        ));
        assert_eq!(
            modal.text_selection().map(|(value, _, _)| value).as_deref(),
            Some("sk-late-config")
        );
        assert_eq!(modal.dirty_updates(), json!({}));
    });
}

#[gpui::test]
fn test_connected_settings_save_sends_loaded_revision(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "revision-aware settings load", |view| {
        matches!(&view.shell.active_modal, ActiveModal::Settings(modal)
            if !modal.load_failed && modal.revision.as_deref() == Some("sha256:mock-v1"))
    });

    click_debug_element(vc, "settings_group_models");
    // Picking a value saves it immediately; there is no Save click.
    click_debug_element(vc, "settings_row_3");
    pump_until(vc, &view, "revision-aware settings save", |view| {
        matches!(&view.shell.active_modal, ActiveModal::Settings(modal)
            if modal.revision.as_deref() == Some("sha256:mock-v2") && !modal.busy)
    });

    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(modal.dirty_count(), 0);
        assert!(modal.error.is_none());
        assert!(modal.status.as_deref().unwrap().starts_with("Saved 1 key"));
    });
    let requests = state.config_sets.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["expectedRevision"], "sha256:mock-v1");
    assert_eq!(
        requests[0]["updates"],
        json!({"model": {"reasoningEffort": "high"}})
    );
}

#[gpui::test]
fn test_settings_revision_conflict_preserves_local_and_runtime_edits(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "settings before external edit", |view| {
        matches!(&view.shell.active_modal, ActiveModal::Settings(modal)
            if !modal.load_failed && modal.revision.is_some())
    });

    click_debug_element(vc, "settings_group_appearance");
    click_debug_element(vc, "settings_theme_card_midnight");
    *state.config_revision.lock().unwrap() = "sha256:external".to_string();
    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_row_3");
    pump_until(vc, &view, "settings revision conflict", |view| {
        matches!(&view.shell.active_modal, ActiveModal::Settings(modal)
            if modal.error.as_deref().is_some_and(|error| error.contains("changed elsewhere")))
    });

    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(modal.revision.as_deref(), Some("sha256:external"));
        assert_eq!(modal.desktop_dirty_count(), 0);
        assert_eq!(modal.desktop_preferences.theme, ThemePreset::Midnight);
        assert_eq!(
            modal.dirty_updates(),
            json!({"model": {"reasoningEffort": "high"}})
        );
    });
    // A failed save is not retried on every click; the footer offers Retry.
    click_debug_element(vc, "settings_group_models");
    assert_eq!(state.config_sets.lock().unwrap().len(), 1);
    let requests = state.config_sets.lock().unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0]["expectedRevision"], "sha256:mock-v1");
    drop(requests);

    click_debug_element(vc, "settings_save_row");
    pump_until(vc, &view, "settings save after conflict", |view| {
        matches!(&view.shell.active_modal, ActiveModal::Settings(modal)
            if modal.revision.as_deref() == Some("sha256:mock-v2") && !modal.busy)
    });
    let requests = state.config_sets.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1]["expectedRevision"], "sha256:external");
    assert_eq!(
        requests[1]["updates"],
        json!({"model": {"reasoningEffort": "high"}})
    );
}

#[gpui::test]
fn test_tool_inventory_failures_and_empty_results_are_independent(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.config_error.lock().unwrap() = Some("permission denied".to_string());
    *state.provider_error.lock().unwrap() = Some("provider registry denied".to_string());
    *state.tools.lock().unwrap() = vec![json!({
        "name": "list_files",
        "description": "List workspace files",
        "parameters": {},
        "risk_class": "R1"
    })];

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "tool inventory after config failure", |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            return false;
        };
        modal.load_failed
            && matches!(modal.tools, InventoryState::Ready(_))
            && matches!(
                &modal.providers,
                ProvidersState::Unavailable(message)
                    if message.starts_with("providers/list failed:")
                        && message.contains("provider registry denied")
            )
    });
    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_info_tools");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("tool inventory should render even when config/get fails");
        };
        assert!(modal
            .error
            .as_deref()
            .unwrap()
            .contains("permission denied"));
        let tool = modal
            .fields
            .iter()
            .find(|field| matches!(field, SettingField::Info { .. }))
            .expect("tool inventory row");
        assert_eq!(tool.label(), "list_files");
        assert_eq!(modal.dirty_count(), 0);
    });

    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_group_providers");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("provider error should render independently of config and tools");
        };
        let provider = modal
            .fields
            .iter()
            .find(|field| field.key() == "desktop.info.providers")
            .expect("provider unavailable row");
        assert_eq!(provider.label(), "Providers unavailable");
        assert!(modal
            .error
            .as_deref()
            .unwrap()
            .contains("permission denied"));
        assert_eq!(modal.dirty_count(), 0);
    });

    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    state.config_error.lock().unwrap().take();
    *state.tools_error.lock().unwrap() = Some("permission denied".to_string());
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "config settings after tool failure", |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            return false;
        };
        !modal.load_failed
            && matches!(
                &modal.tools,
                InventoryState::Unavailable(message)
                    if message.starts_with("tools/list failed:")
                        && message.contains("permission denied")
            )
            && modal
                .fields
                .iter()
                .any(|field| matches!(field, SettingField::Number { value, .. } if value == "24"))
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("runtime config should remain available");
        };
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), json!({}));
    });

    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    state.tools_error.lock().unwrap().take();
    state.tools.lock().unwrap().clear();
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "empty tool inventory", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.load_failed && modal.tools == InventoryState::Empty
        )
    });
    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_info_tools");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("empty tool state should render");
        };
        let empty = modal
            .fields
            .iter()
            .find(|field| matches!(field, SettingField::Info { .. }))
            .expect("empty tool state");
        assert_eq!(
            empty,
            &SettingField::Info {
                key: "desktop.info.tools",
                label: "No tools registered".to_string(),
                value: "0 tools".to_string(),
                description: "The connected runtime returned an empty tool registry.".to_string(),
            }
        );
        assert_eq!(modal.dirty_count(), 0);
    });
}

#[gpui::test]
fn test_skills_settings_require_a_real_session(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "settings without a session", |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            return false;
        };
        !modal.load_failed
            && (matches!(modal.tools, InventoryState::Ready(_))
                || modal.tools == InventoryState::Empty)
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(
            modal.skills,
            InventoryState::Unavailable(SKILLS_SESSION_REQUIRED.to_string())
        );
        assert_eq!(state.skill_requests.load(Ordering::SeqCst), 0);
    });
    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_info_skills");
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("skill guidance should remain visible");
        };
        assert_eq!(modal.active_section, SettingsSection::Skills);
        assert!(!modal.editing);
        assert_eq!(modal.dirty_count(), 0);
    });
}

#[gpui::test]
fn test_skills_settings_use_active_or_known_sessions_and_parse_output(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.sessions.lock().unwrap() = vec![
        json!({
            "sessionId": "ses_known",
            "cwd": "/workspace",
            "model": "claude-3-7-sonnet",
            "createdAt": 1_700_000_001.0,
            "turns": 1,
            "title": "Known session",
            "archived": false,
            "pinned": false
        }),
        json!({
            "sessionId": "ses_active",
            "cwd": "/workspace",
            "model": "claude-3-7-sonnet",
            "createdAt": 1_700_000_002.0,
            "turns": 1,
            "title": "Active session",
            "archived": false,
            "pinned": false
        }),
    ];
    *state.skills_output.lock().unwrap() = concat!(
        "Registered Skills (2):\n",
        "  • write_docs (gate: review)\n",
        "  • audit_code (gate: allow)"
    )
    .to_string();
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.shell.sidebar.session_list.sessions = vec![
                SessionItem::new("ses_known", "Known session"),
                SessionItem::new("ses_active", "Active session"),
            ];
            view.shell.active_session_id = Some("ses_active".to_string());
        });
    });

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "active session skills", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(modal.skills, InventoryState::Ready(_))
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(
            *state.skill_session_ids.lock().unwrap(),
            vec!["ses_active".to_string()]
        );
        let skills = modal
            .fields
            .iter()
            .filter(|field| {
                field.key() == "desktop.info.skills" && matches!(field, SettingField::Info { .. })
            })
            .collect::<Vec<_>>();
        assert_eq!(skills.len(), 2);
        assert_eq!(skills[0].label(), "audit_code");
        assert_eq!(
            skills[0],
            &SettingField::Info {
                key: "desktop.info.skills",
                label: "audit_code".to_string(),
                value: "gate: allow".to_string(),
                description: "Registered in the runtime skill ledger.".to_string(),
            }
        );
        assert_eq!(skills[1].label(), "write_docs");
        assert_eq!(
            skills[1],
            &SettingField::Info {
                key: "desktop.info.skills",
                label: "write_docs".to_string(),
                value: "gate: review".to_string(),
                description: "Registered in the runtime skill ledger.".to_string(),
            }
        );
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), json!({}));
    });
    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_info_skills");
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("read-only skills should keep settings open");
        };
        assert!(!modal.editing);
        assert_eq!(modal.dirty_count(), 0);
    });

    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    *state.skills_error.lock().unwrap() = Some("permission denied".to_string());
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.shell.active_session_id = None;
        });
    });
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "known session skill failure", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(
                    &modal.skills,
                    InventoryState::Unavailable(message)
                        if message.starts_with("/skills failed:")
                            && message.contains("permission denied")
                )
        )
    });
    assert_eq!(
        *state.skill_session_ids.lock().unwrap(),
        vec!["ses_active".to_string(), "ses_known".to_string()]
    );

    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    state.skills_error.lock().unwrap().take();
    *state.skills_output.lock().unwrap() = "No skills registered in the ledger.".to_string();
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "empty skill registry", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.load_failed && modal.skills == InventoryState::Empty
        )
    });
    click_debug_element(vc, "settings_group_tools");
    click_debug_element(vc, "settings_info_skills");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("empty skill state should render");
        };
        let empty = modal
            .fields
            .iter()
            .find(|field| field.key() == "desktop.info.skills")
            .unwrap();
        assert_eq!(empty.label(), "No skills registered");
        assert_eq!(
            empty,
            &SettingField::Info {
                key: "desktop.info.skills",
                label: "No skills registered".to_string(),
                value: "0 skills".to_string(),
                description: "The runtime skill ledger is empty.".to_string(),
            }
        );
        assert_eq!(modal.dirty_count(), 0);
    });
}

#[gpui::test]
fn test_skill_toggle_dispatches_runtime_command_and_refreshes(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.sessions.lock().unwrap() = vec![json!({
        "sessionId": "ses_active",
        "cwd": "/workspace",
        "model": "claude-3-7-sonnet",
        "createdAt": 1_700_000_002.0,
        "turns": 1,
        "title": "Active session",
        "archived": false,
        "pinned": false
    })];
    *state.skills_output.lock().unwrap() = concat!(
        "Registered Skills (2):\n",
        "  • audit_code (gate: ALLOW, status: active)\n",
        "  • offline_pack (gate: ALLOW, status: disabled)"
    )
    .to_string();
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.shell.sidebar.session_list.sessions =
                vec![SessionItem::new("ses_active", "Active session")];
            view.shell.active_session_id = Some("ses_active".to_string());
        });
    });

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "skills with statuses load", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(modal.skills, InventoryState::Ready(_))
        )
    });
    click_debug_element(vc, "settings_group_tools");
    vc.update(|_, app| {
        view.update(app, |view, _| {
            let ActiveModal::Settings(modal) = &mut view.shell.active_modal else {
                panic!("settings should remain open");
            };
            let skill_row = modal
                .fields
                .iter()
                .position(|field| {
                    matches!(field, SettingField::Skill { name, enabled: true, .. } if name == "audit_code")
                })
                .expect("active skill renders as a toggleable row");
            modal.selected = skill_row;
        });
    });

    vc.simulate_keystrokes("right");
    finish_motion(vc, &view);
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    pump_until(
        vc,
        &view,
        "toggle accepted and inventory refreshed",
        |view| {
            matches!(
                &view.shell.active_modal,
                ActiveModal::Settings(modal)
                    if !modal.busy && matches!(modal.skills, InventoryState::Ready(_))
            )
        },
    );
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(
            *state.skill_toggles.lock().unwrap(),
            vec![("ses_active".to_string(), "disable audit_code".to_string())]
        );
        // The inventory re-read appended a second /skills request.
        assert_eq!(state.skill_requests.load(Ordering::SeqCst), 2);
        assert!(modal.error.is_none());
        let toggled = modal
            .fields
            .iter()
            .find(|field| matches!(field, SettingField::Skill { name, .. } if name == "audit_code"))
            .expect("toggled skill stays listed after the refresh");
        assert!(matches!(
            toggled,
            SettingField::Skill { enabled: false, .. }
        ));
        assert_eq!(modal.dirty_count(), 0);
    });

    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    *state.skill_toggle_error.lock().unwrap() =
        Some("Command failed: ledger unavailable".to_string());
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "skills load before failing toggle", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy && matches!(modal.skills, InventoryState::Ready(_))
        )
    });
    vc.update(|_, app| {
        view.update(app, |view, _| {
            let ActiveModal::Settings(modal) = &mut view.shell.active_modal else {
                panic!("settings should remain open");
            };
            let skill_row = modal
                .fields
                .iter()
                .position(|field| {
                    matches!(field, SettingField::Skill { name, .. } if name == "audit_code")
                })
                .expect("skill row present");
            modal.selected = skill_row;
        });
    });
    vc.simulate_keystrokes("right");
    finish_motion(vc, &view);
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    pump_until(vc, &view, "toggle failure surfaces", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal
                        .error
                        .as_deref()
                        .is_some_and(|error| error.contains("ledger unavailable"))
        )
    });
}

#[gpui::test]
fn test_gc_preview_runs_dry_run_and_surfaces_failures(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "settings inventories load", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal) if !modal.busy
        )
    });
    click_debug_element(vc, "settings_group_maintenance");
    vc.update(|_, app| {
        view.update(app, |view, _| {
            let ActiveModal::Settings(modal) = &mut view.shell.active_modal else {
                panic!("settings should remain open");
            };
            let action_row = modal
                .fields
                .iter()
                .position(|field| field.key() == "desktop.action.gcPreview")
                .expect("gc preview action row renders in Retention");
            modal.selected = action_row;
        });
    });

    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    pump_until(vc, &view, "gc preview lands", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal
                        .fields
                        .iter()
                        .any(|field| field.key() == "desktop.info.gcPreview")
        )
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert_eq!(state.gc_preview_requests.load(Ordering::SeqCst), 1);
        assert!(modal.error.is_none());
        assert_eq!(
            modal.status.as_deref(),
            Some("Preview complete — nothing was deleted.")
        );
        assert!(matches!(
            modal.fields.last(),
            Some(SettingField::Info { value, description, .. })
                if value == "4.0 KB" && description.contains("Nothing was deleted.")
        ));
        assert_eq!(modal.dirty_count(), 0);
        assert_eq!(modal.dirty_updates(), serde_json::json!({}));
    });

    *state.gc_preview_error.lock().unwrap() =
        Some("Command failed: data directory unavailable".to_string());
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);
    pump_until(vc, &view, "gc preview failure surfaces", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if !modal.busy
                    && modal
                        .error
                        .as_deref()
                        .is_some_and(|error| error.contains("data directory unavailable"))
        )
    });
}

#[gpui::test]
fn test_stale_settings_requests_cannot_overwrite_a_newer_opening(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    *state.tools.lock().unwrap() = vec![json!({
        "name": "stale_tool",
        "description": "Previous registry",
        "parameters": {}
    })];
    *state.providers.lock().unwrap() = vec![json!({
        "id": "stale_provider",
        "name": "Stale Provider",
        "category": "featured",
        "requiresApiKey": true,
        "credentialEnvVar": "STALE_API_KEY",
        "credentialConfigured": false,
        "credentialSource": "none",
        "credentialWritable": true,
        "baseUrlEnvVar": null,
        "defaultBaseUrl": "",
        "signupUrl": null,
        "description": "Previous provider registry"
    })];
    state.tools_delay_ms.store(400, Ordering::SeqCst);
    state.provider_delay_ms.store(400, Ordering::SeqCst);

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "first settings inventory requests", |_| {
        state.tool_requests.load(Ordering::SeqCst) == 1
            && state.provider_requests.load(Ordering::SeqCst) == 1
    });
    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);

    *state.tools.lock().unwrap() = vec![json!({
        "name": "fresh_tool",
        "description": "Current registry",
        "parameters": {}
    })];
    *state.providers.lock().unwrap() = mock_providers();
    state.tools_delay_ms.store(0, Ordering::SeqCst);
    state.provider_delay_ms.store(0, Ordering::SeqCst);
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(vc, &view, "fresh settings inventories", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Settings(modal)
                if matches!(
                    &modal.tools,
                    InventoryState::Ready(items)
                        if items.iter().any(|item| item.name == "fresh_tool")
                ) && matches!(
                    &modal.providers,
                    ProvidersState::Ready(_, providers)
                        if providers.iter().any(|provider| provider.id == "anthropic")
                )
        )
    });
    pump_until(vc, &view, "stale settings responses", |_| {
        state.tool_responses.load(Ordering::SeqCst) == 2
            && state.provider_responses.load(Ordering::SeqCst) == 2
    });
    vc.run_until_parked();
    vc.update(|_, app| {
        view.update(app, |_, cx| cx.notify());
    });
    vc.run_until_parked();

    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("newer settings opening should remain active");
        };
        let InventoryState::Ready(items) = &modal.tools else {
            panic!("fresh tool inventory should remain ready");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].name, "fresh_tool");
        let ProvidersState::Ready(_, providers) = &modal.providers else {
            panic!("fresh provider inventory should remain ready");
        };
        assert_eq!(providers.len(), 3);
        assert!(providers.iter().any(|provider| provider.id == "anthropic"));
        assert!(!providers
            .iter()
            .any(|provider| provider.id == "stale_provider"));
    });
}

#[gpui::test]
fn test_modal_clipboard_actions_are_isolated_from_composer(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    });
    vc.simulate_input("composer draft");
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::SessionAction(SessionActionModal::open_menu(
                "ses_clipboard",
                "Unicode 👩\u{200d}💻 title",
                false,
                false,
            ));
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    vc.simulate_keystrokes("enter");
    finish_motion(vc, &view);

    vc.simulate_keystrokes("secondary-a");
    vc.simulate_keystrokes("secondary-c");
    assert_eq!(
        vc.read_from_clipboard().unwrap().text().unwrap(),
        "Unicode 👩\u{200d}💻 title"
    );

    vc.write_to_clipboard(ClipboardItem::new_string("差し替え👩\u{200d}💻".into()));
    vc.simulate_keystrokes("secondary-v");
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("rename should remain open while pasting");
        };
        assert_eq!(modal.draft, "差し替え👩\u{200d}💻");
    });
    vc.dispatch_action(Undo);
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("rename should remain open while undoing");
        };
        assert_eq!(modal.draft, "Unicode 👩\u{200d}💻 title");
    });
    vc.dispatch_action(Redo);
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("rename should remain open while redoing");
        };
        assert_eq!(modal.draft, "差し替え👩\u{200d}💻");
    });

    vc.simulate_keystrokes("secondary-a");
    vc.simulate_keystrokes("secondary-x");
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("rename should remain open while cutting");
        };
        assert_eq!(modal.draft, "");
    });
    assert_eq!(
        vc.read_from_clipboard().unwrap().text().unwrap(),
        "差し替え👩\u{200d}💻"
    );

    vc.write_to_clipboard(ClipboardItem::new_string("復元".into()));
    vc.simulate_keystrokes("secondary-v");
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("rename should remain open after paste");
        };
        assert_eq!(modal.draft, "復元");
        assert_eq!(view.composer_text(), "composer draft");
    });
}

#[gpui::test]
async fn test_model_picker_virtualizes_catalog_and_scrolls_keyboard_selection(
    cx: &mut TestAppContext,
) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = std::env::temp_dir();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(AcpBridge::new(), rt.handle().clone(), workspace.clone(), cx)
    });
    let models = (0..200)
        .map(|index| {
            ModelEntry::new(
                format!("model-{index}"),
                format!("Model {index}"),
                if index < 100 { "OpenAI" } else { "Anthropic" },
                false,
            )
        })
        .collect();
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal =
                ActiveModal::ModelPicker(ModelPickerModal::new("model-0", "OpenAI", models));
            cx.notify();
        });
    });
    finish_motion(vc, &view);

    let list_bounds = vc
        .debug_bounds("model_picker_list")
        .expect("virtualized picker list should be mounted");
    assert!(vc.debug_bounds("model_0").is_some());
    assert!(
        vc.debug_bounds("model_199").is_none(),
        "offscreen catalog rows must not be mounted"
    );

    vc.simulate_keystrokes("end");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let ActiveModal::ModelPicker(picker) = &view.shell.active_modal else {
            panic!("picker should remain open");
        };
        assert_eq!(picker.highlighted_model().unwrap().id, "model-199");
    });
    let last_bounds = vc
        .debug_bounds("model_199")
        .expect("keyboard navigation should reveal the highlighted row");
    assert!(list_bounds.contains(&last_bounds.center()));
}

#[gpui::test]
async fn test_model_picker_disconnected_error_is_inline(cx: &mut TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = std::env::temp_dir();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(AcpBridge::new(), rt.handle().clone(), workspace.clone(), cx)
    });
    finish_motion(vc, &view);

    click_debug_element(vc, "model_pill_button");
    let failed_request_id = snap(vc, &view, |view| {
        let ActiveModal::ModelPicker(picker) = &view.shell.active_modal else {
            panic!("picker should stay open with the connection error");
        };
        assert!(picker
            .error()
            .is_some_and(|error| error.contains("Not connected to the HEX runtime")));
        assert!(!last_notice(view)
            .is_some_and(|notice| notice.contains("Could not load the model catalog")));
        picker.request_id
    });
    click_debug_element(vc, "model_picker_retry");
    snap(vc, &view, |view| {
        let ActiveModal::ModelPicker(picker) = &view.shell.active_modal else {
            panic!("retry should keep the inline error open");
        };
        assert!(picker.request_id > failed_request_id);
        assert!(picker.error().is_some());
    });
}

#[gpui::test]
async fn test_supported_window_sizes_keep_home_and_chat_controls_reachable(
    cx: &mut TestAppContext,
) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    let layouts = [
        (900.0, 600.0, false, 260.0),
        (900.0, 600.0, true, 0.0),
        (1100.0, 760.0, false, 296.0),
        (1440.0, 900.0, false, 296.0),
        (1440.0, 900.0, true, 0.0),
    ];
    let unfinished = [
        "dock_Team",
        "dock_Notebooks",
        "dock_Design",
        "dock_Extensions",
        "dock_Automations",
        "feature_Team",
        "feature_Design",
        "feature_Automations",
        "header_team",
        "segment_files",
        "segment_browser",
        "segment_terminal",
    ];

    for (width, height, collapsed, sidebar_width) in layouts {
        vc.update(|_window, app| {
            view.update(app, |view, cx| {
                view.shell.set_sidebar_collapsed(collapsed);
                cx.notify();
            });
        });
        vc.simulate_resize(size(px(width), px(height)));
        finish_motion(vc, &view);

        assert!(vc.debug_bounds("home_center_scroll").is_some());
        let rail_w = hex_desktop::ui::sidebar::SIDEBAR_RAIL_WIDTH;
        let effective_sidebar_w = if collapsed { rail_w } else { sidebar_width };
        let card_inset = if collapsed { 0.0 } else { 8.0 };
        let card_border = if collapsed { 0.0 } else { 2.0 };
        assert_px_close(
            vc.debug_bounds("persistent_icon_rail").unwrap().size.width,
            px(rail_w),
        );
        if collapsed {
            assert_px_close(
                vc.debug_bounds("main_surface_card").unwrap().left(),
                px(rail_w),
            );
        } else {
            assert_px_close(
                vc.debug_bounds("animated_sidebar").unwrap().size.width,
                px(sidebar_width - rail_w),
            );
        }
        let home_top = vc.debug_bounds("home_top_bar").unwrap();
        assert_px_close(home_top.size.width, px(width));
        assert_px_close(home_top.left(), px(0.0));
        let card = vc.debug_bounds("main_surface_card").unwrap();
        let expected_card_w = width - effective_sidebar_w - card_inset;
        assert!(
            (card.size.width - px(expected_card_w)).abs() < px(0.5),
            "Chat card width at {width}x{height}, collapsed={collapsed}: expected {expected_card_w}, got {:?}",
            card.size.width
        );
        assert_px_close(card.left(), px(effective_sidebar_w));
        // The card sits flush under the titlebar whether or not tabs merge into it.
        assert_px_close(card.top(), px(hex_desktop::ui::shell::HEADER_HEIGHT));
        let nav_controls = [
            vc.debug_bounds("sidebar_toggle").unwrap(),
            vc.debug_bounds("nav_back").unwrap(),
            vc.debug_bounds("nav_forward").unwrap(),
        ];
        assert!(nav_controls[0].left() >= px(80.0));
        for pair in nav_controls.windows(2) {
            assert!(pair[0].right() <= pair[1].left() + px(0.5));
        }
        assert!(vc.debug_bounds("sidebar_account_footer_settings").is_some());
        let card_actions = [
            vc.debug_bounds("home_new_tab_button").unwrap(),
            vc.debug_bounds("home_tab_overview_button").unwrap(),
        ];
        assert!(card_actions[0].right() <= card_actions[1].left() + px(0.5));
        assert!(card_actions.last().unwrap().right() <= home_top.right() - px(8.0));
        clear_glow_probe(vc);
        let home = glow_paints(vc, &view);
        assert_eq!(home.len(), 1, "one Home composer at {width}x{height}");
        assert_px_close(
            home[0].card.size.width,
            home_column_width(expected_card_w - card_border),
        );
        assert_px_close(home[0].halo.size.width, home[0].card.size.width + px(4.0));
        assert!(home[0].card.left() >= px(0.0));
        assert!(home[0].card.right() <= px(width));
        assert!(home[0].halo.left() >= px(0.0));
        // At fluid-shrink widths the card fills the pane exactly, so the
        // halo's 2px inset clips past the window edge; tolerate the clip.
        assert!(home[0].halo.right() <= px(width) + px(2.0));
        for selector in unfinished {
            assert!(
                vc.debug_bounds(selector).is_none(),
                "unfinished Home destination must not render: {selector}"
            );
        }
    }

    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.set_sidebar_collapsed(false);
            cx.notify();
        });
    });
    vc.simulate_resize(size(px(900.0), px(600.0)));
    finish_motion(vc, &view);
    click_debug_element(vc, "sidebar_toggle");
    finish_motion(vc, &view);
    assert!(vc.read(|app| view.read(app).shell.sidebar_collapsed));
    assert_px_close(
        vc.debug_bounds("home_top_bar").unwrap().size.width,
        px(900.0),
    );
    let toggle_collapsed_left = vc.debug_bounds("sidebar_toggle").unwrap().left();
    assert!(toggle_collapsed_left >= px(80.0));
    click_debug_element(vc, "sidebar_toggle");
    finish_motion(vc, &view);
    assert!(!vc.read(|app| view.read(app).shell.sidebar_collapsed));
    assert_px_close(
        vc.debug_bounds("home_top_bar").unwrap().size.width,
        px(900.0),
    );
    assert_px_close(
        vc.debug_bounds("sidebar_toggle").unwrap().left(),
        toggle_collapsed_left,
    );

    vc.simulate_input("Responsive layout fixture");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "responsive fixture session", |view| {
        last_assistant(view).is_some_and(|assistant| assistant.content == "Hello world")
    });

    for (width, height, collapsed, sidebar_width) in layouts {
        vc.update(|_window, app| {
            view.update(app, |view, cx| {
                view.shell.set_sidebar_collapsed(collapsed);
                cx.notify();
            });
        });
        vc.simulate_resize(size(px(width), px(height)));
        finish_motion(vc, &view);
        let sidebar_progress = vc.read(|app| {
            MotionSystem::value(
                app,
                hex_desktop::ui::motion::SpringKey::new(view.entity_id(), "sidebar_width"),
            )
        });
        assert_eq!(
            sidebar_progress,
            if collapsed { 0.0 } else { 1.0 },
            "sidebar motion must settle before measuring {width}x{height}"
        );

        let rail_w = hex_desktop::ui::sidebar::SIDEBAR_RAIL_WIDTH;
        let effective_sidebar_w = if collapsed { rail_w } else { sidebar_width };
        let card_inset = if collapsed { 0.0 } else { 8.0 };
        let card_border = if collapsed { 0.0 } else { 2.0 };
        let card_border_left = if collapsed { 0.0 } else { 1.0 };

        let main = vc.debug_bounds("session_main_pane").unwrap();
        let feed = vc.debug_bounds("feed_column").unwrap();
        let expected_right_sidebar_w = if width >= hex_desktop::ui::RIGHT_SIDEBAR_BREAKPOINT_WIDTH {
            hex_desktop::ui::RIGHT_SIDEBAR_WIDTH
        } else {
            0.0
        };
        assert_px_close(
            main.size.width,
            px(width - effective_sidebar_w - card_inset - card_border - expected_right_sidebar_w),
        );
        assert_px_close(main.left(), px(effective_sidebar_w + card_border_left));
        assert_px_close(
            feed.size.width,
            session_column_width(main.size.width.into()),
        );
        assert!(feed.left() >= main.left() + px(16.0));
        assert!(feed.right() <= main.right() - px(16.0));
        if !collapsed {
            let drawer = vc.debug_bounds("animated_sidebar").unwrap();
            assert_px_close(drawer.size.width, px(sidebar_width - rail_w));
        } else {
            assert_px_close(
                vc.debug_bounds("main_surface_card").unwrap().left(),
                px(rail_w),
            );
        }

        let nav_controls = [
            vc.debug_bounds("sidebar_toggle").unwrap(),
            vc.debug_bounds("nav_back").unwrap(),
            vc.debug_bounds("nav_forward").unwrap(),
        ];
        assert!(nav_controls[0].left() >= px(80.0));
        for pair in nav_controls.windows(2) {
            assert!(pair[0].right() <= pair[1].left() + px(0.5));
        }
        let header_actions = [
            vc.debug_bounds("header_new_tab").unwrap(),
            vc.debug_bounds("header_tab_overview").unwrap(),
            vc.debug_bounds("header_right_sidebar_toggle").unwrap(),
        ];
        for pair in header_actions.windows(2) {
            assert!(pair[0].right() <= pair[1].left() + px(0.5));
        }
        assert!(header_actions.last().unwrap().right() <= px(width) - px(card_inset) - px(8.0));

        let attach = vc.debug_bounds("composer_attach").unwrap();
        let send = vc.debug_bounds("composer_send").unwrap();
        assert!(attach.left() >= feed.left());
        assert!(send.right() <= feed.right());
        clear_glow_probe(vc);
        let paints = glow_paints(vc, &view);
        assert_eq!(paints.len(), 1, "one Session composer at {width}x{height}");
        assert_px_close(paints[0].card.size.width, feed.size.width);
        assert!(paints[0].card.left() >= main.left());
        assert!(paints[0].card.right() <= main.right());
        assert!(paints[0].card.top() >= px(0.0));
        assert!(paints[0].card.bottom() <= px(height));
        for selector in unfinished {
            assert!(
                vc.debug_bounds(selector).is_none(),
                "unfinished Session destination must not render: {selector}"
            );
        }
    }
}

#[gpui::test]
async fn test_undo_redo_actions_restore_composer_and_modal_text(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);

    vc.simulate_input("draft");
    vc.dispatch_action(Undo);
    assert_eq!(snap(vc, &view, |view| view.composer_text().to_string()), "");
    vc.dispatch_action(Redo);
    assert_eq!(
        snap(vc, &view, |view| view.composer_text().to_string()),
        "draft"
    );

    vc.simulate_keystrokes("backspace");
    assert_eq!(
        snap(vc, &view, |view| view.composer_text().to_string()),
        "draf"
    );
    vc.simulate_keystrokes("secondary-z");
    assert_eq!(
        snap(vc, &view, |view| view.composer_text().to_string()),
        "draft"
    );
    vc.simulate_keystrokes("secondary-shift-z");
    assert_eq!(
        snap(vc, &view, |view| view.composer_text().to_string()),
        "draf"
    );

    vc.simulate_keystrokes("secondary-k");
    vc.simulate_input("settings");
    vc.dispatch_action(Undo);
    snap(vc, &view, |view| {
        let ActiveModal::Palette(palette) = &view.shell.active_modal else {
            panic!("palette should be open");
        };
        assert_eq!(palette.query, "");
    });
    vc.dispatch_action(Redo);
    snap(vc, &view, |view| {
        let ActiveModal::Palette(palette) = &view.shell.active_modal else {
            panic!("palette should be open");
        };
        assert_eq!(palette.query, "settings");
    });
    vc.simulate_keystrokes("escape");
    vc.dispatch_action(Undo);
    assert_eq!(
        snap(vc, &view, |view| view.composer_text().to_string()),
        "draft"
    );

    let mut settings = SettingsModal::default();
    settings.fields.insert(
        0,
        SettingField::Text {
            key: "model.cloudProvider",
            label: "Provider",
            value: "gemini".to_string(),
            cursor: "gemini".len(),
            required: true,
        },
    );
    settings.selected = 0;
    settings.select_row(0);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::Settings(settings);
            cx.notify();
        });
    });
    vc.run_until_parked();

    vc.simulate_keystrokes("x");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminix");
    });
    vc.dispatch_action(Undo);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "gemini");
    });
    vc.dispatch_action(Redo);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminix");
    });

    vc.simulate_keystrokes("left left x");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, cursor, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminxix");
        assert_eq!(*cursor, 6);
    });
    vc.dispatch_action(Undo);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, cursor, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminix");
        assert_eq!(*cursor, 5);
    });
    vc.dispatch_action(Redo);
    vc.simulate_keystrokes("home delete");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, cursor, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "eminxix");
        assert_eq!(*cursor, 0);
    });
    vc.dispatch_action(Undo);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminxix");
    });
    assert_eq!(
        snap(vc, &view, |view| view.composer_text().to_string()),
        "draft"
    );

    vc.simulate_keystrokes("end");
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.replace_and_mark_text_in_range(None, "に", Some(0..1), window, cx);
        });
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminxixに");
    });
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.replace_text_in_range(None, "日", window, cx);
        });
    });
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminxix日");
    });
    vc.dispatch_action(Undo);
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        let SettingField::Text { value, .. } = &modal.fields[0] else {
            panic!("expected text field");
        };
        assert_eq!(value, "geminxix");
    });
    vc.dispatch_action(Redo);
    assert_eq!(
        snap(vc, &view, |view| view.composer_text().to_string()),
        "draft"
    );
}

#[gpui::test]
async fn test_streaming_disclosures_toggle_by_click(cx: &mut TestAppContext) {
    let (rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_input("show details");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "session view", |v| {
        v.shell.active_session_id.as_deref() == Some("ses_test_1")
            && !v.shell.composer.is_streaming
            && last_assistant(v).is_some()
    });
    pump_until(vc, &view, "settled streaming response", |v| {
        !v.shell.composer.is_streaming
            && last_assistant(v).is_some_and(|a| {
                !a.is_streaming && a.content.contains("Hello world") && !a.tool_calls.is_empty()
            })
    });
    let _ = rt;
    finish_motion(vc, &view);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.feed.messages.clear();
            view.shell
                .feed
                .messages
                .push(Rc::new(MessageItem::Assistant(
                    AssistantMessageView::new("msg_disclosures", "Working on it")
                        .with_reasoning(
                            ThinkingDisclosure::new("Inspect the request and choose a tool")
                                .with_generating(true),
                        )
                        .with_tool_call(
                            ToolCallCard::new(
                                "tc_disclosures",
                                "read_file",
                                r#"{"path":"src/main.rs"}"#,
                            )
                            .with_output("fn main() {}")
                            .with_duration(12),
                        )
                        .with_streaming(true),
                )));
            cx.notify();
        });
    });
    vc.run_until_parked();
    finish_motion(vc, &view);

    click_debug_element(vc, "work_step_msg_disclosures_0");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        let assistant = last_assistant(view).unwrap();
        assert!(assistant.reasoning.as_ref().unwrap().is_expanded);
    });

    click_debug_element(vc, "work_tool_tc_disclosures");
    finish_motion(vc, &view);
    click_debug_element(vc, "tool_input_tc_disclosures");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert!(last_assistant(view).unwrap().tool_calls[0].details_expanded);
        assert!(last_assistant(view).unwrap().tool_calls[0].input_expanded);
    });

    click_debug_element(vc, "tool_output_tc_disclosures");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert!(!last_assistant(view).unwrap().tool_calls[0].output_expanded);
    });

    // Collapsing and expanding the entire Working timeline as a whole:
    click_debug_element(vc, "work_group_msg_disclosures");
    finish_motion(vc, &view);
    vc.read(|app| {
        assert!(!view.read(app).shell.feed.messages.is_empty());
        let assistant = last_assistant(view.read(app)).unwrap();
        assert!(!assistant.work_expanded);
        assert!(!hex_desktop::ui::motion::RevealMotion::for_identity(
            view.entity_id(),
            "work_reveal",
            "work_msg_disclosures"
        )
        .values(app)
        .is_visible());
    });

    click_debug_element(vc, "work_group_msg_disclosures");
    finish_motion(vc, &view);
    vc.read(|app| {
        let assistant = last_assistant(view.read(app)).unwrap();
        assert!(assistant.work_expanded);
        assert!(hex_desktop::ui::motion::RevealMotion::for_identity(
            view.entity_id(),
            "work_reveal",
            "work_msg_disclosures"
        )
        .values(app)
        .is_visible());
    });
    assert!(vc.debug_bounds("work_tool_tc_disclosures").is_some());
}

#[gpui::test]
async fn test_phase3_markdown_links_payload_copy_and_approval_risk(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_input("phase 3 content");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "phase 3 session", |view| {
        view.shell.active_session_id.is_some() && !view.shell.composer.is_streaming
    });
    vc.simulate_resize(size(px(1280.0), px(1200.0)));

    let content = "# Result\n\n[unsafe](javascript:alert(1)) [docs](https://example.com/docs)\n\n```rust\nlet answer = 42;\n```";
    let reasoning_text = "Inspect the request and choose the safest implementation.";
    let input_text = r#"{"path":"src/main.rs"}"#;
    let output_text = (0..500)
        .map(|index| format!("line {index:04}"))
        .collect::<Vec<_>>()
        .join("\n");
    let patch = "--- a/src/main.rs\n+++ b/src/main.rs\n@@ -1 +1 @@\n-old\n+new\n";
    let mut tool = ToolCallCard::new("tc_phase3", "edit_file", input_text)
        .with_details_expanded(true)
        .with_output(output_text.clone())
        .with_diff(DiffView::from_patch(patch));
    tool.input_expanded = true;
    tool.output_expanded = false;
    let assistant = AssistantMessageView::new("msg_phase3", content)
        .with_reasoning(ThinkingDisclosure::new(reasoning_text).with_expanded(true))
        .with_tool_call(tool);
    let approval_summary = "Run the verified command against the selected workspace. ".repeat(12);

    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.active_session_id = Some("ses_phase3".into());
            view.shell.feed.messages.clear();
            view.shell
                .feed
                .messages
                .push(Rc::new(MessageItem::Assistant(assistant)));
            view.shell
                .feed
                .messages
                .push(Rc::new(MessageItem::Approval(ApprovalCard::new(
                    "appr_phase3",
                    "run_command",
                    approval_summary,
                    "R4",
                ))));
            cx.notify();
        });
    });
    vc.run_until_parked();
    finish_motion(vc, &view);

    assert!(vc.debug_bounds("markdown_link_msg_phase3_1_0").is_none());
    click_debug_element(vc, "markdown_link_msg_phase3_1_1");
    assert_eq!(vc.opened_url().as_deref(), Some("https://example.com/docs"));

    click_debug_element(vc, "payload_copy_code_msg_phase3_2");
    assert_eq!(
        vc.read_from_clipboard().unwrap().text().unwrap(),
        "let answer = 42;"
    );

    click_debug_element(vc, "payload_copy_reasoning_msg_phase3");
    assert_eq!(
        vc.read_from_clipboard().unwrap().text().unwrap(),
        reasoning_text
    );
    snap(vc, &view, |view| {
        assert!(
            last_assistant(view)
                .unwrap()
                .reasoning
                .as_ref()
                .unwrap()
                .is_expanded
        );
    });

    click_debug_element(vc, "payload_copy_tool_input_tc_phase3");
    assert_eq!(
        vc.read_from_clipboard().unwrap().text().unwrap(),
        input_text
    );
    click_debug_element(vc, "payload_copy_tool_output_tc_phase3");
    assert_eq!(
        vc.read_from_clipboard().unwrap().text().unwrap(),
        output_text
    );
    snap(vc, &view, |view| {
        let tool = &last_assistant(view).unwrap().tool_calls[0];
        assert!(tool.input_expanded);
        assert!(!tool.output_expanded);
    });

    click_debug_element(vc, "payload_copy_diff_tool_diff_tc_phase3_0");
    assert_eq!(vc.read_from_clipboard().unwrap().text().unwrap(), patch);

    assert!(vc.debug_bounds("approval_risk_appr_phase3").is_some());
    assert!(vc.debug_bounds("action_up_msg_phase3").is_none());
    assert!(vc.debug_bounds("action_down_msg_phase3").is_none());

    // Long unbroken lines in Response must scroll horizontally without pushing
    // the drawer box or its Copy button past the feed column's right edge.
    let wide_line = "x".repeat(500);
    let mut wide_tool = ToolCallCard::new("tc_wide", "read_file", r#"{"path":"README.md"}"#)
        .with_details_expanded(true)
        .with_output(format!(
            r#"{{"ok": true, "path": "README.md", "content": "{wide_line}"}}"#
        ));
    wide_tool.output_expanded = true;
    let wide_assistant = AssistantMessageView::new("msg_wide", "Done.").with_tool_call(wide_tool);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.feed.messages.clear();
            view.shell
                .feed
                .messages
                .push(Rc::new(MessageItem::Assistant(wide_assistant)));
            cx.notify();
        });
    });
    vc.run_until_parked();
    finish_motion(vc, &view);
    let feed_col = vc.debug_bounds("feed_column").expect("feed_column bounds");
    let out_hdr = vc
        .debug_bounds("tool_output_tc_wide")
        .expect("tool_output_tc_wide bounds");
    let copy_btn = vc
        .debug_bounds("payload_copy_tool_output_tc_wide")
        .expect("copy button bounds");
    assert!(
        out_hdr.right() <= feed_col.right(),
        "tool drawer header overflowed feed column: out_hdr={out_hdr:?}, feed_col={feed_col:?}"
    );
    assert!(
        copy_btn.right() <= feed_col.right(),
        "copy button clipped past feed column: copy_btn={copy_btn:?}, feed_col={feed_col:?}"
    );
}

#[gpui::test]
async fn test_modal_enter_is_single_step_and_isolated(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_input("keep draft");
    assert_eq!(
        snap(vc, &view, |v| v.composer_text().to_string()),
        "keep draft"
    );
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::SessionAction(SessionActionModal::open_menu(
                "ses_test_1",
                "Existing title",
                false,
                false,
            ));
            cx.notify();
        });
    });
    vc.run_until_parked();

    vc.simulate_keystrokes("enter");
    snap(vc, &view, |view| {
        let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
            panic!("session action modal should still be open");
        };
        assert_eq!(modal.mode, SessionActionMode::Rename);
        assert!(!modal.busy);
        assert_eq!(view.composer_text(), "keep draft");
    });
    vc.simulate_keystrokes("escape");

    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            let mut settings = SettingsModal::default();
            settings.fields.insert(
                0,
                SettingField::Text {
                    key: "model.cloudModelId",
                    label: "Model ID",
                    value: "gpt-4o".to_string(),
                    cursor: "gpt-4o".len(),
                    required: true,
                },
            );
            settings.selected = 0;
            view.shell.active_modal = ActiveModal::Settings(settings);
            cx.notify();
        });
    });
    vc.run_until_parked();

    vc.simulate_keystrokes("enter");
    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings modal should still be open");
        };
        assert!(modal.editing, "one Enter must enter settings edit mode");
        assert_eq!(view.composer_text(), "keep draft");
    });
}

#[gpui::test]
async fn test_tall_modal_stays_inside_viewport_and_scrolls(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_resize(size(px(480.0), px(360.0)));
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            let mut settings = SettingsModal::default();
            for _ in 0..24 {
                settings.fields.push(SettingField::Text {
                    key: "model.cloudModelId",
                    label: "Model ID",
                    value: "configured-model".into(),
                    cursor: 0,
                    required: true,
                });
            }
            settings.select_group(hex_desktop::ui::modals::SettingsPage::Models);
            view.shell.active_modal = ActiveModal::Settings(settings);
            cx.notify();
        });
    });
    finish_motion(vc, &view);

    // Settings floats as a panel inside the window: it never spills past the
    // viewport, and a long page scrolls inside the panel instead.
    let page = vc.debug_bounds("settings_page").unwrap();
    let list = vc.debug_bounds("settings_list").unwrap();
    assert!(page.left() > px(0.0));
    assert!(page.top() > px(0.0));
    assert!(page.right() < px(480.0));
    assert!(page.bottom() < px(360.0));
    assert!(list.bottom() <= page.bottom());
    assert!(list.size.height < px(24.0 * 52.0));
    let header = vc.debug_bounds("settings_header").unwrap();
    assert!(header.top() >= page.top());
    // Too narrow for labels: the navigation collapses to icons.
    let nav = vc.debug_bounds("settings_navigation").unwrap();
    assert!(nav.size.width < px(80.0));
}

#[gpui::test]
async fn test_header_empty_space_acts_as_a_native_titlebar(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);

    // Home: the titlebar traffic-light gutter and tab drag strip are native
    // window drag regions, so clicking them leaves composer focus and sidebar
    // state untouched.
    let top_bar = vc.debug_bounds("home_top_bar").unwrap();
    let gutter = vc.debug_bounds("app_titlebar_gutter").unwrap();
    let card_drag = vc.debug_bounds("card_top_bar_drag").unwrap();
    let new_tab = vc.debug_bounds("home_new_tab_button").unwrap();
    assert_px_close(gutter.size.height, top_bar.size.height);
    assert!(card_drag.left() >= top_bar.left());
    assert!(card_drag.right() <= new_tab.left() + px(0.5));

    vc.simulate_input("draft");
    vc.simulate_click(gutter.center(), Modifiers::none());
    vc.simulate_click(card_drag.center(), Modifiers::none());
    assert_eq!(snap(vc, &view, |v| v.composer_text().to_string()), "draft");
    assert!(
        focus_state(vc, &view) == (true, false),
        "a titlebar click must leave composer focus alone"
    );
    assert!(!snap(vc, &view, |v| v.shell.sidebar_collapsed));

    // Session: rail gutter + sidebar/card titlebar drag strips preserve focus.
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "titlebar fixture session", |v| {
        last_assistant(v).is_some_and(|assistant| assistant.content == "Hello world")
    });
    let header = vc.debug_bounds("session_header").unwrap();
    let gutter = vc.debug_bounds("app_titlebar_gutter").unwrap();
    let card_drag = vc.debug_bounds("card_top_bar_drag").unwrap();
    let new_tab = vc.debug_bounds("header_new_tab").unwrap();
    assert_px_close(gutter.size.height, header.size.height);
    assert!(card_drag.left() >= header.left());
    assert!(card_drag.right() <= new_tab.left() + px(0.5));

    vc.simulate_click(gutter.center(), Modifiers::none());
    vc.simulate_click(card_drag.center(), Modifiers::none());
    assert_eq!(snap(vc, &view, |v| v.composer_text().to_string()), "");
    assert!(focus_state(vc, &view) == (true, false));
    assert!(!snap(vc, &view, |v| v.shell.sidebar_collapsed));
}

#[gpui::test]
async fn test_nav_history_and_hermes_model_popover(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);

    // 1. Navigate Home -> Session, then Back/Forward in the unified titlebar row.
    vc.simulate_input("First session prompt");
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "session opened", |v| {
        v.shell.active_session_id.is_some()
    });
    let first_sid = snap(vc, &view, |v| v.shell.active_session_id.clone().unwrap());

    click_debug_element(vc, "nav_back");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| v.shell.active_session_id.is_none()));

    click_debug_element(vc, "nav_forward");
    pump_until(vc, &view, "session restored via forward nav", |v| {
        v.shell.active_session_id.as_deref() == Some(first_sid.as_str())
    });

    // 2. Hermes-style model popover renders favorite stars, stripped labels, and reasoning effort submenu.
    let models = vec![
        ModelEntry::new(
            "gpt-6-luna",
            "gpt-6-luna (Custom OpenAI-Compatible Endpoint)",
            "custom",
            false,
        ),
        ModelEntry::new("gemini-4-neon", "Gemini 4 Neon:Free", "custom", false),
    ];
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::ModelPicker(
                ModelPickerModal::new("gpt-6-luna", "custom", models).with_preferences(
                    Default::default(),
                    "xhigh",
                    "https://api.experientiallabs.ai/v1",
                ),
            );
            cx.notify();
        });
    });
    finish_motion(vc, &view);

    // Model picker must open cleanly above `model_pill_button` (continuity without covering the pill).
    let pill_bounds = vc.debug_bounds("model_pill_button").unwrap();
    let picker_card = vc.debug_bounds("modal_card_scroll").unwrap();
    assert!(
        picker_card.bottom() <= pill_bounds.top(),
        "model picker {:?} must open above model pill {:?}",
        picker_card,
        pill_bounds
    );

    click_debug_element(vc, "model_star_0");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| {
        let ActiveModal::ModelPicker(picker) = &v.shell.active_modal else {
            return false;
        };
        picker.is_favorite("gpt-6-luna")
    }));

    // Codex two-stage flow: Models header back-button returns to the Effort selector;
    // clicking an effort updates reasoning_effort cleanly while keeping Effort open;
    // clicking the model name inside Effort returns to the Models list.
    assert!(vc.debug_bounds("model_effort_0").is_none());
    click_debug_element(vc, "model_picker_back_effort");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| matches!(
        &v.shell.active_modal,
        ActiveModal::ModelPicker(picker) if picker.stage == ModelPickerStage::Effort
    )));
    assert!(vc.debug_bounds("model_effort_submenu").is_some());
    assert!(vc.debug_bounds("effort_opt_high").is_some());

    click_debug_element(vc, "effort_opt_high");
    finish_motion(vc, &view);
    assert_eq!(
        snap(vc, &view, |v| v
            .shell
            .composer
            .model_pill
            .reasoning_effort
            .clone()),
        "high"
    );

    // Drag and drop the slider from High onto Low: wherever dropped becomes the effort level.
    let high_center = vc.debug_bounds("effort_opt_high").unwrap().center();
    let low_center = vc.debug_bounds("effort_opt_low").unwrap().center();
    vc.simulate_mouse_down(high_center, MouseButton::Left, Modifiers::none());
    vc.run_until_parked();
    vc.simulate_mouse_move(low_center, Some(MouseButton::Left), Modifiers::none());
    vc.run_until_parked();
    vc.simulate_mouse_up(low_center, MouseButton::Left, Modifiers::none());
    finish_motion(vc, &view);
    assert_eq!(
        snap(vc, &view, |v| v
            .shell
            .composer
            .model_pill
            .reasoning_effort
            .clone()),
        "low"
    );

    click_debug_element(vc, "model_picker_switch_model");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| matches!(
        &v.shell.active_modal,
        ActiveModal::ModelPicker(picker) if picker.stage == ModelPickerStage::Models
    )));
    assert!(vc.debug_bounds("model_picker_list").is_some());

    // 3. Scrolling inside the model picker list must never scroll the chat feed behind it.
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            for i in 0..20 {
                view.shell
                    .feed
                    .add_assistant_message(format!("Message {i}\n\nLine 2\n\nLine 3"));
            }
            cx.notify();
        });
    });
    vc.run_until_parked();
    let feed_scroll_before = vc.read(|app| view.read(app).feed_scroll_top());
    let list_bounds = vc
        .debug_bounds("model_picker_list")
        .expect("mounted model picker list");
    vc.simulate_event(gpui::ScrollWheelEvent {
        position: list_bounds.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-240.0))),
        ..Default::default()
    });
    vc.run_until_parked();
    let feed_scroll_after = vc.read(|app| view.read(app).feed_scroll_top());
    assert_eq!(feed_scroll_before, feed_scroll_after);
}

#[gpui::test]
async fn test_home_centered_composer_and_continue_limit(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_resize(size(px(1280.0), px(900.0)));

    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.sidebar.session_list.sessions = (1..=5)
                .map(|i| {
                    let mut item = SessionItem::new(format!("s{i}"), format!("Recent chat {i}"));
                    item.updated_at =
                        chrono::DateTime::from_timestamp(1_700_000_000 + i as i64 * 100, 0);
                    item
                })
                .collect();
            cx.notify();
        });
    });
    finish_motion(vc, &view);

    // 1. Composer card is vertically centered within the Home viewport when Continue is compact.
    let scroll_bounds = vc.debug_bounds("home_center_scroll").unwrap();
    let composer_bounds = vc.debug_bounds("home_composer_slot").unwrap();
    let scroll_mid_y = scroll_bounds.top() + scroll_bounds.size.height * 0.5;
    let composer_mid_y = composer_bounds.top() + composer_bounds.size.height * 0.5;
    assert_px_close(composer_mid_y, scroll_mid_y);

    // 2. At most 3 recent chats show by default, newest first (s5, s4, s3), plus `+ 2 more`.
    for id in ["continue_s5", "continue_s4", "continue_s3"] {
        assert!(vc.debug_bounds(id).is_some(), "expected recent row {id}");
    }
    for id in ["continue_s2", "continue_s1"] {
        assert!(vc.debug_bounds(id).is_none(), "expected hidden row {id}");
    }
    let collapsed_toggle = vc
        .debug_bounds("continue_more_toggle")
        .expect("collapsed + x more toggle");

    // 3. Clicking `+ 2 more` expands to show the rest; clicking again collapses back to 3.
    click_debug_element(vc, "continue_more_toggle");
    finish_motion(vc, &view);
    for id in [
        "continue_s5",
        "continue_s4",
        "continue_s3",
        "continue_s2",
        "continue_s1",
    ] {
        assert!(vc.debug_bounds(id).is_some(), "expected expanded row {id}");
    }
    let expanded_toggle = vc
        .debug_bounds("continue_more_toggle")
        .expect("expanded Show less toggle");
    assert!(
        expanded_toggle.top() > collapsed_toggle.top(),
        "expanding Continue must shift the toggle down past the newly revealed rows"
    );

    click_debug_element(vc, "continue_more_toggle");
    finish_motion(vc, &view);
    let recollapsed_toggle = vc
        .debug_bounds("continue_more_toggle")
        .expect("re-collapsed + x more toggle");
    assert_px_close(recollapsed_toggle.top(), collapsed_toggle.top());
}

#[gpui::test]
async fn test_connected_sidebar_titlebar_resize_and_right_model_pill(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_resize(size(px(1280.0), px(900.0)));
    finish_motion(vc, &view);

    // 1. Model selector sits on the right near the send icon (attach <- spacer -> model_pill send).
    let attach = vc.debug_bounds("composer_attach").unwrap();
    let model_pill = vc.debug_bounds("model_pill_button").unwrap();
    let send = vc.debug_bounds("composer_send").unwrap();
    assert!(
        model_pill.left() > attach.right() + px(40.0),
        "model pill {:?} must sit on the right away from attach {:?}",
        model_pill,
        attach
    );
    assert!(
        model_pill.right() <= send.left(),
        "model pill {:?} must sit left of send {:?}",
        model_pill,
        send
    );

    // 2. The drawer starts below the window titlebar, beside the icon rail.
    let titlebar = vc
        .debug_bounds("session_header")
        .or_else(|| vc.debug_bounds("home_top_bar"))
        .unwrap();
    let rail = vc.debug_bounds("persistent_icon_rail").unwrap();
    let sidebar = vc.debug_bounds("animated_sidebar").unwrap();
    assert_px_close(rail.left(), px(0.0));
    assert_px_close(rail.top(), titlebar.bottom());
    assert_px_close(sidebar.left(), rail.right());
    assert_px_close(sidebar.top(), titlebar.bottom());

    // 3. Dragging the sidebar divider resizes both the sidebar drawer and its top bar cleanly.
    let handle = vc.debug_bounds("sidebar_resize_handle").unwrap();
    let start = handle.center();
    vc.simulate_mouse_move(start, None, Modifiers::none());
    vc.simulate_mouse_down(start, MouseButton::Left, Modifiers::none());
    vc.simulate_mouse_move(
        point(start.x + px(84.0), start.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    vc.simulate_mouse_up(
        point(start.x + px(84.0), start.y),
        MouseButton::Left,
        Modifiers::none(),
    );
    finish_motion(vc, &view);

    let resized_sidebar = vc.debug_bounds("animated_sidebar").unwrap();
    assert_px_close(
        resized_sidebar.size.width,
        px(380.0 - hex_desktop::ui::sidebar::SIDEBAR_RAIL_WIDTH),
    );
}

#[gpui::test]
async fn test_home_context_dock_below_composer_shows_project_and_branch(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_resize(size(px(1280.0), px(900.0)));
    vc.update(|_, cx| {
        view.update(cx, |view, cx| {
            view.shell.sidebar.has_active_project = true;
            view.shell.sidebar.set_workspace("Hex-App", "app-polish");
            cx.notify();
        });
    });
    finish_motion(vc, &view);

    // Tucked-behind context dock overlaps cleanly below the composer bottom edge,
    // inset past CARD_RADIUS (24px), spans the composer card, with project left
    // and branch right.
    let composer = vc.debug_bounds("home_composer_slot").unwrap();
    let dock = vc.debug_bounds("home_context_dock").unwrap();
    let project = vc.debug_bounds("home_project_dock_button").unwrap();
    let branch = vc.debug_bounds("home_branch_dock_button").unwrap();
    assert!(dock.bottom() > composer.bottom());
    assert!(dock.top() < composer.bottom());
    clear_glow_probe(vc);
    let dock_cards = glow_paints(vc, &view);
    assert_eq!(dock_cards.len(), 1, "one Home composer behind the dock");
    assert_px_close(dock.size.width, dock_cards[0].card.size.width - px(48.0));
    assert!(branch.left() > project.right());
    assert_px_close(project.center().y, branch.center().y);
    assert!(vc.debug_bounds("home_dock_ab_selector").is_none());
}

#[gpui::test]
async fn test_notebooks_sidebar_placement_navigation_and_responsive_panes(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    let nb_tmp = tempfile::TempDir::new().unwrap();
    let work_proj_tmp = tempfile::TempDir::new().unwrap();
    vc.simulate_resize(size(px(1440.0), px(900.0)));
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            // Standalone Notebooks must work cleanly even with zero active work projects.
            view.shell.sidebar.has_active_project = false;
            view.set_notebooks_root_for_test(nb_tmp.path().to_path_buf(), cx);
            cx.notify();
        });
    });
    finish_motion(vc, &view);

    // 1. Notebooks row renders strictly above Teams in the sidebar.
    let nb_btn = vc
        .debug_bounds("feature_notebooks")
        .expect("Notebooks row rendered");
    let teams_btn = vc
        .debug_bounds("feature_teams")
        .expect("Teams row rendered");
    assert!(
        nb_btn.bottom() <= teams_btn.top() + px(0.5),
        "Notebooks ({nb_btn:?}) must sit above Teams ({teams_btn:?})"
    );

    // 2. Clicking Notebooks opens the 3-pane workspace on wide viewports even with no active project.
    click_debug_element(vc, "feature_notebooks");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| v.shell.sidebar.notebooks_active));
    let sources_b = vc
        .debug_bounds("nb_sources_pane")
        .expect("Sources pane rendered");
    let chat_b = vc.debug_bounds("nb_chat_pane").expect("Chat pane rendered");
    let studio_b = vc
        .debug_bounds("nb_studio_pane")
        .expect("Studio pane rendered");
    assert!(sources_b.right() <= chat_b.left() + px(0.5));
    assert!(chat_b.right() <= studio_b.left() + px(0.5));
    assert!(nb_tmp.path().join("index.json").is_file());
    assert!(!work_proj_tmp.path().join(".hex").exists());

    // 3. Compact width switches cleanly to tabbed Sources | Chat | Studio layout.
    vc.simulate_resize(size(px(900.0), px(600.0)));
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("nb_tab_sources").is_some());
    assert!(vc.debug_bounds("nb_tab_chat").is_some());
    assert!(vc.debug_bounds("nb_tab_studio").is_some());
    click_debug_element(vc, "nb_tab_studio");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("nb_studio_pane").is_some());

    // 4. Header back navigation returns to Home cleanly.
    click_debug_element(vc, "nav_back");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| !v.shell.sidebar.notebooks_active));
}

#[gpui::test]
async fn test_notebooks_grounded_chat_citations_save_note_and_shell_cell(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    let nb_tmp = tempfile::TempDir::new().unwrap();
    vc.simulate_resize(size(px(1440.0), px(900.0)));
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.start_backend(cx);
            view.shell.sidebar.has_active_project = false;
            view.set_notebooks_root_for_test(nb_tmp.path().to_path_buf(), cx);
            view.open_notebooks(cx);
        });
    });
    pump_until(vc, &view, "backend connected", |_| {
        state.list_requests.load(Ordering::SeqCst) >= 1
    });
    finish_motion(vc, &view);

    // 1. Add a pasted text source via Notebook UI and verify source appears.
    click_debug_element(vc, "nb_add_paste");
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            use hex_desktop::ui::notebooks::NotebookFocusField;
            view.focus_notebook_field_for_test(NotebookFocusField::PasteTitle, "Token Spec");
            view.focus_notebook_field_for_test(
                NotebookFocusField::PasteBody,
                "Hex Notebooks caches grounded passages locally under .hex/notebooks/.",
            );
            cx.notify();
        });
    });
    click_debug_element(vc, "nb_submit_paste");
    finish_motion(vc, &view);
    assert_eq!(snap(vc, &view, |v| v.notebook_sources_len_for_test()), 1);

    // 2. Ask a grounded question -> creates hidden Notebook ACP session, sends Plan prompt with [1] context.
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            use hex_desktop::ui::notebooks::NotebookFocusField;
            view.focus_notebook_field_for_test(
                NotebookFocusField::ChatInput,
                "Where does Hex Notebooks store data?",
            );
            cx.notify();
        });
    });
    click_debug_element(vc, "nb_chat_send_btn");
    pump_until(vc, &view, "notebook grounded prompt completion", |v| {
        v.notebook_turns_len_for_test() == 2 && !v.notebook_is_generating_for_test()
    });

    let prompts = state.prompt_requests.lock().unwrap().clone();
    assert!(!prompts.is_empty());
    let last_prompt = prompts.last().unwrap();
    assert!(last_prompt["prompt"]
        .as_str()
        .unwrap()
        .contains("Token Spec"));

    // Regular session list remains unpolluted after session/list refresh.
    assert!(snap(vc, &view, |v| v
        .shell
        .sidebar
        .session_list
        .sessions
        .iter()
        .all(
            |s| Some(s.id.as_str()) != v.notebook_acp_session_id_for_test()
        )));

    // 3. Clicking citation chip opens Source Inspector & Save to Note adds a Studio note.
    let turn_id = snap(vc, &view, |v| v.last_notebook_turn_id_for_test().unwrap());
    click_dynamic_debug_element(vc, format!("nb_cite_{turn_id}_1"));
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("nb_source_inspector").is_some());

    click_dynamic_debug_element(vc, format!("nb_save_note_{turn_id}"));
    finish_motion(vc, &view);
    assert_eq!(snap(vc, &view, |v| v.notebook_notes_len_for_test()), 1);

    // 4. Add & run a Shell cell, then save its output as a new Source.
    click_debug_element(vc, "nb_add_sh_cell");
    finish_motion(vc, &view);
    let cell_id = snap(vc, &view, |v| v.last_notebook_cell_id_for_test().unwrap());
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            use hex_desktop::ui::notebooks::NotebookFocusField;
            view.focus_notebook_field_for_test(
                NotebookFocusField::CellCode(cell_id.clone()),
                "echo nb-shell-verified",
            );
            cx.notify();
        });
    });
    click_dynamic_debug_element(vc, format!("nb_cell_run_{cell_id}"));
    pump_until(vc, &view, "shell cell completion", |v| {
        v.notebook_cell_stdout_for_test(&cell_id)
            .is_some_and(|s| s.contains("nb-shell-verified"))
    });
    click_dynamic_debug_element(vc, format!("nb_cell_savesrc_{cell_id}"));
    finish_motion(vc, &view);
    assert_eq!(snap(vc, &view, |v| v.notebook_sources_len_for_test()), 2);

    // 5. Switching work projects never resets/reloads Notebooks or writes .hex/notebooks into project folders.
    let nb_id_before = snap(vc, &view, |v| v.active_notebook_id_for_test().unwrap());
    let proj_a = tempfile::TempDir::new().unwrap();
    let proj_b = tempfile::TempDir::new().unwrap();
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.apply_active_workspace_for_test(proj_a.path().to_path_buf(), cx);
            view.apply_active_workspace_for_test(proj_b.path().to_path_buf(), cx);
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    assert_eq!(
        snap(vc, &view, |v| v.active_notebook_id_for_test().unwrap()),
        nb_id_before
    );
    assert_eq!(snap(vc, &view, |v| v.notebook_sources_len_for_test()), 2);
    assert_eq!(snap(vc, &view, |v| v.notebook_turns_len_for_test()), 2);
    assert_eq!(snap(vc, &view, |v| v.notebook_notes_len_for_test()), 1);
    assert!(!proj_a.path().join(".hex").exists());
    assert!(!proj_b.path().join(".hex").exists());
}

#[gpui::test]
async fn test_extensions_sidebar_placement_page_and_marketplace_search(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    vc.simulate_resize(size(px(1440.0), px(900.0)));
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.start_backend(cx);
        });
    });
    pump_until(vc, &view, "backend connected", |_| {
        state.list_requests.load(Ordering::SeqCst) >= 1
    });
    finish_motion(vc, &view);

    // 1. Extensions row renders below Notebooks and Teams in the sidebar.
    let nb_btn = vc.debug_bounds("feature_notebooks").expect("Notebooks row");
    let teams_btn = vc.debug_bounds("feature_teams").expect("Teams row");
    let ext_btn = vc
        .debug_bounds("feature_extensions")
        .expect("Extensions row rendered");
    assert!(nb_btn.bottom() <= teams_btn.top() + px(0.5));
    assert!(
        teams_btn.bottom() <= ext_btn.top() + px(0.5),
        "Extensions ({ext_btn:?}) must sit below Teams ({teams_btn:?})"
    );

    // 2. Clicking Extensions opens the marketplace-first workspace and auto-fetches entries.
    *state.tools.lock().unwrap() = vec![json!({
        "name": "bash",
        "description": "Execute shell commands in the workspace.",
        "parameters": {"type": "object"},
        "riskClass": "R2"
    })];
    *state.mcp_servers.lock().unwrap() = vec![json!({
        "id": "filesystem",
        "transport": "stdio",
        "command": ["npx", "-y", "@modelcontextprotocol/server-filesystem"],
        "url": "",
        "env": {"ROOT": "/workspace"},
        "scope": "global",
        "registered": true,
        "toolCount": 2,
        "tools": ["read_file", "write_file"]
    })];
    click_debug_element(vc, "feature_extensions");
    pump_until(vc, &view, "extensions marketplace loaded", |v| {
        v.show_extensions_for_test() && v.extensions_marketplace_len_for_test() == 1
    });
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| v.shell.sidebar.extensions_active));
    assert!(vc.debug_bounds("extensions_search").is_some());
    assert!(vc.debug_bounds("extensions_hero").is_some());
    let market_card = vc
        .debug_bounds("marketplace_card_io_example_weather")
        .expect("marketplace tile rendered immediately");
    assert!(market_card.right() <= px(1440.0));

    // 3. Skills tab shows preinstalled built-in skills; Connectors shows live built-in tools.
    click_debug_element(vc, "extensions_tab_Skills");
    finish_motion(vc, &view);
    assert!(vc
        .debug_bounds("runtime_skill_card_builtin_systematic_debugging")
        .is_some());

    click_debug_element(vc, "extensions_tab_Connectors");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("runtime_tool_card_bash").is_some());

    // 3b. Servers tab lists standalone MCP servers from config.yaml and opens the edit form.
    click_debug_element(vc, "extensions_tab_Servers");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("mcp_server_row_filesystem").is_some());
    click_debug_element(vc, "mcp_edit_server");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("mcp_save_server").is_some());
    assert!(vc.debug_bounds("mcp_cancel_edit").is_some());
    click_debug_element(vc, "mcp_cancel_edit");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("mcp_server_row_filesystem").is_some());

    // 4. Installed toggle shows installed view second, and returns cleanly.
    click_debug_element(vc, "extensions_tab_Extensions");
    finish_motion(vc, &view);
    click_debug_element(vc, "extensions_installed_toggle");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("extensions_installed_back").is_some());

    click_debug_element(vc, "extensions_installed_back");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("extensions_hero").is_some());

    // 5. Header back navigation returns cleanly from Extensions page.
    click_debug_element(vc, "nav_back");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| !v.show_extensions_for_test()));
    assert!(snap(vc, &view, |v| !v.shell.sidebar.extensions_active));
}

#[gpui::test]
async fn test_cloud_tasks_page_submits_and_cancels(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);
    vc.simulate_resize(size(px(1440.0), px(900.0)));
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.start_backend(cx);
        });
    });
    pump_until(vc, &view, "backend connected", |_| {
        state.list_requests.load(Ordering::SeqCst) >= 1
    });
    finish_motion(vc, &view);

    // 1. Tasks row sits below Extensions in the sidebar.
    let ext_btn = vc
        .debug_bounds("feature_extensions")
        .expect("Extensions row");
    let tasks_btn = vc.debug_bounds("feature_tasks").expect("Tasks row");
    assert!(
        ext_btn.bottom() <= tasks_btn.top() + px(0.5),
        "Tasks ({tasks_btn:?}) must sit below Extensions ({ext_btn:?})"
    );

    // 2. Signed-out page shows the account gate and never fetches the queue.
    *state.cloud_tasks.lock().unwrap() =
        vec![mock_cloud_task("tsk_running1", "RUNNING", 1_700_000_000u64)];
    click_debug_element(vc, "feature_tasks");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| v.show_tasks_for_test()));
    assert!(snap(vc, &view, |v| v.shell.sidebar.tasks_active));
    assert!(vc.debug_bounds("modal_button_open_account").is_some());
    assert_eq!(state.cloud_task_lists.load(Ordering::SeqCst), 0);

    // 3. A signed-in refresh loads the queue and exposes cancel controls.
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.set_tasks_signed_in_for_test(true);
            view.refresh_tasks_for_test(cx);
        });
    });
    pump_until(vc, &view, "cloud tasks loaded", |v| {
        v.cloud_tasks_for_test().loaded
    });
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("task_row_tsk_running1").is_some());
    assert!(vc.debug_bounds("task_cancel_tsk_running1").is_some());

    // 4. Plain payload URLs are rejected before anything reaches the queue.
    click_debug_element(vc, "modal_button_new_task");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("modal_field_payload_reference").is_some());
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.type_into_tasks_for_test("https://example.com/plain");
            cx.notify();
        });
    });
    let payload = snap(vc, &view, |v| {
        v.cloud_tasks_for_test()
            .draft
            .as_ref()
            .map(|draft| draft.payload_ref.clone())
    });
    assert_eq!(payload.as_deref(), Some("https://example.com/plain"));
    vc.simulate_keystrokes("enter");
    vc.run_until_parked();
    assert_eq!(
        state.cloud_task_submits.lock().unwrap().len(),
        0,
        "plain URLs must not reach the queue"
    );
    let feedback = snap(vc, &view, |v| {
        let view = v.cloud_tasks_for_test();
        (view.error.clone(), view.status.clone())
    });
    assert!(
        feedback.0.is_some(),
        "expected validation feedback, got {feedback:?}"
    );

    // 5. An encrypted reference plus presets submits through the ACP bridge.
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            if let Some(draft) = view.cloud_tasks_for_test_mut().draft.as_mut() {
                draft.payload_ref.clear();
                draft.cursor = 0;
            }
            view.type_into_tasks_for_test("r2://hex/quest.bin");
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    click_debug_element(vc, "tasks_priority_batch");
    click_debug_element(vc, "tasks_wall_1800");
    click_debug_element(vc, "tasks_tokens_500000");
    click_debug_element(vc, "tasks_network_toggle");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| {
        let view = v.cloud_tasks_for_test();
        view.draft.as_ref().is_some_and(|draft| {
            draft.priority == "batch"
                && draft.wall_seconds == 1800
                && draft.max_tokens == 500_000
                && draft.allow_network
        })
    }));
    vc.simulate_keystrokes("enter");
    pump_until(vc, &view, "cloud task submitted", |_| {
        !state.cloud_task_submits.lock().unwrap().is_empty()
    });
    finish_motion(vc, &view);
    let submitted = state.cloud_task_submits.lock().unwrap().clone();
    assert_eq!(
        submitted[0]["encryptedPayloadRef"],
        json!("r2://hex/quest.bin")
    );
    assert_eq!(submitted[0]["priority"], json!("batch"));
    assert_eq!(submitted[0]["maxWallSeconds"], json!(1800));
    assert_eq!(submitted[0]["maxTokens"], json!(500_000));
    assert_eq!(submitted[0]["allowNetwork"], json!(true));
    assert!(snap(vc, &view, |v| v
        .cloud_tasks_for_test()
        .draft
        .is_none()));
    assert!(vc.debug_bounds("task_row_tsk_mock_1").is_some());

    // 6. Cancelling asks for confirmation, then requests cancellation.
    click_debug_element(vc, "task_cancel_tsk_mock_1");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("task_confirm_cancel_tsk_mock_1").is_some());
    click_debug_element(vc, "task_confirm_cancel_tsk_mock_1");
    pump_until(vc, &view, "cloud task cancellation", |_| {
        !state.cloud_task_cancels.lock().unwrap().is_empty()
    });
    finish_motion(vc, &view);
    assert_eq!(state.cloud_task_cancels.lock().unwrap()[0], "tsk_mock_1");
    assert!(snap(vc, &view, |v| {
        v.cloud_tasks_for_test()
            .tasks
            .iter()
            .find(|task| task.task_id == "tsk_mock_1")
            .is_some_and(|task| task.cancel_requested)
    }));

    // 7. Escape closes the page and clears the sidebar state.
    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| !v.show_tasks_for_test()));
    assert!(snap(vc, &view, |v| !v.shell.sidebar.tasks_active));
}

#[gpui::test]
async fn test_review_changes_lists_and_commits_working_tree(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });

    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed");
        output
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Hex Test"]);
    git(&["config", "user.email", "hex@test.local"]);
    std::fs::write(repo.path().join("notes.txt"), "hello world\n").unwrap();

    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            repo.path().to_path_buf(),
            cx,
        )
    });

    vc.dispatch_action(ReviewChanges);
    pump_until(vc, &view, "changes modal loaded", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Changes(modal)
                if !modal.loading
                    && modal.entries.len() == 1
                    && modal.entries[0].path == "notes.txt"
                    && modal.diff.as_deref().is_some_and(|diff| diff.contains("hello world"))
        )
    });
    assert!(snap(vc, &view, |view| match &view.shell.active_modal {
        ActiveModal::Changes(modal) => modal.included_paths() == vec!["notes.txt".to_string()],
        _ => false,
    }));

    finish_motion(vc, &view);
    vc.simulate_input("add notes file");
    finish_motion(vc, &view);
    click_debug_element(vc, "changes_commit");
    pump_until(vc, &view, "commit lands", |view| {
        matches!(view.shell.active_modal, ActiveModal::None) && has_notice(view, "Committed ")
    });

    let log = git(&["log", "--format=%s"]);
    assert_eq!(
        String::from_utf8_lossy(&log.stdout).trim(),
        "add notes file"
    );
    let status = git(&["status", "--porcelain"]);
    assert!(status.stdout.is_empty(), "working tree should be clean");
}

#[gpui::test]
async fn test_review_changes_pin_and_collapse_controls(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });

    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed");
        output
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Hex Test"]);
    git(&["config", "user.email", "hex@test.local"]);
    std::fs::write(repo.path().join("notes.txt"), "hello world\n").unwrap();

    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            repo.path().to_path_buf(),
            cx,
        )
    });

    vc.dispatch_action(ReviewChanges);
    pump_until(vc, &view, "changes modal loaded", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Changes(modal) if !modal.loading && modal.entries.len() == 1
        )
    });
    finish_motion(vc, &view);

    // Collapse keeps the dock mounted but hides the body/footer.
    click_debug_element(vc, "changes_toggle_collapse");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |view| matches!(
        &view.shell.active_modal,
        ActiveModal::Changes(modal) if modal.collapsed
    )));

    click_debug_element(vc, "changes_toggle_collapse");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |view| matches!(
        &view.shell.active_modal,
        ActiveModal::Changes(modal) if !modal.collapsed
    )));

    // Pinned: Escape collapses instead of closing the panel.
    click_debug_element(vc, "changes_toggle_pin");
    finish_motion(vc, &view);
    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |view| matches!(
        &view.shell.active_modal,
        ActiveModal::Changes(modal) if modal.pinned && modal.collapsed
    )));

    // Unpinned: Escape closes it.
    click_debug_element(vc, "changes_toggle_pin");
    finish_motion(vc, &view);
    vc.simulate_keystrokes("escape");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |view| matches!(
        view.shell.active_modal,
        ActiveModal::None
    )));
}

#[gpui::test]
async fn test_workbench_opens_with_shortcut_and_switches_tabs(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });

    let repo = tempfile::tempdir().unwrap();
    std::fs::write(repo.path().join("notes.txt"), "hello\n").unwrap();
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            repo.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|_window, app| {
        view.update(app, |chat, cx| chat.set_show_home_for_test(false, cx));
    });
    finish_motion(vc, &view);

    vc.simulate_keystrokes("secondary-shift-r");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("workbench_tab_files").is_some());
    assert!(vc.debug_bounds("workbench_tab_terminal").is_none());
    assert!(vc.debug_bounds("workbench_resize_handle").is_some());
    let viewport_width = vc.update(|window, _| f32::from(window.viewport_size().width));
    let panel = vc.debug_bounds("workbench_panel").expect("workbench card");
    let panel_width = f32::from(panel.size.width);
    assert!(
        (panel_width / viewport_width - 0.46).abs() < 0.05,
        "workbench should open at ~46% of the viewport: panel={panel_width} viewport={viewport_width}"
    );
    assert!(
        f32::from(panel.origin.x) > viewport_width * 0.45,
        "workbench card should sit on the right: {:?}",
        panel.origin
    );
    // Dragging the divider left widens the panel even though the pointer
    // immediately leaves it for the chat card.
    let handle = vc
        .debug_bounds("workbench_resize_handle")
        .expect("resize handle");
    let grab = handle.center();
    let drop = point(grab.x - px(120.0), grab.y);
    vc.simulate_mouse_down(grab, MouseButton::Left, Modifiers::none());
    vc.simulate_mouse_move(
        point(grab.x - px(60.0), grab.y),
        Some(MouseButton::Left),
        Modifiers::none(),
    );
    vc.simulate_mouse_move(drop, Some(MouseButton::Left), Modifiers::none());
    vc.simulate_mouse_up(drop, MouseButton::Left, Modifiers::none());
    finish_motion(vc, &view);
    let widened = vc.debug_bounds("workbench_panel").expect("workbench card");
    assert!(
        (f32::from(widened.size.width) - panel_width - 120.0).abs() < 2.0,
        "dragging left should widen the panel by the drag distance: {panel_width} -> {widened:?}"
    );
    // A later move without the button does nothing: the drag ended.
    vc.simulate_mouse_move(grab, None, Modifiers::none());
    finish_motion(vc, &view);
    let settled = vc.debug_bounds("workbench_panel").expect("workbench card");
    assert_eq!(settled.size.width, widened.size.width);
    let panel_width = f32::from(settled.size.width);

    let chat_card = vc
        .debug_bounds("main_surface_card")
        .expect("chat surface card");
    assert!(
        f32::from(chat_card.origin.x) > 0.0 && f32::from(chat_card.origin.y) > 0.0,
        "chat should regain its card inset while the workbench is open: {chat_card:?}"
    );

    click_debug_element(vc, "workbench_new_surface");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("workbench_tab_mobile").is_some());
    click_debug_element(vc, "workbench_menu_terminal");
    finish_motion(vc, &view);
    assert!(vc.debug_bounds("workbench_tab_terminal").is_some());
    assert!(vc.debug_bounds("workbench_terminal_output").is_some());

    click_debug_element(vc, "workbench_maximize");
    finish_motion(vc, &view);
    let maximized = vc.debug_bounds("workbench_panel").expect("workbench card");
    assert!(
        f32::from(maximized.size.width) > viewport_width * 0.9,
        "maximize should give the workbench the whole row: {maximized:?}"
    );
    click_debug_element(vc, "workbench_maximize");
    finish_motion(vc, &view);
    let restored = vc.debug_bounds("workbench_panel").expect("workbench card");
    assert!((f32::from(restored.size.width) - panel_width).abs() < 1.0);

    click_debug_element(vc, "workbench_close");
    finish_motion(vc, &view);
}

#[gpui::test]
async fn test_review_changes_stages_and_unstages_files(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });

    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed");
        String::from_utf8_lossy(&output.stdout).to_string()
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Hex Test"]);
    git(&["config", "user.email", "hex@test.local"]);
    std::fs::write(repo.path().join("notes.txt"), "hello world\n").unwrap();

    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            repo.path().to_path_buf(),
            cx,
        )
    });

    vc.dispatch_action(ReviewChanges);
    pump_until(vc, &view, "changes modal loaded", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Changes(modal) if !modal.loading && modal.entries.len() == 1
        )
    });
    finish_motion(vc, &view);

    click_debug_element(vc, "changes_stage_file");
    pump_until(vc, &view, "file staged", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Changes(modal)
                if !modal.busy && modal.entries.iter().any(|entry| entry.staged)
        )
    });
    assert!(git(&["status", "--porcelain"]).starts_with("A  notes.txt"));
    finish_motion(vc, &view);

    click_debug_element(vc, "changes_unstage_file");
    pump_until(vc, &view, "file unstaged", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Changes(modal)
                if !modal.busy && modal.entries.iter().any(|entry| !entry.staged)
        )
    });
    assert!(git(&["status", "--porcelain"]).starts_with("?? notes.txt"));
}

#[gpui::test]
async fn test_checkpoints_capture_and_restore_working_tree(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });

    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed");
        output
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Hex Test"]);
    git(&["config", "user.email", "hex@test.local"]);
    std::fs::write(repo.path().join("notes.txt"), "hello world\n").unwrap();

    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            repo.path().to_path_buf(),
            cx,
        )
    });

    vc.dispatch_action(OpenCheckpoints);
    pump_until(vc, &view, "checkpoints modal loaded", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Checkpoints(modal) if !modal.loading && modal.checkpoints.is_empty()
        )
    });

    finish_motion(vc, &view);
    click_debug_element(vc, "checkpoints_capture");
    pump_until(vc, &view, "checkpoint captured", |view| {
        matches!(
            &view.shell.active_modal,
            ActiveModal::Checkpoints(modal)
                if !modal.busy && modal.checkpoints.len() == 1
        )
    });

    std::fs::write(repo.path().join("notes.txt"), "drifted\n").unwrap();
    std::fs::write(repo.path().join("scratch.txt"), "keep me\n").unwrap();

    finish_motion(vc, &view);
    click_debug_element(vc, "checkpoint_row_0");
    finish_motion(vc, &view);
    click_debug_element(vc, "checkpoint_row_0");
    pump_until(vc, &view, "restore lands", |view| {
        has_notice(view, "Restored workspace")
    });

    assert_eq!(
        std::fs::read_to_string(repo.path().join("notes.txt")).unwrap(),
        "hello world\n"
    );
    assert!(
        repo.path().join("scratch.txt").exists(),
        "untracked files survive a restore"
    );
}

#[gpui::test]
fn test_sidebar_gear_opens_settings_and_footer_opens_account(cx: &mut TestAppContext) {
    cx.update(|cx| {
        init_app(cx);
        cx.set_global(MotionSystem::with_policy(MotionPolicy::new(true)));
    });
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    });
    finish_motion(vc, &view);

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert!(matches!(view.shell.active_modal, ActiveModal::Settings(_)));
    });

    click_debug_element(vc, "settings_close_button");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert!(!view.shell.active_modal.is_open());
    });

    click_debug_element(vc, "sidebar_account_gear");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert!(matches!(view.shell.active_modal, ActiveModal::Account(_)));
    });
}

#[gpui::test]
fn test_settings_model_dropdown_autosave_and_close_button(cx: &mut TestAppContext) {
    let (_rt, view, vc, state) = launch_connected_chat_with_state(cx);

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(
        vc,
        &view,
        "connected settings load",
        |view| matches!(&view.shell.active_modal, ActiveModal::Settings(modal) if !modal.load_failed && modal.revision.is_some()),
    );
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                modal.set_model_catalog(vec![
                    hex_desktop::ui::modals::ModelEntry::new(
                        "claude-sonnet-4-6",
                        "Claude Sonnet 4.6",
                        "anthropic",
                        false,
                    ),
                    hex_desktop::ui::modals::ModelEntry::new(
                        "qwen3-coder:30b",
                        "Qwen 3 Coder 30B",
                        "ollama",
                        true,
                    ),
                ]);
            }
            cx.notify();
        });
    });

    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_dropdown_model.cloudModelId");
    assert!(
        vc.debug_bounds("settings_dropdown_menu_model.cloudModelId")
            .is_some(),
        "cloudModelId dropdown menu should expand"
    );
    click_debug_element(vc, "settings_dropdown_opt_model.cloudModelId_0");
    // Choosing an option saves it straight away.
    pump_until(vc, &view, "dropdown autosave", |view| {
        matches!(&view.shell.active_modal, ActiveModal::Settings(modal)
            if !modal.busy && modal.dirty_count() == 0 && modal.error.is_none())
    });
    {
        let requests = state.config_sets.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(
            requests[0]["updates"],
            json!({"model": {"cloudModelId": "claude-sonnet-4-6"}})
        );
    }
    assert!(vc.debug_bounds("settings_discard_button").is_none());

    click_debug_element(vc, "settings_close_button");
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert!(!view.shell.active_modal.is_open());
    });
}

#[gpui::test]
fn test_settings_dropdown_scroll_does_not_scroll_settings_list(cx: &mut TestAppContext) {
    let (_rt, view, vc, _state) = launch_connected_chat_with_state(cx);

    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    pump_until(
        vc,
        &view,
        "connected settings load",
        |view| matches!(&view.shell.active_modal, ActiveModal::Settings(modal) if !modal.load_failed && modal.revision.is_some()),
    );

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            if let ActiveModal::Settings(modal) = &mut view.shell.active_modal {
                let catalog = (0..16)
                    .map(|i| {
                        hex_desktop::ui::modals::ModelEntry::new(
                            format!("model-{i}"),
                            format!("Model {i}"),
                            "anthropic",
                            false,
                        )
                    })
                    .collect();
                modal.set_model_catalog(catalog);
            }
            cx.notify();
        });
    });

    click_debug_element(vc, "settings_group_models");
    click_debug_element(vc, "settings_dropdown_model.cloudModelId");
    let menu_bounds = vc
        .debug_bounds("settings_dropdown_menu_model.cloudModelId")
        .expect("mounted settings dropdown menu");

    vc.simulate_event(gpui::ScrollWheelEvent {
        position: menu_bounds.center(),
        delta: gpui::ScrollDelta::Pixels(gpui::point(px(0.0), px(-160.0))),
        ..Default::default()
    });
    vc.run_until_parked();

    snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should remain open");
        };
        assert!(
            modal.dropdown_scroll_offset().y < px(0.0),
            "dropdown should scroll vertically, got {:?}",
            modal.dropdown_scroll_offset()
        );
        assert_eq!(
            modal.list_scroll_offset().y,
            px(0.0),
            "parent settings list must not scroll when scrolling inside a dropdown"
        );
    });
}

#[gpui::test]
fn test_sidebar_hides_chat_drawer_on_non_chat_pages_and_animates_folders(cx: &mut TestAppContext) {
    let (_rt, view, vc, _state) = launch_connected_chat_with_state(cx);
    finish_motion(vc, &view);

    // Chats page shows both the 48px icon rail and the chat history drawer.
    let rail = vc
        .debug_bounds("persistent_icon_rail")
        .expect("rail rendered on chats page");
    assert_eq!(
        rail.size.width,
        px(hex_desktop::ui::sidebar::SIDEBAR_RAIL_WIDTH)
    );
    let chat_drawer = vc
        .debug_bounds("animated_sidebar")
        .expect("chat drawer rendered on chats page");
    assert!(chat_drawer.size.width > px(180.0));
    assert!(vc.debug_bounds("sidebar_new_chat").is_some());

    // Switching to Extensions hides the chat history drawer and leaves only the 48px rail.
    click_debug_element(vc, "feature_extensions");
    finish_motion(vc, &view);
    let rail_only = vc
        .debug_bounds("persistent_icon_rail")
        .expect("rail rendered on extensions page");
    assert_eq!(
        rail_only.size.width,
        px(hex_desktop::ui::sidebar::SIDEBAR_RAIL_WIDTH)
    );
    assert_px_close(
        vc.debug_bounds("main_surface_card").unwrap().left(),
        rail_only.right(),
    );
    assert!(snap(vc, &view, |v| !v.shell.sidebar.is_chats_mode()));
    assert!(vc.debug_bounds("sidebar_account_footer_settings").is_some());

    // Returning to Chats restores the chat drawer.
    click_debug_element(vc, "sidebar_rail_chats");
    finish_motion(vc, &view);
    let restored = vc
        .debug_bounds("animated_sidebar")
        .expect("chat drawer restored on chats page");
    assert!(restored.size.width > px(180.0));
    assert!(vc.debug_bounds("sidebar_new_chat").is_some());

    // Folder collapse and open animate via MotionSystem into folder_open_progress.
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.sidebar.projects = vec![hex_desktop::ui::sidebar::SidebarProject {
                id: "p1".into(),
                name: "Hex-App".into(),
                path: "/tmp/Hex-App".into(),
                stack: "rust".into(),
                is_cloud: false,
            }];
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert_eq!(
            view.shell
                .sidebar
                .folder_open_progress
                .get("/tmp/Hex-App")
                .copied(),
            Some(1.0)
        );
    });

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell
                .sidebar
                .collapsed_projects
                .insert("/tmp/Hex-App".into());
            cx.notify();
        });
    });
    finish_motion(vc, &view);
    snap(vc, &view, |view| {
        assert_eq!(
            view.shell
                .sidebar
                .folder_open_progress
                .get("/tmp/Hex-App")
                .copied(),
            Some(0.0)
        );
    });
}

#[gpui::test]
async fn test_sidebar_chatgpt_switcher_bell_search_and_anchored_popover(cx: &mut TestAppContext) {
    let (_rt, view, vc, _state) = launch_connected_chat_with_state(cx);
    finish_motion(vc, &view);

    let switcher = vc
        .debug_bounds("sidebar_agent_pill")
        .expect("agent switcher rendered");
    let bell = vc
        .debug_bounds("sidebar_notifications")
        .expect("notification bell beside switcher");
    let search = vc
        .debug_bounds("sidebar_search")
        .expect("search button beside bell");
    let new_chat = vc
        .debug_bounds("sidebar_new_chat")
        .expect("new chat row below switcher row");

    // ChatGPT layout: [HEX v] ... [bell] [search] on one row above [New chat].
    assert!(switcher.right() <= bell.left());
    assert!(bell.right() <= search.left());
    assert!((switcher.center().y - bell.center().y).abs() < px(6.0));
    assert!((bell.center().y - search.center().y).abs() < px(6.0));
    assert!(new_chat.top() >= switcher.bottom());

    // Clicking the switcher opens the popover anchored directly beneath it.
    click_debug_element(vc, "sidebar_agent_pill");
    finish_motion(vc, &view);
    let popover = vc
        .debug_bounds("agent_picker_modal")
        .expect("agent switcher popover opened");
    assert!(popover.top() >= switcher.bottom());
    assert!((popover.left() - switcher.left()).abs() <= px(4.0));

    // Clicking outside the popover (even over the trigger) dismisses it without re-opening.
    click_debug_element(vc, "sidebar_agent_pill");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| matches!(
        v.shell.active_modal,
        ActiveModal::None
    )));

    // Clicking Search expands the inline sidebar search across the header row
    // instead of opening the global session-search modal.
    click_debug_element(vc, "sidebar_search");
    finish_motion(vc, &view);
    let bar = vc
        .debug_bounds("sidebar_search_bar")
        .expect("inline sidebar search bar expanded");
    let close = vc
        .debug_bounds("sidebar_search_close")
        .expect("inline sidebar search exposes a close control");
    assert!(bar.size.width >= search.right() - switcher.left());
    assert!(close.right() <= bar.right());
    assert!(snap(vc, &view, |v| {
        v.shell.sidebar.search_open
            && v.shell.sidebar.search_query.is_empty()
            && matches!(v.shell.active_modal, ActiveModal::None)
    }));

    // The close control collapses back to the normal header row.
    click_debug_element(vc, "sidebar_search_close");
    finish_motion(vc, &view);
    assert!(snap(vc, &view, |v| !v.shell.sidebar.search_open));
}

#[gpui::test]
async fn test_settings_rows_stay_inside_their_cards(cx: &mut TestAppContext) {
    let (_rt, view, vc) = launch_connected_chat(cx);
    vc.simulate_resize(size(px(1440.0), px(900.0)));
    click_debug_element(vc, "sidebar_account_footer_settings");
    finish_motion(vc, &view);
    click_debug_element(vc, "settings_group_appearance");
    let rows = snap(vc, &view, |view| {
        let ActiveModal::Settings(modal) = &view.shell.active_modal else {
            panic!("settings should be open");
        };
        modal
            .fields
            .iter()
            .enumerate()
            .filter(|(_, field)| {
                ["desktop.theme", "desktop.density", "desktop.text_size"].contains(&field.key())
            })
            .map(|(index, _)| index)
            .collect::<Vec<_>>()
    });
    assert!(!rows.is_empty());
    let list = vc.debug_bounds("settings_list").unwrap();
    let midnight = vc.debug_bounds("settings_theme_card_midnight").unwrap();
    for index in rows {
        let piece_selector: &'static str =
            Box::leak(format!("settings_card_piece_{index}").into_boxed_str());
        let label_selector: &'static str =
            Box::leak(format!("settings_row_label_{index}").into_boxed_str());
        let piece = vc.debug_bounds(piece_selector).unwrap();
        let label = vc.debug_bounds(label_selector).unwrap();
        assert!(piece.left() >= list.left() && piece.right() <= list.right());
        assert!(label.left() >= piece.left() && label.right() <= piece.right());
        let row_selector: &'static str =
            Box::leak(format!("settings_row_{index}").into_boxed_str());
        if let Some(row) = vc.debug_bounds(row_selector) {
            assert!(row.right() <= piece.right() + px(0.5));
        }
    }
    assert!(midnight.right() <= list.right());
}
