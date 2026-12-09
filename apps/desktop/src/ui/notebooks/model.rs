//! Domain models and interactive state for Hex Notebooks.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ui::modals::text_input::{
    backspace as text_backspace, boundary, delete as text_delete, insert_text, move_horizontal,
    move_to_edge, select_all, selected_text,
};

/// Default character budget for retrieved source passages per grounded prompt.
pub const NOTEBOOK_CONTEXT_BUDGET_CHARS: usize = 48_000;

/// Approximate characters per token used for UI context estimation.
pub const CHARS_PER_TOKEN_ESTIMATE: usize = 4;

/// Maximum bounded output retained per runnable code/shell cell (256 KiB).
pub const MAX_CELL_OUTPUT_BYTES: usize = 262_144;

/// Default execution timeout for code/shell cells in seconds.
pub const DEFAULT_CELL_TIMEOUT_SECS: u64 = 30;

/// Generate a unique monotonic-ish identifier prefixed with `tag`.
pub fn generate_notebook_id(tag: &str) -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let millis = chrono::Utc::now().timestamp_millis();
    format!("{tag}_{millis}_{seq}")
}

/// Format an RFC3339 UTC timestamp string.
pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// Stable 64-bit FNV-1a hex digest for source content staleness checks.
pub fn fnv1a_hex(text: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in text.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

/// Origin kind for a Notebook source item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SourceKind {
    WorkspaceFile {
        path: String,
        line_count: usize,
    },
    GraphifySlice {
        query: String,
    },
    WebUrl {
        url: String,
    },
    WebSearchResult {
        query: String,
        url: String,
    },
    PastedText,
    PdfDocument {
        path: String,
        page_count: usize,
    },
    CellOutput {
        cell_id: String,
        language: CellLanguage,
    },
}

impl SourceKind {
    pub fn badge_label(&self) -> &'static str {
        match self {
            Self::WorkspaceFile { .. } => "File",
            Self::GraphifySlice { .. } => "AST",
            Self::WebUrl { .. } => "URL",
            Self::WebSearchResult { .. } => "Web",
            Self::PastedText => "Text",
            Self::PdfDocument { .. } => "PDF",
            Self::CellOutput { .. } => "Output",
        }
    }

    pub fn icon_name(&self) -> &'static str {
        match self {
            Self::WorkspaceFile { .. } => "files",
            Self::GraphifySlice { .. } => "bolt",
            Self::WebUrl { .. } | Self::WebSearchResult { .. } => "browser",
            Self::PastedText => "notebooks",
            Self::PdfDocument { .. } => "notebooks",
            Self::CellOutput { .. } => "terminal",
        }
    }

    pub fn subtitle(&self) -> String {
        match self {
            Self::WorkspaceFile { path, line_count } => format!("{path} · {line_count} lines"),
            Self::GraphifySlice { query } => format!("Graphify: {query}"),
            Self::WebUrl { url } => url.clone(),
            Self::WebSearchResult { url, .. } => url.clone(),
            Self::PastedText => "Pasted note".to_string(),
            Self::PdfDocument { path, page_count } => {
                format!("{path} · {page_count}p")
            }
            Self::CellOutput { language, .. } => format!("{} output", language.label()),
        }
    }
}

/// A line-indexed segment extracted from a Notebook source for BM25 retrieval & citations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceChunk {
    pub chunk_id: String,
    pub source_id: String,
    pub index: usize,
    pub start_line: usize,
    pub end_line: usize,
    pub text: String,
}

/// Source entry tracked inside a Notebook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotebookSource {
    pub id: String,
    pub title: String,
    pub kind: SourceKind,
    pub included: bool,
    pub char_count: usize,
    pub estimated_tokens: usize,
    pub content_hash: String,
    pub disk_mtime_secs: Option<u64>,
    #[serde(default)]
    pub stale: bool,
    pub added_at: String,
    pub updated_at: String,
    pub chunks: Vec<SourceChunk>,
}

impl NotebookSource {
    pub fn disk_path(&self) -> Option<&str> {
        match &self.kind {
            SourceKind::WorkspaceFile { path, .. } | SourceKind::PdfDocument { path, .. } => {
                Some(path.as_str())
            }
            _ => None,
        }
    }
}

