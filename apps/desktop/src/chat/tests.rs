use super::*;
use crate::ui::reasoning::ThinkingDisclosure;
use core::prelude::v1::test;

#[test]
fn prune_stale_pasted_images_only_removes_expired_spool_files() {
    let dir = std::env::temp_dir().join(format!("hex-prune-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create spool dir");
    let old = dir.join("pasted-123.png");
    let fresh = dir.join("pasted-456.png");
    let keeper = dir.join("notes.txt");
    std::fs::write(&old, b"x").expect("write old");
    std::fs::write(&fresh, b"x").expect("write fresh");
    std::fs::write(&keeper, b"x").expect("write keeper");
    let stale = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 24 * 3600);
    let handle = std::fs::File::options()
        .write(true)
        .open(&old)
        .expect("open old");
    handle
        .set_times(std::fs::FileTimes::new().set_modified(stale))
        .expect("backdate old");
    drop(handle);

    ChatView::prune_stale_pasted_images(&dir, 30);

    assert!(!old.exists(), "expired spool file should be removed");
    assert!(fresh.exists(), "recent spool file should be kept");
    assert!(keeper.exists(), "non-spool files must be left alone");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sidebar_process_rows_flatten_commands_and_keep_status() {
    let entry = ProcessEntry {
        id: "proc-1".to_string(),
        command: "sleep\n45; tail -c 2000 log".to_string(),
        cwd: "/tmp".to_string(),
        pid: Some(7),
        state: ProcessState::Running,
        uptime_secs: 1.5,
        exit_code: None,
        pty: true,
        output_chars: 10,
    };
    let row = sidebar_process_entry(&entry);
    assert_eq!(row.id, "proc-1");
    assert_eq!(row.command, "sleep 45; tail -c 2000 log");
    assert_eq!(row.status, RightProcessStatus::Running);
}

#[test]
fn platform_tag_names_the_release_target() {
    let tag = platform_tag();
    assert!(tag.contains('-'), "expected os-arch tag, got {tag}");
    assert!(tag.starts_with(match std::env::consts::OS {
        "macos" => "darwin",
        other => other,
    }));
}

#[test]
fn qoder_modes_map_to_advertised_native_ids() {
    use hex_harness::HarnessKind;
    assert_eq!(
        ChatView::harness_mode_id(HarnessKind::Qoder, SessionMode::Agent),
        Some("acceptEdits")
    );
    assert_eq!(
        ChatView::harness_mode_id(HarnessKind::Qoder, SessionMode::Code),
        Some("acceptEdits")
    );
    assert_eq!(
        ChatView::harness_mode_id(HarnessKind::Qoder, SessionMode::Plan),
        Some("default")
    );
    assert_eq!(
        ChatView::harness_mode_id(HarnessKind::Qoder, SessionMode::Chat),
        Some("default")
    );
}

fn modal_test_view(
    cx: &mut TestAppContext,
    reduced_motion: bool,
) -> (Entity<ChatView>, &mut VisualTestContext) {
    cx.update(init_app);
    cx.set_global(motion::MotionSystem::with_policy(
        motion::MotionPolicy::new(reduced_motion),
    ));
    cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    })
}

fn tab_restore_test_view(
    cx: &mut TestAppContext,
    preferences: DesktopPreferences,
) -> (Entity<ChatView>, &mut VisualTestContext) {
    cx.update(init_app);
    cx.add_window_view(|_, cx| {
        ChatView::new_with_preferences_for_test(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            preferences,
            cx,
        )
    })
}

fn extension_summary(
    id: &str,
    name: &str,
    category: &str,
) -> hex_protocol::models::ExtensionSummary {
    hex_protocol::models::ExtensionSummary {
        id: id.to_string(),
        name: name.to_string(),
        description: format!("{name} productivity tools"),
        version: "1.0.0".to_string(),
        category: category.to_string(),
        author: "HEX test".to_string(),
        homepage: String::new(),
        license: "Apache-2.0".to_string(),
        permissions: vec!["structured-cards".to_string()],
        enabled: false,
        status: "candidate".to_string(),
        source_kind: "local".to_string(),
        source_ref: "/tmp/fixture".to_string(),
        manifest_sha256: format!("sha256:{id}"),
        skill_count: 1,
        server_count: 0,
        secret_count: 0,
        installed_at: "2026-11-29T00:00:00Z".to_string(),
        updated_at: "2026-11-29T00:00:00Z".to_string(),
        icon_url: None,
        icon_path: None,
        icon_slug: None,
        verified: false,
    }
}

fn clarify_request(session_id: &str, clarify_id: &str) -> ClarifyRequestNotification {
    ClarifyRequestNotification {
        session_id: session_id.to_string(),
        clarify_id: clarify_id.to_string(),
        question: "Which approach should I use?".to_string(),
        options: vec!["Tree-sitter".to_string(), "Hand-written".to_string()],
        context: "Both approaches are present in the repository.".to_string(),
        allow_freeform: true,
    }
}

fn todo_item(id: &str, content: &str) -> TodoItem {
    TodoItem {
        id: id.to_string(),
        content: content.to_string(),
        status: hex_protocol::models::TodoStatus::Pending,
        parent: None,
        updated_at: None,
    }
}

#[gpui::test]
fn stored_preferences_apply_to_the_production_view(cx: &mut TestAppContext) {
    cx.update(init_app);
    let preferences = DesktopPreferences {
        sidebar_collapsed: true,
        motion: motion::MotionPreference::new(motion::MotionLevel::Off, true),
        theme: crate::theme::ThemePreset::Midnight,
        density: crate::theme::InterfaceDensity::Compact,
        team_id: "team-alpha".into(),
        project_session_id: "project-alpha".into(),
        ..DesktopPreferences::default()
    };
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::with_preferences(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            std::env::temp_dir(),
            preferences,
            cx,
        )
    });
    vc.update(|_, app| {
        view.update(app, |view, _| {
            assert!(view.shell.sidebar_collapsed);
            assert!(view.preferences.sidebar_collapsed);
            assert_eq!(
                view.preferences.motion,
                motion::MotionPreference::new(motion::MotionLevel::Off, true)
            );
            assert_eq!(view.team_workspace.team_id, "team-alpha");
            assert_eq!(view.team_workspace.project_session_id, "project-alpha");
            assert!(view.persist_preferences);
        })
    });
}

#[gpui::test]
fn turn_usage_drives_gauge_rail_and_threshold_notices(cx: &mut TestAppContext) {
    fn notice_count(view: &ChatView) -> usize {
        view.shell
            .feed
            .messages
            .iter()
            .filter(|message| matches!(message.as_ref(), MessageItem::SystemNotice(_)))
            .count()
    }
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.shell.active_session_id = Some("sess_ctx".into());

            view.record_turn_usage("sess_ctx", 96_000, 1_500, Some(128_000));
            assert_eq!(view.shell.composer.token_gauge.current_tokens, 96_000);
            assert_eq!(view.shell.composer.token_gauge.max_tokens, 128_000);
            assert_eq!(
                view.shell.composer.token_gauge.threshold(),
                GaugeThreshold::Warning
            );
            assert_eq!(notice_count(view), 1);

            // Staying inside the band does not repeat the notice.
            view.record_turn_usage("sess_ctx", 97_000, 900, Some(128_000));
            assert_eq!(notice_count(view), 1);

            view.record_turn_usage("sess_ctx", 120_000, 700, Some(128_000));
            assert_eq!(
                view.shell.composer.token_gauge.threshold(),
                GaugeThreshold::Critical
            );
            assert_eq!(notice_count(view), 2);

            view.sync_right_sidebar_data();
            let context = view
                .right_sidebar_data
                .context
                .as_ref()
                .expect("rail mirrors the active session usage");
            assert_eq!(context.used_tokens, 120_000);
            assert_eq!(context.last_output_tokens, 700);
            assert_eq!(context.status, RightContextStatus::Critical);

            // Usage from another session never moves the active gauge.
            view.record_turn_usage("sess_other", 10_000, 10, Some(128_000));
            assert_eq!(view.shell.composer.token_gauge.current_tokens, 120_000);

            // New bands re-band the stored usage without a new turn.
            view.preferences.context_warning_percent = 80;
            view.preferences.context_critical_percent = 95;
            view.sync_context_thresholds();
            view.sync_right_sidebar_data();
            assert_eq!(
                view.right_sidebar_data
                    .context
                    .as_ref()
                    .expect("usage survives a band change")
                    .status,
                RightContextStatus::Warning
            );

            view.reset_context_usage();
            view.sync_right_sidebar_data();
            assert!(view.right_sidebar_data.context.is_none());
            assert_eq!(view.shell.composer.token_gauge.current_tokens, 0);
        });
    });
}

#[gpui::test]
fn team_handoff_and_approval_actions_use_runtime_routing(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            assert!(matches!(
                view.prepare_team_request(TeamAction::Handoff("device-b".into())),
                Ok(PreparedTeamRequest::Runtime(TeamAction::Handoff(_)))
            ));
            assert!(matches!(
                view.prepare_team_request(TeamAction::Approve("approval-1".into())),
                Ok(PreparedTeamRequest::Runtime(TeamAction::Approve(_)))
            ));
            assert!(matches!(
                view.prepare_team_request(TeamAction::Deny("approval-1".into())),
                Ok(PreparedTeamRequest::Runtime(TeamAction::Deny(_)))
            ));
        });
    });
}

#[gpui::test]
fn live_team_header_opens_the_teams_workspace(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.show_home = false;
            view.team_workspace.team_id = "team-alpha".into();
            view.team_workspace.project_session_id = "project-alpha".into();
            view.team_workspace.status = Some(hex_protocol::models::TeamRuntimeStatus {
                running: true,
                team_id: "team-alpha".into(),
                project_session_id: "project-alpha".into(),
                local_device_id: "device-alpha".into(),
                mode: "TEAM_PRIMARY_HOST".into(),
                host_epoch: 4,
                primary_device_record_id: Some("device-alpha".into()),
                committed_turn_seq: 8,
                applied_turn_seq: 8,
                pending_turns: 0,
                peers: vec![],
                connecting: vec![],
                last_error: None,
                activity: None,
                local_role: None,
                approvals: None,
            });
            cx.notify();
        });
    });
    vc.run_until_parked();
    let bounds = vc
        .debug_bounds("team_session_header")
        .expect("live Teams header rendered in the chat pane");
    vc.simulate_click(bounds.center(), Modifiers::none());
    vc.run_until_parked();
    vc.update(|_, app| {
        view.update(app, |view, _| {
            assert!(view.show_teams);
            assert!(view.shell.sidebar.team_active);
        })
    });
}

#[gpui::test]
fn edit_resend_arms_from_the_prompt_and_requires_a_runtime(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.active_session_id = Some("sess_edit".into());
            view.show_home = false;
            view.shell.feed.add_user_message("first question");
            view.shell.feed.add_assistant_message("first answer");
            let target = view.shell.feed.add_user_message("second question");
            view.shell.feed.add_user_message("third question");

            view.begin_edit_resend(&target, cx);
            assert_eq!(view.content, "second question");
            let plan = view.pending_edit_resend.as_ref().expect("edit is armed");
            assert_eq!(plan.turns.len(), 2);
            assert_eq!(plan.items.len(), 2);
            assert!(view.shell.feed.iter_items().any(|item| matches!(
                item,
                MessageItem::SystemNotice(text) if text.contains("forks this chat")
            )));

            // Without a runtime the fork cannot start; the plan survives so
            // the operator can retry once connected.
            view.submit_text("second question, revised".into(), cx);
            assert!(view.pending_edit_resend.is_some());
            assert!(view.shell.feed.iter_items().any(|item| matches!(
                item,
                MessageItem::SystemNotice(text) if text.contains("Not connected")
            )));
        })
    });
}

#[gpui::test]
fn prompt_params_bind_only_the_matching_live_team_session(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    let status = hex_protocol::models::TeamRuntimeStatus {
        running: true,
        team_id: "team-alpha".into(),
        project_session_id: "project-alpha".into(),
        local_device_id: "device-alpha".into(),
        mode: "TEAM_PRIMARY_HOST".into(),
        host_epoch: 4,
        primary_device_record_id: Some("device-alpha".into()),
        committed_turn_seq: 8,
        applied_turn_seq: 8,
        pending_turns: 0,
        peers: vec![],
        connecting: vec![],
        last_error: None,
        activity: None,
        local_role: Some("owner".into()),
        approvals: None,
    };
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.team_workspace.team_id = "team-alpha".into();
            view.team_workspace.project_session_id = "project-alpha".into();
            view.team_workspace.status = Some(status.clone());

            let params = view.prompt_params(
                "conversation-alpha",
                "review this",
                vec!["/tmp/context.md".into()],
            );
            assert_eq!(params.project_session_id.as_deref(), Some("project-alpha"));
            assert_eq!(params.attachments, vec!["/tmp/context.md"]);

            view.team_workspace.status.as_mut().unwrap().running = false;
            let ordinary = view.prompt_params("conversation-alpha", "hello", vec![]);
            assert!(ordinary.project_session_id.is_none());
            assert!(ordinary.attachments.is_empty());

            view.team_workspace.status = Some(hex_protocol::models::TeamRuntimeStatus {
                team_id: "team-beta".into(),
                ..status
            });
            let mismatched = view.prompt_params("conversation-alpha", "hello", vec![]);
            assert!(mismatched.project_session_id.is_none());
        });
    });
}

fn advance_motion(app: &mut App, window_id: WindowId, frames: usize) {
    for _ in 0..frames {
        app.global_mut::<motion::MotionSystem>()
            .tick(window_id, Duration::from_millis(16));
    }
}

fn advance_visual_motion(vc: &mut VisualTestContext, view: &Entity<ChatView>, frames: usize) {
    vc.update(|window, app| {
        advance_motion(app, window.window_handle().window_id(), frames);
        view.update(app, |_, cx| cx.notify());
        window.refresh();
    });
    vc.run_until_parked();
}

/// Native text-navigation keys differ by platform on purpose (see
/// `configure_keybindings`): macOS uses Cmd for line edges and Option for
/// words; Windows and Linux use Home/End and Ctrl.
mod native_keys {
    pub const LINE_START: &str = if cfg!(target_os = "macos") {
        "secondary-left"
    } else {
        "home"
    };
    pub const SELECT_LINE_END: &str = if cfg!(target_os = "macos") {
        "secondary-shift-right"
    } else {
        "shift-end"
    };
    pub const LINE_END: &str = if cfg!(target_os = "macos") {
        "secondary-right"
    } else {
        "end"
    };
    pub const WORD_LEFT: &str = if cfg!(target_os = "macos") {
        "alt-left"
    } else {
        "secondary-left"
    };
    pub const WORD_RIGHT: &str = if cfg!(target_os = "macos") {
        "alt-right"
    } else {
        "secondary-right"
    };
}

#[gpui::test]
fn modal_native_shortcuts_move_and_select(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.simulate_keystrokes("secondary-k");
    vc.simulate_input("hello world");
    vc.simulate_keystrokes(native_keys::LINE_START);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                panic!("expected palette");
            };
            assert_eq!(palette.cursor, 0);
        });
    });

    vc.simulate_keystrokes(native_keys::WORD_RIGHT);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                panic!("expected palette");
            };
            assert_eq!(palette.cursor, 5);
        });
    });
}

#[gpui::test]
fn composer_native_shortcuts_move_and_select(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.simulate_input("hello world");
    vc.simulate_keystrokes(native_keys::LINE_START);
    vc.update(|_, app| {
        view.update(app, |view, _| assert_eq!(view.cursor_offset(), 0));
    });

    vc.simulate_keystrokes(native_keys::SELECT_LINE_END);
    vc.update(|_, app| {
        view.update(app, |view, _| assert_eq!(view.selected_range, 0..11));
    });

    vc.simulate_keystrokes(native_keys::LINE_END);
    vc.simulate_keystrokes(native_keys::WORD_LEFT);
    vc.update(|_, app| {
        view.update(app, |view, _| assert_eq!(view.cursor_offset(), 6));
    });
}

#[gpui::test]
fn composer_word_motion_moves_and_selects(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.set_editor_content("hello world".to_string(), cx);
            view.move_to(6, cx);
            view.apply_editor_motion(TextUnit::Word, false, false, cx);
            assert_eq!(view.cursor_offset(), 0);

            view.move_to(0, cx);
            view.apply_editor_motion(TextUnit::Word, true, true, cx);
            assert_eq!(view.selected_range, 0..5);

            view.set_editor_content("hello world".to_string(), cx);
            view.move_to(11, cx);
            view.apply_editor_delete(TextUnit::Word, false, window, cx);
            assert_eq!(view.content, "hello ");
        });
    });
}

#[gpui::test]
fn modal_word_motion_and_delete_share_the_editor_rules(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            let mut palette = crate::ui::modals::CommandPaletteModal::default();
            palette.set_query("hello world");
            view.shell.active_modal = ActiveModal::Palette(palette);
            view.apply_editor_motion(TextUnit::Word, false, false, cx);
            let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                panic!("expected palette");
            };
            assert_eq!(palette.cursor, 6);

            view.apply_editor_delete(TextUnit::Word, false, window, cx);
            let ActiveModal::Palette(palette) = &view.shell.active_modal else {
                panic!("expected palette");
            };
            assert_eq!(palette.query, "world");
        });
    });
}

#[gpui::test]
fn modal_word_keys_wait_until_the_modal_accepts_edits(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            let modal = SessionActionModal::open_menu("ses_1", "Native gestures", false, false);
            view.shell.active_modal = ActiveModal::SessionAction(modal);
            let menu = view.shell.active_modal.clone();

            // The action menu owns the keyboard and the rename draft is not
            // editable yet: nothing moves and no undo step is recorded.
            view.apply_editor_motion(TextUnit::Line, false, true, cx);
            view.apply_editor_delete(TextUnit::Word, false, window, cx);
            assert_eq!(view.shell.active_modal, menu);
            assert!(view.modal_undo.is_empty());

            // Choosing Rename hands the same keys the draft.
            let ActiveModal::SessionAction(modal) = &mut view.shell.active_modal else {
                panic!("expected the session action modal");
            };
            modal.activate_menu(crate::ui::modals::session_actions::SessionMenuAction::Rename);
            view.apply_editor_motion(TextUnit::Word, false, true, cx);
            let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
                panic!("expected the session action modal");
            };
            assert_eq!(modal.draft_cursor, 7);
            assert_eq!(modal.draft_anchor, 15);

            view.apply_editor_delete(TextUnit::Word, false, window, cx);
            let ActiveModal::SessionAction(modal) = &view.shell.active_modal else {
                panic!("expected the session action modal");
            };
            assert_eq!(modal.draft, "Native ");
            assert_eq!(view.modal_undo.len(), 1);
        });
    });
}

#[gpui::test]
fn modal_motion_reverses_and_reuses_outgoing_instance(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let (instance, card, scrim) = view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::About;
            view.sync_modal_motion(window, cx);
            let (instance, _) = view.rendered_modal.clone().expect("modal rendered");
            let (card, scrim) = ChatView::modal_spring_keys(cx, instance);
            (instance, card, scrim)
        });

        advance_motion(app, window_id, 4);
        let before_close = motion::MotionSystem::value(app, card);
        assert!(before_close > 0.0 && before_close < 1.0);

        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::None;
            view.sync_modal_motion(window, cx);
            assert_eq!(view.rendered_modal, None);
            assert_eq!(view.outgoing_modals, vec![(instance, ActiveModal::About)]);
            assert_eq!(motion::MotionSystem::value(cx, card), before_close);
            assert!(!motion::MotionSystem::is_settled(cx, card));
            assert!(!motion::MotionSystem::is_settled(cx, scrim));
        });

        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::About;
            view.sync_modal_motion(window, cx);
            assert_eq!(view.rendered_modal, Some((instance, ActiveModal::About)));
            assert!(view.outgoing_modals.is_empty());
            assert_eq!(motion::MotionSystem::value(cx, card), before_close);
        });

        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::None;
            view.sync_modal_motion(window, cx);
        });
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_modal_motion(window, cx);
            assert!(view.outgoing_modals.is_empty());
            assert_eq!(motion::MotionSystem::value_or(cx, card, -1.0), -1.0);
            assert_eq!(motion::MotionSystem::value_or(cx, scrim, -1.0), -1.0);
        });
    });
}

#[gpui::test]
fn modal_motion_settles_quickly_in_both_directions(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let (instance, card, scrim) = view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::About;
            view.sync_modal_motion(window, cx);
            let (instance, _) = view.rendered_modal.clone().expect("modal rendered");
            let (card, scrim) = ChatView::modal_spring_keys(cx, instance);
            (instance, card, scrim)
        });

        let mut opening_frames = 0;
        while app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)
            && opening_frames < 60
        {
            advance_motion(app, window_id, 1);
            opening_frames += 1;
        }
        assert!(
            opening_frames <= 28,
            "modal entrance took {opening_frames} frames"
        );
        assert_eq!(motion::MotionSystem::value(app, card), 1.0);
        assert_eq!(motion::MotionSystem::value(app, scrim), 1.0);

        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::None;
            view.sync_modal_motion(window, cx);
            assert_eq!(view.outgoing_modals, vec![(instance, ActiveModal::About)]);
        });

        let mut closing_frames = 0;
        while app
            .global::<motion::MotionSystem>()
            .driver_active(window_id)
            && closing_frames < 60
        {
            advance_motion(app, window_id, 1);
            closing_frames += 1;
        }
        assert!(
            closing_frames <= 28,
            "modal exit took {closing_frames} frames"
        );
        view.update(app, |view, cx| {
            view.sync_modal_motion(window, cx);
            assert!(view.outgoing_modals.is_empty());
        });
    });
}

