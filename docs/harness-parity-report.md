# Universal agent support: parity report (T3 Code vs HEX desktop)

**Date:** 2026-12-01 (post-fix revision)
**Reference:** `example/t3code` at `57c1ddc8` ("fix(client-runtime): answered questions show the picked option's label, not its value (#46704)", 2026-12-01)
**Our side:** P1–P5 of `docs/multi-harness-plan.md` (`d4399b3`, `75d494a`, `3925cc1`, `5e64ceb`, `87dd905`, `892f288`) plus the capability-honesty fix `20805a5`
**Method:** read T3's provider docs (`docs/internals/03_providers.md`, `00_glossary.md`, `01_architecture.md`), its contracts (`orchestrationV2.ts`, `server.ts`, `providerInstance.ts`), `provider-core` (adapter, driver, MCP, auth, usage, handoff), the nine provider packages, and both Effect protocol clients; compared against our `crates/hex-harness`, `crates/acp-client`, `crates/codex-client`, `crates/claude-client`, and `apps/desktop/src/harness/*`. Ran our suite (`cargo test --workspace`, **646 tests / 22 suites, green**). T3 was **read, not run**; no T3 tests were executed.

> **What changed in this revision.** The first issue of this report found capability flags that failed at runtime. Those are fixed: Codex no longer claims review turns, live model switching, or thread listing, and Claude's permission modes are now actually switchable through the adapter boundary (`HarnessAdapter::set_mode`, wired from the composer's mode control). §7 records each finding as fixed or open, and the grades below reflect the corrected record. No other part of the comparison changed.

---

## 1. Verdict

Our architecture follows T3's model closely. Our *orchestration depth* does not.

| Dimension | T3 Code | HEX desktop | Grade gap |
|---|---|---|---|
| Adapter boundary & package layout | `ProviderAdapterV2` + `provider-core` + `packages/provider-*` | `HarnessAdapter` + `hex-harness` + `apps/desktop/src/harness` | **B+ vs A** — same shape, thinner contracts |
| Instance identity & routing | provider instance ids, app ids primary, native ids scoped | instance ids + `SessionRef`, one process per adapter | **B vs A** — weaker id model |
| Capability model | ~70 flags in 12 groups | 22 booleans, now honest (see §7) | **B- vs A** — coarse but no longer overstated |
| ACP coverage | generated schema, config options, MCP-over-ACP, terminals, elicitation, client policy | v1 subset: init/session/prompt/cancel/mode/permissions | **C+ vs A** |
| Codex coverage | `effect-codex-app-server` + replay fixtures | threads/turns/items/approvals/interrupt/fork/models | **B- vs A-** |
| Claude Code | via ACP adapter only (`claudeAcp.ts`) | **native stream-json driver, incl. live permission-mode switch** | **B+ vs B** — we are ahead on depth |
| Orchestration (steer, subagents, background work, fork, rollback, handoff) | full | queued prompts only | **D vs A** |
| Approvals & permission honesty | native option ids, no emulated modes, startup phases, early-stop gating | native ids, non-widening choices, real mode switching for Claude/ACP, no plan/mode gating | **B vs A** |
| Session state & multi-client | server-owned durable projections, remote/tunnel/mobile | desktop-owned feed + catalog file, single client | **D vs A** |
| Models, catalog, slash commands, skills, usage, auth | model manifest, workspace snapshots, option descriptors, auth + usage controllers | per-adapter `list_models`, static defaults, no auth/usage | **C vs A** |
| Verification | 113 provider/effect test files, replay policy, evals | 646 tests, scripted mock peers, no recorded replays | **C+ vs A** |
| Security/process boundaries | credential stripping per instance, process groups, passive probes, installer ownership, managed policy | env passthrough, `kill_on_drop`, no policy ceiling | **C+ vs A-** |

**Bottom line:** architectural parity ≈ 70–75%, user-visible feature parity for a single-user desktop ≈ 40%, production hardening ≈ 25–30%. The capability record now tells the truth, which raises the *trustworthiness* of the gating work without changing the amount of orchestration behind it. T3 still has five years of orchestration scar tissue encoded in contracts we have not modelled.

---

## 2. Architecture comparison