/// Citation mapping a 1-based `[n]` badge in an answer/note back to a source line span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CitationRef {
    pub number: usize,
    pub source_id: String,
    pub source_title: String,
    pub chunk_id: String,
    pub start_line: usize,
    pub end_line: usize,
    pub excerpt: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnRole {
    User,
    Assistant,
}

/// One conversational message in a Notebook's grounded Q&A thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotebookTurn {
    pub id: String,
    pub role: TurnRole,
    pub content: String,
    #[serde(default)]
    pub thought: Option<String>,
    #[serde(default)]
    pub citations: Vec<CitationRef>,
    #[serde(default)]
    pub streaming: bool,
    #[serde(default)]
    pub error: Option<String>,
    pub created_at: String,
}

/// One-click NotebookLM-style Studio artifact generators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioGeneratorKind {
    BriefingDoc,
    StudyGuide,
    Faq,
    Timeline,
}

impl StudioGeneratorKind {
    pub const ALL: [Self; 4] = [
        Self::BriefingDoc,
        Self::StudyGuide,
        Self::Faq,
        Self::Timeline,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BriefingDoc => "Briefing Doc",
            Self::StudyGuide => "Study Guide",
            Self::Faq => "FAQ",
            Self::Timeline => "Timeline",
        }
    }

    pub fn short_description(self) -> &'static str {
        match self {
            Self::BriefingDoc => "Executive summary & key takeaways",
            Self::StudyGuide => "Concepts, architecture & review questions",
            Self::Faq => "Grounded questions & answers",
            Self::Timeline => "Sequence of events or execution flow",
        }
    }

    pub fn prompt_instructions(self) -> &'static str {
        match self {
            Self::BriefingDoc => {
                "Synthesize a structured Briefing Document with: 1) Executive Summary, 2) Key Findings & Architecture, 3) Risks/Open Questions, and 4) Actionable Next Steps. Cite every factual claim with [n] matching the provided source passages."
            }
            Self::StudyGuide => {
                "Create a technical Study Guide covering: 1) Core Concepts & Terminology, 2) Component Relationships & Flows, 3) Common Pitfalls, and 4) Self-Check Review Questions with brief answers. Cite passages with [n]."
            }
            Self::Faq => {
                "Generate 6 to 10 high-value Frequently Asked Questions and concise, evidence-backed answers derived strictly from the checked sources. Cite passages with [n]."
            }
            Self::Timeline => {
                "Construct a chronological or causal execution Timeline / Sequence breakdown from the checked sources using bulleted milestones or ordered steps. Cite passages with [n]."
            }
        }
    }
}

/// Curated or AI-generated Markdown note inside the Studio column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioNote {
    pub id: String,
    pub title: String,
    pub markdown: String,
    #[serde(default)]
    pub generator: Option<StudioGeneratorKind>,
    #[serde(default)]
    pub citations: Vec<CitationRef>,
    #[serde(default)]
    pub pinned: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Execution language for a runnable Studio cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CellLanguage {
    Shell,
    Python,
}

impl CellLanguage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Shell => "Shell",
            Self::Python => "Python",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Shell => Self::Python,
            Self::Python => Self::Shell,
        }
    }
}

/// Lifecycle state of a runnable Studio cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum CellRunStatus {
    #[default]
    Idle,
    Running,
    Succeeded,
    Failed,
    TimedOut,
    Canceled,
}

impl CellRunStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Idle => "Idle",
            Self::Running => "Running",
            Self::Succeeded => "OK",
            Self::Failed => "Failed",
            Self::TimedOut => "Timed out",
            Self::Canceled => "Stopped",
        }
    }
}

/// Interactive executable Shell/Python block in the Studio column.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeCell {
    pub id: String,
    pub title: String,
    pub language: CellLanguage,
    pub code: String,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub duration_ms: Option<u64>,
    #[serde(default)]
    pub runner_label: Option<String>,
    #[serde(default)]
    pub status: CellRunStatus,
    #[serde(default)]
    pub last_run_at: Option<String>,
}

