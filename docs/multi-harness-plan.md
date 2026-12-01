# Multi-Harness Integration Plan

Status: proposal (2026-12-01). Reference checkout: `example/t3code` (gitignored,
`pingdotgg/t3code`). This plan adapts T3 Code's provider architecture to Hex's
native Rust/GPUI desktop app.

## 1. Goal

Let one Hex desktop cockpit drive multiple coding-agent harnesses — the HEX
Agent runtime (today's only backend), Claude Code, Codex, and any generic ACP
agent (Gemini CLI, Kiro, OpenCode, …) — with a per-session harness choice and
capability-gated UI, without forking the chat experience per harness.

Non-goals for this plan: the mobile/web surfaces themselves, a remote host
server (T3's `apps/server` equivalent), and cross-harness session handoff.
Those get their own plans once the adapter boundary exists.

## 2. What T3 Code does (and what we copy)

T3 Code is a TypeScript monorepo: a Node WebSocket server wraps provider CLIs
and serves web/desktop/mobile clients. The parts that matter for us:

| T3 mechanism | Where (relative to `example/t3code`) | Hex adaptation |
| :--- | :--- | :--- |
| One adapter interface: `ProviderAdapterV2` (`openSession` → session runtime with `startTurn`, `interruptTurn`, `respondToRuntimeRequest`, `resumeThread`, `forkThread`, event stream) | `packages/provider-core/src/server/ProviderAdapter.ts` | `HarnessAdapter` trait in a shared crate |
| Rich boolean capability record; UI gates on capabilities, **never on provider names** | `packages/contracts/src/orchestrationV2.ts` (`OrchestrationV2ProviderCapabilities`) | `HarnessCapabilities` struct; existing hex-only surfaces become capability-gated |
| Driver vs instance split (two accounts of one harness stay isolated) | `packages/provider-core/src/server/driver.ts`, `apps/server/src/provider/ProviderInstanceRegistry.ts` | `HarnessKind` (protocol/driver) vs `HarnessInstance` (config, auth, workspace) |
| Generic ACP path stays spec-pure; registry-discovered agents (binary/npx/uvx) plus PATH discovery and user-configured commands | `packages/provider-acp-registry/src/server/AcpRegistrySupport.ts` (registry: `cdn.agentclientprotocol.com/registry/v1/latest/registry.json`) | Generic ACP adapter + launch-spec registry |
| Native adapters only for non-ACP protocols: Claude via Agent SDK, Codex via `codex app-server` JSON-RPC/stdio | `apps/server/src/orchestration-v2/Adapters/ClaudeAdapterV2.ts`, `CodexAdapterV2.ts`, `packages/effect-codex-app-server/src/client.ts` | Codex app-server client crate; Claude via ACP adapter first (see §5) |
| Protocol translation confined to adapters; normalized event union (`turn_item.updated`, `runtime_request.updated`, `plan.updated`, `turn.terminal`, …) | `packages/provider-acp/src/server/adapter.ts`, `packages/contracts/src/orchestrationV2.ts` | Keep our existing `AcpEvent` union as the normalized event model (it is already a superset) |
| Per-thread `providerInstanceId` + `modelSelection`; picker UI | `apps/web/src/components/chat/ProviderModelPicker.tsx` | Session catalog stores harness instance + model; picker in composer/sidebar |
| Process supervision, crash recovery, resume gating (`canResumeAfterRestart`) | `packages/provider-acp/src/server/AcpSessionRuntime.ts`, `apps/server/src/orchestration-v2/ProviderRuntimeRecoveryService.ts` | Extend the existing supervised transport in `acp_bridge.rs` per adapter |

What we deliberately do **not** copy: the Effect-TS service machinery, the
WebSocket server layer, and the event-sourced SQLite orchestrator. Hex is a
single-process native app; the runtime already owns durable session state.
We add a desktop-side session→harness catalog, not an event store.

## 3. Current state (what we build on)

- `apps/desktop/src/acp_bridge.rs` — supervised Tokio transport, lossless
  `AcpEventBus` drained on 16 ms GPUI ticks, reconnect with backoff, typed
  outbound RPCs. Spawns exactly one backend: `AcpClient::spawn_acp_server`
  (`python -m harness_core.client.cli acp`) from the sibling `Harness` repo's
  `hex-protocol` crate.
- `apps/desktop/src/chat.rs` — `ChatView` consumes `AcpEvent` and calls bridge
  methods directly. This is the coupling to break.
- The HEX wire protocol is ACP-*shaped* but a custom superset (modes, todos,
  plan artifacts, clarification, teams, extensions, vault, cloud). Real ACP
  agents will never emit most of these; the UI must tolerate their absence.
- Hex-only features that must stay working: Teams, Extensions manager,
  provider-key vault, cloud account/update, Plan/Agent/Code modes, plan cards,
  clarification cards, canonical-final paging.

## 4. Target design

### 4.1 Layout

```text
crates/
├── hex-harness/          # HarnessAdapter trait, HarnessCapabilities,
│                         # HarnessEvent (normalized union), instance/catalog types
├── acp-client/           # Spec-pure Agent Client Protocol client (JSON-RPC/stdio)
└── codex-client/         # codex app-server JSON-RPC client (generated types)
apps/desktop/src/harness/
├── mod.rs                # adapter registry, instance resolution
├── hex.rs                # HEX Agent adapter (wraps hex-protocol; today's bridge)
├── acp.rs                # generic ACP adapter (claude-code-acp, gemini, kiro, …)
├── codex.rs              # Codex adapter (translates app-server → HarnessEvent)
└── launch.rs             # discovery: PATH, registry.json, user-configured commands
```

Protocol clients live in `crates/` so a future host server (for `apps/mobile`
and `apps/web`) reuses them unchanged. Adapter glue stays in the desktop app.
`hex-protocol` remains a path dependency of the hex adapter only.

### 4.2 The adapter boundary

```rust
pub trait HarnessAdapter: Send + Sync {
    fn kind(&self) -> HarnessKind;                    // Hex | Acp | Codex | …
    fn capabilities(&self) -> HarnessCapabilities;
    async fn connect(&self, workspace: &Path) -> Result<()>;
    async fn new_session(&self, req: NewSession) -> Result<SessionRef>;
    async fn load_session(&self, id: &NativeSessionId) -> Result<SessionRef>;
    async fn prompt(&self, session: &SessionRef, req: PromptRequest) -> Result<()>;
    async fn cancel(&self, session: &SessionRef) -> Result<()>;
    async fn respond_approval(&self, req: ApprovalResponse) -> Result<()>;
    async fn list_models(&self) -> Result<Vec<ModelEntry>>;
    fn events(&self) -> HarnessEventBus;              // drained on UI ticks, as today
}
```

`SessionRef` = `{ instance_id, native_session_id }`. The desktop session catalog
(persisted next to `preferences.json`) maps every UI session to its harness
instance, so restarts and reconnects resume against the right backend.

`HarnessEvent` starts as today's `AcpEvent` union renamed, with hex-specific
variants (`Team`, `CloudAccount`, `ExtensionsChanged`, `PlanArtifactReady`,
`ClarificationRequested`, …) documented as capability-gated. Adapters emit only
what their protocol supports; the UI already renders most variants generically.

### 4.3 Capability record (first cut)

| Capability | Hex | Generic ACP | Codex |
| :--- | :-: | :-: | :-: |
| streaming text / thoughts | ✔ | ✔ | ✔ |
| tool cards + diffs | ✔ | ✔ | ✔ |
| approvals (once / always / lease) | ✔ | ✔ (no lease) | ✔ (policy-mapped) |
| plan mode / plan artifacts | ✔ | only if agent emits | ✔ (review mode) |
| todos / clarification | ✔ | ✖ | partial |
| session list / resume / fork | ✔ | resume only | ✔ |
| model listing / switching | ✔ | agent-dependent | ✔ |
| attachments | ✔ | ✔ (prompt content blocks) | ✔ |
| teams / extensions / vault / cloud | ✔ | ✖ | ✖ |

UI rule (copied from T3): every surface checks a capability flag; no
`match harness_kind` in view code. The mode pill, plan cards, Teams workspace,
Extensions manager, and vault UI simply hide for harnesses without them.

### 4.4 Process lifecycle

Reuse the existing supervision pattern per adapter instance: spawn → handshake
→ supervised reconnect (500 ms–30 s backoff) → resume via native session id.
One child process per harness instance per workspace (T3 allows multi-thread
multiplexing where the protocol supports it; ACP does, Codex app-server does).
Stderr tails surface in diagnostics exactly as the Python child's does today.

Launch specs mirror the ACP registry's distribution kinds:

- `binary`: resolve on PATH (`codex`, `gemini`, `kiro`, `opencode`);
- `npx`: e.g. `npx @zed-industries/claude-code-acp` (Claude Code's official ACP
  adapter — this is how Claude Code ships ACP support today);
- `uvx`: Python-distributed agents;
- `custom`: user-entered command + args in Settings (escape hatch, clearly
  marked as trusted local execution).

Auth stays with each harness's own CLI/subscription (T3's
"bring-your-own-subscription" model): we never handle Claude/Codex tokens
ourselves; we detect login state where the protocol exposes it and otherwise
link out to the CLI's auth flow. HEX provider-key vault remains hex-only.

## 5. Phases

Each phase lands as one verified commit (build + full test suite green) before
the next begins.

- **P0 — Repo restructure (done).** `apps/desktop` crate, workspace root,
  `apps/mobile` / `apps/web` reserved.
- **P1 — Adapter boundary, zero behavior change (done).** Extract `HarnessAdapter` /
  `HarnessCapabilities` / `HarnessEvent` into `crates/hex-harness`; wrap today's
  bridge as the `hex` adapter; route `ChatView` through the trait and session
  catalog. All existing tests pass unmodified (fixture paths already updated).
  This is the riskiest refactor (chat.rs is ~22k lines); do it mechanically,
  no UI changes.
- **P2 — Generic ACP adapter (done; picker lives in the command palette).** New `crates/acp-client` implementing real ACP
  (`initialize`, `session/new`, `session/prompt`, `session/update`,
  `session/request_permission`, `session/cancel`, auth methods). Verify against
  `claude-code-acp` and `gemini --experimental-acp`. Capability-gate the UI.
  Ship harness picker (composer + new-session flow) with Hex and ACP agents.
- **P3 — Codex adapter (done).** `crates/codex-client` for `codex app-server`; map
  thread/turn/items, approval policies, and review mode into `HarnessEvent`.
  Reference: `packages/effect-codex-app-server` and `CodexAdapterV2.ts`.
- **P4 — Harness management UX (done).** Settings → Agents lists every backend
  this machine could launch (HEX, ACP agents, Codex) with its state (`Active` /
  `Use` / `Install`), activates one for new sessions, reports the install hint
  when a backend is missing, and edits per-backend defaults for model and mode
  (stored in `preferences.json` under `harness_defaults` and passed to the
  adapter as `NewSession.model` / `.mode`: ACP applies the mode with
  `session/set_mode`, Codex sends the mode as the thread's approval policy).
  Opening the model picker on a non-HEX backend shows that adapter's own
  `list_models` catalog; picking a model stores it as the backend's default,
  because these agents bind a model when a session starts. "Rescan agent
  backends" re-walks `PATH` and merges a cached `acp_registry.json` document
  from the config dir. Remaining deviations:
  - Registry refresh reads the cached document instead of fetching it; the
    desktop has no HTTP client and adding one is out of scope for this phase.
  - ACP v1 has no model catalog, so that picker reports the adapter's
    `unsupported` error and points at session config options instead.
  - Login state is HEX-specific today (`/cloud` status), so the Agents section
    does not surface it for ACP/Codex backends.
- **P5 — Native Claude adapter (done).** `crates/claude-client` speaks Claude
  Code's own programmatic interface: `claude -p --input-format stream-json
  --output-format stream-json --verbose --include-partial-messages
  --permission-prompt-tool stdio`. The desktop's `ClaudeAdapter` maps
  `system/init` (session id, model, permission mode), `stream_event` deltas,
  assistant/tool_use blocks, tool results, `TodoWrite` checklists, `result`
  turn terminators, and `can_use_tool` control requests into normalized events;
  `ApprovalResponse` becomes a `control_response`, cancel becomes the CLI's
  interrupt control request, and sessions are created with a caller-chosen
  `--session-id`/resumed with `--resume`. Settings → Agents and the palette list
  it as "Claude Code (native)" with default model and permission-mode rows.
  Deviation from the original plan text: "native SDK" in Rust means this CLI
  protocol, not the Messages API. Anthropic's Agent SDKs are TS/Python wrappers
  around *this same CLI*; calling the Messages API directly would mean
  reimplementing the agent loop (tools, hooks, subagents, MCP) rather than
  adding Claude Code support. Limits recorded honestly: one live CLI process per
  instance (the CLI is per-conversation), no model catalog endpoint
  (`--model` takes a free-form id), no fork, and no session listing.
- **P6 — Cross-harness fork/handoff (deferred).** T3's `ProviderSwitchService`
  equivalent: carry a transcript into a new harness session. Needs the catalog
  from P1 and stable adapters from P2–P3.

## 6. Risks and open questions

- **chat.rs coupling.** The 22k-line `ChatView` calls bridge methods in hundreds
  of places. P1 must be a pure mechanical indirection; resist redesigning the
  feed at the same time.
- **Protocol drift.** Real ACP ≠ hex superset. Keep `crates/acp-client`
  spec-pure (T3's rule); hex extensions live only in the hex adapter. Unknown
  ACP updates are ignored at the dispatch boundary, as today.
- **Resume semantics differ.** Hex resumes via paged `session/load`; ACP agents
  resume via `session/load` only if they advertise `loadSession`; Codex resumes
  threads natively. The catalog must record `can_resume` per instance and fall
  back to transcript replay (read-only history) when not.
- **Approvals.** Hex leases (`leaseTtlSeconds`) have no ACP equivalent; map
  "allow again" to ACP's always-allow option kind only where the agent offers
  it, otherwise degrade to once-only. Never widen authority silently.
- **Security boundary.** Launching arbitrary local commands is a new trust
  surface: registry entries need integrity checks (sha256 where published),
  custom commands are explicit user actions, and no harness credentials ever
  enter UI state (existing zeroize/masking rules apply unchanged).
- **Naming.** "Harness" is already the sibling repo's name. In UI copy prefer
  "Agent" or "Backend" for the picker; keep `HarnessAdapter` in code.

## 7. Verification

- P1: existing unit + acceptance suites green; synthetic-stdio tests unchanged.
- P2/P3: per-adapter wire-fixture tests (capture real agent JSON-RPC transcripts
  into `apps/desktop/tests/fixtures/`, mirroring the existing
  `acp_wire` fixture pattern), plus headless GPUI acceptance tests driving a
  mock ACP/app-server child.
- Manual native QA per phase: spawn, stream, approve, cancel, reconnect, resume
  against each real harness; capability-gated surfaces hidden, not broken.