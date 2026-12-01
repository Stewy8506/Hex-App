//! Transport and protocol errors.

use std::fmt;

/// Failure to spawn, frame, or complete an ACP exchange.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpClientError {
    /// The transport is closed (child exited or pipes ended).
    Closed,
    /// The launch command could not be spawned.
    Spawn(String),
    /// A frame could not be encoded/decoded.
    Framing(String),
    /// The peer returned a JSON-RPC error.
    Rpc {
        code: i64,
        message: String,
        data: Option<serde_json::Value>,
    },
    /// The peer answered with a shape this client cannot interpret.
    InvalidResponse(String),
    /// The requested operation is not supported by this agent/session.
    Unsupported(String),
    /// The request timed out.
    Timeout(String),
    /// Local I/O failed.
    Io(String),
}

impl AcpClientError {
    /// True when a peer rejected a method it does not implement.
    pub fn is_method_not_found(&self) -> bool {
        matches!(self, Self::Rpc { code: -32601, .. })
    }

    /// True when the request was cancelled by the peer.
    pub fn is_cancelled(&self) -> bool {
        matches!(self, Self::Rpc { code: -32800, .. })
    }

    /// True when the agent requires authentication before creating sessions.
    pub fn is_auth_required(&self) -> bool {
        matches!(self, Self::Rpc { code: -32000, .. })
    }
}

impl fmt::Display for AcpClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Closed => f.write_str("ACP transport is closed"),
            Self::Spawn(detail) => write!(f, "could not launch ACP agent: {detail}"),
            Self::Framing(detail) => write!(f, "ACP framing error: {detail}"),
            Self::Rpc {
                code,
                message,
                data: _,
            } => write!(f, "ACP error {code}: {message}"),
            Self::InvalidResponse(detail) => write!(f, "invalid ACP response: {detail}"),
            Self::Unsupported(detail) => write!(f, "unsupported by ACP agent: {detail}"),
            Self::Timeout(detail) => write!(f, "ACP request timed out: {detail}"),
            Self::Io(detail) => write!(f, "ACP i/o error: {detail}"),
        }
    }
}

impl std::error::Error for AcpClientError {}

impl From<std::io::Error> for AcpClientError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

impl From<serde_json::Error> for AcpClientError {
    fn from(err: serde_json::Error) -> Self {
        Self::Framing(err.to_string())
    }
}
