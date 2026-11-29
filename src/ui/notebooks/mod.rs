//! Hex Notebooks: NotebookLM-style grounded research & runnable studio workspace.

pub mod ingestion;
pub mod model;
pub mod retrieval;
pub mod runner;
pub mod store;
pub mod view;

pub use model::{
    fnv1a_hex, generate_notebook_id, now_iso, AddSourceMode, CellLanguage, CellRunStatus,
    CitationRef, CodeCell, Notebook, NotebookAction, NotebookFocusField, NotebookIndex,
    NotebookMeta, NotebookPaneTab, NotebookSource, NotebookTextState, NotebookTurn,
    NotebookWorkspace, SourceChunk, SourceInspection, SourceKind, StudioGeneratorKind, StudioNote,
    TurnRole, WebSearchHit, DEFAULT_CELL_TIMEOUT_SECS, MAX_CELL_OUTPUT_BYTES,
    NOTEBOOK_CONTEXT_BUDGET_CHARS,
};
pub use view::NotebookActionHandler;