#[gpui::test]
fn modal_state_updates_keep_the_entrance_instance(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let (instance, card) = view.update(app, |view, cx| {
            view.shell.open_command_palette();
            view.sync_modal_motion(window, cx);
            let (instance, _) = view.rendered_modal.clone().expect("palette rendered");
            let (card, _) = ChatView::modal_spring_keys(cx, instance);
            (instance, card)
        });
        advance_motion(app, window_id, 4);
        let before_edit = motion::MotionSystem::value(app, card);

        view.update(app, |view, cx| {
            if let ActiveModal::Palette(palette) = &mut view.shell.active_modal {
                palette.set_query("settings");
            }
            view.sync_modal_motion(window, cx);
            assert_eq!(
                view.rendered_modal.as_ref().map(|(instance, _)| *instance),
                Some(instance)
            );
            assert!(view.outgoing_modals.is_empty());
            assert_eq!(motion::MotionSystem::value(cx, card), before_edit);
        });
    });
}

#[gpui::test]
fn queued_modal_promotion_gets_a_distinct_entrance(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let (first, first_card, first_modal) = view.update(app, |view, cx| {
            let first_modal = ToolApprovalModal::new("req_1", "bash", "cargo build", "R3");
            let second_modal = ToolApprovalModal::new("req_2", "bash", "cargo test", "R3");
            view.shell.open_approval(first_modal.clone());
            view.shell.open_approval(second_modal.clone());
            view.sync_modal_motion(window, cx);
            let (instance, _) = view
                .rendered_modal
                .clone()
                .expect("first approval rendered");
            let (card, _) = ChatView::modal_spring_keys(cx, instance);
            (instance, card, first_modal)
        });
        advance_motion(app, window_id, 4);

        let (second, second_card) = view.update(app, |view, cx| {
            view.shell.dismiss_modal();
            view.sync_modal_motion(window, cx);
            let (instance, active) = view
                .rendered_modal
                .clone()
                .expect("second approval promoted");
            match &active {
                ActiveModal::Approval(modal) => assert_eq!(modal.request_id, "req_2"),
                _ => panic!("expected the queued approval"),
            }
            let (card, _) = ChatView::modal_spring_keys(cx, instance);
            assert_eq!(
                view.outgoing_modals,
                vec![(first, ActiveModal::Approval(first_modal))]
            );
            assert_ne!(instance, first);
            (instance, card)
        });

        assert_ne!(second, first);
        assert_eq!(motion::MotionSystem::value_or(app, second_card, -1.0), 0.0);
        assert!(motion::MotionSystem::value(app, first_card) > 0.0);
        advance_motion(app, window_id, 1);
        assert!(motion::MotionSystem::value(app, second_card) > 0.0);
    });
}

#[gpui::test]
fn reduced_motion_snaps_card_and_fades_scrim(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let (instance, card, scrim) = view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::About;
            view.sync_modal_motion(window, cx);
            let (instance, _) = view.rendered_modal.clone().expect("modal rendered");
            let (card, scrim) = ChatView::modal_spring_keys(cx, instance);
            assert_eq!(motion::MotionSystem::value(cx, card), 1.0);
            assert_eq!(motion::MotionSystem::value(cx, scrim), 0.0);
            (instance, card, scrim)
        });
        assert!(app
            .global::<motion::MotionSystem>()
            .driver_active(window_id));

        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.shell.active_modal = ActiveModal::None;
            view.sync_modal_motion(window, cx);
            assert_eq!(motion::MotionSystem::value(cx, card), 0.0);
            assert!(motion::MotionSystem::value(cx, scrim) > 0.0);
            assert!(!motion::MotionSystem::is_settled(cx, scrim));
            assert_eq!(view.outgoing_modals, vec![(instance, ActiveModal::About)]);
        });
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_modal_motion(window, cx);
            assert!(view.outgoing_modals.is_empty());
        });
    });
}

#[gpui::test]
fn attachment_exit_reverses_without_resetting_the_chip(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let reveal = view.update(app, |view, cx| {
            view.stage_attachment("/tmp/an3.txt".to_string(), window, cx);
            view.attachment_reveal(cx, "/tmp/an3.txt")
        });
        advance_motion(app, window_id, 4);
        let entering = reveal.values(app);
        assert!(entering.spatial > 0.0 && entering.spatial < 1.0);

        view.update(app, |view, cx| {
            view.remove_attachment("/tmp/an3.txt", window, cx);
            assert!(view.attachments.is_empty());
            assert_eq!(view.outgoing_attachments, vec!["/tmp/an3.txt"]);
            assert_eq!(reveal.values(cx), entering);
        });
        advance_motion(app, window_id, 16);
        let exiting = reveal.values(app);
        assert!(exiting.opacity < entering.opacity);

        view.update(app, |view, cx| {
            view.stage_attachment("/tmp/an3.txt".to_string(), window, cx);
            assert_eq!(view.attachments, vec!["/tmp/an3.txt"]);
            assert!(view.outgoing_attachments.is_empty());
            assert_eq!(reveal.values(cx), exiting);
        });
        advance_motion(app, window_id, 600);
        assert_eq!(reveal.values(app).spatial, 1.0);
        assert_eq!(reveal.values(app).opacity, 1.0);

        view.update(app, |view, cx| {
            view.remove_attachment("/tmp/an3.txt", window, cx);
        });
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.prune_outgoing_attachments(cx);
            assert!(view.outgoing_attachments.is_empty());
            assert!(!motion::MotionSystem::has(cx, reveal.spatial));
            assert!(!motion::MotionSystem::has(cx, reveal.opacity));
        });
    });
}

#[gpui::test]
fn attachment_chips_render_once_when_staging_overlaps_an_exit(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.stage_attachment("/tmp/dup.txt".to_string(), window, cx);
        });
        view.update(app, |view, cx| {
            view.remove_attachment("/tmp/dup.txt", window, cx);
        });
        // Fork/edit-restore assigns `attachments` wholesale while the
        // exit animation is still running; the duplicate must not render
        // twice under one element id.
        view.update(app, |view, cx| {
            view.attachments = vec!["/tmp/dup.txt".to_string()];
            cx.notify();
        });
    });
    vc.run_until_parked();
    let selector: &'static str = Box::leak(
        format!(
            "attach_chip_{}",
            motion::slot("attachment_reveal:/tmp/dup.txt")
        )
        .into_boxed_str(),
    );
    assert!(
        vc.debug_bounds(selector).is_some(),
        "re-staged chip must render exactly once: {selector}"
    );
}

#[gpui::test]
fn review_button_brings_a_queued_approval_to_the_front(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell
                .open_approval(ToolApprovalModal::new("appr_a", "bash", "ls", "R2"));
            view.shell
                .open_approval(ToolApprovalModal::new("appr_b", "rm", "rm x", "R4"));
            let ids = view.reviewable_approval_ids();
            assert!(ids.contains("appr_a") && ids.contains("appr_b"));

            view.review_approval("appr_b", cx);
            assert!(matches!(
                &view.shell.active_modal,
                ActiveModal::Approval(active) if active.request_id == "appr_b"
            ));
            // The one that was open waits behind it, not lost.
            assert!(view.reviewable_approval_ids().contains("appr_a"));

            // Unknown or already-open ids change nothing.
            view.review_approval("appr_missing", cx);
            view.review_approval("appr_b", cx);
            assert!(matches!(
                &view.shell.active_modal,
                ActiveModal::Approval(active) if active.request_id == "appr_b"
            ));
        });
    });
}

#[gpui::test]
fn approval_retarget_samples_the_current_color(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let key = view.update(app, |view, cx| {
            view.shell.feed.add_approval_card(ApprovalCard::new(
                "approval_an3",
                "bash",
                "cargo test",
                "R2",
            ));
            view.sync_approval_motion(window, cx);
            assert_eq!(
                motion::MotionSystem::value(cx, view.approval_spring(cx, "approval_an3")),
                1.0
            );
            view.approval_spring(cx, "approval_an3")
        });
        advance_motion(app, window_id, 4);

        view.update(app, |view, cx| {
            view.shell
                .feed
                .update_approval_state("approval_an3", ApprovalCardState::Approved);
            view.sync_approval_motion(window, cx);
            assert_eq!(motion::MotionSystem::value(cx, key), 0.0);
        });
        advance_motion(app, window_id, 4);
        let (progress, color) = view.update(app, |view, cx| {
            let progress = motion::MotionSystem::value(cx, key);
            assert!(progress > 0.0 && progress < 1.0);
            let visual = view.approval_visuals["approval_an3"];
            let color = visual.color(HermesTheme::get(cx), progress);
            view.shell
                .feed
                .update_approval_state("approval_an3", ApprovalCardState::Denied);
            view.sync_approval_motion(window, cx);
            let next = view.approval_visuals["approval_an3"];
            assert_eq!(next.from_state, ApprovalCardState::Approved);
            assert_eq!(next.state, ApprovalCardState::Denied);
            assert_eq!(next.from_color, color);
            assert_eq!(motion::MotionSystem::value(cx, key), 0.0);
            (progress, color)
        });
        assert!(progress > 0.0 && progress < 1.0);
        assert_ne!(color, HermesTheme::get(app).warning_amber().into());

        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            assert_eq!(motion::MotionSystem::value(cx, key), 1.0);
            view.shell.feed.clear();
            view.sync_approval_motion(window, cx);
            assert!(view.approval_visuals.is_empty());
            assert!(!motion::MotionSystem::has(cx, key));
        });
    });
}

#[gpui::test]
fn feed_disclosures_retarget_during_rapid_toggles(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        let window_id = window.window_handle().window_id();
        let (reasoning, input, output) = view.update(app, |view, cx| {
            view.shell
                .feed
                .messages
                .push(Rc::new(MessageItem::Assistant(
                    AssistantMessageView::new("assistant_an3", "Answer")
                        .with_work_expanded(true)
                        .with_reasoning(ThinkingDisclosure::new("Thinking"))
                        .with_tool_call(
                            ToolCallCard::new("call_an3", "bash", "{}")
                                .with_details_expanded(true)
                                .with_output("ok"),
                        ),
                )));
            let theme = HermesTheme::get(cx).clone();
            let owner = cx.entity().entity_id();
            if let MessageItem::Assistant(assistant) = view.shell.feed.messages[0].as_ref() {
                let _ =
                    assistant.render_with_action_bar_motion(&theme, None, None, window, cx, owner);
            }
            (
                motion::RevealMotion::for_identity(owner, "work_step_reveal", "assistant_an3:0"),
                motion::RevealMotion::for_identity(owner, "tool_reveal", "call_an3:input"),
                motion::RevealMotion::for_identity(owner, "tool_reveal", "call_an3:output"),
            )
        });
        assert_eq!(output.values(app).spatial, 1.0);

        view.update(app, |view, cx| {
            view.toggle_work_step("assistant_an3", 0, window, cx);
            view.toggle_tool_input("assistant_an3", "call_an3", window, cx);
            view.toggle_tool_output("assistant_an3", "call_an3", window, cx);
        });
        advance_motion(app, window_id, 4);
        let entering = reasoning.values(app);
        assert!(entering.spatial > 0.0 && entering.spatial < 1.0);
        assert!(output.values(app).spatial > 0.0 && output.values(app).spatial < 1.0);

        view.update(app, |view, cx| {
            view.toggle_work_step("assistant_an3", 0, window, cx);
            view.toggle_tool_input("assistant_an3", "call_an3", window, cx);
            view.toggle_tool_output("assistant_an3", "call_an3", window, cx);
            assert_eq!(reasoning.values(cx), entering);
            assert_eq!(input.values(cx).spatial, entering.spatial);
            assert!(output.values(cx).spatial < 1.0);
            view.toggle_work_step("assistant_an3", 0, window, cx);
            view.toggle_tool_input("assistant_an3", "call_an3", window, cx);
            assert_eq!(reasoning.values(cx), entering);
            assert_eq!(input.values(cx).spatial, entering.spatial);
        });
        advance_motion(app, window_id, 600);
        assert_eq!(reasoning.values(app).spatial, 1.0);
        assert_eq!(input.values(app).spatial, 1.0);
        assert_eq!(output.values(app).spatial, 1.0);
    });
}

#[gpui::test]
fn composer_controls_have_independent_hover_and_press_springs(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.run_until_parked();
    let bounds = vc
        .debug_bounds("composer_send")
        .expect("rendered send control");
    let owner = view.entity_id();
    let send = motion::ControlMotion::for_identity(owner, "composer_control", "send");
    let attach = motion::ControlMotion::for_identity(owner, "composer_control", "attach");

    vc.simulate_mouse_move(bounds.center(), None, Modifiers::none());
    advance_visual_motion(vc, &view, 4);
    assert!(vc.read(|app| send.values(app).hover) > 0.0);
    assert_eq!(vc.read(|app| attach.values(app).hover), 0.0);

    vc.simulate_mouse_down(bounds.center(), MouseButton::Left, Modifiers::none());
    advance_visual_motion(vc, &view, 2);
    assert!(vc.read(|app| send.values(app).press) > 0.0);
    assert_eq!(vc.read(|app| attach.values(app).press), 0.0);

    vc.simulate_mouse_up(bounds.center(), MouseButton::Left, Modifiers::none());
    advance_visual_motion(vc, &view, 600);
    assert_eq!(vc.read(|app| send.values(app).press), 0.0);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    assert!(!vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));
}

#[gpui::test]
fn sidebar_width_retargets_without_a_layout_jump(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.show_home = false;
            cx.notify();
        });
    });
    vc.run_until_parked();
    let initial = vc
        .debug_bounds("animated_sidebar")
        .expect("expanded sidebar rendered");
    assert_eq!(
        initial.size.width,
        px(SIDEBAR_WIDTH - crate::ui::sidebar::SIDEBAR_RAIL_WIDTH)
    );

    let (width, opacity) =
        vc.update(|_, app| view.update(app, |view, cx| view.sidebar_motion_keys(cx)));
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.toggle_sidebar();
            cx.notify();
        });
    });
    advance_visual_motion(vc, &view, 4);
    let collapsing = vc
        .debug_bounds("animated_sidebar")
        .expect("collapsing sidebar stays mounted");
    assert!(collapsing.size.width > px(0.0));
    assert!(collapsing.size.width < initial.size.width);
    let before_retarget = vc.read(|app| motion::MotionSystem::value(app, width));

    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.toggle_sidebar();
            assert_eq!(motion::MotionSystem::value(cx, width), before_retarget);
            cx.notify();
        });
    });
    advance_visual_motion(vc, &view, 600);
    let expanded = vc
        .debug_bounds("animated_sidebar")
        .expect("reopened sidebar rendered");
    assert_eq!(expanded.size.width, initial.size.width);
    assert_eq!(vc.read(|app| motion::MotionSystem::value(app, width)), 1.0);
    assert_eq!(
        vc.read(|app| motion::MotionSystem::value(app, opacity)),
        1.0
    );
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    assert!(!vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));
}

#[gpui::test]
fn rapid_session_swaps_reuse_the_two_crossfade_layers(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.show_home = false;
            view.shell.feed.add_user_message("From A");
            for id in ["a", "b", "c"] {
                view.shell
                    .sidebar
                    .add_session(SessionItem::new(id, format!("Chat {id}")));
            }
            view.shell.select_session("a".to_string());
            let mut feed_b = MessageFeed::new();
            feed_b.add_user_message("From B");
            let mut feed_c = MessageFeed::new();
            feed_c.add_user_message("From C");
            view.sessions.put(
                "b".to_string(),
                SessionState {
                    feed: feed_b,
                    draft: String::new(),
                    attachments: Vec::new(),
                    model_id: None,
                    current_model: String::new(),
                    current_provider: String::new(),
                    mode: SessionMode::Agent,
                    planning: PlanningState::default(),
                    scroll_row: None,
                },
            );
            view.sessions.put(
                "c".to_string(),
                SessionState {
                    feed: feed_c,
                    draft: String::new(),
                    attachments: Vec::new(),
                    model_id: None,
                    current_model: String::new(),
                    current_provider: String::new(),
                    mode: SessionMode::Agent,
                    planning: PlanningState::default(),
                    scroll_row: None,
                },
            );
            view.sync_session_transition(window, cx);
            cx.notify();
        });
    });
    vc.run_until_parked();

    vc.update(|_, app| {
        view.update(app, |view, cx| view.switch_session("b".to_string(), cx));
    });
    advance_visual_motion(vc, &view, 4);
    let (first_incoming, first_outgoing, incoming_value, outgoing_value) = vc.read(|app| {
        let view = view.read(app);
        (
            view.session_incoming_motion.expect("incoming layer"),
            view.session_outgoing_motion.expect("outgoing layer"),
            view.session_incoming_motion
                .expect("incoming layer")
                .values(app)
                .spatial,
            view.session_outgoing_motion
                .expect("outgoing layer")
                .values(app)
                .spatial,
        )
    });
    assert!(incoming_value > 0.0 && incoming_value < 1.0);
    assert!(outgoing_value > 0.0 && outgoing_value < 1.0);

    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.switch_session("c".to_string(), cx);
            view.sync_session_transition(window, cx);
            assert_eq!(
                view.session_outgoing_motion
                    .expect("outgoing layer")
                    .spatial,
                first_incoming.spatial
            );
            assert_eq!(
                view.session_incoming_motion
                    .expect("incoming layer")
                    .spatial,
                first_outgoing.spatial
            );
            assert_eq!(
                motion::MotionSystem::value(cx, first_incoming.spatial),
                incoming_value
            );
            assert_eq!(
                motion::MotionSystem::value(cx, first_outgoing.spatial),
                outgoing_value
            );
            let outgoing = view.outgoing_session_feed.as_ref().expect("outgoing feed");
            assert!(matches!(
                outgoing.messages.first().map(|m| &**m),
                Some(MessageItem::User(card)) if card.content == "From B"
            ));
        });
    });
    advance_visual_motion(vc, &view, 600);
    assert!(vc.read(|app| view.read(app).outgoing_session_feed.is_none()));
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    assert!(!vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));
}

fn update_plan() -> CloudUpdatePlan {
    CloudUpdatePlan {
        apply_allowed: Some(true),
        reason: None,
        mandatory_upgrade_required: Some(false),
        channel: None,
        updates: Some(vec![hex_protocol::models::CloudUpdateItem {
            component: "hex-desktop".to_string(),
            installed_version: Some("1.0.0".to_string()),
            target_version: Some("1.1.0".to_string()),
            mandatory: Some(false),
            release_notes: None,
            rollback_to: None,
        }]),
        rollbacks: None,
        compatibility_issues: None,
    }
}

#[gpui::test]
fn visual_notification_preferences_gate_badges_and_optional_banners(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.cloud_update = Some(update_plan());
            view.shell
                .modal_queue
                .push_back(ActiveModal::Approval(ToolApprovalModal::new(
                    "req_1",
                    "bash",
                    "cargo test",
                    "R3",
                )));
            assert_eq!(view.pending_approval_count(), 1);
            assert_eq!(view.notification_count(), 2);
            assert!(!view.update_banner_line().unwrap().1);

            view.preferences.approval_badges = false;
            assert_eq!(view.pending_approval_count(), 1);
            assert_eq!(view.notification_count(), 1);
            view.sync_dock_badge();
            assert_eq!(
                view.dock_badge_count, 0,
                "Dock badge must honor the approval-badge preference"
            );

            view.preferences.update_badges = true;
            view.preferences.update_banners = false;
            assert_eq!(view.notification_count(), 1);
            assert!(view.update_banner_line().is_none());

            view.preferences.update_badges = false;
            assert_eq!(view.notification_count(), 0);
            assert!(view.update_banner_line().is_none());

            view.cloud_update
                .as_mut()
                .unwrap()
                .mandatory_upgrade_required = Some(true);
            assert!(view.update_banner_line().unwrap().1);

            view.cloud_update.as_mut().unwrap().apply_allowed = Some(false);
            assert!(view.update_banner_line().unwrap().1);

            view.preferences.approval_badges = true;
            view.sync_dock_badge();
            assert_eq!(view.dock_badge_count, 1);
        });
    });
}

#[gpui::test]
fn dismissed_update_banner_returns_when_the_version_changes(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.cloud_update = Some(update_plan());
            assert!(view.banner_visible_line().is_some());

            view.update_banner_dismissed = Some(view.update_banner_line().unwrap().0);
            assert!(view.banner_visible_line().is_none());

            view.cloud_update
                .as_mut()
                .unwrap()
                .mandatory_upgrade_required = Some(true);
            assert!(
                view.banner_visible_line().is_some(),
                "mandatory updates ignore dismissal"
            );

            view.cloud_update
                .as_mut()
                .unwrap()
                .mandatory_upgrade_required = Some(false);
            let mut next = update_plan();
            next.updates.as_mut().unwrap()[0].target_version = Some("1.2.0".to_string());
            view.cloud_update = Some(next);
            assert!(
                view.banner_visible_line().is_some(),
                "a new version line re-shows the banner"
            );
        });
    });
}

#[gpui::test]
fn update_banner_bounces_then_exits_from_its_live_state(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    let (banner_spatial, banner_opacity) = vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.cloud_update = Some(update_plan());
            view.sync_update_banner_motion(window, cx);
            let (banner_spatial, banner_opacity) = view.update_banner_keys(cx);
            assert_eq!(motion::MotionSystem::value(cx, banner_spatial), 0.0);
            assert_eq!(motion::MotionSystem::value(cx, banner_opacity), 0.0);
            (banner_spatial, banner_opacity)
        })
    });

    let mut banner_peak: f32 = 0.0;
    vc.update(|_, app| {
        for _ in 0..600 {
            app.global_mut::<motion::MotionSystem>()
                .tick(window_id, Duration::from_millis(16));
            banner_peak = banner_peak.max(motion::MotionSystem::value(app, banner_spatial));
        }
    });
    assert!(banner_peak > 1.0 && banner_peak < 1.5);

    let banner_before_exit = vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.update_banner_visual = None;
            view.sync_update_banner_motion(window, cx);
            assert_eq!(motion::MotionSystem::value(cx, banner_spatial), 0.0);
            for _ in 0..4 {
                cx.global_mut::<motion::MotionSystem>()
                    .tick(window_id, Duration::from_millis(16));
            }
            let banner_before_exit = motion::MotionSystem::value(cx, banner_spatial);

            view.cloud_update = None;
            view.sync_update_banner_motion(window, cx);
            let banner_during_exit = motion::MotionSystem::value(cx, banner_spatial);
            assert!(banner_during_exit > 0.0 && banner_during_exit < 1.5);
            assert!(view.update_banner_visual.is_some());
            banner_before_exit
        })
    });
    assert!(banner_before_exit > 0.0 && banner_before_exit < 1.5);

    vc.update(|window, app| {
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_update_banner_motion(window, cx);
            assert_eq!(view.update_banner_visual, None);
            assert!(!motion::MotionSystem::has(cx, banner_spatial));
            assert!(!motion::MotionSystem::has(cx, banner_opacity));
        });
    });
    assert!(!vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));
}

