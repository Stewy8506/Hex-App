//! Harness adapter registry: instance resolution, event fan-in, and the
//! session catalog that routes every UI session to its backend.
//!
//! Protocol translation is confined to the adapters in this module. View code
//! asks the registry for capabilities, never for a harness name.

pub mod acp;
pub mod claude;
pub mod codex;
pub mod hex;
pub mod launch;
pub mod opencode;
pub mod qoder;
mod util;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub use acp::AcpAdapter;
pub use claude::ClaudeAdapter;
pub use codex::CodexAdapter;
pub use hex::HexAdapter;

use hex_harness::{
    default_catalog_path, CatalogEntry, HarnessAdapter, HarnessCapabilities, HarnessEventBus,
    HarnessInstance, HarnessInstanceId, HarnessKind, SessionCatalog,
};

/// Owns every configured adapter and the durable session catalog.
pub struct HarnessRegistry {
    instances: BTreeMap<HarnessInstanceId, Arc<dyn HarnessAdapter>>,
    /// Fan-in bus every adapter forwards into, so the cockpit drains one stream.
    bus: HarnessEventBus,
    catalog: Arc<Mutex<SessionCatalog>>,
    catalog_path: Option<PathBuf>,
    catalog_error: Arc<Mutex<Option<String>>>,
    active: HarnessInstanceId,
    hex: Arc<HexAdapter>,
    /// Every harness this machine could launch, installed or not. Kept so the
    /// settings surface can offer install hints without re-scanning `PATH`.
    discovery: Vec<launch::HarnessCandidate>,
}

impl std::fmt::Debug for HarnessRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarnessRegistry")
            .field("instances", &self.instances.keys().collect::<Vec<_>>())
            .field("active", &self.active)
            .field(
                "sessions",
                &self.catalog.lock().map(|c| c.len()).unwrap_or(0),
            )
            .finish()
    }
}

impl HarnessRegistry {
    /// Registry seeded with the built-in HEX Agent adapter, persisting the
    /// catalog beside `preferences.json`.
    pub fn new(bridge: crate::acp_bridge::AcpBridge) -> Self {
        let path = crate::preferences::default_config_dir().map(|dir| default_catalog_path(&dir));
        Self::with_catalog_path(bridge, path)
    }

    /// Registry with an explicit catalog path (`None` keeps it in memory).
    pub fn with_catalog_path(
        bridge: crate::acp_bridge::AcpBridge,
        catalog_path: Option<PathBuf>,
    ) -> Self {
        let path = std::env::var_os("PATH").unwrap_or_default();
        Self::with_catalog_and_path(bridge, catalog_path, &path)
    }

    /// Registry seeded against an explicit `PATH`, keeping discovery isolated
    /// from the ambient host environment when needed.
    pub fn with_catalog_and_path(
        bridge: crate::acp_bridge::AcpBridge,
        catalog_path: Option<PathBuf>,
        path: &std::ffi::OsStr,
    ) -> Self {
        let catalog = catalog_path
            .as_deref()
            .map(SessionCatalog::load_or_default)
            .unwrap_or_default();
        let hex = Arc::new(HexAdapter::new(bridge));
        let mut registry = Self {
            instances: BTreeMap::new(),
            bus: HarnessEventBus::default(),
            catalog: Arc::new(Mutex::new(catalog)),
            catalog_path,
            catalog_error: Arc::new(Mutex::new(None)),
            active: HarnessInstanceId::hex(),
            hex,
            discovery: Vec::new(),
        };
        registry.install(registry.hex.clone());
        registry.refresh_discovery_with_path(path);
        registry
    }

    /// Re-scan `PATH` and the cached ACP registry document, installing an
    /// adapter for every agent that became available. Already-installed
    /// adapters keep their live connections; the return value counts them.
    pub fn refresh_discovery(&mut self) -> usize {
        let path = std::env::var_os("PATH").unwrap_or_default();
        self.refresh_discovery_with_path(&path)
    }

