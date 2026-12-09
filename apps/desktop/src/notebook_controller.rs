//! ChatView controller methods for Hex Notebooks (workspace lifecycle, ACP grounding, sources, Studio & cells).

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::*;
use hex_protocol::models::{SessionMode, SessionPromptParams};
use tokio::sync::watch;

use crate::acp_bridge::AcpEvent;
use crate::chat::ChatView;
use crate::theme::HermesTheme;
use crate::ui::notebooks::ingestion::{
    build_source_with_text, check_source_staleness, ingest_local_file, parse_graphify_result,
    parse_web_extract_result, parse_web_search_hits,
};
use crate::ui::notebooks::retrieval::{
    build_grounded_chat_prompt, build_studio_generator_prompt, chunk_source_text,
};
use crate::ui::notebooks::runner::{execute_python_cell, execute_shell_cell};
use crate::ui::notebooks::{
    generate_notebook_id, now_iso, store, AddSourceMode, CellLanguage, CellRunStatus, CodeCell,
    Notebook, NotebookAction, NotebookActionHandler, NotebookFocusField, NotebookIndex,
    NotebookPaneTab, NotebookTurn, SourceKind, StudioGeneratorKind, StudioNote, TurnRole,
    DEFAULT_CELL_TIMEOUT_SECS,
};
use crate::ui::payload::TextCopyHandler;

impl ChatView {
    /// Open the standalone Notebooks destination from sidebar or palette.
    pub fn open_notebooks(&mut self, cx: &mut Context<Self>) {
        if self.show_teams {
            self.persist_team_selection();
        }
        self.show_teams = false;
        self.shell.sidebar.team_active = false;
        self.show_extensions = false;
        self.shell.sidebar.extensions_active = false;
        self.show_tasks = false;
        self.shell.sidebar.tasks_active = false;
        self.show_home = false;
        self.show_notebooks = true;
        self.shell.sidebar.notebooks_active = true;
        self.ensure_notebooks_loaded(cx);
        self.refresh_notebook_staleness();
        cx.notify();
    }

    /// Leave the Notebooks destination while keeping standalone state persisted.
    pub fn close_notebooks(&mut self, cx: &mut Context<Self>) {
        self.persist_active_notebook();
        self.show_notebooks = false;
        self.shell.sidebar.notebooks_active = false;
        cx.notify();
    }

    fn ensure_notebooks_loaded(&mut self, cx: &mut Context<Self>) {
        if self.notebooks_workspace.active_notebook.is_some() {
            self.shell.sidebar.notebooks_count = self.notebooks_workspace.index.notebooks.len();
            return;
        }
        self.load_notebooks_store(cx);
    }

    /// Load standalone Notebooks from `storage_root` (`~/.hex/notebooks/`), independent of projects.
    pub fn load_notebooks_store(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.notebooks_workspace.storage_root.clone() else {
            self.notebooks_workspace.active_notebook = None;
            self.notebooks_workspace.source_texts.clear();
            self.shell.sidebar.notebooks_count = 0;
            self.notebooks_workspace.error_message =
                Some("Notebooks storage directory (~/.hex/notebooks/) is unavailable.".to_string());
            return;
        };
        self.notebooks_load_generation += 1;
        self.notebooks_workspace.inspector = None;
        self.notebooks_workspace.add_source_mode = None;
        self.notebooks_workspace.switcher_open = false;
        let loaded = store::open_active(&root);
        self.apply_notebooks_load(loaded, cx);
    }