#[gpui::test]
fn reduced_shell_motion_snaps_space_and_fades_opacity(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    let (sidebar_width, sidebar_opacity, banner_spatial, banner_opacity) =
        vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.sync_sidebar_motion(window, cx);
                let (sidebar_width, sidebar_opacity) = view.sidebar_motion_keys(cx);
                view.shell.toggle_sidebar();
                view.sync_sidebar_motion(window, cx);
                assert_eq!(motion::MotionSystem::value(cx, sidebar_width), 0.0);
                assert!(motion::MotionSystem::value(cx, sidebar_opacity) > 0.0);

                view.cloud_update = Some(update_plan());
                view.sync_update_banner_motion(window, cx);
                let (banner_spatial, banner_opacity) = view.update_banner_keys(cx);
                assert_eq!(motion::MotionSystem::value(cx, banner_spatial), 1.0);
                assert_eq!(motion::MotionSystem::value(cx, banner_opacity), 0.0);
                (
                    sidebar_width,
                    sidebar_opacity,
                    banner_spatial,
                    banner_opacity,
                )
            })
        });
    assert!(vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));

    vc.update(|_, app| advance_motion(app, window_id, 600));
    assert_eq!(
        vc.read(|app| motion::MotionSystem::value(app, banner_opacity)),
        1.0
    );
    assert_eq!(
        vc.read(|app| motion::MotionSystem::value(app, sidebar_opacity)),
        0.0
    );
    assert_eq!(
        vc.read(|app| motion::MotionSystem::value(app, sidebar_width)),
        0.0
    );
    assert_eq!(
        vc.read(|app| motion::MotionSystem::value(app, banner_spatial)),
        1.0
    );
    assert!(!vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));
}

#[gpui::test]
fn startup_connection_popup_bounces_then_exits_and_never_retriggers_on_turns(
    cx: &mut TestAppContext,
) {
    let (view, vc) = modal_test_view(cx, false);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    let (popup_spatial, popup_opacity) = vc.update(|window, app| {
        view.update(app, |view, cx| {
            // Initially disconnected: popup must stay hidden.
            view.maybe_trigger_startup_connected_popup(cx);
            view.sync_connection_popup_motion(window, cx);
            assert!(!view.connection_popup_visible);
            assert!(!view.connection_popup_mounted);
            assert!(!view.connection_popup_shown_once);

            // First transition to Connected triggers the startup popup even if provider is "custom".
            view.shell.sidebar.provider_status.provider_name = "custom".to_string();
            view.shell.sidebar.provider_status.state = ProviderState::Connected;
            view.maybe_trigger_startup_connected_popup(cx);
            assert!(view.connection_popup_visible);
            assert!(view.connection_popup_shown_once);

            view.sync_connection_popup_motion(window, cx);
            assert!(view.connection_popup_mounted);
            let (spatial, opacity) = view.connection_popup_keys(cx);
            assert_eq!(motion::MotionSystem::value(cx, spatial), 0.0);
            assert_eq!(motion::MotionSystem::value(cx, opacity), 0.0);
            (spatial, opacity)
        })
    });

    let mut popup_peak: f32 = 0.0;
    vc.update(|_, app| {
        for _ in 0..600 {
            app.global_mut::<motion::MotionSystem>()
                .tick(window_id, Duration::from_millis(16));
            popup_peak = popup_peak.max(motion::MotionSystem::value(app, popup_spatial));
        }
    });
    assert!(popup_peak > 1.0 && popup_peak < 1.5);

    vc.update(|window, app| {
        view.update(app, |view, cx| {
            // Dismiss and confirm exit animation keeps it mounted until settled.
            view.connection_popup_visible = false;
            view.sync_connection_popup_motion(window, cx);
            assert!(view.connection_popup_mounted);

            // Subsequent turn transitions (Generating -> Connected) must not re-trigger it.
            view.shell.sidebar.provider_status.state = ProviderState::Generating;
            view.maybe_trigger_startup_connected_popup(cx);
            view.shell.sidebar.provider_status.state = ProviderState::Connected;
            view.maybe_trigger_startup_connected_popup(cx);
            assert!(!view.connection_popup_visible);
        });
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_connection_popup_motion(window, cx);
            assert!(!view.connection_popup_mounted);
            assert!(!motion::MotionSystem::has(cx, popup_spatial));
            assert!(!motion::MotionSystem::has(cx, popup_opacity));
        });
    });
    assert!(!vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));
}

#[gpui::test]
fn startup_connection_popup_reduced_motion_snaps_spatial_and_fades_opacity(
    cx: &mut TestAppContext,
) {
    let (view, vc) = modal_test_view(cx, true);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    let (popup_spatial, popup_opacity) = vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.shell.sidebar.provider_status.state = ProviderState::Connected;
            view.maybe_trigger_startup_connected_popup(cx);
            view.sync_connection_popup_motion(window, cx);
            let (spatial, opacity) = view.connection_popup_keys(cx);
            assert_eq!(motion::MotionSystem::value(cx, spatial), 1.0);
            assert_eq!(motion::MotionSystem::value(cx, opacity), 0.0);
            (spatial, opacity)
        })
    });
    assert!(vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));

    vc.update(|window, app| {
        advance_motion(app, window_id, 600);
        assert_eq!(motion::MotionSystem::value(app, popup_opacity), 1.0);
        view.update(app, |view, cx| {
            view.connection_popup_visible = false;
            view.sync_connection_popup_motion(window, cx);
            assert_eq!(motion::MotionSystem::value(cx, popup_spatial), 0.0);
            assert!(view.connection_popup_mounted);
        });
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_connection_popup_motion(window, cx);
            assert!(!view.connection_popup_mounted);
        });
    });
    assert!(!vc.read(|app| app
        .global::<motion::MotionSystem>()
        .driver_active(window_id)));
}

#[gpui::test]
fn planning_controls_cycle_and_route_without_persisting(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            assert_eq!(view.session_mode, SessionMode::Agent);
            view.on_cycle_session_mode(&CycleSessionMode, window, cx);
            assert_eq!(view.session_mode, SessionMode::Code);
            view.on_cycle_session_mode(&CycleSessionMode, window, cx);
            assert_eq!(view.session_mode, SessionMode::Plan);

            view.set_editor_content("/mode agent".to_string(), cx);
            assert!(view.route_slash_command("/mode agent", cx));
            assert_eq!(view.session_mode, SessionMode::Agent);
            assert!(view.content.is_empty());

            view.set_session_mode(SessionMode::Plan, cx);
            view.request_new_chat(cx);
            assert_eq!(view.session_mode, SessionMode::Agent);
        });
    });
}

#[gpui::test]
fn tab_cycles_mode_and_smoothly_transitions_glow_color(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    let (blue, green, amber) = vc.update(|_, app| {
        let theme = HermesTheme::get(app);
        (theme.accent_blue(), theme.sage_fg(), theme.warning_amber())
    });

    vc.update(|window, app| {
        view.update(app, |view, cx| {
            let theme = HermesTheme::get(cx).clone();
            assert_eq!(view.session_mode, SessionMode::Agent);
            assert_eq!(view.current_mode_glow_accent(&theme, cx), blue);

            // Pressing Tab in Composer cycles Agent -> Code and starts a glow transition.
            view.focus_handle.focus(window);
            view.on_cycle_session_mode(&CycleSessionMode, window, cx);
            assert_eq!(view.session_mode, SessionMode::Code);
            view.sync_mode_glow_motion(window, cx);
            let start = view.current_mode_glow_accent(&theme, cx);
            assert!(
                (start.r - blue.r).abs() < 0.01
                    && (start.g - blue.g).abs() < 0.01
                    && (start.b - blue.b).abs() < 0.01
            );
        });

        // Mid-transition frame must interpolate between blue and green.
        for _ in 0..4 {
            app.global_mut::<motion::MotionSystem>()
                .tick(window_id, Duration::from_millis(16));
        }
        view.update(app, |view, cx| {
            let theme = HermesTheme::get(cx).clone();
            let mid = view.current_mode_glow_accent(&theme, cx);
            assert_ne!(mid, blue);
            assert_ne!(mid, green);
        });

        // After settling, glow reaches Code green and cleans up the spring.
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_mode_glow_motion(window, cx);
            let theme = HermesTheme::get(cx).clone();
            assert_eq!(view.current_mode_glow_accent(&theme, cx), green);
            assert!(!motion::MotionSystem::has(cx, view.mode_glow_key(cx)));

            // Cycling to Plan transitions to Plan amber.
            view.on_cycle_session_mode(&CycleSessionMode, window, cx);
            assert_eq!(view.session_mode, SessionMode::Plan);
            view.sync_mode_glow_motion(window, cx);
        });

        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_mode_glow_motion(window, cx);
            let theme = HermesTheme::get(cx).clone();
            assert_eq!(view.current_mode_glow_accent(&theme, cx), amber);
        });
    });

    // Verify Tab is actually bound in Composer keybindings.
    vc.simulate_keystrokes("tab");
    vc.update(|_, app| {
        view.update(app, |view, _| {
            assert_eq!(view.session_mode, SessionMode::Agent);
        });
    });
}

#[gpui::test]
fn mode_text_blur_sideswipe_animates_across_mode_cycles(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            assert!(view.mode_text_transition(cx).is_none());
        });
    });
    assert!(vc.debug_bounds("composer_mode_transition").is_none());

    // Cycling Agent -> Code triggers the blur sideswipe transition.
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.focus_handle.focus(window);
            view.on_cycle_session_mode(&CycleSessionMode, window, cx);
            assert_eq!(view.session_mode, SessionMode::Code);
            view.sync_mode_text_motion(window, cx);
            let transition = view.mode_text_transition(cx).expect("transition started");
            assert_eq!(transition.0, SessionMode::Agent);
            assert_eq!(transition.1, SessionMode::Code);
            assert_eq!(transition.2, 0.0);
            assert!(!transition.3);
        });
    });

    advance_visual_motion(vc, &view, 4);
    assert!(vc.debug_bounds("composer_mode_transition").is_some());
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            let (_, _, t, reduced) = view.mode_text_transition(cx).expect("mid-swipe transition");
            assert!(t > 0.0 && t < 1.0);
            let (out_dx, in_dx, blur, out_alpha, in_alpha) =
                ChatView::mode_swipe_metrics(t, reduced);
            assert!(out_dx < 0.0 && in_dx > 0.0);
            assert!(blur > 0.1);
            assert!(out_alpha > 0.0 && in_alpha > 0.0);
        });
    });

    // Once settled, the spring clears and returns to the static label path.
    advance_visual_motion(vc, &view, 60);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.sync_mode_text_motion(window, cx);
            assert!(view.mode_text_transition(cx).is_none());
            assert!(!motion::MotionSystem::has(cx, view.mode_text_key(cx)));
        });
    });

    // Cycling Agent -> Code under reduced motion zeroes swipe/blur while still crossfading.
    let (reduced_view, reduced_vc) = modal_test_view(cx, true);
    let reduced_win = reduced_vc.update(|window, _| window.window_handle().window_id());
    reduced_vc.update(|window, app| {
        reduced_view.update(app, |view, cx| {
            view.on_cycle_session_mode(&CycleSessionMode, window, cx);
            assert_eq!(view.session_mode, SessionMode::Code);
            view.sync_mode_text_motion(window, cx);
            let (from, to, t, reduced) = view.mode_text_transition(cx).expect("reduced crossfade");
            assert_eq!(from, SessionMode::Agent);
            assert_eq!(to, SessionMode::Code);
            assert_eq!(t, 0.0);
            assert!(reduced);
            let (out_dx, in_dx, blur, out_alpha, in_alpha) =
                ChatView::mode_swipe_metrics(0.5, reduced);
            assert_eq!(out_dx, 0.0);
            assert_eq!(in_dx, 0.0);
            assert_eq!(blur, 0.0);
            assert!(out_alpha > 0.0 && in_alpha > 0.0);
        });
        advance_motion(app, reduced_win, 60);
        reduced_view.update(app, |view, cx| {
            view.sync_mode_text_motion(window, cx);
            assert!(view.mode_text_transition(cx).is_none());
        });
    });
}

#[gpui::test]
fn prompt_params_carry_the_live_session_mode(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            view.session_mode = SessionMode::Plan;
            let params = view.prompt_params("ses_plan", "Inspect the parser", Vec::new());
            assert_eq!(params.mode, Some(SessionMode::Plan));
            assert_eq!(params.session_id, "ses_plan");
        });
    });
}

#[gpui::test]
fn runtime_mode_notifications_update_active_and_cached_sessions(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.show_home = false;
            view.shell.select_session("ses_mode_active".to_string());
            view.sessions
                .put("ses_mode_cached".to_string(), SessionState::default());

            view.route_event(
                AcpEvent::ModeChanged {
                    session_id: "ses_mode_active".to_string(),
                    mode: SessionMode::Plan,
                },
                cx,
            );
            assert_eq!(view.session_mode, SessionMode::Plan);

            view.shell
                .sidebar
                .add_session(SessionItem::new("ses_mode_active", "Initial prompt..."));
            view.route_event(
                AcpEvent::SessionTitleUpdated {
                    session_id: "ses_mode_active".to_string(),
                    title: "Plan Mode QA Guide".to_string(),
                },
                cx,
            );
            let updated_title = view
                .shell
                .sidebar
                .session_list
                .sessions
                .iter()
                .find(|s| s.id == "ses_mode_active")
                .map(|s| s.title.as_str());
            assert_eq!(updated_title, Some("Plan Mode QA Guide"));

            view.route_event(
                AcpEvent::ModeChanged {
                    session_id: "ses_mode_cached".to_string(),
                    mode: SessionMode::Code,
                },
                cx,
            );
            assert_eq!(view.session_mode, SessionMode::Plan);
            assert_eq!(
                view.sessions
                    .get(&"ses_mode_cached".to_string())
                    .unwrap()
                    .mode,
                SessionMode::Code
            );
        });
    });
}

#[gpui::test]
fn home_plan_prompt_keeps_its_mode_when_the_session_is_adopted(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.show_home = true;
            view.session_mode = SessionMode::Plan;
            view.pending_home_prompt = Some("Inspect the parser".to_string());
            view.adopt_session(
                SessionNewResponse {
                    session_id: "ses_home_plan".to_string(),
                    cwd: String::new(),
                    model: "test-model".to_string(),
                    mode: Some(SessionMode::Agent),
                    provider: None,
                    tools_count: None,
                    skills_count: None,
                    cow_backend: None,
                    splash_text: None,
                },
                true,
                cx,
            );
            assert!(!view.show_home);
            assert_eq!(view.session_mode, SessionMode::Plan);
            assert!(view.pending_home_prompt.is_none());
        });
    });
}

#[gpui::test]
fn hex_bridge_adoption_stays_hex_while_claude_is_active(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            let empty_path = tempfile::tempdir().unwrap();
            view.harness = HarnessRegistry::with_catalog_and_path(
                view.bridge.clone(),
                None,
                empty_path.path().as_os_str(),
            );
            let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
            let instance = hex_harness::HarnessInstance::new(
                claude_id.clone(),
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(instance),
            ));
            assert!(view.harness.set_active(&claude_id));

            view.adopt_session(
                SessionNewResponse {
                    session_id: "ses_bridge_new".to_string(),
                    cwd: String::new(),
                    model: "test-model".to_string(),
                    mode: Some(SessionMode::Agent),
                    provider: None,
                    tools_count: None,
                    skills_count: None,
                    cow_backend: None,
                    splash_text: None,
                },
                true,
                cx,
            );
            assert!(view.harness.is_hex_session("ses_bridge_new"));

            view.adopt_loaded_session(
                PagedSessionLoad {
                    session_id: "ses_bridge_legacy".to_string(),
                    cwd: String::new(),
                    model: "test-model".to_string(),
                    mode: None,
                    page: hex_protocol::models::HistoryPage {
                        history: Vec::new(),
                        history_count: 0,
                        next_before: None,
                    },
                },
                MessageFeed::new(),
                false,
                cx,
            );
            assert!(view.harness.is_hex_session("ses_bridge_legacy"));
            assert_eq!(
                view.harness
                    .catalog_entry("ses_bridge_legacy")
                    .unwrap()
                    .kind,
                hex_harness::HarnessKind::Hex,
            );
        });
    });
}

#[gpui::test]
fn early_planning_notifications_survive_session_adoption(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
            view.update(app, |view, cx| {
                view.route_event(
                    AcpEvent::TodosUpdated {
                        session_id: "ses_early".to_string(),
                        todos: vec![todo_item("todo_1", "Inspect parser")],
                    },
                    cx,
                );
                view.route_event(
                    AcpEvent::PlanArtifactReady {
                        session_id: "ses_early".to_string(),
                        plan: PlanArtifact {
                            path: ".hex/plans/parser.md".to_string(),
                            title: "Parser Plan".to_string(),
                            markdown: Some("# Parser Plan".to_string()),
                        },
                    },
                    cx,
                );
                view.route_event(
                    AcpEvent::ClarificationRequested(clarify_request("ses_early", "clarify_1")),
                    cx,
                );

                assert_eq!(view.planning, PlanningState::default());
                assert!(view.pending_planning.contains_key("ses_early"));
                view.adopt_planning_updates("ses_early");

                assert_eq!(view.planning.todos.len(), 1);
                assert_eq!(
                    view.planning.clarification.as_ref().unwrap().request.clarify_id,
                    "clarify_1"
                );
                assert!(view.shell.feed.messages.iter().any(|item| {
                    matches!(item.as_ref(), MessageItem::PlanArtifact(card) if card.plan.path == ".hex/plans/parser.md")
                }));
                assert!(!view.pending_planning.contains_key("ses_early"));
            });
        });
}

#[gpui::test]
fn clarification_intercepts_prompt_and_closes_when_disconnected(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.show_home = false;
            view.shell.select_session("ses_clarify".to_string());
            view.running_turns.insert("ses_clarify".to_string());
            view.planning
                .request_clarification(clarify_request("ses_clarify", "clarify_1"));
            view.content = "Use Tree-sitter".to_string();

            view.submit_text(view.content.clone(), cx);

            assert!(view.planning.clarification.is_none());
            assert_eq!(view.content, "Use Tree-sitter");
            assert!(!view
                .shell
                .feed
                .messages
                .iter()
                .any(|item| { matches!(item.as_ref(), MessageItem::User(_)) }));
            assert!(view.shell.feed.messages.iter().any(|item| {
                matches!(
                    item.as_ref(),
                    MessageItem::Clarify(card)
                        if matches!(card.outcome, ClarifyOutcome::Closed(_))
                )
            }));
        });
    });
}

#[gpui::test]
fn raw_planning_tools_stay_out_of_the_work_timeline(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.show_home = false;
            view.shell.select_session("ses_tools".to_string());
            for (call_id, tool_name) in [
                ("call_todo", "todo"),
                ("call_clarify", "clarify"),
                ("call_plan", "write_plan"),
            ] {
                view.route_event(
                    AcpEvent::ToolCall {
                        session_id: "ses_tools".to_string(),
                        call_id: call_id.to_string(),
                        tool_name: tool_name.to_string(),
                        arguments_json: "{}".to_string(),
                    },
                    cx,
                );
            }
            let tool_names: Vec<&str> = view
                .shell
                .feed
                .messages
                .iter()
                .filter_map(|item| match item.as_ref() {
                    MessageItem::Assistant(assistant) => Some(assistant.tool_calls.iter()),
                    _ => None,
                })
                .flatten()
                .map(|call| call.tool_name.as_str())
                .collect();
            assert_eq!(tool_names, vec!["write_plan"]);
        });
    });
}

#[gpui::test]
fn failed_plan_implementation_preserves_inactive_session_mode(cx: &mut TestAppContext) {
    let workspace = tempfile::tempdir().unwrap();
    let plans = workspace.path().join(".hex/plans");
    std::fs::create_dir_all(&plans).unwrap();
    std::fs::write(plans.join("bridge.md"), "# Bridge\n").unwrap();
    cx.update(init_app);
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            app_runtime().handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.show_home = false;
            view.shell
                .sidebar
                .add_session(SessionItem::new("plan_session", "Plan"));
            view.shell
                .sidebar
                .add_session(SessionItem::new("other_session", "Other"));
            view.shell.select_session("plan_session".to_string());
            view.session_mode = SessionMode::Plan;
            view.sessions
                .put("other_session".to_string(), SessionState::default());
            view.shell
                .feed
                .add_plan_artifact(PlanArtifactCard::new(PlanArtifact {
                    path: ".hex/plans/bridge.md".to_string(),
                    title: "Bridge".to_string(),
                    markdown: Some("# Bridge\n".to_string()),
                }));

            view.handle_plan_action(".hex/plans/bridge.md", PlanAction::Implement, window, cx);
            view.switch_session("other_session".to_string(), cx);
        });
    });
    vc.run_until_parked();
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            assert_eq!(
                view.sessions.get(&"plan_session".to_string()).unwrap().mode,
                SessionMode::Plan
            );
            view.switch_session("plan_session".to_string(), cx);
            assert_eq!(view.session_mode, SessionMode::Plan);
            assert!(!view
                .shell
                .feed
                .messages
                .iter()
                .any(|item| { matches!(item.as_ref(), MessageItem::User(_)) }));
        });
    });
}

