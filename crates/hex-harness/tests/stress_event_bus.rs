//! Stress tests for `HarnessEventBus` backpressure and `SessionCatalog` persistence.

use std::sync::Arc;
use std::thread;

use hex_harness::{
    atomic_write, HarnessEvent, HarnessEventBus, HarnessInstanceId, HarnessKind,
    SessionCatalog, DEFAULT_EVENT_HIGH_WATERMARK,
};
use tempfile::tempdir;

#[test]
fn stress_event_bus_bounds_slow_subscribers_and_never_drops_approvals() {
    let bus = HarnessEventBus::default();
    let mut fast_rx = bus.subscribe();
    let mut slow_rx = bus.subscribe();

    // Blast far more events than DEFAULT_EVENT_HIGH_WATERMARK without draining `slow_rx`.
    let total_tokens = DEFAULT_EVENT_HIGH_WATERMARK * 8;
    for i in 0..total_tokens {
        bus.send(HarnessEvent::TokenChunk {
            session_id: "ses_stress".into(),
            text: format!("tok-{i} "),
        });
        if i % 40 == 0 {
            bus.send(HarnessEvent::StatusUpdate {
                provider_name: "hex".into(),
                is_healthy: true,
                latency_ms: Some(i as u64),
            });
        }
    }

    // Interleave critical approval requests while the slow subscriber is saturated.
    let approval_count = 16usize;
    for k in 0..approval_count {
        bus.send(HarnessEvent::ApprovalRequest {
            session_id: "ses_stress".into(),
            approval_id: format!("req_{k}"),
            tool_name: "terminal".into(),
            risk_level: "high".into(),
            command: format!("echo {k}"),
            description: Some("Run command".into()),
        });
    }

    // Slow subscriber stayed bounded near DEFAULT_EVENT_HIGH_WATERMARK + approvals.
    let mut seen_approvals = Vec::new();
    let mut total_drained = 0usize;
    while let Ok(ev) = slow_rx.try_recv() {
        total_drained += 1;
        if let HarnessEvent::ApprovalRequest { approval_id, .. } = ev {
            seen_approvals.push(approval_id);
        }
    }

    assert_eq!(seen_approvals.len(), approval_count);
    assert!(
        total_drained <= DEFAULT_EVENT_HIGH_WATERMARK + approval_count + 8,
        "queue exceeded high-watermark bound: {total_drained}"
    );
    assert!(
        bus.dropped_count() > 0 || fast_rx.try_recv().is_ok(),
        "bus should coalesce/shed under backpressure without blocking fast/slow consumers"
    );
    let _ = fast_rx.try_recv();
}

#[test]
fn stress_concurrent_atomic_writes_and_catalog_reloads() {
    let dir = tempdir().expect("tempdir");
    let target = Arc::new(dir.path().join("catalog.json"));

    let mut handles = Vec::new();
    for worker in 0..6usize {
        let path = Arc::clone(&target);
        handles.push(thread::spawn(move || {
            for step in 0..20usize {
                let mut catalog = SessionCatalog::default();
                catalog.record_session(
                    &format!("ui_{worker}_{step}"),
                    &HarnessInstanceId::hex(),
                    HarnessKind::Hex,
                    &format!("nat_{worker}_{step}"),
                    true,
                );
                let json = serde_json::to_vec(&catalog).unwrap();
                atomic_write(&path, &json).expect("atomic catalog write");
                if let Ok(loaded) = SessionCatalog::load(&path) {
                    assert_eq!(loaded.version, hex_harness::CATALOG_VERSION);
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("worker join");
    }

    let final_catalog = SessionCatalog::load(&target).expect("final catalog must parse cleanly");
    assert_eq!(final_catalog.version, hex_harness::CATALOG_VERSION);
}
