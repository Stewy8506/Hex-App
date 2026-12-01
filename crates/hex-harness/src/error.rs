//! Adapter-level errors. Protocol crates map their own failures into this
//! shape so the desktop never depends on a specific client's error type.

use std::fmt;

/// Failure surfaced by a [`crate::HarnessAdapter`] operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HarnessError {
    /// The harness was never connected, or its transport went away.
    NotConnected,
    /// The harness/protocol does not support the requested operation.
    Unsupported(String),
    /// A protocol message could not be understood or was malformed.
    Protocol(String),
    /// The child process or transport failed.
    Transport(String),
    /// Local I/O failed (launch discovery, catalog persistence, …).
    Io(String),
}

impl HarnessError {
    pub fn unsupported(what: impl Into<String>) -> Self {
        Self::Unsupported(what.into())
    }

    pub fn protocol(what: impl Into<String>) -> Self {
        Self::Protocol(what.into())
    }

    pub fn transport(what: impl Into<String>) -> Self {
        Self::Transport(what.into())
    }

    /// Operator-facing one-liner for diagnostics surfaces and feed notices.
    pub fn detail(&self) -> String {
        match self {
            Self::NotConnected => "harness is not connected".to_string(),
            Self::Unsupported(what) => format!("unsupported by this harness: {what}"),
            Self::Protocol(what) => format!("protocol error: {what}"),
            Self::Transport(what) => format!("transport error: {what}"),
            Self::Io(what) => format!("i/o error: {what}"),
        }
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.detail())
    }
}

impl std::error::Error for HarnessError {}

impl From<std::io::Error> for HarnessError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err.to_string())
    }
}

#[cfg(feature = "hex-events")]
impl From<hex_protocol::error::AcpError> for HarnessError {
    fn from(err: hex_protocol::error::AcpError) -> Self {
        match err {
            hex_protocol::error::AcpError::ConnectionClosed => Self::NotConnected,
            other => Self::Transport(other.to_string()),
        }
    }
}