    /// Re-scan a caller-supplied `PATH`, installing every available backend.
    pub fn refresh_discovery_with_path(&mut self, path: &std::ffi::OsStr) -> usize {
        let mut candidates = launch::builtin_candidates_with_path(path);
        candidates.push(launch::claude_candidate(path));
        candidates.push(launch::codex_candidate(path));
        candidates.push(launch::qoder_candidate(path));
        // A cached copy of the published ACP registry document (`acp_registry.json`
        // beside `preferences.json`) widens discovery without a network client.
        if let Some(document) = cached_registry_document() {
            if let Ok(extra) = launch::candidates_from_registry(&document, path) {
                for candidate in extra {
                    if !candidates.iter().any(|known| known.id == candidate.id) {
                        candidates.push(candidate);
                    }
                }
            }
        }
        self.discovery = candidates;
        let missing: Vec<launch::HarnessCandidate> = self
            .discovery
            .iter()
            .filter(|candidate| candidate.available)
            .filter(|candidate| {
                !self
                    .instances
                    .contains_key(&HarnessInstanceId::new(&candidate.id))
            })
            .cloned()
            .collect();
        for candidate in missing {
            let instance = candidate.into_instance();
            let adapter: Arc<dyn HarnessAdapter> = match instance.kind {
                HarnessKind::Acp | HarnessKind::Qoder => Arc::new(AcpAdapter::new(instance)),
                HarnessKind::Codex => Arc::new(CodexAdapter::new(instance)),
                HarnessKind::Claude => Arc::new(ClaudeAdapter::new(instance)),
                HarnessKind::Hex => continue,
            };
            self.install(adapter);
        }
        self.instances.len()
    }

    /// Every harness this machine could launch, installed or not.
    pub fn discovery(&self) -> &[launch::HarnessCandidate] {
        &self.discovery
    }

    /// The instance the operator last chose.
    pub fn active_id(&self) -> &HarnessInstanceId {
        &self.active
    }

    /// Whether an adapter is installed for `instance_id`.
    pub fn contains(&self, instance_id: &str) -> bool {
        self.instances
            .contains_key(&HarnessInstanceId::new(instance_id))
    }

    /// The built-in HEX adapter (its bridge also exposes hex-only RPCs that the
    /// trait deliberately does not model: teams, vault, extensions, cloud).
    pub fn hex(&self) -> Arc<HexAdapter> {
        Arc::clone(&self.hex)
    }

    /// The HEX transport, for hex-only protocol surfaces.
    pub fn hex_bridge(&self) -> crate::acp_bridge::AcpBridge {
        self.hex.bridge().clone()
    }

    /// Register another adapter and forward its events into the shared bus.
    pub fn install(&mut self, adapter: Arc<dyn HarnessAdapter>) {
        let instance_id = adapter.instance().id.clone();
        if let std::collections::btree_map::Entry::Occupied(mut existing) =
            self.instances.entry(instance_id.clone())
        {
            existing.insert(adapter);
            return;
        }
        let mut events = adapter.events().subscribe();
        let bus = self.bus.clone();
        crate::chat::app_runtime().spawn(async move {
            while let Some(event) = events.recv().await {
                bus.send(event);
            }
        });
        self.instances.insert(instance_id, adapter);
    }

    /// Every installed adapter, in stable instance-id order.
    pub fn adapters(&self) -> Vec<Arc<dyn HarnessAdapter>> {
        self.instances.values().cloned().collect()
    }

    pub fn adapter_for_instance(&self, id: &HarnessInstanceId) -> Option<Arc<dyn HarnessAdapter>> {
        self.instances.get(id).cloned()
    }

    /// Adapter that owns `session_id`, falling back to the HEX adapter for
    /// sessions created before the catalog existed.
    pub fn adapter_for_session(&self, session_id: &str) -> Arc<dyn HarnessAdapter> {
        let instance = self
            .catalog
            .lock()
            .map(|catalog| catalog.instance_for(session_id))
            .unwrap_or_else(|_| HarnessInstanceId::hex());
        self.adapter_for_instance(&instance)
            .unwrap_or_else(|| Arc::clone(&self.hex) as Arc<dyn HarnessAdapter>)
    }

    /// Capabilities of the harness that owns `session_id`.
    pub fn capabilities_for_session(&self, session_id: &str) -> HarnessCapabilities {
        self.adapter_for_session(session_id).capabilities()
    }

    /// True when this session is served by the built-in HEX runtime, the only
    /// harness with the paged transcript and superset RPCs.
    pub fn is_hex_session(&self, session_id: &str) -> bool {
        self.adapter_for_session(session_id).kind() == HarnessKind::Hex
    }