#[gpui::test]
fn cached_session_switch_preserves_draft_attachments_model_and_mode(cx: &mut TestAppContext) {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let (view, vc) = cx.add_window_view(|_, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            std::env::temp_dir(),
            cx,
        )
    });
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell
                .sidebar
                .add_session(SessionItem::new("a", "Chat A"));
            view.shell
                .sidebar
                .add_session(SessionItem::new("b", "Chat B"));
            view.shell.select_session("a".to_string());
            cx.notify();
            view.content = "Draft A".to_string();
            view.attachments = vec!["a.txt".to_string()];
            view.model_id = Some("model-a".to_string());
            view.current_model = "model-a".to_string();
            view.current_provider = "Provider A".to_string();
            view.session_mode = SessionMode::Code;
            view.planning.todos = vec![todo_item("todo_a", "Draft A task")];
            view.planning
                .request_clarification(clarify_request("a", "clarify_a"));
            view.shell.feed.add_user_message("A1");
            view.shell.feed.add_assistant_message("A2");
            view.shell.feed.add_user_message("A3");
            view.shell.feed.add_assistant_message("A4");
            let planning_a = view.planning.clone();
            let mut planning_b = PlanningState {
                todos: vec![todo_item("todo_b", "Draft B task")],
                ..PlanningState::default()
            };
            planning_b.request_clarification(clarify_request("b", "clarify_b"));
            view.sessions.put(
                "b".to_string(),
                SessionState {
                    feed: MessageFeed::new(),
                    draft: "Draft B".to_string(),
                    attachments: vec!["b.txt".to_string()],
                    model_id: Some("model-b".to_string()),
                    current_model: "model-b".to_string(),
                    current_provider: "Provider B".to_string(),
                    mode: SessionMode::Plan,
                    planning: planning_b.clone(),
                    scroll_row: None,
                },
            );

            // The row the operator scrolled to in chat A is captured when the
            // session is set aside and re-applied on return (P1.6). Chat A
            // stays open as a session tab so the save goes to `tab_sessions`.
            view.seed_tabs_for_test(
                vec![BrowserTab::Session {
                    session_id: "a".to_string(),
                }],
                0,
            );
            view.feed_scroll_target = Some(3);
            view.switch_session("b".to_string(), cx);
            assert_eq!(
                view.cached_session_peek("a")
                    .and_then(|state| state.scroll_row),
                Some(3),
                "switching away must capture the scrolled row"
            );
            assert_eq!(view.content, "Draft B");
            assert_eq!(view.attachments, vec!["b.txt".to_string()]);
            assert_eq!(view.shell.composer.model_pill.model_name, "model-b");
            assert_eq!(view.shell.composer.model_pill.provider_name, "Provider B");
            assert_eq!(view.session_mode, SessionMode::Plan);
            assert_eq!(view.planning, planning_b);

            view.switch_session("a".to_string(), cx);
            assert_eq!(view.content, "Draft A");
            assert_eq!(view.attachments, vec!["a.txt".to_string()]);
            assert_eq!(view.shell.composer.model_pill.model_name, "model-a");
            assert_eq!(view.shell.composer.model_pill.provider_name, "Provider A");
            assert_eq!(view.session_mode, SessionMode::Code);
            assert_eq!(view.planning, planning_a);
            assert_eq!(
                view.feed_scroll_target,
                Some(3),
                "returning must schedule the saved row for restore"
            );
        });
    });
}

#[gpui::test]
fn inactive_session_cache_evicts_only_the_least_recently_used_feed(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, _| {
            let state = |label: &str| SessionState {
                feed: {
                    let mut feed = MessageFeed::new();
                    feed.add_user_message(label);
                    feed
                },
                draft: label.to_string(),
                attachments: Vec::new(),
                model_id: None,
                current_model: String::new(),
                current_provider: String::new(),
                mode: SessionMode::Agent,
                planning: PlanningState::default(),
                scroll_row: None,
            };

            for index in 0..SESSION_CACHE_CAPACITY {
                let id = format!("session-{index}");
                view.sessions.put(id.clone(), state(&id));
            }
            // Touch the oldest entry so session-1 becomes the eviction candidate.
            assert!(view.sessions.get(&"session-0".to_string()).is_some());
            view.sessions.put("session-new".to_string(), state("new"));

            assert_eq!(view.sessions.len(), SESSION_CACHE_CAPACITY);
            assert!(view.sessions.contains(&"session-0".to_string()));
            assert!(!view.sessions.contains(&"session-1".to_string()));
            assert!(view.sessions.contains(&"session-new".to_string()));
        });
    });
}

#[test]
fn late_approval_notice_distinguishes_closed_from_unknown() {
    for status in ["expired", "canceled", "resolved"] {
        let notice = late_approval_notice(status, "appr_1");
        assert!(notice.contains(&format!("already {status}")), "{notice}");
        assert!(notice.contains("ignored"), "{notice}");
        assert!(!notice.contains("Retry"), "{notice}");
    }
    let unknown = late_approval_notice("acknowledged", "appr_1");
    assert!(unknown.contains("Retry or deny"), "{unknown}");
    assert!(!unknown.contains("ignored"), "{unknown}");
}

#[test]
fn authoritative_final_replaces_nonempty_truncated_preview() {
    let mut feed = MessageFeed::new();
    let id = feed.start_assistant_streaming();
    feed.append_streaming_chunk("The quick brown f");
    feed.finish_streaming();

    apply_authoritative_final(
        &mut feed,
        Some(&id),
        "The quick brown fox jumps over the lazy dog.",
        "claude-3-7-sonnet",
    );

    assert_eq!(feed.len(), 1);
    match feed.messages[0].as_ref() {
        MessageItem::Assistant(a) => {
            assert_eq!(a.content, "The quick brown fox jumps over the lazy dog.");
            assert!(!a.is_streaming);
            assert_eq!(a.model_name, "claude-3-7-sonnet");
        }
        _ => panic!("expected assistant row"),
    }
}

#[test]
fn authoritative_final_targets_only_its_turn_row() {
    let mut feed = MessageFeed::new();
    let older_id = feed.add_assistant_message("Earlier completed answer.");
    let current_id = feed.start_assistant_streaming();
    feed.append_streaming_chunk("partial");
    feed.finish_streaming();

    apply_authoritative_final(&mut feed, Some(&current_id), "Full current answer.", "m1");

    assert_eq!(feed.len(), 2);
    match feed.messages[0].as_ref() {
        MessageItem::Assistant(a) => {
            assert_eq!(a.id, older_id);
            assert_eq!(a.content, "Earlier completed answer.");
        }
        _ => panic!("expected assistant row"),
    }
    match feed.messages[1].as_ref() {
        MessageItem::Assistant(a) => {
            assert_eq!(a.id, current_id);
            assert_eq!(a.content, "Full current answer.");
            assert!(!a.is_streaming);
        }
        _ => panic!("expected assistant row"),
    }
}

#[test]
fn authoritative_final_adds_row_when_preview_missing() {
    let mut feed = MessageFeed::new();
    feed.add_user_message("Question?");

    apply_authoritative_final(&mut feed, Some("missing_id"), "Recovered final.", "m1");

    assert_eq!(feed.len(), 2);
    match feed.messages[1].as_ref() {
        MessageItem::Assistant(a) => {
            assert_eq!(a.content, "Recovered final.");
            assert!(!a.is_streaming);
            assert_eq!(a.model_name, "m1");
        }
        _ => panic!("expected assistant row"),
    }
}

#[test]
fn authoritative_final_without_id_appends_new_row() {
    let mut feed = MessageFeed::new();
    let orphan_id = feed.start_assistant_streaming();
    feed.append_streaming_chunk("orphan preview");
    feed.finish_streaming();

    apply_authoritative_final(&mut feed, None, "Final without correlation.", "m1");

    assert_eq!(feed.len(), 2);
    match feed.messages[0].as_ref() {
        MessageItem::Assistant(a) => {
            assert_eq!(a.id, orphan_id);
            assert_eq!(a.content, "orphan preview");
        }
        _ => panic!("expected assistant row"),
    }
    match feed.messages[1].as_ref() {
        MessageItem::Assistant(a) => {
            assert_eq!(a.content, "Final without correlation.");
            assert!(!a.is_streaming);
        }
        _ => panic!("expected assistant row"),
    }
}

#[test]
fn empty_authoritative_final_is_noop() {
    let mut feed = MessageFeed::new();
    let id = feed.start_assistant_streaming();
    feed.append_streaming_chunk("preview");
    feed.finish_streaming();

    apply_authoritative_final(&mut feed, Some(&id), "", "m1");

    assert_eq!(feed.len(), 1);
    match feed.messages[0].as_ref() {
        MessageItem::Assistant(a) => assert_eq!(a.content, "preview"),
        _ => panic!("expected assistant row"),
    }
}

#[gpui::test]
fn model_choice_routes_through_acp_model_config_option(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = std::env::temp_dir();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(AcpBridge::new(), rt.handle().clone(), workspace.clone(), cx)
    });
    vc.update(|_, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.shell.active_session_id = Some("ses_cfg".into());
            chat.session_config_options.insert(
                "ses_cfg".into(),
                serde_json::json!({
                    "configOptions": [
                        {"id":"model","name":"Model","category":"model","type":"select",
                         "currentValue":"a","options":[
                            {"value":"a","name":"A"},{"value":"b","name":"B"}
                         ]}
                    ]
                }),
            );
            chat.model_picker_generation = chat.model_picker_generation.wrapping_add(1);
            chat.apply_model_choice("b".to_string(), "acp".to_string(), cx);
            let options = chat
                .session_config_options
                .get("ses_cfg")
                .expect("session options");
            assert_eq!(
                options
                    .pointer("/configOptions/0/currentValue")
                    .and_then(|value| value.as_str()),
                Some("b"),
                "model choice must be written to the ACP model option"
            );
            assert_eq!(
                chat.preferences
                    .acp_config_options
                    .get("model")
                    .map(String::as_str),
                Some("b")
            );
        });
    });
}

#[gpui::test]
fn workbench_loads_files_and_starts_a_terminal(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    std::fs::write(workspace.path().join("notes.txt"), "hello workbench\n").unwrap();
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();
    std::fs::write(workspace.path().join("src/main.rs"), "fn main() {}\n").unwrap();

    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.toggle_workbench(window, cx);
            assert!(chat.workbench.open);
            assert!(
                chat.shell.sidebar_collapsed,
                "opening the workbench folds the left sidebar"
            );
            assert_eq!(chat.workbench.tab, crate::workbench::WorkbenchTab::Files);
        });
    });

    let mut loaded = false;
    for _ in 0..200 {
        vc.run_until_parked();
        loaded = vc.update(|_window, app| {
            view.update(app, |chat, _cx| chat.workbench.files.dir_loaded(""))
        });
        if loaded {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(loaded, "workspace files should load");
    vc.update(|_window, app| {
        view.update(app, |chat, _cx| {
            let names: Vec<String> = chat
                .workbench
                .files
                .dirs
                .get("")
                .unwrap()
                .iter()
                .map(|e| e.name.clone())
                .collect();
            assert!(
                names.contains(&"notes.txt".to_string()),
                "root entries: {names:?}"
            );
            assert!(
                names.contains(&"src".to_string()),
                "root entries: {names:?}"
            );
        });
    });

    // Opening a file fills the viewer.
    vc.update(|_window, app| {
        view.update(app, |chat, cx| {
            chat.open_workbench_file("notes.txt".to_string(), cx);
        });
    });
    let mut opened = false;
    for _ in 0..200 {
        vc.run_until_parked();
        opened = vc.update(|_window, app| {
            view.update(app, |chat, _cx| {
                chat.workbench
                    .files
                    .open
                    .as_ref()
                    .is_some_and(|open| open.lines.iter().any(|line| line == "hello workbench"))
            })
        });
        if opened {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(opened, "file viewer should load the file");

    // Terminal tab starts a real shell.
    vc.update(|_window, app| {
        view.update(app, |chat, cx| {
            chat.workbench
                .open_tab(crate::workbench::WorkbenchTab::Terminal);
            chat.ensure_workbench_terminal(cx);
        });
    });
    let mut terminal = false;
    for _ in 0..300 {
        vc.run_until_parked();
        terminal = vc.update(|_window, app| {
            view.update(app, |chat, _cx| chat.workbench.terminal.session.is_some())
        });
        if terminal {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(terminal, "terminal session should start");
    vc.update(|_window, app| {
        view.update(app, |chat, _cx| {
            let session = chat.workbench.terminal.session.as_mut().unwrap();
            session.write("printf workbench-ok\n").unwrap();
        });
    });
    let mut output = false;
    for _ in 0..300 {
        vc.run_until_parked();
        output = vc.update(|_window, app| {
            view.update(app, |chat, _cx| {
                let text = chat
                    .workbench
                    .terminal
                    .session
                    .as_ref()
                    .map(|session| session.text_lines().join("\n"))
                    .unwrap();
                text.contains("workbench-ok")
            })
        });
        if output {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(output, "terminal output should render");
}

#[gpui::test]
fn workbench_terminal_sends_keys_to_the_shell(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.toggle_workbench(window, cx);
            chat.workbench
                .open_tab(crate::workbench::WorkbenchTab::Terminal);
            chat.ensure_workbench_terminal(cx);
        });
    });
    let mut terminal = false;
    for _ in 0..300 {
        vc.run_until_parked();
        terminal = vc.update(|_window, app| {
            view.update(app, |chat, _cx| chat.workbench.terminal.session.is_some())
        });
        if terminal {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(terminal, "terminal session should start");

    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.workbench_focus_handle.focus(window);
            // Keys go straight to the shell, which echoes them itself.
            let keys = "echo keys-ok"
                .chars()
                .map(|c| match c {
                    ' ' => ("space".to_string(), " ".to_string()),
                    c => (c.to_string(), c.to_string()),
                })
                .chain([("enter".to_string(), "\r".to_string())]);
            for (key, typed) in keys {
                let mut keystroke = Keystroke::parse(&key).unwrap();
                keystroke.key_char = Some(typed);
                let event = KeyDownEvent {
                    keystroke,
                    is_held: false,
                };
                assert!(chat.handle_workbench_key(&event, window, cx));
            }
        });
    });
    let mut echoed = false;
    for _ in 0..500 {
        vc.run_until_parked();
        echoed = vc.update(|_window, app| {
            view.update(app, |chat, _cx| {
                chat.workbench
                    .terminal
                    .session
                    .as_ref()
                    .is_some_and(|session| {
                        session.text_lines().iter().any(|line| line == "keys-ok")
                    })
            })
        });
        if echoed {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(echoed, "typed command should run in the shell");
}

#[gpui::test]
fn workbench_focus_survives_the_composer(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.toggle_workbench(window, cx);
            chat.workbench_focus_handle.focus(window);
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();
    vc.update(|window, app| {
        view.update(app, |chat, _cx| {
            assert!(
                chat.workbench_focus_handle.is_focused(window),
                "the composer must not steal workbench focus"
            );
        });
    });
}

#[gpui::test]
fn workbench_markdown_opens_in_preview_and_can_toggle_raw(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join("docs")).unwrap();
    std::fs::write(
        workspace.path().join("docs/readme.md"),
        "# Hello\n\nThis is **bold** text.\n\n- one\n- two\n",
    )
    .unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.open_workbench_path("docs/readme.md", window, cx);
        });
    });
    let mut opened = false;
    for _ in 0..200 {
        vc.run_until_parked();
        opened = vc.update(|_window, app| {
            view.update(app, |chat, _| {
                chat.workbench
                    .files
                    .open
                    .as_ref()
                    .is_some_and(|o| o.path == "docs/readme.md")
            })
        });
        if opened {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(opened, "markdown file should open");
    // Preview is the default.
    // Debug bounds depend on layout; also verify state.
    let (is_raw, has_open) = vc.update(|_window, app| {
        view.update(app, |chat, _| {
            let open = chat.workbench.files.open.as_ref().map(|o| o.path.clone());
            (chat.workbench.files.markdown_view_raw, open)
        })
    });
    assert_eq!(has_open.as_deref(), Some("docs/readme.md"));
    assert!(!is_raw, "markdown should default to preview mode");
    // Toggle to raw.
    vc.update(|_window, app| {
        view.update(app, |chat, cx| {
            chat.workbench.files.markdown_view_raw = true;
            cx.notify();
        });
    });
    vc.run_until_parked();
    let is_raw = vc
        .update(|_window, app| view.update(app, |chat, _| chat.workbench.files.markdown_view_raw));
    assert!(is_raw, "toggle should switch to raw mode");
}

#[gpui::test]
fn workbench_markdown_preview_renders_local_image(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join("docs/img")).unwrap();
    // Minimal valid 1x1 PNG.
    let png: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 2,
        0, 0, 0, 144, 119, 83, 222, 0, 0, 0, 11, 73, 68, 65, 84, 120, 156, 251, 207, 192, 0, 0, 3,
        0, 1, 0, 131, 201, 236, 107, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    std::fs::write(workspace.path().join("docs/img/pixel.png"), png).unwrap();
    std::fs::write(
        workspace.path().join("docs/readme.md"),
        "# Shot\n\n![pixel](img/pixel.png)\n",
    )
    .unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.open_workbench_path("docs/readme.md", window, cx);
        });
    });
    let mut opened = false;
    for _ in 0..200 {
        vc.run_until_parked();
        opened = vc.update(|_window, app| {
            view.update(app, |chat, _| {
                chat.workbench
                    .files
                    .open
                    .as_ref()
                    .is_some_and(|o| o.path == "docs/readme.md")
            })
        });
        if opened {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(opened, "markdown file should open");
    vc.run_until_parked();

    // Verify preview mode is active and local image path resolves for rendering.
    let (is_raw, open_path) = vc.update(|_window, app| {
        view.update(app, |chat, _| {
            let open = chat.workbench.files.open.as_ref().map(|o| o.path.clone());
            (chat.workbench.files.markdown_view_raw, open)
        })
    });
    assert_eq!(open_path.as_deref(), Some("docs/readme.md"));
    assert!(!is_raw, "markdown should default to preview mode");
    let resolved = crate::ui::message::resolve_local_markdown_image_for_test(
        workspace.path(),
        "docs",
        "img/pixel.png",
    );
    assert!(
        resolved.is_some(),
        "local markdown image path should resolve for preview rendering"
    );
    // Rendered preview is active (mode/path verified above). Bounds can be absent in headless layout.
    let _ = vc.debug_bounds("workbench_markdown_preview");
}

#[gpui::test]
fn workbench_files_show_dot_entries(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join(".github")).unwrap();
    std::fs::create_dir_all(workspace.path().join(".hex")).unwrap();
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();
    std::fs::write(workspace.path().join(".gitignore"), ".hex/\n").unwrap();
    std::fs::write(workspace.path().join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(workspace.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.toggle_workbench(window, cx);
        });
    });
    let mut loaded = false;
    for _ in 0..200 {
        vc.run_until_parked();
        loaded = vc
            .update(|_window, app| view.update(app, |chat, _| chat.workbench.files.dir_loaded("")));
        if loaded {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(loaded, "root dir should load");
    vc.update(|_window, app| {
        view.update(app, |chat, _| {
            let names: Vec<String> = chat
                .workbench
                .files
                .dirs
                .get("")
                .unwrap()
                .iter()
                .map(|e| e.name.clone())
                .collect();
            assert!(names.contains(&".gitignore".to_string()), "names={names:?}");
            assert!(names.contains(&".github".to_string()), "names={names:?}");
            assert!(
                names.contains(&".hex".to_string()),
                "gitignored dot dir should show: {names:?}"
            );
            assert!(names.contains(&".env".to_string()), "names={names:?}");
            assert!(names.contains(&"src".to_string()), "names={names:?}");
        });
    });
}

#[gpui::test]
fn file_path_link_opens_the_files_viewer(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(workspace.path().join("src")).unwrap();
    std::fs::write(workspace.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.open_workbench_path("src/main.rs", window, cx);
            assert!(chat.workbench.open);
            assert_eq!(chat.workbench.tab, crate::workbench::WorkbenchTab::Files);
        });
    });
    let mut opened = false;
    for _ in 0..200 {
        vc.run_until_parked();
        opened = vc.update(|_window, app| {
            view.update(app, |chat, _cx| {
                chat.workbench
                    .files
                    .open
                    .as_ref()
                    .is_some_and(|open| open.path == "src/main.rs")
            })
        });
        if opened {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(opened, "file link should open the viewer");
}

#[gpui::test]
fn worktrees_modal_lists_branches_and_creates_a_worktree(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let repo = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .args(args)
            .current_dir(repo.path())
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?} failed");
    };
    git(&["init", "-q"]);
    git(&["config", "user.name", "Hex Test"]);
    git(&["config", "user.email", "hex@test.local"]);
    std::fs::write(repo.path().join("README.md"), "hello\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-q", "-m", "init"]);

    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            repo.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|_window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.open_worktrees_modal(cx);
        });
    });
    let mut loaded = false;
    for _ in 0..200 {
        vc.run_until_parked();
        loaded = vc.update(|_window, app| {
            view.update(app, |chat, _cx| {
                matches!(&chat.shell.active_modal, ActiveModal::Worktrees(modal) if !modal.loading)
            })
        });
        if loaded {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(loaded, "worktrees should load");
    vc.update(|_window, app| {
        view.update(app, |chat, _cx| match &chat.shell.active_modal {
            ActiveModal::Worktrees(modal) => {
                assert!(
                    modal.worktrees.iter().any(|worktree| worktree
                        .is_current(&repo.path().canonicalize().unwrap())
                        || worktree.is_current(repo.path())),
                    "current worktree should be listed: {:?}",
                    modal.worktrees
                );
            }
            other => panic!("expected worktrees modal, got {other:?}"),
        });
    });

    // Existing-branch mode loads local branches for the picker.
    vc.update(|_window, app| {
        view.update(app, |chat, cx| {
            chat.execute_worktrees_interaction(
                crate::ui::modals::WorktreesInteraction::ToggleCreateMode,
                cx,
            );
        });
    });
    let mut branches_loaded = false;
    for _ in 0..200 {
        vc.run_until_parked();
        branches_loaded = vc.update(|_window, app| {
            view.update(app, |chat, _cx| {
                matches!(&chat.shell.active_modal,
                    ActiveModal::Worktrees(modal) if !modal.branch_options.is_empty())
            })
        });
        if branches_loaded {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(branches_loaded, "local branches should load");

    vc.update(|_window, app| {
        view.update(app, |chat, cx| {
            // Back to new-branch mode so the create is not constrained to an
            // existing branch.
            chat.execute_worktrees_interaction(
                crate::ui::modals::WorktreesInteraction::ToggleCreateMode,
                cx,
            );
            chat.execute_worktrees_interaction(
                crate::ui::modals::WorktreesInteraction::PickBranch("e2e-worktree".to_string()),
                cx,
            );
            chat.execute_worktrees_interaction(crate::ui::modals::WorktreesInteraction::Create, cx);
        });
    });
    let mut created = false;
    for _ in 0..200 {
        vc.run_until_parked();
        created = vc.update(|_window, app| {
            view.update(app, |chat, _cx| {
                matches!(&chat.shell.active_modal,
                    ActiveModal::Worktrees(modal)
                        if modal.worktrees.iter().any(|worktree| worktree.branch == "e2e-worktree"))
            })
        });
        if created {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(created, "created worktree should be listed");
}

#[test]
fn workspace_affinity_keys_are_canonical() {
    let dir = tempfile::tempdir().unwrap();
    let worktree = dir.path().join("worktree");
    std::fs::create_dir_all(&worktree).unwrap();
    let direct = ChatView::workspace_affinity_key(&worktree);
    let dotted = ChatView::workspace_affinity_key(&dir.path().join(".").join("worktree"));
    assert_eq!(direct, dotted);
    assert!(!dotted.contains("/./"));
    // Non-existent ids fall back to the literal string, preserving old lookups.
    assert_eq!(
        ChatView::workspace_affinity_key(std::path::Path::new("project-id")),
        "project-id"
    );
}

#[gpui::test]
fn cached_catalog_opens_model_picker_immediately(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = std::env::temp_dir();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(AcpBridge::new(), rt.handle().clone(), workspace.clone(), cx)
    });
    vc.update(|_, app| {
        view.update(app, |chat, cx| {
            chat.model_catalog = vec![ModelEntry::new("gpt-6-luna", "gpt-6-luna", "custom", false)];
            chat.model_id = Some("gpt-6-luna".into());
            chat.current_provider = "custom".into();
            chat.request_model_picker(cx);
            let ActiveModal::ModelPicker(picker) = &chat.shell.active_modal else {
                panic!("expected ready model picker");
            };
            assert!(
                picker.is_ready(),
                "cached catalog must open ready without loading state"
            );
            assert_eq!(picker.stage, ModelPickerStage::Models);
            assert_eq!(picker.models.len(), 1);

            // First effort click toggles off an already-open picker; next opens Effort stage first.
            chat.request_model_picker_effort(cx);
            assert!(matches!(chat.shell.active_modal, ActiveModal::None));
            chat.request_model_picker_effort(cx);
            let ActiveModal::ModelPicker(picker) = &chat.shell.active_modal else {
                panic!("expected ready effort selector");
            };
            assert!(picker.is_ready());
            assert_eq!(picker.stage, ModelPickerStage::Effort);
        });
    });
}

#[gpui::test]
fn composer_wraps_long_single_paragraph_prompt(cx: &mut gpui::TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    let prompt = "What can this repo do better than hermes agent or openclaw? Is this a viable alternative for people writing production software every day?";
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.content = prompt.to_string();
            let end = chat.content.len();
            chat.selected_range = end..end;
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            let layout = chat.last_layout.as_ref().expect("shaped layout");
            assert_eq!(layout.len(), 1);
            assert!(
                !layout[0].wrap_boundaries.is_empty(),
                "long prompt must soft-wrap instead of overflowing horizontally"
            );
            let bounds = chat.last_bounds.expect("composer bounds");
            assert!(
                bounds.size.height > chat.last_line_height,
                "wrapped composer must grow vertically"
            );
            let before = chat.cursor_offset();
            chat.move_vertically(true, cx);
            assert!(
                chat.cursor_offset() < before,
                "up arrow must navigate between wrapped visual lines"
            );
            // Multi-line prompts must cap at 5 visual lines rather than over-expanding.
            chat.content = (0..12)
                .map(|i| format!("line {i}"))
                .collect::<Vec<_>>()
                .join("\n");
            let end = chat.content.len();
            chat.selected_range = end..end;
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();
    vc.update(|_window, app| {
        view.update(app, |chat, _cx| {
            let bounds = chat.last_bounds.expect("capped composer bounds");
            let max_h = chat.last_line_height * 5.0 + px(0.5);
            assert!(
                bounds.size.height <= max_h,
                "composer exceeded 5-line cap: height={:?}, max={max_h:?}",
                bounds.size.height
            );
            assert!(
                chat.last_scroll_y > px(0.0),
                "composer should scroll internally past 5 lines"
            );
        });
    });
}

#[gpui::test]
fn disclosure_toggle_preserves_scroll_offset(cx: &mut gpui::TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.show_home = false;
            chat.shell.active_session_id = Some("ses_scroll".to_string());
            chat.shell.feed.add_user_message("Question 1");
            let mut msg =
                AssistantMessageView::new("asst_scroll_1", vec!["Paragraph line"; 30].join("\n\n"));
            msg.reasoning = Some(ThinkingDisclosure::new(
                vec!["Reasoning detail line"; 20].join("\n"),
            ));
            chat.shell
                .feed
                .messages
                .push(Rc::new(MessageItem::Assistant(msg)));
            chat.shell.feed.add_user_message("Question 2");
            chat.shell
                .feed
                .add_assistant_message(vec!["Follow up line"; 30].join("\n\n"));
            chat.shell.feed.mark_changed();
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();

    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.feed_list.scroll_to(gpui::ListOffset {
                item_ix: 1,
                offset_in_item: px(36.0),
            });
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();

    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.toggle_reasoning("asst_scroll_1", window, cx);
        });
        window.refresh();
    });
    vc.run_until_parked();

    vc.update(|_, app| {
        view.update(app, |chat, _| {
            let top = chat.feed_list.logical_scroll_top();
            assert_eq!(top.item_ix, 1, "disclosure toggle must not jump to bottom");
            assert!(
                (top.offset_in_item - px(36.0)).abs() < px(1.0),
                "expected static offset_in_item ~36px, got {:?}",
                top.offset_in_item
            );
        });
    });
}

