//! Wire-level tests against a scripted `codex app-server`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use codex_client::{
    ApprovalDecision, ApprovalKind, CodexClient, CodexClientConfig, ServerEvent, ThreadItem,
};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const APPROVAL_ID: u64 = 500;

#[derive(Default)]
struct Log {
    methods: Vec<String>,
    decisions: Vec<Value>,
    unknown_errors: Vec<Value>,
}

struct MockServer {
    log: Arc<Mutex<Log>>,
    probe_unknown: bool,
}

impl MockServer {
    fn new() -> Self {
        Self {
            log: Arc::new(Mutex::new(Log::default())),
            probe_unknown: false,
        }
    }

    fn with_unknown_probe(mut self) -> Self {
        self.probe_unknown = true;
        self
    }

    async fn serve<R, W>(self, reader: R, mut writer: W)
    where
        R: tokio::io::AsyncRead + Unpin,
        W: tokio::io::AsyncWrite + Unpin,
    {
        let mut lines = BufReader::new(reader).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            let Ok(frame) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if frame.get("method").is_none() {
                // Client answered an approval (or refused an unknown request).
                if frame["id"] == json!(APPROVAL_ID) {
                    if let Some(decision) = frame.get("result").and_then(|r| r.get("decision")) {
                        self.log.lock().unwrap().decisions.push(decision.clone());
                        // Finish the turn once the operator decided.
                        write(
                            &mut writer,
                            json!({
                                "jsonrpc": "2.0",
                                "method": "item/completed",
                                "params": {
                                    "threadId": "th_1",
                                    "turnId": "turn_1",
                                    "item": { "type": "agentMessage", "id": "i3", "text": "done" }
                                }
                            }),
                        )
                        .await;
                        write(
                            &mut writer,
                            json!({
                                "jsonrpc": "2.0",
                                "method": "turn/completed",
                                "params": {
                                    "threadId": "th_1",
                                    "turn": { "id": "turn_1", "status": "completed" }
                                }
                            }),
                        )
                        .await;
                    } else if let Some(error) = frame.get("error") {
                        self.log.lock().unwrap().unknown_errors.push(error.clone());
                    }
                } else if let Some(error) = frame.get("error") {
                    self.log.lock().unwrap().unknown_errors.push(error.clone());
                }
                continue;
            }
            let method = frame["method"].as_str().unwrap_or_default().to_string();
            self.log.lock().unwrap().methods.push(method.clone());
            let id = frame.get("id").cloned();
            match method.as_str() {
                "initialize" => {
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "userAgent": "codex-cli/1.0",
                                "platformFamily": "unix"
                            }
                        }),
                    )
                    .await;
                    if self.probe_unknown {
                        write(
                            &mut writer,
                            json!({
                                "jsonrpc": "2.0",
                                "id": 99,
                                "method": "fs/readFile",
                                "params": { "path": "/etc/passwd" }
                            }),
                        )
                        .await;
                    }
                }
                "thread/start" => {
                    // cwd is optional in thread/start.
                    if let Some(cwd) = frame["params"].get("cwd") {
                        assert!(cwd.is_string() || cwd.is_null());
                    }
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": {
                                "thread": { "id": "th_1" },
                                "model": "gpt-5-codex",
                                "approvalPolicy": "on-request"
                            }
                        }),
                    )
                    .await;
                }
                "thread/resume" | "thread/fork" => {
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "thread": { "id": frame["params"]["threadId"] } }
                        }),
                    )
                    .await;
                }
                "turn/start" => {
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "turn": { "id": "turn_1", "status": "inProgress" } }
                        }),
                    )
                    .await;
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "method": "turn/started",
                            "params": {
                                "threadId": "th_1",
                                "turn": { "id": "turn_1", "status": "inProgress" }
                            }
                        }),
                    )
                    .await;
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "method": "item/started",
                            "params": {
                                "threadId": "th_1",
                                "turnId": "turn_1",
                                "item": {
                                    "type": "commandExecution",
                                    "id": "i2",
                                    "command": "cargo test",
                                    "status": "inProgress"
                                }
                            }
                        }),
                    )
                    .await;
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "id": APPROVAL_ID,
                            "method": "execCommandApproval",
                            "params": {
                                "threadId": "th_1",
                                "turnId": "turn_1",
                                "itemId": "i2",
                                "command": "cargo test",
                                "reason": "run the suite"
                            }
                        }),
                    )
                    .await;
                }
                "turn/interrupt" => {
                    write(
                        &mut writer,
                        json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
                    )
                    .await;
                    write(
                        &mut writer,
                        json!({
                            "jsonrpc": "2.0",
                            "method": "turn/completed",
                            "params": {
                                "threadId": "th_1",
                                "turn": { "id": "turn_1", "status": "cancelled" }
                            }
                        }),
                    )
                    .await;
                }
                other => panic!("unexpected client method {other}"),
            }
        }
    }
}

async fn write<W: tokio::io::AsyncWrite + Unpin>(writer: &mut W, value: Value) {
    let mut line = serde_json::to_string(&value).unwrap();
    line.push('\n');
    writer.write_all(line.as_bytes()).await.unwrap();
    writer.flush().await.unwrap();
}

