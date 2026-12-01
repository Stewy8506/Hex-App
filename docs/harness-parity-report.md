# Universal agent support: parity report (T3 Code vs HEX desktop)

**Date:** 2026-12-01
**Reference:** `example/t3code` at `57c1ddc8` ("fix(client-runtime): answered questions show the picked option's label, not its value (#46704)", 2026-12-01)
**Our side:** P1–P5 of `docs/multi-harness-plan.md`, commits `d4399b3`, `75d494a`, `3925cc1`, `5e64ceb`, `87dd905`, `892f288`
**Method:** read T3's provider docs (`docs/internals/03_providers.md`, `00_glossary.md`, `01_architecture.md`), its contracts (`orchestrationV2.ts`, `server.ts`, `providerInstance.ts`), `provider-core` (adapter, driver, MCP, auth, usage, handoff), the nine provider packages, and both Effect protocol clients; compared against our `crates/hex-harness`, `crates/acp-client`, `crates/codex-client`, `crates/claude-client`, and `apps/desktop/src/harness/*`. Ran our suite (`cargo test --workspace`, 645 tests / 22 suites, green). T3 was **read, not run**; no T3 tests were executed.

---

## 1. Verdict

Our architecture follows T3's model closely. Our *orchestration depth* does not.

| Dimension | T3 Code | HEX desktop | Grade gap |
|---|---|---|---|
| Adapter boundary & package layout | `ProviderAdapterV2` + `provider-core` + `packages/provider-*` | `HarnessAdapter` + `hex-harness` + `apps/desktop/src/harness` | **B+ vs A** — same shape, thinner contracts |
| Instance identity & routing | provider instance ids, app ids primary, native ids scoped | instance ids + `SessionRef`, one process per adapter | **B vs A** — weaker id model |
| Capability model | ~70 flags in 12 groups | 22 booleans | **C+ vs A** — coarse, and overstated (see §7) |
| ACP coverage | generated schema, config options, MCP-over-ACP, terminals, elicitation, client policy | v1 subset: init/session/prompt/cancel/mode/permissions | **C+ vs A** |
| Codex coverage | `effect-codex-app-server` + replay fixtures | threads/turns/items/approvals/interrupt/fork/models | **B- vs A-** |
| Claude Code | via ACP adapter only (`claudeAcp.ts`) | **native stream-json driver** | **B vs B** — we are ahead on depth, behind on polish |
| Orchestration (steer, subagents, background work, fork, rollback, handoff) | full | queued prompts only | **D vs A** |
| Approvals & permission honesty | native option ids, no emulated modes, startup phases, early-stop gating | native ids, non-widening choices, no mode/plan gating | **B- vs A** |
| Session state & multi-client | server-owned durable projections, remote/tunnel/mobile | desktop-owned feed + catalog file, single client | **D vs A** |
| Models, catalog, slash commands, skills, usage, auth | model manifest, workspace snapshots, option descriptors, auth + usage controllers | per-adapter `list_models`, static defaults, no auth/usage | **C vs A** |
| Verification | 113 provider/effect test files, replay policy, evals | 645 tests, scripted mock peers, no recorded replays | **C+ vs A** |
| Security/process boundaries | credential stripping per instance, process groups, passive probes, installer ownership, managed policy | env passthrough, `kill_on_drop`, no policy ceiling | **C+ vs A-** |

**Bottom line:** architectural parity ≈ 70–75%, user-visible feature parity for a single-user desktop ≈ 40%, production hardening ≈ 25–30%. What we built is the right skeleton with honest-but-coarse capabilities; T3 has five years of orchestration scar tissue encoded in contracts we have not modelled.

---

## 2. Architecture comparison

