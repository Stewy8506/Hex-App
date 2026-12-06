//! Perf-oriented fixtures: long transcript, rapid streaming, and big diffs.
//!
//! These fixtures are intentionally deterministic so they can be used by
//! manual profiling and by automated regression tests.

use std::path::PathBuf;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/perf")
        .join(name)
}

#[test]
fn rapid_streaming_fixture_is_large_and_parseable() {
    let text = std::fs::read_to_string(fixture("rapid_streaming.jsonl")).expect("fixture");
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines.len() >= 400,
        "expected rapid stream burst, got {}",
        lines.len()
    );
    for line in &lines {
        let value: serde_json::Value = serde_json::from_str(line).expect("jsonl parses");
        assert_eq!(value["method"], "session/update");
        assert_eq!(value["params"]["sessionId"], "ses_perf");
    }
}

#[test]
fn big_diff_fixture_covers_many_lines() {
    let text = std::fs::read_to_string(fixture("big_diff.patch")).expect("fixture");
    let added = text.lines().filter(|l| l.starts_with('+')).count();
    let removed = text.lines().filter(|l| l.starts_with('-')).count();
    assert!(added >= 120, "expected many additions, got {added}");
    assert!(removed >= 120, "expected many removals, got {removed}");
    assert!(text.contains("@@ -1,120 +1,140 @@"));
}

#[test]
fn long_transcript_fixture_has_many_messages() {
    let text = std::fs::read_to_string(fixture("long_transcript.json")).expect("fixture");
    let value: serde_json::Value = serde_json::from_str(&text).expect("json parses");
    let messages = value["messages"].as_array().expect("messages array");
    assert!(
        messages.len() >= 100,
        "expected long transcript, got {}",
        messages.len()
    );
    let total_chars: usize = messages
        .iter()
        .filter_map(|m| m["content"].as_str())
        .map(|s| s.len())
        .sum();
    assert!(
        total_chars > 20_000,
        "transcript should be sizable, got {total_chars} chars"
    );
}
