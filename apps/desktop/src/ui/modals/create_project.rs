//! Codex-style create-project form opened from the project picker.
//!
//! Collects a display name and a single source folder; submitting hands both to
//! `bridge.project_add` through the chat view.

use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::icon_svg;
use crate::ui::modals::text_input::{
    backspace as text_backspace, button as modal_button, delete as text_delete, input_content,
    insert_text, move_horizontal, move_to as text_move_to, move_to_edge, select_all, selected_text,
    ButtonTone,
};
use crate::ui::modals::{modal_press, ModalMotion};

pub type CreateProjectActionHandler =
    std::rc::Rc<dyn Fn(CreateProjectAction, &ClickEvent, &mut Window, &mut App)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CreateProjectAction {
    ChooseFolder,
    ClearFolder,
    Submit,
    Cancel,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CreateProjectModal {
    pub name: String,
    pub cursor: usize,
    pub anchor: usize,
    pub folder: Option<String>,
    pub error: Option<String>,
    pub submitting: bool,
}

impl CreateProjectModal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_submit(&self) -> bool {
        !self.submitting && !self.name.trim().is_empty() && self.folder.is_some()
    }

    pub fn set_name(&mut self, name: impl Into<String>) {
        self.name = name.into();
        let end = self.name.len();
        self.cursor = end;
        self.anchor = end;
    }

    /// Sets the source folder; prefills the name from the folder basename when
    /// the user hasn't typed one yet.
    pub fn set_folder(&mut self, path: impl Into<String>) {
        let path = path.into();
        if self.name.trim().is_empty() {
            if let Some(base) = std::path::Path::new(&path)
                .file_name()
                .and_then(|name| name.to_str())
            {
                self.set_name(base.to_string());
            }
        }
        self.folder = Some(path);
        self.error = None;
    }

    pub fn clear_folder(&mut self) {
        self.folder = None;
    }

    pub fn set_submitting(&mut self, submitting: bool) {
        self.submitting = submitting;
    }

    pub fn set_error(&mut self, error: Option<String>) {
        self.submitting = false;
        self.error = error;
    }

    pub fn push_char(&mut self, text: &str) {
        insert_text(&mut self.name, &mut self.cursor, &mut self.anchor, text);
        self.error = None;
    }

    pub fn backspace(&mut self) {
        text_backspace(&mut self.name, &mut self.cursor, &mut self.anchor);
    }

    pub fn delete(&mut self) {
        text_delete(&mut self.name, &mut self.cursor, &mut self.anchor);
    }

    pub fn move_cursor(&mut self, delta: isize, selecting: bool) {
        move_horizontal(
            &self.name,
            &mut self.cursor,
            &mut self.anchor,
            delta,
            selecting,
        );
    }

    pub fn move_cursor_to_edge(&mut self, to_end: bool, selecting: bool) {
        move_to_edge(
            &self.name,
            &mut self.cursor,
            &mut self.anchor,
            to_end,
            selecting,
        );
    }

    pub fn move_cursor_to(&mut self, offset: usize, selecting: bool) {
        text_move_to(
            &self.name,
            &mut self.cursor,
            &mut self.anchor,
            offset,
            selecting,
        );
    }

    pub fn select_all_text(&mut self) {
        select_all(&self.name, &mut self.cursor, &mut self.anchor);
    }

    pub fn selected_text(&self) -> String {
        selected_text(&self.name, self.cursor, self.anchor).to_string()
    }

    pub fn handle_key(&mut self, key: &str) -> Option<CreateProjectAction> {
        match key {
            "enter" if self.can_submit() => Some(CreateProjectAction::Submit),
            "escape" => Some(CreateProjectAction::Cancel),
            _ => None,
        }
    }

    pub fn render(
        &self,
        theme: &HermesTheme,
        motion: ModalMotion<'_>,
        on_action: &CreateProjectActionHandler,
        focus_handle: Option<&gpui::FocusHandle>,
    ) -> Div {
        let title = div()
            .flex()
            .flex_col()
            .gap(theme.space(4.0))
            .child(
                div()
                    .text_size(theme.font(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.mockup_text_bright)
                    .child("Create project"),
            )
            .child(
                div()
                    .text_size(theme.font(12.0))
                    .text_color(theme.mockup_text_muted)
                    .child("Give the project a name and choose its source folder."),
            );

        let name_field = div()
            .flex()
            .flex_col()
            .gap(theme.space(5.0))
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text_muted)
                    .child("Name"),
            )
            .child(
                div()
                    .min_h(px(38.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .px(theme.space(10.0))
                    .py(theme.space(8.0))
                    .rounded(px(crate::theme::RadiusTokens::CHIP))
                    .bg(theme.mockup_sidebar)
                    .border_1()
                    .border_color(theme.accent_blue)
                    .font_family(theme.typography.font_mono[0].clone())
                    .text_size(theme.font(13.0))
                    .child(input_content(
                        &self.name,
                        self.cursor,
                        self.anchor,
                        "My project",
                        false,
                        !self.submitting,
                        theme,
                    )),
            );

        let folder_row = match &self.folder {
            Some(path) => {
                let clear_action = on_action.clone();
                div()
                    .id("create_project_folder_row")
                    .debug_selector(|| "create_project_folder_row".to_string())
                    .min_h(px(38.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(theme.space(8.0))
                    .px(theme.space(10.0))
                    .py(theme.space(8.0))
                    .rounded(px(crate::theme::RadiusTokens::CHIP))
                    .bg(theme.mockup_sidebar)
                    .border_1()
                    .border_color(theme.mockup_border)
                    .child(icon_svg("folder", 14.0).text_color(theme.mockup_text_dim))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .font_family(theme.typography.font_mono[0].clone())
                            .text_size(theme.font(12.0))
                            .text_color(theme.mockup_text)
                            .truncate()
                            .child(path.clone()),
                    )
                    .child(
                        div()
                            .id("create_project_clear_folder")
                            .debug_selector(|| "create_project_clear_folder".to_string())
                            .tooltip(crate::ui::pill::text_tooltip("Clear folder"))
                            .flex_none()
                            .cursor_pointer()
                            .rounded(px(crate::theme::RadiusTokens::XS))
                            .p(theme.space(2.0))
                            .hover(|this| this.bg(theme.mockup_row_hover))
                            .on_click(move |event, window, cx| {
                                cx.stop_propagation();
                                clear_action(CreateProjectAction::ClearFolder, event, window, cx);
                            })
                            .child(icon_svg("x", 14.0).text_color(theme.mockup_text_dim)),
                    )
            }
            None => div()
                .id("create_project_choose_folder")
                .debug_selector(|| "create_project_choose_folder".to_string())
                .min_h(px(38.0))
                .w_full()
                .flex()
                .items_center()
                .gap(theme.space(8.0))
                .px(theme.space(10.0))
                .py(theme.space(8.0))
                .rounded(px(crate::theme::RadiusTokens::CHIP))
                .bg(theme.mockup_sidebar)
                .border_1()
                .border_color(theme.mockup_border)
                .cursor_pointer()
                .hover(|this| this.bg(theme.mockup_row_hover))
                .child(icon_svg("plus", 14.0).text_color(theme.accent_blue()))
                .child(
                    div()
                        .text_size(theme.font(13.0))
                        .text_color(theme.mockup_text_muted)
                        .child("Choose a folder…"),
                )
                .on_click({
                    let choose_action = on_action.clone();
                    move |event, window, cx| {
                        choose_action(CreateProjectAction::ChooseFolder, event, window, cx);
                    }
                }),
        };

        let folder_field = div()
            .flex()
            .flex_col()
            .gap(theme.space(5.0))
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.mockup_text_muted)
                    .child("Source folder"),
            )
            .child(folder_row)
            .child(
                div()
                    .text_size(theme.font(11.0))
                    .text_color(theme.mockup_text_dim)
                    .child("HEX works in place — files are not copied."),
            );

        let error_banner = self.error.as_ref().map(|error| {
            div()
                .w_full()
                .px(theme.space(10.0))
                .py(theme.space(8.0))
                .rounded(px(crate::theme::RadiusTokens::CHIP))
                .bg(theme.rose_bg)
                .text_size(theme.font(12.0))
                .text_color(theme.rose_fg)
                .child(error.clone())
        });

        let cancel_handler = on_action.clone();
        let cancel = modal_button(
            "Cancel",
            ButtonTone::Neutral,
            !self.submitting,
            false,
            theme,
            std::rc::Rc::new(move |event, window, cx| {
                cancel_handler(CreateProjectAction::Cancel, event, window, cx);
            }),
        );

        let submit_handler = on_action.clone();
        let submit = modal_button(
            if self.submitting {
                "Creating…"
            } else {
                "Create project"
            },
            ButtonTone::Accent,
            self.can_submit(),
            self.can_submit(),
            theme,
            std::rc::Rc::new(move |event, window, cx| {
                submit_handler(CreateProjectAction::Submit, event, window, cx);
            }),
        );

        let footer = div()
            .w_full()
            .flex()
            .items_center()
            .justify_end()
            .gap(theme.space(8.0))
            .px(theme.space(16.0))
            .py(theme.space(12.0))
            .border_t_1()
            .border_color(theme.mockup_border)
            .child(modal_press(cancel, "create_project_cancel", motion))
            .child(modal_press(submit, "create_project_submit", motion));

        let body = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(theme.space(14.0))
            .px(theme.space(16.0))
            .py(theme.space(16.0))
            .child(name_field)
            .child(folder_field)
            .children(error_banner);

        let mut root = div()
            .w(px(480.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .w_full()
                    .px(theme.space(16.0))
                    .py(theme.space(14.0))
                    .border_b_1()
                    .border_color(theme.mockup_border)
                    .child(title),
            )
            .child(body)
            .child(footer);
        if let Some(handle) = focus_handle {
            root = root.track_focus(handle);
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn submit_requires_name_and_folder() {
        let mut modal = CreateProjectModal::new();
        assert!(!modal.can_submit());
        assert_eq!(modal.handle_key("enter"), None);

        modal.set_name("my-project");
        assert!(!modal.can_submit());

        modal.set_folder("/Users/dev/my-project");
        assert!(modal.can_submit());
        assert_eq!(modal.handle_key("enter"), Some(CreateProjectAction::Submit));
    }

    #[test]
    fn folder_selection_prefills_empty_name_only() {
        let mut modal = CreateProjectModal::new();
        modal.set_folder("/Users/dev/alpha");
        assert_eq!(modal.name, "alpha");

        modal.set_name("custom");
        modal.set_folder("/Users/dev/beta");
        assert_eq!(modal.name, "custom");
        assert_eq!(modal.folder.as_deref(), Some("/Users/dev/beta"));
    }

    #[test]
    fn clearing_folder_blocks_submit_until_rechosen() {
        let mut modal = CreateProjectModal::new();
        modal.set_folder("/Users/dev/alpha");
        assert!(modal.can_submit());
        modal.clear_folder();
        assert!(!modal.can_submit());
        assert_eq!(modal.folder, None);
    }
}
