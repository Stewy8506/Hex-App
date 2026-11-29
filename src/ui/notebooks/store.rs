//! Atomic project-scoped persistence under `<workspace>/.hex/notebooks/`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use super::model::{
    generate_notebook_id, now_iso, Notebook, NotebookIndex, NotebookMeta, NotebookSource,
};

const NOTEBOOKS_DIR: &str = ".hex/notebooks";
const INDEX_FILE: &str = "index.json";
const NOTEBOOK_FILE: &str = "notebook.json";
const SOURCES_DIR: &str = "sources";

pub fn notebooks_root(workspace: &Path) -> PathBuf {
    workspace.join(NOTEBOOKS_DIR)
}

fn index_path(workspace: &Path) -> PathBuf {
    notebooks_root(workspace).join(INDEX_FILE)
}

pub fn notebook_dir(workspace: &Path, notebook_id: &str) -> PathBuf {
    notebooks_root(workspace).join(sanitize_id(notebook_id))
}

fn notebook_file(workspace: &Path, notebook_id: &str) -> PathBuf {
    notebook_dir(workspace, notebook_id).join(NOTEBOOK_FILE)
}

fn source_text_path(workspace: &Path, notebook_id: &str, source_id: &str) -> PathBuf {
    notebook_dir(workspace, notebook_id)
        .join(SOURCES_DIR)
        .join(format!("{}.txt", sanitize_id(source_id)))
}

fn sanitize_id(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_' || *ch == '-')
        .collect();
    if cleaned.is_empty() {
        "default".to_string()
    } else {
        cleaned
    }
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .context("target path has no parent directory")?;
    fs::create_dir_all(parent)
        .with_context(|| format!("failed to create directory {}", parent.display()))?;
    let tmp = parent.join(format!(
        ".{}.tmp.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        std::process::id()
    ));
    fs::write(&tmp, bytes)
        .with_context(|| format!("failed to write temporary file {}", tmp.display()))?;
    fs::rename(&tmp, path)
        .with_context(|| format!("failed to rename {} -> {}", tmp.display(), path.display()))?;
    Ok(())
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let json = serde_json::to_vec_pretty(value)?;
    write_bytes_atomic(path, &json)
}

