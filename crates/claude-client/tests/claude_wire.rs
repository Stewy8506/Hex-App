//! Wire-level tests against a scripted `claude` stream-json peer.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use claude_client::{
    ClaudeClient, ClaudeClientConfig, ContentBlock, PermissionDecision, ServerEvent,
};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Default)]
struct Log {
    frames: Vec<Value>,
}

struct MockCli {
    log: Arc<Mutex<Log>>,
}

impl MockCli {
    fn new() -> Self {
        Self {
            log: Arc::new(Mutex::new(Log::default())),
        }
    }

    async fn serve<R, W>(self, reader: R, mut writer: W)
    where
        R: tokio::io::AsyncRead + Unpin,
        W: tokio::io::AsyncWrite + Unpin,
    {
        let mut lines = BufReader::new(reader).lines();
        let mut turns = 0usize;
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            self.log.lock().unwrap().frames.push(frame.clone());
            match frame["type"].as_str().unwrap_or_default() {
                "user" => {
                    turns += 1;
                    if turns > 1 {
                        // Later turns only produce a result line.
                        write(&mut writer, result("success", false, "ok")).await;
                        continue;
                    }
                    write(&mut writer, init()).await;
                    // Partial text deltas.
                    for piece in ["pong", " from claude"] {
                        write(
                            &mut writer,
                            json!({
                                "type": "stream_event",
                                "session_id": "sess_1",
                                "event": {
                                    "type": "content_block_delta",
                                    "index": 0,
                                    "delta": { "type": "text_delta", "text": piece }
                                }
                            }),
                        )
                        .await;
                    }
                    // Complete assistant message carrying a tool call.
                    write(
                        &mut writer,
                        json!({
                            "type": "assistant",
                            "session_id": "sess_1",
                            "message": {
                                "model": "claude-sonnet-5-5",
                                "content": [
                                    { "type": "text", "text": "pong from claude" },
                                    { "type": "tool_use", "id": "toolu_1", "name": "Bash",
                                      "input": { "command": "cargo test" } }
                                ]
                            }
                        }),
                    )
                    .await;
                    // Permission prompt; the answer arrives as a control_response.
                    write(
                        &mut writer,
                        json!({
                            "type": "control_request",
                            "request_id": "perm_1",
                            "request": {
                                "subtype": "can_use_tool",
                                "tool_name": "Bash",
                                "input": { "command": "cargo test" },
                                "description": "Run the test suite",
                                "permission_suggestions": [{ "type": "setMode", "mode": "acceptEdits" }]
                            }
                        }),
                    )
                    .await;
                }
                "control_response" => {
                    write(
                        &mut writer,
                        json!({
                            "type": "user",
                            "session_id": "sess_1",
                            "message": {
                                "role": "user",
                                "content": [{
                                    "type": "tool_result",
                                    "tool_use_id": "toolu_1",
                                    "content": [{ "type": "text", "text": "all green" }],
                                    "is_error": false
                                }]
                            }
                        }),
                    )
                    .await;
                    write(&mut writer, result("success", false, "pong from claude")).await;
                }
                "control_request" => {
                    let request_id = frame["request_id"].as_str().unwrap_or_default();
                    write(
                        &mut writer,
                        json!({
                            "type": "control_response",
                            "response": { "subtype": "success", "request_id": request_id }
                        }),
                    )
                    .await;
                }
                _ => {}
            }
        }
    }
}

fn init() -> Value {
    json!({
        "type": "system",
        "subtype": "init",
        "session_id": "sess_1",
        "model": "claude-sonnet-5-5",
        "permissionMode": "default",
        "cwd": "/tmp/ws",
        "tools": ["Bash", "Read", "Edit"],
        "mcp_servers": [],
        "claude_code_version": "2.1.314"
    })
}

fn result(subtype: &str, is_error: bool, text: &str) -> Value {
    json!({
        "type": "result",
        "subtype": subtype,
        "is_error": is_error,
        "result": text,
        "session_id": "sess_1",
        "total_cost_usd": 0.01,
        "num_turns": 1,
        "stop_reason": "end_turn"
    })
}

async fn write<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, value: Value) {
    let mut line = serde_json::to_string(&value).unwrap();
    line.push('\n');
    writer.write_all(line.as_bytes()).await.unwrap();
    writer.flush().await.unwrap();
}

