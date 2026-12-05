//! Wire-level tests against a scripted ACP agent over in-memory pipes.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use acp_client::{
    AcpClient, AgentCapabilities, ClientConfig, PermissionOutcome, SessionUpdate, StopReason,
};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const PERMISSION_ID: u64 = 900;

#[derive(Default)]
struct AgentLog {
    methods: Vec<String>,
    permission_outcomes: Vec<Value>,
    unknown_method_errors: Vec<Value>,
}

struct MockAgent {
    log: Arc<Mutex<AgentLog>>,
    load_session: bool,
    /// Send a request for a method the client never advertised.
    probe_unknown_method: bool,
}

impl MockAgent {
    fn new(load_session: bool) -> Self {
        Self {
            log: Arc::new(Mutex::new(AgentLog::default())),
            load_session,
            probe_unknown_method: false,
        }
    }

    fn with_unknown_probe(mut self) -> Self {
        self.probe_unknown_method = true;
        self
    }

    async fn serve<R, W>(self, reader: R, mut writer: W)
    where
        R: tokio::io::AsyncRead + Unpin,
        W: tokio::io::AsyncWrite + Unpin,
    {
        let mut lines = BufReader::new(reader).lines();
        let mut prompt_request: Option<Value> = None;
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if frame.get("method").is_none() {
                // Response from the client (permission decision / error).
                if frame["id"] == json!(PERMISSION_ID) {
                    if let Some(outcome) = frame.get("result").and_then(|r| r.get("outcome")) {
                        self.log
                            .lock()
                            .unwrap()
                            .permission_outcomes
                            .push(outcome.clone());
                        let cancelled = outcome == "cancelled";
                        if let Some(prompt) = prompt_request.take() {
                            write_frame(
                                &mut writer,
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": prompt["id"],
                                    "result": {
                                        "stopReason": if cancelled { "cancelled" } else { "end_turn" }
                                    }
                                }),
                            )
                            .await;
                        }
                    } else if let Some(error) = frame.get("error") {
                        self.log
                            .lock()
                            .unwrap()
                            .unknown_method_errors
                            .push(error.clone());
                    }
                } else if let Some(error) = frame.get("error") {
                    self.log
                        .lock()
                        .unwrap()
                        .unknown_method_errors
                        .push(error.clone());
                }
                continue;
            }

            let method = frame["method"].as_str().unwrap_or_default().to_string();
            self.log.lock().unwrap().methods.push(method.clone());
            let id = frame.get("id").cloned();
            match method.as_str() {
                "initialize" => {
                    let response = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "protocolVersion": 1,
                            "agentCapabilities": {
                                "loadSession": self.load_session,
                                "promptCapabilities": { "image": false }
                            },
                            "agentInfo": { "name": "mock-acp", "version": "0.0.1" },
                            "authMethods": [{ "id": "login", "name": "Log in" }]
                        }
                    });
                    write_frame(&mut writer, response).await;
                    if self.probe_unknown_method {
                        write_frame(
                            &mut writer,
                            json!({
                                "jsonrpc": "2.0",
                                "id": 77,
                                "method": "fs/read_text_file",
                                "params": { "sessionId": "sess_1", "path": "/etc/passwd" }
                            }),
                        )
                        .await;
                    }
                }
                "session/new" => {
                    assert!(frame["params"]["cwd"].is_string());
                    assert!(frame["params"]["mcpServers"].is_array());
                    write_frame(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "sessionId": "sess_1",
                                "modes": {
                                    "currentModeId": "default",
                                    "availableModes": [
                                        { "id": "default", "name": "Default" }
                                    ]
                                }
                            }
                        }),
                    )
                    .await;
                }
                "session/load" => {
                    write_frame(
                        &mut writer,
                        json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    )
                    .await;
                }
                "session/set_mode" => {
                    write_frame(
                        &mut writer,
                        json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    )
                    .await;
                }
                "session/prompt" => {
                    assert_eq!(frame["params"]["prompt"][0]["type"], "text");
                    let session_id = frame["params"]["sessionId"].clone();
                    for update in [
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "Hel" }
                        }),
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": "lo" }
                        }),
                        json!({
                            "sessionUpdate": "plan",
                            "entries": [{ "content": "ship it", "status": "in_progress" }]
                        }),
                        json!({
                            "sessionUpdate": "tool_call",
                            "toolCallId": "t1",
                            "title": "Run tests",
                            "kind": "execute",
                            "status": "pending"
                        }),
                        json!({ "sessionUpdate": "some_future_update" }),
                    ] {
                        write_frame(
                            &mut writer,
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": { "sessionId": session_id, "update": update }
                            }),
                        )
                        .await;
                    }
                    prompt_request = Some(frame.clone());
                    write_frame(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "id": PERMISSION_ID,
                            "method": "session/request_permission",
                            "params": {
                                "sessionId": session_id,
                                "toolCall": { "toolCallId": "t1", "title": "Run tests" },
                                "options": [
                                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                                    { "optionId": "allow-always", "name": "Always", "kind": "allow_always" },
                                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                                ]
                            }
                        }),
                    )
                    .await;
                }
                "session/cancel" => {
                    // Notifications carry no id and expect no response.
                    assert!(id.is_none());
                }
                other => panic!("unexpected client method {other}"),
            }
        }
    }
}