fn connect(server: MockServer) -> (CodexClient, Arc<Mutex<Log>>) {
    let (client_read, server_write) = tokio::io::duplex(64 * 1024);
    let (server_read, client_write) = tokio::io::duplex(64 * 1024);
    let log = Arc::clone(&server.log);
    tokio::spawn(server.serve(server_read, server_write));
    let client = CodexClient::from_streams(client_read, client_write, CodexClientConfig::default());
    (client, log)
}

#[tokio::test]
async fn turn_streams_items_and_waits_for_the_operator_decision() {
    let (client, log) = connect(MockServer::new());
    let mut events = client.subscribe_events();
    let mut approvals = client.subscribe_approvals();
    let mut completions = client.subscribe_turn_completed();

    let init = client.initialize().await.unwrap();
    assert_eq!(init.user_agent.as_deref(), Some("codex-cli/1.0"));

    let thread = client
        .start_thread(codex_client::protocol::ThreadStartParams {
            cwd: Some("/tmp/p".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(thread.thread_id, "th_1");
    assert_eq!(thread.model.as_deref(), Some("gpt-5-codex"));

    let turn = client
        .start_turn("th_1", "run tests", None, Some("on-request"))
        .await
        .unwrap();
    assert_eq!(turn.turn_id.as_deref(), Some("turn_1"));

    // Turn started + item started arrive as typed events.
    let mut saw_turn_started = false;
    let mut saw_command = false;
    for _ in 0..2 {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        match event {
            ServerEvent::TurnStarted { turn_id, .. } => {
                assert_eq!(turn_id, "turn_1");
                saw_turn_started = true;
            }
            ServerEvent::ItemStarted { item, .. } => {
                match item {
                    ThreadItem::CommandExecution { command, .. } => {
                        assert_eq!(command, "cargo test");
                        saw_command = true;
                    }
                    other => panic!("unexpected item {other:?}"),
                }
            }
            other => panic!("unexpected event {other:?}"),
        }
    }
    assert!(saw_turn_started && saw_command);

    // Approval arrives with the command and reason.
    let request = tokio::time::timeout(Duration::from_secs(5), approvals.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.request_id, APPROVAL_ID);
    assert_eq!(request.kind, ApprovalKind::Command);
    assert_eq!(request.command.as_deref(), Some("cargo test"));
    assert_eq!(request.reason.as_deref(), Some("run the suite"));

    client
        .respond_approval(request.request_id, ApprovalDecision::Accept)
        .unwrap();

    // The agent then completes the item and the turn.
    let mut saw_message = false;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .unwrap()
            .unwrap();
        match event {
            ServerEvent::ItemCompleted { item, .. } => {
                if let ThreadItem::AgentMessage { text, .. } = item {
                    assert_eq!(text, "done");
                    saw_message = true;
                }
            }
            ServerEvent::TurnCompleted(completed) => {
                assert_eq!(completed.status, "completed");
                break;
            }
            _ => {}
        }
    }
    assert!(saw_message);
    let completed = tokio::time::timeout(Duration::from_secs(5), completions.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.turn_id, "turn_1");
    assert_eq!(log.lock().unwrap().decisions, vec![json!("accept")]);
}

#[tokio::test]
async fn interrupt_ends_the_turn_as_cancelled() {
    let (client, _log) = connect(MockServer::new());
    let mut completions = client.subscribe_turn_completed();
    let _ = client.initialize().await.unwrap();
    let _ = client
        .start_thread(codex_client::protocol::ThreadStartParams::default())
        .await
        .unwrap();
    let _ = client.start_turn("th_1", "hi", None, None).await.unwrap();
    client.interrupt("th_1").await.unwrap();
    let completed = tokio::time::timeout(Duration::from_secs(5), completions.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(completed.status, "cancelled");
}

#[tokio::test]
async fn unknown_server_requests_are_refused_with_method_not_found() {
    let (client, log) = connect(MockServer::new().with_unknown_probe());
    let _ = client.initialize().await.unwrap();
    for _ in 0..20 {
        if !log.lock().unwrap().unknown_errors.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let errors = log.lock().unwrap().unknown_errors.clone();
    assert_eq!(errors.len(), 1);
    assert_eq!(errors[0]["code"], -32601);
    assert!(!client.is_closed());
}

#[tokio::test]
async fn resume_and_fork_return_thread_ids() {
    let (client, _log) = connect(MockServer::new());
    let _ = client.initialize().await.unwrap();
    assert_eq!(
        client.resume_thread("th_old").await.unwrap().thread_id,
        "th_old"
    );
    assert_eq!(
        client.fork_thread("th_old").await.unwrap().thread_id,
        "th_old"
    );
    assert!(client.start_thread(codex_client::protocol::ThreadStartParams::default()).await.is_ok());
}

#[tokio::test]
async fn closing_the_transport_fails_pending_requests() {
    let (client_read, server_write) = tokio::io::duplex(4096);
    let (server_read, client_write) = tokio::io::duplex(4096);
    drop(server_read);
    drop(server_write);
    let client = CodexClient::from_streams(client_read, client_write, CodexClientConfig::default());
    let mut closed = client.subscribe_closed();
    tokio::time::timeout(Duration::from_secs(5), closed.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(client.is_closed());
    assert!(client
        .start_thread(codex_client::protocol::ThreadStartParams::default())
        .await
        .is_err());
}