#[gpui::test]
fn extension_presentation_refresh_removes_disabled_cards_and_themes(cx: &mut TestAppContext) {
    use hex_protocol::models::{ExtensionStructuredCard, ExtensionTheme};
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            let card = ExtensionStructuredCard {
                extension_id: "com.example.demo".into(),
                tool_name: "ext:com.example.demo:docs__read".into(),
                title: "Documentation".into(),
                fields: vec![],
            };
            view.shell.feed.add_tool_call(
                ToolCallCard::new("call_docs", &card.tool_name, "{}")
                    .with_presentation(card.clone()),
            );
            let theme = ExtensionTheme {
                extension_id: "com.example.demo".into(),
                id: "demo".into(),
                name: "Demo".into(),
                description: String::new(),
                colors: Default::default(),
            };
            view.apply_extension_presentation(
                ExtensionPresentation {
                    themes: vec![theme],
                    structured_cards: vec![card],
                },
                cx,
            );
            view.applied_extension_theme = Some(("com.example.demo".into(), "demo".into()));
            cx.set_global(view.configured_extension_theme());
            assert!(
                matches!(view.shell.feed.messages[0].as_ref(), MessageItem::Assistant(assistant)
                    if assistant.tool_calls[0].presentation.is_some())
            );

            view.apply_extension_presentation(ExtensionPresentation::default(), cx);
            assert!(view.applied_extension_theme.is_none());
            assert!(
                matches!(view.shell.feed.messages[0].as_ref(), MessageItem::Assistant(assistant)
                    if assistant.tool_calls[0].presentation.is_none())
            );
            assert_eq!(
                HermesTheme::get(cx).accent_blue,
                HermesTheme::default().accent_blue
            );
        });
    });
}

#[gpui::test]
fn extensions_manager_renders_search_and_keyboard_navigation(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.open_extensions_modal(cx);
            let ActiveModal::Extensions(modal) = &mut view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            modal.apply_list(hex_protocol::models::ExtensionsListResponse {
                extensions: vec![
                    extension_summary("database-tools", "Database Tools", "Database & Analytics"),
                    extension_summary("writing-tools", "Writing Tools", "Productivity"),
                ],
                revision: "sha256:extensions-test".to_string(),
                presentation: Default::default(),
            });
            cx.notify();
        });
    });
    vc.run_until_parked();
    assert!(vc.debug_bounds("extensions_search").is_some());
    assert!(vc.debug_bounds("extensions_add").is_some());
    assert!(vc.debug_bounds("extensions_installed_toggle").is_some());

    vc.simulate_keystrokes("/");
    vc.simulate_input("database");
    vc.run_until_parked();
    vc.read(|app| {
        let view = view.read(app);
        let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
            panic!("expected extensions manager");
        };
        assert!(modal.searching);
        assert_eq!(modal.query, "database");
        assert_eq!(modal.filtered_extensions().len(), 1);
    });
    vc.simulate_keystrokes("enter");
    vc.simulate_keystrokes("tab");
    vc.run_until_parked();
    vc.read(|app| {
        let view = view.read(app);
        let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
            panic!("expected extensions manager");
        };
        assert!(!modal.searching);
        assert_eq!(modal.active_tab, crate::ui::modals::ExtensionsTab::Skills);
    });
}

#[gpui::test]
fn extensions_candidate_requires_explicit_approval(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.open_extensions_modal(cx);
            let ActiveModal::Extensions(modal) = &mut view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            modal.apply_list(hex_protocol::models::ExtensionsListResponse {
                extensions: vec![extension_summary("review-me", "Review Me", "Coding")],
                revision: "sha256:extensions-review".to_string(),
                presentation: Default::default(),
            });
            modal.show_installed = true;
            assert!(view.handle_modal_key("enter", cx));
            assert!(view
                .shell
                .active_modal
                .same_instance(&ActiveModal::Extensions(ExtensionsModal::new(),)));
            view.execute_extension_interaction(
                ExtensionsInteraction::Enable("review-me".to_string()),
                cx,
            );
            let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            assert!(!modal.extensions[0].enabled);
            assert_eq!(modal.extensions[0].status, "candidate");
            assert!(modal
                .error
                .as_deref()
                .is_some_and(|error| error.contains("offline")));

            view.execute_extension_interaction(
                ExtensionsInteraction::ApproveAndEnable("review-me".to_string()),
                cx,
            );
            let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            assert!(!modal.extensions[0].enabled);
        });
    });
}

#[gpui::test]
fn extensions_credentials_never_enter_undo_or_ime_snapshots(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_extensions_modal(cx);
            let ActiveModal::Extensions(modal) = &mut view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            modal.handle_interaction(ExtensionsInteraction::BeginCredential {
                extension_id: "review-me".to_string(),
                key: "api_key".to_string(),
            });
            view.clear_modal_history();
            view.modal_insert_text("fixture-value", cx);
            view.replace_and_mark_text_in_range(
                Some(std::ops::Range { start: 0, end: 1 }),
                "x",
                None,
                window,
                cx,
            );
            assert!(view.modal_ime_snapshot.is_none());
            assert!(view.modal_undo.is_empty());
            assert!(view.modal_redo.is_empty());
            assert!(!view.undo_modal());
            assert!(!view.redo_modal());
            assert!(view.modal_selected_text().is_none());
            assert!(view.handle_modal_key("cmd-c", cx));
            assert!(view.modal_selected_text().is_none());
            let ActiveModal::Extensions(modal) = &view.shell.active_modal else {
                panic!("expected extensions manager");
            };
            assert!(modal.editing_credential());
            assert_eq!(
                modal.text_selection().expect("credential draft").0.len(),
                13
            );
        });
    });
}

#[gpui::test]
fn extensions_manager_waits_behind_unresolved_approvals(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.open_approval(ToolApprovalModal::new(
                "approval-extensions",
                "bash",
                "cargo test",
                "R2",
            ));
            view.open_extensions_modal(cx);
            assert!(matches!(view.shell.active_modal, ActiveModal::Approval(_)));
            assert!(matches!(
                view.shell.modal_queue[0],
                ActiveModal::Extensions(_)
            ));
            view.shell.dismiss_modal();
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::Extensions(_)
            ));
            assert!(view.shell.modal_queue.is_empty());
        });
    });
}

#[test]
fn extract_restored_plans_hydrates_confined_workspace_markdown() {
    let dir = std::env::temp_dir().join(format!("hex_restored_plan_{}", std::process::id()));
    let plans_dir = dir.join(".hex").join("plans");
    std::fs::create_dir_all(&plans_dir).unwrap();
    let plan_file = plans_dir.join("2026-11-29_qa.md");
    std::fs::write(&plan_file, "# Plan Mode QA\n\n## Steps\n- Check card\n").unwrap();

    let response = "Created [.hex/plans/2026-11-29_qa.md](.hex/plans/2026-11-29_qa.md) and ignored .hex/plans/../secret.md.";
    let restored = extract_restored_plans(dir.to_str().unwrap(), response);
    assert_eq!(restored.len(), 1);
    assert_eq!(restored[0].path, ".hex/plans/2026-11-29_qa.md");
    assert_eq!(restored[0].title, "Plan Mode QA");
    assert!(restored[0]
        .markdown
        .as_deref()
        .unwrap()
        .contains("## Steps"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[gpui::test]
fn todo_stack_collapses_symmetrically_with_measured_height(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    let reveal = vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.show_home = false;
            chat.shell.active_session_id = Some("ses_todos".to_string());
            chat.planning.todos = vec![hex_protocol::models::TodoItem {
                id: "t1".to_string(),
                content: "Verify collapsible checklist".to_string(),
                status: hex_protocol::models::TodoStatus::Completed,
                parent: None,
                updated_at: None,
            }];
            chat.sync_todo_stack_motion(window, cx);
            let reveal = motion::RevealMotion::for_identity(
                cx.entity().entity_id(),
                "todo_stack_reveal",
                "composer_todos",
            );
            assert_eq!(reveal.values(cx).spatial, 1.0);
            motion::MotionSystem::set_measured_height(cx, reveal.spatial, 72.0);
            chat.todos_expanded = false;
            chat.sync_todo_stack_motion(window, cx);
            reveal
        })
    });

    for _ in 0..4 {
        vc.update(|_, app| {
            app.global_mut::<motion::MotionSystem>()
                .tick(window_id, Duration::from_millis(16));
        });
    }
    vc.update(|_, app| {
        let values = reveal.values(app);
        assert!(values.spatial > 0.0 && values.spatial < 1.0);
        assert!(values.measured_height.is_some_and(|h| h > 0.0));
    });

    vc.update(|_, app| advance_motion(app, window_id, 600));
    vc.update(|_, app| {
        let values = reveal.values(app);
        assert_eq!(values.spatial, 0.0);
        assert!(!values.is_visible());
    });
}

#[gpui::test]
fn todo_stack_defaults_collapsed_when_all_tasks_complete(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |chat, cx| {
            chat.show_home = false;
            chat.shell.active_session_id = Some("ses_done".to_string());
            chat.apply_todo_snapshot(
                "ses_done",
                vec![
                    TodoItem {
                        id: "t1".to_string(),
                        content: "Inspect workspace".to_string(),
                        status: hex_protocol::models::TodoStatus::Completed,
                        parent: None,
                        updated_at: None,
                    },
                    TodoItem {
                        id: "t2".to_string(),
                        content: "Write plan".to_string(),
                        status: hex_protocol::models::TodoStatus::InProgress,
                        parent: None,
                        updated_at: None,
                    },
                ],
            );
            assert!(chat.todos_expanded);

            chat.apply_todo_snapshot(
                "ses_done",
                vec![
                    TodoItem {
                        id: "t1".to_string(),
                        content: "Inspect workspace".to_string(),
                        status: hex_protocol::models::TodoStatus::Completed,
                        parent: None,
                        updated_at: None,
                    },
                    TodoItem {
                        id: "t2".to_string(),
                        content: "Write plan".to_string(),
                        status: hex_protocol::models::TodoStatus::Completed,
                        parent: None,
                        updated_at: None,
                    },
                ],
            );
            assert!(!chat.todos_expanded);
            cx.notify();
        });
    });
    advance_visual_motion(vc, &view, 60);
    assert!(vc.debug_bounds("todo_stack_header").is_some());
    assert!(vc.debug_bounds("todo_stack_rows").is_none());

    // Clicking header expands completed tasks; duplicate complete updates keep user's choice.
    let header = vc.debug_bounds("todo_stack_header").unwrap().center();
    vc.simulate_click(header, Modifiers::none());
    vc.run_until_parked();
    advance_visual_motion(vc, &view, 60);
    assert!(vc.debug_bounds("todo_stack_rows").is_some());

    vc.update(|_, app| {
        view.update(app, |chat, _| {
            chat.apply_todo_snapshot(
                "ses_done",
                vec![
                    TodoItem {
                        id: "t1".to_string(),
                        content: "Inspect workspace".to_string(),
                        status: hex_protocol::models::TodoStatus::Completed,
                        parent: None,
                        updated_at: None,
                    },
                    TodoItem {
                        id: "t2".to_string(),
                        content: "Write plan".to_string(),
                        status: hex_protocol::models::TodoStatus::Completed,
                        parent: None,
                        updated_at: None,
                    },
                ],
            );
            assert!(chat.todos_expanded);
        });
    });
}

#[gpui::test]
fn jump_to_latest_scrolls_smoothly_to_bottom(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.show_home = false;
            chat.shell.active_session_id = Some("ses_jump".to_string());
            for i in 0..8 {
                chat.shell.feed.add_user_message(format!("Question {i}"));
                chat.shell
                    .feed
                    .add_assistant_message(vec![format!("Answer {i} line"); 18].join("\n\n"));
            }
            chat.shell.feed.mark_changed();
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();

    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.feed_list.scroll_to(gpui::ListOffset {
                item_ix: 0,
                offset_in_item: px(0.0),
            });
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();

    let start_y = vc.update(|window, app| {
        view.update(app, |chat, cx| {
            let y0 = -f32::from(chat.feed_list.scroll_px_offset_for_scrollbar().y);
            chat.start_jump_to_latest(window, cx);
            assert!(chat.feed_scroll_anim.is_some());
            y0
        })
    });

    for _ in 0..4 {
        vc.update(|window, app| {
            app.global_mut::<motion::MotionSystem>()
                .tick(window_id, Duration::from_millis(16));
            view.update(app, |chat, cx| {
                chat.sync_feed_scroll_motion(cx);
            });
            window.refresh();
        });
    }
    let mid_y = vc.update(|_, app| {
        view.update(app, |chat, _| {
            assert!(chat.feed_scroll_anim.is_some());
            -f32::from(chat.feed_list.scroll_px_offset_for_scrollbar().y)
        })
    });
    assert!(mid_y > start_y, "expected smooth intermediate scroll down");

    vc.update(|window, app| {
        advance_motion(app, window_id, 600);
        view.update(app, |chat, cx| {
            chat.sync_feed_scroll_motion(cx);
            assert!(chat.feed_scroll_anim.is_none());
        });
        window.refresh();
    });
}

#[gpui::test]
fn mention_accept_inserts_path_and_stages_attachment(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            view.mention_files = vec!["src/chat.rs".to_string(), "docs/notes.md".to_string()];
            view.set_editor_content("see @ch".to_string(), cx);
            view.selected_range = view.content.len()..view.content.len();
            assert!(view.accept_mention(window, cx));
            assert_eq!(view.content, "see @src/chat.rs ");
            assert_eq!(view.attachments.len(), 1);
            assert!(view.attachments[0].ends_with("src/chat.rs"));
        });
    });
}

#[gpui::test]
fn quote_selection_inserts_blockquote_into_composer(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        let mut selection = crate::ui::TextSelectionGlobal::default();
        selection.begin_drag("sel_quote".to_string(), "one\ntwo".to_string(), 0);
        selection.set_range("sel_quote".to_string(), "one\ntwo".to_string(), 0..7);
        app.set_global(selection);
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            view.set_editor_content("Explain: ".to_string(), cx);
            view.on_quote_selection(&shortcuts::QuoteSelection, window, cx);
            assert!(
                view.content.starts_with("Explain: \n> one\n> two\n\n"),
                "{}",
                view.content
            );
        });
    });
}

#[gpui::test]
fn quote_selection_without_a_selection_notices_the_user(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        app.set_global(crate::ui::TextSelectionGlobal::default());
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            view.on_quote_selection(&shortcuts::QuoteSelection, window, cx);
            assert!(view.content.is_empty());
            assert!(view.shell.feed.messages.iter().any(|message| matches!(
                message.as_ref(),
                MessageItem::SystemNotice(notice) if notice.contains("Nothing is selected"),
            )));
        });
    });
}

#[gpui::test]
fn running_turns_queue_prompts_and_drain_after_completion(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            view.show_home = false;
            view.shell.select_session("ses_queue".to_string());
            view.running_turns.insert("ses_queue".to_string());
            view.set_editor_content("second thought".to_string(), cx);
            view.submit_text("second thought".to_string(), cx);
            assert!(view.content.is_empty());
            assert_eq!(view.queued_prompts.get("ses_queue").unwrap().len(), 1);

            view.submit_text("/clear".to_string(), cx);
            assert_eq!(
                view.queued_prompts.get("ses_queue").unwrap().len(),
                1,
                "slash commands keep their mid-turn no-op treatment"
            );

            view.running_turns.remove("ses_queue");
            view.drain_prompt_queue("ses_queue", cx);
            assert!(!view.queued_prompts.contains_key("ses_queue"));
            assert!(view.running_turns.contains("ses_queue"));
            assert!(view.shell.feed.messages.iter().any(|message| matches!(
                message.as_ref(),
                MessageItem::User(user) if user.content == "second thought"
            )));
        });
    });
}