/// Complete persisted Notebook state saved under `~/.hex/notebooks/<id>/notebook.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notebook {
    pub id: String,
    pub title: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default)]
    pub acp_session_id: Option<String>,
    #[serde(default)]
    pub sources: Vec<NotebookSource>,
    #[serde(default)]
    pub turns: Vec<NotebookTurn>,
    #[serde(default)]
    pub notes: Vec<StudioNote>,
    #[serde(default)]
    pub cells: Vec<CodeCell>,
}

impl Notebook {
    pub fn new(title: impl Into<String>) -> Self {
        let now = now_iso();
        Self {
            id: generate_notebook_id("nb"),
            title: title.into(),
            created_at: now.clone(),
            updated_at: now,
            acp_session_id: None,
            sources: Vec::new(),
            turns: Vec::new(),
            notes: Vec::new(),
            cells: Vec::new(),
        }
    }

    pub fn to_meta(&self) -> NotebookMeta {
        NotebookMeta {
            id: self.id.clone(),
            title: self.title.clone(),
            source_count: self.sources.len(),
            note_count: self.notes.len(),
            cell_count: self.cells.len(),
            updated_at: self.updated_at.clone(),
            acp_session_id: self.acp_session_id.clone(),
        }
    }

    pub fn included_sources_count(&self) -> usize {
        self.sources.iter().filter(|s| s.included).count()
    }

    pub fn included_tokens_estimate(&self) -> usize {
        self.sources
            .iter()
            .filter(|s| s.included)
            .map(|s| s.estimated_tokens)
            .sum()
    }
}

/// Summary row stored in `~/.hex/notebooks/index.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotebookMeta {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub source_count: usize,
    #[serde(default)]
    pub note_count: usize,
    #[serde(default)]
    pub cell_count: usize,
    pub updated_at: String,
    #[serde(default)]
    pub acp_session_id: Option<String>,
}

/// Standalone Notebook registry persisted at `~/.hex/notebooks/index.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotebookIndex {
    #[serde(default = "default_index_version")]
    pub version: u32,
    #[serde(default)]
    pub last_active_notebook_id: Option<String>,
    #[serde(default)]
    pub notebooks: Vec<NotebookMeta>,
    #[serde(default)]
    pub hidden_acp_session_ids: HashSet<String>,
}

fn default_index_version() -> u32 {
    1
}

impl Default for NotebookIndex {
    fn default() -> Self {
        Self {
            version: 1,
            last_active_notebook_id: None,
            notebooks: Vec::new(),
            hidden_acp_session_ids: HashSet::new(),
        }
    }
}

/// Compact pane selector active when window width < 1100px.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NotebookPaneTab {
    Sources,
    #[default]
    Chat,
    Studio,
}

/// Inline Add-Source composer mode inside the Sources panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddSourceMode {
    Url,
    WebSearch,
    Graphify,
    PasteText,
}

/// Hit returned by `tools/call("web_search")` awaiting user import selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebSearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
    pub importing: bool,
}

/// Active Source Inspector state displaying source text and highlighted citation lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceInspection {
    pub source_id: String,
    pub highlight_start_line: Option<usize>,
    pub highlight_end_line: Option<usize>,
    pub citation_number: Option<usize>,
}

/// Which text input inside `NotebookWorkspace` currently holds keyboard focus.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum NotebookFocusField {
    #[default]
    ChatInput,
    NotebookRename,
    UrlInput,
    WebSearchQuery,
    GraphifyQuery,
    PasteTitle,
    PasteBody,
    SourceFilter,
    NoteTitle(String),
    NoteBody(String),
    CellTitle(String),
    CellCode(String),
}

/// Single-field grapheme cursor/selection buffer used by Notebook editors.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NotebookTextState {
    pub cursor: usize,
    pub anchor: usize,
}