    /// Kind of the harness that owns a session.
    pub fn kind_for_session(&self, session_id: &str) -> HarnessKind {
        self.adapter_for_session(session_id).kind()
    }

    /// Stable identity of the agent a session or instance belongs to, used to
    /// scope chat lists to the active agent. Claude's native CLI and its ACP
    /// fallback are one agent; other ACP agents stay distinct per instance.
    pub fn agent_key_for_instance(&self, id: &HarnessInstanceId) -> String {
        let kind = self.adapter_for_instance(id).map(|adapter| adapter.kind());
        Self::agent_key(kind, id.as_str())
    }

    /// Agent identity for the harness that owns `session_id`; unrouted
    /// sessions are HEX's.
    pub fn agent_key_for_session(&self, session_id: &str) -> String {
        if let Ok(catalog) = self.catalog.lock() {
            if let Some(entry) = catalog.get(session_id) {
                return Self::agent_key(Some(entry.kind), entry.instance_id.as_str());
            }
        }
        Self::agent_key(Some(HarnessKind::Hex), HarnessInstanceId::hex().as_str())
    }

    fn agent_key(kind: Option<HarnessKind>, instance_id: &str) -> String {
        match kind {
            Some(HarnessKind::Claude) => "claude".to_string(),
            Some(HarnessKind::Codex) => "codex".to_string(),
            Some(HarnessKind::Qoder) => "qoder".to_string(),
            Some(HarnessKind::Acp) => {
                if Self::primary_for_fallback(instance_id) == Some("claude-native") {
                    "claude".to_string()
                } else {
                    instance_id.to_string()
                }
            }
            _ => "hex".to_string(),
        }
    }

    /// Resolve a session on its owning adapter for a resume attempt.
    pub fn resume_target(&self, session_id: &str) -> Option<CatalogEntry> {
        self.catalog
            .lock()
            .ok()
            .and_then(|catalog| catalog.resume_target(session_id).cloned())
    }

    /// True when the owning harness cannot resume this session, so the UI must
    /// replay history read-only instead.
    pub fn needs_transcript_replay(&self, session_id: &str) -> bool {
        self.catalog
            .lock()
            .ok()
            .map(|catalog| catalog.needs_transcript_replay(session_id))
            .unwrap_or(false)
    }

    /// Capabilities of the instance new sessions are created on.
    pub fn active_capabilities(&self) -> HarnessCapabilities {
        self.adapter_for_instance(&self.active)
            .map(|adapter| adapter.capabilities())
            .unwrap_or_else(HarnessCapabilities::hex)
    }

    pub fn active_instance_id(&self) -> HarnessInstanceId {
        self.active.clone()
    }

    /// True when new sessions go to the built-in HEX runtime.
    pub fn is_hex_active(&self) -> bool {
        self.active == HarnessInstanceId::hex()
    }

    /// Adapter new sessions are created on.
    pub fn active_adapter(&self) -> Arc<dyn HarnessAdapter> {
        self.adapter_for_instance(&self.active)
            .unwrap_or_else(|| Arc::clone(&self.hex) as Arc<dyn HarnessAdapter>)
    }

    pub fn active_instance_name(&self) -> String {
        self.active_instance()
            .map(|instance| instance.name)
            .unwrap_or_else(|| HarnessKind::Hex.display_name().to_string())
    }

    pub fn active_instance(&self) -> Option<HarnessInstance> {
        self.adapter_for_instance(&self.active)
            .map(|adapter| adapter.instance().clone())
    }

    /// Mapping from an ACP registry fallback id to its primary first-class
    /// native instance id (mirroring T3 Code's `acpRegistryAgentIds` table).
    pub const FIRST_CLASS_ACP_FALLBACKS: &[(&'static str, &'static str)] =
        &[("claude-acp", "claude-native")];