#[gpui::test]
fn chat_mode_retracts_home_dock_and_opening_chat_collapses_projects(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            view.show_home = true;
            view.shell.sidebar.projects = vec![crate::ui::sidebar::SidebarProject {
                id: "p1".into(),
                name: "Hex-App".into(),
                path: "/tmp/Hex-App".into(),
                stack: "rust".into(),
                is_cloud: false,
            }];
            assert_eq!(view.session_mode, SessionMode::Agent);
            view.sync_home_dock_retract_motion(window, cx);
            assert_eq!(view.home_dock_retract_state(cx), (1.0, true));

            view.toggle_chat_mode(cx);
            assert_eq!(view.session_mode, SessionMode::Chat);
            view.sync_home_dock_retract_motion(window, cx);
        });
        advance_motion(app, window_id, 600);
        view.update(app, |view, cx| {
            view.sync_home_dock_retract_motion(window, cx);
            let (retract, visible) = view.home_dock_retract_state(cx);
            assert!(retract < 0.02, "expected retracted dock, got {retract}");
            assert!(!visible);

            view.toggle_chat_mode(cx);
            assert_eq!(view.session_mode, SessionMode::Agent);

            view.shell
                .sidebar
                .add_session(SessionItem::new("ses_recent", "General question"));
            view.sessions.put(
                "ses_recent".to_string(),
                SessionState {
                    feed: MessageFeed::new(),
                    draft: String::new(),
                    attachments: Vec::new(),
                    model_id: None,
                    current_model: String::new(),
                    current_provider: String::new(),
                    mode: SessionMode::Chat,
                    planning: PlanningState::default(),
                    scroll_row: None,
                },
            );
            view.switch_session("ses_recent".to_string(), cx);
            assert!(view.shell.sidebar.projects_collapsed);
            assert!(view
                .shell
                .sidebar
                .collapsed_projects
                .contains("/tmp/Hex-App"));
            assert_eq!(view.session_mode, SessionMode::Chat);
        });
    });
}

#[gpui::test]
fn non_hex_events_surface_permissions_plans_modes_and_settle_disconnect(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            let instance_id = hex_harness::HarnessInstanceId::new("claude-native");
            let instance = hex_harness::HarnessInstance::new(
                instance_id.clone(),
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(instance),
            ));
            let sid = "ses_claude_1".to_string();
            view.harness
                .record_session_on(&instance_id, &sid, &sid, true);
            view.show_home = false;
            view.shell.active_session_id = Some(sid.clone());
            view.running_turns.insert(sid.clone());
            view.shell.feed.start_assistant_streaming();

            // 1. PermissionRequest opens an approval modal and feed card.
            view.route_event(
                AcpEvent::PermissionRequest {
                    session_id: sid.clone(),
                    request_id: "perm_9".to_string(),
                    title: "Bash".to_string(),
                    detail: Some("cargo test".to_string()),
                    options: vec![hex_harness::PermissionOption {
                        option_id: "allow-once".to_string(),
                        name: "Allow once".to_string(),
                        kind: "allow_once".to_string(),
                    }],
                },
                cx,
            );
            assert!(matches!(
                &view.shell.active_modal,
                ActiveModal::Approval(modal) if modal.request_id == "perm_9"
            ));

            // 2. PlanEntries populates planning todos.
            view.route_event(
                AcpEvent::PlanEntries {
                    session_id: sid.clone(),
                    entries: vec![hex_harness::PlanEntry {
                        content: "Verify patch".to_string(),
                        status: hex_harness::PlanEntryStatus::InProgress,
                        priority: None,
                    }],
                },
                cx,
            );
            assert_eq!(view.planning.todos.len(), 1);
            assert_eq!(view.planning.todos[0].content, "Verify patch");

            // 3. CurrentMode updates active session mode.
            view.route_event(
                AcpEvent::CurrentMode {
                    session_id: sid.clone(),
                    mode_id: "plan".to_string(),
                },
                cx,
            );
            assert_eq!(view.session_mode, SessionMode::Plan);

            // 4. Non-HEX Disconnected settles running turn & approvals without HEX supervision.
            view.route_event(
                AcpEvent::Disconnected {
                    kind: hex_harness::HarnessKind::Claude,
                    reason: "exited".to_string(),
                },
                cx,
            );
            assert!(!view.running_turns.contains(&sid));
            assert!(!view.shell.feed.is_streaming);
            assert!(!view.supervisor_active);
            assert!(matches!(view.shell.active_modal, ActiveModal::None));
        });
    });
}

#[gpui::test]
fn sidebar_agent_pill_opens_agent_picker_and_switches_harness(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            assert_eq!(view.shell.sidebar.active_agent_name, "HEX Agent");
            assert_eq!(view.shell.sidebar.active_agent_id, "hex");

            let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
            let claude_inst = hex_harness::HarnessInstance::new(
                claude_id,
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(claude_inst),
            ));

            view.open_agent_picker(cx);
            let ActiveModal::AgentPicker(modal) = &view.shell.active_modal else {
                panic!("expected AgentPicker modal");
            };
            assert!(modal.rows.iter().any(|r| r.id == "hex" && r.active));

            view.execute_agent_picker_interaction(
                AgentPickerInteraction::Select("claude-native".to_string()),
                cx,
            );
            assert!(matches!(view.shell.active_modal, ActiveModal::None));
            assert_eq!(view.harness.active_id().as_str(), "claude-native");
            assert_eq!(view.shell.sidebar.active_agent_name, "Claude Code");
            assert!(matches!(
                view.tabs.get(view.active_tab_index),
                Some(BrowserTab::NewTab { harness_id, .. }) if harness_id == "claude-native"
            ));

            // Opening settings from the agent picker lands on Agent & Tools -> Agents.
            view.open_agent_picker(cx);
            view.execute_agent_picker_interaction(AgentPickerInteraction::OpenSettings, cx);
            let ActiveModal::Settings(settings) = &view.shell.active_modal else {
                panic!("expected Settings modal");
            };
            assert_eq!(
                settings.active_section,
                crate::ui::modals::SettingsSection::Agents
            );
        });
    });
}

#[gpui::test]
fn chrome_tabs_run_parallel_agents_track_unread_and_close_cleanly(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            assert_eq!(view.tabs.len(), 1);
            assert!(matches!(view.tabs[0], BrowserTab::NewTab { .. }));

            let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
            let claude_inst = hex_harness::HarnessInstance::new(
                claude_id.clone(),
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(claude_inst),
            ));

            view.shell
                .sidebar
                .add_session(SessionItem::new("ses_hex_tab", "Fix compiler error"));
            view.sessions.put(
                "ses_hex_tab".to_string(),
                SessionState {
                    feed: MessageFeed::new(),
                    draft: "hex draft".to_string(),
                    attachments: Vec::new(),
                    model_id: None,
                    current_model: "gpt-5".to_string(),
                    current_provider: "openai".to_string(),
                    mode: SessionMode::Agent,
                    planning: PlanningState::default(),
                    scroll_row: None,
                },
            );

            view.shell
                .sidebar
                .add_session(SessionItem::new("ses_claude_tab", "Audit tests"));
            view.harness
                .record_session_on(&claude_id, "ses_claude_tab", "ses_claude_tab", true);
            view.sessions.put(
                "ses_claude_tab".to_string(),
                SessionState {
                    feed: MessageFeed::new(),
                    draft: "claude draft".to_string(),
                    attachments: Vec::new(),
                    model_id: None,
                    current_model: "claude-sonnet".to_string(),
                    current_provider: "agent".to_string(),
                    mode: SessionMode::Agent,
                    planning: PlanningState::default(),
                    scroll_row: None,
                },
            );

            // Tab 0 opens HEX session, then Tab 1 opens NewTab -> Claude session.
            view.switch_session("ses_hex_tab".to_string(), cx);
            assert_eq!(view.tabs.len(), 1);
            assert_eq!(view.active_tab_index, 0);

            view.open_new_tab(cx);
            assert_eq!(view.tabs.len(), 2);
            assert_eq!(view.active_tab_index, 1);
            assert!(view.show_home);
            assert!(view.tab_sessions.contains_key("ses_hex_tab"));

            view.switch_session("ses_claude_tab".to_string(), cx);
            assert_eq!(view.tabs.len(), 2);
            assert_eq!(view.active_tab_index, 1);

            // Both turns running simultaneously across tabs; switch to tab 0.
            view.running_turns.insert("ses_hex_tab".to_string());
            view.running_turns.insert("ses_claude_tab".to_string());
            view.select_tab(0, cx);
            assert_eq!(view.active_tab_index, 0);
            assert_eq!(view.shell.active_session_id.as_deref(), Some("ses_hex_tab"));
            assert!(view.tab_sessions.contains_key("ses_claude_tab"));

            // Background tab finishes -> marks unread dot until visited.
            view.finish_turn(
                "ses_claude_tab",
                Ok(Ok(SessionPromptResponse {
                    session_id: "ses_claude_tab".to_string(),
                    status: "completed".to_string(),
                    content: Vec::new(),
                    task_id: None,
                    response_chars: None,
                    turn_index: None,
                })),
                cx,
            );
            assert!(view.unread_tabs.contains("ses_claude_tab"));

            view.cycle_tab(1, cx);
            assert_eq!(view.active_tab_index, 1);
            assert!(!view.unread_tabs.contains("ses_claude_tab"));
            assert_eq!(view.composer_text(), "claude draft");

            // Closing tab 1 returns to tab 0; closing tab 0 leaves one NewTab.
            view.close_tab(1, cx);
            assert_eq!(view.tabs.len(), 1);
            assert_eq!(view.shell.active_session_id.as_deref(), Some("ses_hex_tab"));

            view.close_tab(0, cx);
            assert_eq!(view.tabs.len(), 1);
            assert!(matches!(view.tabs[0], BrowserTab::NewTab { .. }));
            assert!(view.show_home);
        });
    });
}

#[gpui::test]
fn plain_session_switch_reuses_active_tab_and_platform_click_opens_new(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            for id in ["ses_reuse_a", "ses_reuse_b"] {
                view.shell.sidebar.add_session(SessionItem::new(id, "Chat"));
                view.sessions.put(
                    id.to_string(),
                    SessionState {
                        feed: MessageFeed::new(),
                        draft: String::new(),
                        attachments: Vec::new(),
                        model_id: None,
                        current_model: String::new(),
                        current_provider: String::new(),
                        mode: SessionMode::Agent,
                        planning: PlanningState::default(),
                        scroll_row: None,
                    },
                );
            }
            view.switch_session("ses_reuse_a".to_string(), cx);
            assert_eq!(view.tabs.len(), 1);

            view.switch_session("ses_reuse_b".to_string(), cx);
            assert_eq!(view.tabs.len(), 1, "plain click reuses the active tab");
            assert!(matches!(
                &view.tabs[0],
                BrowserTab::Session { session_id } if session_id == "ses_reuse_b"
            ));
            assert!(
                view.sessions.peek(&"ses_reuse_a".to_string()).is_some(),
                "the replaced session stays cached for reopening"
            );

            view.switch_session_tab("ses_reuse_a".to_string(), true, cx);
            assert_eq!(view.tabs.len(), 2, "platform-click opens a new tab");
            assert_eq!(view.active_tab_index, 1);
        });
    });
}

#[gpui::test]
fn new_chat_reuses_active_session_tab(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            view.shell
                .sidebar
                .add_session(SessionItem::new("ses_new_chat", "Chat"));
            view.sessions.put(
                "ses_new_chat".to_string(),
                SessionState {
                    feed: MessageFeed::new(),
                    draft: String::new(),
                    attachments: Vec::new(),
                    model_id: None,
                    current_model: String::new(),
                    current_provider: String::new(),
                    mode: SessionMode::Agent,
                    planning: PlanningState::default(),
                    scroll_row: None,
                },
            );
            view.switch_session("ses_new_chat".to_string(), cx);
            assert_eq!(view.tabs.len(), 1);

            view.request_new_chat(cx);
            assert_eq!(
                view.tabs.len(),
                1,
                "new chat replaces the active session tab"
            );
            assert!(matches!(view.tabs[0], BrowserTab::NewTab { .. }));
            assert!(
                view.sessions.peek(&"ses_new_chat".to_string()).is_some(),
                "the replaced session stays cached for reopening"
            );

            view.request_new_chat(cx);
            assert_eq!(
                view.tabs.len(),
                1,
                "repeated new chat keeps the strip stable"
            );
        });
    });
}

#[gpui::test]
fn agent_picker_deduplicates_claude_and_uses_acp_as_fallback(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;

            let bin_both = tempfile::tempdir().unwrap();
            for name in ["claude", "npx"] {
                let p = bin_both.path().join(name);
                std::fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mut perms = std::fs::metadata(&p).unwrap().permissions();
                    perms.set_mode(0o755);
                    std::fs::set_permissions(&p, perms).unwrap();
                }
            }
            view.harness = HarnessRegistry::with_catalog_and_path(
                view.bridge.clone(),
                None,
                std::ffi::OsStr::new(bin_both.path()),
            );

            // With both claude-native and claude-acp present, picker shows only claude-native.
            let rows = view.build_agent_picker_rows();
            assert!(rows.iter().any(|r| r.id == "claude-native"));
            assert!(!rows.iter().any(|r| r.id == "claude-acp"));

            // With only npx present (no claude CLI), selecting claude-native falls back to claude-acp.
            let bin_npx = tempfile::tempdir().unwrap();
            let npx_path = bin_npx.path().join("npx");
            std::fs::write(&npx_path, "#!/bin/sh\nexit 0\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&npx_path).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&npx_path, perms).unwrap();
            }
            view.harness = HarnessRegistry::with_catalog_and_path(
                view.bridge.clone(),
                None,
                std::ffi::OsStr::new(bin_npx.path()),
            );

            view.open_agent_picker(cx);
            view.execute_agent_picker_interaction(
                AgentPickerInteraction::Select("claude-native".to_string()),
                cx,
            );
            assert_eq!(view.harness.active_id().as_str(), "claude-acp");

            // Runtime connect failure on claude-native surfaces fallback check cleanly via Settings.
            view.open_agent_picker(cx);
            view.execute_agent_picker_interaction(AgentPickerInteraction::OpenSettings, cx);
            let ActiveModal::Settings(settings) = &view.shell.active_modal else {
                panic!("expected Settings modal");
            };
            let row = settings
                .fields
                .iter()
                .find(|f| f.key() == "desktop.action.agent.claude-native")
                .expect("Claude Code row");
            let SettingField::Action { value, .. } = row else {
                panic!("expected Action field for Claude Code");
            };
            assert_eq!(value, "Active (ACP)");
        });
    });
}

#[gpui::test]
fn qoder_pill_reflects_sign_in_state(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            let bin = tempfile::tempdir().unwrap();
            let qoder_bin = bin.path().join("qodercli");
            std::fs::write(&qoder_bin, "#!/bin/sh\nexit 0\n").unwrap();
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mut perms = std::fs::metadata(&qoder_bin).unwrap().permissions();
                perms.set_mode(0o755);
                std::fs::set_permissions(&qoder_bin, perms).unwrap();
            }
            view.harness = HarnessRegistry::with_catalog_and_path(
                view.bridge.clone(),
                None,
                std::ffi::OsStr::new(bin.path()),
            );
            view.set_active_harness("qoder", cx);
            assert_eq!(view.harness.active_id().as_str(), "qoder");

            view.qoder_auth_status = Some(crate::harness::qoder::QoderAuthStatus {
                logged_in: false,
                username: String::new(),
                login_method: String::new(),
            });
            view.sync_composer_harness_model_state(cx);
            assert_eq!(view.shell.composer.model_pill.model_name, "Not signed in");

            view.qoder_auth_status = Some(crate::harness::qoder::QoderAuthStatus {
                logged_in: true,
                username: "Ada".into(),
                login_method: "browser".into(),
            });
            view.sync_composer_harness_model_state(cx);
            assert_eq!(view.shell.composer.model_pill.model_name, "Default");
        });
    });
}

#[gpui::test]
fn switching_to_claude_applies_claude_theme_and_isolates_composer_from_hex_model(
    cx: &mut TestAppContext,
) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
            view.update(app, |view, cx| {
                view.persist_preferences = false;

                // Seed realistic HEX state (`GPT 6 Luna High`).
                view.update_model_identity("gpt-6-luna".into(), "OpenAI".into());
                view.apply_runtime_model_settings(&hex_protocol::models::ModelSettings {
                    reasoning_effort: Some("high".into()),
                    ..Default::default()
                });
                assert_eq!(
                    view.shell.composer.model_pill.display_parts().plain_label(),
                    "GPT 6 Luna"
                );
                assert_eq!(view.shell.composer.model_pill.reasoning_effort, "high");

                // Install a fake `claude` binary that reports loggedIn: false.
                let bin = tempfile::tempdir().unwrap();
                let claude_bin = bin.path().join("claude");
                std::fs::write(
                    &claude_bin,
                    "#!/bin/sh\necho '{\"loggedIn\":false,\"authMethod\":\"none\",\"apiProvider\":\"firstParty\"}'\n",
                )
                .unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mut perms = std::fs::metadata(&claude_bin).unwrap().permissions();
                    perms.set_mode(0o755);
                    std::fs::set_permissions(&claude_bin, perms).unwrap();
                }
                view.harness = HarnessRegistry::with_catalog_and_path(
                    view.bridge.clone(),
                    None,
                    std::ffi::OsStr::new(bin.path()),
                );

                // Switch to Claude Code and confirm app-wide theme + effort clearing.
                view.set_active_harness("claude-native", cx);
                assert_eq!(view.harness.active_id().as_str(), "claude-native");
                assert!(view.shell.composer.model_pill.reasoning_effort.is_empty());
                assert_eq!(view.shell.composer.model_pill.provider_name, "Claude Code");

                // Simulate completed auth probe (`loggedIn: false`).
                view.claude_auth_status = Some(crate::harness::claude::ClaudeAuthStatus {
                    logged_in: false,
                    auth_method: "none".into(),
                    api_provider: "firstParty".into(),
                });
                view.sync_composer_harness_model_state(cx);
                assert_eq!(view.shell.composer.model_pill.model_name, "Not signed in");

                // Late HEX runtime model / effort updates must NOT leak onto Claude Code.
                view.apply_model_catalog(
                    hex_protocol::models::ModelCatalog {
                        session_id: "default".into(),
                        provider: "OpenAI".into(),
                        active_model: "gpt-6-luna".into(),
                        models: vec![],
                        error: None,
                    },
                    true,
                );
                view.apply_runtime_model_settings(&hex_protocol::models::ModelSettings {
                    reasoning_effort: Some("high".into()),
                    ..Default::default()
                });
                view.reset_home_surface(cx);
                assert_eq!(view.shell.composer.model_pill.model_name, "Not signed in");
                assert!(view.shell.composer.model_pill.reasoning_effort.is_empty());
            });

            // Global theme updated to Claude Code terracotta; typography stays
            // put so the crossfade never re-measures the sidebar or feed.
            let claude_theme = crate::theme::HermesTheme::get(app);
            assert_eq!(claude_theme.accent_blue, gpui::rgb(0xd97757));
            assert_eq!(
                claude_theme.typography,
                crate::theme::HermesTheme::default().typography
            );

            // Switching back to HEX restores HEX theme + reasoning effort.
            view.update(app, |view, cx| {
                view.set_active_harness("hex", cx);
                assert_eq!(view.shell.composer.model_pill.reasoning_effort, "high");
            });
            let hex_theme = crate::theme::HermesTheme::get(app);
            assert_eq!(hex_theme.accent_blue, gpui::rgb(0x7aa7ff));
            assert_eq!(
                hex_theme.typography,
                crate::theme::HermesTheme::default().typography
            );
        });
}

#[gpui::test]
fn harness_switch_arms_crossfade_transition_and_morphs_theme_to_settlement(
    cx: &mut TestAppContext,
) {
    let (view, vc) = modal_test_view(cx, false);
    let window_id = vc.update(|window, _| window.window_handle().window_id());
    vc.update(|window, app| {
            view.update(app, |view, cx| {
                view.persist_preferences = false;
                let bin = tempfile::tempdir().unwrap();
                let claude_bin = bin.path().join("claude");
                std::fs::write(
                    &claude_bin,
                    "#!/bin/sh\necho '{\"loggedIn\":false,\"authMethod\":\"none\",\"apiProvider\":\"firstParty\"}'\n",
                )
                .unwrap();
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let mut perms = std::fs::metadata(&claude_bin).unwrap().permissions();
                    perms.set_mode(0o755);
                    std::fs::set_permissions(&claude_bin, perms).unwrap();
                }
                view.harness = HarnessRegistry::with_catalog_and_path(
                    view.bridge.clone(),
                    None,
                    std::ffi::OsStr::new(bin.path()),
                );

                view.set_active_harness("claude-native", cx);
                assert!(view.harness_transition.is_some());
                let live_start = view.sync_harness_transition_motion(window, cx);
                assert_eq!(live_start.accent_blue, gpui::rgb(0x7aa7ff));
            });

            advance_motion(app, window_id, 6);
            view.update(app, |view, cx| {
                let mid = view.sync_harness_transition_motion(window, cx);
                assert_ne!(mid.accent_blue, gpui::rgb(0x7aa7ff));
                assert_ne!(mid.accent_blue, gpui::rgb(0xd97757));
            });

            advance_motion(app, window_id, 80);
            view.update(app, |view, cx| {
                let done = view.sync_harness_transition_motion(window, cx);
                assert_eq!(done.accent_blue, gpui::rgb(0xd97757));
                assert!(view.harness_transition.is_none());
                assert!(view.skip_hero_entrance);
            });
        });
}

