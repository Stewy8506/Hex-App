//! Inline sidebar chat search: open/close, filtering, and keyboard editing.
//!
//! The search input lives in the sidebar header. ChatView owns its state so the
//! query can be mirrored into the session list without involving the global
//! session-search modal.

use std::rc::Rc;

use gpui::*;

use crate::theme::HermesTheme;
use crate::ui::motion;
use crate::ui::sidebar::SIDEBAR_TITLE_SIZE;

use super::ChatView;

/// Click callback installed on the sidebar search icon.
pub(super) fn search_open_handler(
    weak: WeakEntity<ChatView>,
) -> Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> {
    Rc::new(move |_, window, cx| {
        weak.update(cx, |this, cx| this.open_sidebar_search(window, cx))
            .ok();
    })
}

/// Click callback installed on the sidebar search close button.
pub(super) fn search_close_handler(
    weak: WeakEntity<ChatView>,
) -> Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)> {
    Rc::new(move |_, window, cx| {
        weak.update(cx, |this, cx| this.close_sidebar_search(window, cx))
            .ok();
    })
}

/// Builds both inline-search click handlers from one weak view handle.
pub(super) fn search_handlers(
    weak: WeakEntity<ChatView>,
) -> (
    Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
    Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>,
) {
    (
        search_open_handler(weak.clone()),
        search_close_handler(weak),
    )
}

impl ChatView {
    pub(super) fn open_sidebar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Seed the springs collapsed so opening always plays the expand/fade
        // instead of snapping when the first frame lands after the click.
        let (open_key, focus_key) = self.sidebar_search_motion_keys(cx);
        let preset = motion::SNAPPY.with_duration(0.26);
        if !motion::MotionSystem::has(&*cx, open_key) {
            motion::MotionSystem::snap(window, cx, open_key, 0.0, preset);
        }
        if !motion::MotionSystem::has(&*cx, focus_key) {
            motion::MotionSystem::snap(window, cx, focus_key, 0.0, preset);
        }

