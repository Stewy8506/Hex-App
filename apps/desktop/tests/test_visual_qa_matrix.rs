#![recursion_limit = "512"]

use core::prelude::v1::test;
use std::path::PathBuf;

use gpui::*;
use hex_desktop::acp_bridge::AcpBridge;
use hex_desktop::chat::{init_app, ChatView};
use hex_desktop::preferences::DesktopPreferences;
use hex_desktop::theme::{HermesTheme, InterfaceDensity, InterfaceTextSize, ThemePreset};
use hex_desktop::ui::feed::{ApprovalCard, ApprovalCardState, EmptyStateContext, MessageItem};
use hex_desktop::ui::message::AssistantMessageView;
use hex_desktop::ui::modals::{
    ActiveModal, AgentPickerModal, ChangesModal, CheckpointsModal, ModelEntry, ModelPickerModal,
    ProjectPickerModal, SettingsModal, ShortcutsModal,
};
use hex_desktop::ui::motion::{MotionLevel, MotionPolicy, MotionPreference, MotionSystem};
use hex_desktop::ui::tool_card::{ToolCallCard, ToolStatus};
use hex_desktop::ui::DiffView;
use tokio::runtime::Runtime;

fn test_rt() -> Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .expect("tokio runtime")
}

fn boot_matrix_view<'a>(
    cx: &'a mut TestAppContext,
    rt: &Runtime,
    workspace: PathBuf,
    preferences: DesktopPreferences,
) -> (Entity<ChatView>, &'a mut VisualTestContext) {
    cx.update(|app| {
        init_app(app);
        app.set_global(HermesTheme::configured_with_text_scale(
            preferences.theme,
            preferences.density,
            preferences.text_size,
        ));
        app.set_global(MotionSystem::with_policy(MotionPolicy::new(
            preferences.motion.level == MotionLevel::Off,
        )));
    });
    let prefs_clone = preferences.clone();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new_with_preferences_for_test(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace,
            prefs_clone,
            cx,
        )
    });
    vc.run_until_parked();
    (view, vc)
}

fn settle_motion(vc: &mut VisualTestContext, view: &Entity<ChatView>) {
    vc.run_until_parked();
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        for _ in 0..120 {
            if !app.global::<MotionSystem>().driver_active(window_id) {
                break;
            }
            app.global_mut::<MotionSystem>()
                .tick(window_id, std::time::Duration::from_millis(16));
        }
        view.update(app, |_, cx| cx.notify());
        window.refresh();
    });
    vc.run_until_parked();
}

fn assert_bounds_inside(
    vc: &mut VisualTestContext,
    selector: &'static str,
    viewport_w: f32,
    viewport_h: f32,
) -> Bounds<Pixels> {
    vc.run_until_parked();
    let bounds = vc
        .debug_bounds(selector)
        .unwrap_or_else(|| panic!("expected rendered element '{selector}'"));
    assert!(
        f32::from(bounds.size.width) > 0.0 && f32::from(bounds.size.height) > 0.0,
        "element '{selector}' collapsed: {bounds:?}"
    );
    assert!(
        f32::from(bounds.right()) <= viewport_w + 1.0
            && f32::from(bounds.bottom()) <= viewport_h + 1.0,
        "element '{selector}' overflowed viewport {viewport_w}x{viewport_h}: {bounds:?}"
    );
    bounds
}

#[gpui::test]
async fn test_qa_matrix_home_and_viewports(cx: &mut TestAppContext) {
    let rt = test_rt();
    let (view, vc) = boot_matrix_view(cx, &rt, PathBuf::new(), DesktopPreferences::default());

    for (w, h) in [(1440.0_f32, 900.0_f32), (1280.0_f32, 800.0_f32)] {
        vc.simulate_resize(size(px(w), px(h)));
        vc.run_until_parked();
        assert_bounds_inside(vc, "persistent_icon_rail", w, h);
        assert_bounds_inside(vc, "animated_sidebar", w, h);

        // Toggle sidebar collapsed & expanded cleanly at each viewport.
        vc.update(|_, app| view.update(app, |v, _| v.shell.toggle_sidebar()));
        vc.run_until_parked();
        assert_bounds_inside(vc, "persistent_icon_rail", w, h);
        vc.update(|_, app| view.update(app, |v, _| v.shell.toggle_sidebar()));
        vc.run_until_parked();
    }
}