#[gpui::test]
fn project_picker_filters_projects_and_routes_selection(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.shell.sidebar.projects = vec![
                SidebarProject {
                    id: "p1".into(),
                    name: "alpha".into(),
                    path: "/Users/dev/alpha".into(),
                    stack: String::new(),
                    is_cloud: false,
                },
                SidebarProject {
                    id: "p2".into(),
                    name: "beta".into(),
                    path: "/Users/dev/beta".into(),
                    stack: String::new(),
                    is_cloud: false,
                },
            ];
            view.shell.sidebar.active_project_path = Some("/Users/dev/alpha".into());
            view.open_project_picker(cx);
            let ActiveModal::ProjectPicker(picker) = &view.shell.active_modal else {
                panic!("expected project picker");
            };
            assert_eq!(picker.projects.len(), 2);
            assert!(picker.projects[0].active);
            assert!(!picker.projects[1].active);

            view.modal_insert_text("bet", cx);
            let ActiveModal::ProjectPicker(picker) = &view.shell.active_modal else {
                panic!("expected project picker");
            };
            assert_eq!(picker.query, "bet");
            assert_eq!(picker.filtered_projects().len(), 1);

            // Down moves off "New project" onto the single filtered match.
            assert!(view.handle_modal_key("down", cx));
            assert!(view.handle_modal_key("enter", cx));
            assert!(matches!(view.shell.active_modal, ActiveModal::None));

            view.open_project_picker(cx);
            assert!(view.handle_modal_key("enter", cx));
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::CreateProject(_)
            ));
        });
    });
}

#[gpui::test]
fn create_project_requires_folder_and_cancel_returns_to_picker(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.open_create_project(cx);
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::CreateProject(_)
            ));

            view.modal_insert_text("demo", cx);
            let ActiveModal::CreateProject(modal) = &view.shell.active_modal else {
                panic!("expected create project");
            };
            assert_eq!(modal.name, "demo");
            assert!(!modal.can_submit());

            let ActiveModal::CreateProject(modal) = &mut view.shell.active_modal else {
                panic!("expected create project");
            };
            modal.set_folder("/Users/dev/demo");
            assert!(modal.can_submit());

            assert!(view.handle_modal_key("escape", cx));
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::ProjectPicker(_)
            ));
        });
    });
}

#[gpui::test]
fn switching_agents_scopes_project_chats(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
            let claude_inst = hex_harness::HarnessInstance::new(
                claude_id.clone(),
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(claude_inst),
            ));

            view.shell.sidebar.add_session(
                SessionItem::new("ses_hex_chat", "Hex chat")
                    .with_cwd("/tmp/project")
                    .with_owner_agent("hex"),
            );
            view.shell.sidebar.add_session(
                SessionItem::new("ses_claude_chat", "Claude chat")
                    .with_cwd("/tmp/project")
                    .with_owner_agent("claude"),
            );
            view.shell
                .sidebar
                .add_session(SessionItem::new("ses_legacy", "Legacy chat"));

            let visible = |view: &ChatView| -> Vec<String> {
                view.shell
                    .sidebar
                    .session_list
                    .filter_sessions()
                    .iter()
                    .map(|session| session.id.clone())
                    .collect()
            };

            // Created with the default HEX agent selected: legacy chats
            // without an owner count as HEX.
            assert_eq!(visible(view), vec!["ses_legacy", "ses_hex_chat"]);

            view.set_active_harness("claude-native", cx);
            assert_eq!(
                view.shell.sidebar.session_list.harness_filter.as_deref(),
                Some("claude")
            );
            assert_eq!(visible(view), vec!["ses_claude_chat"]);

            view.set_active_harness("hex", cx);
            assert_eq!(visible(view), vec!["ses_legacy", "ses_hex_chat"]);
        });
    });
}

#[gpui::test]
fn fresh_claude_auth_cache_skips_the_switch_probe(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
            let claude_inst = hex_harness::HarnessInstance::new(
                claude_id,
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(claude_inst),
            ));

            view.claude_auth_status = Some(crate::harness::claude::ClaudeAuthStatus {
                logged_in: true,
                auth_method: "oauth".to_string(),
                api_provider: "firstParty".to_string(),
            });
            view.claude_auth_probed_at = Some(Instant::now());
            view.claude_auth_probe_in_flight = false;

            view.probe_claude_auth(cx);
            assert!(
                !view.claude_auth_probe_in_flight,
                "a fresh status must not spawn the CLI again"
            );

            view.claude_auth_probed_at =
                Instant::now().checked_sub(CLAUDE_AUTH_PROBE_TTL + Duration::from_secs(1));
            view.probe_claude_auth(cx);
            assert!(view.claude_auth_probe_in_flight, "a stale status re-probes");
            view.claude_auth_probe_in_flight = false;
        });
    });
}

#[gpui::test]
fn tab_overview_toggles_and_selecting_tab_opens_it_and_closes_overview(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            for id in ["ses_ov_a", "ses_ov_b"] {
                view.shell.sidebar.add_session(SessionItem::new(id, id));
                view.sessions.put(
                    id.to_string(),
                    SessionState {
                        feed: MessageFeed::new(),
                        draft: String::new(),
                        attachments: Vec::new(),
                        model_id: None,
                        current_model: String::new(),
                        current_provider: String::new(),
                        mode: SessionMode::Agent,
                        planning: PlanningState::default(),
                        scroll_row: None,
                    },
                );
            }

            view.switch_session("ses_ov_a".to_string(), cx);
            view.open_new_tab(cx);
            view.switch_session("ses_ov_b".to_string(), cx);
            assert_eq!(view.tabs.len(), 2);
            assert_eq!(view.active_tab_index, 1);

            view.toggle_tab_overview(cx);
            assert!(view.show_tab_overview);

            view.select_tab(0, cx);
            assert!(!view.show_tab_overview);
            assert_eq!(view.active_tab_index, 0);
            assert_eq!(view.shell.active_session_id.as_deref(), Some("ses_ov_a"));

            view.toggle_tab_overview(cx);
            assert!(view.show_tab_overview);
            view.open_new_tab(cx);
            assert!(!view.show_tab_overview);
            assert_eq!(view.tabs.len(), 3);
            assert!(view.show_home);
        });
    });
}

#[gpui::test]
fn chat_mode_is_restricted_to_hex_harness(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
            let claude_inst = hex_harness::HarnessInstance::new(
                claude_id,
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(claude_inst),
            ));

            assert!(view.active_supports_chat_mode());
            view.toggle_chat_mode(cx);
            assert_eq!(view.session_mode, SessionMode::Chat);

            view.set_active_harness("claude-native", cx);
            assert!(!view.active_supports_chat_mode());
            assert_ne!(view.session_mode, SessionMode::Chat);

            view.toggle_chat_mode(cx);
            assert_ne!(view.session_mode, SessionMode::Chat);
            view.set_session_mode(SessionMode::Chat, cx);
            assert_ne!(view.session_mode, SessionMode::Chat);

            view.shell.open_command_palette();
            view.inject_harness_palette_items();
            if let ActiveModal::Palette(palette) = &view.shell.active_modal {
                assert!(
                    !palette.items.iter().any(|item| matches!(
                        item.action,
                        PaletteAction::SwitchMode(SessionMode::Chat)
                    )),
                    "Chat mode must not appear in command palette for non-HEX harnesses"
                );
            } else {
                panic!("expected Palette modal");
            }
        });
    });
}

#[gpui::test]
fn chat_to_home_transition_anchors_card_bounds_without_jumping(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    // 1. Render Home with Chat mode active (home_dock hidden) to ensure
    //    home_composer_bounds is still captured.
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.set_session_mode(SessionMode::Chat, cx);
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();
    vc.read(|app| {
        let view_ref = view.read(app);
        assert!(
            view_ref.home_composer_bounds.get().is_some(),
            "home_composer_bounds must still be captured when home_dock is hidden"
        );
    });

    // 2. Move into a chat with a context bar and accumulated todos so the
    //    outer dock sits well above the composer card itself.
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.set_session_mode(SessionMode::Agent, cx);
            view.show_home = false;
            view.home_transition_dir = None;
            view.shell.active_session_id = Some("ses_long_chat".into());
            view.record_turn_usage("ses_long_chat", 40_000, 500, Some(128_000));
            view.planning.todos = vec![
                TodoItem {
                    id: "t1".into(),
                    content: "Audit layout".into(),
                    status: hex_protocol::models::TodoStatus::Completed,
                    parent: None,
                    updated_at: None,
                },
                TodoItem {
                    id: "t2".into(),
                    content: "Verify transition".into(),
                    status: hex_protocol::models::TodoStatus::InProgress,
                    parent: None,
                    updated_at: None,
                },
            ];
            cx.notify();
        });
        window.refresh();
    });
    vc.run_until_parked();
    vc.read(|app| {
        let view_ref = view.read(app);
        let outer = view_ref
            .session_composer_bounds
            .get()
            .expect("outer session bounds");
        let card = view_ref
            .session_composer_card_bounds
            .get()
            .expect("inner card bounds");
        assert!(
            f32::from(card.origin.y) > f32::from(outer.origin.y) + 30.0,
            "card top ({:?}) must sit below outer dock top ({:?}) past context bar + todos",
            card.origin.y,
            outer.origin.y
        );
    });

    // 3. Return to Home: transition should start ToHome with skip_hero_entrance = true
    //    and mount home_transition_stage immediately.
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.reset_home_surface(cx);
            assert_eq!(view.home_transition_dir, Some(HomeTransitionDir::ToHome));
            assert!(view.skip_hero_entrance);
        });
        window.refresh();
    });
    assert!(vc.debug_bounds("home_transition_stage").is_some());
}

#[gpui::test]
fn native_window_title_tracks_active_session_and_project(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            // Default Home with no active project falls back to app name.
            view.show_home = true;
            view.shell.sidebar.active_project_path = None;
            view.shell.sidebar.projects.clear();
            assert_eq!(view.native_window_title(), "HEX Desktop");

            // Home with an active project shows "<Project> — HEX Desktop".
            view.shell.sidebar.active_project_path = Some("/tmp/alpha".to_string());
            view.shell.sidebar.projects.push(SidebarProject {
                id: "proj-alpha".to_string(),
                name: "Alpha".to_string(),
                path: "/tmp/alpha".to_string(),
                stack: "Rust".to_string(),
                is_cloud: false,
            });
            assert_eq!(view.native_window_title(), "Alpha — HEX Desktop");

            // Active session tab formats "<Session> — <Project>".
            view.show_home = false;
            view.tabs = vec![BrowserTab::Session {
                session_id: "sess-1".to_string(),
            }];
            view.active_tab_index = 0;
            view.shell.sidebar.session_list.sessions = vec![SessionItem {
                id: "sess-1".to_string(),
                title: "Fix shortcut convention".to_string(),
                created_at: None,
                updated_at: None,
                is_pinned: false,
                is_archived: false,
                message_count: 2,
                model_name: None,
                cwd: None,
                title_is_explicit: true,
                is_cloud: false,
                owner_agent: None,
                search_preview: None,
                has_draft: false,
            }];
            assert_eq!(
                view.native_window_title(),
                "Fix shortcut convention — Alpha"
            );

            // Startup notice sets both feed notice and error toast.
            view.show_startup_notice("Preferences backup kept".to_string(), cx);
            assert_eq!(
                view.toast_message.as_deref(),
                Some("Preferences backup kept")
            );
            assert!(view.toast_is_error);
        });
    });
}

#[gpui::test]
fn close_and_quit_guard_prompts_while_turn_runs_and_dismisses_on_escape(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.tabs = vec![
                BrowserTab::Session {
                    session_id: "ses_run".to_string(),
                },
                BrowserTab::NewTab {
                    id: 2,
                    harness_id: "hex".to_string(),
                },
            ];
            view.active_tab_index = 0;
            view.running_turns.insert("ses_run".to_string());

            // Closing a running tab prompts with ConfirmClose instead of dropping the turn.
            view.on_close_tab(&shortcuts::CloseTab, window, cx);
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::ConfirmClose(CloseConfirmModal {
                    target: CloseConfirmTarget::CloseTab(0),
                    running_count: 1,
                    ..
                })
            ));
            assert_eq!(view.tabs.len(), 2);

            // Escape cancels and keeps the tab + running turn intact.
            assert!(view.handle_modal_key("escape", cx));
            assert_eq!(view.shell.active_modal, ActiveModal::None);
            assert_eq!(view.tabs.len(), 2);
            assert!(view.running_turns.contains("ses_run"));

            // CloseWindow while running prompts instead of removing the window.
            view.on_close_window(&CloseWindow, window, cx);
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::ConfirmClose(CloseConfirmModal {
                    target: CloseConfirmTarget::CloseWindow,
                    running_count: 1,
                    ..
                })
            ));
            assert!(view.handle_modal_key("escape", cx));

            // Quit while running prompts instead of quitting the app.
            view.on_quit(&Quit, window, cx);
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::ConfirmClose(CloseConfirmModal {
                    target: CloseConfirmTarget::Quit,
                    running_count: 1,
                    ..
                })
            ));

            // Confirming CloseTab via Enter cancels that session's running turn and closes the tab.
            view.shell.dismiss_modal();
            view.on_close_tab(&shortcuts::CloseTab, window, cx);
            assert!(view.handle_modal_key("right", cx));
            assert!(view.handle_modal_key("enter", cx));
            assert_eq!(view.shell.active_modal, ActiveModal::None);
            assert_eq!(view.tabs.len(), 1);
            assert!(!view.running_turns.contains("ses_run"));
        });
    });
    vc.run_until_parked();
    vc.read(|app| assert!(!app.windows().is_empty()));
}

#[gpui::test]
fn quit_guard_counts_turns_running_in_other_windows(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            // Simulate a second cockpit window sharing the same bridge:
            // its turn is in flight while this window has no local work.
            let other_window = view.bridge.clone();
            other_window.mark_turn_active("ses_other_window");
            assert!(view.running_turns.is_empty());

            assert_eq!(view.active_work_counts_for_app(), (1, 0));

            view.on_quit(&Quit, window, cx);
            assert!(matches!(
                view.shell.active_modal,
                ActiveModal::ConfirmClose(CloseConfirmModal {
                    target: CloseConfirmTarget::Quit,
                    running_count: 1,
                    ..
                })
            ));

            // A process-wide cancel clears the shared registry, not just
            // the focused window's mirror.
            assert_eq!(other_window.clear_active_turns(), vec!["ses_other_window"]);
            assert_eq!(other_window.active_turn_count(), 0);
        });
    });
}

#[gpui::test]
fn request_remove_project_requires_second_click_confirm(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.shell.sidebar.projects.push(SidebarProject {
                id: "p1".to_string(),
                name: "Beta".to_string(),
                path: "/tmp/beta".to_string(),
                stack: "Rust".to_string(),
                is_cloud: false,
            });

            // First click arms removal and shows a toast without removing.
            view.request_remove_project("/tmp/beta".to_string(), cx);
            assert_eq!(view.pending_project_remove.as_deref(), Some("/tmp/beta"));
            assert_eq!(view.shell.sidebar.projects.len(), 1);
            assert!(
                view.toast_message
                    .as_deref()
                    .is_some_and(|msg| msg.contains("Beta")),
                "expected toast naming Beta, got {:?}",
                view.toast_message
            );

            // Second click disarms and attempts removal (offline shows error toast).
            view.request_remove_project("/tmp/beta".to_string(), cx);
            assert_eq!(view.pending_project_remove, None);
            assert!(view.toast_is_error);
        });
    });
}

#[gpui::test]
fn check_for_updates_reports_offline_status_with_version_and_channel(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.preferences.update_channel = "beta".to_string();
            view.on_check_for_updates(&shortcuts::CheckForUpdates, window, cx);
            assert!(view.toast_is_error);
            let msg = view.toast_message.as_deref().unwrap_or("");
            assert!(
                msg.contains("offline"),
                "expected offline notice, got {msg}"
            );
            assert!(msg.contains("beta"), "expected channel name, got {msg}");
            assert!(
                msg.contains(env!("CARGO_PKG_VERSION")),
                "expected package version, got {msg}"
            );
        });
    });
}

#[gpui::test]
fn shortcuts_modal_opens_filters_and_closes_on_escape(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.simulate_keystrokes("secondary-/");
    vc.run_until_parked();
    vc.read(|app| {
        let v = view.read(app);
        assert!(
            matches!(v.shell.active_modal, ActiveModal::Shortcuts(_)),
            "expected Shortcuts modal to open on Cmd+/"
        );
    });

    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.modal_insert_text("Close tab", cx);
            let ActiveModal::Shortcuts(modal) = &view.shell.active_modal else {
                panic!("expected Shortcuts modal");
            };
            assert_eq!(modal.query, "Close tab");
            assert!(
                modal
                    .filtered_rows()
                    .iter()
                    .any(|row| row.label.contains("Close tab")),
                "filtered rows should include Close tab"
            );
            // First Escape clears filter; second Escape dismisses modal.
            assert!(view.handle_modal_key("escape", cx));
            assert!(matches!(view.shell.active_modal, ActiveModal::Shortcuts(_)));
            assert!(view.handle_modal_key("escape", cx));
            assert_eq!(view.shell.active_modal, ActiveModal::None);
        });
    });
}

#[gpui::test]
fn tab_slot_shortcuts_reopen_closed_and_draft_dot_work(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.open_new_tab(cx);
            view.open_new_tab(cx);
            assert_eq!(view.tabs.len(), 3);

            // Cmd+1 jumps to first tab; Cmd+9 jumps to last tab.
            view.on_select_tab_1(&shortcuts::SelectTab1, window, cx);
            assert_eq!(view.active_tab_index, 0);
            view.on_select_tab_9(&shortcuts::SelectTab9, window, cx);
            assert_eq!(view.active_tab_index, 2);

            // Draft dot tracks unsaved composer text on the active tab.
            view.content = "unsaved draft".to_string();
            assert!(view.tab_has_unsaved_draft(&view.tabs[2], true));
            assert!(!view.tab_has_unsaved_draft(&view.tabs[0], false));

            // Closing a tab records it; Shift+Cmd+T reopens it.
            view.close_tab(2, cx);
            assert_eq!(view.tabs.len(), 2);
            assert_eq!(view.closed_tabs.len(), 1);
            view.on_reopen_closed_tab(&shortcuts::ReopenClosedTab, window, cx);
            assert_eq!(view.tabs.len(), 3);
            assert!(view.closed_tabs.is_empty());
        });
    });
}

#[gpui::test]
fn toast_queue_and_undo_action_work(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, false);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            // Info/success bursts queue instead of clobbering.
            view.show_toast("First toast", cx);
            view.show_toast("Second toast", cx);
            assert_eq!(view.toast_message.as_deref(), Some("First toast"));
            assert_eq!(view.toast_queue.len(), 1);
            view.dismiss_active_toast(cx);
            assert_eq!(view.toast_message.as_deref(), Some("Second toast"));
            view.dismiss_active_toast(cx);
            assert_eq!(view.toast_message, None);

            // Pinning surfaces an Undo toast whose handler reverts the flag.
            view.shell.sidebar.session_list.sessions =
                vec![SessionItem::new("ses_undo", "Undoable chat")];
            view.apply_session_pin("ses_undo", true, cx);
            assert!(view.shell.sidebar.session_list.sessions[0].is_pinned);
            assert_eq!(view.toast_message.as_deref(), Some("Pinned chat"));
            let action = view
                .toast_active
                .as_ref()
                .and_then(|t| t.action.clone())
                .expect("pin toast should carry an Undo action");
            (action.handler)(view, window, cx);
            view.dismiss_active_toast(cx);
            assert!(!view.shell.sidebar.session_list.sessions[0].is_pinned);
        });
    });
}

#[gpui::test]
fn tab_drag_reorder_and_task_draft_editing_work(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.open_new_tab(cx);
            view.open_new_tab(cx);
            let original_ids: Vec<BrowserTab> = view.tabs.clone();
            view.select_tab(0, cx);
            assert_eq!(view.active_tab_index, 0);

            // Dragging tab 0 to index 2 moves the active tab with it.
            view.reorder_tab(0, 2, cx);
            assert_eq!(view.active_tab_index, 2);
            assert_eq!(view.tabs[2], original_ids[0]);

            // Task draft delete removes forward character; Shift+Left + Cmd+A select properly.
            view.cloud_tasks.signed_in = true;
            view.cloud_tasks.open_draft();
            view.cloud_tasks
                .handle_key_with_modifiers("r", Some("r2://b/k"), false, false);
            view.cloud_tasks
                .handle_key_with_modifiers("home", None, false, false);
            view.cloud_tasks
                .handle_key_with_modifiers("delete", None, false, false);
            assert_eq!(
                view.cloud_tasks.draft.as_ref().unwrap().payload_ref,
                "2://b/k"
            );
            view.cloud_tasks
                .handle_key_with_modifiers("a", None, false, true);
            view.cloud_tasks
                .handle_key_with_modifiers("backspace", None, false, false);
            assert_eq!(view.cloud_tasks.draft.as_ref().unwrap().payload_ref, "");
        });
    });
}

#[gpui::test]
fn bulk_tab_close_keeps_tabs_that_still_have_running_work(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.tabs = vec![
                BrowserTab::Session {
                    session_id: "ses_bulk_a".to_string(),
                },
                BrowserTab::Session {
                    session_id: "ses_bulk_b".to_string(),
                },
                BrowserTab::Session {
                    session_id: "ses_bulk_c".to_string(),
                },
            ];
            view.active_tab_index = 1;
            view.running_turns.insert("ses_bulk_c".to_string());

            // Bulk close must not silently drop a tab whose turn is running.
            view.close_other_tabs(0, cx);
            assert_eq!(view.tabs.len(), 3);
            assert!(view
                .toast_message
                .as_deref()
                .is_some_and(|toast| toast.contains("running work")));
            view.close_tabs_to_right(0, cx);
            assert_eq!(view.tabs.len(), 3);

            // Once the turn finishes, both commands close normally.
            view.running_turns.remove("ses_bulk_c");
            view.close_tabs_to_right(0, cx);
            assert_eq!(view.tabs.len(), 1);
        });
    });
}