    /// Startup variant: the store read runs on the shared runtime so opening
    /// the app is not gated on the notebooks directory. A synchronous visit to
    /// the Notebooks page while it is in flight supersedes this result.
    pub fn preload_notebooks_store(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.notebooks_workspace.storage_root.clone() else {
            self.load_notebooks_store(cx);
            return;
        };
        self.notebooks_load_generation += 1;
        let generation = self.notebooks_load_generation;
        self.notebooks_workspace.inspector = None;
        self.notebooks_workspace.add_source_mode = None;
        self.notebooks_workspace.switcher_open = false;
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let loaded = rt.spawn(async move { store::open_active(&root) }).await;
            _ = this.update(cx, |view, cx| {
                if view.notebooks_load_generation != generation {
                    return;
                }
                match loaded {
                    Ok(loaded) => view.apply_notebooks_load(loaded, cx),
                    Err(err) => view.apply_notebooks_load(
                        Err(anyhow::anyhow!("notebooks preload task failed: {err}")),
                        cx,
                    ),
                }
            });
        })
        .detach();
    }

    fn apply_notebooks_load(
        &mut self,
        loaded: anyhow::Result<(NotebookIndex, Option<Notebook>)>,
        cx: &mut Context<Self>,
    ) {
        match loaded {
            Ok((index, notebook)) => {
                self.notebooks_workspace.active_acp_session_id =
                    notebook.as_ref().and_then(|nb| nb.acp_session_id.clone());
                self.notebooks_workspace.index = index;
                self.notebooks_workspace.active_notebook = notebook;
                self.notebooks_workspace.source_texts.clear();
                self.notebooks_workspace.error_message = None;
                self.shell.sidebar.notebooks_count = self.notebooks_workspace.index.notebooks.len();
            }
            Err(err) => {
                self.notebooks_workspace.error_message =
                    Some(format!("Failed to load notebooks: {err}"));
                self.shell.sidebar.notebooks_count = 0;
            }
        }
        cx.notify();
    }

    pub(crate) fn persist_active_notebook(&mut self) {
        let Some(root) = self.notebooks_workspace.storage_root.clone() else {
            return;
        };
        if let Some(nb) = &self.notebooks_workspace.active_notebook {
            if let Err(err) = store::save_notebook(&root, &mut self.notebooks_workspace.index, nb) {
                self.notebooks_workspace.error_message =
                    Some(format!("Failed to save notebook: {err}"));
            }
            self.shell.sidebar.notebooks_count = self.notebooks_workspace.index.notebooks.len();
        }
    }

    fn notebook_exec_cwd(&self) -> PathBuf {
        if self.shell.sidebar.has_active_project && self.workspace.is_dir() {
            self.workspace.clone()
        } else if let Some(root) = &self.notebooks_workspace.storage_root {
            root.clone()
        } else {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
        }
    }

    fn refresh_notebook_staleness(&mut self) {
        let fallback = (self.shell.sidebar.has_active_project && self.workspace.is_dir())
            .then_some(self.workspace.as_path());
        if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
            check_source_staleness(fallback, &mut nb.sources);
        }
    }

    pub(crate) fn render_notebooks(
        &self,
        theme: &HermesTheme,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let viewport_w = f32::from(window.viewport_size().width);
        let sidebar_w = if self.shell.sidebar_collapsed {
            0.0
        } else {
            self.effective_sidebar_width(window)
        };
        let compact_mode = (viewport_w - sidebar_w) < 980.0;

        let weak = cx.entity().downgrade();
        let on_action: NotebookActionHandler = Rc::new(
            move |action: NotebookAction, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                weak.update(cx, |this, cx| this.handle_notebook_action(action, cx))
                    .ok();
            },
        );
        let weak_copy = cx.entity().downgrade();
        let on_copy: TextCopyHandler = Rc::new(
            move |text: &str, _: &ClickEvent, _: &mut Window, cx: &mut App| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.to_string()));
                weak_copy
                    .update(cx, |this, cx| {
                        this.show_toast("Copied to clipboard", cx);
                    })
                    .ok();
            },
        );

        self.notebooks_workspace
            .render(theme, compact_mode, &on_action, Some(&on_copy))
    }

    pub(crate) fn handle_notebook_action(
        &mut self,
        action: NotebookAction,
        cx: &mut Context<Self>,
    ) {
        self.notebooks_workspace.error_message = None;
        match action {
            NotebookAction::FocusField(field) => {
                self.notebooks_workspace.focus_field(field);
                cx.notify();
            }
            NotebookAction::ToggleSwitcher => {
                self.notebooks_workspace.switcher_open = !self.notebooks_workspace.switcher_open;
                cx.notify();
            }
            NotebookAction::CreateNotebook => {
                self.persist_active_notebook();
                let Some(root) = self.notebooks_workspace.storage_root.clone() else {
                    return;
                };
                let count = self.notebooks_workspace.index.notebooks.len() + 1;
                let title = format!("Notebook {count}");
                match store::create_notebook(&root, &mut self.notebooks_workspace.index, title) {
                    Ok(nb) => {
                        self.notebooks_workspace.active_acp_session_id = nb.acp_session_id.clone();
                        self.notebooks_workspace.active_notebook = Some(nb);
                        self.notebooks_workspace.source_texts.clear();
                        self.notebooks_workspace.inspector = None;
                        self.notebooks_workspace.switcher_open = false;
                        self.notebooks_workspace.editing_note_ids.clear();
                        self.shell.sidebar.notebooks_count =
                            self.notebooks_workspace.index.notebooks.len();
                    }
                    Err(err) => {
                        self.notebooks_workspace.error_message =
                            Some(format!("Could not create notebook: {err}"));
                    }
                }
                cx.notify();
            }
            NotebookAction::CreateNotebookThen(next) => {
                self.handle_notebook_action(NotebookAction::CreateNotebook, cx);
                if self.notebooks_workspace.active_notebook.is_some()
                    && self.notebooks_workspace.error_message.is_none()
                {
                    self.handle_notebook_action(*next, cx);
                }
            }
            NotebookAction::SelectNotebook(id) => {
                self.persist_active_notebook();
                let Some(root) = self.notebooks_workspace.storage_root.clone() else {
                    return;
                };
                match store::load_notebook(&root, &id) {
                    Ok(nb) => {
                        self.notebooks_workspace.index.last_active_notebook_id =
                            Some(nb.id.clone());
                        let _ = store::save_index(&root, &self.notebooks_workspace.index);
                        self.notebooks_workspace.active_acp_session_id = nb.acp_session_id.clone();
                        self.notebooks_workspace.active_notebook = Some(nb);
                        self.notebooks_workspace.source_texts.clear();
                        self.notebooks_workspace.inspector = None;
                        self.notebooks_workspace.switcher_open = false;
                        self.notebooks_workspace.editing_note_ids.clear();
                        self.refresh_notebook_staleness();
                    }
                    Err(err) => {
                        self.notebooks_workspace.error_message =
                            Some(format!("Failed to open notebook: {err}"));
                    }
                }
                cx.notify();
            }
            NotebookAction::StartRenameNotebook => {
                if let Some(nb) = &self.notebooks_workspace.active_notebook {
                    self.notebooks_workspace.rename_draft = nb.title.clone();
                    self.notebooks_workspace.renaming_notebook = true;
                    self.notebooks_workspace.switcher_open = false;
                    self.notebooks_workspace
                        .focus_field(NotebookFocusField::NotebookRename);
                }
                cx.notify();
            }
            NotebookAction::CommitRenameNotebook => {
                let next = self.notebooks_workspace.rename_draft.trim().to_string();
                if !next.is_empty() {
                    if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                        nb.title = next;
                        nb.updated_at = now_iso();
                    }
                    self.persist_active_notebook();
                }
                self.notebooks_workspace.renaming_notebook = false;
                self.notebooks_workspace
                    .focus_field(NotebookFocusField::ChatInput);
                cx.notify();
            }
            NotebookAction::CancelRenameNotebook => {
                self.notebooks_workspace.renaming_notebook = false;
                self.notebooks_workspace
                    .focus_field(NotebookFocusField::ChatInput);
                cx.notify();
            }
            NotebookAction::DuplicateNotebook(id) => {
                self.persist_active_notebook();
                let Some(root) = self.notebooks_workspace.storage_root.clone() else {
                    return;
                };
                match store::duplicate_notebook(&root, &mut self.notebooks_workspace.index, &id) {
                    Ok(nb) => {
                        self.notebooks_workspace.active_acp_session_id = nb.acp_session_id.clone();
                        self.notebooks_workspace.active_notebook = Some(nb);
                        self.notebooks_workspace.source_texts.clear();
                        self.notebooks_workspace.switcher_open = false;
                        self.shell.sidebar.notebooks_count =
                            self.notebooks_workspace.index.notebooks.len();
                    }
                    Err(err) => {
                        self.notebooks_workspace.error_message =
                            Some(format!("Could not duplicate notebook: {err}"));
                    }
                }
                cx.notify();
            }
            NotebookAction::DeleteNotebook(id) => {
                if self.notebooks_workspace.index.notebooks.len() <= 1 {
                    return;
                }
                let Some(root) = self.notebooks_workspace.storage_root.clone() else {
                    return;
                };
                match store::delete_notebook(&root, &mut self.notebooks_workspace.index, &id) {
                    Ok(Some(nb)) => {
                        self.notebooks_workspace.active_acp_session_id = nb.acp_session_id.clone();
                        self.notebooks_workspace.active_notebook = Some(nb);
                        self.notebooks_workspace.source_texts.clear();
                    }
                    Ok(None) => {
                        self.load_notebooks_store(cx);
                    }
                    Err(err) => {
                        self.notebooks_workspace.error_message =
                            Some(format!("Could not delete notebook: {err}"));
                    }
                }
                self.shell.sidebar.notebooks_count = self.notebooks_workspace.index.notebooks.len();
                self.notebooks_workspace.inspector = None;
                self.notebooks_workspace.switcher_open = false;
                cx.notify();
            }
            NotebookAction::ExportMarkdown => {
                self.export_active_notebook_markdown(cx);
            }
            NotebookAction::SetCompactTab(tab) => {
                self.notebooks_workspace.compact_tab = tab;
                cx.notify();
            }
            NotebookAction::ToggleSourcesPane => {
                self.notebooks_workspace.sources_collapsed =
                    !self.notebooks_workspace.sources_collapsed;
                cx.notify();
            }
            NotebookAction::ToggleStudioPane => {
                self.notebooks_workspace.studio_collapsed =
                    !self.notebooks_workspace.studio_collapsed;
                cx.notify();
            }
            NotebookAction::OpenAddSource(mode) => {
                if self.notebooks_workspace.add_source_mode == Some(mode) {
                    self.notebooks_workspace.add_source_mode = None;
                } else {
                    self.notebooks_workspace.add_source_mode = Some(mode);
                    let focus = match mode {
                        AddSourceMode::Url => NotebookFocusField::UrlInput,
                        AddSourceMode::WebSearch => NotebookFocusField::WebSearchQuery,
                        AddSourceMode::Graphify => NotebookFocusField::GraphifyQuery,
                        AddSourceMode::PasteText => NotebookFocusField::PasteTitle,
                    };
                    self.notebooks_workspace.focus_field(focus);
                }
                cx.notify();
            }
            NotebookAction::CloseAddSource => {
                self.notebooks_workspace.add_source_mode = None;
                self.notebooks_workspace
                    .focus_field(NotebookFocusField::ChatInput);
                cx.notify();
            }
            NotebookAction::PickWorkspaceFiles => {
                self.pick_and_ingest_workspace_files(cx);
            }
            NotebookAction::PickPdfFile => {
                self.pick_and_ingest_pdf(cx);
            }
            NotebookAction::SubmitUrlSource => {
                let url = self.notebooks_workspace.url_draft.trim().to_string();
                self.fetch_url_source(url, None, cx);
            }
            NotebookAction::SubmitWebSearch => {
                self.run_notebook_web_search(cx);
            }
            NotebookAction::ImportWebSearchHit(idx) => {
                if let Some(hit) = self.notebooks_workspace.web_search_hits.get_mut(idx) {
                    hit.importing = true;
                    let url = hit.url.clone();
                    cx.notify();
                    self.fetch_url_source(url, Some(idx), cx);
                }
            }
            NotebookAction::SubmitGraphifyQuery => {
                self.run_notebook_graphify_query(cx);
            }
            NotebookAction::SubmitPasteSource => {
                let title = self.notebooks_workspace.paste_title.clone();
                let body = self.notebooks_workspace.paste_body.clone();
                match crate::ui::notebooks::ingestion::ingest_pasted_text(&title, &body) {
                    Ok((src, text)) => {
                        self.add_ingested_source_to_active(src, text);
                        self.notebooks_workspace.paste_title.clear();
                        self.notebooks_workspace.paste_body.clear();
                        self.notebooks_workspace.add_source_mode = None;
                    }
                    Err(err) => {
                        self.notebooks_workspace.error_message = Some(err.to_string());
                    }
                }
                cx.notify();
            }
            NotebookAction::ToggleSourceIncluded(id) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    if let Some(src) = nb.sources.iter_mut().find(|s| s.id == id) {
                        src.included = !src.included;
                        nb.updated_at = now_iso();
                    }
                }
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::SelectAllSources(included) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    for src in &mut nb.sources {
                        src.included = included;
                    }
                    nb.updated_at = now_iso();
                }
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::InspectSource {
                source_id,
                start_line,
                end_line,
                citation_number,
            } => {
                self.notebooks_workspace.sources_collapsed = false;
                self.notebooks_workspace.compact_tab = NotebookPaneTab::Sources;
                self.ensure_source_text_loaded(&source_id);
                self.notebooks_workspace.inspector = Some(crate::ui::notebooks::SourceInspection {
                    source_id,
                    highlight_start_line: start_line,
                    highlight_end_line: end_line,
                    citation_number,
                });
                cx.notify();
            }
            NotebookAction::CloseInspector => {
                self.notebooks_workspace.inspector = None;
                cx.notify();
            }
            NotebookAction::RefreshSource(id) => {
                self.refresh_disk_source(id, cx);
            }
            NotebookAction::RemoveSource(id) => {
                if let Some(root) = self.notebooks_workspace.storage_root.clone() {
                    if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                        store::remove_source_from_notebook(&root, nb, &id);
                    }
                }
                self.notebooks_workspace.source_texts.remove(&id);
                if self
                    .notebooks_workspace
                    .inspector
                    .as_ref()
                    .is_some_and(|i| i.source_id == id)
                {
                    self.notebooks_workspace.inspector = None;
                }
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::SendPrompt => {
                let prompt = self.notebooks_workspace.chat_draft.trim().to_string();
                if !prompt.is_empty() {
                    self.notebooks_workspace.chat_draft.clear();
                    self.notebooks_workspace
                        .focus_field(NotebookFocusField::ChatInput);
                    self.submit_notebook_chat_prompt(prompt, cx);
                }
            }
            NotebookAction::StopGeneration => {
                if let Some(sid) = self.notebooks_workspace.active_acp_session_id.clone() {
                    let bridge = self.bridge.clone();
                    let rt = self.rt.clone();
                    cx.spawn(async move |_, _| {
                        let _ = rt
                            .spawn(async move { bridge.cancel_session(&sid).await })
                            .await;
                    })
                    .detach();
                }
                self.finish_active_notebook_generation(Some("Canceled by user.".to_string()));
                cx.notify();
            }
            NotebookAction::RetryTurn(turn_id) => {
                let question = self
                    .notebooks_workspace
                    .active_notebook
                    .as_ref()
                    .and_then(|nb| {
                        let pos = nb.turns.iter().position(|t| t.id == turn_id)?;
                        nb.turns[..pos]
                            .iter()
                            .rev()
                            .find(|t| t.role == TurnRole::User)
                            .map(|t| t.content.clone())
                    });
                if let Some(q) = question {
                    self.submit_notebook_chat_prompt(q, cx);
                }
            }
            NotebookAction::CopyTurn(turn_id) => {
                if let Some(content) = self
                    .notebooks_workspace
                    .active_notebook
                    .as_ref()
                    .and_then(|nb| nb.turns.iter().find(|t| t.id == turn_id))
                    .map(|t| t.content.clone())
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(content));
                    self.show_toast("Copied answer", cx);
                }
            }
            NotebookAction::SaveTurnToNote(turn_id) => {
                let saved = self
                    .notebooks_workspace
                    .active_notebook
                    .as_ref()
                    .and_then(|nb| nb.turns.iter().find(|t| t.id == turn_id).cloned());
                if let Some(turn) = saved {
                    let now = now_iso();
                    let title = turn
                        .content
                        .lines()
                        .find(|l| !l.trim().is_empty())
                        .map(|l| l.trim_start_matches('#').trim())
                        .unwrap_or("Saved Insight")
                        .chars()
                        .take(48)
                        .collect::<String>();
                    if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                        nb.notes.insert(
                            0,
                            StudioNote {
                                id: generate_notebook_id("note"),
                                title,
                                markdown: turn.content,
                                generator: None,
                                citations: turn.citations,
                                pinned: false,
                                created_at: now.clone(),
                                updated_at: now,
                            },
                        );
                        nb.updated_at = now_iso();
                    }
                    self.notebooks_workspace.studio_collapsed = false;
                    self.notebooks_workspace.compact_tab = NotebookPaneTab::Studio;
                    self.persist_active_notebook();
                    self.show_toast("Saved to Studio note", cx);
                    cx.notify();
                }
            }
            NotebookAction::ClearChat => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    nb.turns.clear();
                    nb.updated_at = now_iso();
                }
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::GenerateStudio(kind) => {
                self.submit_studio_generator(kind, cx);
            }
            NotebookAction::AddBlankNote => {
                let now = now_iso();
                let id = generate_notebook_id("note");
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    nb.notes.insert(
                        0,
                        StudioNote {
                            id: id.clone(),
                            title: "Untitled Note".to_string(),
                            markdown: String::new(),
                            generator: None,
                            citations: Vec::new(),
                            pinned: false,
                            created_at: now.clone(),
                            updated_at: now,
                        },
                    );
                    nb.updated_at = now_iso();
                }
                self.notebooks_workspace.editing_note_ids.insert(id.clone());
                self.notebooks_workspace
                    .focus_field(NotebookFocusField::NoteBody(id));
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::ToggleNoteEdit(id) => {
                if !self.notebooks_workspace.editing_note_ids.remove(&id) {
                    self.notebooks_workspace.editing_note_ids.insert(id.clone());
                    self.notebooks_workspace
                        .focus_field(NotebookFocusField::NoteBody(id));
                } else {
                    self.persist_active_notebook();
                    self.notebooks_workspace
                        .focus_field(NotebookFocusField::ChatInput);
                }
                cx.notify();
            }
            NotebookAction::ToggleNotePin(id) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    if let Some(note) = nb.notes.iter_mut().find(|n| n.id == id) {
                        note.pinned = !note.pinned;
                        note.updated_at = now_iso();
                    }
                    nb.notes.sort_by_key(|n| std::cmp::Reverse(n.pinned));
                    nb.updated_at = now_iso();
                }
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::DeleteNote(id) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    nb.notes.retain(|n| n.id != id);
                    nb.updated_at = now_iso();
                }
                self.notebooks_workspace.editing_note_ids.remove(&id);
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::AddCodeCell(lang) => {
                let id = generate_notebook_id("cell");
                let count = self
                    .notebooks_workspace
                    .active_notebook
                    .as_ref()
                    .map(|nb| nb.cells.len() + 1)
                    .unwrap_or(1);
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    nb.cells.push(CodeCell {
                        id: id.clone(),
                        title: format!("Cell {count}"),
                        language: lang,
                        code: match lang {
                            CellLanguage::Shell => "git status -s".to_string(),
                            CellLanguage::Python => "print('hello from notebook')".to_string(),
                        },
                        stdout: String::new(),
                        stderr: String::new(),
                        exit_code: None,
                        duration_ms: None,
                        runner_label: None,
                        status: CellRunStatus::Idle,
                        last_run_at: None,
                    });
                    nb.updated_at = now_iso();
                }
                self.notebooks_workspace
                    .focus_field(NotebookFocusField::CellCode(id));
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::ToggleCellLanguage(id) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    if let Some(cell) = nb.cells.iter_mut().find(|c| c.id == id) {
                        cell.language = cell.language.toggled();
                    }
                    nb.updated_at = now_iso();
                }
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::RunCell(id) => {
                self.run_notebook_code_cell(id, cx);
            }
            NotebookAction::StopCell(_id) => {
                if let Some(cancel_tx) = self.notebook_cell_cancel.take() {
                    let _ = cancel_tx.send(true);
                }
                cx.notify();
            }
            NotebookAction::ClearCellOutput(id) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    if let Some(cell) = nb.cells.iter_mut().find(|c| c.id == id) {
                        cell.stdout.clear();
                        cell.stderr.clear();
                        cell.exit_code = None;
                        cell.duration_ms = None;
                        cell.status = CellRunStatus::Idle;
                    }
                }
                self.persist_active_notebook();
                cx.notify();
            }
            NotebookAction::SaveCellOutputAsSource(id) => {
                let maybe_cell = self
                    .notebooks_workspace
                    .active_notebook
                    .as_ref()
                    .and_then(|nb| nb.cells.iter().find(|c| c.id == id).cloned());
                if let Some(cell) = maybe_cell {
                    let combined = if cell.stderr.is_empty() {
                        cell.stdout.clone()
                    } else if cell.stdout.is_empty() {
                        cell.stderr.clone()
                    } else {
                        format!("{}\n\n--- stderr ---\n{}", cell.stdout, cell.stderr)
                    };
                    if !combined.trim().is_empty() {
                        let (src, text) = build_source_with_text(
                            format!("{} Output", cell.title),
                            SourceKind::CellOutput {
                                cell_id: cell.id,
                                language: cell.language,
                            },
                            &combined,
                            None,
                        );
                        self.add_ingested_source_to_active(src, text);
                        self.show_toast("Cell output added as source", cx);
                    }
                }
                cx.notify();
            }
            NotebookAction::AskAiToFixCell(id) => {
                let maybe_cell = self
                    .notebooks_workspace
                    .active_notebook
                    .as_ref()
                    .and_then(|nb| nb.cells.iter().find(|c| c.id == id).cloned());
                if let Some(cell) = maybe_cell {
                    let prompt = format!(
                        "Debug and fix this {} cell (\"{}\") using the checked notebook sources if relevant.\n\nCode:\n```{}\n{}\n```\n\nError / Output:\n```text\n{}\n{}\n```",
                        cell.language.label(),
                        cell.title,
                        match cell.language {
                            CellLanguage::Shell => "bash",
                            CellLanguage::Python => "python",
                        },
                        cell.code,
                        cell.stderr,
                        cell.stdout,
                    );
                    self.notebooks_workspace.compact_tab = NotebookPaneTab::Chat;
                    self.submit_notebook_chat_prompt(prompt, cx);
                }
            }
            NotebookAction::DeleteCell(id) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    nb.cells.retain(|c| c.id != id);
                    nb.updated_at = now_iso();
                }
                self.persist_active_notebook();
                cx.notify();
            }
        }
    }

    /// Inspector bodies load on demand so an open notebook does not retain the
    /// full text of every source alongside the chunks already stored for it.
    fn ensure_source_text_loaded(&mut self, source_id: &str) {
        if self
            .notebooks_workspace
            .source_texts
            .contains_key(source_id)
        {
            return;
        }
        let Some(root) = self.notebooks_workspace.storage_root.clone() else {
            return;
        };
        let Some(notebook) = self.notebooks_workspace.active_notebook.as_ref() else {
            return;
        };
        if let Some(text) = store::source_text(&root, notebook, source_id) {
            self.notebooks_workspace
                .source_texts
                .insert(source_id.to_string(), text);
        }
    }

    fn add_ingested_source_to_active(
        &mut self,
        source: crate::ui::notebooks::NotebookSource,
        raw_text: String,
    ) {
        let Some(root) = self.notebooks_workspace.storage_root.clone() else {
            return;
        };
        if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
            if let Err(err) = store::save_source_text(&root, &nb.id, &source.id, &raw_text) {
                self.notebooks_workspace.error_message =
                    Some(format!("Failed to write source text: {err}"));
                return;
            }
            self.notebooks_workspace
                .source_texts
                .insert(source.id.clone(), raw_text);
            nb.sources.insert(0, source);
            nb.updated_at = now_iso();
        }
        self.persist_active_notebook();
    }

    fn pick_and_ingest_workspace_files(&mut self, cx: &mut Context<Self>) {
        let mut picker = rfd::AsyncFileDialog::new().set_title("Add Files to Notebook");
        if self.shell.sidebar.has_active_project && self.workspace.is_dir() {
            picker = picker.set_directory(&self.workspace);
        }
        let dialog = picker.pick_files();
        let rt = self.rt.clone();
        self.notebooks_workspace.add_source_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let files = dialog.await;
            let results = rt
                .spawn(async move {
                    let mut loaded = Vec::new();
                    let mut errs = Vec::new();
                    if let Some(handles) = files {
                        for handle in handles {
                            match ingest_local_file(handle.path()) {
                                Ok(pair) => loaded.push(pair),
                                Err(err) => errs.push(err.to_string()),
                            }
                        }
                    }
                    (loaded, errs)
                })
                .await
                .unwrap_or_default();
            this.update(cx, |view, cx| {
                view.notebooks_workspace.add_source_busy = false;
                for (src, txt) in results.0 {
                    view.add_ingested_source_to_active(src, txt);
                }
                if let Some(first_err) = results.1.first() {
                    view.notebooks_workspace.error_message = Some(first_err.clone());
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn pick_and_ingest_pdf(&mut self, cx: &mut Context<Self>) {
        let mut picker = rfd::AsyncFileDialog::new()
            .set_title("Add PDF Document to Notebook")
            .add_filter("PDF", &["pdf"]);
        if self.shell.sidebar.has_active_project && self.workspace.is_dir() {
            picker = picker.set_directory(&self.workspace);
        }
        let dialog = picker.pick_file();
        let rt = self.rt.clone();
        self.notebooks_workspace.add_source_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.await else {
                let _ = this.update(cx, |view, cx| {
                    view.notebooks_workspace.add_source_busy = false;
                    cx.notify();
                });
                return;
            };
            let path = file.path().to_path_buf();
            let res = rt
                .spawn(async move { crate::ui::notebooks::ingestion::ingest_pdf_file(&path).await })
                .await;
            this.update(cx, |view, cx| {
                view.notebooks_workspace.add_source_busy = false;
                match res {
                    Ok(Ok((src, txt))) => view.add_ingested_source_to_active(src, txt),
                    Ok(Err(err)) => {
                        view.notebooks_workspace.error_message = Some(err.to_string());
                    }
                    Err(err) => {
                        view.notebooks_workspace.error_message = Some(err.to_string());
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn fetch_url_source(&mut self, url: String, hit_index: Option<usize>, cx: &mut Context<Self>) {
        if url.is_empty() {
            return;
        }
        if !self.bridge.is_connected() {
            self.notebooks_workspace.error_message =
                Some("Connect to the HEX runtime before fetching URLs.".to_string());
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        self.notebooks_workspace.add_source_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let target = url.clone();
            let res = rt
                .spawn(async move {
                    bridge
                        .tools_call("web_extract", serde_json::json!({ "url": target }))
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                view.notebooks_workspace.add_source_busy = false;
                if let Some(ix) = hit_index {
                    if let Some(hit) = view.notebooks_workspace.web_search_hits.get_mut(ix) {
                        hit.importing = false;
                    }
                }
                match res {
                    Ok(Ok(resp)) => match parse_web_extract_result(&url, &resp.output_text()) {
                        Ok((mut src, txt)) => {
                            if let Some(ix) = hit_index {
                                if let Some(hit) = view.notebooks_workspace.web_search_hits.get(ix)
                                {
                                    src.kind = SourceKind::WebSearchResult {
                                        query: view.notebooks_workspace.web_search_query.clone(),
                                        url: hit.url.clone(),
                                    };
                                    if !hit.title.trim().is_empty() {
                                        src.title = hit.title.clone();
                                    }
                                }
                            }
                            view.add_ingested_source_to_active(src, txt);
                            if hit_index.is_none() {
                                view.notebooks_workspace.url_draft.clear();
                                view.notebooks_workspace.add_source_mode = None;
                            } else {
                                view.show_toast("Imported web source", cx);
                            }
                        }
                        Err(err) => view.notebooks_workspace.error_message = Some(err.to_string()),
                    },
                    Ok(Err(err)) => {
                        view.notebooks_workspace.error_message =
                            Some(format!("URL extract failed: {err}"));
                    }
                    Err(err) => {
                        view.notebooks_workspace.error_message =
                            Some(format!("URL extract task failed: {err}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run_notebook_web_search(&mut self, cx: &mut Context<Self>) {
        let query = self.notebooks_workspace.web_search_query.trim().to_string();
        if query.is_empty() {
            return;
        }
        if !self.bridge.is_connected() {
            self.notebooks_workspace.error_message =
                Some("Connect to the HEX runtime before running web search.".to_string());
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        self.notebooks_workspace.add_source_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .tools_call(
                            "web_search",
                            serde_json::json!({ "query": query, "max_results": 6 }),
                        )
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                view.notebooks_workspace.add_source_busy = false;
                match res {
                    Ok(Ok(resp)) => match parse_web_search_hits(&resp.output_text()) {
                        Ok(hits) => {
                            view.notebooks_workspace.web_search_hits = hits;
                            if view.notebooks_workspace.web_search_hits.is_empty() {
                                view.notebooks_workspace.status_message =
                                    Some("No web results found.".to_string());
                            }
                        }
                        Err(err) => view.notebooks_workspace.error_message = Some(err.to_string()),
                    },
                    Ok(Err(err)) => {
                        view.notebooks_workspace.error_message =
                            Some(format!("Web search failed: {err}"));
                    }
                    Err(err) => {
                        view.notebooks_workspace.error_message =
                            Some(format!("Web search task failed: {err}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn run_notebook_graphify_query(&mut self, cx: &mut Context<Self>) {
        let query = self.notebooks_workspace.graphify_query.trim().to_string();
        if query.is_empty() {
            return;
        }
        if !self.bridge.is_connected() {
            self.notebooks_workspace.error_message =
                Some("Connect to the HEX runtime before querying Graphify AST.".to_string());
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        self.notebooks_workspace.add_source_busy = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let q = query.clone();
            let res = rt
                .spawn(async move {
                    bridge
                        .tools_call("query_graphify", serde_json::json!({ "query": q }))
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                view.notebooks_workspace.add_source_busy = false;
                match res {
                    Ok(Ok(resp)) => match parse_graphify_result(&query, &resp.output_text()) {
                        Ok((src, txt)) => {
                            view.add_ingested_source_to_active(src, txt);
                            view.notebooks_workspace.graphify_query.clear();
                            view.notebooks_workspace.add_source_mode = None;
                        }
                        Err(err) => view.notebooks_workspace.error_message = Some(err.to_string()),
                    },
                    Ok(Err(err)) => {
                        view.notebooks_workspace.error_message =
                            Some(format!("Graphify query failed: {err}"));
                    }
                    Err(err) => {
                        view.notebooks_workspace.error_message =
                            Some(format!("Graphify task failed: {err}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn refresh_disk_source(&mut self, source_id: String, cx: &mut Context<Self>) {
        let Some(root) = self.notebooks_workspace.storage_root.clone() else {
            return;
        };
        let Some(path_str) = self
            .notebooks_workspace
            .active_notebook
            .as_ref()
            .and_then(|nb| nb.sources.iter().find(|s| s.id == source_id))
            .and_then(|s| s.disk_path().map(str::to_string))
        else {
            return;
        };
        let raw_path = PathBuf::from(&path_str);
        let full = if raw_path.is_absolute() {
            raw_path
        } else {
            self.notebook_exec_cwd().join(raw_path)
        };
        match ingest_local_file(&full) {
            Ok((fresh, text)) => {
                if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                    let nb_id = nb.id.clone();
                    if let Some(existing) = nb.sources.iter_mut().find(|s| s.id == source_id) {
                        existing.chunks = chunk_source_text(&existing.id, &text);
                        existing.char_count = fresh.char_count;
                        existing.estimated_tokens = fresh.estimated_tokens;
                        existing.content_hash = fresh.content_hash;
                        existing.disk_mtime_secs = fresh.disk_mtime_secs;
                        existing.stale = false;
                        existing.updated_at = now_iso();
                        let _ = store::save_source_text(&root, &nb_id, &existing.id, &text);
                    }
                    nb.updated_at = now_iso();
                }
                self.notebooks_workspace
                    .source_texts
                    .insert(source_id, text);
                self.persist_active_notebook();
                self.show_toast("Refreshed source from disk", cx);
            }
            Err(err) => {
                self.notebooks_workspace.error_message = Some(err.to_string());
            }
        }
        cx.notify();
    }

    fn submit_notebook_chat_prompt(&mut self, user_question: String, cx: &mut Context<Self>) {
        if self.notebooks_workspace.is_generating() {
            return;
        }
        if !self.bridge.is_connected() {
            self.notebooks_workspace.error_message =
                Some("Connect to the HEX runtime before asking Notebook questions.".to_string());
            cx.notify();
            return;
        }
        let Some(nb) = self.notebooks_workspace.active_notebook.as_mut() else {
            return;
        };
        let grounded = build_grounded_chat_prompt(nb, &user_question);
        let user_turn = NotebookTurn {
            id: generate_notebook_id("turn_u"),
            role: TurnRole::User,
            content: user_question,
            thought: None,
            citations: Vec::new(),
            streaming: false,
            error: None,
            created_at: now_iso(),
        };
        let assistant_id = generate_notebook_id("turn_a");
        let assistant_turn = NotebookTurn {
            id: assistant_id.clone(),
            role: TurnRole::Assistant,
            content: String::new(),
            thought: None,
            citations: grounded.citations,
            streaming: true,
            error: None,
            created_at: now_iso(),
        };
        nb.turns.push(user_turn);
        nb.turns.push(assistant_turn);
        nb.updated_at = now_iso();
        self.notebooks_workspace.active_chat_turn_id = Some(assistant_id.clone());
        let existing_sid = nb.acp_session_id.clone();
        self.persist_active_notebook();
        cx.notify();

        self.dispatch_notebook_acp_prompt(existing_sid, grounded.prompt, None, assistant_id, cx);
    }

    fn submit_studio_generator(&mut self, kind: StudioGeneratorKind, cx: &mut Context<Self>) {
        if self.notebooks_workspace.is_generating() {
            return;
        }
        if !self.bridge.is_connected() {
            self.notebooks_workspace.error_message =
                Some("Connect to the HEX runtime before generating Studio artifacts.".to_string());
            cx.notify();
            return;
        }
        let Some(nb) = self.notebooks_workspace.active_notebook.as_mut() else {
            return;
        };
        let grounded = build_studio_generator_prompt(nb, kind);
        let note_id = generate_notebook_id("note");
        let now = now_iso();
        nb.notes.insert(
            0,
            StudioNote {
                id: note_id.clone(),
                title: format!("{} — {}", kind.label(), nb.title),
                markdown: String::new(),
                generator: Some(kind),
                citations: grounded.citations,
                pinned: false,
                created_at: now.clone(),
                updated_at: now,
            },
        );
        nb.updated_at = now_iso();
        self.notebooks_workspace.active_studio_job = Some((kind, note_id.clone()));
        self.notebooks_workspace.studio_collapsed = false;
        self.notebooks_workspace.compact_tab = NotebookPaneTab::Studio;
        let existing_sid = nb.acp_session_id.clone();
        self.persist_active_notebook();
        cx.notify();

        self.dispatch_notebook_acp_prompt(
            existing_sid,
            grounded.prompt,
            Some(note_id),
            String::new(),
            cx,
        );
    }

    fn dispatch_notebook_acp_prompt(
        &mut self,
        existing_sid: Option<String>,
        grounded_prompt: String,
        target_note_id: Option<String>,
        target_turn_id: String,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let cwd = self.notebook_exec_cwd().to_string_lossy().to_string();
        let model = self.model_id.clone();

        cx.spawn(async move |this, cx| {
            let sid = match existing_sid {
                Some(id) => id,
                None => {
                    let create_bridge = bridge.clone();
                    let create_cwd = cwd.clone();
                    let create_model = model.clone();
                    match rt
                        .spawn(async move {
                            create_bridge
                                .new_session(Some(&create_cwd), create_model.as_deref())
                                .await
                        })
                        .await
                    {
                        Ok(Ok(id)) => {
                            let _ = this.update(cx, |view, _| {
                                if let Some(nb) = &mut view.notebooks_workspace.active_notebook {
                                    nb.acp_session_id = Some(id.clone());
                                }
                                view.notebooks_workspace.active_acp_session_id = Some(id.clone());
                                view.notebooks_workspace
                                    .index
                                    .hidden_acp_session_ids
                                    .insert(id.clone());
                                view.persist_active_notebook();
                            });
                            id
                        }
                        Ok(Err(err)) => {
                            let _ = this.update(cx, |view, cx| {
                                view.finish_active_notebook_generation(Some(format!(
                                    "Could not start notebook session: {err}"
                                )));
                                cx.notify();
                            });
                            return;
                        }
                        Err(err) => {
                            let _ = this.update(cx, |view, cx| {
                                view.finish_active_notebook_generation(Some(format!(
                                    "Notebook session task failed: {err}"
                                )));
                                cx.notify();
                            });
                            return;
                        }
                    }
                }
            };

            let _ = this.update(cx, |view, _| {
                view.notebooks_workspace.active_acp_session_id = Some(sid.clone());
                view.notebooks_workspace
                    .index
                    .hidden_acp_session_ids
                    .insert(sid.clone());
            });

            let send_bridge = bridge.clone();
            let send_sid = sid.clone();
            let res = rt
                .spawn(async move {
                    let mut params = SessionPromptParams::new_text(&send_sid, &grounded_prompt);
                    params.mode = Some(SessionMode::Plan);
                    send_bridge.send_prompt_params(params).await
                })
                .await;

            this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(resp)) => {
                        let content = resp.text_content().trim().to_string();
                        if !resp.is_completed() {
                            let err = if content.is_empty() {
                                format!("Notebook prompt ended with status: {}", resp.status)
                            } else {
                                content
                            };
                            view.finish_active_notebook_generation(Some(err));
                        } else {
                            if !content.is_empty() {
                                if let Some(note_id) = &target_note_id {
                                    if let Some(nb) = &mut view.notebooks_workspace.active_notebook
                                    {
                                        if let Some(note) =
                                            nb.notes.iter_mut().find(|n| &n.id == note_id)
                                        {
                                            if note.markdown.trim().is_empty() {
                                                note.markdown = content;
                                            }
                                        }
                                    }
                                } else if let Some(nb) =
                                    &mut view.notebooks_workspace.active_notebook
                                {
                                    if let Some(turn) =
                                        nb.turns.iter_mut().find(|t| t.id == target_turn_id)
                                    {
                                        if turn.content.trim().is_empty() {
                                            turn.content = content;
                                        }
                                    }
                                }
                            }
                            view.finish_active_notebook_generation(None);
                        }
                    }
                    Ok(Err(err)) => {
                        view.finish_active_notebook_generation(Some(format!(
                            "Notebook ACP prompt failed: {err}"
                        )));
                    }
                    Err(err) => {
                        view.finish_active_notebook_generation(Some(format!(
                            "Notebook prompt task aborted: {err}"
                        )));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn handle_notebook_acp_event(
        &mut self,
        event: AcpEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        match event {
            AcpEvent::TokenChunk { session_id, text }
                if self.notebooks_workspace.owns_acp_session(&session_id) =>
            {
                if let Some((_, note_id)) = &self.notebooks_workspace.active_studio_job {
                    let note_id = note_id.clone();
                    if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                        if let Some(note) = nb.notes.iter_mut().find(|n| n.id == note_id) {
                            note.markdown.push_str(&text);
                        }
                    }
                } else if let Some(turn_id) = &self.notebooks_workspace.active_chat_turn_id {
                    let turn_id = turn_id.clone();
                    if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                        if let Some(turn) = nb.turns.iter_mut().find(|t| t.id == turn_id) {
                            turn.content.push_str(&text);
                        }
                    }
                }
                cx.notify();
                true
            }
            AcpEvent::ThoughtChunk { session_id, text }
                if self.notebooks_workspace.owns_acp_session(&session_id) =>
            {
                if let Some(turn_id) = &self.notebooks_workspace.active_chat_turn_id {
                    let turn_id = turn_id.clone();
                    if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                        if let Some(turn) = nb.turns.iter_mut().find(|t| t.id == turn_id) {
                            let buf = turn.thought.get_or_insert_with(String::new);
                            buf.push_str(&text);
                        }
                    }
                }
                cx.notify();
                true
            }
            AcpEvent::TurnComplete { session_id }
                if self.notebooks_workspace.owns_acp_session(&session_id) =>
            {
                self.finish_active_notebook_generation(None);
                cx.notify();
                true
            }
            AcpEvent::TurnUsage { session_id, .. }
            | AcpEvent::ModeChanged { session_id, .. }
            | AcpEvent::SessionTitleUpdated { session_id, .. }
            | AcpEvent::ToolCall { session_id, .. }
            | AcpEvent::ToolResult { session_id, .. }
                if self.notebooks_workspace.owns_acp_session(&session_id) =>
            {
                true
            }
            _ => false,
        }
    }

    fn finish_active_notebook_generation(&mut self, error: Option<String>) {
        if let Some(turn_id) = self.notebooks_workspace.active_chat_turn_id.take() {
            if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                if let Some(turn) = nb.turns.iter_mut().find(|t| t.id == turn_id) {
                    turn.streaming = false;
                    if let Some(err) = error.clone() {
                        turn.error = Some(err);
                    }
                }
                nb.updated_at = now_iso();
            }
        }
        if let Some((_, note_id)) = self.notebooks_workspace.active_studio_job.take() {
            if let Some(err) = error.clone() {
                self.notebooks_workspace.error_message = Some(err);
            }
            if let Some(nb) = &mut self.notebooks_workspace.active_notebook {
                if let Some(note) = nb.notes.iter_mut().find(|n| n.id == note_id) {
                    note.updated_at = now_iso();
                }
                nb.updated_at = now_iso();
            }
        }
        self.persist_active_notebook();
    }

    fn run_notebook_code_cell(&mut self, cell_id: String, cx: &mut Context<Self>) {
        if self.notebooks_workspace.running_cell_id.is_some() {
            return;
        }
        let Some((nb_id, lang, code)) =
            self.notebooks_workspace
                .active_notebook
                .as_mut()
                .and_then(|nb| {
                    let nb_id = nb.id.clone();
                    let cell = nb.cells.iter_mut().find(|c| c.id == cell_id)?;
                    cell.status = CellRunStatus::Running;
                    cell.stdout.clear();
                    cell.stderr.clear();
                    Some((nb_id, cell.language, cell.code.clone()))
                })
        else {
            return;
        };

        let (cancel_tx, cancel_rx) = watch::channel(false);
        self.notebook_cell_cancel = Some(cancel_tx);
        self.notebooks_workspace.running_cell_id = Some(cell_id.clone());
        cx.notify();

        let ws = self.notebook_exec_cwd();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let timeout = Duration::from_secs(DEFAULT_CELL_TIMEOUT_SECS);

        cx.spawn(async move |this, cx| {
            let result = rt
                .spawn(async move {
                    match lang {
                        CellLanguage::Shell => {
                            execute_shell_cell(&ws, &code, timeout, cancel_rx).await
                        }
                        CellLanguage::Python => {
                            execute_python_cell(
                                &ws,
                                &nb_id,
                                &code,
                                Some(&bridge),
                                timeout,
                                cancel_rx,
                            )
                            .await
                        }
                    }
                })
                .await;
            this.update(cx, |view, cx| {
                view.notebooks_workspace.running_cell_id = None;
                view.notebook_cell_cancel = None;
                if let Ok(out) = result {
                    if let Some(nb) = &mut view.notebooks_workspace.active_notebook {
                        if let Some(cell) = nb.cells.iter_mut().find(|c| c.id == cell_id) {
                            cell.stdout = out.stdout;
                            cell.stderr = out.stderr;
                            cell.exit_code = out.exit_code;
                            cell.duration_ms = Some(out.duration_ms);
                            cell.runner_label = Some(out.runner_label);
                            cell.status = out.status;
                            cell.last_run_at = Some(now_iso());
                        }
                        nb.updated_at = now_iso();
                    }
                    view.persist_active_notebook();
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn export_active_notebook_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.notebooks_workspace.storage_root.clone() else {
            return;
        };
        let Some(nb) = &self.notebooks_workspace.active_notebook else {
            return;
        };
        let markdown = store::export_notebook_markdown(nb);
        let export_dir = root.join("exports");
        if std::fs::create_dir_all(&export_dir).is_err() {
            self.notebooks_workspace.error_message =
                Some("Failed to create notebooks/exports directory.".to_string());
            cx.notify();
            return;
        }
        let slug: String = nb
            .title
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect();
        let target = export_dir.join(format!("{}.md", slug.trim_matches('-')));
        match std::fs::write(&target, markdown) {
            Ok(()) => {
                self.show_toast(format!("Exported {}", target.display()), cx);
            }
            Err(err) => {
                self.notebooks_workspace.error_message = Some(format!("Export failed: {err}"));
            }
        }
        cx.notify();
    }

    pub(crate) fn handle_notebook_enter(&mut self, cx: &mut Context<Self>) {
        match self.notebooks_workspace.focused_field.clone() {
            NotebookFocusField::ChatInput => {
                self.handle_notebook_action(NotebookAction::SendPrompt, cx)
            }
            NotebookFocusField::NotebookRename => {
                self.handle_notebook_action(NotebookAction::CommitRenameNotebook, cx)
            }
            NotebookFocusField::UrlInput => {
                self.handle_notebook_action(NotebookAction::SubmitUrlSource, cx)
            }
            NotebookFocusField::WebSearchQuery => {
                self.handle_notebook_action(NotebookAction::SubmitWebSearch, cx)
            }
            NotebookFocusField::GraphifyQuery => {
                self.handle_notebook_action(NotebookAction::SubmitGraphifyQuery, cx)
            }
            NotebookFocusField::NoteBody(_)
            | NotebookFocusField::CellCode(_)
            | NotebookFocusField::PasteBody => {
                self.notebooks_workspace.insert_text("\n");
                cx.notify();
            }
            _ => {}
        }
    }

    pub(crate) fn handle_notebook_escape(&mut self, cx: &mut Context<Self>) {
        if self.notebooks_workspace.renaming_notebook {
            self.handle_notebook_action(NotebookAction::CancelRenameNotebook, cx);
        } else if self.notebooks_workspace.switcher_open {
            self.notebooks_workspace.switcher_open = false;
            cx.notify();
        } else if self.notebooks_workspace.add_source_mode.is_some() {
            self.handle_notebook_action(NotebookAction::CloseAddSource, cx);
        } else if self.notebooks_workspace.inspector.is_some() {
            self.handle_notebook_action(NotebookAction::CloseInspector, cx);
        } else {
            self.close_notebooks(cx);
        }
    }

    #[doc(hidden)]
    pub fn set_notebooks_root_for_test(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        self.notebooks_workspace.storage_root = Some(root);
        self.notebooks_workspace.active_notebook = None;
        self.load_notebooks_store(cx);
    }

    #[doc(hidden)]
    pub fn active_notebook_id_for_test(&self) -> Option<String> {
        self.notebooks_workspace
            .active_notebook
            .as_ref()
            .map(|nb| nb.id.clone())
    }

    #[doc(hidden)]
    pub fn focus_notebook_field_for_test(&mut self, field: NotebookFocusField, value: &str) {
        self.notebooks_workspace.focus_field(field);
        self.notebooks_workspace.select_all_text();
        self.notebooks_workspace.insert_text(value);
    }

    #[doc(hidden)]
    pub fn notebook_sources_len_for_test(&self) -> usize {
        self.notebooks_workspace
            .active_notebook
            .as_ref()
            .map(|nb| nb.sources.len())
            .unwrap_or(0)
    }

    #[doc(hidden)]
    pub fn notebook_turns_len_for_test(&self) -> usize {
        self.notebooks_workspace
            .active_notebook
            .as_ref()
            .map(|nb| nb.turns.len())
            .unwrap_or(0)
    }

    #[doc(hidden)]
    pub fn notebook_notes_len_for_test(&self) -> usize {
        self.notebooks_workspace
            .active_notebook
            .as_ref()
            .map(|nb| nb.notes.len())
            .unwrap_or(0)
    }

    #[doc(hidden)]
    pub fn notebook_is_generating_for_test(&self) -> bool {
        self.notebooks_workspace.is_generating()
    }

    #[doc(hidden)]
    pub fn notebook_acp_session_id_for_test(&self) -> Option<&str> {
        self.notebooks_workspace.active_acp_session_id.as_deref()
    }

    #[doc(hidden)]
    pub fn last_notebook_turn_id_for_test(&self) -> Option<String> {
        self.notebooks_workspace
            .active_notebook
            .as_ref()
            .and_then(|nb| nb.turns.last())
            .map(|t| t.id.clone())
    }

    #[doc(hidden)]
    pub fn last_notebook_cell_id_for_test(&self) -> Option<String> {
        self.notebooks_workspace
            .active_notebook
            .as_ref()
            .and_then(|nb| nb.cells.last())
            .map(|c| c.id.clone())
    }

    #[doc(hidden)]
    pub fn notebook_cell_stdout_for_test(&self, cell_id: &str) -> Option<&str> {
        self.notebooks_workspace
            .active_notebook
            .as_ref()
            .and_then(|nb| nb.cells.iter().find(|c| c.id == cell_id))
            .map(|c| c.stdout.as_str())
    }
}
