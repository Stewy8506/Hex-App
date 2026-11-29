//! Multi-modal source ingestion and disk-staleness checking for Hex Notebooks.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{bail, Context, Result};
use tokio::process::Command;

use super::model::{
    fnv1a_hex, generate_notebook_id, now_iso, NotebookSource, SourceKind, WebSearchHit,
    CHARS_PER_TOKEN_ESTIMATE,
};
use super::retrieval::chunk_source_text;

/// Maximum normalized source text length cached per source (1 MiB).
const MAX_SOURCE_TEXT_BYTES: usize = 1_048_576;

fn truncate_utf8_to_bytes(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while !input.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = input[..end].to_string();
    out.push_str("\n\n[Truncated at 1 MiB source limit]");
    out
}

fn modified_secs(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()
        .and_then(|meta| meta.modified().ok())
        .and_then(|ts| ts.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
}

/// Normalize raw text into a chunked [`NotebookSource`] plus canonical text blob.
pub fn build_source_with_text(
    title: impl Into<String>,
    kind: SourceKind,
    raw_text: &str,
    disk_mtime_secs: Option<u64>,
) -> (NotebookSource, String) {
    let normalized = truncate_utf8_to_bytes(&raw_text.replace("\r\n", "\n"), MAX_SOURCE_TEXT_BYTES);
    let id = generate_notebook_id("src");
    let chunks = chunk_source_text(&id, &normalized);
    let char_count = normalized.chars().count();
    let estimated_tokens = char_count.div_ceil(CHARS_PER_TOKEN_ESTIMATE);
    let now = now_iso();
    let source = NotebookSource {
        id,
        title: title.into(),
        kind,
        included: true,
        char_count,
        estimated_tokens,
        content_hash: fnv1a_hex(&normalized),
        disk_mtime_secs,
        stale: false,
        added_at: now.clone(),
        updated_at: now,
        chunks,
    };
    (source, normalized)
}

fn resolve_display_path(workspace: &Path, target: &Path) -> String {
    if let (Ok(ws_canon), Ok(target_canon)) = (workspace.canonicalize(), target.canonicalize()) {
        if let Ok(rel) = target_canon.strip_prefix(&ws_canon) {
            return rel.to_string_lossy().to_string();
        }
        return target_canon.to_string_lossy().to_string();
    }
    target.to_string_lossy().to_string()
}

/// Read an operator-chosen local file as a grounded Notebook text source.
pub fn ingest_workspace_file(workspace: &Path, path: &Path) -> Result<(NotebookSource, String)> {
    let bytes = fs::read(path)
        .with_context(|| format!("failed to read source file {}", path.display()))?;
    let sample_len = bytes.len().min(4096);
    if bytes[..sample_len].contains(&0) {
        bail!("{} appears to be a binary file; import PDFs via Add PDF instead.", path.display());
    }
    let text = String::from_utf8(bytes)
        .or_else(|err| Ok::<_, anyhow::Error>(String::from_utf8_lossy(err.as_bytes()).into_owned()))?;
    let display_path = resolve_display_path(workspace, path);
    let title = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&display_path)
        .to_string();
    let line_count = text.lines().count();
    let mtime = modified_secs(path);
    Ok(build_source_with_text(
        title,
        SourceKind::WorkspaceFile {
            path: display_path,
            line_count,
        },
        &text,
        mtime,
    ))
}

/// Create a pasted-text source directly from operator title + body text.
pub fn ingest_pasted_text(title: &str, body: &str) -> Result<(NotebookSource, String)> {
    let clean_body = body.trim();
    if clean_body.is_empty() {
        bail!("Pasted source text cannot be empty.");
    }
    let clean_title = if title.trim().is_empty() {
        "Pasted Note".to_string()
    } else {
        title.trim().to_string()
    };
    Ok(build_source_with_text(
        clean_title,
        SourceKind::PastedText,
        clean_body,
        None,
    ))
}

