use super::*;

impl ChatView {
    // ------------------------------------------------------------------
    // Sessions
    // ------------------------------------------------------------------

    pub(super) fn begin_session_navigation(&mut self) -> u64 {
        if self.show_teams {
            self.persist_team_selection();
        }
        if self.show_notebooks {
            self.persist_active_notebook();
        }
        self.show_teams = false;
        self.shell.sidebar.team_active = false;
        self.show_notebooks = false;
        self.shell.sidebar.notebooks_active = false;
        self.show_extensions = false;
        self.shell.sidebar.extensions_active = false;
        self.show_tasks = false;
        self.shell.sidebar.tasks_active = false;
        self.session_load_generation = self.session_load_generation.wrapping_add(1);
        self.model_picker_generation = self.model_picker_generation.wrapping_add(1);
        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        self.shell
            .modal_queue
            .retain(|modal| !matches!(modal, ActiveModal::ModelPicker(_)));
        if matches!(self.shell.active_modal, ActiveModal::ModelPicker(_)) {
            self.shell.dismiss_modal();
        }
        self.session_load_generation
    }

    pub(super) fn capture_session_transition(&self, visible: bool) -> SessionTransition {
        let has_conversation = self.shell.feed.messages.iter().any(|item| {
            matches!(
                item.as_ref(),
                MessageItem::User(_)
                    | MessageItem::Assistant(_)
                    | MessageItem::Approval(_)
                    | MessageItem::Clarify(_)
                    | MessageItem::PlanArtifact(_)
            )
        });
        SessionTransition {
            outgoing: (visible && has_conversation)
                .then(|| self.shell.feed.snapshot_without_entrances()),
        }
    }

    pub(super) fn session_motion_layers(
        &mut self,
        cx: &Context<Self>,
    ) -> (motion::RevealMotion, motion::RevealMotion) {
        let owner = cx.entity().entity_id();
        if self.session_incoming_motion.is_none() {
            self.session_incoming_motion = Some(motion::RevealMotion::for_identity(
                owner,
                "session_transition",
                "incoming",
            ));
        }
        if self.session_outgoing_motion.is_none() {
            self.session_outgoing_motion = Some(motion::RevealMotion::for_identity(
                owner,
                "session_transition",
                "outgoing",
            ));
        }
        (
            self.session_incoming_motion
                .expect("incoming layer initialized"),
            self.session_outgoing_motion
                .expect("outgoing layer initialized"),
        )
    }

    pub(super) fn clear_session_transition(&mut self, cx: &mut Context<Self>) {
        if let Some(motion) = self.session_incoming_motion.take() {
            motion.remove(cx);
        }
        if let Some(motion) = self.session_outgoing_motion.take() {
            motion.remove(cx);
        }
        self.pending_session_transition = None;
        self.deferred_session_transition = None;
        self.outgoing_session_feed = None;
        self.outgoing_feed_list.reset(0);
    }

    pub(super) fn sync_session_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(transition) = self.pending_session_transition.take() {
            let (mut incoming, mut outgoing) = self.session_motion_layers(cx);
            let has_outgoing =
                transition.outgoing.is_some() || self.outgoing_session_feed.is_some();
            if transition.outgoing.is_some() && self.outgoing_session_feed.is_some() {
                std::mem::swap(
                    &mut self.session_incoming_motion,
                    &mut self.session_outgoing_motion,
                );
                (incoming, outgoing) = self.session_motion_layers(cx);
            }
            if let Some(feed) = transition.outgoing {
                self.outgoing_feed_list.reset(feed.len());
                self.outgoing_session_feed = Some(feed);
                outgoing.exit(window, cx);
            } else if let Some(motion) = self.session_outgoing_motion {
                motion.exit(window, cx);
            }
            if has_outgoing {
                incoming.enter(window, cx);
            } else {
                incoming.ensure(window, cx, 1.0);
            }
        }

