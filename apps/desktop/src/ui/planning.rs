use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::prelude::{FluentBuilder, InteractiveElement, StatefulInteractiveElement};
use gpui::*;
use hex_protocol::models::{ClarifyRequestNotification, PlanArtifact, TodoItem, TodoStatus};

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::message::render_markdown;
use crate::ui::motion;
use crate::ui::payload::ScrollablePayload;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct PlanningState {
    pub todos: Vec<TodoItem>,
    pub clarification: Option<ClarificationState>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClarificationState {
    pub request: ClarifyRequestNotification,
    pub submitting: bool,
}

impl PlanningState {
    pub fn request_clarification(
        &mut self,
        request: ClarifyRequestNotification,
    ) -> Option<ClarifyRequestNotification> {
        if self
            .clarification
            .as_ref()
            .is_some_and(|state| state.request.clarify_id == request.clarify_id)
        {
            return None;
        }
        let replaced = self.clarification.take().map(|state| state.request);
        self.clarification = Some(ClarificationState {
            request,
            submitting: false,
        });
        replaced
    }

    pub fn finish_clarification(&mut self, clarify_id: &str) -> bool {
        let matches = self
            .clarification
            .as_ref()
            .is_some_and(|state| state.request.clarify_id == clarify_id);
        if matches {
            self.clarification = None;
        }
        matches
    }
}

pub fn is_planning_tool(tool_name: &str) -> bool {
    matches!(tool_name, "todo" | "clarify")
}

pub type ClarifyChoiceHandler = Rc<dyn Fn(&str, &ClickEvent, &mut Window, &mut App)>;
pub type ClarifySkipHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(Clone, Default)]
pub struct ClarificationHandlers {
    pub choose: Option<ClarifyChoiceHandler>,
    pub skip: Option<ClarifySkipHandler>,
}