/// Parse `tools/call("web_extract")` output into a WebUrl source.
pub fn parse_web_extract_result(url: &str, raw_output: &str) -> Result<(NotebookSource, String)> {
    let clean_url = url.trim();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_output) {
        if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("Failed to extract URL content");
            bail!("{err}");
        }
        let content = val
            .get("content")
            .and_then(|v| v.as_str())
            .unwrap_or(raw_output)
            .trim()
            .to_string();
        if content.is_empty() {
            bail!("No readable text found at {clean_url}");
        }
        let resolved_url = val
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or(clean_url)
            .to_string();
        let title = val
            .get("title")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| compact_url_title(&resolved_url));
        return Ok(build_source_with_text(
            title,
            SourceKind::WebUrl { url: resolved_url },
            &content,
            None,
        ));
    }

    if raw_output.trim().is_empty() {
        bail!("No readable text found at {clean_url}");
    }
    Ok(build_source_with_text(
        compact_url_title(clean_url),
        SourceKind::WebUrl {
            url: clean_url.to_string(),
        },
        raw_output,
        None,
    ))
}

fn compact_url_title(url: &str) -> String {
    let stripped = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    stripped.chars().take(48).collect()
}

/// Parse `tools/call("web_search")` JSON output into selectable [`WebSearchHit`] rows.
pub fn parse_web_search_hits(raw_output: &str) -> Result<Vec<WebSearchHit>> {
    let val: serde_json::Value = serde_json::from_str(raw_output)
        .context("web_search returned non-JSON output")?;
    if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
        let err = val
            .get("error")
            .and_then(|v| v.as_str())
            .unwrap_or("Web search failed");
        bail!("{err}");
    }
    let items = val
        .get("results")
        .and_then(|v| v.as_array())
        .or_else(|| val.as_array())
        .cloned()
        .unwrap_or_default();

    let hits: Vec<WebSearchHit> = items
        .into_iter()
        .filter_map(|item| {
            let url = item.get("url").and_then(|v| v.as_str())?.trim().to_string();
            if url.is_empty() {
                return None;
            }
            let title = item
                .get("title")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&url)
                .to_string();
            let snippet = item
                .get("snippet")
                .or_else(|| item.get("body"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            Some(WebSearchHit {
                title,
                url,
                snippet,
                importing: false,
            })
        })
        .collect();

    Ok(hits)
}

/// Parse `tools/call("query_graphify")` JSON output into a readable AST slice source.
pub fn parse_graphify_result(query: &str, raw_output: &str) -> Result<(NotebookSource, String)> {
    let clean_query = query.trim();
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw_output) {
        if val.get("ok").and_then(|v| v.as_bool()) == Some(false) {
            let err = val
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("Graphify query failed");
            bail!("{err}");
        }
        let formatted = serde_json::to_string_pretty(&val).unwrap_or_else(|_| raw_output.into());
        return Ok(build_source_with_text(
            format!("AST: {clean_query}"),
            SourceKind::GraphifySlice {
                query: clean_query.to_string(),
            },
            &formatted,
            None,
        ));
    }
    if raw_output.trim().is_empty() {
        bail!("Graphify returned no matches for \"{clean_query}\"");
    }
    Ok(build_source_with_text(
        format!("AST: {clean_query}"),
        SourceKind::GraphifySlice {
            query: clean_query.to_string(),
        },
        raw_output,
        None,
    ))
}

/// Extract text page-by-page from a local PDF file off the UI thread.
pub async fn ingest_pdf_file(workspace: &Path, path: &Path) -> Result<(NotebookSource, String)> {
    let target = path.to_path_buf();
    let display_path = resolve_display_path(workspace, path);
    let title = path
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&display_path)
        .to_string();
    let mtime = modified_secs(path);

    let (page_count, extracted) = extract_pdf_text_native(&target).await?;
    Ok(build_source_with_text(
        title,
        SourceKind::PdfDocument {
            path: display_path,
            page_count,
        },
        &extracted,
        mtime,
    ))
}

