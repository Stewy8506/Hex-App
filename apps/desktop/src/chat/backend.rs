use super::*;

impl ChatView {
    // ------------------------------------------------------------------
    // Backend lifecycle
    // ------------------------------------------------------------------

    pub(super) fn provider_for_model(&self, model_id: &str, reported_provider: String) -> String {
        let reported_provider = reported_provider.trim().to_string();
        if !reported_provider.is_empty() {
            return reported_provider;
        }

        self.model_catalog
            .iter()
            .find(|model| model.id == model_id)
            .map(|model| model.provider.trim().to_string())
            .filter(|provider| !provider.is_empty())
            .unwrap_or_else(|| {
                if self.current_model == model_id {
                    self.current_provider.clone()
                } else {
                    String::new()
                }
            })
    }

    pub(super) fn update_model_identity(&mut self, model_id: String, provider: String) {
        let model_id = model_id.trim().to_string();
        let provider = provider.trim().to_string();
        let label = model_display_name(&model_id, &provider, &self.model_catalog);
        self.current_model = model_id.clone();
        self.model_id = (!model_id.is_empty()).then(|| model_id.clone());
        self.current_provider = provider;
        self.shell
            .composer
            .model_pill
            .set_model(self.current_provider.clone(), label.clone());
        self.shell.sidebar.provider_status.provider_name = self.current_provider.clone();
        self.shell.sidebar.provider_status.model_name = label;
        if let Some(active_id) = &self.shell.active_session_id {
            if let Some(item) = self
                .shell
                .sidebar
                .session_list
                .sessions
                .iter_mut()
                .find(|session| &session.id == active_id)
            {
                item.model_name = Some(model_id);
            }
        }
    }

    pub(super) fn apply_model_catalog(&mut self, catalog: ModelCatalog, preserve_home_draft: bool) {
        let entries = catalog
            .models
            .iter()
            .map(ModelEntry::from_catalog)
            .collect::<Vec<_>>();
        let active_model = catalog.active_model.trim().to_string();
        let reported_provider = catalog.provider.trim().to_string();
        let matched_provider = entries
            .iter()
            .find(|model| {
                model.id == active_model
                    && (reported_provider.is_empty() || model.provider.trim() == reported_provider)
            })
            .map(|model| model.provider.clone())
            .unwrap_or_default();
        self.model_catalog = entries.clone();
        if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
            modal.set_model_catalog(entries.clone());
        }
        if !entries.is_empty() && self.preferences.cached_models != entries {
            self.preferences.cached_models = entries;
            let _ = self.save_desktop_preferences();
        }

        if !self.harness.is_hex_active() {
            return;
        }
        if active_model.is_empty()
            || (preserve_home_draft && self.draft_model_manual && self.model_id.is_some())
        {
            return;
        }

