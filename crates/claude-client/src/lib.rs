//! Client for Claude Code's programmatic `stream-json` interface.
//!
//! Claude Code is not an ACP agent and not a JSON-RPC server: launched with
//! `-p --input-format stream-json --output-format stream-json --verbose`, the
//! CLI reads one JSON object per stdin line and writes typed lines to stdout
//! (`system`, `assistant`, `user`, `stream_event`, `result`) plus `control_*`
//! frames for interrupts and permission prompts. This crate speaks exactly
//! that protocol; the desktop adapter maps it into normalized harness events.
//!
//! The CLI *is* the agent engine that Anthropic's Agent SDKs wrap. Driving it
//! directly keeps subagents, hooks, permission modes, and MCP support without
//! reimplementing the agent loop against the Messages API.

pub mod client;
pub mod protocol;

pub use client::{ClaudeClient, ClaudeClientConfig, PermissionDecision};
pub use protocol::{
    ClaudePermissionRequest, ClaudeResult, ContentBlock, McpServerStatus, ServerEvent, SessionInit,
};

/// Reuse the shared transport error shape; the framing is the same.
pub type ClaudeError = acp_client::AcpClientError;