async fn extract_pdf_text_native(path: &Path) -> Result<(usize, String)> {
    #[cfg(target_os = "macos")]
    {
        let swift_script = r#"
import Foundation
import PDFKit

guard let rawPath = ProcessInfo.processInfo.environment["HEX_PDF_PATH"] else {
    fputs("HEX_ERR:missing path\n", stderr)
    exit(2)
}
let url = URL(fileURLWithPath: rawPath)
guard let doc = PDFDocument(url: url) else {
    fputs("HEX_ERR:unable to open PDF document\n", stderr)
    exit(3)
}
if doc.isLocked {
    fputs("HEX_ERR:PDF is password-protected or locked\n", stderr)
    exit(4)
}
let pages = doc.pageCount
var chunks: [String] = []
for i in 0..<pages {
    let text = doc.page(at: i)?.string?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    if !text.isEmpty {
        chunks.append("[Page \(i + 1)]\n\(text)")
    }
}
if chunks.isEmpty {
    fputs("HEX_ERR:PDF contains no selectable text (it may be scanned images)\n", stderr)
    exit(5)
}
print("HEX_PAGES:\(pages)")
print(chunks.joined(separator: "\n\n"))
"#;
        let output = Command::new("/usr/bin/swift")
            .arg("-")
            .env("HEX_PDF_PATH", path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .context("failed to launch macOS PDFKit extractor")?;

        use tokio::io::AsyncWriteExt;
        let mut child = output;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(swift_script.as_bytes()).await?;
        }
        let res = child.wait_with_output().await?;
        if res.status.success() {
            let stdout = String::from_utf8_lossy(&res.stdout);
            if let Some(rest) = stdout.strip_prefix("HEX_PAGES:") {
                if let Some((count_str, body)) = rest.split_once('\n') {
                    let pages = count_str.trim().parse::<usize>().unwrap_or(1);
                    return Ok((pages, body.trim().to_string()));
                }
            }
            return Ok((1, stdout.trim().to_string()));
        }
        let stderr = String::from_utf8_lossy(&res.stderr);
        if let Some(msg) = stderr.lines().find_map(|l| l.strip_prefix("HEX_ERR:")) {
            bail!("{msg}");
        }
    }

    // Fallback to pdftotext when available (POSIX / Linux / custom installs)
    let out = Command::new("pdftotext")
        .arg("-layout")
        .arg(path)
        .arg("-")
        .output()
        .await
        .context("PDF text extraction requires macOS PDFKit or `pdftotext`")?;
    if !out.status.success() {
        bail!(
            "PDF extraction failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if text.is_empty() {
        bail!("PDF contains no extractable text (possibly encrypted or scanned images).");
    }
    let pages = text.matches('\u{000C}').count() + 1;
    Ok((pages, text.replace('\u{000C}', "\n\n---\n\n")))
}

/// Update `.stale` flags on disk-backed sources (`WorkspaceFile`, `PdfDocument`).
pub fn check_source_staleness(workspace: &Path, sources: &mut [NotebookSource]) -> usize {
    let mut stale_count = 0usize;
    for source in sources {
        let Some(raw_path) = source.disk_path() else {
            source.stale = false;
            continue;
        };
        let candidate = PathBuf::from(raw_path);
        let full = if candidate.is_absolute() {
            candidate
        } else {
            workspace.join(candidate)
        };
        let current_mtime = modified_secs(&full);
        let is_stale = match (source.disk_mtime_secs, current_mtime) {
            (_, None) => true,
            (Some(prev), Some(curr)) => curr > prev,
            (None, Some(_)) => false,
        };
        source.stale = is_stale;
        if is_stale {
            stale_count += 1;
        }
    }
    stale_count
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn workspace_file_ingestion_tracks_staleness_cleanly() {
        let dir = TempDir::new().unwrap();
        let file = dir.path().join("README.md");
        fs::write(&file, "# Hello\nLine 2\n").unwrap();

        let (mut src, text) = ingest_workspace_file(dir.path(), &file).unwrap();
        assert_eq!(src.title, "README.md");
        assert!(text.contains("Line 2"));
        assert!(!src.stale);

        // Simulate older recorded mtime
        src.disk_mtime_secs = src.disk_mtime_secs.map(|t| t.saturating_sub(10));
        let mut list = vec![src];
        let stale = check_source_staleness(dir.path(), &mut list);
        assert_eq!(stale, 1);
        assert!(list[0].stale);
    }

    #[test]
    fn parses_web_extract_and_search_results() {
        let extract_json = r#"{"ok":true,"url":"https://example.com/docs","content":"Alpha docs\nBeta"}"#;
        let (src, body) = parse_web_extract_result("https://example.com/docs", extract_json).unwrap();
        assert!(matches!(src.kind, SourceKind::WebUrl { .. }));
        assert!(body.contains("Alpha docs"));

        let search_json = r#"{"results":[{"title":"Hex Docs","url":"https://hex.dev","snippet":"Fast cockpit"}]}"#;
        let hits = parse_web_search_hits(search_json).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Hex Docs");
    }
}