/// UI actions dispatched from the Notebooks view into `ChatView`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotebookAction {
    CreateNotebook,
    /// Creates a notebook, then runs the given action in it (the empty
    /// state's "start from a source" shortcuts).
    CreateNotebookThen(Box<NotebookAction>),
    SelectNotebook(String),
    ToggleSwitcher,
    StartRenameNotebook,
    CommitRenameNotebook,
    CancelRenameNotebook,
    DuplicateNotebook(String),
    DeleteNotebook(String),
    ExportMarkdown,
    SetCompactTab(NotebookPaneTab),
    ToggleSourcesPane,
    ToggleStudioPane,
    OpenAddSource(AddSourceMode),
    CloseAddSource,
    PickWorkspaceFiles,
    PickPdfFile,
    SubmitUrlSource,
    SubmitWebSearch,
    ImportWebSearchHit(usize),
    SubmitGraphifyQuery,
    SubmitPasteSource,
    ToggleSourceIncluded(String),
    SelectAllSources(bool),
    InspectSource {
        source_id: String,
        start_line: Option<usize>,
        end_line: Option<usize>,
        citation_number: Option<usize>,
    },
    CloseInspector,
    RefreshSource(String),
    RemoveSource(String),
    SendPrompt,
    StopGeneration,
    RetryTurn(String),
    CopyTurn(String),
    SaveTurnToNote(String),
    ClearChat,
    GenerateStudio(StudioGeneratorKind),
    AddBlankNote,
    ToggleNoteEdit(String),
    ToggleNotePin(String),
    DeleteNote(String),
    AddCodeCell(CellLanguage),
    ToggleCellLanguage(String),
    RunCell(String),
    StopCell(String),
    ClearCellOutput(String),
    SaveCellOutputAsSource(String),
    AskAiToFixCell(String),
    DeleteCell(String),
    FocusField(NotebookFocusField),
}

/// Top-level Notebooks state owned by `ChatView`, independent of work projects.
#[derive(Debug, Clone, PartialEq)]
pub struct NotebookWorkspace {
    pub storage_root: Option<PathBuf>,
    pub index: NotebookIndex,
    pub active_notebook: Option<Notebook>,
    pub source_texts: HashMap<String, String>,
    pub switcher_open: bool,
    pub renaming_notebook: bool,
    pub rename_draft: String,
    pub sources_collapsed: bool,
    pub studio_collapsed: bool,
    pub compact_tab: NotebookPaneTab,
    pub add_source_mode: Option<AddSourceMode>,
    pub add_source_busy: bool,
    pub url_draft: String,
    pub web_search_query: String,
    pub web_search_hits: Vec<WebSearchHit>,
    pub graphify_query: String,
    pub paste_title: String,
    pub paste_body: String,
    pub source_filter: String,
    pub inspector: Option<SourceInspection>,
    pub chat_draft: String,
    pub editing_note_ids: HashSet<String>,
    pub expanded_note_ids: HashSet<String>,
    pub focused_field: NotebookFocusField,
    pub text_state: NotebookTextState,
    pub active_chat_turn_id: Option<String>,
    pub active_acp_session_id: Option<String>,
    pub active_studio_job: Option<(StudioGeneratorKind, String)>,
    pub running_cell_id: Option<String>,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
}

impl Default for NotebookWorkspace {
    fn default() -> Self {
        Self::new()
    }
}

impl NotebookWorkspace {
    pub fn new() -> Self {
        Self {
            storage_root: super::store::default_notebooks_root(),
            index: NotebookIndex::default(),
            active_notebook: None,
            source_texts: HashMap::new(),
            switcher_open: false,
            renaming_notebook: false,
            rename_draft: String::new(),
            sources_collapsed: false,
            studio_collapsed: false,
            compact_tab: NotebookPaneTab::Chat,
            add_source_mode: None,
            add_source_busy: false,
            url_draft: String::new(),
            web_search_query: String::new(),
            web_search_hits: Vec::new(),
            graphify_query: String::new(),
            paste_title: String::new(),
            paste_body: String::new(),
            source_filter: String::new(),
            inspector: None,
            chat_draft: String::new(),
            editing_note_ids: HashSet::new(),
            expanded_note_ids: HashSet::new(),
            focused_field: NotebookFocusField::ChatInput,
            text_state: NotebookTextState::default(),
            active_chat_turn_id: None,
            active_acp_session_id: None,
            active_studio_job: None,
            running_cell_id: None,
            status_message: None,
            error_message: None,
        }
    }