    /// Primary native id that supersedes `fallback_id`, if any.
    pub fn primary_for_fallback(fallback_id: &str) -> Option<&'static str> {
        Self::FIRST_CLASS_ACP_FALLBACKS
            .iter()
            .find(|(fallback, _)| *fallback == fallback_id)
            .map(|(_, primary)| *primary)
    }

    /// Automatic ACP fallback id for `primary_id`, if any.
    pub fn fallback_for_primary(primary_id: &str) -> Option<&'static str> {
        Self::FIRST_CLASS_ACP_FALLBACKS
            .iter()
            .find(|(_, primary)| *primary == primary_id)
            .map(|(fallback, _)| *fallback)
    }

    /// Resolve a user-requested or saved harness id, preferring native over ACP
    /// and falling back automatically to ACP when only the fallback exists.
    pub fn resolve_preferred_instance_id(&self, requested_id: &str) -> HarnessInstanceId {
        if let Some(primary) = Self::primary_for_fallback(requested_id) {
            if self.contains(primary) {
                return HarnessInstanceId::new(primary);
            }
        }
        if self.contains(requested_id) {
            return HarnessInstanceId::new(requested_id);
        }
        if let Some(fallback) = Self::fallback_for_primary(requested_id) {
            if self.contains(fallback) {
                return HarnessInstanceId::new(fallback);
            }
        }
        HarnessInstanceId::hex()
    }

    /// Whether `instance_id` is an ACP fallback that should stay hidden from
    /// user pickers (shown only when native is absent and the fallback is usable).
    fn is_hidden_fallback(&self, instance_id: &str) -> bool {
        let Some(primary) = Self::primary_for_fallback(instance_id) else {
            return false;
        };
        if self.active.as_str() == instance_id {
            return false;
        }
        self.contains(primary) || !self.contains(instance_id)
    }

    /// Discovered candidates deduplicated for user-facing pickers: hides
    /// `claude-acp` whenever native Claude is installed or neither exists.
    pub fn visible_candidates(&self) -> Vec<launch::HarnessCandidate> {
        self.discovery
            .iter()
            .filter(|candidate| !self.is_hidden_fallback(&candidate.id))
            .cloned()
            .collect()
    }

    /// Choose the instance new sessions are created on, falling back
    /// automatically from `claude-native` to `claude-acp` when only ACP exists.
    /// Unknown ids are ignored so a stale preference cannot strand the composer.
    pub fn set_active(&mut self, id: &HarnessInstanceId) -> bool {
        if self.instances.contains_key(id) {
            self.active = id.clone();
            true
        } else if let Some(fallback) = Self::fallback_for_primary(id.as_str()) {
            let fallback_id = HarnessInstanceId::new(fallback);
            if self.instances.contains_key(&fallback_id) {
                self.active = fallback_id;
                true
            } else {
                false
            }
        } else {
            false
        }
    }

    /// Picker rows: `(instance, capabilities)` for every user-facing installed
    /// adapter, hiding superseded ACP fallbacks just like T3's first-class set.
    pub fn picker_rows(&self) -> Vec<(HarnessInstance, HarnessCapabilities)> {
        self.instances
            .values()
            .filter(|adapter| !self.is_hidden_fallback(adapter.instance().id.as_str()))
            .map(|adapter| (adapter.instance().clone(), adapter.capabilities()))
            .collect()
    }

    /// Merged event stream for the cockpit's tick pump.
    pub fn subscribe(&self) -> hex_harness::HarnessEventReceiver {
        self.bus.subscribe()
    }

    /// Record (or refresh) the routing entry for a UI session on its owning
    /// instance and persist. The owner must be explicit: the active switcher
    /// agent is not evidence of which harness served a session.
    pub fn record_session_on(
        &self,
        instance_id: &HarnessInstanceId,
        session_id: &str,
        native_session_id: &str,
        can_resume: bool,
    ) {
        let kind = self
            .adapter_for_instance(instance_id)
            .map(|adapter| adapter.kind())
            .unwrap_or(HarnessKind::Hex);
        if let Ok(mut catalog) = self.catalog.lock() {
            catalog.record_session(session_id, instance_id, kind, native_session_id, can_resume);
        }
        self.persist();
    }

    pub fn forget_session(&self, session_id: &str) {
        if let Ok(mut catalog) = self.catalog.lock() {
            catalog.remove(session_id);
        }
        self.persist();
    }

    pub fn catalog_entry(&self, session_id: &str) -> Option<CatalogEntry> {
        self.catalog
            .lock()
            .ok()
            .and_then(|catalog| catalog.get(session_id).cloned())
    }

    /// Whether a restart can resume this session on its own harness.
    pub fn can_resume(&self, session_id: &str) -> bool {
        self.catalog
            .lock()
            .ok()
            .and_then(|catalog| catalog.resume_target(session_id).cloned())
            .is_some()
    }

    /// Set the resume flag after a handshake reported `loadSession`.
    pub fn set_can_resume(&self, session_id: &str, can_resume: bool) {
        if let Ok(mut catalog) = self.catalog.lock() {
            if let Some(entry) = catalog.entries.get_mut(session_id) {
                entry.can_resume = can_resume;
            }
        }
        self.persist();
    }

    pub fn session_count(&self) -> usize {
        self.catalog
            .lock()
            .map(|catalog| catalog.len())
            .unwrap_or(0)
    }

    /// Last catalog persistence failure, surfaced in diagnostics instead of
    /// being swallowed.
    pub fn catalog_error(&self) -> Option<String> {
        self.catalog_error
            .lock()
            .ok()
            .and_then(|error| error.clone())
    }

    fn persist(&self) {
        let Some(path) = self.catalog_path.as_deref() else {
            return;
        };
        let result = self
            .catalog
            .lock()
            .map_err(|_| "session catalog lock poisoned".to_string())
            .and_then(|catalog| catalog.save(path));
        if let Ok(mut error) = self.catalog_error.lock() {
            *error = result.err();
        }
    }
}

