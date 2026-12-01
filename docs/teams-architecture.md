# Teams Architecture

> Implemented collaboration between HEX Agent and Hex Desktop. The protocol-level design is maintained in the sibling Harness repository's [`TEAMS_ARCHITECTURE.md`](../../Harness/TEAMS_ARCHITECTURE.md).

## Overview

HEX Teams lets enrolled devices collaborate on one backend project session. Each device runs its own agent and tool gateway locally. One eligible device holds the Coordinator lease and serializes verified turn commits; peer-authored turns, activity, approvals, and provider-key transfers use authenticated encrypted peer sessions.

The backend is a minimal control plane for accounts, device trust, Team RBAC, signed leases, and turn receipts. It does not store source code, chats, cognition files, or provider API keys.

## System boundaries

```text
hex-backend                 HEX Agent / Harness                 Hex Desktop
Auth · RBAC · leases  <-->  TeamRuntime · CoW · proof   <-->  Teams panel
Turn receipts              E2EE peer transport                ACP bridge
                            Provider-key vault
```

| Component | Responsibility |
| :--- | :--- |
| Backend Teams service | Roster roles, project sessions, signed host leases, heartbeat/failover, exact-sequence commit receipts |
| `cloud/team_runtime.py` | Lifecycle, role/device checks, peer links, hooks, activity, task queue, approvals, vault status |
| `cloud/team_transport.py` | Versioned `team_*` control messages and chunked turn delivery over secure peer sessions |
| `cloud/team_replication.py` | Workspace, ledger, cognition, and proof validation; staged application; retention and doctor |
| `cloud/key_vault.py` | Provider-key transfer between authenticated peers' OS keychains |
| `crates/hex-protocol` | Shared Rust request/result/event models for ACP |
| `apps/desktop/src/acp_bridge.rs` | Async typed ACP transport and session-filtered Team event delivery |
| `apps/desktop/src/ui/teams.rs` | Team controls, roster/status, scope/activity, queue, approvals, handoff, conflicts, and vault |
| `apps/desktop/src/chat.rs` | `TeamAction` preparation, command execution, completion handling, and state refresh |

## Roles and authorization

The wire role names are `owner`, `admin`, `developer`, and `observer`.

| Capability | Owner | Admin | Developer | Observer |
| :--- | :---: | :---: | :---: | :---: |
| Manage members | Yes | Yes | No | No |
| Create project sessions / host / author turns | Yes | Yes | Yes | No |
| Respond to Team approvals | Yes | Yes | Yes | No |
| Explicit Coordinator handoff | Yes | Yes | No | No |
| Automatic failover eligibility | Yes | Yes | Yes | No |

The backend remains authoritative. Desktop controls hide or disable actions where local status proves they are unavailable; a permission change or stale status can still produce a runtime authorization error.

## Coordinator and recovery

- The backend defaults to a 3-second heartbeat and a 10-second stale timeout.
- Each signed host lease carries a monotonic `host_epoch`.
- Automatic election considers trusted, online, host-eligible devices and prefers the highest verified replication progress; ties are randomized.
- Stale-epoch turns and activity are rejected.
- Explicit handoff targets one eligible online device and requires `owner` or `admin`.
- Stopping a runtime preserves its durable outbox and history. **Flush turns** retries delivery without discarding pending work.

`LOCAL`, `TEAM_PRIMARY_HOST`, and `TEAM_REPLICA_PEER` are Team mesh states. They are not `ExecutionMode` enum values; agent execution remains `STANDARD` or `FAST_PATH` with Team hooks.

## Replication and workspace model

Only completed, verified agent turns enter the slow lane. A signed turn bundle binds the project session, host epoch, turn sequence, workspace-delta SHA-256, ledger-chain tip, cognition-delta SHA-256, and proof Merkle root. The signed envelope identifies the author device.

Replication uses a copy-on-write tar delta and canonical JSON SHA-256. It does not use Jujutsu packs, BLAKE3, or Git tree IDs. Credential files and runtime database artifacts are excluded from delta publication.

