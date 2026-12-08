//! HEX Agent adapter: wraps today's supervised ACP bridge behind the shared
//! `HarnessAdapter` boundary with no behavior change.
//!
//! The HEX wire protocol is an ACP-shaped superset. Everything it adds beyond
//! the adapter trait (teams, extensions, vault, cloud, plan artifacts,
//! clarification, paged resume) stays reachable through [`HexAdapter::bridge`]
//! and is gated in the UI by [`HarnessCapabilities`].

use std::path::Path;

use async_trait::async_trait;
use hex_harness::{
    ApprovalChoice, ApprovalResponse, HarnessAdapter, HarnessCapabilities, HarnessError,
    HarnessEventBus, HarnessInstance, HarnessInstanceId, HarnessKind, ModelEntry, NewSession,
    PromptRequest, SessionRef,
};
use hex_protocol::error::AcpError;

use crate::acp_bridge::AcpBridge;
use crate::ui::modals::approval::ToolApprovalChoice;

/// Adapter over the built-in HEX runtime transport.
pub struct HexAdapter {
    instance: HarnessInstance,
    bridge: AcpBridge,
}

impl HexAdapter {
    pub fn new(bridge: AcpBridge) -> Self {
        Self {
            instance: HarnessInstance::hex(),
            bridge,
        }
    }

    /// The supervised transport, for the hex-only protocol surfaces.
    pub fn bridge(&self) -> &AcpBridge {
        &self.bridge
    }

    fn session_ref(&self, native_session_id: impl Into<String>) -> SessionRef {
        SessionRef::new(HarnessInstanceId::hex(), native_session_id)
    }

    /// Paged history resume (`session/load` with in-flight page assembly).
    pub async fn load_session_paged(
        &self,
        native_session_id: &str,
    ) -> Result<hex_protocol::models::PagedSessionLoad, HarnessError> {
        Ok(self.bridge.load_session_paged(native_session_id).await?)
    }

    /// Authoritative final answer for a completed turn (canonical paging).
    pub async fn fetch_canonical_final(
        &self,
        native_session_id: &str,
        response: &hex_protocol::models::SessionPromptResponse,
    ) -> Result<String, HarnessError> {
        Ok(self
            .bridge
            .fetch_canonical_final(native_session_id, response)
            .await?)
    }
}

fn map_err(err: AcpError) -> HarnessError {
    match err {
        AcpError::ConnectionClosed => HarnessError::NotConnected,
        other => HarnessError::Transport(other.to_string()),
    }
}

#[async_trait]
impl HarnessAdapter for HexAdapter {
    fn kind(&self) -> HarnessKind {
        HarnessKind::Hex
    }

    fn instance(&self) -> &HarnessInstance {
        &self.instance
    }

    fn capabilities(&self) -> HarnessCapabilities {
        HarnessCapabilities::hex()
    }

    fn events(&self) -> HarnessEventBus {
        self.bridge.events_bus()
    }

    async fn connect(&self, workspace: &Path) -> Result<(), HarnessError> {
        if !workspace.as_os_str().is_empty() {
            self.bridge
                .set_workspace_root(Some(workspace.to_path_buf()));
        }
        self.bridge.connect_auto().await.map_err(map_err)
    }

    fn is_connected(&self) -> bool {
        self.bridge.is_connected()
    }

    async fn new_session(&self, req: NewSession) -> Result<SessionRef, HarnessError> {
        let workspace = req.workspace.filter(|cwd| !cwd.is_empty());
        let response = self
            .bridge
            .new_session_full(workspace.as_deref(), req.model.as_deref())
            .await
            .map_err(map_err)?;
        Ok(self.session_ref(response.session_id))
    }

    async fn load_session(&self, id: &str) -> Result<SessionRef, HarnessError> {
        let loaded = self.bridge.load_session_paged(id).await.map_err(map_err)?;
        Ok(self.session_ref(loaded.session_id))
    }

    async fn prompt(&self, session: &SessionRef, req: PromptRequest) -> Result<(), HarnessError> {
        self.bridge
            .send_prompt_with_attachments(&session.native_session_id, &req.text, &req.attachments)
            .await
            .map(|_| ())
            .map_err(map_err)
    }

    async fn cancel(&self, session: &SessionRef) -> Result<(), HarnessError> {
        self.bridge
            .cancel_session(&session.native_session_id)
            .await
            .map_err(map_err)
    }

    async fn respond_approval(&self, req: ApprovalResponse) -> Result<(), HarnessError> {
        let choice = match req.choice {
            ApprovalChoice::Once => ToolApprovalChoice::Once,
            ApprovalChoice::Always => ToolApprovalChoice::Session,
            ApprovalChoice::Deny => ToolApprovalChoice::Deny,
        };
        // HEX leases only ever accompany a scoped allow; once/deny never widen.
        let lease = match req.choice {
            ApprovalChoice::Always => req.lease_ttl_seconds,
            _ => None,
        };
        self.bridge
            .send_approval_decision(&req.approval_id, choice, lease)
            .await
            .map(|_| ())
            .map_err(map_err)
    }

    async fn list_models(
        &self,
        session: Option<&SessionRef>,
    ) -> Result<Vec<ModelEntry>, HarnessError> {
        let Some(session) = session else {
            return Err(HarnessError::unsupported(
                "HEX model discovery needs a live session",
            ));
        };
        let catalog = self
            .bridge
            .list_models(&session.native_session_id)
            .await
            .map_err(map_err)?;
        Ok(catalog
            .models
            .into_iter()
            .map(|model| ModelEntry {
                id: model.id,
                name: model.display_name,
                provider: Some(model.provider),
                context_limit: None,
                switchable: true,
                ..Default::default()
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hex_harness::HarnessError;

    #[test]
    fn adapter_reports_hex_identity_and_capabilities() {
        let adapter = HexAdapter::new(AcpBridge::new());
        assert_eq!(adapter.kind(), HarnessKind::Hex);
        assert_eq!(adapter.instance().id, HarnessInstanceId::hex());
        assert!(adapter.capabilities().offers_lease());
        assert!(!adapter.is_connected());
    }

    #[tokio::test]
    async fn disconnected_operations_report_not_connected() {
        let adapter = HexAdapter::new(AcpBridge::new());
        let err = adapter
            .new_session(NewSession::default())
            .await
            .expect_err("no transport");
        assert_eq!(err, HarnessError::NotConnected);
        let err = adapter
            .cancel(&SessionRef::new(HarnessInstanceId::hex(), "ses_1"))
            .await
            .expect_err("no transport");
        assert_eq!(err, HarnessError::NotConnected);
        assert!(adapter.list_models(None).await.is_err());
    }
}