    pub fn owns_acp_session(&self, session_id: &str) -> bool {
        self.active_acp_session_id.as_deref() == Some(session_id)
            || self.index.hidden_acp_session_ids.contains(session_id)
            || self
                .active_notebook
                .as_ref()
                .and_then(|nb| nb.acp_session_id.as_deref())
                == Some(session_id)
    }

    pub fn is_generating(&self) -> bool {
        self.active_chat_turn_id.is_some() || self.active_studio_job.is_some()
    }

    pub fn focus_field(&mut self, field: NotebookFocusField) {
        self.focused_field = field;
        let len = self.focused_text().len();
        self.text_state.cursor = len;
        self.text_state.anchor = len;
    }

    pub fn focused_text(&self) -> &str {
        match &self.focused_field {
            NotebookFocusField::ChatInput => &self.chat_draft,
            NotebookFocusField::NotebookRename => &self.rename_draft,
            NotebookFocusField::UrlInput => &self.url_draft,
            NotebookFocusField::WebSearchQuery => &self.web_search_query,
            NotebookFocusField::GraphifyQuery => &self.graphify_query,
            NotebookFocusField::PasteTitle => &self.paste_title,
            NotebookFocusField::PasteBody => &self.paste_body,
            NotebookFocusField::SourceFilter => &self.source_filter,
            NotebookFocusField::NoteTitle(id) => self
                .active_notebook
                .as_ref()
                .and_then(|nb| nb.notes.iter().find(|n| &n.id == id))
                .map(|n| n.title.as_str())
                .unwrap_or(""),
            NotebookFocusField::NoteBody(id) => self
                .active_notebook
                .as_ref()
                .and_then(|nb| nb.notes.iter().find(|n| &n.id == id))
                .map(|n| n.markdown.as_str())
                .unwrap_or(""),
            NotebookFocusField::CellTitle(id) => self
                .active_notebook
                .as_ref()
                .and_then(|nb| nb.cells.iter().find(|c| &c.id == id))
                .map(|c| c.title.as_str())
                .unwrap_or(""),
            NotebookFocusField::CellCode(id) => self
                .active_notebook
                .as_ref()
                .and_then(|nb| nb.cells.iter().find(|c| &c.id == id))
                .map(|c| c.code.as_str())
                .unwrap_or(""),
        }
    }

    fn with_focused_text_mut<R>(
        &mut self,
        f: impl FnOnce(&mut String, &mut usize, &mut usize) -> R,
    ) -> R {
        let mut cursor = self.text_state.cursor;
        let mut anchor = self.text_state.anchor;
        let result = match self.focused_field.clone() {
            NotebookFocusField::ChatInput => f(&mut self.chat_draft, &mut cursor, &mut anchor),
            NotebookFocusField::NotebookRename => {
                f(&mut self.rename_draft, &mut cursor, &mut anchor)
            }
            NotebookFocusField::UrlInput => f(&mut self.url_draft, &mut cursor, &mut anchor),
            NotebookFocusField::WebSearchQuery => {
                f(&mut self.web_search_query, &mut cursor, &mut anchor)
            }
            NotebookFocusField::GraphifyQuery => {
                f(&mut self.graphify_query, &mut cursor, &mut anchor)
            }
            NotebookFocusField::PasteTitle => f(&mut self.paste_title, &mut cursor, &mut anchor),
            NotebookFocusField::PasteBody => f(&mut self.paste_body, &mut cursor, &mut anchor),
            NotebookFocusField::SourceFilter => {
                f(&mut self.source_filter, &mut cursor, &mut anchor)
            }
            NotebookFocusField::NoteTitle(id) => {
                let mut dummy = String::new();
                if let Some(note) = self
                    .active_notebook
                    .as_mut()
                    .and_then(|nb| nb.notes.iter_mut().find(|n| n.id == id))
                {
                    f(&mut note.title, &mut cursor, &mut anchor)
                } else {
                    f(&mut dummy, &mut cursor, &mut anchor)
                }
            }
            NotebookFocusField::NoteBody(id) => {
                let mut dummy = String::new();
                if let Some(note) = self
                    .active_notebook
                    .as_mut()
                    .and_then(|nb| nb.notes.iter_mut().find(|n| n.id == id))
                {
                    note.updated_at = now_iso();
                    f(&mut note.markdown, &mut cursor, &mut anchor)
                } else {
                    f(&mut dummy, &mut cursor, &mut anchor)
                }
            }
            NotebookFocusField::CellTitle(id) => {
                let mut dummy = String::new();
                if let Some(cell) = self
                    .active_notebook
                    .as_mut()
                    .and_then(|nb| nb.cells.iter_mut().find(|c| c.id == id))
                {
                    f(&mut cell.title, &mut cursor, &mut anchor)
                } else {
                    f(&mut dummy, &mut cursor, &mut anchor)
                }
            }
            NotebookFocusField::CellCode(id) => {
                let mut dummy = String::new();
                if let Some(cell) = self
                    .active_notebook
                    .as_mut()
                    .and_then(|nb| nb.cells.iter_mut().find(|c| c.id == id))
                {
                    f(&mut cell.code, &mut cursor, &mut anchor)
                } else {
                    f(&mut dummy, &mut cursor, &mut anchor)
                }
            }
        };
        let max_len = self.focused_text().len();
        self.text_state.cursor = boundary(self.focused_text(), cursor.min(max_len));
        self.text_state.anchor = boundary(self.focused_text(), anchor.min(max_len));
        result
    }