#[gpui::test]
async fn test_qa_matrix_chat_states_tools_approval_right_rail_and_modals(cx: &mut TestAppContext) {
    let rt = test_rt();
    let workspace = std::env::temp_dir();
    let (view, vc) = boot_matrix_view(cx, &rt, workspace, DesktopPreferences::default());

    // Populate representative chat states: user prompt, tool+diff, long markdown, pending approval, reconnect notice.
    vc.update(|_window, app| {
        view.update(app, |v, cx| {
            v.set_show_home_for_test(false, cx);
            v.shell.active_session_id = Some("ses_qa".to_string());
            v.shell.feed.empty_context = EmptyStateContext {
                has_project: true,
                project_name: "Hex-App".into(),
                git_branch: "main".into(),
                diff_stats: Some((12, 3)),
            };
            v.shell
                .feed
                .set_reconnect_notice(Some("Reconnecting to runtime…".to_string()));
            v.shell.feed.add_user_message_with_attachments(
                "Inspect diff and run checks",
                vec!["/tmp/matrix_spec.md".to_string()],
            );
            let mut assistant = AssistantMessageView::new(
                "asst_qa",
                "## Summary\n\nAll checks passed.\n\n```rust\nfn ok() -> bool { true }\n```",
            )
            .with_work_duration(3.4);
            let tool = ToolCallCard::new(
                "tc_qa",
                "browser-use:browser-use",
                r#"{"url":"https://example.com"}"#,
            )
            .with_diff(DiffView::from_patch(
                "--- a/src/lib.rs\n+++ b/src/lib.rs\n@@ -1,2 +1,2 @@\n-old()\n+new()\n",
            ))
            .with_duration(180)
            .with_output("navigated cleanly");
            assert_eq!(tool.status, ToolStatus::Success);
            assistant.push_tool_call(tool);
            v.shell
                .feed
                .messages
                .push(std::rc::Rc::new(MessageItem::Assistant(assistant)));
            v.shell.feed.add_approval_card(ApprovalCard::new(
                "appr_qa",
                "terminal",
                "cargo test -p hex-desktop",
                "R2",
            ));
            cx.notify();
        });
    });
    vc.run_until_parked();
    settle_motion(vc, &view);

    assert_eq!(
        vc.read(|_app| ApprovalCardState::Pending.label().to_string()),
        "Needs your decision"
    );

    for (w, h) in [(1440.0_f32, 900.0_f32), (1280.0_f32, 800.0_f32)] {
        vc.simulate_resize(size(px(w), px(h)));
        assert_bounds_inside(vc, "session_header", w, h);
        assert_bounds_inside(vc, "session_feed_incoming", w, h);
        assert_bounds_inside(vc, "animated_right_sidebar", w, h);
        assert_bounds_inside(vc, "right_sidebar", w, h);
        assert_bounds_inside(vc, "right_sidebar_skills_tools", w, h);
        assert_bounds_inside(vc, "right_sidebar_websites", w, h);
        assert_bounds_inside(vc, "right_sidebar_sources", w, h);
    }

    // Exercise Command Palette, Model Picker, and Settings modals cleanly.
    vc.update(|_, app| {
        view.update(app, |v, cx| {
            v.shell.open_command_palette();
            cx.notify();
        });
    });
    settle_motion(vc, &view);
    assert_bounds_inside(vc, "modal_card_scroll", 1280.0, 800.0);

    vc.update(|_, app| {
        view.update(app, |v, cx| {
            v.shell.active_modal = ActiveModal::ModelPicker(ModelPickerModal::new(
                "gemini-3.8-flash",
                "gemini",
                vec![ModelEntry::new(
                    "gemini-3.8-flash",
                    "Gemini 3.8 Flash",
                    "gemini",
                    true,
                )],
            ));
            cx.notify();
        });
    });
    settle_motion(vc, &view);
    assert_bounds_inside(vc, "modal_card_scroll", 1280.0, 800.0);

    vc.update(|_, app| {
        view.update(app, |v, cx| {
            v.shell.active_modal = ActiveModal::Settings(SettingsModal::loading());
            cx.notify();
        });
    });
    settle_motion(vc, &view);
    assert_bounds_inside(vc, "modal_card_scroll", 1280.0, 800.0);
}

#[gpui::test]
async fn test_qa_matrix_themes_density_and_large_text_variants(cx: &mut TestAppContext) {
    let rt = test_rt();
    let workspace = std::env::temp_dir();

    for preset in ThemePreset::ALL {
        let mut prefs = DesktopPreferences::default();
        prefs.theme = preset;
        prefs.density = InterfaceDensity::Compact;
        prefs.text_size = InterfaceTextSize::ExtraLarge;
        prefs.motion = MotionPreference::new(MotionLevel::Off, true);

        let (view, vc) = boot_matrix_view(cx, &rt, workspace.clone(), prefs);
        vc.simulate_resize(size(px(1280.0), px(800.0)));
        vc.update(|_, app| {
            view.update(app, |v, cx| {
                v.set_show_home_for_test(false, cx);
                v.shell.feed.add_user_message("Verify compact + large text");
                cx.notify();
            });
        });
        assert_bounds_inside(vc, "session_header", 1280.0, 800.0);
        assert_bounds_inside(vc, "session_feed_incoming", 1280.0, 800.0);

        // Minimum supported window size (900x600) keeps header, feed, and extra-large text inside viewport.
        vc.simulate_resize(size(px(900.0), px(600.0)));
        assert_bounds_inside(vc, "session_header", 900.0, 600.0);
        assert_bounds_inside(vc, "session_feed_incoming", 900.0, 600.0);

        // P2.12: Every modal must stay cleanly operable inside 900x600 with ExtraLarge text.
        if preset == ThemePreset::Hermes {
            let modals: Vec<ActiveModal> = vec![
                {
                    let mut p = hex_desktop::ui::modals::CommandPaletteModal::default();
                    p.items = vec![];
                    ActiveModal::Palette(p)
                },
                ActiveModal::Settings(SettingsModal::loading()),
                ActiveModal::Changes(ChangesModal::loading("main")),
                ActiveModal::Checkpoints(CheckpointsModal::loading("ses_qa")),
                ActiveModal::Shortcuts(ShortcutsModal::new(Vec::new())),
                ActiveModal::About,
                ActiveModal::ModelPicker(ModelPickerModal::new(
                    "gemini-3.8-flash",
                    "gemini",
                    vec![ModelEntry::new(
                        "gemini-3.8-flash",
                        "Gemini 3.8 Flash",
                        "gemini",
                        true,
                    )],
                )),
                ActiveModal::AgentPicker(AgentPickerModal::new(Vec::new())),
                ActiveModal::ProjectPicker(ProjectPickerModal::new(Vec::new())),
            ];
            for modal in modals {
                vc.update(|_, app| {
                    view.update(app, |v, cx| {
                        v.shell.active_modal = modal;
                        cx.notify();
                    });
                });
                settle_motion(vc, &view);
                assert_bounds_inside(vc, "modal_card_scroll", 900.0, 600.0);
            }
        }
    }
}
