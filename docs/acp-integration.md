# ACP Integration

Hex Desktop communicates with the HEX Agent runtime through `AcpBridge` (`src/acp_bridge.rs`), a GPUI-friendly wrapper around the shared Rust `hex-protocol` client. The wire protocol is JSON-RPC 2.0 over a local child process's stdio.

## 1. Startup and Discovery

`ChatView` starts the runtime with:

```text
<python> -m harness_core.client.cli acp [--workspace <path>]
```

### Harness Discovery

The protocol crate locates the engine checkout using:

1. `HEX_REPO_ROOT`, when set;
2. ancestors of the workspace root or current directory;
3. ancestors of the current executable;
4. a sibling `Harness` or `hex-agent` directory;
5. repository and `pyproject.toml` fallback heuristics.

### Python Discovery

Interpreter candidates are checked in this order:

1. `HEX_PYTHON_BIN`;
2. the active `VIRTUAL_ENV`;
3. `<repo_root>/.venv`;
4. system `python3`, then `python`.

Candidates must successfully import the runtime CLI and YAML support.

### No Ambient Socket Adoption

`connect_auto()` does not probe or adopt ambient Unix sockets. `connect_socket()` is an explicit programmatic API and is unsupported on Windows. This prevents silent attachment to an impersonated local service.

## 2. Transport and Event Delivery

`AcpBridge` owns a supervised Tokio transport and an unbounded lossless `AcpEventBus`. The GPUI thread drains the bus on 16ms ticks. Adjacent token and thought deltas are coalesced per session before rendering.

### Inbound Notifications

| Notification | Typed event / effect |
| :--- | :--- |
| Handshake and stream lifecycle | `Connected` / `Disconnected`; reconnect supervision |
| `session/update` with `agent_thought` | `ThoughtChunk` |
| `session/update` with text delta | `TokenChunk` |
| `session/update` with tool start | `ToolCall` |
| `session/update` with tool completion/error | `ToolResult`, including optional diff |
| Terminal `session/update` with usage | `TurnUsage`, then `TurnComplete` |
| `session/approvalRequest` or `approval/request` | `ApprovalRequest`; queued ahead of secondary modals |
| `status` or `provider/status` | `StatusUpdate` |
| `cloud/event` for `team/*` | `Team` |
| Other `cloud/event` | `CloudAccount` |

Malformed notifications are ignored at the dispatch boundary rather than being allowed to corrupt UI state.

## 3. Outbound RPC Surface

The desktop bridge exposes typed methods for the following domains. The Python runtime may support additional RPCs that have no desktop caller.

| Domain | Representative bridge methods | Wire actions |
| :--- | :--- | :--- |
| Sessions | `new_session`, `load_session_paged`, `list_sessions`, rename/delete/archive/pin | `session/new`, `session/load`, `session/list`, and session mutation actions |
| Projects | `project_list`, `project_add`, `project_switch`, `project_remove` | `project/list`, `project/add`, `project/switch`, `project/remove` |
| Turns | `send_prompt`, `send_prompt_params`, `send_prompt_with_attachments`, `cancel_session` | `session/prompt`, `session/cancel` |
| Canonical history | `fetch_canonical_final`, `history_content_page` | Paged `session/historyContent` recovery |
| Approvals | `send_approval_decision` | `session/approvalDecision` |
| Models | `list_models`, `set_session_model` | `session/models`, `session/command` |
| Configuration | `get_config`, `set_config` | Revision-checked `config/get`, `config/set` |
| Providers | `providers_list`, credential set/delete, endpoint set | `providers/*` |
| Tools and skills | `tools_list`, policy get/set, `list_skills`, `toggle_skill` | `tools/*`, `session/command` |
| Maintenance | `gc_preview` | Read-only `maintenance/gcPreview` |
| Cloud account | Auth status/register/login/logout, device list/revoke, update check, config evaluation | `cloud/*` |
| Teams lifecycle | `team_start`, `team_status`, `team_stop`, `team_connect`, `team_disconnect`, `team_handoff`, `team_flush` | `team/*` |
| Team approvals and activity | Approval status/respond, activity status, scope claim/release/renew, blackboard, contract change, peer query | `team/*` |
| Team task queue | `team_task_offer`, `team_task_claim`, `team_task_list` | `team/*` |
| Team conflicts | `team_conflict_report` | `team/*` |
| Provider-key vault | `vault_status`, `vault_push`, `vault_pull`, `vault_activate` | `vault/*` |

Personal sync, signaling, registry, telemetry, support, and notification RPCs are runtime capabilities. They are not wired into the current desktop UI. Some Python RPCs also lack named convenience methods in the Rust `AcpClient`; integrators must use the protocol client's generic request API when appropriate.

## 4. Prompt, Approval, and Recovery Semantics

### Prompts and Streaming

`session/prompt` produces the authoritative final response while `session/update` notifications stream intermediate text, reasoning, tool activity, and usage. Attachments are local paths; the runtime performs bounded reads and includes their contents in the turn.

If the final response advertises paging metadata, `fetch_canonical_final` retrieves and validates every page before replacing the streamed display. It rejects inconsistent totals, offsets, or non-advancing pages rather than presenting a partial answer as final.

### Approval Decisions

Operator decisions round-trip through `session/approvalDecision`. The optional integer `leaseTtlSeconds` is validated by the runtime. Allow-again decisions receive an exact-invocation, task/session-bound lease; once-only approvals never widen authority.

The desktop's 15-minute toggle sends `leaseTtlSeconds=900`. Remote Team approvals use a separate signed RBAC request flow and do not reuse local approval leases.

### Reconnect

Disconnects are retried with exponential backoff from 500ms to a 30s maximum. After reconnect, the desktop restores paged session history and requests any missing canonical final content. Reconnect restores durable runtime state; it does not replay secrets into UI state.

## 5. Credential and Teams Boundaries

- Provider credential methods are write-only from the desktop's perspective. ACP responses contain provider identity and mutation metadata, never key values.
- The runtime stores provider-key values in the OS keychain under its provider-key vault service.
- Vault push/pull transfers occur directly between authenticated enrolled peers over E2EE. ACP carries transfer metadata and results, not plaintext keys in responses.
- Team status may include peer signing public keys as routing metadata. These are not provider credentials.
- Desktop handoff eligibility hints are advisory. Backend role and session authorization remain authoritative.
- Team replication uses verified copy-on-write deltas in the runtime. The desktop does not speak a separate UI-feed or delta network protocol.

See [Teams Architecture](teams-architecture.md) and [Security](../SECURITY.md).

## 6. APIs Without a Current Desktop Caller

| API | Status |
| :--- | :--- |
| `cloud_config_evaluate` | Implemented bridge method; no current UI caller |
| `connect_socket` | Explicit programmatic use only |
| `team_replication_doctor` / `team_replication_prune` | Exposed by the shared protocol client; no desktop bridge/UI caller |
| `PaletteAction::Custom(label)` | Reports that the action is unavailable in the desktop |
| Personal sync, registry, telemetry, support, notifications | Runtime/CLI surfaces, not current desktop UI features |