        if let Some(motion) = self.session_outgoing_motion {
            let settled = motion::MotionSystem::is_settled(&*cx, motion.spatial)
                && motion::MotionSystem::is_settled(&*cx, motion.opacity);
            if settled && !motion.values(&*cx).is_visible() {
                motion.remove(cx);
                self.session_outgoing_motion = None;
                self.outgoing_session_feed = None;
                self.outgoing_feed_list.reset(0);
            }
        }
        if self.outgoing_session_feed.is_none() {
            if let Some(motion) = self.session_incoming_motion {
                if motion::MotionSystem::is_settled(&*cx, motion.spatial)
                    && motion::MotionSystem::is_settled(&*cx, motion.opacity)
                {
                    motion.remove(cx);
                    self.session_incoming_motion = None;
                }
            }
        }
    }

    pub(super) fn home_glide_key(cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity_id(), "home_chat_glide")
    }

    pub(super) fn home_chrome_key(cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity_id(), "home_chat_chrome")
    }

    pub(super) fn trigger_home_to_chat_transition(&mut self) {
        self.home_transition_dir = Some(HomeTransitionDir::ToChat);
        self.home_transition_needs_start = true;
        self.transition_session_height.set(None);
    }

    pub(super) fn trigger_chat_to_home_transition(&mut self) {
        self.skip_hero_entrance = true;
        self.home_transition_dir = Some(HomeTransitionDir::ToHome);
        self.home_transition_needs_start = true;
    }

    pub(super) fn sync_home_transition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let glide = Self::home_glide_key(cx);
        let chrome = Self::home_chrome_key(cx);
        if self.home_transition_needs_start {
            self.home_transition_needs_start = false;
            match self.home_transition_dir {
                Some(HomeTransitionDir::ToChat) => {
                    if !motion::MotionSystem::has(&*cx, glide) {
                        motion::MotionSystem::snap(window, cx, glide, 0.0, motion::SMOOTH);
                    }
                    motion::MotionSystem::snap(window, cx, chrome, 0.0, motion::SNAPPY);
                    motion::MotionSystem::set_target(window, cx, glide, 1.0, motion::SMOOTH);
                    motion::MotionSystem::set_opacity_target(
                        window,
                        cx,
                        chrome,
                        1.0,
                        motion::SNAPPY,
                    );
                }
                Some(HomeTransitionDir::ToHome) => {
                    if !motion::MotionSystem::has(&*cx, glide) {
                        motion::MotionSystem::snap(window, cx, glide, 1.0, motion::SMOOTH);
                    }
                    motion::MotionSystem::snap(window, cx, chrome, 0.0, motion::SNAPPY);
                    motion::MotionSystem::set_target(window, cx, glide, 0.0, motion::SMOOTH);
                    motion::MotionSystem::set_opacity_target(
                        window,
                        cx,
                        chrome,
                        1.0,
                        motion::SNAPPY,
                    );
                }
                None => {}
            }
        }
        if self.home_transition_dir.is_some()
            && motion::MotionSystem::is_settled(&*cx, glide)
            && motion::MotionSystem::is_settled(&*cx, chrome)
        {
            motion::MotionSystem::remove(cx, glide);
            motion::MotionSystem::remove(cx, chrome);
            self.home_transition_dir = None;
        }
    }

    pub(super) fn harness_transition_key(cx: &Context<Self>) -> motion::SpringKey {
        motion::SpringKey::new(cx.entity_id(), "harness_hero_transition")
    }

    pub(super) fn begin_harness_transition(
        &mut self,
        from_id: String,
        from_name: String,
        from_theme: HermesTheme,
    ) {
        let to_id = self.harness.active_id().as_str().to_string();
        if from_id == to_id {
            return;
        }
        let to_name = self.harness.active_instance_name();
        let to_theme = self.configured_extension_theme();
        self.harness_transition = Some(HarnessTransitionState {
            from_id,
            from_name,
            to_id,
            to_name,
            from_theme: from_theme.clone(),
            to_theme,
            active_theme: from_theme,
            needs_start: true,
            progress: 0.0,
        });
    }

    pub(super) fn sync_harness_transition_motion(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> HermesTheme {
        let key = Self::harness_transition_key(cx);
        let reduced = motion::MotionSystem::is_reduced(cx);
        let preset = if reduced {
            motion::SNAPPY.with_duration(0.20)
        } else {
            motion::SMOOTH.with_duration(0.45)
        };
        let Some(tr) = self.harness_transition.as_mut() else {
            return HermesTheme::get(cx).clone();
        };
        if tr.needs_start {
            tr.needs_start = false;
            motion::MotionSystem::snap(window, cx, key, 0.0, preset);
            motion::MotionSystem::set_target(window, cx, key, 1.0, preset);
        }
        let p = motion::MotionSystem::value_or(cx, key, 1.0).clamp(0.0, 1.0);
        tr.progress = p;
        let color_p = (p / 0.72).clamp(0.0, 1.0);
        let eased_color = color_p * color_p * (3.0 - 2.0 * color_p);
        let live_theme = HermesTheme::lerp(&tr.from_theme, &tr.to_theme, eased_color);
        tr.active_theme = live_theme.clone();
        if motion::MotionSystem::is_settled(&*cx, key) || p >= 0.999 {
            let final_theme = tr.to_theme.clone();
            motion::MotionSystem::remove(cx, key);
            self.harness_transition = None;
            self.skip_hero_entrance = true;
            return final_theme;
        }
        live_theme
    }

    pub(super) fn force_feed_resync(&mut self) {
        self.feed_synced_count = usize::MAX;
        self.feed_scroll_target = None;
        self.feed_scrolled_up
            .store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// Restores the feed scroll row captured for the incoming session (P1.6).
    /// Applied after the next feed sync, because a `reset` clears the offset.
    pub(super) fn restore_feed_scroll_row(&mut self, row: Option<usize>) {
        self.force_feed_resync();
        self.feed_scroll_target = row;
    }

    pub(super) fn session_is_tab_open(&self, session_id: &str) -> bool {
        self.tabs
            .iter()
            .any(|tab| matches!(tab, BrowserTab::Session { session_id: id } if id == session_id))
    }

    pub(super) fn cached_session_exists(&self, session_id: &str) -> bool {
        self.tab_sessions.contains_key(session_id) || self.sessions.peek(session_id).is_some()
    }

    pub(super) fn cached_session_peek(&self, session_id: &str) -> Option<&SessionState> {
        self.tab_sessions
            .get(session_id)
            .or_else(|| self.sessions.peek(session_id))
    }

    pub(super) fn cached_session_mut_parts<'a>(
        tab_sessions: &'a mut HashMap<String, SessionState>,
        sessions: &'a mut lru::LruCache<String, SessionState>,
        session_id: &str,
    ) -> Option<&'a mut SessionState> {
        if let Some(state) = tab_sessions.get_mut(session_id) {
            Some(state)
        } else {
            sessions.get_mut(session_id)
        }
    }

    pub(super) fn cached_session_mut(&mut self, session_id: &str) -> Option<&mut SessionState> {
        Self::cached_session_mut_parts(&mut self.tab_sessions, &mut self.sessions, session_id)
    }

    pub(super) fn pop_cached_session(&mut self, session_id: &str) -> Option<SessionState> {
        self.tab_sessions
            .remove(session_id)
            .or_else(|| self.sessions.pop(session_id))
    }

    pub(super) fn sync_sidebar_agent_pill(&mut self) {
        self.shell.sidebar.active_agent_name = self.harness.active_instance_name();
        self.shell.sidebar.active_agent_id = self.harness.active_id().as_str().to_string();
        self.shell.sidebar.session_list.set_harness_filter(Some(
            self.harness
                .agent_key_for_instance(self.harness.active_id()),
        ));
    }

    pub(super) fn upsert_session_tab(&mut self, session_id: String, force_new_tab: bool) {
        if let Some(existing) = self.tabs.iter().position(
            |tab| matches!(tab, BrowserTab::Session { session_id: id } if id == &session_id),
        ) {
            self.active_tab_index = existing;
            self.unread_tabs.remove(&session_id);
            return;
        }
        if !force_new_tab {
            if let Some(tab) = self.tabs.get_mut(self.active_tab_index) {
                if let BrowserTab::Session {
                    session_id: replaced,
                } = tab
                {
                    let replaced = replaced.clone();
                    self.unread_tabs.remove(&replaced);
                    if let Some(state) = self.tab_sessions.remove(&replaced) {
                        self.sessions.put(replaced, state);
                    }
                }
                *tab = BrowserTab::Session {
                    session_id: session_id.clone(),
                };
                self.unread_tabs.remove(&session_id);
                return;
            }
        }
        let insert_at = if self.tabs.is_empty() {
            0
        } else {
            (self.active_tab_index + 1).min(self.tabs.len())
        };
        self.tabs.insert(
            insert_at,
            BrowserTab::Session {
                session_id: session_id.clone(),
            },
        );
        self.active_tab_index = insert_at;
        self.unread_tabs.remove(&session_id);
    }

    pub(super) fn save_active_session(&mut self) {
        if let Some(current) = self.shell.active_session_id.clone() {
            let feed = std::mem::take(&mut self.shell.feed);
            let draft = self.content.clone();
            let attachments = self.attachments.clone();
            let scroll_row = self
                .feed_scroll_target
                .take()
                .unwrap_or_else(|| self.feed_list.logical_scroll_top().item_ix);
            let state = SessionState {
                feed,
                draft,
                attachments,
                model_id: self.model_id.clone(),
                current_model: self.current_model.clone(),
                current_provider: self.current_provider.clone(),
                mode: self.session_mode,
                planning: std::mem::take(&mut self.planning),
                scroll_row: Some(scroll_row),
            };
            if self.session_is_tab_open(&current) {
                self.sessions.pop(&current);
                self.tab_sessions.insert(current, state);
            } else {
                self.sessions.put(current, state);
            }
        }
    }

    /// Deferred planning slot for a session that is neither active nor cached.
    /// Past the cap, snapshots whose turn already finished are dropped so a
    /// long run of background sessions cannot accumulate drained plan artifacts.
    pub(super) fn deferred_planning(&mut self, session_id: &str) -> &mut DeferredPlanning {
        if self.pending_planning.len() >= PENDING_PLANNING_CAP
            && !self.pending_planning.contains_key(session_id)
        {
            self.pending_planning
                .retain(|pending_id, _| self.running_turns.contains(pending_id));
        }
        self.pending_planning
            .entry(session_id.to_string())
            .or_default()
    }

    pub(super) fn adopt_planning_updates(&mut self, session_id: &str) {
        let deferred = self.pending_planning.remove(session_id).unwrap_or_default();
        self.planning = deferred.state;
        self.todos_expanded = default_todos_expanded(&self.planning.todos);
        for plan in deferred.plans {
            self.shell
                .feed
                .add_plan_artifact(PlanArtifactCard::new(plan));
        }
        for card in deferred.clarify_history {
            self.shell.feed.add_clarify_card(card);
        }
    }

    pub(super) fn adopt_session(
        &mut self,
        resp: SessionNewResponse,
        opens_view: bool,
        cx: &mut Context<Self>,
    ) {
        self.find.reset();
        self.begin_session_navigation();
        self.deferred_session_transition = None;
        self.pending_session_transition = Some(self.capture_session_transition(!self.show_home));
        self.save_active_session();
        let id = resp.session_id.clone();
        // Route this UI session to the harness instance that owns it; only
        // harnesses that advertise resume may claim it.
        if self.harness.resume_target(&id).is_none() {
            // The HEX bridge created this session, so it owns the routing
            // entry no matter which agent the switcher has active.
            self.harness
                .record_session_on(&hex_harness::HarnessInstanceId::hex(), &id, &id, true);
        }
        self.shell.feed = MessageFeed::new();
        self.force_feed_resync();
        self.adopt_planning_updates(&id);
        self.reset_editor(cx);
        self.shell.sidebar.add_session(
            SessionItem::new(id.clone(), "New Chat")
                .with_model(resp.model.clone())
                .with_cwd(resp.cwd.clone())
                .with_owner_agent(self.harness.agent_key_for_session(&id)),
        );
        if opens_view {
            self.upsert_session_tab(id.clone(), false);
        }
        self.shell.select_session(id);
        let provider =
            self.provider_for_model(&resp.model, resp.provider.clone().unwrap_or_default());
        self.update_model_identity(resp.model.clone(), provider);
        // A Home slash command selects the mode before the session exists.
        let home_mode = self.pending_home_prompt.as_ref().map(|_| self.session_mode);
        self.session_mode = home_mode.unwrap_or_else(|| resp.mode.unwrap_or(SessionMode::Agent));
        if self.session_mode != SessionMode::Chat {
            self.last_project_mode = self.session_mode;
        }
        self.home_connection_error = None;
        let was_home = self.show_home;
        let home_prompt = self.pending_home_prompt.take();
        if let Some(text) = home_prompt {
            self.show_home = false;
            self.shell.sidebar.collapse_projects_except(
                (!resp.cwd.trim().is_empty()).then_some(resp.cwd.as_str()),
            );
            if was_home {
                self.trigger_home_to_chat_transition();
            }
            self.submit_text(text, cx);
        } else if opens_view {
            self.show_home = false;
            self.shell.sidebar.collapse_projects_except(
                (!resp.cwd.trim().is_empty()).then_some(resp.cwd.as_str()),
            );
            if was_home {
                self.trigger_home_to_chat_transition();
            }
        }
        self.sync_transport_state();
        cx.notify();
    }

    /// Adopt a session restored from durable backend history (B28 / resume).
    pub(super) fn adopt_loaded_session(
        &mut self,
        load: PagedSessionLoad,
        feed: MessageFeed,
        open_in_new_tab: bool,
        cx: &mut Context<Self>,
    ) {
        self.find.reset();
        self.begin_session_navigation();
        let transition = self
            .deferred_session_transition
            .take()
            .unwrap_or_else(|| self.capture_session_transition(!self.show_home));
        self.pending_session_transition = Some(transition);
        self.save_active_session();
        let id = load.session_id.clone();
        // A resumed session keeps its routing entry on its owning harness;
        // a legacy session loaded from the HEX bridge belongs to HEX, not
        // to whichever agent the switcher has active.
        if self.harness.resume_target(&id).is_none() {
            self.harness
                .record_session_on(&hex_harness::HarnessInstanceId::hex(), &id, &id, true);
        }
        self.mark_turn_finished(&id);
        self.turn_assistants.remove(&id);
        self.shell.feed = feed;
        self.force_feed_resync();
        self.adopt_planning_updates(&id);
        self.reset_editor(cx);
        let existing = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|session| session.id == id)
            .cloned();
        let needs_inferred_title = existing
            .as_ref()
            .map(|session| {
                !session.title_is_explicit && is_placeholder_session_title(&session.title)
            })
            .unwrap_or(true);
        let title_is_explicit = existing
            .as_ref()
            .map(|session| session.title_is_explicit)
            .unwrap_or(false);
        let prompted_title = self
            .shell
            .feed
            .messages
            .iter()
            .find_map(|m| match m.as_ref() {
                MessageItem::User(u) => Some(u.content.clone()),
                _ => None,
            })
            .map(|text| session_title_from_prompt(&text))
            .filter(|title| title != "Untitled chat");
        let title = existing
            .as_ref()
            .map(|session| session.title.clone())
            .filter(|title| !title.trim().is_empty() && !is_placeholder_session_title(title))
            .or_else(|| prompted_title.clone())
            .unwrap_or_else(|| "Untitled chat".to_string());
        let mut item = existing.unwrap_or_else(|| {
            SessionItem::with_optional_timestamps(id.clone(), title.clone(), None, None)
        });
        item.title = title;
        item.title_is_explicit = title_is_explicit;
        item.model_name = Some(load.model.clone());
        item.cwd = if load.cwd.trim().is_empty() {
            None
        } else {
            Some(load.cwd.clone())
        };
        item.message_count = item.message_count.max(load.page.history_count);
        item.owner_agent = Some(self.harness.agent_key_for_session(&id));
        self.shell.sidebar.add_session(item);
        self.upsert_session_tab(id.clone(), open_in_new_tab);
        self.shell.select_session(id.clone());
        let loaded_cwd = (!load.cwd.trim().is_empty()).then_some(load.cwd.as_str());
        self.shell.sidebar.collapse_projects_except(loaded_cwd);
        self.reset_context_usage();
        self.restore_draft(&id, cx);
        if needs_inferred_title {
            if let Some(inferred_title) = prompted_title {
                self.pending_inferred_session_titles
                    .insert(id.clone(), inferred_title.clone());
                if self.title_hydration_in_flight.insert(id.clone()) {
                    self.pending_inferred_session_titles.remove(&id);
                    self.title_hydration_attempted.insert(id.clone());
                    self.persist_inferred_session_title(&id, inferred_title, cx);
                }
            }
        }
        self.update_model_identity(load.model.clone(), String::new());
        self.session_mode = load.mode.unwrap_or(SessionMode::Agent);
        if self.session_mode != SessionMode::Chat {
            self.last_project_mode = self.session_mode;
        }
        self.request_model_identity(cx);
        self.sync_transport_state();
        cx.notify();
    }

    pub(super) fn switch_session(&mut self, id: String, cx: &mut Context<Self>) {
        self.switch_session_tab(id, false, cx);
    }

    pub(super) fn switch_session_tab(
        &mut self,
        id: String,
        open_in_new_tab: bool,
        cx: &mut Context<Self>,
    ) {
        if self.creating_session {
            return;
        }
        self.pending_edit_resend = None;
        self.find.reset();
        self.show_tab_overview = false;
        if self.shell.active_session_id.as_deref() == Some(id.as_str()) {
            if self.show_teams {
                self.close_teams(cx);
            }
            if self.show_notebooks {
                self.close_notebooks(cx);
            }
            if self.show_extensions {
                self.close_extensions(cx);
            }
            if self.show_tasks {
                self.close_tasks(cx);
            }
            return;
        }
        let target_cwd = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .find(|s| s.id == id)
            .and_then(|s| s.cwd.clone());
        let Some(target_cwd) = target_cwd.map(Some).or_else(|| {
            self.shell
                .sidebar
                .session_list
                .sessions
                .iter()
                .any(|s| s.id == id)
                .then_some(None)
        }) else {
            return;
        };
        if let Some(cwd) = target_cwd
            .as_deref()
            .map(str::trim)
            .filter(|c| !c.is_empty())
        {
            let cwd_path = PathBuf::from(cwd);
            if cwd_path != self.workspace && cwd_path.is_dir() {
                self.apply_active_workspace(cwd_path, cx);
                if self.running_turns.is_empty() && self.bridge.is_connected() {
                    let bridge = self.bridge.clone();
                    let rt = self.rt.clone();
                    let path_owned = cwd.to_string();
                    rt.spawn(async move {
                        let _ = bridge.project_switch(&path_owned).await;
                    });
                }
            }
        }
        let was_home = self.show_home;
        let transition = self.capture_session_transition(!was_home);
        self.show_home = false;
        self.shell
            .sidebar
            .collapse_projects_except(target_cwd.as_deref());
        let generation = self.begin_session_navigation();
        if let Some(SessionState {
            feed,
            draft,
            attachments,
            model_id,
            current_model,
            current_provider,
            mode,
            planning,
            scroll_row,
        }) = self.pop_cached_session(&id)
        {
            if was_home {
                self.trigger_home_to_chat_transition();
            }
            self.pending_session_transition = Some(transition);
            self.save_active_session();
            self.clear_attachment_motion(cx);
            self.shell.feed = feed;
            self.restore_feed_scroll_row(scroll_row);
            self.set_editor_content(draft, cx);
            self.attachments = attachments;
            self.current_model = current_model;
            self.model_id = model_id;
            self.current_provider = current_provider;
            self.session_mode = mode;
            self.glow_mode_from = mode;
            self.glow_mode_to = mode;
            self.glow_from_color = None;
            self.mode_text_from = mode;
            self.mode_text_to = mode;
            self.composer_bloom_gen = 0;
            self.planning = planning;
            self.todos_expanded = default_todos_expanded(&self.planning.todos);
            self.update_model_identity(self.current_model.clone(), self.current_provider.clone());
            self.upsert_session_tab(id.clone(), open_in_new_tab);
            self.shell.select_session(id.clone());
            self.reset_context_usage();
            self.restore_draft(&id, cx);
            self.drain_prompt_queue(&id, cx);
            self.sync_transport_state();
            self.request_model_identity(cx);
            cx.notify();
            return;
        }
        // Never hydrated in this process: resume from durable backend history
        // or the owning non-HEX harness adapter.
        if !self.harness.is_hex_session(&id) {
            let adapter = self.harness.adapter_for_session(&id);
            if !adapter.capabilities().session_resume || self.harness.needs_transcript_replay(&id) {
                self.show_home = was_home;
                self.shell.feed.add_system_notice(format!(
                    "{} cannot resume this session after restart — start a new session to continue.",
                    adapter.instance().name
                ));
                cx.notify();
                return;
            }
            let native_id = self
                .harness
                .resume_target(&id)
                .map(|entry| entry.native_session_id)
                .unwrap_or_else(|| id.clone());
            if was_home {
                self.trigger_home_to_chat_transition();
            }
            self.deferred_session_transition = Some(transition);
            let rt = self.rt.clone();
            let workspace = self.workspace.clone();
            let instance_name = adapter.instance().name.clone();
            let ui_id = id.clone();
            cx.spawn(async move |this, cx| {
                let res = rt
                    .spawn(async move {
                        if !adapter.is_connected() {
                            adapter.connect(&workspace).await?;
                        }
                        adapter.load_session(&native_id).await
                    })
                    .await;
                this.update(cx, |view, cx| {
                    if view.session_load_generation != generation {
                        return;
                    }
                    match res {
                        Ok(Ok(_session)) => {
                            view.deferred_session_transition = None;
                            view.save_active_session();
                            view.shell.feed = MessageFeed::new();
                            view.force_feed_resync();
                            view.adopt_planning_updates(&ui_id);
                            view.reset_editor(cx);
                            view.upsert_session_tab(ui_id.clone(), open_in_new_tab);
                            view.shell.select_session(ui_id.clone());
                            view.reset_context_usage();
                            view.update_model_identity(String::new(), instance_name);
                            view.restore_draft(&ui_id, cx);
                            view.show_home = false;
                            view.sync_transport_state();
                            cx.notify();
                        }
                        Ok(Err(err)) => {
                            view.deferred_session_transition = None;
                            view.shell.feed.add_system_notice(format!(
                                "Could not resume session {ui_id}: {}",
                                err.detail()
                            ));
                            cx.notify();
                        }
                        Err(err) => {
                            view.deferred_session_transition = None;
                            view.shell.feed.add_system_notice(format!(
                                "Could not resume session {ui_id}: {err}"
                            ));
                            cx.notify();
                        }
                    }
                })
                .ok();
            })
            .detach();
            return;
        }
        if !self.bridge.is_connected() {
            self.show_home = was_home;
            let message =
                "Not connected to the HEX runtime — cannot resume that session.".to_string();
            if was_home {
                self.home_connection_error = Some(message.clone());
            }
            self.shell.feed.add_system_notice(message);
            cx.notify();
            return;
        }
        if was_home {
            self.trigger_home_to_chat_transition();
        }
        self.deferred_session_transition = Some(transition);
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let sid = id.clone();
        cx.spawn(async move |this, cx| {
            let b = bridge.clone();
            let loaded = rt
                .spawn(async move { b.load_session_paged(&sid).await })
                .await;
            let restored = match loaded {
                Ok(Ok(load)) => {
                    let feed = build_restored_feed(&bridge, &rt, &load).await;
                    Some((load, feed))
                }
                _ => None,
            };
            this.update(cx, |view, cx| {
                if view.session_load_generation != generation {
                    return;
                }
                match restored {
                    Some((load, feed)) => {
                        view.adopt_loaded_session(load, feed, open_in_new_tab, cx)
                    }
                    None => {
                        view.deferred_session_transition = None;
                        view.shell.feed.add_system_notice(format!(
                            "Could not resume session {id}: durable history was unavailable."
                        ));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// Phase 2: full Home / start screen — h60 top bar (panel toggle, search,
    /// bell, settings), centered column with the rising ASCII logo and glowing
    /// prompt card, the Continue list of recent sessions (running dots, Review
    /// chips, compact times). Submitting a prompt requests a new session
    /// (adopted on creation) and opens it.
    pub(super) fn render_home(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let workspace_bounds = Rc::clone(&self.home_workspace_bounds);
        let content = self.render_home_inner(theme, window, cx, true, 1.0, 0.0, 1.0, 0.0, 1.0);
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .on_children_prepainted(move |children, _window, _cx| {
                if let Some(&bounds) = children.first() {
                    workspace_bounds.set(Some(bounds));
                }
            })
            .child(content)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_home_inner(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
        include_composer: bool,
        logo_opacity: f32,
        logo_offset_y: f32,
        continue_opacity: f32,
        continue_offset_y: f32,
        dock_opacity: f32,
    ) -> Div {
        let reduced = motion::MotionSystem::is_reduced(cx);
        // Continue list: up to 3 most recent real sessions by default (with a
        // `+ x more` / `Show less` toggle for the rest), synced with running
        // and Review state by sync_sidebar_live_state each frame.
        let now = chrono::Utc::now();
        let workspace = self.shell.sidebar.workspace_name.as_str();
        let pending_sessions = &self.shell.sidebar.review_sessions;
        let (rows, total_recent, hidden_recent) = {
            let mut recent: Vec<_> = self
                .shell
                .sidebar
                .session_list
                .sessions
                .iter()
                .filter(|s| !s.is_archived)
                .filter(|s| self.shell.sidebar.session_list.harness_allows(s))
                .collect();
            let total = recent.len();
            let limit = home::continue_visible_count(total, self.home_continue_expanded);
            let cmp_session =
                |a: &&crate::ui::session_list::SessionItem,
                 b: &&crate::ui::session_list::SessionItem| {
                    b.is_pinned
                        .cmp(&a.is_pinned)
                        .then_with(|| b.effective_timestamp().cmp(&a.effective_timestamp()))
                        .then_with(|| a.id.cmp(&b.id))
                };
            if limit < total && limit > 0 {
                recent.select_nth_unstable_by(limit, cmp_session);
                recent[..limit].sort_by(cmp_session);
            } else {
                recent.sort_by(cmp_session);
            }
            // What "+ N more" reveals (never more than the expanded cap shows).
            let hidden = home::continue_visible_count(total, true).saturating_sub(limit);
            let rows: Vec<ContinueRow> = recent
                .into_iter()
                .take(limit)
                .map(|s| ContinueRow {
                    id: s.id.clone(),
                    title: s.title.clone(),
                    relative_time: s.compact_relative_time(now),
                    is_cloud: s.is_cloud,
                    project: s.project_name().map(str::to_string).unwrap_or_else(|| {
                        if s.cwd.as_deref().unwrap_or("").trim().is_empty() {
                            "Chat".to_string()
                        } else {
                            workspace.to_string()
                        }
                    }),
                    running: self.running_turns.contains(&s.id),
                    pending_review: pending_sessions.contains(&s.id),
                })
                .collect();
            (rows, total, hidden)
        };
        let show_continue_toggle = hidden_recent > 0
            || (self.home_continue_expanded && total_recent > home::CONTINUE_DEFAULT_LIMIT);
        let show_search_all =
            self.home_continue_expanded && total_recent > home::CONTINUE_EXPANDED_LIMIT;

        let (dock_retract, dock_visible) = self.home_dock_retract_state(cx);
        let effective_dock_opacity = (dock_opacity * dock_retract).clamp(0.0, 1.0);
        let dock_interactive = dock_retract > 0.02;
        let dock_mt = -14.0 - (1.0 - dock_retract) * 38.0;

        let project_pill_bounds = Rc::clone(&self.project_pill_bounds);
        let home_dock = if dock_visible {
            let has_proj = self.shell.sidebar.has_active_project;
            let project_label = if has_proj {
                self.shell.sidebar.workspace_name.clone()
            } else {
                "Choose project".to_string()
            };
            let raw_branch = self.shell.sidebar.git_branch.trim();
            let has_branch =
                has_proj && !raw_branch.is_empty() && raw_branch != "…" && raw_branch != "no git";
            let branch_label = if !has_proj {
                "No branch".to_string()
            } else if raw_branch == "…" {
                "…".to_string()
            } else if raw_branch.is_empty() || raw_branch == "no git" {
                "No git".to_string()
            } else {
                raw_branch.to_string()
            };

            let active_is_cloud = self.shell.sidebar.active_project_is_cloud();
            let project_button = div()
                .id("home_project_dock_button")
                .debug_selector(|| "home_project_dock_button".to_string())
                .cursor_pointer()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(999.0))
                .hover(|s| s.bg(theme.mockup_hover))
                .tooltip(text_tooltip("Add or switch HEX project"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open_project_picker(cx);
                }))
                .child(
                    crate::ui::icon_svg(
                        crate::ui::sidebar::project_icon_name(has_proj && active_is_cloud),
                        13.5,
                    )
                    .text_color(if has_proj {
                        theme.mockup_text_muted
                    } else {
                        theme.accent_blue
                    }),
                )
                .child(
                    div()
                        .max_w(px(210.0))
                        .truncate()
                        .text_size(theme.font(12.5))
                        .text_color(if has_proj {
                            theme.mockup_text_muted
                        } else {
                            theme.mockup_text
                        })
                        .child(project_label),
                );

            let branch_button = div()
                .id("home_branch_dock_button")
                .debug_selector(|| "home_branch_dock_button".to_string())
                .cursor_pointer()
                .min_w_0()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .px(px(9.0))
                .py(px(4.0))
                .rounded(px(999.0))
                .hover(|s| s.bg(theme.mockup_hover))
                .tooltip(text_tooltip(if has_proj {
                    "Switch or create git branch"
                } else {
                    "Choose a project to view its branch"
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.shell.sidebar.has_active_project {
                        this.open_branch_picker(cx);
                    } else {
                        this.open_project_picker(cx);
                    }
                }))
                .child(
                    crate::ui::icon_svg("git-branch", 13.5).text_color(if has_branch {
                        theme.mockup_text_muted
                    } else {
                        theme.mockup_text_dim
                    }),
                )
                .child(
                    div()
                        .max_w(px(210.0))
                        .truncate()
                        .text_size(theme.font(12.5))
                        .text_color(if has_branch {
                            theme.mockup_text_muted
                        } else {
                            theme.mockup_text_dim
                        })
                        .child(branch_label),
                );

            div()
                .absolute()
                .top(relative(1.0))
                .left_0()
                .right_0()
                .mt(px(dock_mt))
                .px(px(24.0))
                .child(
                    div()
                        .debug_selector(|| "home_context_dock".to_string())
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .pt(px(19.0))
                        .pb(px(6.0))
                        .px(px(10.0))
                        .rounded_b(px(14.0))
                        .bg(theme.mockup_dock)
                        .border_1()
                        .border_t_0()
                        .border_color(theme.mockup_dock_border)
                        .when(dock_interactive, |dock| {
                            dock.child(
                                div()
                                    .on_children_prepainted(move |children, _, _| {
                                        if let Some(&bounds) = children.first() {
                                            project_pill_bounds.set(Some(bounds));
                                        }
                                    })
                                    .child(project_button),
                            )
                            .child(branch_button)
                        }),
                )
        } else {
            div()
        };

        // Top-level titlebar owns the Home top bar and navigation cluster so
        // `[◫] [←] [→]` stays pinned beside the macOS traffic lights above the
        // `[Sidebar | Content]` split regardless of sidebar collapse state.
        //
        // Equal-flex top and bottom slots anchor the composer text field at the
        // vertical midpoint of the Home canvas whenever both slots fit half the
        // viewport height, while expanding cleanly for long Continue lists.
        let center = div()
            .debug_selector(|| "home_center_scroll".to_string())
            .id("home_center_scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(
                div()
                    .min_h_full()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(
                                crate::ui::feed::FEED_COLUMN_WIDTH
                                    + 2.0 * crate::ui::feed::FEED_GUTTER,
                            ))
                            .min_w_0()
                            .flex_1()
                            .pt(px(24.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_end()
                            .child(
                                div()
                                    .w_full()
                                    .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .opacity(logo_opacity.clamp(0.0, 1.0))
                                    .mt(px(logo_offset_y))
                                    .child(if let Some(tr) = &self.harness_transition {
                                        crate::ui::home::render_agent_hero_transition(
                                            &tr.from_id,
                                            &tr.from_name,
                                            &tr.from_theme,
                                            &tr.to_id,
                                            &tr.to_name,
                                            &tr.to_theme,
                                            tr.progress,
                                            reduced,
                                        )
                                    } else {
                                        crate::ui::home::render_agent_hero(
                                            self.harness.active_id().as_str(),
                                            &self.harness.active_instance_name(),
                                            theme,
                                            reduced,
                                            !self.skip_hero_entrance,
                                        )
                                    }),
                            ),
                    )
                    .child({
                        let composer_bounds = Rc::clone(&self.home_composer_bounds);
                        let placeholder_h = self
                            .home_composer_bounds
                            .get()
                            .map(|b| b.size.height.into())
                            .unwrap_or(116.0_f32);
                        div()
                            .debug_selector(|| "home_composer_slot".to_string())
                            .w_full()
                            .max_w(px(
                                crate::ui::feed::FEED_COLUMN_WIDTH
                                    + 2.0 * crate::ui::feed::FEED_GUTTER,
                            ))
                            .min_w_0()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_center()
                            .child(if include_composer {
                                div()
                                    .relative()
                                    .w_full()
                                    .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                    .min_w_0()
                                    .when(dock_visible && effective_dock_opacity > 0.01, |d| {
                                        d.child(home_dock.opacity(effective_dock_opacity))
                                    })
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .on_children_prepainted(move |children, _window, _cx| {
                                                if let Some(&bounds) = children.first() {
                                                    composer_bounds.set(Some(bounds));
                                                }
                                            })
                                            .child(self.render_home_composer(theme, window, cx)),
                                    )
                            } else {
                                div()
                                    .relative()
                                    .w_full()
                                    .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                    .min_w_0()
                                    .when(dock_visible && effective_dock_opacity > 0.01, |d| {
                                        d.child(home_dock.opacity(effective_dock_opacity))
                                    })
                                    .child(
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .on_children_prepainted(move |children, _window, _cx| {
                                                if let Some(&bounds) = children.first() {
                                                    composer_bounds.set(Some(bounds));
                                                }
                                            })
                                            .child(div().w_full().h(px(placeholder_h))),
                                    )
                            })
                    })
                    .child(
                        div()
                            .w(px(home::CONTINUE_WIDTH + 2.0 * crate::ui::feed::FEED_GUTTER))
                            .max_w_full()
                            .min_w_0()
                            .flex_1()
                            .pb(px(24.0))
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_start()
                            .when_some(self.home_connection_error.clone(), |c, msg| {
                                // An error the user can act on: readable text,
                                // a Retry when the runtime is down, and a way
                                // to dismiss it.
                                let disconnected = !self.bridge.is_connected();
                                c.child(
                                    div()
                                        .debug_selector(|| "home_error_banner".to_string())
                                        .w_full()
                                        .max_w(px(crate::ui::feed::FEED_COLUMN_WIDTH))
                                        .mt(px(34.0))
                                        .pl(px(12.0))
                                        .pr(px(6.0))
                                        .py(px(6.0))
                                        .flex()
                                        .flex_row()
                                        .items_center()
                                        .gap(px(10.0))
                                        .rounded(px(10.0))
                                        .bg(theme.mockup_surface)
                                        .border_1()
                                        .border_color(theme.warning_border())
                                        .child(
                                            crate::ui::icon_svg("info", 14.0)
                                                .flex_none()
                                                .text_color(theme.warning_amber()),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(theme.font(13.0))
                                                .text_color(theme.mockup_text_muted)
                                                .child(SharedString::from(msg)),
                                        )
                                        .when(disconnected, |row| {
                                            row.child(
                                                div()
                                                    .id("home_error_retry")
                                                    .debug_selector(|| "home_error_retry".to_string())
                                                    .flex_none()
                                                    .cursor_pointer()
                                                    .px(px(10.0))
                                                    .py(px(3.0))
                                                    .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                                    .bg(theme.mockup_chip)
                                                    .hover(|s| s.bg(theme.mockup_hover))
                                                    .text_size(theme.font(12.5))
                                                    .text_color(theme.mockup_text)
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.home_connection_error = None;
                                                        this.begin_supervision(cx);
                                                        cx.notify();
                                                    }))
                                                    .child("Retry"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("home_error_dismiss")
                                                .debug_selector(|| "home_error_dismiss".to_string())
                                                .flex_none()
                                                .cursor_pointer()
                                                .size(px(24.0))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .rounded(px(crate::theme::RadiusTokens::CONTROL))
                                                .hover(|s| s.bg(theme.mockup_hover))
                                                .tooltip(text_tooltip("Dismiss"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.home_connection_error = None;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    crate::ui::icon_svg("x", 11.0)
                                                        .text_color(theme.mockup_text_dim),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                // Continue list: w600, margin-top 48, `.sl` header padding
                                // 0 14px 4px 33px.
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .px(px(crate::ui::feed::FEED_GUTTER))
                                    .mt(px(home::CONTINUE_MARGIN_TOP + 32.0 + continue_offset_y))
                                    .opacity(continue_opacity.clamp(0.0, 1.0))
                                    .when(!rows.is_empty(), |c| {
                                        c.child(
                                            div()
                                                .text_size(theme.font(
                                                    crate::theme::MockupTypeScale::CONTINUE_HEADER_SIZE,
                                                ))
                                                .text_color(theme.mockup_text_dim)
                                                .pl(px(home::CONTINUE_HEADER_PAD_LEFT))
                                                .pr(px(14.0))
                                                .pb(px(home::CONTINUE_HEADER_PAD_BOTTOM))
                                                .child("Continue"),
                                        )
                                    })
                                    .children(rows.iter().map(|row| {
                                        let id = row.id.clone();
                                        crate::ui::home::render_continue_row(theme, row, reduced, {
                                            let this = cx.entity().downgrade();
                                            move |_, _, cx| {
                                                let _ = this.update(cx, |view, cx| {
                                                    view.switch_session(id.clone(), cx);
                                                    cx.notify();
                                                });
                                            }
                                        })
                                    }))
                                    .when(show_continue_toggle, |c| {
                                        c.child(crate::ui::home::render_continue_toggle(
                                            theme,
                                            hidden_recent,
                                            self.home_continue_expanded,
                                            cx.listener(|this, _, _, cx| {
                                                this.home_continue_expanded =
                                                    !this.home_continue_expanded;
                                                cx.notify();
                                            }),
                                        ))
                                    })
                                    .when(show_search_all, |c| {
                                        c.child(crate::ui::home::render_continue_footer(
                                            theme,
                                            "continue_search_all",
                                            crate::ui::home::continue_search_label(total_recent),
                                            cx.listener(|this, _, _, cx| {
                                                this.open_session_search(cx);
                                            }),
                                        ))
                                    }),
                            ),
                    ),
            );

        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .font_family(theme.font_sans()[0].clone())
            .overflow_hidden()
            .child(center)
    }

    /// Home prompt card: the pulsating glow composer with pills and buttons.
    /// Delegates to the shared composer in its Home variant so Home and
    /// Session stay visually identical; submit routes into the session (see
    /// adopt_session).
    pub(super) fn render_home_composer(
        &mut self,
        theme: &HermesTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        self.render_composer(theme, window, cx, ComposerVariant::Home)
    }

    pub(super) fn clear_feature_overlays(&mut self, cx: &mut Context<Self>) {
        if self.show_teams {
            self.close_teams(cx);
        }
        if self.show_notebooks {
            self.close_notebooks(cx);
        }
        if self.show_extensions {
            self.close_extensions(cx);
        }
        if self.show_tasks {
            self.close_tasks(cx);
        }
        if self.show_tab_overview {
            self.show_tab_overview = false;
        }
    }

    pub(super) fn reset_home_surface(&mut self, cx: &mut Context<Self>) {
        self.pending_edit_resend = None;
        self.shell.active_session_id = None;
        self.shell.sidebar.session_list.selected_session_id = None;
        self.shell.feed = MessageFeed::new();
        self.force_feed_resync();
        self.reset_editor(cx);
        self.attachments.clear();
        self.outgoing_attachments.clear();
        let was_chat = !self.show_home;
        self.pending_home_prompt = None;
        self.show_home = true;
        if was_chat {
            self.trigger_chat_to_home_transition();
        } else if self.harness_transition.is_none() {
            self.skip_hero_entrance = false;
        }
        self.session_mode = SessionMode::Agent;
        self.glow_mode_from = SessionMode::Agent;
        self.glow_mode_to = SessionMode::Agent;
        self.glow_from_color = None;
        self.mode_text_from = SessionMode::Agent;
        self.mode_text_to = SessionMode::Agent;
        self.composer_bloom_gen = 0;
        self.planning = PlanningState::default();
        self.todos_expanded = true;
        self.home_connection_error = None;
        self.home_continue_expanded = false;
        if !self.draft_model_manual {
            self.current_model.clear();
            self.current_provider.clear();
            self.model_id = None;
            if self.harness.is_hex_active() {
                self.shell.composer.model_pill.set_loading();
                self.shell.sidebar.provider_status.provider_name.clear();
                self.shell.sidebar.provider_status.model_name.clear();
                self.request_model_identity(cx);
            } else {
                self.sync_composer_harness_model_state(cx);
                self.probe_active_harness_auth(cx);
            }
        }
        self.sync_transport_state();
        cx.notify();
    }

    pub(super) fn activate_tab_harness(&mut self, harness_id: &str, cx: &mut Context<Self>) {
        if harness_id.is_empty()
            || harness_id == self.harness.active_id().as_str()
            || !self.harness.contains(harness_id)
        {
            return;
        }
        let from_id = self.harness.active_id().as_str().to_string();
        let from_name = self.harness.active_instance_name();
        let from_theme = self
            .harness_transition
            .as_ref()
            .map(|tr| tr.active_theme.clone())
            .unwrap_or_else(|| HermesTheme::get(cx).clone());
        let id = hex_harness::HarnessInstanceId::new(harness_id);
        self.harness.set_active(&id);
        self.preferences.harness_instance = harness_id.to_string();
        self.sync_sidebar_agent_pill();
        cx.set_global(self.configured_extension_theme());
        self.begin_harness_transition(from_id, from_name, from_theme);
        self.apply_harness_gating(cx);
        self.start_backend(cx);
    }

    pub(super) fn request_new_chat(&mut self, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        self.clear_feature_overlays(cx);
        self.begin_session_navigation();
        self.clear_session_transition(cx);
        self.save_active_session();
        if !matches!(
            self.tabs.get(self.active_tab_index),
            Some(BrowserTab::NewTab { .. })
        ) {
            if let Some(existing_new) = self
                .tabs
                .iter()
                .position(|tab| matches!(tab, BrowserTab::NewTab { .. }))
            {
                self.active_tab_index = existing_new;
                if let Some(BrowserTab::NewTab { harness_id, .. }) =
                    self.tabs.get_mut(self.active_tab_index)
                {
                    *harness_id = self.harness.active_id().as_str().to_string();
                }
            } else if let Some(BrowserTab::Session { session_id }) =
                self.tabs.get(self.active_tab_index).cloned()
            {
                // Reuse the current tab instead of growing the strip; the
                // replaced session's snapshot stays in the LRU cache.
                self.unread_tabs.remove(&session_id);
                if let Some(state) = self.tab_sessions.remove(&session_id) {
                    self.sessions.put(session_id, state);
                }
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                self.tabs[self.active_tab_index] = BrowserTab::NewTab {
                    id,
                    harness_id: self.harness.active_id().as_str().to_string(),
                };
            } else {
                let id = self.next_tab_id;
                self.next_tab_id += 1;
                let insert_at = if self.tabs.is_empty() {
                    0
                } else {
                    (self.active_tab_index + 1).min(self.tabs.len())
                };
                self.tabs.insert(
                    insert_at,
                    BrowserTab::NewTab {
                        id,
                        harness_id: self.harness.active_id().as_str().to_string(),
                    },
                );
                self.active_tab_index = insert_at;
            }
        }
        self.reset_home_surface(cx);
    }

    pub(super) fn create_session_for_prompt(&mut self, text: String, cx: &mut Context<Self>) {
        if self.creating_session {
            return;
        }
        if !self.harness.is_hex_active() {
            self.create_harness_session_for_prompt(text, cx);
            return;
        }
        if !self.bridge.is_connected() {
            self.home_connection_error =
                Some("Not connected to the HEX runtime — cannot start a new chat.".to_string());
            cx.notify();
            return;
        }
        self.pending_home_prompt = Some(text);
        self.creating_session = true;
        self.home_connection_error = None;
        let generation = self.begin_session_navigation();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let mode = self.session_mode;
        let cwd = (mode != SessionMode::Chat).then(|| self.workspace.to_string_lossy().to_string());
        let model = self.model_id.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .new_session_full_with_mode(cwd.as_deref(), model.as_deref(), Some(mode))
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                view.creating_session = false;
                if view.session_load_generation != generation {
                    view.pending_home_prompt = None;
                    return;
                }
                match res {
                    Ok(Ok(resp)) => view.adopt_session(resp, true, cx),
                    Ok(Err(err)) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error =
                            Some(format!("Could not create session: {err}"));
                        cx.notify();
                    }
                    Err(err) => {
                        view.pending_home_prompt = None;
                        view.home_connection_error = Some(format!("Session task aborted: {err}"));
                        cx.notify();
                    }
                }
            })
            .ok();
        })
        .detach();
    }
}