### T3 Code
- **Three-layer split:** `apps/server` owns provider processes, terminals, Git, checkpoints, durable state; `packages/contracts` is the typed wire boundary (Effect Schema); `packages/client-runtime` is shared by web, desktop, and mobile so reconnect/multi-environment cannot diverge (`01_architecture.md:10-21`).
- **Nine drivers** behind `ProviderDriver`/`ProviderAdapterV2`: generic ACP, ACP registry (dynamic directory with auth/usage/version management), Cursor, fx, Kiro, Muse, OpenCode, Pi, and Codex app-server. Claude Code is an ACP flavor (`packages/provider-acp-registry/src/server/claudeAcp.ts`), not a native driver.
- **Capability-driven clients:** "Orchestration and clients read declared capabilities, never provider names" (`03_providers.md:1-4`).
- **Size:** 168,629 non-test LOC across `packages/provider-*`, `effect-acp`, `effect-codex-app-server`; 113 test files in those packages (565 package tests repo-wide); mock peers and fixtures under `effect-acp/test/fixtures` and `effect-codex-app-server/test/fixtures`.

### HEX desktop
- **Two-layer split:** `crates/hex-harness` owns the trait, capabilities, event union, instance/launch types, and the durable session catalog; `apps/desktop/src/harness` holds four adapters (HEX, ACP, Codex, Claude) plus discovery. Protocol clients are separate crates (`acp-client`, `codex-client`, `claude-client`).
- **Trait surface:** 15 async methods — `kind`, `instance`, `capabilities`, `events`, `connect`, `is_connected`, `new_session`, `load_session`, `prompt`, `cancel`, `set_mode`, `respond_approval`, `list_models`, `fork_session`, `shutdown`. `set_mode` is the newest: it defaults to `Unsupported`, so a harness without a live mode switch says so instead of silently accepting one.
- **Discovery:** PATH scan plus an optional cached `acp_registry.json`; no server, no remote, no multi-client.
- **Size:** 6,743 non-test LOC across the four harness files and the three protocol crates (8,175 lines total; non-test counts lines before each file's `#[cfg(test)]` block); 646 tests across 22 suites.
- **Identity:** one `SessionRef { instance_id, native_session_id }` and events keyed by `session_id`; `session_catalog.json` records `can_resume` per instance and also supplies the native id when a session's UI id differs.

### What that difference costs us
1. **No durable projections.** T3 persists sessions, threads, turns, items, subagents, and background work, then streams projections; late subscribers and reconnects replay. We keep feed state in the `ChatView` process, so a crash loses in-flight tool state, and there is no second client.
2. **Coarse capability surface.** 22 booleans cannot express "fork from a completed turn while a later turn is running", "steering interrupts pending tools", or "terminal status quality: weak". Our UI therefore cannot degrade per-feature the way T3 does; it hides whole surfaces. (The booleans are now accurate, but accuracy is not granularity.)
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

### Post-fix truth table

Every boolean is now either implemented by the adapter that claims it or `false`. The states that changed in `20805a5` are marked.

| Flag | HEX | ACP | Codex | Claude |
|---|---|---|---|---|
| streaming, tool cards, approvals, attachments | ✓ | ✓ | ✓ | ✓ |
| thoughts / todos | ✓ | handshake | ✓ | ✓ |
| diffs | ✓ | ✓ | ✓ | ✗ |
| modes | ✓ | handshake | at thread start | **✓ live switch (was display-only)** |
| model listing | ✓ | handshake | ✓ | ✗ |
| model switching | ✓ | handshake | **✗ (was claimed)** | ✗ |
| session resume | ✓ | handshake | ✓ | ✓ |
| session fork | ✓ | ✗ | ✓ | ✗ |
| session list | ✓ | ✗ | **✗ (was claimed)** | ✗ |
| review mode | ✗ | ✗ | **✗ (was claimed)** | ✗ |
| plan artifacts, clarification, lease | ✓ | ✗ | ✗ | ✗ |
| teams, extensions, vault, cloud | ✓ | ✗ | ✗ | ✗ |

Codex's `modes` is true because the approval policy is real and settable when the thread starts; it has no live mode switch, and the composer now says exactly that instead of sending an unknown mode somewhere.

---

## 4. Protocol coverage

**ACP.** T3 has a generated schema (`effect-acp/src/_generated`), a compat layer, and an adapter that handles session config options, runtime model advertisement (`runtimeModel.ts`, 1.2k lines with Claude MCP metadata handling), MCP-over-ACP bridging, client terminals, elicitation forms, client filesystem policy, stderr capture, and native protocol logging. Ours implements initialize/authenticate/new/load/prompt/cancel/set_mode/permission and a typed `session/update` subset; there is **no `session/set_config_option`**, no elicitation, no client fs/terminal methods, and no MCP bridge. Consequence: ACP model switching and ACP-side tool approvals beyond permission requests are unavailable. `session/set_mode` is now also reachable at runtime, not just at session creation.

**Codex.** T3 mirrors the app-server protocol with replay fixtures. Ours covers threads (start/resume/fork), turns (start/interrupt), typed items (message, reasoning, command, file change, plan), approvals, and model listing. Missing: review turns (`review/start` is a constant in `codex-client/protocol.rs` but no method), thread listing, and live model switching. `start_turn` already accepts a per-turn `model` and `approvalPolicy`, so live switching is a small adapter feature rather than a protocol gap — it is simply not implemented, and the capability record now says so.

**Claude Code.** T3 only reaches Claude through the ACP adapter. We drive the CLI's `stream-json` interface directly (`crates/claude-client`): init, deltas, tool use/results, `TodoWrite` plans, result terminators, `can_use_tool` approvals, interrupt, permission-mode control requests (`set_permission_mode`), `--session-id`/`--resume`. The live mode switch is now wired end to end: `ClaudeAdapter::set_mode` validates the id against the CLI's five modes, sends the control request on the bound process (or resumes the conversation with `--permission-mode` when the live process belongs to another session), and emits `CurrentMode` so the UI reflects it. We still do not surface hooks or subagents.

The composer's canonical modes map onto native ids in `ChatView::harness_mode_id`: Plan→`plan`, Agent/Code→`acceptEdits`, Chat→`default` for Claude; the lowercase canonical name for ACP agents that use those ids. That mapping is a heuristic, not a protocol guarantee: an ACP agent with different ids rejects the switch and the feed reports the agent's error, and "Agent" and "Code" are indistinguishable to Claude.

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
- **Good (new):** a mode switch either reaches the owning adapter or reports why it cannot. Claude rejects ids outside its own vocabulary before touching a process; Codex reports that its mode is fixed at thread start; a failed ACP `set_mode` surfaces the agent's error instead of a silent no-op.
- **Missing:** no mode-honesty audit (we advertise `modes` from the ACP handshake but do not verify the agent enforces them); plan mode is not gated on plan artifacts; no startup phases, so the UI cannot distinguish "launching" from "thinking"; cancel is sent immediately, which can be dropped before the provider registers the prompt (T3's "Early Stop" trap).

---

## 7. Self-audit findings (bugs in our code, found while comparing)

1. **Codex capabilities overstated the adapter.** `HarnessCapabilities::codex()` claimed `review_mode`, `model_switching`, and `session_list` while `CodexAdapter` implemented none of them (no review turn, no live model switch, no thread listing). *Fixed in `20805a5`:* all three flags are `false`, and the capability tests assert their absence so the claim cannot drift back.
2. **Claude mode switching was unreachable.** `claude-client` implemented `set_permission_mode`, but `HarnessAdapter` had no mode-setter and the mode control always called the HEX bridge, so `modes: true` was display-only. *Fixed in `20805a5`:* the trait has `set_mode`, Claude and ACP implement it, and the composer routes to the owning adapter (HEX keeps the bridge path).
3. **Session list was aspirational everywhere except HEX.** `session_list` was true for Codex, yet nothing lists provider-side sessions for any backend; our catalog only knows what this app created. *Fixed in `20805a5`:* the flag is `false` for Codex.
4. **Cancellation is not gated** on a provider turn-started signal for any backend. *Open.*
5. **Claude restarts replace the live process**, so two Claude conversations cannot be live at once; the same is true of Codex. Nothing in the UI says so. *Open.*
6. **Capability gating is only as good as its tests.** The overstatements survived because every wire test uses a scripted mock peer and asserts intent, not protocol truth. The fix added assertions on the *absence* of unimplemented flags, which catches regression but not the next invented capability. *Open until replay fixtures exist (backlog #3).*

---

## 8. Models, settings, auth, usage

- T3: bundled `model-manifest.json` with `updatedAt` and broken-version minimums, per-workspace snapshots with TTL and pending states, option descriptors, slash commands, skills with invocation policy, sub-providers, usage limits with reset credits, auth controllers with login/logout and endpoint metadata, per-instance env vars with secret references, managed policy ceilings.
- Ours: HEX catalog; Codex `model/list`; ACP/Claude explicitly unsupported; per-backend model and mode defaults; Settings → Agents lists state and install hints; discovery from PATH plus a cached registry document. No slash commands, no skill discovery for agent backends, no auth status, no usage limits, no per-instance credentials.

---

## 9. Testing and verification

- T3: 113 provider/effect test files; documented policy of replay fixtures recorded from real providers, replayed through the real orchestrator, adapter, and projections; hand-written frames only for logic and failure paths a real provider cannot trigger (`03_providers.md`, "Cross-provider traps and testing").
- Ours: **646 tests over 22 suites** (one more than the previous edition: `unknown_permission_modes_are_rejected_before_any_process`). By crate: 20 ACP wire tests, 14 Codex tests, 7 Claude client tests, 18 `hex-harness` tests. In the desktop: 10 Claude adapter, 8 Codex adapter, 8 ACP adapter, 2 HEX adapter, 7 registry, 7 discovery (`launch.rs`), and 10 `chat.rs` tests.
- Still true: every wire test uses a **scripted mock peer**, not a recorded transcript, and no test drives a real `claude`, `codex`, or ACP binary. The new capability assertions pin what the adapters implement; they do not prove the protocol does.

---

## 10. Where we are genuinely ahead

1. **Native Claude Code.** T3 has no stream-json driver; we do, including caller-chosen session ids for stable resume and a live permission-mode switch.
2. **Operational simplicity.** One Rust binary, no server, no database, no websocket contract versioning — appropriate for a single-user desktop.
3. **Honest unsupported errors.** ACP/Claude model pickers report the adapter's real limitation instead of showing an empty catalog, and now the mode control does the same.
4. **Capability-gated palette and Agents settings** cover the "pick a backend, see what it can do, rescan" loop in a fraction of T3's surface — with a capability record that matches the code.

---

## 11. Prioritized backlog

| # | Work | Impact | Effort |
|---|---|---|---|
| 1 | ~~Fix capability overstatements (Codex review/model-switch/session-list; Claude modes)~~ **done in `20805a5`** | Trust: gating is truthful | S |
| 2 | Gate cancel on turn-started; settle open tool calls/approvals on cancel, error, and process exit | Removes stuck spinners and orphaned approvals | S–M |
| 3 | Recorded replay fixtures per protocol (Claude, Codex, ACP) replayed through adapter → events | Prevents the §7 class of bug | M |
| 4 | ACP `session/set_config_option` + model options | Unlocks model switching for every ACP agent | M |
| 5 | Codex live model switch (`start_turn` already takes `model`) and a per-turn policy switch | Makes Codex's `modes`/`model_switching` true by implementation | S |
| 6 | Surface subagents (Claude/Codex) as nested threads | Large UX win, matches T3 | M–L |
| 7 | Steering and queued turns behind the adapter boundary | Turns the prompt queue into real orchestration | M |
| 8 | Conversation rollback + checkpoint coordination (reject revert when the provider cannot roll back) | Correctness of the existing checkpoint feature | M |
| 9 | Provider handoff (P6): transcript transfer with budget | The headline T3 feature we lack | L |
| 10 | Per-instance credentials/auth status + usage limits | Multi-account parity | M |
| 11 | Server-owned state and multi-client | Only if remote/mobile is a product goal | XL |

Item 1 is closed. Items 2–4 are days, not weeks, and close most of the remaining *honesty* gap. Items 6–9 are where the remaining product difference lives.

---

## 12. Caveats

- Grades are judgment calls backed by the file references above, not a scored rubric.
- T3 was not executed; its behavior is inferred from docs, contracts, and code.
- Our live paths (real `claude`, `codex`, ACP agents) remain unverified in this report; the numbers describe tests, not real-session confidence. The new mode path in particular is verified by compile and unit tests, not against a running CLI.
- The composer→native mode mapping (§4) is a heuristic for non-Claude backends; only Claude's five permission modes are a fixed, validated vocabulary.
- T3's `packages/provider-*` includes vendor-specific drivers (Cursor, fx, Muse, Pi) we deliberately do not target; the comparison weights shared protocol families, not driver count.