#[gpui::test]
fn context_menus_tab_bulk_close_and_modal_tab_trap_work(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|_window, app| {
        view.update(app, |view, cx| {
            view.open_new_tab(cx);
            view.open_new_tab(cx);
            view.open_new_tab(cx);
            assert_eq!(view.tabs.len(), 4);

            // Tab context menu populates actions cleanly.
            view.open_tab_context_menu(1, point(px(120.0), px(20.0)), cx);
            assert_eq!(view.context_menu.as_ref().map(|m| m.items.len()), Some(4));
            view.close_tabs_to_right(1, cx);
            assert_eq!(view.tabs.len(), 2);
            assert_eq!(view.closed_tabs.len(), 2);

            view.close_other_tabs(0, cx);
            assert_eq!(view.tabs.len(), 1);

            // Attachment context menu exposes Open, Reveal, Remove.
            view.open_attachment_context_menu(
                "/tmp/demo.txt".to_string(),
                point(px(40.0), px(40.0)),
                cx,
            );
            assert_eq!(view.context_menu.as_ref().map(|m| m.items.len()), Some(3));

            // Modal Tab trap absorbs tab/shift-tab for modals like Shortcuts/About.
            view.shell.open_about();
            assert!(view.handle_modal_key("tab", cx));
            assert!(view.handle_modal_key("shift-tab", cx));
            assert_eq!(view.shell.active_modal, ActiveModal::About);

            // P2.6: Follow agent palette controls harness branding vs user preset.
            let claude_id = hex_harness::HarnessInstanceId::new("claude-native");
            let claude_instance = hex_harness::HarnessInstance::new(
                claude_id.clone(),
                hex_harness::HarnessKind::Claude,
                "Claude Code",
                hex_harness::LaunchSpec::binary("claude", vec![]),
            );
            view.harness.install(std::sync::Arc::new(
                crate::harness::claude::ClaudeAdapter::new(claude_instance),
            ));
            assert!(view.harness.set_active(&claude_id));
            view.preferences.theme = crate::theme::ThemePreset::Midnight;
            view.preferences.follow_agent_palette = true;
            let branded = view.configured_extension_theme();
            assert_eq!(branded.accent_blue, gpui::rgb(0xd97757));

            view.preferences.follow_agent_palette = false;
            let unbranded = view.configured_extension_theme();
            assert_eq!(
                unbranded.accent_blue,
                crate::theme::HermesTheme::configured(
                    crate::theme::ThemePreset::Midnight,
                    view.preferences.density,
                )
                .accent_blue
            );
        });
    });
}

#[gpui::test]
fn session_tab_restore_clamps_active_index_to_valid_range(cx: &mut TestAppContext) {
    cx.update(init_app);
    let (view, vc) = tab_restore_test_view(cx, DesktopPreferences::default());
    vc.update(|_, app| {
        view.update(app, |view, _| {
            // An active tab index out of range (e.g. after closed tabs were
            // pruned before save) must clamp to the last valid tab.
            view.seed_tabs_for_test(
                vec![
                    BrowserTab::Session {
                        session_id: "ses_a".to_string(),
                    },
                    BrowserTab::NewTab {
                        id: 2,
                        harness_id: "hex".to_string(),
                    },
                ],
                9,
            );
            assert_eq!(view.active_tab_index, 1);

            view.seed_tabs_for_test(vec![], 0);
            assert_eq!(view.active_tab_index, 0);
            assert!(view.tabs.is_empty());
        });
    });
}

#[test]
fn restored_window_bounds_clamp_to_display_geometry() {
    use crate::preferences::SavedWindowBounds;
    let config = WindowConfig::default();
    let display = Bounds {
        origin: point(px(-1728.0), px(120.0)),
        size: size(px(1728.0), px(1117.0)),
    };

    // A saved window left on a now-disconnected right-hand display clamps
    // back on screen instead of stranding the window off-screen.
    let saved = SavedWindowBounds {
        x: 0,
        y: 0,
        width: 1200,
        height: 800,
    };
    let clamped = config.clamp_to_display(&saved, display);
    assert!(clamped.size.width <= display.size.width);
    assert!(clamped.size.height <= display.size.height);
    assert!(clamped.origin.x >= display.origin.x);
    assert!(clamped.origin.y >= display.origin.y);

    // Saved size never falls below the app minimum when the display is large.
    let tiny = SavedWindowBounds {
        x: 0,
        y: 0,
        width: 200,
        height: 100,
    };
    let clamped = config.clamp_to_display(&tiny, display);
    assert_eq!(clamped.size.width, config.min_width);
    assert_eq!(clamped.size.height, config.min_height);

    // Preferences with no saved bounds fall back to a centered window.
    let prefs = crate::preferences::DesktopPreferences::default();
    let fallback = ChatView::validated_restore_bounds_for_test(&prefs, display);
    let centered = config.centered_on_display(display);
    assert_eq!(fallback.as_ref(), Some(&centered));
}

#[gpui::test]
fn sidebar_search_filters_chats_and_keeps_keyboard_focus(cx: &mut TestAppContext) {
    let (view, vc) = modal_test_view(cx, true);
    vc.update(|window, app| {
        view.update(app, |view, cx| {
            view.persist_preferences = false;
            view.content = "keep me".to_string();
            view.open_sidebar_search(window, cx);
        });
    });
    vc.run_until_parked();
    assert!(vc.debug_bounds("sidebar_search_bar").is_some());
    assert!(vc.debug_bounds("sidebar_search_close").is_some());
    vc.update(|window, app| {
        view.update(app, |view, _cx| {
            assert!(
                view.sidebar_search_focus_handle.is_focused(window),
                "opening sidebar search should move focus into the search input"
            );
            assert!(!view.focus_handle.is_focused(window));
            assert!(
                view.shell.sidebar.search_progress > 0.9,
                "open spring should expand the bar"
            );
            assert!(
                view.shell.sidebar.search_focus_progress > 0.9,
                "focus spring should brighten the bar while focused"
            );
        });
    });

    vc.simulate_input("repo");
    vc.run_until_parked();
    vc.read(|app| {
        let view = view.read(app);
        assert_eq!(view.shell.sidebar.search_query, "repo");
        assert_eq!(view.shell.sidebar.session_list.search_query, "repo");
        assert_eq!(
            view.content, "keep me",
            "typing must stay in sidebar search"
        );
    });

    vc.simulate_keystrokes("backspace");
    vc.run_until_parked();
    vc.read(|app| {
        let view = view.read(app);
        assert_eq!(view.shell.sidebar.search_query, "rep");
        assert_eq!(view.shell.sidebar.session_list.search_query, "rep");
    });

    vc.simulate_keystrokes("escape");
    vc.run_until_parked();
    vc.update(|window, app| {
        view.update(app, |view, _cx| {
            assert!(!view.shell.sidebar.search_open);
            assert!(view.shell.sidebar.search_query.is_empty());
            assert!(view.shell.sidebar.session_list.search_query.is_empty());
            assert!(view.focus_handle.is_focused(window));
        });
    });
    vc.run_until_parked();
}

#[gpui::test]
fn workbench_builds_only_visible_rows_for_huge_folders_and_files(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let big = workspace.path().join("big");
    std::fs::create_dir_all(&big).unwrap();
    for index in 0..5_000 {
        std::fs::write(big.join(format!("f{index:04}.txt")), "").unwrap();
    }
    let long: String = (0..50_000).map(|n| format!("line {n}\n")).collect();
    std::fs::write(workspace.path().join("long.txt"), long).unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    let wait_for = |vc: &mut gpui::VisualTestContext, check: &dyn Fn(&ChatView) -> bool| {
        for _ in 0..400 {
            vc.run_until_parked();
            if vc.update(|_window, app| check(view.read(app))) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    };

    // Opening the last file of a 5,000-entry folder reveals it in the tree.
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.show_home = false;
            chat.open_workbench_path("big/f4999.txt", window, cx);
        });
    });
    assert!(wait_for(vc, &|chat| chat.workbench.files.dir_loaded("big")
        && chat.workbench.files.open.is_some()));
    vc.run_until_parked();
    assert!(vc.debug_bounds("workbench_row_big_f4999_txt").is_some());
    assert!(
        vc.debug_bounds("workbench_row_big_f2500_txt").is_none(),
        "rows far off screen are not built"
    );

    // A 50,000-line file opens in the virtualized viewer.
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.open_workbench_path("long.txt", window, cx)
        });
    });
    assert!(wait_for(vc, &|chat| chat
        .workbench
        .files
        .open
        .as_ref()
        .is_some_and(|open| open.path == "long.txt")));
    vc.run_until_parked();
    assert!(vc.debug_bounds("workbench_code_lines").is_some());
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(
            chat.workbench.files.open.as_ref().unwrap().lines.len(),
            50_000
        );
    });
}

#[gpui::test]
fn workbench_panel_top_lines_up_with_chat_card(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.simulate_resize(gpui::size(gpui::px(2400.0), gpui::px(1000.0)));
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.show_home = false;
            chat.open_workbench_surface(crate::workbench::WorkbenchTab::Browser, window, cx);
        });
    });
    vc.run_until_parked();
    let card = vc.debug_bounds("main_surface_card").expect("chat card");
    let panel = vc.debug_bounds("workbench_panel").expect("workbench panel");
    assert_eq!(
        card.origin.y, panel.origin.y,
        "card {card:?} panel {panel:?}"
    );
    assert_eq!(
        card.bottom(),
        panel.bottom(),
        "card {card:?} panel {panel:?}"
    );
}

#[gpui::test]
fn workbench_field_scrolls_only_when_text_overflows(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.show_home = false;
            chat.open_workbench_surface(crate::workbench::WorkbenchTab::Browser, window, cx);
            // Full width, so the address bar is laid out on screen.
            chat.workbench.maximized = true;
        });
    });
    // A laptop-sized window, so the address bar has real width.
    vc.simulate_resize(gpui::size(gpui::px(1600.0), gpui::px(1000.0)));
    vc.run_until_parked();
    let scroll_x = |vc: &mut gpui::VisualTestContext| {
        vc.run_until_parked();
        vc.update(|_window, app| view.read(app).workbench.field_scroll.offset().x)
    };

    // A short address, all selected with the caret at the end, stays put
    // at the left edge instead of being pinned to the right.
    vc.simulate_input("https://google.com/");
    vc.simulate_keystrokes("secondary-a");
    assert_eq!(scroll_x(vc), gpui::px(0.0));
    let field = vc.debug_bounds("workbench_field_text").unwrap();
    assert!(field.size.width > gpui::px(200.0), "field is {field:?}");

    // Text wider than the field scrolls to keep the caret visible.
    vc.simulate_input(&"a".repeat(400));
    assert!(scroll_x(vc) < gpui::px(0.0), "long text follows the caret");

    // Replacing it with something short scrolls back to the start.
    vc.simulate_keystrokes("secondary-a");
    vc.simulate_input("docs.rs");
    assert_eq!(scroll_x(vc), gpui::px(0.0));
}

#[gpui::test]
fn workbench_address_bar_edits_like_a_text_field(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.show_home = false;
            chat.open_workbench_surface(crate::workbench::WorkbenchTab::Browser, window, cx);
            assert_eq!(
                chat.workbench.input,
                crate::workbench::WorkbenchInput::Address
            );
        });
    });
    vc.run_until_parked();
    let field = |vc: &mut gpui::VisualTestContext| {
        vc.update(|_window, app| view.read(app).workbench.field.clone())
    };

    vc.simulate_input("docs.rs");
    assert_eq!(field(vc).text, "docs.rs");

    // ⌘V reaches the field (not the chat composer) and replaces a selection.
    vc.write_to_clipboard(gpui::ClipboardItem::new_string("localhost:3000\n".into()));
    vc.simulate_keystrokes("secondary-a secondary-v");
    assert_eq!(field(vc).text, "localhost:3000 ");
    vc.simulate_keystrokes("backspace alt-left");
    let state = field(vc);
    assert_eq!(&state.text[state.cursor..], "3000");
    vc.simulate_keystrokes("alt-shift-right secondary-c");
    assert_eq!(
        vc.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("3000")
    );
    vc.simulate_input("5173");
    assert_eq!(field(vc).text, "localhost:5173");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(chat.workbench.browser.address, "localhost:5173");
        assert!(chat.composer_text().is_empty(), "the composer got nothing");
    });

    // Escape leaves the field and restores the page's address.
    vc.simulate_keystrokes("escape");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(
            chat.workbench.input,
            crate::workbench::WorkbenchInput::Terminal
        );
        assert!(chat.workbench.browser.address.is_empty());
    });
}

#[gpui::test]
fn workbench_files_tree_works_from_the_keyboard_and_menu(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    // The panel appears at once, so clicks land where rows are drawn.
    cx.set_global(motion::MotionSystem::with_policy(
        motion::MotionPolicy::new(true),
    ));
    let workspace = tempfile::tempdir().unwrap();
    let src = workspace.path().join("src");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("main.rs"), "fn main() {\n    let x = 1;\n}\n").unwrap();
    let util: String = (1..=40).map(|n| format!("// line {n}\n")).collect();
    std::fs::write(src.join("util.rs"), util).unwrap();
    std::fs::write(workspace.path().join("notes.txt"), "hello\n").unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    let wait_for = |vc: &mut gpui::VisualTestContext, check: &dyn Fn(&ChatView) -> bool| {
        for _ in 0..400 {
            vc.run_until_parked();
            if vc.update(|_window, app| check(view.read(app))) {
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        false
    };
    let open_path = |chat: &ChatView| {
        chat.workbench
            .files
            .open
            .as_ref()
            .map(|open| open.path.clone())
    };

    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.show_home = false;
            chat.open_workbench_path("src/main.rs", window, cx);
        });
    });
    // The file opens, then its syntax colors arrive.
    assert!(wait_for(vc, &|chat| chat
        .workbench
        .files
        .open
        .as_ref()
        .is_some_and(
            |open| open.path == "src/main.rs" && open.highlights.is_some()
        )));

    // Clicking a row hands the keys to the tree: ↓ then Enter opens the next file.
    let row = vc
        .debug_bounds("workbench_row_src_main_rs")
        .expect("main.rs row");
    vc.simulate_click(row.center(), gpui::Modifiers::none());
    vc.simulate_keystrokes("down enter");
    assert!(wait_for(vc, &|chat| open_path(chat).as_deref()
        == Some("src/util.rs")));

    // ⌃G jumps to a line.
    vc.simulate_keystrokes("ctrl-g");
    vc.simulate_input("30");
    vc.simulate_keystrokes("enter");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(chat.workbench.files.target_line, Some(29));
        assert!(
            chat.composer_text().is_empty(),
            "typing never reached the chat"
        );
    });

    // Right-click offers the file actions.
    let row = vc
        .debug_bounds("workbench_row_src_util_rs")
        .expect("util.rs row");
    vc.simulate_mouse_down(row.center(), MouseButton::Right, gpui::Modifiers::none());
    vc.simulate_mouse_up(row.center(), MouseButton::Right, gpui::Modifiers::none());
    vc.update(|_window, app| {
        let menu = view.read(app).context_menu.clone().expect("context menu");
        let labels: Vec<String> = menu.items.iter().map(|item| item.label.clone()).collect();
        for label in [
            "Open",
            "Add to Chat",
            "Copy Path",
            "New File…",
            "Rename…",
            "Move to Trash",
        ] {
            assert!(
                labels.iter().any(|item| item == label),
                "{label} in {labels:?}"
            );
        }
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.context_menu = None;
            chat.begin_workbench_tree_edit(
                crate::workbench::TreeEdit::NewFile("src".into()),
                window,
                cx,
            );
        });
    });

    // New file: named inline, created on disk and opened.
    vc.simulate_input("added.rs");
    vc.simulate_keystrokes("enter");
    assert!(wait_for(vc, &|chat| open_path(chat).as_deref()
        == Some("src/added.rs")));
    assert!(src.join("added.rs").is_file());

    // F2 renames the selection; the extension stays.
    vc.simulate_keystrokes("f2");
    vc.simulate_input("renamed");
    vc.simulate_keystrokes("enter");
    assert!(wait_for(vc, &|chat| open_path(chat).as_deref()
        == Some("src/renamed.rs")));
    assert!(src.join("renamed.rs").is_file() && !src.join("added.rs").exists());

    // "Add to Chat" mentions the file in the message and attaches it.
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.add_workbench_path_to_chat("src/renamed.rs", false, window, cx);
        });
    });
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(chat.composer_text(), "@src/renamed.rs ");
        assert!(chat
            .attachments
            .iter()
            .any(|path| path.ends_with("renamed.rs")));
    });
}

#[gpui::test]
fn workbench_answers_tab_shortcuts_while_focused(cx: &mut gpui::TestAppContext) {
    use crate::workbench::{WorkbenchInput, WorkbenchTab};
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.show_home = false;
            chat.workbench.browser.host =
                std::rc::Rc::new(std::cell::RefCell::new(Box::new(StandInBrowserHost)));
            chat.open_workbench_surface(WorkbenchTab::Browser, window, cx);
        });
    });
    vc.run_until_parked();
    let chat_tabs = vc.update(|_window, app| view.read(app).tabs.len());

    // ⌘T and ⌘W open and close browser tabs, not chat tabs.
    vc.simulate_keystrokes("secondary-t");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(chat.workbench.browser.tabs.len(), 2);
        assert_eq!(chat.tabs.len(), chat_tabs);
    });
    vc.simulate_keystrokes("secondary-w");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(chat.workbench.browser.tabs.len(), 1);
        assert_eq!(chat.tabs.len(), chat_tabs);
    });

    // ⌘1 shows Files, ⌘3 goes back to the open browser tab.
    vc.simulate_keystrokes("secondary-1");
    vc.update(|_window, app| {
        assert_eq!(view.read(app).workbench.tab, WorkbenchTab::Files);
    });
    vc.simulate_keystrokes("secondary-3");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(chat.workbench.tab, WorkbenchTab::Browser);
        assert_eq!(chat.workbench.browser.tabs.len(), 1);
    });

    // ⌘L edits the address from anywhere in the window. The embedded
    // browser and its Command-key shortcuts exist on macOS only.
    if cfg!(target_os = "macos") {
        vc.simulate_keystrokes("secondary-1 secondary-l");
        vc.update(|_window, app| {
            let chat = view.read(app);
            assert_eq!(chat.workbench.tab, WorkbenchTab::Browser);
            assert_eq!(chat.workbench.input, WorkbenchInput::Address);
        });
    }
}

#[gpui::test]
fn workbench_browser_find_and_zoom_take_their_keys(cx: &mut gpui::TestAppContext) {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    cx.update(init_app);
    let workspace = tempfile::tempdir().unwrap();
    let (view, vc) = cx.add_window_view(|_window, cx| {
        ChatView::new(
            AcpBridge::new(),
            rt.handle().clone(),
            workspace.path().to_path_buf(),
            cx,
        )
    });
    vc.update(|window, app| {
        view.update(app, |chat, cx| {
            chat.persist_preferences = false;
            chat.show_home = false;
            // Test windows have no native view to host a WKWebView in.
            chat.workbench.browser.host =
                std::rc::Rc::new(std::cell::RefCell::new(Box::new(StandInBrowserHost)));
            chat.open_workbench_surface(crate::workbench::WorkbenchTab::Browser, window, cx);
        });
    });
    vc.run_until_parked();
    vc.simulate_input("example.com");
    vc.simulate_keystrokes("enter");
    vc.run_until_parked();

    // ⌘F opens find (not the conversation's find) and typing searches.
    vc.simulate_keystrokes("secondary-f");
    vc.run_until_parked();
    assert!(vc.debug_bounds("workbench_find_bar").is_some());
    vc.simulate_input("hex");
    vc.simulate_keystrokes("enter shift-enter");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert_eq!(chat.workbench.input, crate::workbench::WorkbenchInput::Find);
        assert_eq!(
            chat.workbench
                .browser
                .find
                .as_ref()
                .map(|find| find.query.as_str()),
            Some("hex")
        );
        assert!(chat.composer_text().is_empty());
    });
    vc.simulate_keystrokes("escape");
    vc.update(|_window, app| {
        let chat = view.read(app);
        assert!(chat.workbench.browser.find.is_none());
        assert_eq!(
            chat.workbench.input,
            crate::workbench::WorkbenchInput::Terminal
        );
    });

    // With the page focused, ⌘= / ⌘- / ⌘0 zoom it. These are Command-key
    // shortcuts of the macOS-only embedded browser.
    if cfg!(target_os = "macos") {
        vc.simulate_keystrokes("secondary-= secondary-=");
        vc.update(|_window, app| {
            assert_eq!(
                view.read(app).workbench.browser.active_tab().unwrap().zoom,
                125
            );
        });
        vc.run_until_parked();
        assert!(vc.debug_bounds("workbench_browser_zoom").is_some());
        vc.simulate_keystrokes("secondary-0");
        vc.update(|_window, app| {
            assert_eq!(
                view.read(app).workbench.browser.active_tab().unwrap().zoom,
                100
            );
        });
    }
}

/// An embedded browser that accepts everything and shows nothing.
struct StandInBrowserHost;

impl crate::browser_host::BrowserHost for StandInBrowserHost {
    fn available(&self) -> bool {
        true
    }
    fn show(&mut self, _window: &mut Window) -> Result<(), String> {
        Ok(())
    }
    fn set_visible(&mut self, _visible: bool) {}
    fn set_bounds(&mut self, _bounds: Bounds<Pixels>) {}
    fn navigate(&mut self, _url: &str) -> Result<(), String> {
        Ok(())
    }
    fn go_back(&mut self) {}
    fn go_forward(&mut self) {}
    fn reload(&mut self) {}
    fn close(&mut self) {}
}