### T3 Code
- **Three-layer split:** `apps/server` owns provider processes, terminals, Git, checkpoints, durable state; `packages/contracts` is the typed wire boundary (Effect Schema); `packages/client-runtime` is shared by web, desktop, and mobile so reconnect/multi-environment cannot diverge (`01_architecture.md:10-21`).
- **Nine drivers** behind `ProviderDriver`/`ProviderAdapterV2`: generic ACP, ACP registry (dynamic directory with auth/usage/version management), Cursor, fx, Kiro, Muse, OpenCode, Pi, and Codex app-server. Claude Code is an ACP flavor (`packages/provider-acp-registry/src/server/claudeAcp.ts`), not a native driver.
- **Capability-driven clients:** "Orchestration and clients read declared capabilities, never provider names" (`03_providers.md:1-4`).
- **Size:** 168,629 non-test LOC across `packages/provider-*`, `effect-acp`, `effect-codex-app-server`; 113 test files in those packages (565 package tests repo-wide); mock peers and fixtures under `effect-acp/test/fixtures` and `effect-codex-app-server/test/fixtures`.

### HEX desktop
- **Two-layer split:** `crates/hex-harness` owns the trait, capabilities, event union, instance/launch types, and the durable session catalog; `apps/desktop/src/harness` holds four adapters (HEX, ACP, Codex, Claude) plus discovery. Protocol clients are separate crates (`acp-client`, `codex-client`, `claude-client`).
- **Discovery:** PATH scan plus an optional cached `acp_registry.json`; no server, no remote, no multi-client.
- **Size:** 8,112 non-test LOC across the four harness files and the three protocol crates; 645 tests across 22 suites.
- **Identity:** one `SessionRef { instance_id, native_session_id }` and events keyed by `session_id`; `session_catalog.json` records `can_resume` per instance.

### What that difference costs us
1. **No durable projections.** T3 persists sessions, threads, turns, items, subagents, and background work, then streams projections; late subscribers and reconnects replay. We keep feed state in the `ChatView` process, so a crash loses in-flight tool state, and there is no second client.
2. **Coarse capability surface.** 22 booleans cannot express "fork from a completed turn while a later turn is running", "steering interrupts pending tools", or "terminal status quality: weak". Our UI therefore cannot degrade per-feature the way T3 does; it hides whole surfaces.
3. **Single process per adapter.** Codex and Claude hold one live client; starting or resuming a session replaces it. T3 routes by provider instance with per-instance state and credentials.

---

## 3. Capability model

T3 models twelve capability groups (`contracts/src/orchestrationV2.ts:346-430`): sessions, threads, turns, streaming, tools, approvals, planning, subagents, context transfer, checkpointing, identity ref-strength, and runtime-policy enforcement — roughly 70 flags.

Mapping to our 22 booleans:

| T3 group | We model | Missing from our model |
|---|---|---|
| sessions | `session_resume`, `session_fork` | multiple provider threads per session, provider switching via handoff, pending requests surviving restart |
| threads | `session_fork` | rollback, fork-from-turn, fork-while-running, fork-from-subagent, empty-thread creation, native thread id exposure |
| turns | streaming/tool flags only | native goals, turn ids, interrupt semantics, native resume, active steering, steering-by-interrupt-restart, queued messages, terminal-status quality |
| streaming | `streaming_text`, `thoughts` | plan text, tool-output streaming, message-completed events |
| tools | `tool_cards`, `diffs` | item ids, started/completed split, MCP tools, dynamic callbacks, background wait |
| approvals | `approvals`, `approval_lease` | per-kind approvals (command/read/change/patch), native request ids, live-only callbacks, subagent-originated approvals |
| planning | `todos`, `plan_artifacts` | plan-updated vs todo vs proposed-plan distinction, structured questions, item ids on deltas |
| subagents | — | all six flags |
| context | `attachments` | system/developer/synthetic context, summary generation, handoff consumption, delta vs full handoff, budget |
| checkpointing | — (workspace checkpoints are app-level, not adapter-level) | provider conversation rollback/snapshot, nested scopes |
| identity | — | native id strength per thread/turn/item/request |
| runtime policy | — | native vs client-boundary enforcement, managed ceilings |

This is the single largest structural gap: our gating can say "no fork here", but it cannot say "fork works from completed turns only, and only while the source is idle".

---

## 4. Protocol coverage