Jujutsu is optional. When `jj` is installed and the workspace has a colocated `.jj` directory, **Check jj conflicts** can report conflicts that need manual reconciliation. Teams do not require `jj` and do not automatically resolve semantic conflicts.

## Fast lane and shared task queue

Signed activity events carry presence, intent claims, scope releases, contract changes, blackboard notes, peer answers, task offers, and conflict notices. File/symbol scope claims are advisory hints with a bounded TTL; they are not hard filesystem locks.

The queue is stored in signed `TASK_OFFER` activity:

1. Enter a task ID, goal, and optional paths/symbols.
2. Publish the offer.
3. List open offers and claim one.
4. Claiming acquires a soft scope claim and returns the claim ID, claiming device, and offering device.
5. Scope claims can be renewed or released from the activity panel.

A claim does not execute a turn or bypass the normal tool approval path.

## Team approvals

Pending requests identify the request, task, tool, risk class, redacted summary, author, and expiry. Hex Desktop can approve or deny the request through signed, one-time ACP decisions.

Remote approval validity is enforced by the runtime: enrolled responder key, eligible role, exact request digest, current session/epoch, time window, and replay protection. Local operator approvals and optional 15-minute session leases remain separate mechanisms.

## Provider-key vault

The Teams panel displays keychain availability and stored provider IDs, never key values. For an eligible connected peer it can:

- **Push** selected locally vaulted provider keys.
- **Pull** selected provider keys from the peer.
- **Activate** a stored key into the local provider credential store.

Keys are stored only in the OS keychain under `hex.provider-keyvault` and transferred over authenticated E2EE sessions addressed by enrolled signing keys. Receiver validation binds the payload sender to the authenticated peer. The backend, ACP status payloads, preferences, logs, telemetry, support bundles, and replicated workspaces do not receive key values.

## Desktop command flow

```text
TeamAction
  -> prepare_team_request()
  -> PreparedTeamRequest
  -> run_team_command()
  -> TeamCommandResult
  -> completion handler
```

`team_loaded(bridge, session_id, status)` refreshes runtime status, open task offers, and vault status after Start, Refresh, Flush, and Handoff. Events are accepted only for the explicitly selected Team/project session. Mutating actions are serialized while the workspace is busy, preventing duplicate submissions from repeated clicks.

## ACP surface

The desktop bridge exposes:

| Domain | Methods |
| :--- | :--- |
| Lifecycle | `team/start`, `team/status`, `team/stop`, `team/connect`, `team/disconnect`, `team/flush`, `team/handoff` |
| Approvals | `team/approval/status`, `team/approval/respond` |
| Activity | `team/activity/status`, `team/scope/claim`, `team/scope/release`, `team/scope/renew` |
| Blackboard / peers | `team/blackboard/note`, `team/contract/change`, `team/peer/query` |
| Task queue | `team/task/offer`, `team/task/list`, `team/task/claim` |
| Conflicts | `team/conflict/report` |
| Vault | `cloud/vault/status`, `cloud/vault/push`, `cloud/vault/pull`, `cloud/vault/activate` |

Inbound `team/event` notifications update the selected session's status and activity without polling unrelated sessions.

## Transport reality

The secure peer layer supports in-memory, WebSocket/WSS, and `aioquic` QUIC sessions. Team connections select `auto`, WebRTC (`aiortc` DataChannel), or HEX's ticket-paired encrypted relay. Personal sync additionally supports WebSocket and QUIC selection.

There is no Iroh dependency or `hex/presence/1`, `hex/delta/1`, `hex/query/1`, or `hex/ui-feed/1` ALPN stream. Hex Desktop receives typed ACP events over stdio, not a direct UI-feed network protocol.

## Verification

```bash
cargo test -p hex-desktop --lib
cargo test -p hex-desktop --test test_desktop_integration
```

Automated tests cover action preparation, selected-session filtering, status refresh, role/eligibility hints, task offer/claim validation, vault provider validation, and typed protocol round trips. Live backend/peer behavior and native Metal rendering require separate integration and manual QA.