    pub fn is_multiline_focus(&self) -> bool {
        matches!(
            self.focused_field,
            NotebookFocusField::ChatInput
                | NotebookFocusField::PasteBody
                | NotebookFocusField::NoteBody(_)
                | NotebookFocusField::CellCode(_)
        )
    }

    pub fn insert_text(&mut self, text: &str) {
        self.with_focused_text_mut(|buf, cursor, anchor| {
            insert_text(buf, cursor, anchor, text);
        });
    }

    pub fn backspace(&mut self) -> bool {
        self.with_focused_text_mut(text_backspace)
    }

    pub fn delete(&mut self) -> bool {
        self.with_focused_text_mut(text_delete)
    }

    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        self.with_focused_text_mut(|buf, cursor, anchor| {
            move_horizontal(buf, cursor, anchor, delta, selecting);
        });
    }

    pub fn move_cursor_edge(&mut self, to_end: bool, selecting: bool) {
        self.with_focused_text_mut(|buf, cursor, anchor| {
            move_to_edge(buf, cursor, anchor, to_end, selecting);
        });
    }

    pub fn select_all_text(&mut self) {
        self.with_focused_text_mut(|buf, cursor, anchor| {
            select_all(buf, cursor, anchor);
        });
    }

    pub fn selected_text(&self) -> String {
        let text = self.focused_text();
        selected_text(text, self.text_state.cursor, self.text_state.anchor)
    }

    pub fn cut_selected_text(&mut self) -> String {
        let selected = self.selected_text();
        if !selected.is_empty() {
            self.insert_text("");
        }
        selected
    }

    /// Handle plain editing keys; returns `true` when the event is consumed.
    pub fn handle_key(&mut self, key: &str, key_char: Option<&str>, shift: bool) -> bool {
        match key {
            "backspace" => {
                self.backspace();
                true
            }
            "delete" => {
                self.delete();
                true
            }
            "left" | "arrowleft" => {
                self.move_cursor(-1, shift);
                true
            }
            "right" | "arrowright" => {
                self.move_cursor(1, shift);
                true
            }
            "home" => {
                self.move_cursor_edge(false, shift);
                true
            }
            "end" => {
                self.move_cursor_edge(true, shift);
                true
            }
            "return" | "enter" if shift && self.is_multiline_focus() => {
                self.insert_text("\n");
                true
            }
            "tab" if matches!(self.focused_field, NotebookFocusField::CellCode(_)) => {
                self.insert_text("    ");
                true
            }
            "space" => {
                self.insert_text(" ");
                true
            }
            _ => {
                if let Some(ch) = key_char.filter(|s| !s.is_empty()) {
                    if ch.chars().all(|c| !c.is_control() || c == '\t') {
                        self.insert_text(ch);
                        return true;
                    }
                }
                false
            }
        }
    }
}
