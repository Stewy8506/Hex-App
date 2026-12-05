//! Spec-pure Agent Client Protocol (v1) client over JSON-RPC/stdio.
//!
//! This crate knows nothing about HEX. It speaks exactly the protocol defined at
//! `agentclientprotocol.com`: `initialize`, `session/new`, `session/load`,
//! `session/prompt`, `session/cancel`, `session/set_mode`, `authenticate`, and
//! the `session/update` / `session/request_permission` traffic agents push back.
//!
//! Unknown methods and unknown `session/update` variants are ignored at the
//! dispatch boundary (the protocol's extension rule), never guessed at. HEX
//! extensions live only in the desktop's hex adapter.

pub mod client;
pub mod error;
pub mod protocol;
pub mod transport;

pub use client::{AcpClient, ClientConfig, PermissionReply, PermissionRequested, TransportClosed};
pub use error::AcpClientError;
pub use protocol::{
    AgentCapabilities, AuthenticateRequest, AvailableCommand, ClientCapabilities,
    ClientInfo as AcpClientInfo, ContentBlock, FsCapabilities, Implementation, InitializeRequest,
    InitializeResponse, ModelInfo, NewSessionRequest, NewSessionResponse, PermissionOption,
    PermissionOutcome, PlanEntry, PlanEntryPriority, PlanEntryStatus, PromptCapabilities,
    PromptRequest, PromptResponse, RequestPermissionRequest, SessionMode, SessionModeState,
    SessionModelState, SessionNotification, SessionUpdate, StopReason, ToolCall, ToolCallContent,
    ToolCallLocation, ToolCallStatus, ToolCallUpdate, UsageUpdate,
};