**ACP.** T3 has a generated schema (`effect-acp/src/_generated`), a compat layer, and an adapter that handles session config options, runtime model advertisement (`runtimeModel.ts`, 1.2k lines with Claude MCP metadata handling), MCP-over-ACP bridging, client terminals, elicitation forms, client filesystem policy, stderr capture, and native protocol logging. Ours implements initialize/authenticate/new/load/prompt/cancel/set_mode/permission and a typed `session/update` subset; there is **no `session/set_config_option`**, no elicitation, no client fs/terminal methods, and no MCP bridge. Consequence: ACP model switching and ACP-side tool approvals beyond permission requests are unavailable.

**Codex.** T3 mirrors the app-server protocol with replay fixtures. Ours covers threads (start/resume/fork), turns (start/interrupt), typed items (message, reasoning, command, file change, plan), approvals, and model listing. Missing: review turns (`review/start` is a constant in `codex-client/protocol.rs` but no method), thread listing, and live model switching.

**Claude Code.** T3 only reaches Claude through the ACP adapter. We drive the CLI's `stream-json` interface directly (`crates/claude-client`): init, deltas, tool use/results, `TodoWrite` plans, result terminators, `can_use_tool` approvals, interrupt, permission-mode control requests, `--session-id`/`--resume`. That is genuine extra depth, but we do not surface hooks or subagents, and we do not yet wire the live `set_permission_mode` control request into the cockpit (the client supports it; the trait has no mode-setter).

---

## 5. Orchestration depth

| Capability | T3 | HEX |
|---|---|---|
| Queued turns | yes, server-owned with pending/completed/cancelled states | client-side `PromptQueue` (chars/limit) |
| Active steering | yes, per-provider semantics incl. tool interruption and attachment handling | no |
| Subagents | projected as threads with lifecycle, wait/close/fork | no |
| Background work | tracked so idle cleanup cannot kill a session | no |
| Fork | from turn, from subagent, while running, with context handoff | Codex only (`thread/fork`), no handoff |
| Rollback | conversation rollback gated on provider capability, coordinated with checkpoints | no conversation rollback |
| Checkpoints | server-owned Git refs, capture after turn end, revert rejected if provider cannot roll back (`01_architecture.md:49-65`) | workspace Git checkpoints per session (`git_checkpoints.rs`), captured before each turn, **not** coordinated with provider conversation state |
| Provider handoff | context transfer with budget, native or portable resolution | deferred (P6) |
| Multi-folder workspaces | yes, extra writable roots | single workspace |

Our checkpoint capture is generic (session-keyed), so it works for every backend — but reverting files without reverting the agent's conversation is exactly the inconsistency T3 forbids.

---

## 6. Approvals and permission honesty

T3's rules (`03_providers.md`): never emulate a missing mode by auto-answering approvals; pass native option ids unchanged; every request must be declinable; hide plan mode unless it produces plan cards; derive startup phases from real protocol signals; gate cancellation on the provider's turn-started signal.