impl ClarificationState {
    pub fn render(&self, theme: &HermesTheme, handlers: &ClarificationHandlers) -> Stateful<Div> {
        let request = &self.request;
        let selector = format!("clarification_{}", motion::slot(&request.clarify_id));
        let pending_border: Rgba = theme.warning_border();
        let mut card = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space(10.0))
            .p(theme.space(14.0))
            .rounded(px(crate::theme::RadiusTokens::PANEL))
            .border_1()
            .border_color(if self.submitting {
                theme.mockup_border
            } else {
                pending_border
            })
            .bg(if self.submitting {
                theme.mockup_surface
            } else {
                theme.mockup_surface_raised
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(theme.space(7.0))
                    .text_size(theme.font(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if self.submitting {
                        theme.mockup_text_muted
                    } else {
                        theme.warning_amber()
                    })
                    .child(icon_svg("design", 14.0).text_color(if self.submitting {
                        theme.mockup_text_muted
                    } else {
                        theme.warning_amber()
                    }))
                    .child(if self.submitting {
                        "Sending clarification…"
                    } else {
                        "Needs your decision"
                    }),
            )
            .child(
                div()
                    .w_full()
                    .text_size(theme.font(14.5))
                    .line_height(px(21.0))
                    .text_color(theme.mockup_text_bright)
                    .child(request.question.clone()),
            );

        if !request.context.trim().is_empty() {
            card = card.child(
                div()
                    .w_full()
                    .text_size(theme.font(12.0))
                    .line_height(px(18.0))
                    .text_color(theme.mockup_text_muted)
                    .child(request.context.clone()),
            );
        }

        if !request.options.is_empty() {
            let mut options = div().w_full().flex().flex_wrap().gap(theme.space(7.0));
            for (index, option) in request.options.iter().enumerate() {
                let option = option.clone();
                let choose = handlers.choose.clone();
                let id = format!(
                    "clarify_option_{}_{}",
                    motion::slot(&request.clarify_id),
                    index
                );
                let mut button =
                    planning_button(id, option.clone(), !self.submitting, false, theme);
                if let Some(choose) = choose {
                    button = button
                        .on_click(move |event, window, cx| choose(&option, event, window, cx));
                }
                options = options.child(button);
            }
            card = card.child(options);
        }

        let mut footer = div()
            .w_full()
            .flex()
            .flex_row()
            .items_center()
            .gap(theme.space(8.0));
        footer = footer.child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(theme.font(11.5))
                .line_height(px(17.0))
                .text_color(theme.mockup_text_dim)
                .child(if request.allow_freeform {
                    "Type your answer in the composer below."
                } else {
                    "Choose an option or skip this question."
                }),
        );
        let skip = handlers.skip.clone();
        let mut skip_button = planning_button(
            format!("clarify_skip_{}", motion::slot(&request.clarify_id)),
            "Skip".to_string(),
            !self.submitting,
            false,
            theme,
        );
        if let Some(skip) = skip {
            skip_button = skip_button.on_click(move |event, window, cx| skip(event, window, cx));
        }
        card = card.child(footer.child(skip_button));
        card
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClarifyOutcome {
    Answered(String),
    Skipped,
    Closed(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct ClarifyCard {
    pub request: ClarifyRequestNotification,
    pub outcome: ClarifyOutcome,
}

impl ClarifyCard {
    pub fn render(&self, theme: &HermesTheme) -> Div {
        let (label, color, detail) = match &self.outcome {
            ClarifyOutcome::Answered(answer) => (
                "Answered",
                theme.sage_fg(),
                Some(format!("Your answer: {answer}")),
            ),
            ClarifyOutcome::Skipped => ("Skipped", theme.mockup_text_dim, None),
            ClarifyOutcome::Closed(reason) => {
                ("Closed", theme.mockup_text_dim, Some(reason.clone()))
            }
        };
        let mut card = planning_card(theme, color).child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(theme.space(7.0))
                .child(icon_svg("design", 14.0).text_color(color))
                .child(
                    div()
                        .flex_1()
                        .text_size(theme.font(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.mockup_text)
                        .child(self.request.question.clone()),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(theme.font(11.0))
                        .text_color(color)
                        .child(label),
                ),
        );
        if let Some(detail) = detail.filter(|detail| !detail.trim().is_empty()) {
            card = card.child(
                div()
                    .text_size(theme.font(12.0))
                    .line_height(px(18.0))
                    .text_color(theme.mockup_text_muted)
                    .child(detail),
            );
        }
        card
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlanAction {
    Copy,
    Open,
    Implement,
    Refine,
}

pub type PlanActionHandler = Rc<dyn Fn(&str, PlanAction, &ClickEvent, &mut Window, &mut App)>;

static NEXT_PLAN_CARD_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, PartialEq)]
pub struct PlanArtifactCard {
    pub plan: PlanArtifact,
    instance_id: u64,
}

impl PlanArtifactCard {
    pub fn new(plan: PlanArtifact) -> Self {
        Self {
            plan,
            instance_id: NEXT_PLAN_CARD_ID.fetch_add(1, Ordering::Relaxed),
        }
    }

    pub fn instance_id(&self) -> u64 {
        self.instance_id
    }

    pub fn confined_workspace_path(&self, workspace: &Path) -> Option<PathBuf> {
        let relative = Path::new(&self.plan.path);
        if relative.is_absolute()
            || relative.extension().and_then(|ext| ext.to_str()) != Some("md")
            || relative.components().any(|component| {
                matches!(
                    component,
                    Component::ParentDir | Component::RootDir | Component::Prefix(_)
                )
            })
        {
            return None;
        }
        let mut components = relative.components();
        if !matches!(components.next(), Some(Component::Normal(part)) if part == ".hex")
            || !matches!(components.next(), Some(Component::Normal(part)) if part == "plans")
            || components.next().is_none()
        {
            return None;
        }

        let workspace = workspace.canonicalize().ok()?;
        let plans_root = workspace.join(".hex/plans").canonicalize().ok()?;
        if !plans_root.starts_with(&workspace) {
            return None;
        }
        let target = workspace.join(relative).canonicalize().ok()?;
        target.starts_with(plans_root).then_some(target)
    }

    pub fn render(&self, theme: &HermesTheme, on_action: Option<&PlanActionHandler>) -> Div {
        let path = self.plan.path.clone();
        let title = if self.plan.title.trim().is_empty() {
            "Implementation Plan"
        } else {
            self.plan.title.trim()
        };
        let preview_id = format!("plan_preview_{}", self.instance_id);
        let preview = match self.plan.markdown.as_deref() {
            Some(markdown) if !markdown.trim().is_empty() => {
                render_markdown(markdown, theme, &format!("plan_{}", self.instance_id), None)
            }
            _ => div()
                .text_size(theme.font(12.5))
                .text_color(theme.mockup_text_dim)
                .child("Plan content was not included in this notification."),
        };
        let mut actions = div().w_full().flex().flex_wrap().gap(theme.space(7.0));
        for action in [
            PlanAction::Copy,
            PlanAction::Open,
            PlanAction::Implement,
            PlanAction::Refine,
        ] {
            let handler = on_action.cloned();
            let action_path = path.clone();
            let mut button = planning_button(
                format!("plan_{}_{}", action.label(), self.instance_id),
                action.label().to_string(),
                handler.is_some(),
                matches!(action, PlanAction::Implement),
                theme,
            );
            if let Some(handler) = handler {
                button = button.on_click(move |event, window, cx| {
                    handler(&action_path, action, event, window, cx)
                });
            } else {
                button = button.tooltip(crate::ui::pill::text_tooltip(
                    "Action unavailable for this plan preview",
                ));
            }
            actions = actions.child(button);
        }

        planning_card(theme, theme.accent_blue())
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(theme.space(9.0))
                    .child(icon_svg("files", 14.0).text_color(theme.accent_blue()))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(theme.space(3.0))
                            .child(
                                div()
                                    .text_size(theme.font(13.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.mockup_text_bright)
                                    .child(title.to_string()),
                            )
                            .child(
                                div()
                                    .font_family(theme.font_mono()[0].clone())
                                    .text_size(theme.font(11.0))
                                    .text_color(theme.mockup_text_dim)
                                    .child(path.clone()),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .debug_selector(move || preview_id)
                    .child(preview),
            )
            .child(actions)
    }
}

impl PlanAction {
    pub fn label(self) -> &'static str {
        match self {
            PlanAction::Copy => "Copy",
            PlanAction::Open => "Open",
            PlanAction::Implement => "Implement Plan",
            PlanAction::Refine => "Refine Plan",
        }
    }
}

pub fn todos_all_complete(todos: &[TodoItem]) -> bool {
    !todos.is_empty()
        && todos
            .iter()
            .all(|todo| matches!(todo.status, TodoStatus::Completed | TodoStatus::Cancelled))
}

pub fn default_todos_expanded(todos: &[TodoItem]) -> bool {
    !todos_all_complete(todos)
}

pub fn render_todo_stack(todos: &[TodoItem], theme: &HermesTheme) -> Option<Div> {
    render_todo_stack_collapsible(todos, default_todos_expanded(todos), theme, None, None)
}

pub fn render_todo_stack_collapsible(
    todos: &[TodoItem],
    expanded: bool,
    theme: &HermesTheme,
    on_toggle: Option<Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
    reveal: Option<(motion::RevealMotion, &App)>,
) -> Option<Div> {
    if todos.is_empty() {
        return None;
    }
    let completed = todos
        .iter()
        .filter(|todo| todo.status == TodoStatus::Completed)
        .count();
    let in_progress = todos
        .iter()
        .filter(|todo| todo.status == TodoStatus::InProgress)
        .count();
    let values = reveal.map(|(reveal, cx)| reveal.values(cx));
    let progress = values
        .map(|v| v.spatial.clamp(0.0, 1.0))
        .unwrap_or(f32::from(expanded));
    let body_visible = values.map_or(expanded, motion::RevealValues::is_visible);

    let chevron = svg()
        .path("icons/chevron-right.svg")
        .w(px(12.0))
        .h(px(12.0))
        .flex_none()
        .text_color(theme.mockup_text_dim)
        .with_transformation(Transformation::rotate(radians(
            progress * std::f32::consts::FRAC_PI_2,
        )));

    let header = div()
        .w_full()
        .flex()
        .flex_row()
        .items_center()
        .gap(theme.space(7.0))
        .child(chevron)
        .child(
            div()
                .flex_1()
                .text_size(theme.font(11.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.mockup_text_muted)
                .child(format!("Tasks  {completed}/{} complete", todos.len())),
        )
        .when(in_progress > 0, |row| {
            row.child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.warning_amber())
                    .child(format!("{in_progress} active")),
            )
        });
    let header: AnyElement = match on_toggle {
        Some(handler) => header
            .id("todo_stack_header")
            .debug_selector(|| "todo_stack_header".into())
            .cursor_pointer()
            .rounded(px(crate::theme::RadiusTokens::CONTROL))
            .on_click(move |event, window, cx| handler(event, window, cx))
            .into_any_element(),
        None => header.into_any_element(),
    };

    let mut card = div()
        .w_full()
        .flex()
        .flex_col()
        .px(theme.space(14.0))
        .py(theme.space(10.0))
        .rounded(px(crate::theme::RadiusTokens::CARD))
        .bg(theme.mockup_surface)
        .child(header);

    if body_visible {
        let mut rows = div()
            .w_full()
            .pt(theme.space(10.0))
            .flex()
            .flex_col()
            .gap(theme.space(5.0))
            .max_h(px(186.0))
            .scroll_y("todo_stack_scroll")
            .debug_selector(|| "todo_stack_rows".into());
        for todo in todos {
            let (marker, color) = match todo.status {
                TodoStatus::Pending => ("[ ]", theme.mockup_text_dim),
                TodoStatus::InProgress => ("[~]", theme.warning_amber()),
                TodoStatus::Completed => ("[x]", theme.accent_blue()),
                TodoStatus::Cancelled => ("[-]", theme.mockup_text_dim),
            };
            let id = format!("todo_{}", motion::slot(&todo.id));
            rows = rows.child(
                div()
                    .id(SharedString::from(id.clone()))
                    .debug_selector(move || id)
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_start()
                    .gap(theme.space(8.0))
                    .child(
                        div()
                            .font_family(theme.font_mono()[0].clone())
                            .text_size(theme.font(11.5))
                            .text_color(color)
                            .child(marker),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(theme.font(12.5))
                            .line_height(px(18.0))
                            .text_color(if todo.status == TodoStatus::Cancelled {
                                theme.mockup_text_dim
                            } else {
                                theme.mockup_text
                            })
                            .child(todo.content.clone()),
                    ),
            );
        }
        let rows = if let (Some((reveal, _)), Some(values)) = (reveal, values) {
            reveal.collapsible(rows, values).into_any_element()
        } else {
            rows.into_any_element()
        };
        card = card.child(rows);
    }

    Some(card)
}

fn planning_card(theme: &HermesTheme, border: Rgba) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(theme.space(10.0))
        .p(theme.space(14.0))
        .rounded(px(crate::theme::RadiusTokens::PANEL))
        .border_1()
        .border_color(border)
        .bg(theme.mockup_surface)
}

fn planning_button(
    id: String,
    label: String,
    enabled: bool,
    primary: bool,
    theme: &HermesTheme,
) -> Stateful<Div> {
    let selector = format!("planning_{}", motion::slot(&id));
    let state = if enabled {
        crate::ui::interaction::ControlState::Rest
    } else {
        crate::ui::interaction::ControlState::Disabled
    };
    let resolved = crate::ui::interaction::resolve_style(
        theme,
        crate::ui::interaction::ControlClass::Control,
        state,
    );
    div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .min_h(px(30.0))
        .px(theme.space(10.0))
        .py(theme.space(5.0))
        .rounded(px(resolved.radius))
        .border_1()
        .border_color(if primary && enabled {
            theme.accent_blue()
        } else {
            theme.mockup_border_strong
        })
        .bg(if primary && enabled {
            theme.accent_blue()
        } else {
            resolved.bg
        })
        .text_size(theme.font(11.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(if primary && enabled {
            theme.mockup_body
        } else {
            resolved.fg
        })
        .child(label)
        .when(enabled, |this| {
            this.cursor_pointer().hover(|this| this.opacity(0.86))
        })
        .when(!enabled, |this| this.opacity(resolved.opacity))
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn plan(path: &str) -> PlanArtifactCard {
        PlanArtifactCard::new(PlanArtifact {
            path: path.to_string(),
            title: "Test Plan".to_string(),
            markdown: Some("# Test\n\n- Step".to_string()),
        })
    }

    #[test]
    fn planning_tools_are_hidden_without_hiding_real_work() {
        assert!(is_planning_tool("todo"));
        assert!(is_planning_tool("clarify"));
        assert!(!is_planning_tool("bash"));
        assert!(!is_planning_tool("write_plan"));
    }

    #[test]
    fn todo_stack_tracks_all_lifecycle_states() {
        let todos = vec![
            TodoItem {
                id: "1".to_string(),
                content: "Inspect".to_string(),
                status: TodoStatus::Completed,
                parent: None,
                updated_at: None,
            },
            TodoItem {
                id: "2".to_string(),
                content: "Plan".to_string(),
                status: TodoStatus::InProgress,
                parent: Some("1".to_string()),
                updated_at: None,
            },
            TodoItem {
                id: "3".to_string(),
                content: "Implement".to_string(),
                status: TodoStatus::Pending,
                parent: None,
                updated_at: None,
            },
            TodoItem {
                id: "4".to_string(),
                content: "Old task".to_string(),
                status: TodoStatus::Cancelled,
                parent: None,
                updated_at: None,
            },
        ];
        assert!(render_todo_stack(&todos, &HermesTheme::default()).is_some());
        assert!(render_todo_stack(&[], &HermesTheme::default()).is_none());
        assert!(!todos_all_complete(&todos));
        assert!(default_todos_expanded(&todos));

        let completed_todos = vec![
            TodoItem {
                id: "1".to_string(),
                content: "Inspect".to_string(),
                status: TodoStatus::Completed,
                parent: None,
                updated_at: None,
            },
            TodoItem {
                id: "2".to_string(),
                content: "Plan".to_string(),
                status: TodoStatus::Completed,
                parent: None,
                updated_at: None,
            },
        ];
        assert!(todos_all_complete(&completed_todos));
        assert!(!default_todos_expanded(&completed_todos));
    }

    #[test]
    fn plan_open_accepts_only_confined_markdown_files() {
        let workspace = tempfile::tempdir().unwrap();
        let plans = workspace.path().join(".hex/plans");
        std::fs::create_dir_all(&plans).unwrap();
        let target = plans.join("plan.md");
        std::fs::write(&target, "# Plan").unwrap();

        assert_eq!(
            plan(".hex/plans/plan.md").confined_workspace_path(workspace.path()),
            Some(target.canonicalize().unwrap())
        );
        for path in [
            "/tmp/plan.md",
            ".hex/plans/../secrets.md",
            ".hermes/plans/plan.md",
            ".hex/plans/plan.txt",
            ".hex/plans/missing.md",
        ] {
            assert!(
                plan(path)
                    .confined_workspace_path(workspace.path())
                    .is_none(),
                "{path}"
            );
        }

        #[cfg(unix)]
        {
            let outside = tempfile::tempdir().unwrap();
            let outside_plan = outside.path().join("outside.md");
            std::fs::write(&outside_plan, "# Outside").unwrap();
            std::os::unix::fs::symlink(&outside_plan, plans.join("escape.md")).unwrap();
            assert!(plan(".hex/plans/escape.md")
                .confined_workspace_path(workspace.path())
                .is_none());

            let linked_workspace = tempfile::tempdir().unwrap();
            std::fs::create_dir_all(linked_workspace.path().join(".hex")).unwrap();
            std::os::unix::fs::symlink(outside.path(), linked_workspace.path().join(".hex/plans"))
                .unwrap();
            assert!(plan(".hex/plans/outside.md")
                .confined_workspace_path(linked_workspace.path())
                .is_none());
        }
    }

    #[test]
    fn repeated_plan_paths_have_distinct_gpui_identities() {
        let first = plan(".hex/plans/parser.md");
        let second = plan(".hex/plans/parser.md");
        assert_ne!(first.instance_id(), second.instance_id());
        assert_eq!(first.clone().instance_id(), first.instance_id());
    }

    #[test]
    fn clarification_state_replaces_and_clears_only_its_request() {
        let request = ClarifyRequestNotification {
            session_id: "s".to_string(),
            clarify_id: "c1".to_string(),
            question: "Which?".to_string(),
            options: vec!["A".to_string()],
            context: String::new(),
            allow_freeform: true,
        };
        let mut state = PlanningState::default();
        assert!(state.request_clarification(request.clone()).is_none());
        state.clarification.as_mut().unwrap().submitting = true;
        assert!(state.request_clarification(request.clone()).is_none());
        assert!(state.clarification.as_ref().unwrap().submitting);
        assert_eq!(state.clarification.as_ref().unwrap().request, request);
        assert!(!state.finish_clarification("other"));

        let follow_up = ClarifyRequestNotification {
            clarify_id: "c2".to_string(),
            question: "Which scope?".to_string(),
            ..request.clone()
        };
        assert_eq!(state.request_clarification(follow_up), Some(request));
        assert!(!state.finish_clarification("c1"));
        assert!(state.finish_clarification("c2"));
        assert!(state.clarification.is_none());
    }
}