        let provider = self.provider_for_model(
            &active_model,
            if !reported_provider.is_empty() {
                reported_provider
            } else {
                matched_provider
            },
        );
        self.update_model_identity(active_model, provider);
    }

    pub(super) fn request_model_identity(&mut self, cx: &mut Context<Self>) {
        if !self.harness.is_hex_active() {
            self.sync_composer_harness_model_state(cx);
            return;
        }
        if !self.bridge.is_connected() {
            if self.current_model.is_empty() {
                self.shell.composer.model_pill.set_loading();
            }
            return;
        }

        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        let generation = self.model_identity_generation;
        let session_id = self.shell.active_session_id.clone();
        let sid = session_id.clone().unwrap_or_else(|| "default".to_string());
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.list_models(&sid).await })
                .await;
            this.update(cx, |view, cx| {
                if view.model_identity_generation != generation
                    || view.shell.active_session_id != session_id
                    || !view.harness.is_hex_active()
                {
                    return;
                }

                match res {
                    Ok(Ok(catalog)) => {
                        view.apply_model_catalog(catalog, session_id.is_none());
                    }
                    Ok(Err(_)) | Err(_) => {
                        let model = view.current_model.clone();
                        let provider = view.current_provider.clone();
                        view.update_model_identity(model, provider);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Synchronizes the composer model pill and sidebar provider status to the
    /// active non-HEX harness without leaking any stale HEX model or effort.
    pub(super) fn sync_composer_harness_model_state(&mut self, _cx: &mut Context<Self>) {
        if self.harness.is_hex_active() {
            return;
        }
        self.shell
            .composer
            .model_pill
            .set_reasoning_effort(String::new());
        let adapter = self.harness.active_adapter();
        let inst = adapter.instance();
        let name = inst.name.clone();
        let installed = self.harness.contains(inst.id.as_str());
        let defaults = self
            .preferences
            .harness_defaults
            .get(inst.id.as_str())
            .cloned()
            .unwrap_or_default();
        let configured_model = defaults
            .model
            .clone()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty());
        // Claude's catalog is static: show its name and the level it will run at.
        let claude_entry = (inst.kind == hex_harness::HarnessKind::Claude)
            .then(|| {
                let id = configured_model.as_deref()?;
                crate::harness::claude::claude_cli_model_catalog()
                    .into_iter()
                    .find(|model| model.id == id)
            })
            .flatten();
        let effort = match &claude_entry {
            Some(model) => defaults
                .effort
                .clone()
                .filter(|effort| model.efforts.contains(effort))
                .or_else(|| model.default_effort.clone()),
            None => defaults.effort.clone(),
        };
        // Other agents may use opaque ids (Qoder's `kmodel_latest`): show the
        // name from their last loaded catalog.
        let cached_name = configured_model.as_deref().and_then(|id| {
            self.agent_model_cache
                .get(inst.id.as_str())?
                .iter()
                .find(|model| model.id == id)
                .map(|model| model.display_name.clone())
        });
        let configured_model = claude_entry
            .map(|model| model.name)
            .or(cached_name)
            .or(configured_model);

        let (pill_label, state) = if !installed {
            ("Not installed".to_string(), ProviderState::Offline)
        } else if inst.kind == hex_harness::HarnessKind::Claude {
            match self.claude_auth_status.as_ref() {
                Some(status) if !status.logged_in => {
                    ("Not signed in".to_string(), ProviderState::Offline)
                }
                Some(_) => (
                    configured_model.unwrap_or_else(|| "Default".to_string()),
                    ProviderState::Connected,
                ),
                None => (
                    configured_model.unwrap_or_else(|| "Checking setup…".to_string()),
                    ProviderState::Connected,
                ),
            }
        } else if inst.kind == hex_harness::HarnessKind::Qoder {
            match self.qoder_auth_status.as_ref() {
                Some(status) if !status.logged_in => {
                    ("Not signed in".to_string(), ProviderState::Offline)
                }
                Some(_) => (
                    configured_model.unwrap_or_else(|| "Default".to_string()),
                    ProviderState::Connected,
                ),
                None => (
                    configured_model.unwrap_or_else(|| "Checking setup…".to_string()),
                    ProviderState::Connected,
                ),
            }
        } else {
            (
                configured_model.unwrap_or_else(|| "Ready".to_string()),
                ProviderState::Connected,
            )
        };

        self.shell
            .composer
            .model_pill
            .set_model(name.clone(), pill_label.clone());
        if state == ProviderState::Connected {
            self.shell
                .composer
                .model_pill
                .set_reasoning_effort(effort.unwrap_or_default());
        }
        self.shell.sidebar.provider_status.provider_name = name;
        self.shell.sidebar.provider_status.state = state;
        self.shell.sidebar.provider_status.model_name = pill_label;
    }

    /// Probes authentication status for non-HEX harnesses that expose a quick
    /// local status check (`claude auth status`, `qodercli status`).
    pub(super) fn probe_active_harness_auth(&mut self, cx: &mut Context<Self>) {
        match self.harness.active_adapter().kind() {
            hex_harness::HarnessKind::Claude => self.probe_claude_auth(cx),
            hex_harness::HarnessKind::Qoder => self.probe_qoder_auth(cx),
            _ => {}
        }
    }

    /// Captures `claude auth status` at most once at a time and reuses a result
    /// younger than `CLAUDE_AUTH_PROBE_TTL`, so a harness switch does not pay
    /// for a cold CLI start. The probe also runs ahead of a switch when the
    /// agent picker opens, leaving only warm-cache latency behind it.
    pub(super) fn probe_claude_auth(&mut self, cx: &mut Context<Self>) {
        if self.claude_auth_probe_in_flight {
            return;
        }
        if self.claude_auth_status.is_some()
            && self
                .claude_auth_probed_at
                .is_some_and(|probed| probed.elapsed() < CLAUDE_AUTH_PROBE_TTL)
        {
            return;
        }
        let Some(command) = self.claude_auth_command() else {
            return;
        };
        self.claude_auth_probe_in_flight = true;
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(
                    async move { crate::harness::claude::probe_claude_auth_status(&command).await },
                )
                .await;
            this.update(cx, |view, cx| {
                view.claude_auth_probe_in_flight = false;
                let claude_active =
                    view.harness.active_adapter().kind() == hex_harness::HarnessKind::Claude;
                match res {
                    Ok(Ok(status)) => {
                        view.claude_auth_status = Some(status);
                        view.claude_auth_probed_at = Some(Instant::now());
                        if claude_active {
                            view.sync_composer_harness_model_state(cx);
                        }
                    }
                    Ok(Err(_)) | Err(_) => {
                        if claude_active && view.claude_auth_status.is_none() {
                            let name = view.harness.active_instance_name();
                            view.shell
                                .composer
                                .model_pill
                                .set_model(name.clone(), "Setup needed");
                            view.shell.sidebar.provider_status.provider_name = name;
                            view.shell.sidebar.provider_status.model_name =
                                "Setup needed".to_string();
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// CLI command to probe: the active Claude instance, otherwise an installed
    /// Claude adapter so the status is ready before the first switch.
    pub(super) fn claude_auth_command(&self) -> Option<String> {
        let command_for = |id: &hex_harness::HarnessInstanceId| {
            let adapter = self.harness.adapter_for_instance(id)?;
            (adapter.kind() == hex_harness::HarnessKind::Claude).then(|| {
                adapter
                    .instance()
                    .launch_spec()
                    .map(|spec| spec.command.clone())
                    .unwrap_or_else(|_| "claude".to_string())
            })
        };
        command_for(self.harness.active_id())
            .or_else(|| command_for(&hex_harness::HarnessInstanceId::new("claude-native")))
            .or_else(|| command_for(&hex_harness::HarnessInstanceId::new("claude-acp")))
    }

    /// Same TTL/in-flight discipline as the Claude probe, against
    /// `qodercli status`.
    pub(super) fn probe_qoder_auth(&mut self, cx: &mut Context<Self>) {
        if self.qoder_auth_probe_in_flight {
            return;
        }
        if self.qoder_auth_status.is_some()
            && self
                .qoder_auth_probed_at
                .is_some_and(|probed| probed.elapsed() < CLAUDE_AUTH_PROBE_TTL)
        {
            return;
        }
        let Some(command) = self.qoder_auth_command() else {
            return;
        };
        self.qoder_auth_probe_in_flight = true;
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(
                    async move { crate::harness::qoder::probe_qoder_auth_status(&command).await },
                )
                .await;
            this.update(cx, |view, cx| {
                view.qoder_auth_probe_in_flight = false;
                let qoder_active =
                    view.harness.active_adapter().kind() == hex_harness::HarnessKind::Qoder;
                match res {
                    Ok(Ok(status)) => {
                        view.qoder_auth_status = Some(status);
                        view.qoder_auth_probed_at = Some(Instant::now());
                        if qoder_active {
                            view.sync_composer_harness_model_state(cx);
                        }
                    }
                    Ok(Err(_)) | Err(_) => {
                        if qoder_active && view.qoder_auth_status.is_none() {
                            let name = view.harness.active_instance_name();
                            view.shell
                                .composer
                                .model_pill
                                .set_model(name.clone(), "Setup needed");
                            view.shell.sidebar.provider_status.provider_name = name;
                            view.shell.sidebar.provider_status.model_name =
                                "Setup needed".to_string();
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// CLI command to probe: the active Qoder instance, otherwise the installed
    /// `qoder` adapter so the status is ready before the first switch.
    pub(super) fn qoder_auth_command(&self) -> Option<String> {
        let command_for = |id: &hex_harness::HarnessInstanceId| {
            let adapter = self.harness.adapter_for_instance(id)?;
            (adapter.kind() == hex_harness::HarnessKind::Qoder).then(|| {
                adapter
                    .instance()
                    .launch_spec()
                    .map(|spec| spec.command.clone())
                    .unwrap_or_else(|_| "qodercli".to_string())
            })
        };
        command_for(self.harness.active_id())
            .or_else(|| command_for(&hex_harness::HarnessInstanceId::new("qoder")))
    }

    pub fn start_backend(&mut self, cx: &mut Context<Self>) {
        if !self.harness.is_hex_active() {
            // Non-HEX harnesses connect lazily on their first session; the HEX
            // runtime is not required for them.
            self.sync_composer_harness_model_state(cx);
            self.probe_active_harness_auth(cx);
            self.apply_harness_gating(cx);
            self.sync_transport_state();
            cx.notify();
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            if !bridge.is_connected() {
                let b = bridge.clone();
                let res = rt.spawn(async move { b.connect_auto().await }).await;
                if !matches!(res, Ok(Ok(()))) {
                    this.update(cx, |view, cx| {
                        if !view.harness.is_hex_active() {
                            return;
                        }
                        view.shell
                            .composer
                            .model_pill
                            .set_model("HEX", "not connected");
                        let message = "Could not connect to the HEX runtime. Install it (install.sh) or start `hex acp`; retrying automatically.".to_string();
                        view.home_connection_error = Some(message.clone());
                        view.shell.feed.add_system_notice(message);
                        view.begin_supervision(cx);
                    })
                    .ok();
                    return;
                }
            }
            this.update(cx, |view, cx| {
                if !view.harness.is_hex_active() {
                    return;
                }
                view.shell
                    .composer
                    .model_pill
                    .set_reasoning_effort(view.reasoning_effort.clone());
                view.shell.composer.model_pill.set_loading();
                view.shell.sidebar.provider_status.model_name.clear();
                view.sync_transport_state();
                view.maybe_trigger_startup_connected_popup(cx);
                if !view.workspace.as_os_str().is_empty() {
                    view.refresh_session_list(cx);
                }
                view.refresh_projects_and_sessions(cx);
                view.request_model_identity(cx);
                view.refresh_model_config(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// B28: supervise the transport after any loss. One loop at a time;
    /// exponential backoff until connected, then explicit session recovery.
    pub(super) fn begin_supervision(&mut self, cx: &mut Context<Self>) {
        if self.supervisor_active {
            return;
        }
        self.supervisor_active = true;
        self.model_identity_generation = self.model_identity_generation.wrapping_add(1);
        self.shell.sidebar.provider_status.state = ProviderState::Reconnecting;
        self.shell.feed.set_reconnect_notice(Some(
            "Connection lost — reconnecting to HEX runtime…".to_string(),
        ));
        cx.notify();

        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let b = bridge.clone();
            let result = rt
                .spawn(async move { b.reconnect_with_attempts(Duration::from_secs(16), 5).await })
                .await;
            this.update(cx, |view, cx| {
                view.supervisor_active = false;
                match result {
                    Ok(Ok(())) => {
                        view.shell.feed.set_reconnect_notice(None);
                        view.shell
                            .feed
                            .add_system_notice("Reconnected to the HEX runtime.");
                        view.recover_session(cx);
                    }
                    Ok(Err(error)) => {
                        view.shell.sidebar.provider_status.state = ProviderState::Offline;
                        let notice = format!("Disconnected from HEX runtime: {error}");
                        view.shell.feed.set_reconnect_notice(Some(notice.clone()));
                        view.shell.feed.add_system_notice(notice.clone());
                        view.show_toast_error(notice, cx);
                    }
                    Err(join_error) => {
                        view.shell.sidebar.provider_status.state = ProviderState::Offline;
                        let notice = format!("Reconnect task failed: {join_error}");
                        view.shell.feed.set_reconnect_notice(Some(notice.clone()));
                        view.shell.feed.add_system_notice(notice.clone());
                        view.show_toast_error(notice, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
    }

    /// After a reconnect the backend may be a fresh process: restore the
    /// previous session from durable history, or return to a local Home draft.
    pub(super) fn recover_session(&mut self, cx: &mut Context<Self>) {
        let generation = self.begin_session_navigation();
        let Some(previous) = self.shell.active_session_id.clone() else {
            self.shell.sidebar.provider_status.state = ProviderState::Connected;
            self.maybe_trigger_startup_connected_popup(cx);
            if !self.workspace.as_os_str().is_empty() {
                self.refresh_session_list(cx);
            }
            self.refresh_projects_and_sessions(cx);
            if self.model_id.is_none() {
                self.request_model_identity(cx);
            }
            cx.notify();
            return;
        };
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let b = bridge.clone();
            let restored = match rt
                .spawn(async move { b.load_session_paged(&previous).await })
                .await
            {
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
                if let Some((load, feed)) = restored {
                    view.adopt_loaded_session(load, feed, false, cx);
                } else {
                    view.clear_session_transition(cx);
                    view.show_home = true;
                    view.shell.active_session_id = None;
                    view.shell.sidebar.session_list.selected_session_id = None;
                    view.shell.feed = MessageFeed::new();
                    view.force_feed_resync();
                    view.home_connection_error = Some(
                        "Reconnected, but the previous conversation could not be restored. Your draft is still here.".to_string(),
                    );
                    view.sync_transport_state();
                }
                view.refresh_session_list(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fetch registered projects from `Harness` (`project/list`), auto-select an
    /// initialized project when none is active (avoiding uninitialized repos like
    /// `Hex-App`), and populate sessions for the active project.
    pub(super) fn refresh_projects_and_sessions(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    tokio::time::timeout(Duration::from_secs(3), bridge.project_list()).await
                })
                .await;
            this.update(cx, |view, cx| {
                let Ok(Ok(Ok(resp))) = res else {
                    if !view.workspace.as_os_str().is_empty()
                        && view.shell.sidebar.session_list.sessions.is_empty()
                    {
                        view.refresh_session_list(cx);
                    }
                    return;
                };

                view.shell.sidebar.projects = resp
                    .projects
                    .iter()
                    .map(|p| SidebarProject {
                        id: p.id.clone(),
                        name: p.name.clone(),
                        path: p.path.clone(),
                        stack: p.stack.clone(),
                        is_cloud: crate::ui::sidebar::is_cloud_project_location(&p.path, &p.stack),
                    })
                    .collect();
                view.shell.sidebar.active_project_is_cloud =
                    view.shell.sidebar.active_project_is_cloud();

                let current_empty = view.workspace.as_os_str().is_empty();
                let current_matches_registered = !current_empty
                    && resp
                        .projects
                        .iter()
                        .any(|p| std::path::Path::new(&p.path) == view.workspace.as_path());

                if current_empty || (!resp.initialized && !current_matches_registered) {
                    if let Some(first) = resp.projects.first() {
                        view.switch_project(first.path.clone(), cx);
                        return;
                    } else if resp.initialized && !resp.active_workspace.is_empty() {
                        view.apply_active_workspace(PathBuf::from(&resp.active_workspace), cx);
                    } else {
                        view.shell.sidebar.has_active_project = false;
                        view.shell.sidebar.active_project_path = None;
                        view.shell.sidebar.set_workspace("No project", "");
                        cx.notify();
                        return;
                    }
                } else if !current_empty {
                    let ws_path = view.workspace.clone();
                    view.apply_active_workspace(ws_path, cx);
                }

                view.refresh_session_list(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn apply_active_workspace(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let path_str = path.to_string_lossy().to_string();
        let name = self
            .shell
            .sidebar
            .projects
            .iter()
            .find(|p| p.path == path_str)
            .map(|p| p.name.clone())
            .or_else(|| path.file_name().map(|n| n.to_string_lossy().to_string()))
            .unwrap_or_else(|| "Workspace".to_string());

        let is_cloud = self
            .shell
            .sidebar
            .projects
            .iter()
            .find(|p| p.path == path_str)
            .map(|p| p.is_cloud)
            .unwrap_or_else(|| crate::ui::sidebar::is_cloud_project_location(&path_str, ""));
        self.workspace = path.clone();
        self.bridge.set_workspace_root(Some(path));
        self.shell.sidebar.has_active_project = true;
        self.shell.sidebar.active_project_path = Some(path_str.clone());
        self.shell.sidebar.active_project_is_cloud = is_cloud;
        self.shell.sidebar.set_workspace(name, "…");
        // Workbench surfaces are workspace-scoped: drop stale files/shell.
        self.workbench.files.loaded_workspace = None;
        self.workbench.terminal.session = None;
        self.start_git_branch_lookup(cx);
        self.refresh_worktrees(cx);

        if self.preferences.active_workspace != path_str {
            self.preferences.active_workspace = path_str.clone();
        }
        self.preferences.recent_projects.retain(|p| p != &path_str);
        self.preferences.recent_projects.insert(0, path_str);
        self.preferences.recent_projects.truncate(12);
        if let Err(error) = self.save_desktop_preferences() {
            log::warn!("failed to save active workspace preference: {error}");
        }
    }

    #[doc(hidden)]
    pub fn apply_active_workspace_for_test(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.apply_active_workspace(path, cx);
    }

    pub(super) fn add_project_path(
        &mut self,
        path_str: String,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.project_add(&path_str, name.as_deref(), true).await })
                .await;
            this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(resp)) => view.adopt_added_project(resp, cx),
                    Ok(Err(err)) => {
                        view.home_connection_error = Some(format!("Could not add project: {err}"));
                        view.shell
                            .feed
                            .add_system_notice(format!("Could not add project: {err}"));
                    }
                    Err(err) => {
                        view.home_connection_error =
                            Some(format!("Add project task aborted: {err}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn add_project_via_picker(&mut self, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Add HEX Project")
            .pick_folder();
        cx.spawn(async move |this, cx| {
            let Some(folder) = dialog.await else {
                return;
            };
            let path_str = folder.path().to_string_lossy().to_string();
            let _ = this.update(cx, |view, cx| {
                view.add_project_path(path_str, None, cx);
            });
        })
        .detach();
    }

    /// Applies a successful `project_add` response: registers the project in the
    /// sidebar, activates its workspace, and refreshes sessions + model identity.
    pub(super) fn adopt_added_project(
        &mut self,
        resp: hex_protocol::models::ProjectMutationResponse,
        cx: &mut Context<Self>,
    ) {
        self.reset_workspace_sessions(cx);
        let active = PathBuf::from(&resp.active_workspace);
        if !self
            .shell
            .sidebar
            .projects
            .iter()
            .any(|p| p.path == resp.project.path)
        {
            self.shell.sidebar.projects.insert(
                0,
                SidebarProject {
                    id: resp.project.id.clone(),
                    name: resp.project.name.clone(),
                    path: resp.project.path.clone(),
                    stack: resp.project.stack.clone(),
                    is_cloud: crate::ui::sidebar::is_cloud_project_location(
                        &resp.project.path,
                        &resp.project.stack,
                    ),
                },
            );
        }
        self.apply_active_workspace(active, cx);
        self.refresh_projects_and_sessions(cx);
        self.request_model_identity(cx);
    }

    /// Opens the Codex-style project switcher anchored under the Home dock button.
    pub(super) fn open_project_picker(&mut self, cx: &mut Context<Self>) {
        let active_path = self.shell.sidebar.active_project_path.clone();
        let rows = self
            .shell
            .sidebar
            .projects
            .iter()
            .map(|project| ProjectPickerRow {
                id: project.id.clone(),
                name: project.name.clone(),
                path: project.path.clone(),
                is_cloud: project.is_cloud,
                active: active_path.as_deref() == Some(project.path.as_str()),
            })
            .collect();
        self.shell
            .open_project_picker(ProjectPickerModal::new(rows));
        cx.notify();
    }

    pub(super) fn open_create_project(&mut self, cx: &mut Context<Self>) {
        self.shell.open_create_project(CreateProjectModal::new());
        cx.notify();
    }

    pub(super) fn execute_project_action(&mut self, action: ProjectAction, cx: &mut Context<Self>) {
        match action {
            ProjectAction::Select { path, .. } => {
                let already_active =
                    self.shell.sidebar.active_project_path.as_deref() == Some(path.as_str());
                self.shell.dismiss_modal();
                if already_active {
                    cx.notify();
                } else {
                    self.switch_project(path, cx);
                }
            }
            ProjectAction::NewProject => {
                self.shell.dismiss_modal();
                self.open_create_project(cx);
            }
            ProjectAction::OpenFolder => {
                self.shell.dismiss_modal();
                self.add_project_via_picker(cx);
            }
        }
    }

    pub(super) fn execute_create_project_action(
        &mut self,
        action: CreateProjectAction,
        cx: &mut Context<Self>,
    ) {
        match action {
            CreateProjectAction::ChooseFolder => {
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Choose Source Folder")
                    .pick_folder();
                cx.spawn(async move |this, cx| {
                    let Some(folder) = dialog.await else {
                        return;
                    };
                    let path = folder.path().to_string_lossy().to_string();
                    this.update(cx, |view, cx| {
                        if let ActiveModal::CreateProject(modal) = &mut view.shell.active_modal {
                            if !modal.submitting {
                                modal.set_folder(path);
                                cx.notify();
                            }
                        }
                    })
                    .ok();
                })
                .detach();
            }
            CreateProjectAction::ClearFolder => {
                if let ActiveModal::CreateProject(modal) = &mut self.shell.active_modal {
                    modal.clear_folder();
                    cx.notify();
                }
            }
            CreateProjectAction::Cancel => {
                if let ActiveModal::CreateProject(modal) = &self.shell.active_modal {
                    if modal.submitting {
                        return;
                    }
                }
                self.shell.dismiss_modal();
                self.open_project_picker(cx);
            }
            CreateProjectAction::Submit => {
                let submit = match &self.shell.active_modal {
                    ActiveModal::CreateProject(modal) if modal.can_submit() => Some((
                        modal.name.trim().to_string(),
                        modal.folder.clone().unwrap_or_default(),
                    )),
                    _ => None,
                };
                let Some((name, folder)) = submit else {
                    return;
                };
                if let ActiveModal::CreateProject(modal) = &mut self.shell.active_modal {
                    modal.set_submitting(true);
                }
                cx.notify();
                let bridge = self.bridge.clone();
                let rt = self.rt.clone();
                cx.spawn(async move |this, cx| {
                    let res = rt
                        .spawn(async move {
                            bridge.project_add(&folder, Some(name.as_str()), true).await
                        })
                        .await;
                    this.update(cx, |view, cx| {
                        match res {
                            Ok(Ok(resp)) => {
                                if matches!(view.shell.active_modal, ActiveModal::CreateProject(_))
                                {
                                    view.shell.dismiss_modal();
                                }
                                view.adopt_added_project(resp, cx);
                            }
                            Ok(Err(err)) => {
                                if let ActiveModal::CreateProject(modal) =
                                    &mut view.shell.active_modal
                                {
                                    modal.set_error(Some(format!(
                                        "Could not create project: {err}"
                                    )));
                                }
                            }
                            Err(err) => {
                                if let ActiveModal::CreateProject(modal) =
                                    &mut view.shell.active_modal
                                {
                                    modal.set_error(Some(format!(
                                        "Create project task aborted: {err}"
                                    )));
                                }
                            }
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }

    pub(super) fn reset_workspace_sessions(&mut self, cx: &mut Context<Self>) {
        self.begin_session_navigation();
        self.clear_session_transition(cx);
        self.sessions.clear();
        self.tab_sessions.clear();
        self.unread_tabs.clear();
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;
        self.tabs = vec![BrowserTab::NewTab {
            id: tab_id,
            harness_id: self.harness.active_id().as_str().to_string(),
        }];
        self.active_tab_index = 0;
        self.pending_planning.clear();
        self.planning = PlanningState::default();
        self.todos_expanded = true;
        self.session_mode = SessionMode::Agent;
        self.shell.active_session_id = None;
        self.shell.sidebar.session_list.sessions.clear();
        self.shell.sidebar.session_list.selected_session_id = None;
        self.sidebar_processes.clear();
        self.sidebar_processes_rev = self.sidebar_processes_rev.wrapping_add(1);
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
        self.show_notebooks = false;
        self.shell.sidebar.notebooks_active = false;
        self.show_teams = false;
        self.shell.sidebar.team_active = false;
        self.show_extensions = false;
        self.shell.sidebar.extensions_active = false;
        self.show_tasks = false;
        self.shell.sidebar.tasks_active = false;
    }

    /// Stable affinity key for a workspace path (canonical when it exists).
    pub(super) fn workspace_affinity_key(path: &std::path::Path) -> String {
        path.canonicalize()
            .unwrap_or_else(|_| path.to_path_buf())
            .to_string_lossy()
            .to_string()
    }

    /// Last session used in `path`, used to restore worktree affinity.
    pub(super) fn preferred_session_for_workspace(&self, path: &std::path::Path) -> Option<String> {
        self.preferences
            .workspace_last_session
            .get(&Self::workspace_affinity_key(path))
            .cloned()
    }

    pub(super) fn switch_project(&mut self, path_or_id: String, cx: &mut Context<Self>) {
        if !self.running_turns.is_empty() {
            self.shell
                .feed
                .add_system_notice("Finish or cancel the running turn before switching projects.");
            cx.notify();
            return;
        }
        if !self.bridge.is_connected() {
            return;
        }
        // Per-worktree/session affinity: remember active session for current workspace.
        if let Some(active) = self.shell.active_session_id.clone() {
            self.preferences
                .workspace_last_session
                .insert(Self::workspace_affinity_key(&self.workspace), active);
            let _ = self.save_desktop_preferences();
        }
        let requested_workspace = path_or_id.clone();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.project_switch(&path_or_id).await })
                .await;
            this.update(cx, |view, cx| {
                match res {
                    Ok(Ok(resp)) => {
                        view.reset_workspace_sessions(cx);
                        view.apply_active_workspace(PathBuf::from(&resp.active_workspace), cx);
                        if view.show_home && view.session_mode == SessionMode::Chat {
                            view.set_session_mode(view.last_project_mode, cx);
                        }
                        view.refresh_session_list(cx);
                        view.reload_processes(cx);
                        view.request_model_identity(cx);
                        if let Some(session_id) = view
                            .preferred_session_for_workspace(&view.workspace)
                            .or_else(|| {
                                view.preferred_session_for_workspace(std::path::Path::new(
                                    &requested_workspace,
                                ))
                            })
                        {
                            view.switch_session(session_id, cx);
                        }
                    }
                    Ok(Err(err)) => {
                        view.home_connection_error =
                            Some(format!("Could not switch project: {err}"));
                        view.shell
                            .feed
                            .add_system_notice(format!("Could not switch project: {err}"));
                    }
                    Err(err) => {
                        view.home_connection_error =
                            Some(format!("Switch project task aborted: {err}"));
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// First click arms a project for removal; a second click on the same
    /// project confirms it. Prevents a single stray click from unregistering a
    /// project (and losing its place in the sidebar) with no undo.
    pub(super) fn request_remove_project(&mut self, path: String, cx: &mut Context<Self>) {
        if self.pending_project_remove.as_deref() == Some(path.as_str()) {
            self.pending_project_remove = None;
            self.remove_project(path, cx);
            return;
        }
        let name = self
            .shell
            .sidebar
            .projects
            .iter()
            .find(|project| project.path == path)
            .map(|project| project.name.clone())
            .unwrap_or_else(|| path.clone());
        self.pending_project_remove = Some(path.clone());
        self.show_toast(format!("Click × again to remove “{name}”"), cx);
        // Keep the confirm armed only briefly. A stale armed flag would let a
        // later stray click remove a project without a fresh confirmation.
        let armed_path = path;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(6)).await;
            this.update(cx, |view, cx| {
                if view.pending_project_remove.as_deref() == Some(armed_path.as_str()) {
                    view.pending_project_remove = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn remove_project(&mut self, path_or_id: String, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            self.show_toast_error("Not connected — the project was not removed.", cx);
            return;
        }
        let snapshot = self
            .shell
            .sidebar
            .projects
            .iter()
            .find(|p| p.id == path_or_id || p.path == path_or_id)
            .cloned();
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.project_remove(&path_or_id).await })
                .await;
            this.update(cx, |view, cx| match res {
                Ok(Ok(resp)) => {
                    view.shell.sidebar.projects = resp
                        .projects
                        .iter()
                        .map(|p| SidebarProject {
                            id: p.id.clone(),
                            name: p.name.clone(),
                            path: p.path.clone(),
                            stack: p.stack.clone(),
                            is_cloud: crate::ui::sidebar::is_cloud_project_location(
                                &p.path, &p.stack,
                            ),
                        })
                        .collect();
                    view.shell.sidebar.active_project_is_cloud =
                        view.shell.sidebar.active_project_is_cloud();
                    if let Some(removed) = snapshot {
                        let restore_path = removed.path.clone();
                        let restore_name = removed.name.clone();
                        view.show_undo_toast(
                            format!("Removed {}", removed.name),
                            "Undo",
                            std::rc::Rc::new(move |view, _, cx| {
                                view.add_project_path(
                                    restore_path.clone(),
                                    Some(restore_name.clone()),
                                    cx,
                                );
                            }),
                            cx,
                        );
                    }
                    cx.notify();
                }
                Ok(Err(error)) => {
                    view.show_toast_error(format!("Could not remove project: {error}"), cx);
                }
                Err(error) => {
                    view.show_toast_error(format!("Could not remove project: {error}"), cx);
                }
            })
            .ok();
        })
        .detach();
    }

    /// Populate the sidebar with durable backend sessions (including inactive
    /// on-disk ones) so they can be resumed. Never adopts or loads transcripts.
    pub(super) fn refresh_session_list(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        self.session_list_generation = self.session_list_generation.wrapping_add(1);
        self.title_hydration_attempted.clear();
        let generation = self.session_list_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| {
            let res = rt.spawn(async move { bridge.list_sessions().await }).await;
            let items = match res {
                Ok(Ok(items)) => items,
                Ok(Err(error)) => {
                    this.update(cx, |view, cx| {
                        if view.session_list_generation == generation {
                            view.shell.sidebar.session_list_error = Some(error.to_string());
                            cx.notify();
                        }
                    })
                    .ok();
                    return;
                }
                Err(error) => {
                    this.update(cx, |view, cx| {
                        if view.session_list_generation == generation {
                            view.shell.sidebar.session_list_error =
                                Some(format!("Session list task failed: {error}"));
                            cx.notify();
                        }
                    })
                    .ok();
                    return;
                }
            };
            this.update(cx, |view, cx| {
                if view.session_list_generation != generation {
                    return;
                }
                let active_id = view.shell.active_session_id.clone();
                let mut listed_ids = HashSet::new();
                let mut sessions = Vec::new();
                for item in items {
                    if view.notebooks_workspace.owns_acp_session(&item.session_id) {
                        continue;
                    }
                    let backend_title = item
                        .title
                        .as_deref()
                        .map(str::trim)
                        .filter(|title| !title.is_empty())
                        .map(|title| title.split_whitespace().collect::<Vec<_>>().join(" "));
                    if item.turns == 0
                        && backend_title.is_none()
                        && active_id.as_deref() != Some(item.session_id.as_str())
                    {
                        continue;
                    }
                    let existing = view
                        .shell
                        .sidebar
                        .session_list
                        .sessions
                        .iter()
                        .find(|session| session.id == item.session_id)
                        .cloned();
                    let created_at = item
                        .created_at
                        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
                        .or_else(|| existing.as_ref().and_then(|session| session.created_at));
                    let updated_at = item
                        .updated_at
                        .and_then(|seconds| chrono::DateTime::from_timestamp(seconds as i64, 0))
                        .or_else(|| existing.as_ref().and_then(|session| session.updated_at))
                        .or(created_at);
                    let title_is_explicit = backend_title.is_some()
                        || existing
                            .as_ref()
                            .map(|session| session.title_is_explicit)
                            .unwrap_or(false);
                    let title = backend_title
                        .or_else(|| {
                            existing
                                .as_ref()
                                .map(|session| session.title.clone())
                                .filter(|title| {
                                    !title.trim().is_empty() && title != "Untitled chat"
                                })
                        })
                        .unwrap_or_else(|| "Untitled chat".to_string());
                    let mut session = SessionItem::with_optional_timestamps(
                        item.session_id.clone(),
                        title,
                        created_at,
                        updated_at,
                    )
                    .with_pinned(item.pinned)
                    .with_model(item.model.clone())
                    .with_cwd(item.cwd.clone())
                    .with_owner_agent(view.harness.agent_key_for_session(&item.session_id));
                    session.is_archived = item.archived;
                    session.message_count = item.turns;
                    session.title_is_explicit = title_is_explicit;
                    listed_ids.insert(item.session_id.clone());
                    sessions.push(session);
                }
                if let Some(active_id) = active_id {
                    if !listed_ids.contains(&active_id) {
                        if let Some(active) = view
                            .shell
                            .sidebar
                            .session_list
                            .sessions
                            .iter()
                            .find(|session| session.id == active_id)
                            .cloned()
                        {
                            listed_ids.insert(active_id);
                            sessions.push(active);
                        }
                    }
                }
                // Preserve non-HEX sessions (Claude, Codex, ACP) that the HEX
                // runtime's `session/list` does not know about.
                let existing_non_hex: Vec<SessionItem> = view
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .filter(|session| {
                        !listed_ids.contains(&session.id)
                            && !view.harness.is_hex_session(&session.id)
                    })
                    .cloned()
                    .collect();
                for session in existing_non_hex {
                    listed_ids.insert(session.id.clone());
                    sessions.push(session);
                }
                sessions.sort_by(|a, b| {
                    b.is_pinned
                        .cmp(&a.is_pinned)
                        .then_with(|| b.effective_timestamp().cmp(&a.effective_timestamp()))
                        .then_with(|| a.id.cmp(&b.id))
                });
                view.shell.sidebar.session_list_error = None;
                view.shell.sidebar.session_list.sessions = sessions;
                view.sync_session_list_metadata();
                view.shell.sidebar.session_list.selected_session_id = view
                    .shell
                    .active_session_id
                    .clone()
                    .filter(|id| listed_ids.contains(id));
                let stale: Vec<String> = view
                    .sessions
                    .iter()
                    .filter(|(id, _)| !listed_ids.contains(*id) && view.harness.is_hex_session(id))
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in stale {
                    view.forget_session_state(&id);
                    view.sessions.pop(&id);
                }
                view.schedule_session_title_hydration(cx);
                if let Some(restore_id) = view.pending_restore_session.take() {
                    if listed_ids.contains(&restore_id) {
                        view.switch_session(restore_id, cx);
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn schedule_session_title_hydration(&mut self, cx: &mut Context<Self>) {
        if !self.bridge.is_connected() {
            return;
        }
        let available = SESSION_TITLE_HYDRATION_CONCURRENCY
            .saturating_sub(self.title_hydration_in_flight.len());
        if available == 0 {
            return;
        }
        let candidates: Vec<String> = self
            .shell
            .sidebar
            .session_list
            .sessions
            .iter()
            .filter(|session| {
                !session.title_is_explicit
                    && session.message_count > 0
                    && is_placeholder_session_title(&session.title)
            })
            .filter(|session| {
                !self.title_hydration_in_flight.contains(&session.id)
                    && !self.title_hydration_attempted.contains(&session.id)
            })
            .take(available)
            .map(|session| session.id.clone())
            .collect();
        for session_id in candidates {
            self.start_session_title_hydration(session_id, cx);
        }
    }

    pub(super) fn start_session_title_hydration(
        &mut self,
        session_id: String,
        cx: &mut Context<Self>,
    ) {
        self.title_hydration_in_flight.insert(session_id.clone());
        self.title_hydration_attempted.insert(session_id.clone());
        let revision = self
            .session_title_revisions
            .get(&session_id)
            .copied()
            .unwrap_or(0);
        let generation = self.session_list_generation;
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let request_session = session_id.clone();
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move {
                    bridge
                        .history_content_page(&request_session, 0, "prompt", 0)
                        .await
                })
                .await;
            this.update(cx, |view, cx| {
                let current_revision = view
                    .session_title_revisions
                    .get(&session_id)
                    .copied()
                    .unwrap_or(0);
                let has_pending_title = view
                    .pending_inferred_session_titles
                    .contains_key(&session_id);
                let needs_title = view
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .find(|session| session.id == session_id)
                    .map(|session| {
                        !session.title_is_explicit
                            && session.message_count > 0
                            && (is_placeholder_session_title(&session.title) || has_pending_title)
                    })
                    .unwrap_or(false);
                if current_revision == revision && needs_title {
                    if let Some(title) = view.pending_inferred_session_titles.remove(&session_id) {
                        view.persist_inferred_session_title(&session_id, title, cx);
                    } else if view.session_list_generation == generation {
                        if let Ok(Ok(page)) = res {
                            let title = session_title_from_prompt(&page.content);
                            if title != "Untitled chat" {
                                view.persist_inferred_session_title(&session_id, title, cx);
                            } else {
                                view.title_hydration_in_flight.remove(&session_id);
                            }
                        } else {
                            view.title_hydration_in_flight.remove(&session_id);
                        }
                    } else {
                        view.title_hydration_in_flight.remove(&session_id);
                    }
                } else {
                    view.pending_inferred_session_titles.remove(&session_id);
                    view.title_hydration_in_flight.remove(&session_id);
                }
                view.schedule_session_title_hydration(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn persist_inferred_session_title(
        &mut self,
        session_id: &str,
        title: String,
        cx: &mut Context<Self>,
    ) {
        if self.llm_titled_sessions.contains(session_id)
            || self.explicitly_renamed_sessions.contains(session_id)
        {
            self.title_hydration_in_flight.remove(session_id);
            return;
        }
        let revision = self
            .session_title_revisions
            .get(session_id)
            .copied()
            .unwrap_or(0);
        let bridge = self.bridge.clone();
        let rt = self.rt.clone();
        let sid = session_id.to_string();
        let request_sid = sid.clone();
        let request_title = title;
        cx.spawn(async move |this, cx| {
            let res = rt
                .spawn(async move { bridge.rename_session(&request_sid, &request_title).await })
                .await;
            this.update(cx, |view, cx| {
                view.title_hydration_in_flight.remove(&sid);
                let pending_title = view.pending_inferred_session_titles.get(&sid).cloned();
                let current_revision = view.session_title_revisions.get(&sid).copied().unwrap_or(0);
                if current_revision == revision {
                    let confirmed_title = match &res {
                        Ok(Ok(resp)) if !resp.title.trim().is_empty() => Some(resp.title.clone()),
                        _ => None,
                    };
                    if let Some(response_title) = &confirmed_title {
                        if let Some(session) = view
                            .shell
                            .sidebar
                            .session_list
                            .sessions
                            .iter_mut()
                            .find(|session| session.id == sid)
                        {
                            if !session.title_is_explicit
                                && (is_placeholder_session_title(&session.title)
                                    || session.title == response_title.as_str())
                            {
                                session.title = response_title.clone();
                            }
                        }
                    }
                    if let Some(pending_title) = pending_title {
                        let needs_title = view
                            .shell
                            .sidebar
                            .session_list
                            .sessions
                            .iter()
                            .find(|session| session.id == sid)
                            .map(|session| {
                                !session.title_is_explicit
                                    && (is_placeholder_session_title(&session.title)
                                        || session.title == pending_title)
                            })
                            .unwrap_or(false);
                        if needs_title
                            && confirmed_title.as_deref() != Some(pending_title.as_str())
                            && view.title_hydration_in_flight.insert(sid.clone())
                        {
                            view.title_hydration_attempted.insert(sid.clone());
                            view.persist_inferred_session_title(&sid, pending_title, cx);
                        } else {
                            view.pending_inferred_session_titles.remove(&sid);
                        }
                    }
                } else {
                    view.pending_inferred_session_titles.remove(&sid);
                }
                view.schedule_session_title_hydration(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(super) fn start_event_pump(&mut self, cx: &mut Context<Self>) {
        // Drain every installed harness through one merged stream.
        let mut rx = self.harness.subscribe();
        let rt = self.rt.clone();
        cx.spawn(async move |this, cx| loop {
            let first = match rx.recv().await {
                Some(event) => event,
                None => break,
            };
            let mut batch = vec![first];
            rt.spawn(async { tokio::time::sleep(Duration::from_millis(16)).await })
                .await
                .ok();
            loop {
                match rx.try_recv() {
                    Ok(event) => {
                        let coalesced = batch.last_mut().is_some_and(|last| last.coalesce(&event));
                        if !coalesced {
                            batch.push(event);
                        }
                    }
                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => break,
                }
            }
            if this
                .update(cx, |view, cx| view.route_events(batch, cx))
                .is_err()
            {
                break;
            }
            if rx.is_closed() {
                break;
            }
        })
        .detach();
    }

    pub(super) fn route_events(&mut self, events: Vec<AcpEvent>, cx: &mut Context<Self>) {
        let before = (
            self.shell.feed.revision(),
            self.shell.composer.is_streaming,
            self.shell.composer.token_gauge.current_tokens,
            self.shell.composer.token_gauge.max_tokens,
            self.session_mode,
            self.shell.sidebar.provider_status.state,
            std::mem::discriminant(&self.shell.active_modal),
            self.shell.modal_queue.len(),
            self.supervisor_active,
            self.quick_ask_revision(),
        );
        let provider_updated = events.iter().any(|event| {
            matches!(
                event,
                AcpEvent::Connected { .. } | AcpEvent::StatusUpdate { .. }
            )
        });
        for event in events {
            self.route_event(event, cx);
        }
        self.sync_transport_state();
        self.maybe_trigger_startup_connected_popup(cx);
        let after = (
            self.shell.feed.revision(),
            self.shell.composer.is_streaming,
            self.shell.composer.token_gauge.current_tokens,
            self.shell.composer.token_gauge.max_tokens,
            self.session_mode,
            self.shell.sidebar.provider_status.state,
            std::mem::discriminant(&self.shell.active_modal),
            self.shell.modal_queue.len(),
            self.supervisor_active,
            self.quick_ask_revision(),
        );
        if provider_updated || before != after {
            cx.notify();
        }
    }

    pub(super) fn route_event(&mut self, event: AcpEvent, cx: &mut Context<Self>) {
        if let AcpEvent::Team(team_event) = &event {
            self.team_workspace.apply_event(team_event.clone());
            let selected = self.team_workspace.is_selected_event(team_event);
            let live_header = self.team_workspace.live_status().is_some();
            if selected && team_event.kind == "team/runtime_stopped" {
                self.team_workspace.mark_stopped();
            } else if selected
                && (self.show_teams || live_header || team_event.kind == "team/runtime_started")
                && matches!(
                    team_event.kind.as_str(),
                    "team/runtime_started"
                        | "team/lease_updated"
                        | "team/turn_committed"
                        | "team/activity"
                        | "team/peer_query_answered"
                        | "team/approval_requested"
                        | "team/approval_responded"
                )
            {
                self.run_team_action("refresh", cx);
            }
            cx.notify();
            return;
        }
        // Cloud account lifecycle pushes never belong to a session.
        if let AcpEvent::CloudAccount(cloud_event) = &event {
            let notice = match cloud_event.kind.as_str() {
                "account_logged_in" => format!(
                    "Signed in to HEX cloud{}",
                    cloud_event
                        .email
                        .as_deref()
                        .map(|e| format!(" as {e}"))
                        .unwrap_or_default(),
                ),
                "account_logged_out" => "Signed out of HEX cloud on this device.".to_string(),
                "account_registered" => "HEX cloud account created.".to_string(),
                "device_revoked" => format!(
                    "Device revoked: {}",
                    cloud_event.device_record_id.as_deref().unwrap_or("unknown")
                ),
                other => format!("Cloud event: {other}"),
            };
            self.shell.feed.add_system_notice(notice);
            self.refresh_cloud_status(cx);
            return;
        }

        // Turn usage feeds the context gauge on the active session only; other
        // sessions keep their own state and are not rendered right now.
        if let AcpEvent::TurnUsage {
            session_id,
            input_tokens,
            output_tokens,
            context_limit,
            ..
        } = &event
        {
            if self.notebooks_workspace.owns_acp_session(session_id) {
                return;
            }
            self.record_turn_usage(session_id, *input_tokens, *output_tokens, *context_limit);
            return;
        }

        let session_id = match &event {
            AcpEvent::TokenChunk { session_id, .. }
            | AcpEvent::ThoughtChunk { session_id, .. }
            | AcpEvent::TurnComplete { session_id }
            | AcpEvent::ToolCall { session_id, .. }
            | AcpEvent::ToolResult { session_id, .. }
            | AcpEvent::PermissionRequest { session_id, .. }
            | AcpEvent::ApprovalRequest { session_id, .. }
            | AcpEvent::PlanEntries { session_id, .. }
            | AcpEvent::ModeOptions { session_id, .. }
            | AcpEvent::CurrentMode { session_id, .. }
            | AcpEvent::ModeChanged { session_id, .. }
            | AcpEvent::SessionTitleUpdated { session_id, .. }
            | AcpEvent::TodosUpdated { session_id, .. }
            | AcpEvent::PlanArtifactReady { session_id, .. }
            | AcpEvent::ClarificationRequested(ClarifyRequestNotification { session_id, .. }) => {
                Some(session_id.clone())
            }
            _ => None,
        };

        let Some(sid) = session_id else {
            if let AcpEvent::Connected {
                kind,
                server_name,
                server_version,
                ..
            } = &event
            {
                if *kind != hex_harness::HarnessKind::Hex {
                    self.shell.sidebar.provider_status.provider_name = server_name.clone();
                    self.shell.handle_acp_event(event);
                    self.sync_transport_state();
                    return;
                }
                self.server_version = Some(format!("{server_name} {server_version}"));
                self.refresh_extensions(cx);
                if !self.extensions_page.discovery_loaded {
                    self.search_extensions(false, cx);
                }
                // Sessions discarded while offline could not be deleted at the
                // runtime; clean them up now that the bridge is back.
                let pending_discards = std::mem::take(&mut self.pending_session_discards);
                for session_id in pending_discards {
                    self.discard_runtime_session(session_id, false, cx);
                }
                // Processes created before this window opened (or while it was
                // disconnected) must reach the rail without a running turn.
                self.reload_processes(cx);
                self.ensure_sidebar_process_poll(cx);
                if self.show_tasks
                    && self.cloud_tasks.signed_in
                    && !self.cloud_tasks.loaded
                    && !self.cloud_tasks.busy
                {
                    self.refresh_cloud_tasks(cx);
                }
            }
            if let AcpEvent::Disconnected { kind, reason } = &event {
                if *kind == hex_harness::HarnessKind::Hex {
                    self.shell.feed.add_system_notice(format!(
                        "Connection to the HEX runtime was lost ({reason}); reconnecting…"
                    ));
                    self.sidebar_processes.clear();
                    self.sidebar_processes_rev = self.sidebar_processes_rev.wrapping_add(1);
                    self.shell.handle_acp_event(event);
                    self.begin_supervision(cx);
                } else {
                    self.settle_harness_disconnect(*kind, reason, cx);
                }
                return;
            }
            if let AcpEvent::Diagnostic { kind, line } = &event {
                let history = self.harness_diagnostics.entry(*kind).or_default();
                history.push(line.clone());
                if history.len() > 64 {
                    let overflow = history.len() - 64;
                    history.drain(..overflow);
                }
                if *kind != hex_harness::HarnessKind::Hex
                    && (line.starts_with("Could not ")
                        || line.starts_with("unreadable ")
                        || line.contains("error")
                        || line.contains("Error"))
                {
                    self.shell
                        .feed
                        .add_system_notice(format!("{}: {line}", kind.display_name()));
                    cx.notify();
                }
                return;
            }
            if let AcpEvent::Auth(state) = &event {
                if !state.signed_in {
                    if let Some(detail) = &state.detail {
                        self.shell.feed.add_system_notice(format!(
                            "{} authentication required: {detail}",
                            state.provider
                        ));
                    }
                }
                self.sync_transport_state();
                cx.notify();
                return;
            }
            if let AcpEvent::ExtensionsChanged { .. } = &event {
                let can_refresh = !matches!(
                    &self.shell.active_modal,
                    ActiveModal::Extensions(modal) if modal.busy
                );
                if can_refresh {
                    self.refresh_extensions(cx);
                    return;
                }
            }
            self.shell.handle_acp_event(event);
            self.sync_transport_state();
            return;
        };

        // Approvals belong to the window that owns their session. The bridge
        // broadcasts every event to every window, so other windows must not
        // surface a modal (or notification) for a session they never hosted;
        // those windows just keep streaming normally.
        if let AcpEvent::ApprovalRequest {
            approval_id,
            session_id,
            tool_name,
            risk_level,
            command,
            description,
            ..
        } = event
        {
            self.open_harness_approval(
                session_id,
                approval_id,
                tool_name,
                risk_level,
                command,
                description,
                cx,
            );
            return;
        }

        if let AcpEvent::PermissionRequest {
            session_id,
            request_id,
            title,
            detail,
            options,
        } = event
        {
            let command = detail.clone().unwrap_or_else(|| title.clone());
            let description = if options.is_empty() {
                detail
            } else {
                let labels = options
                    .iter()
                    .map(|option| option.name.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ");
                Some(match detail {
                    Some(text) if !text.is_empty() => format!("{text}\nOptions: {labels}"),
                    _ => format!("Options: {labels}"),
                })
            };
            self.open_harness_approval(
                session_id,
                request_id,
                title,
                "R3".to_string(),
                command,
                description,
                cx,
            );
            return;
        }

        if let AcpEvent::ModeOptions { session_id, modes } = event {
            self.session_mode_options.insert(session_id, modes);
            self.sync_transport_state();
            cx.notify();
            return;
        }

        if let AcpEvent::CurrentMode {
            session_id,
            mode_id,
        } = event
        {
            let mapped = match mode_id.as_str() {
                "plan" => SessionMode::Plan,
                "code" => SessionMode::Code,
                "chat" => SessionMode::Chat,
                _ => SessionMode::Agent,
            };
            self.apply_session_mode(&session_id, mapped);
            self.sync_transport_state();
            cx.notify();
            return;
        }

        if let AcpEvent::ConfigOptions {
            session_id,
            options,
        } = event
        {
            let is_active = self.shell.active_session_id.as_deref() == Some(session_id.as_str());
            let reported = options.clone();
            let mut options = options;
            self.merge_persisted_config_options(&mut options);
            self.session_config_options
                .insert(session_id.clone(), options.clone());
            if is_active {
                if let ActiveModal::Settings(modal) = &mut self.shell.active_modal {
                    modal.set_session_config_options(options);
                }
            }
            self.reapply_persisted_config_options(session_id, &reported, cx);
            cx.notify();
            return;
        }

        if let AcpEvent::PlanEntries {
            session_id,
            entries,
        } = event
        {
            let todos = entries
                .into_iter()
                .enumerate()
                .map(|(index, entry)| TodoItem {
                    id: format!("plan_{index}"),
                    content: entry.content,
                    status: match entry.status {
                        hex_harness::PlanEntryStatus::Pending => {
                            hex_protocol::models::TodoStatus::Pending
                        }
                        hex_harness::PlanEntryStatus::InProgress => {
                            hex_protocol::models::TodoStatus::InProgress
                        }
                        hex_harness::PlanEntryStatus::Completed => {
                            hex_protocol::models::TodoStatus::Completed
                        }
                        hex_harness::PlanEntryStatus::Failed => {
                            hex_protocol::models::TodoStatus::Cancelled
                        }
                    },
                    parent: None,
                    updated_at: None,
                })
                .collect();
            self.apply_todo_snapshot(&session_id, todos);
            self.sync_transport_state();
            cx.notify();
            return;
        }

        if let AcpEvent::ModeChanged { session_id, mode } = &event {
            if self.notebooks_workspace.owns_acp_session(session_id) {
                return;
            }
            self.apply_session_mode(session_id, *mode);
            self.sync_transport_state();
            return;
        }

        if let AcpEvent::SessionTitleUpdated { session_id, title } = &event {
            if self.notebooks_workspace.owns_acp_session(session_id) {
                return;
            }
            let trimmed = title.trim();
            let already_titled = self.explicitly_renamed_sessions.contains(session_id)
                || self.llm_titled_sessions.contains(session_id)
                || self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter()
                    .any(|session| {
                        session.id == *session_id
                            && session.title_is_explicit
                            && !is_placeholder_session_title(&session.title)
                    });
            if !trimmed.is_empty() && !already_titled {
                self.llm_titled_sessions.insert(session_id.clone());
                self.pending_inferred_session_titles.remove(session_id);
                self.title_hydration_in_flight.remove(session_id);
                let rev = self
                    .session_title_revisions
                    .entry(session_id.clone())
                    .or_insert(0);
                *rev += 1;
                if let Some(session) = self
                    .shell
                    .sidebar
                    .session_list
                    .sessions
                    .iter_mut()
                    .find(|session| session.id == *session_id)
                {
                    session.title = trimmed.to_string();
                    session.title_is_explicit = true;
                }
                cx.notify();
            }
            return;
        }

        match event {
            AcpEvent::TodosUpdated { session_id, todos } => {
                self.apply_todo_snapshot(&session_id, todos);
                self.sync_transport_state();
                cx.notify();
                return;
            }
            AcpEvent::PlanArtifactReady { session_id, plan } => {
                self.apply_plan_artifact(&session_id, plan);
                self.sync_transport_state();
                cx.notify();
                return;
            }
            AcpEvent::ClarificationRequested(request) => {
                self.apply_clarification_request(request);
                self.sync_transport_state();
                cx.notify();
                return;
            }
            _ => {}
        }

        if self.notebooks_workspace.owns_acp_session(&sid)
            && self.handle_notebook_acp_event(event.clone(), cx)
        {
            return;
        }

        let is_active = self.shell.active_session_id.as_deref() == Some(sid.as_str());
        let running = self.running_turns.contains(&sid);
        let turn_assistant = self.turn_assistants.get(&sid).cloned();
        // Elapsed reasoning time only when this notification ends the turn.
        let thought_elapsed = if matches!(event, AcpEvent::TurnComplete { .. }) {
            self.thought_starts
                .remove(&sid)
                .map(|t| t.elapsed().as_secs_f64())
        } else {
            None
        };
        // Stamp the reasoning clock before the feed borrow (same field can't
        // be touched while `feed` aliases into `self`).
        if matches!(event, AcpEvent::ThoughtChunk { .. }) {
            self.thought_starts
                .entry(sid.clone())
                .or_insert_with(Instant::now);
        }

        let mut refresh_git_after_event = false;
        let mut refresh_subagents_sid: Option<String> = None;
        {
            let feed: &mut MessageFeed = if is_active {
                &mut self.shell.feed
            } else if let Some(state) =
                Self::cached_session_mut_parts(&mut self.tab_sessions, &mut self.sessions, &sid)
            {
                &mut state.feed
            } else {
                self.sync_transport_state();
                return;
            };

            match event {
                AcpEvent::TokenChunk { text, .. } => {
                    let mut changed = false;
                    if let Some(assistant) = turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        // While the turn is running always append; after the
                        // authoritative response only fill a still-empty message
                        // (late deltas must not duplicate the final text).
                        if running || assistant.content.is_empty() {
                            assistant.content.push_str(&text);
                            changed = true;
                        }
                    } else if running {
                        if !feed.is_streaming {
                            feed.start_assistant_streaming();
                        }
                        feed.append_streaming_chunk(&text);
                    }
                    if changed {
                        feed.mark_changed();
                    }
                }
                AcpEvent::ThoughtChunk { text, .. } => {
                    if let Some(assistant) = turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        assistant.append_thought_chunk(&text);
                        feed.mark_changed();
                    }
                }
                AcpEvent::TurnComplete { session_id } => {
                    feed.finish_streaming();
                    if let Some(assistant) = turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        assistant.finish_work(thought_elapsed);
                        feed.mark_changed();
                    }
                    let sid = session_id.clone();
                    refresh_git_after_event = true;
                    refresh_subagents_sid = Some(sid);
                }
                AcpEvent::ToolCall {
                    session_id,
                    call_id,
                    tool_name,
                    arguments_json,
                } => {
                    if is_planning_tool(&tool_name) {
                        return;
                    }
                    let is_subagent_tool = matches!(
                        tool_name.as_str(),
                        "delegate" | "subagent_status" | "subagent_wait"
                    );
                    let mut card = ToolCallCard::new(call_id, tool_name, arguments_json);
                    if let Some(presentation) =
                        self.extension_presentation.card_for_tool(&card.tool_name)
                    {
                        card = card.with_presentation(presentation.clone());
                    }
                    let mut changed = false;
                    match turn_assistant
                        .as_deref()
                        .and_then(|id| find_assistant_mut(feed, id))
                    {
                        Some(assistant) => {
                            assistant.push_tool_call(card);
                            changed = true;
                        }
                        None => feed.add_tool_call(card),
                    }
                    if changed {
                        feed.mark_changed();
                    }
                    if is_subagent_tool {
                        refresh_subagents_sid = Some(session_id);
                    }
                }
                AcpEvent::ToolResult {
                    call_id,
                    output_text,
                    is_error,
                    diff,
                    ..
                } => {
                    feed.update_tool_result(&call_id, &output_text, is_error, diff.as_deref());
                }
                _ => {}
            }

            if let Some(assistant) = turn_assistant
                .as_deref()
                .and_then(|id| find_assistant_mut(feed, id))
            {
                assistant.model_name = self.current_model.clone();
            }
        }

        if refresh_git_after_event {
            self.start_git_branch_lookup(cx);
        }
        if let Some(sid) = refresh_subagents_sid {
            self.refresh_session_subagents(sid, cx);
        }

        self.sync_transport_state();
    }

    pub(super) fn apply_todo_snapshot(&mut self, session_id: &str, todos: Vec<TodoItem>) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            let was_empty = self.planning.todos.is_empty();
            let was_complete = todos_all_complete(&self.planning.todos);
            let now_complete = todos_all_complete(&todos);
            self.planning.todos = todos;
            if was_empty || was_complete != now_complete {
                self.todos_expanded = !now_complete;
            }
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.planning.todos = todos;
        } else {
            self.deferred_planning(session_id).state.todos = todos;
        }
    }

    pub(super) fn apply_plan_artifact(&mut self, session_id: &str, plan: PlanArtifact) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.shell
                .feed
                .add_plan_artifact(PlanArtifactCard::new(plan));
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.feed.add_plan_artifact(PlanArtifactCard::new(plan));
        } else {
            self.deferred_planning(session_id).plans.push(plan);
        }
    }

    pub(super) fn apply_clarification_request(&mut self, request: ClarifyRequestNotification) {
        let session_id = request.session_id.clone();
        let replaced = if self.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
            self.planning.request_clarification(request)
        } else if let Some(state) = self.cached_session_mut(&session_id) {
            state.planning.request_clarification(request)
        } else {
            self.deferred_planning(&session_id)
                .state
                .request_clarification(request)
        };
        if let Some(previous) = replaced {
            self.record_clarify_outcome(
                &session_id,
                ClarifyCard {
                    request: previous,
                    outcome: ClarifyOutcome::Closed(
                        "Superseded by a new clarification.".to_string(),
                    ),
                },
            );
        }
    }

    pub(super) fn record_clarify_outcome(&mut self, session_id: &str, card: ClarifyCard) {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.shell.feed.add_clarify_card(card);
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.feed.add_clarify_card(card);
        } else {
            self.deferred_planning(session_id)
                .clarify_history
                .push(card);
        }
    }

    pub(super) fn finish_clarification(&mut self, session_id: &str, clarify_id: &str) -> bool {
        if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.planning.finish_clarification(clarify_id)
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state.planning.finish_clarification(clarify_id)
        } else {
            self.pending_planning
                .get_mut(session_id)
                .is_some_and(|deferred| deferred.state.finish_clarification(clarify_id))
        }
    }

    pub(super) fn close_clarification(&mut self, session_id: &str, reason: String) {
        let request = if self.shell.active_session_id.as_deref() == Some(session_id) {
            self.planning
                .clarification
                .take()
                .map(|state| state.request)
        } else if let Some(state) = self.cached_session_mut(session_id) {
            state
                .planning
                .clarification
                .take()
                .map(|state| state.request)
        } else {
            self.pending_planning
                .get_mut(session_id)
                .and_then(|deferred| deferred.state.clarification.take())
                .map(|state| state.request)
        };
        if let Some(request) = request {
            self.record_clarify_outcome(
                session_id,
                ClarifyCard {
                    request,
                    outcome: ClarifyOutcome::Closed(reason),
                },
            );
        }
    }

    pub(super) fn sync_transport_state(&mut self) {
        let running = self.active_turn_running();
        self.shell.composer.set_streaming(running);
        let adapter_connected = match self.shell.active_session_id.as_deref() {
            Some(sid) if !self.harness.is_hex_session(sid) => {
                self.harness.adapter_for_session(sid).is_connected()
            }
            _ if !self.harness.is_hex_active() => self.harness.active_adapter().is_connected(),
            _ => self.bridge.is_connected(),
        };
        let is_hex_context = match self.shell.active_session_id.as_deref() {
            Some(sid) => self.harness.is_hex_session(sid),
            None => self.harness.is_hex_active(),
        };
        self.shell.sidebar.provider_status.state = if is_hex_context && self.supervisor_active {
            ProviderState::Reconnecting
        } else if !adapter_connected {
            ProviderState::Offline
        } else if running {
            ProviderState::Generating
        } else {
            ProviderState::Connected
        };
    }

    pub(super) fn open_harness_approval(
        &mut self,
        session_id: String,
        approval_id: String,
        tool_name: String,
        risk_level: String,
        command: String,
        description: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let owns_request = self.shell.active_session_id.as_deref() == Some(session_id.as_str())
            || self.cached_session_exists(&session_id);
        if !owns_request {
            self.sync_transport_state();
            return;
        }
        let mut modal = ToolApprovalModal::new(
            approval_id.clone(),
            tool_name.clone(),
            command.clone(),
            risk_level.clone(),
        );
        modal.session_id = Some(session_id.clone());
        if let Some(desc) = description.clone() {
            modal = modal.with_description(desc);
        }
        let queued_behind_modal = self.shell.active_modal.is_open();
        self.shell.open_approval(modal);
        if queued_behind_modal {
            self.show_toast(
                format!("Approval queued ({tool_name}) — check Needs you"),
                cx,
            );
        }
        self.notify_approval_needed(&tool_name, &command, description.as_deref());

        let summary_source = if command.trim().is_empty() {
            description.as_deref().unwrap_or_default()
        } else {
            command.as_str()
        };
        let summary: String = summary_source.chars().take(200).collect();
        let summary = if summary.trim().is_empty() {
            tool_name.clone()
        } else {
            summary
        };
        let feed: &mut MessageFeed =
            if self.shell.active_session_id.as_deref() == Some(session_id.as_str()) {
                &mut self.shell.feed
            } else {
                match self.cached_session_mut(&session_id) {
                    Some(state) => &mut state.feed,
                    None => {
                        self.sync_transport_state();
                        return;
                    }
                }
            };
        feed.add_approval_card(ApprovalCard::new(
            approval_id,
            tool_name,
            summary,
            risk_level,
        ));
        self.sync_transport_state();
    }

    pub(super) fn settle_harness_disconnect(
        &mut self,
        kind: hex_harness::HarnessKind,
        reason: &str,
        cx: &mut Context<Self>,
    ) {
        let affected_turns: Vec<String> = self
            .running_turns
            .iter()
            .filter(|sid| self.harness.kind_for_session(sid) == kind)
            .cloned()
            .collect();
        for sid in &affected_turns {
            self.mark_turn_finished(sid);
            self.turn_started.remove(sid);
            let elapsed = self
                .thought_starts
                .remove(sid)
                .map(|start| start.elapsed().as_secs_f64());
            let assistant_id = self.turn_assistants.remove(sid);
            let dismissed = self.shell.dismiss_approvals_for_session(sid);
            if self.shell.active_session_id.as_deref() == Some(sid.as_str()) {
                self.shell.feed.finish_streaming();
                if let Some(assistant) = assistant_id
                    .as_deref()
                    .and_then(|id| find_assistant_mut(&mut self.shell.feed, id))
                {
                    assistant.finish_work(elapsed);
                    self.shell.feed.mark_changed();
                }
                for approval_id in dismissed {
                    self.shell
                        .feed
                        .update_approval_state(&approval_id, ApprovalCardState::Denied);
                }
            } else if let Some(state) = self.cached_session_mut(sid) {
                state.feed.finish_streaming();
                if let Some(assistant) = assistant_id
                    .as_deref()
                    .and_then(|id| find_assistant_mut(&mut state.feed, id))
                {
                    assistant.finish_work(elapsed);
                    state.feed.mark_changed();
                }
                for approval_id in dismissed {
                    state
                        .feed
                        .update_approval_state(&approval_id, ApprovalCardState::Denied);
                }
            }
            self.close_clarification(sid, format!("{} disconnected.", kind.display_name()));
        }
        self.shell
            .feed
            .add_system_notice(format!("{} disconnected ({reason}).", kind.display_name()));
        self.sync_transport_state();
        cx.notify();
    }

    pub(super) fn active_turn_running(&self) -> bool {
        self.shell
            .active_session_id
            .as_deref()
            .map(|id| self.running_turns.contains(id))
            .unwrap_or(false)
    }
}