/// Read the cached ACP registry document, when the operator has one.
fn cached_registry_document() -> Option<String> {
    let dir = crate::preferences::default_config_dir()?;
    std::fs::read_to_string(dir.join("acp_registry.json")).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::acp_bridge::AcpBridge;

    fn registry(dir: &tempfile::TempDir) -> HarnessRegistry {
        HarnessRegistry::with_catalog_path(
            AcpBridge::new(),
            Some(dir.path().join("session_catalog.json")),
        )
    }

    #[test]
    fn discovery_lists_every_backend_and_marks_availability() {
        let dir = tempfile::tempdir().unwrap();
        let mut registry = registry(&dir);
        let before = registry.refresh_discovery();
        assert_eq!(before, registry.adapters().len());
        assert!(registry.discovery().iter().any(|c| c.id == "claude-acp"));
        assert!(registry.discovery().iter().any(|c| c.id == "codex"));
        assert!(registry.contains("hex"));
        assert!(!registry.contains("does-not-exist"));
        assert_eq!(registry.active_id().as_str(), "hex");
        // Discovered-but-unavailable backends are listed with an install hint.
        for candidate in registry.discovery() {
            if !candidate.available {
                assert!(!candidate.install_hint.is_empty(), "{}", candidate.id);
            }
        }
        // A second rescan keeps existing adapters and is stable.
        let id = registry.adapters().first().unwrap().instance().id.clone();
        assert_eq!(registry.refresh_discovery(), before);
        assert!(registry.contains(id.as_str()));
    }

    #[test]
    fn hex_is_always_installed_and_active() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry(&dir);
        // Other harnesses installed on this machine may also be registered;
        // HEX is always present and is the default backend.
        let ids: Vec<String> = registry
            .adapters()
            .iter()
            .map(|adapter| adapter.instance().id.as_str().to_string())
            .collect();
        assert!(ids.contains(&"hex".to_string()));
        assert_eq!(registry.active_instance_id(), HarnessInstanceId::hex());
        assert!(registry.is_hex_active());
        assert!(registry.active_capabilities().teams);
        assert!(registry
            .picker_rows()
            .iter()
            .any(|(instance, _)| instance.id == HarnessInstanceId::hex()));
    }

    #[test]
    fn unknown_sessions_route_to_hex() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry(&dir);
        assert_eq!(
            registry.adapter_for_session("ses_missing").kind(),
            HarnessKind::Hex
        );
        assert!(
            registry
                .capabilities_for_session("ses_missing")
                .clarification
        );
        assert!(!registry.can_resume("ses_missing"));
    }

    #[test]
    fn recorded_sessions_round_trip_through_the_catalog_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session_catalog.json");
        {
            let registry = registry(&dir);
            registry.record_session_on(&HarnessInstanceId::hex(), "ui-1", "native-1", true);
            registry.record_session_on(&HarnessInstanceId::hex(), "ui-2", "native-2", false);
            assert!(registry.can_resume("ui-1"));
            assert!(!registry.can_resume("ui-2"));
            assert!(registry.catalog_error().is_none());
        }
        let reloaded = SessionCatalog::load(&path).unwrap();
        assert_eq!(reloaded.len(), 2);
        assert_eq!(reloaded.instance_for("ui-1"), HarnessInstanceId::hex());
    }

    #[test]
    fn forgetting_a_session_removes_routing() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry(&dir);
        registry.record_session_on(&HarnessInstanceId::hex(), "ui-1", "native-1", true);
        registry.forget_session("ui-1");
        assert!(registry.catalog_entry("ui-1").is_none());
        assert_eq!(registry.session_count(), 0);
    }

    #[test]
    fn resume_flag_can_be_corrected_after_handshake() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry(&dir);
        registry.record_session_on(&HarnessInstanceId::hex(), "ui-1", "native-1", false);
        registry.set_can_resume("ui-1", true);
        assert!(registry.can_resume("ui-1"));
    }

    #[test]
    fn unknown_active_instance_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let mut registry = registry(&dir);
        assert!(!registry.set_active(&HarnessInstanceId::new("nope")));
        assert_eq!(registry.active_instance_id(), HarnessInstanceId::hex());
        assert!(registry.set_active(&HarnessInstanceId::hex()));
    }

    fn fake_executable(dir: &tempfile::TempDir, name: &str) {
        let path = dir.path().join(name);
        std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = std::fs::metadata(&path).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&path, perms).unwrap();
        }
    }

    #[test]
    fn claude_native_is_default_and_supersedes_claude_acp_in_pickers() {
        let dir = tempfile::tempdir().unwrap();
        let bin_dir = tempfile::tempdir().unwrap();
        fake_executable(&bin_dir, "claude");
        fake_executable(&bin_dir, "npx");
        let path = std::ffi::OsString::from(bin_dir.path());

        let registry = HarnessRegistry::with_catalog_and_path(
            AcpBridge::new(),
            Some(dir.path().join("session_catalog.json")),
            &path,
        );

        // Both adapters remain installed internally (so legacy claude-acp sessions still route),
        // while user-facing pickers mirror T3 Code's first-class dedup and show only claude-native.
        assert!(registry.contains("claude-native"));
        assert!(registry.contains("claude-acp"));
        assert_eq!(
            registry.resolve_preferred_instance_id("claude-acp"),
            HarnessInstanceId::new("claude-native")
        );
        assert!(registry
            .picker_rows()
            .iter()
            .any(|(inst, _)| inst.id.as_str() == "claude-native"));
        assert!(!registry
            .picker_rows()
            .iter()
            .any(|(inst, _)| inst.id.as_str() == "claude-acp"));
        assert!(!registry
            .visible_candidates()
            .iter()
            .any(|c| c.id == "claude-acp"));
    }

    #[test]
    fn claude_acp_acts_as_automatic_fallback_when_claude_native_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let bin_dir = tempfile::tempdir().unwrap();
        fake_executable(&bin_dir, "npx");
        let path = std::ffi::OsString::from(bin_dir.path());

        let mut registry = HarnessRegistry::with_catalog_and_path(
            AcpBridge::new(),
            Some(dir.path().join("session_catalog.json")),
            &path,
        );

        assert!(!registry.contains("claude-native"));
        assert!(registry.contains("claude-acp"));
        assert_eq!(
            registry.resolve_preferred_instance_id("claude-native"),
            HarnessInstanceId::new("claude-acp")
        );
        assert!(registry.set_active(&HarnessInstanceId::new("claude-native")));
        assert_eq!(registry.active_id().as_str(), "claude-acp");
        assert!(registry
            .picker_rows()
            .iter()
            .any(|(inst, _)| inst.id.as_str() == "claude-acp"));
        assert!(registry
            .visible_candidates()
            .iter()
            .any(|c| c.id == "claude-acp"));
    }

    #[test]
    fn hides_duplicate_claude_acp_when_neither_binary_is_installed() {
        let dir = tempfile::tempdir().unwrap();
        let registry = HarnessRegistry::with_catalog_and_path(
            AcpBridge::new(),
            Some(dir.path().join("session_catalog.json")),
            std::ffi::OsStr::new(""),
        );

        let visible = registry.visible_candidates();
        assert!(visible.iter().any(|c| c.id == "claude-native"));
        assert!(!visible.iter().any(|c| c.id == "claude-acp"));
    }
}
