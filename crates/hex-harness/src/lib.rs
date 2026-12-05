//! Harness-agnostic adapter boundary for the HEX desktop cockpit.
//!
//! One cockpit drives several coding-agent backends ("harnesses"): the HEX
//! Agent runtime, generic Agent Client Protocol agents, and Codex. This crate
//! owns the pieces that must be identical for all of them:
//!
//! - [`HarnessKind`] / [`HarnessInstance`]: protocol identity vs. a configured
//!   instance (so two accounts of one harness stay isolated).
//! - [`HarnessCapabilities`]: the boolean record every UI surface gates on.
//! - [`HarnessEvent`]: the normalized event union adapters emit and the UI
//!   drains on 16 ms ticks.
//! - [`HarnessAdapter`]: the single trait protocol translation is confined to.
//! - [`SessionCatalog`]: durable UI-session → harness-instance mapping so
//!   restarts and reconnects resume against the right backend.
//!
//! Protocol clients live in sibling crates (`acp-client`, `codex-client`);
//! adapter glue stays in the desktop app. Nothing here spawns or supervises a
//! process.

pub mod adapter;
pub mod capabilities;
pub mod catalog;
pub mod error;
pub mod event;
pub mod fs_util;
pub mod instance;

pub use adapter::{
    ApprovalChoice, ApprovalResponse, HarnessAdapter, NewSession, PromptRequest, SessionRef,
};
pub use capabilities::HarnessCapabilities;
pub use catalog::{
    default_path as default_catalog_path, CatalogEntry, SessionCatalog, CATALOG_VERSION,
};
pub use error::HarnessError;
pub use event::{
    AuthState, HarnessEvent, HarnessEventBus, HarnessEventReceiver, ModeOption, PermissionOption,
    PlanEntry, PlanEntryStatus, DEFAULT_EVENT_HIGH_WATERMARK,
};
pub use fs_util::atomic_write;
pub use instance::{
    HarnessInstance, HarnessInstanceId, HarnessKind, InstanceDefaults, LaunchDistribution,
    LaunchSpec, ModelEntry,
};
