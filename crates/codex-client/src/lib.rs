//! Client for `codex app-server` (JSON-RPC over stdio).
//!
//! Codex is not an ACP agent: it exposes threads, turns, and typed items
//! (`agentMessage`, `reasoning`, `commandExecution`, `fileChange`, …) plus its
//! own approval requests. This crate speaks that protocol and nothing else;
//! the desktop's Codex adapter maps it into the normalized harness events.

pub mod client;
pub mod protocol;

pub use client::{
    ApprovalDecision, ApprovalKind, ApprovalRequest, CodexClient, CodexClientConfig, ServerEvent,
};
pub use protocol::{
    InitializeResponse, ItemStatus, ThreadItem, ThreadStartParams, ThreadStartResponse,
    TurnCompleted, TurnStartResponse,
};

/// Reuse the shared JSON-RPC error shape; the transport is the same.
pub type CodexError = acp_client::AcpClientError;
