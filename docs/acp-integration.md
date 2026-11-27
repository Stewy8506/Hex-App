# ACP Integration & Transport (`AcpBridge`)

`src/acp_bridge.rs` wraps `hex-protocol`'s `AcpClient` inside a GPUI-friendly async bridge (`AcpBridge`) backed by an unbounded lossless notification bus (`AcpEventBus`) and supervised reconnection.

---

## 1. Startup Transport & Python Discovery

At startup, `ChatView::start_backend` invokes `AcpBridge::connect_auto()`, which executes `AcpBridge::connect_server()` -> `AcpClient::spawn_acp_server(workspace_root)` over stdio:

```text
<python> -m harness_core.client.cli acp [--workspace <path>]
```

*   **Security boundary:** `connect_auto()` **never** probes or auto-adopts ambient Unix domain sockets (`connect_socket` exists strictly as an explicit programmatic API and returns an unsupported error on Windows).
*   **`Harness` checkout discovery** (`hex-protocol/src/client.rs`):
    1. `HEX_REPO_ROOT` environment variable
    2. Ancestor directories from `workspace_root` / `current_dir`
    3. Ancestor directories from `current_exe`
    4. Sibling `Harness` or `hex-agent` folder adjacent to the `Cargo.toml` + `src/main.rs` root
    5. `.git` / `pyproject.toml` fallback
*   **Python interpreter discovery** (`hex-protocol/src/client.rs`):
    1. `HEX_PYTHON_BIN`
    2. `VIRTUAL_ENV` (`Scripts/python.exe` on Windows, `bin/python` on POSIX)
    3. `<repo_root>/.venv`
    4. `python3`, then `python`
    Every candidate is validated by running `import harness_core.client.cli, yaml`.

---

## 2. Inbound Events & Coalescing

`AcpBridge::dispatch_notification` maps incoming JSON-RPC notifications into `AcpEvent` variants pushed onto `AcpEventBus`:

| JSON-RPC Notification | `AcpEvent` Variant | Notes |
| :--- | :--- | :--- |
| Internal handshake | `Connected { server_name, server_version }` | Emitted upon `initialize` completion |
| Stream close / error | `Disconnected { reason }` | Triggers supervised reconnect in `ChatView` |
| `session/update` (`agent_thought`) | `ThoughtChunk { session_id, text }` | Drives `ThinkingDisclosure` (`<think>` fold) |
| `session/update` (text delta) | `TokenChunk { session_id, text }` | Coalesced across consecutive chunks per session |
| `session/update` (tool start) | `ToolCall { session_id, call_id, tool_name, arguments_json }` | Opens or updates `ToolCallCard` |
| `session/update` (tool complete/error) | `ToolResult { session_id, call_id, output_text, is_error, diff }` | Finalizes `ToolCallCard` + optional unified diff |
| `session/update` (`usage`) | `TurnUsage { session_id, input_tokens, output_tokens, model_id, context_limit }` | Drives `TokenGaugeWidget` & message usage badge |
| `session/update` (`stream_end`) | `TurnComplete { session_id }` | Ends active turn streaming state |
| `session/approvalRequest` / `approval/request` | `ApprovalRequest { session_id, approval_id, tool_name, risk_level, command, description }` | Queues `ToolApprovalModal` + in-feed `ApprovalCard` |
| `status` / `provider/status` | `StatusUpdate { provider_name, is_healthy, latency_ms }` | Updates header transport status pill |
| `cloud/event` | `CloudAccount(CloudEvent)` | Refreshes signed-in cloud account state / notices |

`ChatView` drains `AcpEventBus` on 16ms UI ticks and merges back-to-back `TokenChunk` or `ThoughtChunk` notifications via `AcpEvent::coalesce` so streaming remains smooth under bursty token rates.

---

## 3. Outbound JSON-RPC Methods (`AcpBridge`)

| Domain | `AcpBridge` Method(s) | JSON-RPC / Wire Action |
| :--- | :--- | :--- |
| **Sessions** | `new_session_full`, `new_session`, `load_session_paged`, `list_sessions`, `rename_session`, `delete_session`, `archive_session`, `pin_session`, `history_content_page` | `session/new`, `session/load`, `session/list`, `session/rename`, `session/delete`, `session/archive`, `session/pin`, `session/historyContent` |
| **Turns & Approvals** | `send_prompt`, `send_prompt_with_attachments`, `cancel_session`, `send_approval_decision`, `fetch_canonical_final` | `session/prompt`, `session/cancel`, `session/approvalDecision` (with optional `leaseTtlSeconds`) |
| **Models** | `list_models`, `set_session_model` | `session/models`, `session/command` (`model`) |
| **Configuration** | `get_config`, `set_config` | `config/get`, `config/set` (revision-checked) |
| **Providers** | `providers_list`, `set_provider_credential`, `delete_provider_credential`, `set_provider_endpoint` | `providers/list`, `providers/credential/set`, `providers/credential/delete`, `providers/endpoint/set` |
| **Tools & Skills** | `tools_list`, `tools_policy_get`, `tools_policy_set`, `list_skills`, `toggle_skill` | `tools/list`, `tools/policy/get`, `tools/policy/set`, `session/command` (`/skills`, `/skill`) |
| **Maintenance** | `gc_preview` | `maintenance/gcPreview` (dry-run reclaim preview) |
| **Cloud & Updates** | `cloud_auth_status`, `cloud_auth_register`, `cloud_auth_login`, `cloud_auth_logout`, `cloud_devices_list`, `cloud_devices_revoke`, `cloud_update_check`, `cloud_config_evaluate` | `cloud/auth/*`, `cloud/devices/*`, `cloud/update/check`, `cloud/config/evaluate` |

---

## 4. Resilience, Recovery & Known Unwired Paths

- **Supervised reconnect:** `reconnect_with_backoff` retries disconnections with exponential backoff from `500ms` up to `30s`.
- **Canonical recovery:** `fetch_canonical_final` and `load_session_paged` recover persisted turn content if a stream disconnects mid-turn; `history_content_page` hydrates turn-0 prompts for untitled historical sessions (`ChatView` title hydration, concurrency `4`).
- **Currently unwired bridge APIs:**
  - `AcpBridge::cloud_config_evaluate` (`cloud/config/evaluate`) is implemented on the bridge and tested at the protocol level, with no caller in `ChatView` yet.
  - `AcpBridge::connect_socket` is available for explicit callers only and is not invoked by the desktop UI.
- **Stubbed / hidden surfaces:** `PaletteAction::Custom(label)` reports `"{label} is not available in the desktop yet."`, and secondary workspace tabs (`Files`, `Browser`, `Terminal`) and `Team` surfaces remain hidden in `ChatView` and `SidebarView`.