/// Load project notebook index, recovering cleanly if missing or unreadable.
pub fn load_index(workspace: &Path) -> NotebookIndex {
    let path = index_path(workspace);
    let Ok(raw) = fs::read_to_string(&path) else {
        return NotebookIndex::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

pub fn save_index(workspace: &Path, index: &NotebookIndex) -> Result<()> {
    write_json_atomic(&index_path(workspace), index)
}

/// Load a notebook and its cached full source texts from disk.
pub fn load_notebook(
    workspace: &Path,
    notebook_id: &str,
) -> Result<(Notebook, HashMap<String, String>)> {
    let path = notebook_file(workspace, notebook_id);
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("failed to read notebook {}", path.display()))?;
    let notebook: Notebook = serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse notebook {}", path.display()))?;
    let mut texts = HashMap::new();
    for source in &notebook.sources {
        let txt_path = source_text_path(workspace, &notebook.id, &source.id);
        if let Ok(text) = fs::read_to_string(&txt_path) {
            texts.insert(source.id.clone(), text);
        } else if !source.chunks.is_empty() {
            let reconstructed = source
                .chunks
                .iter()
                .map(|c| c.text.as_str())
                .collect::<Vec<_>>()
                .join("\n");
            texts.insert(source.id.clone(), reconstructed);
        }
    }
    Ok((notebook, texts))
}

/// Atomically persist a notebook JSON manifest and update `index.json`.
pub fn save_notebook(
    workspace: &Path,
    index: &mut NotebookIndex,
    notebook: &Notebook,
) -> Result<()> {
    if let Some(sid) = &notebook.acp_session_id {
        index.hidden_acp_session_ids.insert(sid.clone());
    }
    let meta = notebook.to_meta();
    if let Some(existing) = index.notebooks.iter_mut().find(|m| m.id == meta.id) {
        *existing = meta;
    } else {
        index.notebooks.insert(0, meta);
    }
    index.last_active_notebook_id = Some(notebook.id.clone());
    index.notebooks.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    write_json_atomic(&notebook_file(workspace, &notebook.id), notebook)?;
    save_index(workspace, index)
}

/// Write normalized source text to `<workspace>/.hex/notebooks/<nb>/sources/<src>.txt`.
pub fn save_source_text(
    workspace: &Path,
    notebook_id: &str,
    source_id: &str,
    text: &str,
) -> Result<()> {
    let path = source_text_path(workspace, notebook_id, source_id);
    write_bytes_atomic(&path, text.as_bytes())
}

pub fn delete_source_text(workspace: &Path, notebook_id: &str, source_id: &str) {
    let path = source_text_path(workspace, notebook_id, source_id);
    let _ = fs::remove_file(path);
}

/// Create a brand-new notebook in `workspace` and persist it immediately.
pub fn create_notebook(
    workspace: &Path,
    index: &mut NotebookIndex,
    title: impl Into<String>,
) -> Result<Notebook> {
    let notebook = Notebook::new(title);
    save_notebook(workspace, index, &notebook)?;
    Ok(notebook)
}

/// Ensure the workspace has at least one notebook loaded on open.
pub fn open_or_create_active(
    workspace: &Path,
) -> Result<(NotebookIndex, Notebook, HashMap<String, String>)> {
    let mut index = load_index(workspace);
    if let Some(target_id) = index
        .last_active_notebook_id
        .clone()
        .filter(|id| index.notebooks.iter().any(|m| &m.id == id))
        .or_else(|| index.notebooks.first().map(|m| m.id.clone()))
    {
        if let Ok((nb, texts)) = load_notebook(workspace, &target_id) {
            return Ok((index, nb, texts));
        }
    }
    let default_title = format!(
        "{} Notebook",
        workspace
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Workspace")
    );
    let nb = create_notebook(workspace, &mut index, default_title)?;
    Ok((index, nb, HashMap::new()))
}

/// Duplicate a notebook with fresh IDs and copied source text blobs.
pub fn duplicate_notebook(
    workspace: &Path,
    index: &mut NotebookIndex,
    source_id: &str,
) -> Result<(Notebook, HashMap<String, String>)> {
    let (mut copy, texts) = load_notebook(workspace, source_id)?;
    let now = now_iso();
    copy.id = generate_notebook_id("nb");
    copy.title = format!("{} (Copy)", copy.title);
    copy.created_at = now.clone();
    copy.updated_at = now;
    copy.acp_session_id = None;
    for source in &mut copy.sources {
        let old_sid = source.id.clone();
        let new_sid = generate_notebook_id("src");
        if let Some(text) = texts.get(&old_sid) {
            save_source_text(workspace, &copy.id, &new_sid, text)?;
        }
        source.id = new_sid.clone();
        for chunk in &mut source.chunks {
            chunk.source_id = new_sid.clone();
        }
    }
    save_notebook(workspace, index, &copy)?;
    let (_, reloaded_texts) = load_notebook(workspace, &copy.id)?;
    Ok((copy, reloaded_texts))
}

/// Delete a notebook directory from disk and update `index.json`.
pub fn delete_notebook(
    workspace: &Path,
    index: &mut NotebookIndex,
    notebook_id: &str,
) -> Result<Option<(Notebook, HashMap<String, String>)>> {
    index.notebooks.retain(|m: &NotebookMeta| m.id != notebook_id);
    if index.last_active_notebook_id.as_deref() == Some(notebook_id) {
        index.last_active_notebook_id = index.notebooks.first().map(|m| m.id.clone());
    }
    let dir = notebook_dir(workspace, notebook_id);
    if dir.exists() {
        fs::remove_dir_all(&dir)
            .with_context(|| format!("failed to delete {}", dir.display()))?;
    }
    save_index(workspace, index)?;
    if let Some(next_id) = index.last_active_notebook_id.clone() {
        if let Ok(loaded) = load_notebook(workspace, &next_id) {
            return Ok(Some(loaded));
        }
    }
    Ok(None)
}

/// Render a standalone Markdown export combining sources, Q&A turns, Studio notes, and code cells.
pub fn export_notebook_markdown(notebook: &Notebook) -> String {
    let mut out = String::new();
    out.push_str(&format!("# {}\n\n", notebook.title));
    out.push_str(&format!("_Updated: {}_\n\n", notebook.updated_at));

    if !notebook.sources.is_empty() {
        out.push_str("## Sources\n\n");
        for (ix, src) in notebook.sources.iter().enumerate() {
            let mark = if src.included { "x" } else { " " };
            out.push_str(&format!(
                "- [{}] **{}** (`{}` — {})\n",
                mark,
                src.title,
                src.kind.badge_label(),
                src.kind.subtitle()
            ));
            let _ = ix;
        }
        out.push('\n');
    }

    if !notebook.turns.is_empty() {
        out.push_str("## Grounded Q&A\n\n");
        for turn in &notebook.turns {
            match turn.role {
                super::model::TurnRole::User => {
                    out.push_str(&format!("### Question\n\n{}\n\n", turn.content));
                }
                super::model::TurnRole::Assistant => {
                    out.push_str(&format!("### Answer\n\n{}\n\n", turn.content));
                    if !turn.citations.is_empty() {
                        out.push_str("**Citations:**\n");
                        for cite in &turn.citations {
                            out.push_str(&format!(
                                "- [{}] {} (lines {}–{})\n",
                                cite.number, cite.source_title, cite.start_line, cite.end_line
                            ));
                        }
                        out.push('\n');
                    }
                }
            }
        }
    }

    if !notebook.notes.is_empty() {
        out.push_str("## Studio Notes\n\n");
        for note in &notebook.notes {
            out.push_str(&format!("### {}\n\n{}\n\n", note.title, note.markdown));
        }
    }

    if !notebook.cells.is_empty() {
        out.push_str("## Runnable Cells\n\n");
        for cell in &notebook.cells {
            let lang = match cell.language {
                super::model::CellLanguage::Shell => "bash",
                super::model::CellLanguage::Python => "python",
            };
            out.push_str(&format!(
                "### {} ({})\n\n```{}\n{}\n```\n\n",
                cell.title,
                cell.language.label(),
                lang,
                cell.code
            ));
            if !cell.stdout.is_empty() || !cell.stderr.is_empty() {
                out.push_str("```text\n");
                if !cell.stdout.is_empty() {
                    out.push_str(&cell.stdout);
                    if !cell.stdout.ends_with('\n') {
                        out.push('\n');
                    }
                }
                if !cell.stderr.is_empty() {
                    out.push_str("--- stderr ---\n");
                    out.push_str(&cell.stderr);
                    if !cell.stderr.ends_with('\n') {
                        out.push('\n');
                    }
                }
                out.push_str("```\n\n");
            }
        }
    }

    out
}

/// Remove an unreferenced source list entry + disk blob.
pub fn remove_source_from_notebook(
    workspace: &Path,
    notebook: &mut Notebook,
    source_id: &str,
) -> Option<NotebookSource> {
    let pos = notebook.sources.iter().position(|s| s.id == source_id)?;
    let removed = notebook.sources.remove(pos);
    delete_source_text(workspace, &notebook.id, source_id);
    notebook.updated_at = now_iso();
    Some(removed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::notebooks::model::{fnv1a_hex, SourceChunk, SourceKind};
    use tempfile::TempDir;

    #[test]
    fn atomic_notebook_roundtrip_preserves_sources_turns_notes_cells() {
        let dir = TempDir::new().expect("tempdir");
        let mut index = NotebookIndex::default();
        let mut nb = create_notebook(dir.path(), &mut index, "Architecture Study").unwrap();
        nb.acp_session_id = Some("ses_nb_1".into());
        let src_id = "src_1".to_string();
        let raw_text = "fn main() {\n    println!(\"hello\");\n}\n";
        save_source_text(dir.path(), &nb.id, &src_id, raw_text).unwrap();
        nb.sources.push(NotebookSource {
            id: src_id.clone(),
            title: "src/main.rs".into(),
            kind: SourceKind::WorkspaceFile {
                path: "src/main.rs".into(),
                line_count: 3,
            },
            included: true,
            char_count: raw_text.len(),
            estimated_tokens: 10,
            content_hash: fnv1a_hex(raw_text),
            disk_mtime_secs: Some(100),
            stale: false,
            added_at: now_iso(),
            updated_at: now_iso(),
            chunks: vec![SourceChunk {
                chunk_id: "chk_1".into(),
                source_id: src_id.clone(),
                index: 0,
                start_line: 1,
                end_line: 3,
                text: raw_text.into(),
            }],
        });
        save_notebook(dir.path(), &mut index, &nb).unwrap();

        let reloaded_index = load_index(dir.path());
        assert_eq!(reloaded_index.notebooks.len(), 1);
        assert!(reloaded_index.hidden_acp_session_ids.contains("ses_nb_1"));

        let (reloaded_nb, texts) = load_notebook(dir.path(), &nb.id).unwrap();
        assert_eq!(reloaded_nb.title, "Architecture Study");
        assert_eq!(reloaded_nb.sources.len(), 1);
        assert_eq!(texts.get(&src_id).map(String::as_str), Some(raw_text));
    }

    #[test]
    fn corrupt_index_recovers_cleanly_without_panic() {
        let dir = TempDir::new().expect("tempdir");
        let path = index_path(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{not-valid-json").unwrap();

        let recovered = load_index(dir.path());
        assert!(recovered.notebooks.is_empty());

        let (idx, nb, _) = open_or_create_active(dir.path()).unwrap();
        assert_eq!(idx.notebooks.len(), 1);
        assert!(nb.title.contains("Notebook"));
    }

    #[test]
    fn duplicate_and_delete_notebook_manage_files_cleanly() {
        let dir = TempDir::new().expect("tempdir");
        let mut index = NotebookIndex::default();
        let mut nb = create_notebook(dir.path(), &mut index, "Primary").unwrap();
        save_source_text(dir.path(), &nb.id, "src_a", "alpha body").unwrap();
        nb.sources.push(NotebookSource {
            id: "src_a".into(),
            title: "Alpha".into(),
            kind: SourceKind::PastedText,
            included: true,
            char_count: 10,
            estimated_tokens: 3,
            content_hash: fnv1a_hex("alpha body"),
            disk_mtime_secs: None,
            stale: false,
            added_at: now_iso(),
            updated_at: now_iso(),
            chunks: Vec::new(),
        });
        save_notebook(dir.path(), &mut index, &nb).unwrap();

        let (dup, dup_texts) = duplicate_notebook(dir.path(), &mut index, &nb.id).unwrap();
        assert_ne!(dup.id, nb.id);
        assert_eq!(dup.title, "Primary (Copy)");
        assert_eq!(dup_texts.values().next().map(String::as_str), Some("alpha body"));

        let next = delete_notebook(dir.path(), &mut index, &nb.id).unwrap();
        assert!(next.is_some());
        assert!(!notebook_dir(dir.path(), &nb.id).exists());
        assert_eq!(index.notebooks.len(), 1);
    }
}
