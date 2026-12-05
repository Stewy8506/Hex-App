//! Temporary live smoke test: real `qodercli --acp` through the app's adapter.

use std::sync::Arc;

use hex_desktop::chat::app_runtime;
use hex_desktop::harness::{launch, AcpAdapter};
use hex_harness::{
    HarnessAdapter, HarnessEvent, HarnessInstance, HarnessInstanceId, HarnessKind, NewSession,
    PromptRequest,
};

#[test]
#[ignore = "live external qodercli smoke test; requires installed/authenticated qodercli"]
fn qoder_live_end_to_end() {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let candidate = launch::qoder_candidate(&path);
    assert!(
        candidate.available,
        "qodercli must be on PATH for this smoke test"
    );
    assert_eq!(candidate.kind, HarnessKind::Qoder);

    let workspace = std::env::temp_dir().join(format!("hex-qoder-smoke-{}", std::process::id()));
    std::fs::create_dir_all(&workspace).unwrap();

    let instance = HarnessInstance::new(
        HarnessInstanceId::new(candidate.id.clone()),
        candidate.kind,
        candidate.name.clone(),
        candidate.launch.clone(),
    );
    let adapter = Arc::new(AcpAdapter::new(instance));
    let mut events = adapter.events().subscribe();

    let rt = app_runtime();
    let outcome = rt.block_on(async {
        tokio::time::timeout(std::time::Duration::from_secs(180), async {
            adapter.connect(&workspace).await?;
            assert!(adapter.is_connected());
            assert_eq!(adapter.kind(), HarnessKind::Qoder);

            let session = adapter
                .new_session(NewSession {
                    workspace: Some(workspace.to_string_lossy().into_owned()),
                    mode: Some("default".into()),
                    title: Some("Qoder smoke".into()),
                    ..Default::default()
                })
                .await?;
            println!("native session: {}", session.native_session_id);

            let caps = adapter.capabilities();
            println!(
                "caps after handshake: modes={} model_listing={} model_switching={} resume={} fork={}",
                caps.modes, caps.model_listing, caps.model_switching, caps.session_resume, caps.session_fork
            );

            adapter
                .prompt(
                    &session,
                    PromptRequest {
                        text: "Reply with exactly this token and nothing else: QODER-SMOKE-OK".into(),
                        attachments: vec![],
                    },
                )
                .await?;

            let models = adapter.list_models(Some(&session)).await?;
            println!("models: {:?}", models.iter().map(|m| m.id.clone()).collect::<Vec<_>>());
            assert!(!models.is_empty(), "session catalog should list models");

            let resumed = adapter.load_session(&session.native_session_id).await?;
            assert_eq!(resumed.native_session_id, session.native_session_id);

            adapter.shutdown().await?;
            Ok::<(), hex_harness::HarnessError>(())
        })
        .await
    });

    let mut text = String::new();
    let mut saw_complete = false;
    let mut saw_modes = false;
    let mut diagnostics = vec![];
    while let Ok(event) = events.try_recv() {
        match event {
            HarnessEvent::TokenChunk { text: chunk, .. } => text.push_str(&chunk),
            HarnessEvent::TurnComplete { .. } => saw_complete = true,
            HarnessEvent::ModeOptions { modes, .. } => {
                saw_modes = true;
                println!(
                    "modes: {:?}",
                    modes.iter().map(|m| m.id.clone()).collect::<Vec<_>>()
                );
            }
            HarnessEvent::Connected {
                server_name,
                server_version,
                ..
            } => {
                println!("connected: {server_name} {server_version}");
            }
            HarnessEvent::Diagnostic { line, .. } => diagnostics.push(line),
            HarnessEvent::PermissionRequest { title, options, .. } => {
                println!("UNANSWERED permission request: {title} {options:?}");
            }
            _ => {}
        }
    }

    let _ = std::fs::remove_dir_all(&workspace);

    println!("streamed text: {text:?}");
    println!("diagnostics: {diagnostics:?}");
    outcome
        .expect("runtime timeout")
        .expect("qoder live turn failed");
    assert!(saw_complete, "turn should complete");
    assert!(saw_modes, "Qoder advertises session modes");
    assert!(
        text.contains("QODER-SMOKE-OK"),
        "expected streamed reply, got {text:?}"
    );
}