async fn write_frame<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, value: Value) {
    let mut line = serde_json::to_string(&value).unwrap();
    line.push('\n');
    writer.write_all(line.as_bytes()).await.unwrap();
    writer.flush().await.unwrap();
}

fn connect(agent: MockAgent) -> (AcpClient, Arc<Mutex<AgentLog>>) {
    let (client_read, server_write) = tokio::io::duplex(64 * 1024);
    let (server_read, client_write) = tokio::io::duplex(64 * 1024);
    let log = Arc::clone(&agent.log);
    tokio::spawn(agent.serve(server_read, server_write));
    let client = AcpClient::from_streams(client_read, client_write, ClientConfig::default());
    (client, log)
}

#[tokio::test]
async fn full_turn_streams_text_plan_and_tool_calls_then_asks_permission() {
    let (client, log) = connect(MockAgent::new(true));
    let mut updates = client.subscribe_updates();
    let mut permissions = client.subscribe_permissions();

    let handshake = client.initialize().await.unwrap();
    assert_eq!(handshake.protocol_version, 1);
    assert!(handshake.agent_capabilities.load_session);
    assert_eq!(handshake.agent_info.unwrap().name, "mock-acp");
    assert_eq!(handshake.auth_methods.len(), 1);

    let session = client
        .new_session(Path::new("/tmp/workspace"))
        .await
        .unwrap();
    assert_eq!(session.session_id, "sess_1");
    assert_eq!(session.modes.unwrap().available_modes[0].id, "default");

    let prompt = tokio::spawn({
        let client = client.clone();
        async move { client.prompt("sess_1", "hello").await }
    });

    let mut text = String::new();
    let mut saw_plan = false;
    let mut saw_tool_call = false;
    let mut saw_unknown = false;
    // Exactly the five updates the agent scripted (unknown variants included).
    for _ in 0..5 {
        let notification = tokio::time::timeout(Duration::from_secs(5), updates.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(notification.session_id, "sess_1");
        match notification.update {
            SessionUpdate::AgentMessageChunk { text: chunk } => text.push_str(&chunk),
            SessionUpdate::Plan { entries } => {
                assert_eq!(entries[0].content, "ship it");
                saw_plan = true;
            }
            SessionUpdate::ToolCall(call) => {
                assert_eq!(call.tool_call_id, "t1");
                assert_eq!(call.title, "Run tests");
                saw_tool_call = true;
            }
            SessionUpdate::Unknown { kind } => {
                assert_eq!(kind, "some_future_update");
                saw_unknown = true;
            }
            other => panic!("unexpected update {other:?}"),
        }
    }
    assert_eq!(text, "Hello");
    assert!(saw_plan && saw_tool_call && saw_unknown);

    let request = tokio::time::timeout(Duration::from_secs(5), permissions.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.request_id, PERMISSION_ID);
    assert_eq!(request.session_id, "sess_1");
    assert_eq!(request.options[0].kind, "allow_once");

    client
        .respond_permission(
            request.request_id,
            PermissionOutcome::Selected {
                option_id: "allow-once".to_string(),
            },
        )
        .unwrap();

    let response = tokio::time::timeout(Duration::from_secs(5), prompt)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(response.stop_reason, Some(StopReason::EndTurn));
    assert_eq!(
        log.lock().unwrap().permission_outcomes,
        vec![json!("selected")]
    );
    let methods = log.lock().unwrap().methods.clone();
    assert_eq!(methods, vec!["initialize", "session/new", "session/prompt"]);
}

#[tokio::test]
async fn unadvertised_server_requests_are_refused_with_method_not_found() {
    let (client, log) = connect(MockAgent::new(true).with_unknown_probe());
    let mut closed = client.subscribe_closed();
    let _ = client.initialize().await.unwrap();
    // The agent probes `fs/read_text_file`; the client must answer -32601
    // rather than silently hanging the agent.
    for _ in 0..20 {
        if !log.lock().unwrap().unknown_method_errors.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let errors = log.lock().unwrap().unknown_method_errors.clone();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["code"], -32601);
    assert!(!client.is_closed(), "transport stays open");
    assert!(closed.try_recv().is_err());
}

#[tokio::test]
async fn cancel_answers_pending_permission_as_cancelled() {
    let (client, log) = connect(MockAgent::new(true));
    let mut permissions = client.subscribe_permissions();
    let _ = client.initialize().await.unwrap();
    let _ = client
        .new_session(Path::new("/tmp/workspace"))
        .await
        .unwrap();

    let prompt = tokio::spawn({
        let client = client.clone();
        async move { client.prompt("sess_1", "hello").await }
    });
    let request = tokio::time::timeout(Duration::from_secs(5), permissions.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.session_id, "sess_1");

    client.cancel("sess_1").await.unwrap();
    let response = tokio::time::timeout(Duration::from_secs(5), prompt)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(response.stop_reason, Some(StopReason::Cancelled));
    assert_eq!(
        log.lock().unwrap().permission_outcomes,
        vec![json!("cancelled")]
    );
    // Answering twice is rejected, not silently accepted.
    assert!(client
        .respond_permission(
            request.request_id,
            PermissionOutcome::Selected {
                option_id: "allow-once".into()
            }
        )
        .is_err());
}

#[tokio::test]
async fn resume_is_refused_before_it_is_sent_when_load_session_is_not_advertised() {
    let (client, log) = connect(MockAgent::new(false));
    let _ = client.initialize().await.unwrap();
    let err = client
        .load_session("sess_old", Path::new("/tmp/workspace"))
        .await
        .expect_err("agent never advertised loadSession");
    assert!(err.to_string().contains("loadSession"));
    assert!(
        log.lock().unwrap().methods.is_empty()
            || !log
                .lock()
                .unwrap()
                .methods
                .contains(&"session/load".to_string())
    );
}

#[tokio::test]
async fn load_session_round_trips_when_advertised() {
    let (client, _log) = connect(MockAgent::new(true));
    let _ = client.initialize().await.unwrap();
    let loaded = client
        .load_session("sess_old", Path::new("/tmp/workspace"))
        .await
        .unwrap();
    assert_eq!(loaded.session_id, "sess_old");
}

#[tokio::test]
async fn closed_transport_fails_pending_requests() {
    let (client_read, server_write) = tokio::io::duplex(4096);
    let (server_read, client_write) = tokio::io::duplex(4096);
    drop(server_read);
    let client = AcpClient::from_streams(client_read, client_write, ClientConfig::default());
    let mut closed = client.subscribe_closed();
    drop(server_write);
    tokio::time::timeout(Duration::from_secs(5), closed.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(client.is_closed());
    let err = client
        .new_session(Path::new("/tmp"))
        .await
        .expect_err("transport closed");
    assert!(err.to_string().contains("closed"));
}

#[tokio::test]
async fn capabilities_start_empty_until_the_handshake() {
    let (client, _log) = connect(MockAgent::new(true));
    assert!(client.agent_capabilities().is_none());
    let _ = client.initialize().await.unwrap();
    let caps: AgentCapabilities = client.agent_capabilities().unwrap();
    assert!(caps.load_session);
    assert!(!caps.prompt_capabilities.image);
}

#[tokio::test]
async fn streaming_updates_extend_prompt_idle_timeout() {
    let (client_read, mut server_write) = tokio::io::duplex(64 * 1024);
    let (server_read, client_write) = tokio::io::duplex(64 * 1024);
    tokio::spawn(async move {
        let mut lines = BufReader::new(server_read).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            let id = frame.get("id").cloned();
            match frame["method"].as_str().unwrap_or_default() {
                "initialize" => {
                    write_frame(
                        &mut server_write,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "protocolVersion": 1,
                                "agentCapabilities": { "loadSession": false }
                            }
                        }),
                    )
                    .await;
                }
                "session/new" => {
                    write_frame(
                        &mut server_write,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "sessionId": "sess_long" }
                        }),
                    )
                    .await;
                }
                "session/prompt" => {
                    // Total duration (~175ms) exceeds the 80ms idle timeout,
                    // proving streaming updates keep the turn alive.
                    for _ in 0..5 {
                        tokio::time::sleep(Duration::from_millis(35)).await;
                        write_frame(
                            &mut server_write,
                            json!({
                                "jsonrpc": "2.0",
                                "method": "session/update",
                                "params": {
                                    "sessionId": "sess_long",
                                    "update": {
                                        "sessionUpdate": "agent_message_chunk",
                                        "content": { "type": "text", "text": "." }
                                    }
                                }
                            }),
                        )
                        .await;
                    }
                    write_frame(
                        &mut server_write,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "stopReason": "end_turn" }
                        }),
                    )
                    .await;
                }
                _ => {}
            }
        }
    });
    let client = AcpClient::from_streams(
        client_read,
        client_write,
        ClientConfig {
            request_timeout: Duration::from_millis(80),
            turn_timeout: Duration::from_secs(2),
            ..ClientConfig::default()
        },
    );
    client.initialize().await.unwrap();
    let session = client.new_session(Path::new("/tmp/ws")).await.unwrap();
    let res = client
        .prompt(&session.session_id, "slow stream")
        .await
        .expect("streaming updates should extend idle timeout");
    assert_eq!(res.stop_reason, Some(StopReason::EndTurn));
}
