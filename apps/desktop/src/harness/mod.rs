//! Harness adapter registry: instance resolution, event fan-in, and the
//! session catalog that routes every UI session to its backend.
//!
//! Protocol translation is confined to the adapters in this module. View code
//! asks the registry for capabilities, never for a harness name.

pub mod hex;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

pub use hex::HexAdapter;

use hex_harness::{
    default_catalog_path, CatalogEntry, HarnessAdapter, HarnessCapabilities, HarnessEvent,
    HarnessEventBus, HarnessInstance, HarnessInstanceId, HarnessKind, SessionCatalog,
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
}

impl std::fmt::Debug for HarnessRegistry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HarnessRegistry")
            .field("instances", &self.instances.keys().collect::<Vec<_>>())
            .field("active", &self.active)
            .field("sessions", &self.catalog.lock().map(|c| c.len()).unwrap_or(0))
            .finish()
    }
}

impl HarnessRegistry {
    /// Registry seeded with the built-in HEX Agent adapter, persisting the
    /// catalog beside `preferences.json`.
    pub fn new(bridge: crate::acp_bridge::AcpBridge) -> Self {
        let path = crate::preferences::default_config_dir()
            .map(|dir| default_catalog_path(&dir));
        Self::with_catalog_path(bridge, path)
    }

    /// Registry with an explicit catalog path (`None` keeps it in memory).
    pub fn with_catalog_path(
        bridge: crate::acp_bridge::AcpBridge,
        catalog_path: Option<PathBuf>,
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
        };
        registry.install(registry.hex.clone());
        registry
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
        if self.instances.contains_key(&instance_id) {
            self.instances.insert(instance_id, adapter);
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

    pub fn adapter_for_instance(
        &self,
        id: &HarnessInstanceId,
    ) -> Option<Arc<dyn HarnessAdapter>> {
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

    /// Capabilities of the instance new sessions are created on.
    pub fn active_capabilities(&self) -> HarnessCapabilities {
        self.adapter_for_instance(&self.active)
            .map(|adapter| adapter.capabilities())
            .unwrap_or_else(HarnessCapabilities::hex)
    }

    pub fn active_instance_id(&self) -> HarnessInstanceId {
        self.active.clone()
    }

    pub fn active_instance(&self) -> Option<HarnessInstance> {
        self.adapter_for_instance(&self.active)
            .map(|adapter| adapter.instance().clone())
    }

    /// Choose the instance new sessions are created on. Unknown ids are ignored
    /// so a stale preference cannot strand the composer.
    pub fn set_active(&mut self, id: &HarnessInstanceId) -> bool {
        if self.instances.contains_key(id) {
            self.active = id.clone();
            true
        } else {
            false
        }
    }

    /// Picker rows: `(instance, capabilities)` for every installed adapter.
    pub fn picker_rows(&self) -> Vec<(HarnessInstance, HarnessCapabilities)> {
        self.instances
            .values()
            .map(|adapter| (adapter.instance().clone(), adapter.capabilities()))
            .collect()
    }

    /// Merged event stream for the cockpit's tick pump.
    pub fn subscribe(&self) -> mpsc::UnboundedReceiver<HarnessEvent> {
        self.bus.subscribe()
    }

    /// Record (or refresh) the routing entry for a UI session and persist.
    pub fn record_session(
        &self,
        session_id: &str,
        native_session_id: &str,
        can_resume: bool,
    ) {
        let kind = self
            .adapter_for_instance(&self.active)
            .map(|adapter| adapter.kind())
            .unwrap_or(HarnessKind::Hex);
        if let Ok(mut catalog) = self.catalog.lock() {
            catalog.record_session(
                session_id,
                &self.active,
                kind,
                native_session_id,
                can_resume,
            );
        }
        self.persist();
    }

    /// Record a session for an explicit instance (used by non-active pickers).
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
        self.catalog.lock().map(|catalog| catalog.len()).unwrap_or(0)
    }

    /// Last catalog persistence failure, surfaced in diagnostics instead of
    /// being swallowed.
    pub fn catalog_error(&self) -> Option<String> {
        self.catalog_error.lock().ok().and_then(|error| error.clone())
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
    fn hex_is_always_installed_and_active() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry(&dir);
        assert_eq!(registry.adapters().len(), 1);
        assert_eq!(registry.active_instance_id(), HarnessInstanceId::hex());
        assert!(registry.active_capabilities().teams);
        assert_eq!(registry.picker_rows().len(), 1);
    }

    #[test]
    fn unknown_sessions_route_to_hex() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry(&dir);
        assert_eq!(registry.adapter_for_session("ses_missing").kind(), HarnessKind::Hex);
        assert!(registry.capabilities_for_session("ses_missing").clarification);
        assert!(!registry.can_resume("ses_missing"));
    }

    #[test]
    fn recorded_sessions_round_trip_through_the_catalog_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session_catalog.json");
        {
            let registry = registry(&dir);
            registry.record_session("ui-1", "native-1", true);
            registry.record_session("ui-2", "native-2", false);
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
        registry.record_session("ui-1", "native-1", true);
        registry.forget_session("ui-1");
        assert!(registry.catalog_entry("ui-1").is_none());
        assert_eq!(registry.session_count(), 0);
    }

    #[test]
    fn resume_flag_can_be_corrected_after_handshake() {
        let dir = tempfile::tempdir().unwrap();
        let registry = registry(&dir);
        registry.record_session("ui-1", "native-1", false);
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
}