        self.shell.sidebar.search_open = true;
        self.shell.sidebar.search_query = self.shell.sidebar.session_list.search_query.clone();
        self.shell.sidebar.search_cursor = self.shell.sidebar.search_query.len();
        self.shell.sidebar.search_anchor = self.shell.sidebar.search_cursor;
        self.shell.sidebar.search_focus_handle = Some(self.sidebar_search_focus_handle.clone());
        self.sidebar_search_focus_handle.focus(window);
        cx.notify();
    }

    pub(super) fn close_sidebar_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // If search was opened before any frame sampled it, seed it expanded so
        // closing still animates outwards from the visible bar.
        let (open_key, _) = self.sidebar_search_motion_keys(cx);
        let preset = motion::SNAPPY.with_duration(0.26);
        if !motion::MotionSystem::has(&*cx, open_key) {
            motion::MotionSystem::snap(window, cx, open_key, 1.0, preset);
        }

        self.shell.sidebar.search_open = false;
        self.shell.sidebar.search_query.clear();
        self.shell.sidebar.search_cursor = 0;
        self.shell.sidebar.search_anchor = 0;
        self.shell.sidebar.session_list.search_query.clear();
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub(super) fn sidebar_search_insert(&mut self, text: &str) {
        crate::ui::modals::text_input::insert_text(
            &mut self.shell.sidebar.search_query,
            &mut self.shell.sidebar.search_cursor,
            &mut self.shell.sidebar.search_anchor,
            text,
        );
        self.shell.sidebar.session_list.search_query = self.shell.sidebar.search_query.clone();
    }

    pub(super) fn sidebar_search_backspace(&mut self) -> bool {
        let changed = crate::ui::modals::text_input::backspace(
            &mut self.shell.sidebar.search_query,
            &mut self.shell.sidebar.search_cursor,
            &mut self.shell.sidebar.search_anchor,
        );
        if changed {
            self.shell.sidebar.session_list.search_query = self.shell.sidebar.search_query.clone();
        }
        changed
    }

    pub(super) fn sidebar_search_delete(&mut self) -> bool {
        let changed = crate::ui::modals::text_input::delete(
            &mut self.shell.sidebar.search_query,
            &mut self.shell.sidebar.search_cursor,
            &mut self.shell.sidebar.search_anchor,
        );
        if changed {
            self.shell.sidebar.session_list.search_query = self.shell.sidebar.search_query.clone();
        }
        changed
    }

    pub(super) fn sidebar_search_select_all(&mut self) {
        self.shell.sidebar.search_anchor = 0;
        self.shell.sidebar.search_cursor = self.shell.sidebar.search_query.len();
    }

    pub(super) fn handle_sidebar_search_key_event(
        &mut self,
        event: &gpui::KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.shell.sidebar.search_open {
            return false;
        }
        let keystroke = &event.keystroke;
        let key = keystroke.key.as_str();
        let modifiers = keystroke.modifiers;
        let cmd = modifiers.platform || modifiers.control;
        match key {
            "escape" => {
                self.close_sidebar_search(window, cx);
                true
            }
            "enter" => true,
            "backspace" => {
                if cmd {
                    self.shell.sidebar.search_anchor = 0;
                }
                if self.sidebar_search_backspace() {
                    cx.notify();
                }
                true
            }
            "delete" => {
                if cmd {
                    self.shell.sidebar.search_anchor = self.shell.sidebar.search_query.len();
                }
                if self.sidebar_search_delete() {
                    cx.notify();
                }
                true
            }
            "left" | "arrowleft" => {
                crate::ui::modals::text_input::move_horizontal(
                    &self.shell.sidebar.search_query,
                    &mut self.shell.sidebar.search_cursor,
                    &mut self.shell.sidebar.search_anchor,
                    -1,
                    modifiers.shift,
                );
                cx.notify();
                true
            }
            "right" | "arrowright" => {
                crate::ui::modals::text_input::move_horizontal(
                    &self.shell.sidebar.search_query,
                    &mut self.shell.sidebar.search_cursor,
                    &mut self.shell.sidebar.search_anchor,
                    1,
                    modifiers.shift,
                );
                cx.notify();
                true
            }
            "home" => {
                self.shell.sidebar.search_cursor = 0;
                if !modifiers.shift {
                    self.shell.sidebar.search_anchor = 0;
                }
                cx.notify();
                true
            }
            "end" => {
                self.shell.sidebar.search_cursor = self.shell.sidebar.search_query.len();
                if !modifiers.shift {
                    self.shell.sidebar.search_anchor = self.shell.sidebar.search_cursor;
                }
                cx.notify();
                true
            }
            "a" if cmd => {
                self.sidebar_search_select_all();
                cx.notify();
                true
            }
            "v" if cmd => {
                if let Some(item) = cx.read_from_clipboard() {
                    if let Some(text) = item.text() {
                        let text = text.replace(['\n', '\r', '\t'], " ");
                        if !text.is_empty() {
                            self.sidebar_search_insert(&text);
                            cx.notify();
                        }
                    }
                }
                true
            }
            _ => {
                if cmd {
                    return false;
                }
                if let Some(text) = keystroke.key_char.as_deref().filter(|t| !t.is_empty()) {
                    let text = text.replace(['\n', '\r', '\t'], " ");
                    if !text.is_empty() {
                        self.sidebar_search_insert(&text);
                        cx.notify();
                        return true;
                    }
                }
                // Fallback for single-char keys.
                let chars: Vec<char> = key.chars().collect();
                if chars.len() == 1 && !chars[0].is_control() {
                    self.sidebar_search_insert(&chars[0].to_string());
                    cx.notify();
                    return true;
                }
                false
            }
        }
    }

    /// The composer takes focus back on render unless another surface owns it.
    pub(super) fn should_restore_composer_focus(&self) -> bool {
        !self.shell.sidebar.search_open && !self.find.is_open()
    }

    /// Springs that drive the inline search bar's expansion and focus treatment.
    fn sidebar_search_motion_keys(
        &self,
        cx: &Context<Self>,
    ) -> (motion::SpringKey, motion::SpringKey) {
        let owner = cx.entity().entity_id();
        (
            motion::SpringKey::new(owner, "sidebar_search_open"),
            motion::SpringKey::new(owner, "sidebar_search_focus"),
        )
    }

    /// Retargets the open/focus springs and samples them into sidebar state so
    /// the header can crossfade, brighten, and slide its caret without owning a
    /// render-frame clock of its own.
    pub(super) fn sync_sidebar_search_motion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (open_key, focus_key) = self.sidebar_search_motion_keys(cx);

        let open_target = f32::from(self.shell.sidebar.search_open);
        let focused =
            self.shell.sidebar.search_open && self.sidebar_search_focus_handle.is_focused(window);
        let focus_target = f32::from(focused);

        let preset = motion::SNAPPY.with_duration(0.26);
        if motion::MotionSystem::is_reduced(cx) {
            motion::MotionSystem::snap(window, cx, open_key, open_target, preset);
            motion::MotionSystem::snap(window, cx, focus_key, focus_target, preset);
        } else {
            if !motion::MotionSystem::has(&*cx, open_key) {
                motion::MotionSystem::snap(window, cx, open_key, open_target, preset);
            } else {
                motion::MotionSystem::set_target(window, cx, open_key, open_target, preset);
            }
            if !motion::MotionSystem::has(&*cx, focus_key) {
                motion::MotionSystem::snap(window, cx, focus_key, focus_target, preset);
            } else {
                motion::MotionSystem::set_target(window, cx, focus_key, focus_target, preset);
            }
        }

        self.shell.sidebar.search_progress =
            motion::MotionSystem::value_or(cx, open_key, open_target).clamp(0.0, 1.0);
        self.shell.sidebar.search_focus_progress =
            motion::MotionSystem::value_or(cx, focus_key, focus_target).clamp(0.0, 1.0);

        // Place the caret by shaping the text before the cursor with the same
        // font/size the field renders with.
        if self.shell.sidebar.search_open || self.shell.sidebar.search_progress > 0.001 {
            let theme = HermesTheme::get(cx);
            let query = &self.shell.sidebar.search_query;
            let mut cursor = self.shell.sidebar.search_cursor.min(query.len());
            while cursor > 0 && !query.is_char_boundary(cursor) {
                cursor -= 1;
            }
            let prefix = SharedString::from(query[..cursor].to_string());
            let line =
                window
                    .text_system()
                    .shape_line(prefix, theme.font(SIDEBAR_TITLE_SIZE), &[], None);
            self.shell.sidebar.search_caret_x = f32::from(line.width);
        }

        // Retire settled idle springs so a closed, unfocused search costs no
        // animation frames.
        for (key, target) in [(open_key, open_target), (focus_key, focus_target)] {
            if target == 0.0
                && motion::MotionSystem::has(&*cx, key)
                && motion::MotionSystem::is_settled(&*cx, key)
                && motion::MotionSystem::value_or(cx, key, 0.0) <= 0.001
            {
                motion::MotionSystem::remove(cx, key);
            }
        }
    }
}