Where we stand:
- **Good:** approval ids are native (JSON-RPC id for ACP/Codex, control request id for Claude); "allow for session" degrades to once where the harness offers no lease (`acp.rs::preferred_kinds`, `claude.rs::decision_for`); unknown approval ids are refused rather than answered.
- **Missing:** no mode-honesty audit (we advertise `modes` from the ACP handshake but do not verify the agent enforces them); plan mode is not gated on plan artifacts; no startup phases, so the UI cannot distinguish "launching" from "thinking"; cancel is sent immediately, which can be dropped before the provider registers the prompt (T3's "Early Stop" trap).

---

## 7. Self-audit findings (bugs in our code, found while comparing)

1. **Codex capabilities overstated the adapter.** `HarnessCapabilities::codex()` claimed `review_mode`, `model_switching`, and `session_list` while `CodexAdapter` implemented none of them (no review turn, no live model switch, no thread listing). *Fixed:* all three flags are now `false`, so the surfaces gate off instead of failing at runtime.
2. **Claude mode switching was unreachable.** `claude-client` implemented `set_permission_mode`, but `HarnessAdapter` had no mode-setter, so `modes: true` was display-only. *Fixed:* the trait has `set_mode`, Claude and ACP implement it, and the composer's mode control routes to the owning adapter (HEX keeps the bridge path).
3. **Session list was aspirational everywhere except HEX.** `session_list` was true for Codex, yet nothing lists provider-side sessions for any backend; our catalog only knows what this app created. *Fixed:* the flag is `false` for Codex.
4. **Cancellation is not gated** on a provider turn-started signal for any backend. *Open.*
5. **Claude restarts replace the live process**, so two Claude conversations cannot be live at once; the same is true of Codex. Nothing in the UI says so. *Open.*

---

## 8. Models, settings, auth, usage

- T3: bundled `model-manifest.json` with `updatedAt` and broken-version minimums, per-workspace snapshots with TTL and pending states, option descriptors, slash commands, skills with invocation policy, sub-providers, usage limits with reset credits, auth controllers with login/logout and endpoint metadata, per-instance env vars with secret references, managed policy ceilings.
- Ours: HEX catalog; Codex `model/list`; ACP/Claude explicitly unsupported; per-backend model and mode defaults; Settings → Agents lists state and install hints; discovery from PATH plus a cached registry document. No slash commands, no skill discovery for agent backends, no auth status, no usage limits, no per-instance credentials.

---

## 9. Testing and verification

- T3: 113 provider/effect test files; documented policy of replay fixtures recorded from real providers, replayed through the real orchestrator, adapter, and projections; hand-written frames only for logic and failure paths a real provider cannot trigger (`03_providers.md`, "Cross-provider traps and testing").
- Ours: 645 tests over 22 suites, including 7 Claude wire tests, 5 Codex wire tests, 20 ACP wire tests, and adapter unit tests for mapping and capability claims. Every wire test uses a **scripted mock peer**, not a recorded transcript, and no test drives a real `claude`, `codex`, or ACP binary. That is why the capability-overstatement bugs in §7 went unnoticed: the tests assert what we intended, not what the protocol says.

---

## 10. Where we are genuinely ahead

1. **Native Claude Code.** T3 has no stream-json driver; we do, including caller-chosen session ids for stable resume.
2. **Operational simplicity.** One Rust binary, no server, no database, no websocket contract versioning — appropriate for a single-user desktop.
3. **Honest unsupported errors.** ACP/Claude model pickers report the adapter's real limitation instead of showing an empty catalog.
4. **Capability-gated palette and Agents settings** cover the "pick a backend, see what it can do, rescan" loop in a fraction of T3's surface.

---

## 11. Prioritized backlog

| # | Work | Impact | Effort |
|---|---|---|---|
| 1 | Fix capability overstatements (Codex review/model-switch/session-list; Claude modes) | Trust: gating becomes truthful | S |
| 2 | Gate cancel on turn-started; settle open tool calls/approvals on cancel, error, and process exit | Removes stuck spinners and orphaned approvals | S–M |
| 3 | ACP `session/set_config_option` + model options | Unlocks model switching for every ACP agent | M |
| 4 | Recorded replay fixtures per protocol (Claude, Codex, ACP) replayed through adapter → events | Prevents the §7 class of bug | M |
| 5 | Surface subagents (Claude/Codex) as nested threads | Large UX win, matches T3 | M–L |
| 6 | Steering and queued turns behind the adapter boundary | Turns the prompt queue into real orchestration | M |
| 7 | Conversation rollback + checkpoint coordination (reject revert when the provider cannot roll back) | Correctness of the existing checkpoint feature | M |
| 8 | Provider handoff (P6): transcript transfer with budget | The headline T3 feature we lack | L |
| 9 | Per-instance credentials/auth status + usage limits | Multi-account parity | M |
| 10 | Server-owned state and multi-client | Only if remote/mobile is a product goal | XL |

Items 1–3 are days, not weeks, and close most of the *honesty* gap. Items 5–8 are where the remaining product difference lives.

---

## 12. Caveats

- Grades are judgment calls backed by the file references above, not a scored rubric.
- T3 was not executed; its behavior is inferred from docs, contracts, and code.
- Our live paths (real `claude`, `codex`, ACP agents) remain unverified in this report; the numbers describe tests, not real-session confidence.
- T3's `packages/provider-*` includes vendor-specific drivers (Cursor, fx, Muse, Pi) we deliberately do not target; the comparison weights shared protocol families, not driver count.