/// Wait until the peer has logged a matching frame.
async fn wait_for_frame(log: &Arc<Mutex<Log>>, pred: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..500 {
        if let Some(frame) = log
            .lock()
            .unwrap()
            .frames
            .iter()
            .find(|frame| pred(frame))
            .cloned()
        {
            return frame;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("expected frame never arrived");
}

fn connect(server: MockCli) -> (ClaudeClient, Arc<Mutex<Log>>) {
    let (client_read, server_write) = tokio::io::duplex(64 * 1024);
    let (server_read, client_write) = tokio::io::duplex(64 * 1024);
    let log = Arc::clone(&server.log);
    tokio::spawn(server.serve(server_read, server_write));
    let client =
        ClaudeClient::from_streams(client_read, client_write, ClaudeClientConfig::default());
    (client, log)
}

#[tokio::test]
async fn a_turn_streams_deltas_tools_and_permissions() {
    let (client, log) = connect(MockCli::new());
    let mut events = client.subscribe_events();
    let mut permissions = client.subscribe_permissions();
    let mut results = client.subscribe_results();

    client.send_user_text("ping").await.unwrap();

    let mut saw_init = false;
    let mut deltas = String::new();
    let mut saw_tool = false;
    loop {
        if saw_init && saw_tool {
            break;
        }
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        match event {
            ServerEvent::SessionStarted(init) => {
                assert_eq!(init.session_id, "sess_1");
                assert_eq!(init.permission_mode.as_deref(), Some("default"));
                assert!(init.tools.contains(&"Bash".to_string()));
                saw_init = true;
            }
            ServerEvent::TextDelta { text } => deltas.push_str(&text),
            // Partial messages are on, so no full-text duplicate is emitted.
            ServerEvent::AssistantText { text } => panic!("duplicate text {text}"),
            ServerEvent::ToolUse { id, name, input } => {
                assert_eq!(id, "toolu_1");
                assert_eq!(name, "Bash");
                assert_eq!(input["command"], "cargo test");
                saw_tool = true;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert!(saw_init);
    assert_eq!(deltas, "pong from claude");
    assert!(saw_tool);

    let request = tokio::time::timeout(Duration::from_secs(5), permissions.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.request_id, "perm_1");
    assert_eq!(request.tool_name, "Bash");
    assert_eq!(request.summary(), "cargo test");
    assert_eq!(request.description.as_deref(), Some("Run the test suite"));

    client
        .respond_permission("perm_1", PermissionDecision::Allow)
        .await
        .unwrap();

    // Tool result, then the turn's result line.
    let mut tool_output = None;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        match event {
            ServerEvent::ToolResult {
                tool_use_id,
                content,
                is_error,
            } => {
                assert_eq!(tool_use_id, "toolu_1");
                assert!(!is_error);
                tool_output = Some(ContentBlock::tool_result_text(&content));
            }
            ServerEvent::AssistantText { .. } | ServerEvent::TextDelta { .. } => {}
            ServerEvent::Result(result) => {
                assert_eq!(result.subtype, "success");
                assert_eq!(result.error_text(), None);
                break;
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert_eq!(tool_output.as_deref(), Some("all green"));

    let completed = tokio::time::timeout(Duration::from_secs(5), results.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.num_turns, Some(1));

    // The allow response echoes the tool input back to the CLI.
    let response = wait_for_frame(&log, |frame| frame["type"] == "control_response").await;
    assert_eq!(response["response"]["request_id"], "perm_1");
    assert_eq!(response["response"]["response"]["behavior"], "allow");
    assert_eq!(
        response["response"]["response"]["updatedInput"]["command"],
        "cargo test"
    );

    // A second turn reuses the same process.
    client.send_user_text("again").await.unwrap();
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(event, ServerEvent::Result(_)));
    assert!(!client.is_closed());
}

#[tokio::test]
async fn deny_sends_a_denial_without_widening_authority() {
    let (client, log) = connect(MockCli::new());
    let mut permissions = client.subscribe_permissions();
    client.send_user_text("ping").await.unwrap();
    let request = tokio::time::timeout(Duration::from_secs(5), permissions.recv())
        .await
        .unwrap()
        .unwrap();
    client
        .respond_permission(&request.request_id, PermissionDecision::Deny)
        .await
        .unwrap();
    let response = wait_for_frame(&log, |frame| frame["type"] == "control_response").await;
    assert_eq!(response["response"]["response"]["behavior"], "deny");
    assert!(response["response"]["response"]
        .get("updatedInput")
        .is_none());
    // Unknown ids are refused rather than answered blindly.
    assert!(client
        .respond_permission("perm_unknown", PermissionDecision::Allow)
        .await
        .is_err());
}

#[tokio::test]
async fn interrupt_is_acknowledged_by_the_cli() {
    let (client, log) = connect(MockCli::new());
    // The mock acknowledges the control request, so this only returns on ack.
    client.interrupt().await.unwrap();
    let frame = wait_for_frame(&log, |frame| frame["request"]["subtype"] == "interrupt").await;
    assert_eq!(frame["type"], "control_request");
}

#[tokio::test]
async fn junk_and_unknown_lines_do_not_break_the_stream() {
    let (client, _writer) = {
        let (client_read, mut server_write) = tokio::io::duplex(4096);
        let (_server_read, client_write) = tokio::io::duplex(4096);
        tokio::spawn(async move {
            server_write.write_all(b"not json at all\n").await.unwrap();
            server_write
                .write_all(b"{\"type\":\"mystery\"}\n")
                .await
                .unwrap();
            let line = serde_json::to_string(&result("success", false, "done")).unwrap();
            server_write
                .write_all(format!("{line}\n").as_bytes())
                .await
                .unwrap();
            server_write.flush().await.unwrap();
            // Keep the write end open so the reader stays live.
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let client =
            ClaudeClient::from_streams(client_read, client_write, ClaudeClientConfig::default());
        (client, ())
    };
    let mut results = client.subscribe_results();
    let completed = tokio::time::timeout(Duration::from_secs(5), results.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.result.as_deref(), Some("done"));
    assert!(!client.is_closed());
}

#[tokio::test]
async fn closing_the_transport_fails_writes_and_reports_closed() {
    let (client_read, server_write) = tokio::io::duplex(4096);
    let (server_read, client_write) = tokio::io::duplex(4096);
    drop(server_read);
    drop(server_write);
    let client =
        ClaudeClient::from_streams(client_read, client_write, ClaudeClientConfig::default());
    let mut closed = client.subscribe_closed();
    tokio::time::timeout(Duration::from_secs(5), closed.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(client.is_closed());
    assert!(client.send_user_text("hi").await.is_err());
}

#[tokio::test]
async fn permission_mode_switch_is_a_control_request() {
    let (client, log) = connect(MockCli::new());
    client.set_permission_mode("acceptEdits").await.unwrap();
    let frame = wait_for_frame(&log, |frame| {
        frame["request"]["subtype"] == "set_permission_mode"
    })
    .await;
    assert_eq!(frame["request"]["mode"], "acceptEdits");
}

#[tokio::test]
async fn without_partial_messages_full_text_is_emitted() {
    let (client_read, mut server_write) = tokio::io::duplex(8192);
    let (_server_read, client_write) = tokio::io::duplex(8192);
    tokio::spawn(async move {
        let line = serde_json::to_string(&json!({
            "type": "assistant",
            "session_id": "sess_1",
            "message": { "content": [{ "type": "text", "text": "whole reply" }] }
        }))
        .unwrap();
        server_write
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        server_write.flush().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let client = ClaudeClient::from_streams(
        client_read,
        client_write,
        ClaudeClientConfig {
            include_partial_messages: false,
            ..Default::default()
        },
    );
    let mut events = client.subscribe_events();
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        event,
        ServerEvent::AssistantText {
            text: "whole reply".to_string()
        }
    );
}

#[tokio::test]
async fn init_accepts_object_shaped_mcp_servers() {
    let (client_read, mut server_write) = tokio::io::duplex(8192);
    let (_server_read, client_write) = tokio::io::duplex(8192);
    tokio::spawn(async move {
        let line = serde_json::to_string(&json!({
            "type": "system",
            "subtype": "init",
            "session_id": "sess_mcp",
            "model": "claude-sonnet-4-5",
            "permissionMode": "default",
            "cwd": "/tmp/ws",
            "tools": ["Bash", "Read"],
            "mcp_servers": [
                { "name": "github", "status": "connected" },
                "legacy-server"
            ],
            "claude_code_version": "2.1.314"
        }))
        .unwrap();
        server_write
            .write_all(format!("{line}\n").as_bytes())
            .await
            .unwrap();
        server_write.flush().await.unwrap();
        tokio::time::sleep(Duration::from_secs(5)).await;
    });
    let client =
        ClaudeClient::from_streams(client_read, client_write, ClaudeClientConfig::default());
    let mut events = client.subscribe_events();
    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .unwrap()
        .unwrap();
    match event {
        ServerEvent::SessionStarted(init) => {
            assert_eq!(init.session_id, "sess_mcp");
            assert_eq!(
                init.mcp_servers,
                vec![
                    claude_client::McpServerStatus::Entry {
                        name: "github".to_string(),
                        status: Some("connected".to_string()),
                    },
                    claude_client::McpServerStatus::Name("legacy-server".to_string()),
                ]
            );
        }
        other => panic!("expected SessionStarted, got {other:?}"),
    }
}
