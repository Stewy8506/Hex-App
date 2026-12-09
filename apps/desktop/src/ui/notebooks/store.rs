//! Atomic standalone persistence under `~/.hex/notebooks/`.

use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

use super::model::{
    generate_notebook_id, now_iso, Notebook, NotebookIndex, NotebookMeta, NotebookSource,
};

const INDEX_FILE: &str = "index.json";
const NOTEBOOK_FILE: &str = "notebook.json";
const SOURCES_DIR: &str = "sources";

/// Default standalone Notebooks directory (`~/.hex/notebooks/`), independent of work projects.
pub fn default_notebooks_root() -> Option<PathBuf> {
    let home = env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)?;
    Some(home.join(".hex").join("notebooks"))
}

fn index_path(root: &Path) -> PathBuf {
    root.join(INDEX_FILE)
}

pub fn notebook_dir(root: &Path, notebook_id: &str) -> PathBuf {
    root.join(sanitize_id(notebook_id))
}

fn notebook_file(root: &Path, notebook_id: &str) -> PathBuf {
    notebook_dir(root, notebook_id).join(NOTEBOOK_FILE)
}

fn source_text_path(root: &Path, notebook_id: &str, source_id: &str) -> PathBuf {
    notebook_dir(root, notebook_id)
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
    hex_harness::atomic_write(path, bytes)
        .with_context(|| format!("failed to write {}", path.display()))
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

/// Read one source's full text: the `sources/<id>.txt` blob when present,
/// otherwise the chunk sequence carried by the notebook JSON.
pub fn source_text(workspace: &Path, notebook: &Notebook, source_id: &str) -> Option<String> {
    let source = notebook.sources.iter().find(|s| s.id == source_id)?;
    let txt_path = source_text_path(workspace, &notebook.id, source_id);
    if let Ok(text) = fs::read_to_string(&txt_path) {
        return Some(text);
    }
    if source.chunks.is_empty() {
        return None;
    }
    Some(
        source
            .chunks
            .iter()
            .map(|chunk| chunk.text.as_str())
            .collect::<Vec<_>>()
            .join("\n"),
    )
}

/// Full text for every source of a notebook. Only needed where the blobs are
/// copied (duplication); the inspector reads one source at a time.
fn source_texts(workspace: &Path, notebook: &Notebook) -> HashMap<String, String> {
    let mut texts = HashMap::new();
    for source in &notebook.sources {
        if let Some(text) = source_text(workspace, notebook, &source.id) {
            texts.insert(source.id.clone(), text);
        }
    }
    texts
}

/// Load a notebook manifest from disk.
pub fn load_notebook(workspace: &Path, notebook_id: &str) -> Result<Notebook> {
    let path = notebook_file(workspace, notebook_id);
    let raw = fs::read_to_string(&path)
        .with_context(|| format!("failed to read notebook {}", path.display()))?;
    serde_json::from_str(&raw)
        .with_context(|| format!("failed to parse notebook {}", path.display()))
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
    index
        .notebooks
        .sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    write_json_atomic(&notebook_file(workspace, &notebook.id), notebook)?;
    save_index(workspace, index)
}

/// Write normalized source text to `~/.hex/notebooks/<nb>/sources/<src>.txt`.
pub fn save_source_text(root: &Path, notebook_id: &str, source_id: &str, text: &str) -> Result<()> {
    let path = source_text_path(root, notebook_id, source_id);
    write_bytes_atomic(&path, text.as_bytes())
}

pub fn delete_source_text(root: &Path, notebook_id: &str, source_id: &str) {
    let path = source_text_path(root, notebook_id, source_id);
    let _ = fs::remove_file(path);
}

/// Create a brand-new notebook under `root` and persist it immediately.
pub fn create_notebook(
    root: &Path,
    index: &mut NotebookIndex,
    title: impl Into<String>,
) -> Result<Notebook> {
    let notebook = Notebook::new(title);
    save_notebook(root, index, &notebook)?;
    Ok(notebook)
}

/// Title older builds gave the notebook they created on first open.
const LEGACY_AUTO_TITLE: &str = "Untitled Notebook";

/// True for a notebook older builds created on their own and nobody used:
/// default title and no sources, chat, notes, cells or agent session.
fn is_unused_auto_notebook(notebook: &Notebook) -> bool {
    notebook.title == LEGACY_AUTO_TITLE
        && notebook.acp_session_id.is_none()
        && notebook.sources.is_empty()
        && notebook.turns.is_empty()
        && notebook.notes.is_empty()
        && notebook.cells.is_empty()
}

/// Open the last active notebook, if any. With none, Notebooks shows its
/// empty state; nothing is created until the user asks.
pub fn open_active(root: &Path) -> Result<(NotebookIndex, Option<Notebook>)> {
    let mut index = load_index(root);
    // Older builds made an "Untitled Notebook" on first open. Drop the ones
    // that were never used so the empty state shows instead.
    let unused = index
        .notebooks
        .iter()
        .filter(|meta| {
            meta.title == LEGACY_AUTO_TITLE
                && meta.source_count == 0
                && meta.note_count == 0
                && meta.cell_count == 0
        })
        .filter_map(|meta| load_notebook(root, &meta.id).ok())
        .filter(is_unused_auto_notebook)
        .map(|notebook| notebook.id)
        .collect::<Vec<_>>();
    for id in unused {
        delete_notebook(root, &mut index, &id)?;
    }
    let notebook = index
        .last_active_notebook_id
        .clone()
        .filter(|id| index.notebooks.iter().any(|m| &m.id == id))
        .into_iter()
        .chain(index.notebooks.iter().map(|m| m.id.clone()))
        .find_map(|id| load_notebook(root, &id).ok());
    Ok((index, notebook))
}

/// Duplicate a notebook with fresh IDs and copied source text blobs.
pub fn duplicate_notebook(
    workspace: &Path,
    index: &mut NotebookIndex,
    source_id: &str,
) -> Result<Notebook> {
    let mut copy = load_notebook(workspace, source_id)?;
    let texts = source_texts(workspace, &copy);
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
    Ok(copy)
}

/// Delete a notebook directory from disk and update `index.json`.
pub fn delete_notebook(
    workspace: &Path,
    index: &mut NotebookIndex,
    notebook_id: &str,
) -> Result<Option<Notebook>> {
    index
        .notebooks
        .retain(|m: &NotebookMeta| m.id != notebook_id);
    if index.last_active_notebook_id.as_deref() == Some(notebook_id) {
        index.last_active_notebook_id = index.notebooks.first().map(|m| m.id.clone());
    }
    let dir = notebook_dir(workspace, notebook_id);
    if dir.exists() {
        fs::remove_dir_all(&dir).with_context(|| format!("failed to delete {}", dir.display()))?;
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

        let reloaded_nb = load_notebook(dir.path(), &nb.id).unwrap();
        assert_eq!(reloaded_nb.title, "Architecture Study");
        assert_eq!(reloaded_nb.sources.len(), 1);
        assert_eq!(
            source_text(dir.path(), &reloaded_nb, &src_id).as_deref(),
            Some(raw_text)
        );
    }

    #[test]
    fn source_text_falls_back_to_chunks_without_a_blob() {
        let dir = TempDir::new().expect("tempdir");
        let mut index = NotebookIndex::default();
        let mut nb = create_notebook(dir.path(), &mut index, "Chunk only").unwrap();
        nb.sources.push(NotebookSource {
            id: "src_chunk".into(),
            title: "pasted".into(),
            kind: SourceKind::PastedText,
            included: true,
            char_count: 11,
            estimated_tokens: 3,
            content_hash: fnv1a_hex("hello world"),
            disk_mtime_secs: None,
            stale: false,
            added_at: now_iso(),
            updated_at: now_iso(),
            chunks: vec![
                SourceChunk {
                    chunk_id: "chk_0".into(),
                    source_id: "src_chunk".into(),
                    index: 0,
                    start_line: 1,
                    end_line: 1,
                    text: "hello".into(),
                },
                SourceChunk {
                    chunk_id: "chk_1".into(),
                    source_id: "src_chunk".into(),
                    index: 1,
                    start_line: 2,
                    end_line: 2,
                    text: "world".into(),
                },
            ],
        });

        assert_eq!(
            source_text(dir.path(), &nb, "src_chunk").as_deref(),
            Some("hello\nworld")
        );
        assert_eq!(source_text(dir.path(), &nb, "missing"), None);
    }

    #[test]
    fn corrupt_index_recovers_cleanly_without_panic() {
        let dir = TempDir::new().expect("tempdir");
        let path = index_path(dir.path());
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{not-valid-json").unwrap();

        let recovered = load_index(dir.path());
        assert!(recovered.notebooks.is_empty());

        let (idx, nb) = open_active(dir.path()).unwrap();
        assert!(idx.notebooks.is_empty());
        assert!(nb.is_none(), "a fresh store opens on the empty state");
    }

    #[test]
    fn open_active_drops_unused_auto_notebooks_but_keeps_used_ones() {
        let dir = TempDir::new().expect("tempdir");
        let mut index = NotebookIndex::default();
        let blank = create_notebook(dir.path(), &mut index, "Untitled Notebook").unwrap();
        let (idx, nb) = open_active(dir.path()).unwrap();
        assert!(idx.notebooks.is_empty());
        assert!(nb.is_none());
        assert!(!notebook_dir(dir.path(), &blank.id).exists());

        let mut index = load_index(dir.path());
        let mut used = create_notebook(dir.path(), &mut index, "Untitled Notebook").unwrap();
        used.acp_session_id = Some("acp_used".into());
        save_notebook(dir.path(), &mut index, &used).unwrap();
        let renamed = create_notebook(dir.path(), &mut index, "Research").unwrap();
        let (idx, nb) = open_active(dir.path()).unwrap();
        assert_eq!(idx.notebooks.len(), 2);
        assert!(nb.is_some());
        assert!(idx.notebooks.iter().any(|m| m.id == renamed.id));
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

        let dup = duplicate_notebook(dir.path(), &mut index, &nb.id).unwrap();
        assert_ne!(dup.id, nb.id);
        assert_eq!(dup.title, "Primary (Copy)");
        assert_eq!(
            source_text(dir.path(), &dup, &dup.sources[0].id).as_deref(),
            Some("alpha body")
        );

        let next = delete_notebook(dir.path(), &mut index, &nb.id).unwrap();
        assert!(next.is_some());
        assert!(!notebook_dir(dir.path(), &nb.id).exists());
        assert_eq!(index.notebooks.len(), 1);
    }
}
