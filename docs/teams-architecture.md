# HEX Teams Architecture: Multi-Agent Collaborative Coding

> **Status:** Proposed Design Specification — **Not Yet Implemented in `Hex-App`**.  
> **Scope Note:** HEX Teams spans both the sibling engine repository ([`Stewy8506/Hex-Agent`](https://github.com/Stewy8506/Hex-Agent) / `Harness`) and `Hex-App` (`hex-desktop`). Currently, **no Teams v2 UI panels or peer-mesh handlers exist in `Hex-App`** (`SidebarView` omits the `Team` destination and `team.svg` is used only for `delegate`/`subagent` tool cards in `src/ui/tool_card.rs`). This document captures the cross-repo target architecture and `hex-desktop`'s planned UI/ACP contract.

---

## 1. Executive Summary & Design Principles

HEX Teams lets 2–6 trusted developers connect their local HEX agents to collaborate on the same repository concurrently without storing source code, chats, or memory in a central cloud database.

Rather than running all teammates' agents on a single host laptop over WebRTC—which creates a remote-code-execution (RCE) surface, saturates one host's CPU/RAM, causes working-tree collisions, and breaks on abrupt disconnects—HEX Teams specifies a **Peer-Executed, Coordinator-Sequenced Mesh**:

1. **Local Execution, Shared Coordination:** Each peer's agent executes tools, builds, and tests **locally** inside an isolated [Jujutsu (`jj`)](https://github.com/jj-vcs/jj) workspace + Copy-on-Write (CoW) snapshot. One peer holds a rotating **Coordinator** lease (`host_epoch`) to sequence merges, track soft scope locks, and broadcast signed deltas.
2. **Zero Hardcoded Agent Roles:** AI agents stay general-purpose and task-driven. Only the Coordinator daemon role is special, rotating automatically on failover.
3. **Two-Lane Real-Time Synchronization:** A **Fast Lane** streams sub-second structured intent and interface-contract events over [Iroh](https://docs.iroh.computer/about/faq) QUIC, while a **Slow Lane** replicates immutable, Ed25519-signed `jj` turn deltas and `ledger.db` checkpoints after each verified turn.
4. **Local Derived Graphify Index:** `.hex/graph.json` is never shipped over the network. Each peer updates its Tree-sitter AST graph locally from incoming code diffs to detect scope overlaps and filter peer activity into JIT tool observations without invalidating Turn-0 KV caches.
5. **Minimal Control Plane:** `hex-backend` (in `Harness`) stores only auth, team RBAC, device Ed25519 public keys, and the monotonic `host_epoch` lease record—zero source code, prompts, or diffs touch the database.

---

## 2. System Topology & Cross-Repo Responsibilities

```text
                       ┌───────────────────────────────────────┐
                       │        hex-backend (Minimal DB)       │
                       │  Auth · Team RBAC · Ed25519 Keys ·    │
                       │  project_session_id · host_epoch      │
                       └───────────────────┬───────────────────┘
                                           │ Lease / Discovery (HTTPS)
          ┌────────────────────────────────┼────────────────────────────────┐
          │                                │                                │
          ▼                                ▼                                ▼
┌───────────────────────┐      ┌───────────────────────┐      ┌───────────────────────┐
│  Peer A (Coordinator) │◄────►│    Iroh QUIC Mesh     │◄────►│   Peers B, C, D ...   │
│  ───────────────────  │ QUIC │  • Key-dialed E2EE    │ QUIC │  ───────────────────  │
│  • Local Agent + jj   │      │  • ~90% Direct UDP    │      │  • Local Agent + jj   │
│  • Merge Sequencer    │      │  • Stateless E2EE     │      │  • Local CoW Sandbox  │
│  • Scope Lock Table   │      │    Relay Fallback     │      │  • Local Graphify AST │
│  • Local Graphify AST │      └───────────────────────┘      │  • Local ledger.db    │
│  • Local ledger.db    │                                     │  • Team Blackboard    │
└───────────────────────┘                                     └───────────────────────┘
          │                                                                 │
          └──────────────► ACP / hex/ui-feed/1 ──► Hex-App (hex-desktop) ◄──┘
```

### Cross-Repo Component Ownership

| Component | Target Repo / Owner | Planned Responsibilities |
| :--- | :--- | :--- |
| **Minimal Control Plane** | `Harness` (`hex-backend`) | User auth, Team RBAC (`Owner`, `Admin`, `Member`, `Viewer`), device Ed25519 public keys, `project_session_id` + `repo_fingerprint`, and atomic `host_epoch` Coordinator leases. |
| **Coordinator Daemon** | `Harness` (active lease holder) | Sequences incoming `TurnCommitBundle` merges onto the shared tip, maintains the soft AST scope-lock table, stamps monotonic `turn_seq`, and fans out signed deltas. Does not execute teammates' code. |
| **Peer Agent Runtime** | `Harness` (`agent/orchestrator.py`) | Runs local turns inside a CoW / `jj` workspace using the owner's local R0–R4 Tool Gateway and model router. |
| **Iroh Transport Layer** | `Harness` (`cloud/team_mesh.py`) | Establishes TLS 1.3 QUIC streams by Ed25519 Node ID across four ALPN channels (`hex/presence/1`, `hex/delta/1`, `hex/query/1`, `hex/ui-feed/1`). |
| **Workspaces & Provenance** | `Harness` (`storage/cow.py`, `capabilities/proof.py`) | Colocated `jj` workspaces + CoW snapshots; Ed25519-signed `TurnCommitBundle` payloads + `ProofArtifact` Merkle roots. |
| **Protocol Contract** | `Harness` (`crates/hex-protocol`, `hex_cli/acp.py`) | Typed ACP notifications/RPCs forwarding team presence, scope locks, `jj` conflict notifications, and blackboard events to UI clients. |
| **Desktop UI Surface** | **`Hex-App` (`hex-desktop`)** | Renders Team Session Header, Live Multi-Agent Activity Rail, Conflict & Scope Badges, and Blackboard Drawer over ACP. |

---

## 3. Team Roles, Collaboration Modes & Sync Model

### Dynamic Collaboration Modes (No Hardcoded Agent Personas)
*   **Human-Steered Mode (Default):** Each developer prompts their local agent on any task; the agent claims soft scopes via the Coordinator so disjoint AST subgraphs run concurrently.
*   **Shared Task Queue Mode (Optional Swarm):** Tasks posted to the shared Team Blackboard are claimed dynamically by idle peers whose Graphify blast radius does not overlap active claims.

### Team RBAC Matrix

| Role | Manage Members & Invites | Create Project Sessions | Eligible as Coordinator | Submit Turns & Approve Local R0–R4 | Trigger Manual Coordinator Handoff |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Owner** | Yes | Yes | Yes | Yes | Yes |
| **Admin** | Yes | Yes | Yes | Yes | Yes |
| **Member** | No | Yes | Yes | Yes | No |
| **Viewer** | No | No | No | Read-only (live feed & diffs) | No |

### Two-Lane Synchronization
*   **Lane 1 — Fast Lane (`hex/presence/1`, `hex/query/1`):** Emits compact (~40-token) `INTENT_CLAIM` and Tree-sitter `CONTRACT_CHANGE` events on state transitions and public API edits, plus bounded 1-hop `ask_peer` queries (1 request → 1 reply, cached on the Team Blackboard). Local Graphify filtering injects `<peer_activity>` observations only into overlapping `read_file`/`edit_file`/`grep` tool results, keeping Turn-0 KV caches intact.
*   **Lane 2 — Slow Lane (`hex/delta/1`):** After local verification passes (`VERIFYING → COMPLETED`), the peer submits a BLAKE3/Ed25519-verified `TurnCommitBundle` (`jj_change_id`, `git_tree_oid`, `proof_merkle_root`, `touched_symbols`, `ledger_checkpoint_seq`, `blackboard_notes`). Non-blocking `jj` conflicts emit `CONFLICT_RECONCILE_NEEDED` for a targeted reconciliation turn without stalling other peers.

---

## 4. Epoch-Fenced Coordinator Failover & Security

*   **Heartbeats & Failover:** Coordinator broadcasts `HEARTBEAT(host_epoch, turn_seq, active_locks_hash)` every **3 seconds**. If peers miss heartbeats for **>10 seconds**, eligible online peers compete via `POST /v1/sessions/{project_session_id}/failover/claim`, and `hex-backend` atomically issues `host_epoch = old_epoch + 1` to the peer with the highest verified `last_turn_seq`.
*   **Fencing Tokens:** Every Coordinator action (`SCOPE_GRANT`, `TURN_BROADCAST`, `turn-commit`) carries `host_epoch`; stale leaders waking from sleep are rejected immediately and rejoin as regular peers.
*   **Security Boundaries:** No cross-machine RCE (each agent executes strictly in its owner's local sandbox and local R0–R4 gateway), end-to-end TLS 1.3 QUIC streams over zero-knowledge Iroh relays, Ed25519 + Merkle provenance, and immediate device revocation via `hex-backend`.

---

## 5. Planned `Hex-App` (`hex-desktop`) Surface

When `hex-protocol` and `Harness` expose Teams v2 frames over ACP (`hex/ui-feed/1`), `Hex-App` is designed to render:

1. **Sidebar Team Destination (`src/ui/sidebar.rs`):** Enable the hidden `Team` entry (using `assets/icons/team.svg`) in `SidebarView` to open team sessions alongside solo chats.
2. **Team Session Header (`src/chat.rs`, `src/ui/shell.rs`):** Displays active `project_session_id`, monotonic `host_epoch`, Coordinator badge (with one-click Admin Handoff for `Owner`/`Admin`), and per-peer direct vs. relayed Iroh transport status.
3. **Live Multi-Agent Activity Rail (`src/ui/`):** Shows online peers' active state (`PLANNING`, `RUNNING`, `VERIFYING`), claimed Graphify files/symbols, clickable live diff previews (`DiffView`), and verification pass/fail badges.
4. **Conflict & Scope Badges:** Highlights soft AST lock overlaps in amber (`warning_amber`) and `jj` conflict-reconciliation turns in rose (`rose_fg`) with one-click diff inspection.
5. **Blackboard Drawer:** Displays live `CONTRACT_CHANGE` / `ask_peer` notes and lets operators pin architectural invariants directly to the shared Team Blackboard.

### Phased Rollout Dependencies

| Phase | Owner | Deliverable |
| :--- | :--- | :--- |
| **Phase A** | `Harness` | Iroh QUIC mesh (`cloud/team_mesh.py`) + colocated `jj` snapshots (`storage/cow.py`) + signed `TurnCommitBundle` verification (`capabilities/proof.py`) |
| **Phase B** | `Harness` | Logical Coordinator daemon (`cloud/session.py`), `host_epoch` fencing, 3s/10s heartbeats, and failover election |
| **Phase C** | `Harness` | `INTENT_CLAIM` / `CONTRACT_CHANGE` events, local Graphify JIT injection, and bounded 1-hop `ask_peer` (`agent/orchestrator.py`) |
| **Phase D** | `Harness` + **`Hex-App`** | `crates/hex-protocol` / `hex_cli/acp.py` team frames + **`Hex-App`** `AcpBridge` events, Team Header, Activity Rail, Scope/Conflict Badges, and Blackboard Drawer |
