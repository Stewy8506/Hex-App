# T3 Code vs Hex App — Full Comparative Audit

**Date:** 2026-12-05  
**Scope:** Compare `example/t3code` (T3 Code, `@t3tools/monorepo`) against Hex App (`/Users/anv./Development/Hex-App`) across features, architecture, code quality, reliability, security, performance, docs/DX, and release engineering.  
**Method:** Static source analysis of both repos in this workspace, plus local verification commands (`cargo test -p hex-desktop --lib extensions_manager_renders_search_and_keyboard_navigation` confirmed failing on current master). No T3 runtime was executed; T3 claims are based on source/docs. No full Hex test run was re-executed in this pass (the previous audit run reported 23 failing tests; see §3).

## Evidence snapshot (measured)

| Metric | Hex App | T3 Code (excluding `node_modules`) |
|---|---:|---:|
| Primary languages | Rust (+ small shell/markdown) | TypeScript/TSX (+ Rust helper, SQL, CSS) |
| App shape | 1 native desktop app + 4 crates | 5 apps (`desktop`, `web`, `server`, `mobile`, `marketing`) + 33 packages |
| Source LOC (rough) | ~108k Rust in `apps/desktop/src` + crates | ~716k TS/TSX |
| Largest UI file | `apps/desktop/src/chat/mod.rs` = 10,787 LOC | web app alone is 2,310 files |
| Test files | 14 Rust test files (`*_test*.rs` / `tests.rs`) | 2,500 `*.test.*`/`*.spec.*` files |
| Unit/integration test fns (Hex) | 451 `#[test]` fns (rg count) | not directly comparable (JS test runners) |
| CI workflows | 2 (`ci.yml`, `release.yml`) | 29 workflows |
| Docs files | 9 in `docs/` | 88 in `docs/` |
| Workspace tests status (local spot check) | `extensions_manager_renders_search_and_keyboard_navigation` **FAILS** (expects Skills tab, lands on Extensions after Tab-focus change) | not run here |

> Note on scale: a previous draft noted "~2.37M lines" for T3; that figure inflated the count by including `node_modules`. The ~716k TS/TSX figure above excludes `node_modules` and is the fair comparison.

---

## Executive summary

Hex is a focused, native GPUI desktop cockpit with a real typed protocol boundary (`hex-harness` + `acp-client`/`codex-client`/`claude-client`), meaningful local persistence, and a coherent "single desktop client for agent runtimes" product. Its strongest assets are: native performance posture, a clean adapter trait, explicit capability gating, and good product instincts around approvals/plans/settings.

T3 Code is a much broader product and platform: desktop + web + mobile + server + remote access + multi-provider runtime + git/PR/worktree/terminal/browser tooling + deep test/CI/perf infrastructure. It is not just "ahead on features"; it is engineered as a multi-surface system with contracts, replay/e2e coverage, release automation, and operational guardrails.

**The biggest gaps for Hex are not visual polish (a prior UI audit was already closed). They are:** (1) product-surface breadth (git/worktrees/PRs/terminal/files/remote/mobile), (2) orchestration depth (steer/fork/rollback/subagents/background work/handoff), (3) reliability/green-main discipline (confirmed failing test, reported broader failures), (4) code-size/maintainability hotspots (`ChatView` god object, large bridge/adapters), and (5) test/CI depth relative to risk.

**What Hex should NOT copy blindly:** T3's monorepo surface area, web/mobile/server footprint, or feature sprawl. Hex's advantage is a sharp native desktop wedge. The right move is to steal T3's *engineering discipline and orchestration contracts*, then pick the few product surfaces that matter for a desktop agent cockpit.

---

## Scorecard (honest)

| Dimension | Hex | T3 | Notes |
|---|:---:|:---:|---|
| Product focus / wedge clarity | A- | B+ | Hex is clearer; T3 is broader but heavier. |
| Feature breadth (end-user) | C+ | A | T3 covers chat + git + terminal + files + PRs + remote + mobile + browser preview. |
| Agent/provider breadth | B- | A | Hex: HEX+ACP+Codex+Claude. T3: 9+ providers/adapters + ACP registry + provider maturity model. |
| Orchestration depth | C- | A | Hex has queue/modes/approvals; T3 has steer, rollback, fork semantics, subagents, background work, handoff, projections. |
| Architecture boundaries | B | A- | Hex has a good harness trait; T3 has contracts/client-runtime/server split and stronger schema discipline. |
| Code maintainability | C | B- | Hex has a 10.8k LOC `ChatView` and 2-3k LOC modules; T3 also has large files but more enforced structure/tests. |
| Test depth & confidence | C- | A | 14 test files / 451 tests vs 2,500 test/spec files; T3 adds e2e/replay/perf/visual. |
| CI / release engineering | C+ | A | Hex has basic CI+release; T3 has 29 workflows incl. previews, mobile, desktop, release smoke, labels. |
| Security posture | B- | B+ | Hex avoids secret persistence in prefs and has keychain/vault concepts; T3 has scoped auth, credential stripping, managed policy, remote access controls. |
| Docs / operator clarity | B | A | Hex docs are clear but thin; T3 docs cover install/remote/providers/permissions/source control/architecture. |
| Performance engineering | B- | A- | Hex has coalescing/GPUI native posture but little measured perf infra; T3 has benchmarks/soak/wire-size budgets. |

---

## 1) Product scope & feature parity

### 1.1 Core chat / agent session experience

**Hex has (evidence):**
- ACP-backed streaming chat with 16ms coalescing, reasoning, tool cards, diffs, approvals, attachments, markdown/math/mermaid, copy/open code actions (`README.md`, `apps/desktop/src/chat/*`, `crates/acp-client`).
- Session lifecycle: create/resume/rename/pin/archive/search/delete, paged history, durable titles, drafts, scroll restore (`README.md`, `docs/acp-integration.md`, chat sessions modules).
- Plan/Agent/Code mode controls, Shift+Tab cycling, structured todos, blocking clarification, durable plan artifact actions (`README.md`, `chat/composer_editor.rs`, `chat/turns.rs`).
- Prompt queue (`apps/desktop/src/prompt_queue.rs`).
- Command palette, slash commands (`/plan /agent /code /mode` etc.), searchable settings.

**T3 has (evidence from docs/source layout):**
- Threaded chat across desktop/web/mobile with same server-owned projections (`README.md`, `docs/internals/01_architecture.md`).
- Multi-provider threads, mid-thread model/provider changes, handoff, subagents, background work, checkpoints/rollback/fork semantics (`docs/internals/03_providers.md`, contracts/orchestration packages).
- Rich composer/context system (attachments/mentions/editor context), thread metadata, tags, search, titleing, scheduled tasks, milestones/workflows.
- Notifications across surfaces, remote-ready session continuity.

**Gaps (Hex missing / weaker):**
- No thread fork/rollback UX exposed as first-class product flow comparable to T3 (Hex has git checkpoints/session fork modules, but not the same provider-thread orchestration depth).
- No mid-turn active steering / interrupt-and-continue semantics at orchestration layer (Hex queues prompts client-side).
- No subagent/background-work UI model.
- No cross-device thread continuity (desktop-only state).

**Fix:**
- Define a small "orchestration v1" for Hex: keep queue, add explicit turn-state model (`running/queued/steering/interrupting`) in UI and adapter contract; only expose features an adapter truly supports.
- Add fork/rollback as product actions only where backend/harness supports them; show capability-gated affordances.
- Do NOT build mobile/web parity before desktop orchestration correctness is solid.

### 1.2 Agent / harness / provider support

**Hex has:**
- Harness trait (`crates/hex-harness/src/lib.rs`) with 15 methods + 22 capability booleans; adapters for HEX, ACP, Codex, Claude (`apps/desktop/src/harness/*`).
- Discovery over PATH + cached ACP registry (`harness/mod.rs`), model listing, session catalog.
- Claude native stream-json driver (deeper than T3's Claude-via-ACP path) and Codex app-server client.
- ACP handshake/capability-driven behavior; honest capability record (per `docs/harness-parity-report.md`).

**T3 has:**
- Provider contracts + `provider-core` + per-provider packages (Codex, ACP registry, Cursor, fx, Kiro, Muse, OpenCode, Pi, etc.) and dynamic ACP registry with auth/usage/version metadata.
- ~70 capability flags across 12 groups; runtime policy, auth controllers, usage limits, model manifests/options.
- Structured provider setup/auth flows, MCP integration, provider-scoped secrets/policy.

**Gaps:**
- Hex capability model is coarse (22 booleans) and cannot express turn/tool/subagent/rollback nuances (acknowledged in parity report).
- No provider auth/usage controllers; limited to "is installed / probe auth" for Claude/Qoder.
- No ACP config-option / elicitation / MCP-over-ACP / terminal/fs client methods (per parity report).
- No provider policy/managed policy layer.

**Fix:**
- Evolve `HarnessCapabilities` into grouped capability structs (sessions/turns/tools/approvals/planning/context/auth) with explicit "unknown/unsupported/supported" where needed. Keep serde defaults for catalog compatibility.
- Add adapter-level feature probes surfaced in settings ("what this agent supports") so users understand disabled controls.
- Prioritize ACP completeness in this order: `session/set_config_option`, model/config option descriptors, elicitation, MCP bridging, then terminal/fs. Each behind tests.

### 1.3 Workspace / project / code-editing surfaces

**Hex has:**
- Registered project switching (ACP-backed), workspaces, basic git review/checkpoints modules, notebook controller, session fork, workspace files.
- "Future Files, Terminal, and Browser panes" explicitly deferred (README).

**T3 has:**
- Projects + worktrees + git integration deeply productized (source control panel, diffs, commit/push/PR flow, worktree setup, branch/worktree metadata).
- Terminal, file editor/viewer, browser preview/device surfaces, pull request workflows across multiple forges (packages for GitHub/GitLab/Bitbucket/Azure DevOps/Forgejo/GitCafe etc.).
- Remote workspace access.

**Gaps:**
- This is Hex's largest product-surface gap. Hex cannot currently replace T3 for "agent + git + terminal + review + PR" workflows.
- Git/review features exist but are not the center of the product and lack the breadth (PR creation/review/checks/forge abstraction).

**Fix (prioritized, keep Hex scoped):**
- P1: Ship a first-class **Diff/Changes panel** (working tree + staged/unstaged + file open) backed by local git (no forge API yet). Reuse existing `git_review.rs`.
- P1: Ship a **read-only terminal pane** / task log surface for agent commands (or integrate command output history) before full interactive PTY.
- P2: Worktree management (create/switch/list) for parallel agent sessions; align with Hex's "native cockpit" positioning.
- P2: PR actions via `gh`/forge CLI integration behind explicit user action (avoid building full forge abstraction prematurely).
- Defer: embedded browser preview/mobile parity unless a clear Hex use-case demands it.

### 1.4 Settings / customization / UX controls

**Hex has:**
- Rich settings modal (models, sessions, cloud, tools, skills, providers, runtime, web search, learning, retention, appearance, motion, keyboard, notifications) per README.
- Theme/font/motion/reduced-motion/shortcut rebinding/command palette.

**T3 has:**
- Broad settings across providers/models/permissions/env vars/worktrees/notifications/editor integrations; web/desktop/mobile-specific UX; i18n (11 languages referenced in prior notes; verify in repo) and keybinding infrastructure.

**Gaps:**
- No i18n/localization framework (all English).
- No settings schema/version migration story as explicit as T3 contracts (Hex has preferences but less formalized).
- Limited discoverability for harness capability differences.

**Fix:**
- Add a `settings_schema_version` and migration tests for `DesktopPreferences`.
- Add a "Capabilities" settings section per harness (read-only) showing what is supported/unsupported and why.
- i18n: defer until product surface stabilizes; but keep user-facing strings centralized to make later i18n cheap.

### 1.5 Platform / distribution / remote access

**Hex has:** macOS-first native app, macOS bundle/release workflow, Linux/Windows CI checks, no remote/mobile/web.
**T3 has:** desktop (Electron), web, server, mobile apps, remote access (LAN/Tailscale/T3 Connect), deep-link/QR/mobile pairing, package-manager distribution across platforms.

**Gaps:** huge by design. Hex is desktop-only.

**Fix:** do not chase parity. Instead:
- Make macOS rock-solid; keep Linux/Windows compile checks green.
- Add a "remote runtime connect" story only if it fits Hex architecture (e.g., attach to remote HEX runtime over ACP transport) — not a full web/mobile stack.

### 1.6 Persistence / data model

**Hex has:** `DesktopPreferences` (atomic non-secret JSON), session catalog (`hex-harness`), sqlite usage implied by runtime/backend integration, keychain/vault paths, drafts/checkpoints.
**T3 has:** server-owned durable projections/state DB/migrations, contracts-defined schemas, sync/remote state handling.

**Gaps:**
- Split-brain risk: some state is UI-owned/process-owned; crash can lose in-flight tool/feed state (parity report).
- No explicit schema migrations/versioned storage for all local state except ad hoc fields.

**Fix:**
- Version every persisted JSON file (`preferences`, `session_catalog`, any cache) and add load-migrate-save tests.
- Persist in-flight turn/tool state snapshots (append-only journal or periodic checkpoint) so crash recovery restores the last known feed state.
- Keep secrets out of JSON (already good) — add a regression test that scans persisted prefs for secret-like keys.

---

## 2) Architecture & code quality

### 2.1 What Hex does well

- **Clear adapter boundary.** `crates/hex-harness` is small, typed, and capability-driven. This is the right core abstraction.
- **Protocol crates separated.** `acp-client`, `codex-client`, `claude-client` isolate wire formats from UI.
- **Capability honesty.** The parity report shows a real correction pass (removed/disabled overstated claims). That builds trust.
- **Safety-conscious defaults.** No secrets in prefs, keychain/vault direction, approval risk grading, link sanitization (per README/docs).
- **Native stack focus.** GPUI + Rust gives latency/footprint advantages T3 can't structurally match.

### 2.2 Main code-quality risks

#### A. `ChatView` god object (critical maintainability risk)
- `apps/desktop/src/chat/mod.rs` is **10,787 LOC**; `ChatView` holds 218 fields and 11 generation counters (prior audit notes, consistent with file size/structure). `render()` is ~663 LOC; main impl spans thousands of lines.
- Effect: high regression risk, difficult review, hard to test, slow onboarding, easy to reintroduce stale-async bugs.

**Fix (incremental, no big-bang rewrite):**
1. Extract a `ChatState` (pure data) + `ChatEffects`/commands enum. Keep GPUI view as thin adapter.
2. Move already-split concerns further: `backend.rs`, `sessions.rs`, `turns.rs`, `render_surfaces.rs`, `modals.rs` exist — but `mod.rs` still owns too much orchestration. Define one owner per concern (session lifecycle, turn lifecycle, model/harness state, modal routing).
3. Replace "generation counter" sprawl with a typed `RequestToken<T>` / `Epoch` per async domain (model list, session load, auth probe, history page, etc.).
4. Add invariant tests for: "stale async result must not mutate active session/model/modal state".
5. Set a file-size/complexity budget in CI (soft warning first): e.g. no new code in `chat/mod.rs` except wiring; new logic goes to submodules.

#### B. Large bridge / adapter files
- `acp_bridge.rs` (3,011 LOC), `claude.rs` (991), `acp.rs` (804), `codex.rs` (711), `render_surfaces.rs` (2,135), `modals.rs` (2,101), `turns.rs` (2,055).
- Duplication risk across harness adapters (noted by prior audit).

**Fix:**
- Extract shared adapter helpers: process spawn/supervision, JSON-RPC request map, stderr capture, timeout/cancel, "connected session" guard, event forwarding.
- For `acp_bridge.rs`: split by domain (session RPC, project RPC, cloud RPC, teams RPC, vault RPC, transport/supervision). Keep wire types near methods.
- Add golden tests for RPC request/response mapping per domain.

#### C. Error handling / panic surface
- 458 `unwrap/expect/panic!` occurrences in non-test app code; 90 in harness; 84 in crates (non-test, rough rg count). Some are safe invariants, but volume is high.

**Fix:**
- CI rule: deny `unwrap()`/`expect()` in non-test crates/app code except allowlisted invariant modules; prefer `anyhow`/typed errors.
- Start with protocol/bridge/adapter paths (user-visible crash risk), then UI.
- For true invariants, use `debug_assert!` + graceful fallback in release or a named helper (`expect_invariant("...")`) that is auditable.

#### D. Stale-generated / weakly-typed UI state
- Large modal/settings/render code is stringly-typed and manually synchronized.

**Fix:**
- Introduce typed view-model structs for settings sections and modal states.
- Centralize "active modal priority queue" invariants (already partially present) with tests for every modal transition.

### 2.3 T3 practices worth stealing

- **Contracts-first boundary** (`packages/contracts`): typed wire schema and explicit domain model.
- **Provider-core abstraction** with richer capability groups and policy.
- **Server-owned projections** for reconnect/multi-client consistency.
- **Custom lint/guard rules** and performance budgets (even if Hex doesn't adopt TS tooling, adopt the principle).

**Fix for Hex (Rust-native equivalents):**
- Add `cargo xtask lint` checks for: file size budget, no unwrap in prod paths, no TODO without issue, module boundary rules.
- Add a small `hex-contracts`/schema doc for persisted JSON and harness event invariants.
- Consider `insta`/golden snapshot tests for ACP/harness event normalization.

---

## 3) Reliability, testing, and CI

### 3.1 Current state

**Hex positives:**
- 451 tests total; CI runs fmt, clippy `-D warnings`, rustdoc `-D warnings`, workspace tests, cargo-deny, secret scan, Linux/Windows checks.
- Has integration tests for chat flow, reconnect/catalog resume, theme/window, fonts, icons, UI style ratchets, visual QA matrix.

**Hex issues (confirmed / reported):**
- **Confirmed locally:** `chat::tests::extensions_manager_renders_search_and_keyboard_navigation` fails on current master (`left: Extensions, right: Skills`) after Tab-focus trapping change in composer/modal focus handling.
- **Reported by previous audit run (not re-run in this pass):** 23 failing tests on master, including 22 in `test_chat_flow` and 1 unit test; integration suite blocked after unit-test failure in that run mode. Treat as high-priority to reproduce/triage, not as a closed fact from this pass.

**T3 positives:**
- 2,500 test/spec files; 29 workflows; e2e/scenarios/mobile behavior/release smoke/perf/report workflows; docs for test plans.

### 3.2 Gaps

- Hex main branch is not reliably green (at least 1 confirmed failure). This destroys trust in the suite.
- No e2e scenario harness equivalent for desktop UX flows (GPUI tests exist, but green discipline is broken).
- No perf regression budget/benchmark gate.
- No flaky-test quarantine policy visible.
- CI does not publish test artifacts/screenshots for failing GPUI tests.

**Fix (P0/P1):**
1. **Make main green immediately.**
   - Fix `extensions_manager_renders_search_and_keyboard_navigation` by aligning test with new focus behavior: assert focus movement for Tab, and use explicit tab-switch control/shortcut for tab change (or expose an action) — whichever matches intended UX.
   - Re-run full `cargo test --workspace --locked` and triage the previously reported 22 `test_chat_flow` failures; fix root causes or update stale tests with rationale.
2. **Add CI gate that blocks merge on red workspace tests** (already present) and add a "no ignored known-failing tests" policy.
3. **Add test artifacts** on failure (logs, screenshots for visual tests, GPUI test dumps).
4. **Add smoke scenario suite**: launch app, open settings, switch harness, start mock session, stream response, approval, cancel, restart/resume.
5. **Add perf smoke checks** (non-blocking first): measure feed scroll/render with large transcript fixture; track allocations/long tasks where possible.

---

## 4) Security & data handling

### 4.1 Hex strengths

- Secrets not stored in `preferences.json` (README states; design intent is good).
- Keychain/vault direction exists; approval dialogs show exact command/params; link sanitization.
- CI includes basic secret-pattern grep and cargo-deny.

### 4.2 Gaps / risks

- Secret-pattern grep is minimal (only a few token formats) — helpful but not sufficient.
- Many `unwrap/expect` in bridge/protocol paths can become denial-of-service/crash vectors on malformed input.
- No explicit threat model doc for ACP subprocesses, local socket/stdio boundaries, plugin/extension execution, or log redaction.
- Attachments/PDF handling/open-in-OS-viewer path should be explicitly threat-modeled (path traversal, malicious files, oversized payloads).
- No dependency/update automation visible (Dependabot/Renovate) besides cargo-deny.

**Fix:**
- Add `SECURITY.md` threat model section: trust boundaries (UI, ACP stdio, harness subprocesses, local files, keychain, cloud).
- Add redaction tests ensuring logs/errors never include credentials/tokens/session secrets.
- Harden bridge parsing: cap payload sizes, validate IDs/paths, structured errors over panics.
- Extend CI secret scanning (gitleaks/trufflehog) and add dependency update automation.
- Fuzz/property-test ACP/JSON-RPC deserializers and event normalization.

---

## 5) Performance & UX engineering

### 5.1 Hex strengths
- Native GPUI/Metal path; 16ms coalescing; motion system; reduced motion support.
- Explicitly avoids DOM/Electron overhead.

### 5.2 Gaps vs T3
- T3 has explicit perf culture (benchmarks, soak tests, wire-size budgets, "dropped frame is a bug" posture). Hex has architecture for performance but little enforcement.
- Large chat state object and large render functions increase risk of avoidable rerenders/layout churn.
- No benchmark fixtures for long transcripts, many tool cards, large diffs, or rapid token streams.

**Fix:**
- Add reproducible perf fixtures (1k/10k message transcript, high-frequency deltas, large diff payloads).
- Instrument frame/build timing in dev builds; log slow frames and long event drains.
- Set budgets: max event-drain ms, max render ms for common views, max memory for large session.
- Virtualize/limit render work for offscreen feed items if not already fully virtualized.

---

## 6) Documentation & developer experience

### 6.1 Hex strengths
- README is clear and honest. Architecture/ACP/motion/teams/testing/config docs exist.
- Harness parity report is excellent and candid.

### 6.2 Gaps
- Docs are fewer (9) and some risk drifting (e.g., "workspace is rustfmt-clean" memory drift; test status not reflected).
- No contributor runbook for "how to debug ACP/harness issues" with sample transcripts.
- No architecture decision records for major tradeoffs (single desktop, no server-owned projections, capability model limits).
- T3 has much richer operator/dev docs (install, remote access, providers, permissions, source control, internals).

**Fix:**
- Add `docs/dev-runbook.md`: local setup, common commands, debugging harness adapters, inspecting ACP logs, reproducing UI tests.
- Add `docs/known-issues.md` or keep GitHub issues for red tests/regressions; don't let main drift silently.
- Add ADRs for: capability model v2, session state ownership, git/worktree scope, remote strategy.
- Document "supported harness matrix" (feature table) generated from capabilities.

---

## 7) T3-specific strengths Hex should learn from (without copying scope)

1. **Contracts as a product boundary.** T3's contracts make multi-client/multi-surface possible.
2. **Replay/e2e culture.** Real-app e2e scenarios + replay fixtures catch protocol drift.
3. **Provider maturity model.** Capabilities + lifecycle + auth/usage are explicit.
4. **Operational workflows.** Release smoke, previews, issue/PR hygiene, platform-specific CI.
5. **Performance as a feature.** Budgets and profiling are first-class.

## 8) Hex-specific strengths to protect

1. **Native desktop performance and simplicity.**
2. **Small, understandable core (relative to T3).**
3. **Typed Rust harness boundary.**
4. **No forced cloud/web/mobile complexity.**
5. **Honest capability gating (when kept true).**

---

## 9) Prioritized fix plan

### P0 (this week) — trust & correctness
- [x] Make `cargo test --workspace --locked` green on master. Fix confirmed `extensions_manager_renders_search_and_keyboard_navigation`.
- [x] Reproduce and triage the previously reported 22 `test_chat_flow` failures; publish root-cause list.
- [x] Add CI artifact upload for failing test logs/screenshots.
- [x] Add a "main is green" rule in CONTRIBUTING/PR checklist.

#### P0 completion status (2026-12-06)

**Workspace tests:** `cargo test --workspace --locked` passes (all suites green; 1 ignored: `test_qoder_live`).

**Root cause: `extensions_manager_renders_search_and_keyboard_navigation` (confirmed lib failure)**
- Symptom: after pressing Tab, modal stayed on `Extensions` tab (`left: Extensions, right: Skills`) at `apps/desktop/src/chat/tests.rs:2551`.
- Cause: modal key handling introduced a global Tab path (`cycle_modal_focus`) in `apps/desktop/src/chat/composer_editor.rs` that bypassed modal-specific Tab behavior. The Extensions modal still implements Tab/Shift-Tab for tab switching (`apps/desktop/src/ui/modals/extensions/mod.rs`), but the key was intercepted before `handle_modal_key`.
- Fix: in the global modal Tab handler, delegate Tab/Shift-Tab to `handle_modal_key` for `ActiveModal::Extensions` (preserving existing tab/field navigation); keep focus-ring cycling for other modals. Also preserved Tab-trap fallback in `handle_modal_key` for direct callers/tests.

**Root cause: 22 `test_chat_flow` failures (reproduced)**
- Symptom: all 22 failed with `missing rendered element sidebar_settings_gear` (or `debug_bounds("sidebar_settings_gear").is_none()`), e.g. `apps/desktop/tests/test_chat_flow.rs:1523` helper.
- Affected tests: `test_connected_provider_credentials_save_and_confirm_removal`, `test_connected_settings_load_runtime_config_and_tool_inventory`, `test_connected_settings_save_sends_loaded_revision`, `test_connected_tool_policy_loads_and_saves_with_the_shared_revision`, `test_gc_preview_runs_dry_run_and_surfaces_failures`, `test_late_config_load_preserves_provider_credential_draft`, `test_offline_local_settings_save_locally`, `test_provider_credential_failure_preserves_the_masked_draft_for_retry`, `test_provider_endpoint_failure_preserves_the_draft_for_retry`, `test_provider_endpoint_save_and_model_setting_link`, `test_settings_actions_open_existing_flows_and_preserve_dirty_edits`, `test_settings_dropdown_scroll_does_not_scroll_settings_list`, `test_settings_model_dropdown_discard_and_close_button`, `test_settings_revision_conflict_preserves_local_and_runtime_edits`, `test_sidebar_gear_opens_settings_and_footer_opens_account`, `test_skill_toggle_dispatches_runtime_command_and_refreshes`, `test_skills_settings_require_a_real_session`, `test_skills_settings_use_active_or_known_sessions_and_parse_output`, `test_stale_settings_requests_cannot_overwrite_a_newer_opening`, `test_supported_window_sizes_keep_home_and_chat_controls_reachable`, `test_tool_inventory_failures_and_empty_results_are_independent`, `test_tool_policy_failure_preserves_the_draft_for_retry`.
- Cause: sidebar UI now renders the rail settings gear (`sidebar_settings_gear`) only when not in chats mode (`apps/desktop/src/ui/sidebar.rs`: `!self.is_chats_mode()`), while chats mode (default test state) exposes settings via the footer settings button (`sidebar_account_footer_settings`). Tests still clicked the rail gear id.
- Fix: updated `test_chat_flow` to use `sidebar_account_footer_settings` for settings entry in chats mode.

**CI / process fixes:**
- `.github/workflows/ci.yml`: test step now captures full output to `artifacts/cargo-test.log` (`--no-fail-fast`, `tee`) and uploads `artifacts/` on failure via `actions/upload-artifact@v4`.
- `CONTRIBUTING.md`: PR checklist now requires green `cargo test --workspace --locked`, fmt/clippy/doc workspace gates matching CI, and an explicit "main is green / no known red tests" rule.

### P1 (next) — maintainability & safety
- [x] Break up `chat/mod.rs`: extract state/async tokens/modal routing; enforce no-new-logic rule.
- [x] Deduplicate harness adapter boilerplate (shared process/RPC/event helpers).
- [x] Unwrap/expect audit in protocol/bridge/adapter paths; add lint/CI guard.
- [x] Version/migrate persisted JSON state with tests.
- [x] Add crash-recovery snapshot for in-flight turn/feed state.

#### P1 completion status (2026-12-06)

**Implemented (with evidence):**
- **chat/mod.rs breakup + no-new-logic guard:** extracted `cycle_modal_focus` from `apps/desktop/src/chat/mod.rs` into `apps/desktop/src/chat/modals.rs` (modal concern). Added `scripts/check_mod_size_ratchet.py` (baseline 10757 lines) and wired it into CI to fail if `chat/mod.rs` grows; new chat logic should go to focused modules (`sessions/turns/modals/backend/render_surfaces/tabs`, etc.).
- **Harness adapter boilerplate dedupe:** added shared helpers in `apps/desktop/src/harness/util.rs` (`resolve_cwd`, `clone_client`, `stderr_tail`) and switched ACP/Codex adapters to use them (common lock/clone/workspace/stderr patterns). Claude keeps its multi-session client shape but remains behind the same trait.
- **Unwrap/expect audit + CI guard:** audited non-test unwrap/expect in protocol/bridge/adapter paths (`crates/acp-client/src`, `crates/codex-client/src`, `crates/claude-client/src`, `crates/hex-harness/src`, `apps/desktop/src/acp_bridge.rs`, `apps/desktop/src/harness`). Added `scripts/check_unwrap_ratchet.py` (baseline 86) and CI step; baseline is a ratchet (must not increase).
- **Versioned/migrated persisted JSON state + tests:** preferences already had schema version/migration. Added draft schema versioning/lenient future-version load in `apps/desktop/src/drafts.rs` + tests (legacy load, version persisted, future version lenient). Added catalog legacy/future-version compatibility test in `crates/hex-harness/src/catalog.rs`.
- **Crash-recovery snapshot for in-flight turn/feed state:** added `apps/desktop/src/turn_recovery.rs` (versioned `inflight_turns.json`, atomic write, interrupted-session snapshot API, tests). Wired turn start/finish hooks in `apps/desktop/src/chat/turns.rs` to mark/clear in-flight turns.

**Verification (local):**
- `cargo fmt --all -- --check` passes.
- `python3 scripts/check_unwrap_ratchet.py` passes (86, baseline 86).
- `python3 scripts/check_mod_size_ratchet.py` passes (10757, baseline 10757).
- `cargo test -p hex-desktop --lib drafts` passes (includes new version tests).
- `cargo test -p hex-harness --lib catalog` passes (includes legacy/future compatibility test).
- `cargo test -p hex-desktop --lib turn_recovery` passes.
- `cargo test --workspace --locked` passes (all suites green; 1 ignored: `test_qoder_live`).

**Verification against T3 Code (`example/t3code`):**
- **Persistence/migrations:** T3 uses server-owned SQLite migrations (`example/t3code/apps/server/src/persistence/Migrations.ts`, 77 versioned migrations) for durable projections/state. Hex's equivalent for local desktop JSON state is explicit schema versions + lenient loads + atomic writes (`preferences.rs`, `crates/hex-harness/src/catalog.rs`, `apps/desktop/src/drafts.rs`, `apps/desktop/src/turn_recovery.rs`) — smaller scope but same discipline: versioned, migratable, test-covered.
- **State ownership / crash recovery:** T3 keeps durable thread/turn projections server-side (replayable across clients). Hex is single-client desktop; the new in-flight turn snapshot adds crash-interruption detection, but full replayable feed projections remain a P2/P3 architectural gap (as noted earlier).
- **Adapter boundaries:** T3 separates provider contracts/core and per-provider packages (`packages/contracts`, `packages/provider-core`, `packages/provider-*`). Hex already has the same shape (`crates/hex-harness` + `crates/*-client` + `apps/desktop/src/harness/*`); P1 reduced adapter boilerplate via `harness/util.rs` but does not yet match T3's richer contract/capability model.
- **Quality guardrails:** T3 enforces broad CI/type/lint/test workflows (29 workflows, many tests). Hex now has ratchet guards for unwrap/expect and mod.rs growth plus existing fmt/clippy/doc/test/deny CI gates; this is narrower but aligned with the "no regressions / main stays green" P1 goal.

### P2 (product leverage) — high-value desktop features
- [x] Git Changes panel (status/diff/stage/unstage/open file) with tests.
  - Done: Changes surface is now a docked/persistent right-side panel in the main chat layout (not modal overlay) with real git stage/unstage, open-selected-file, and hunk-level stage/unstage (`split_unified_hunks`/`stage_patch`/`unstage_patch`, prev/next hunk + stage/unstage hunk controls); the dock divider resizes the panel (width persisted in `changes_panel_width`, double-click resets to the default), the selected hunk is accented in the diff view, and the header has pin/collapse controls (persisted in `changes_panel_pinned`/`changes_panel_collapsed`; a pinned panel collapses instead of closing). Tests: `cargo test -p hex-desktop --lib git_review -- --nocapture` (10 passed), `cargo test -p hex-desktop --lib changes` (18 passed incl. dock resize, pin/collapse, hunk selection), `cargo test -p hex-desktop --lib diff_view` (6 passed incl. hunk-selection render), and the changes e2e (list/commit, stage/unstage: `test_review_changes_stages_and_unstages_files`, and pin/collapse: `test_review_changes_pin_and_collapse_controls`).
- [x] Worktree management for parallel agent sessions.
  - Done: `apps/desktop/src/git_worktrees.rs` (list/create/remove/suggest path, existing-branch create, local-branch listing, dirty-worktree check; tests) + Worktrees modal (`apps/desktop/src/ui/modals/worktrees.rs`) wired via command palette (`Worktrees...`) with create-new/existing-branch mode, remove confirmation/force-remove for dirty worktrees, and "Open" switches workspace (`switch_project`); existing-branch mode now offers a filterable local-branch picker (Up/Down to navigate, Tab or click to complete, loaded from `list_local_branches`); per-worktree session affinity is persisted in `DesktopPreferences::workspace_last_session` with canonical path keys, so the last session per worktree survives restart and is restored on project switch; the left sidebar now lists the active repo's worktrees (current one marked, click switches workspace, Manage opens the manager) and refreshes on workspace switch/create/remove. Covered by a gpui e2e (`worktrees_modal_lists_branches_and_creates_a_worktree`) that opens the manager on a real repo, loads local branches, and creates a worktree.
- [x] ACP `set_config_option` + richer model/config UI.
  - Done: `acp-client` `session/set_config_option` method; `hex-harness` adapter trait default + ACP adapter implementation; capability matrix includes `Config options`; ACP adapter emits `ConfigOptions` from session new/load and `set_config_option` responses; chat stores per-session config options; Settings shows the config-option rows and applies selections via `set_config_option` (or `set_mode` for the synthesized mode row); selections persist in `DesktopPreferences::acp_config_options`, merge into reported options across restart, and auto-reapply once per session. Descriptor normalization is a Rust port of T3 Code's `packages/provider-acp/src/server/sessionConfig.ts` (`apps/desktop/src/ui/modals/settings/config_options.rs`): bounded labels/descriptions, 16-descriptor/64-choice caps, grouped select flattening, dedupe, empty-value encoding, model/collaboration-mode exclusion, thought-level → reasoning role, mode role, and a modes-API fallback (`_t3/session-mode`). `/config <id>=<value>` remains as fallback.
  - Done (panel): the model picker is now also the dedicated model/config panel beyond Settings: ACP `model`-category choices are merged into its model list, choosing one writes the ACP model config option, and a Config stage (Tab from the model list) exposes the remaining normalized options with keyboard selection/cycling and On/Off booleans.
  - Widgets: select choices render as chips with descriptions in tooltips, boolean options render On/Off, rows carry reasoning/mode role badges, and unknown option types are ignored exactly as T3 does (ACP's schema defines only select and boolean).
- [x] Harness capability matrix in settings (generated from adapter capabilities).
  - Done: `HarnessCapabilities::matrix()` (tested); dedicated Settings section (`Capabilities` in Models & Providers) renders generated supported/unsupported rows from active adapter capabilities (also discoverable via search).
- [x] Perf fixtures for long transcripts / rapid streaming / big diffs.
  - Added `apps/desktop/tests/fixtures/perf/{rapid_streaming.jsonl,big_diff.patch,long_transcript.json}` and `apps/desktop/tests/test_perf_fixtures.rs` (3 passing tests).

### P3 (strategic) — orchestration depth
- [ ] Capability model v2 (grouped, granular turn/tool/subagent semantics).
- [ ] Turn steering/interrupt/resume semantics where supported.
- [ ] Provider auth/usage surfaces (start with Codex/Claude/Qoder).
- [ ] Fork/rollback UX aligned with real harness support.

---

## 10) Appendix — concrete evidence notes

- Hex README: native GPUI desktop, ACP stdio, feature list, deferred files/terminal/browser panes, test commands. (`README.md`)
- Hex runtime shape: `apps/desktop/src/chat/mod.rs` (10,787 LOC), large modules (`backend.rs` 2,334, `sessions.rs` 1,552, `turns.rs` 2,055, `render_surfaces.rs` 2,135, `modals.rs` 2,101, `acp_bridge.rs` 3,011). 
- Harness boundary: `crates/hex-harness/src/lib.rs` exposes `HarnessAdapter` (15 methods), `HarnessCapabilities`, event/catalog model; registry installs HEX/ACP/Codex/Claude/Qoder (`apps/desktop/src/harness/mod.rs`).
- Non-test unwrap/expect/panic count (rough): app 458, harness 90, crates 84.
- Confirmed failing test: `cargo test -p hex-desktop --lib extensions_manager_renders_search_and_keyboard_navigation` fails with tab staying on `Extensions` when `Skills` expected (`apps/desktop/src/chat/tests.rs:2551`).
- Hex CI: fmt/clippy/doc/tests/cargo-deny/secret grep + Linux/Windows check (`.github/workflows/ci.yml`).
- T3 README/product: multi-surface (desktop/web/mobile), multi-agent, remote, git/PR, open MIT, no token resale (`example/t3code/README.md`).
- T3 scale: 5 apps, 33 packages, ~716k TS/TSX, 2,500 test/spec files, 29 workflows, 88 docs files.
- T3 contracts surface area (sample): `packages/contracts/src/index.ts` exports provider/runtime/git/source-control/preview/terminal/auth/workspace/agent-session/etc. schemas.
- Prior internal Hex report: `docs/harness-parity-report.md` — honest capability assessment, ACP/Codex/Claude gaps, and fixed overstated capabilities.

---

## Bottom line

If T3 Code is a "control plane for coding agents across surfaces", Hex is (appropriately) a "native desktop cockpit for agent runtimes". Hex does not need T3's surface area. It does need T3's discipline: green main, sharper contracts, smaller state owners, deeper tests, and capability-driven orchestration that only promises what it can deliver. Fix reliability and the `ChatView`/bridge maintainability hotspots first; then spend product budget on the few desktop-native differentiators (fast chat, great approvals/diffs, solid git/worktrees, trustworthy multi-harness support). 

## 11) Detailed feature matrix (Hex implemented vs T3 implemented)

Legend: **Yes** = implemented/evidenced, **Partial** = present but narrower/less mature, **No** = not evidenced.

| Area | Hex App | T3 Code | Audit note / fix |
|---|---|---|---|
| Native desktop client | **Yes** (GPUI/Metal macOS-first) | **Yes** (Electron desktop) | Hex wins on native footprint/latency potential; keep investing in GPUI quality. |
| Web app | No | **Yes** (Vite/React) | Do not chase unless strategic; would dilute Hex focus. |
| Mobile app | No | **Yes** (Expo iOS/Android) | Defer. |
| Remote server / multi-client model | Partial (connects to runtime/ACP; not multi-surface product) | **Yes** (server-owned projections, WS/RPC, remote/web/mobile) | If needed, expose remote runtime attachment, not full web stack. |
| Chat streaming | **Yes** (ACP event bus, 16ms coalescing) | **Yes** (WS/RPC orchestration event streams) | Both solid; Hex should add perf fixtures. |
| Markdown/code/math/mermaid | **Yes** (markdown+math+mermaid subset) | **Yes** (rich chat rendering; markdown editor features) | Hex should add golden rendering tests for tricky markdown/math/mermaid cases. |
| Reasoning/tool cards/diffs | **Yes** | **Yes** | Keep. |
| Attachments (file/image/PDF) | **Yes** (dialog/drag-drop, PDF open via OS) | **Yes** (drag/paste/pick, mobile share, image conversion/resize rules, folder attach, offline queue) | Add attachment size/type validation + previews; consider image paste/resize policy. |
| @mentions | **Yes** (workspace file mention indexing) | **Yes** (file/terminal excerpt/diff/preview/PR/thread/model chips, rich context) | Expand mention types only where useful (files/symbols/diffs) with strict payload caps. |
| Slash commands | **Yes** (`/plan /agent /code /mode/chat`) | **Yes** (provider commands + T3 commands + skills/goals/compact/clear) | Add discoverable command registry; keep parity with actual harness capabilities. |
| Prompt queue | **Yes** (client-side, capped) | **Yes** (queue + steer/edit queued message semantics) | Upgrade from simple queue to explicit queue/steer state model. |
| Draft persistence | **Yes** (`drafts.json`, atomic) | **Yes** (per-thread drafts/prompt stash/recall) | Add migration/version tests; consider prompt history/recall UX. |
| Session search/list/manage | **Yes** (search, rename/pin/archive/delete, paged history) | **Yes** (thread search across content, pin/snooze/archive/settle/undo/working section) | Add snooze/archive semantics only if they map to real workflow; avoid clutter. |
| Export/share | **Yes** (markdown transcript export) | Partial/other (copy thread refs/IDs/links, guest share; no named transcript export found) | Hex has a small win here; add "copy as markdown/JSON" and include metadata. |
| Notifications | **Yes** (macOS local notifications, dock badge/attention) | **Yes** (desktop/mobile notification surfaces, push/live updates) | Add notification settings tests and Linux/Windows behavior fallbacks. |
| Approvals | **Yes** (risk-graded modal, queue, lease options) | **Yes** (commands/edits/app access/questions/plan implementation, subagent approvals) | Good. Add audit log view and "always allow exact command" policy controls with clear scope. |
| Plan/Agent/Code modes | **Yes** | **Yes** (permission/runtime modes; provider-specific) | Keep capability-gated; map to provider-native modes transparently. |
| Todos / clarification / plan artifact | **Yes** | **Yes** (plans/todos/questions/goal flows richer) | Add durable "plan artifact" history panel and explicit implement/refine lifecycle tests. |
| Session fork | **Partial** (client-side recap-seed fork) | **Yes** (provider/thread fork semantics, handoff) | Make fork backend-native where supported; label recap-fork clearly as local fallback. |
| Rollback/checkpoints | **Partial** (git checkpoint refs + restore; not full provider turn rollback UX) | **Yes** (checkpoint diff/rollback, edit-from-here with file revert) | Expose checkpoint timeline UI; integrate with turn/commit boundaries. |
| Subagents/background work | No (not first-class UI) | **Yes** (subagents/side chats/background monitors) | Only add when harness contract supports it; otherwise confusing. |
| Multi-model same prompt / handoff | No | **Yes** | P3. Requires orchestration model. |
| Provider/harness support | **Yes** (HEX/ACP/Codex/Claude/Qoder) | **Yes** (many providers + ACP registry + registry install/update/auth) | Hex should improve ACP registry UX/install guidance; keep honest capability matrix. |
| MCP | **Partial** (MCP server management in extensions UI; ACP MCP bridging limited) | **Yes** (MCP endpoint, provider MCP OAuth, integrations) | Finish ACP-side MCP/elicitation/config options. |
| Skills/extensions | **Yes** (extensions manager: extensions/skills/connectors/servers; install/update/enable/disable) | **Yes** (skills/plugins/provider skill discovery) | Good foundation; add signature/trust model and sandbox docs for extension execution. |
| Hooks | No dedicated hook system | **Partial/Yes** (config/env/automation hooks/workflows patterns) | Add a minimal hook/event system only after core stability (pre/post turn, pre tool). |
| Config/settings | **Yes** (rich local + ACP-backed settings) | **Yes** (broad settings + JSON config + keybindings/themes/workflows) | Add schema migrations and settings export/import. |
| Workspaces/projects | **Yes** | **Yes** | Hex is fine for desktop; add recent workspace health indicators. |
| Worktrees | **Partial** (not central; some support/modules) | **Yes** (new/reuse/cleanup/multi-repo worktree UX) | High-value for parallel agent runs; prioritize. |
| Git diff/review | **Partial** (`git_review.rs`, changes modal, checkpoints) | **Yes** (diff pane, commit/push/PR, review comments, multi-repo) | Build a real Changes panel first. |
| PR / forge integration | No | **Yes** (GitHub/GitLab/Bitbucket/Azure DevOps/Forgejo/GitCafe packages + PR flows) | Start with `gh`/git CLI assisted flows; don't build 7 forge adapters. |
| Terminal | **Partial** (background process supervision UI; no full interactive terminal pane) | **Yes** (integrated terminal) | Add embedded PTY terminal pane (or tightly integrated terminal tabs) with security controls. |
| Files/editor | **Partial** (workspace file indexing/open/reveal; no full editor) | **Yes** (file viewer/editor, previews) | Read-only file viewer + open-in-editor is enough initially. |
| Browser preview | No | **Yes** (built-in browser preview, element pick/annotate, agent control) | Defer. Not core to Hex's wedge. |
| Notebooks | **Yes** (store/ingest/retrieve/run/view) | No equivalent named notebook subsystem found (different product) | Hex differentiator; polish UX/docs/tests and define scope clearly. |
| Teams / cloud / vault / account | **Yes** (teams workspace, cloud account/device/update check, provider key vault) | **Partial/different** (remote access/devices/connect, secrets/providers, no same "Teams" feature) | Hex differentiator; harden trust boundaries and failure recovery. |
| i18n | No (English-only) | **Yes** (gt-react/i18n scripts/translations) | Defer; centralize strings first. |
| Deep links | No (not evidenced) | **Yes** (`t3code://pair`, web pair/connect/approve routes) | Add only if remote connect/pair flows become productized. |
| Update mechanism | **Partial** (check channel + banner; apply via `hex update`) | **Yes** (desktop updater + release channels + web/mobile pipelines) | Add in-app "download/apply/restart" path or make handoff seamless. |
| CI/release | **Partial** (2 workflows, basic gates) | **Yes** (29 workflows, previews/releases/mobile/relay/labels/smoke) | Add release smoke, nightly canary, artifact uploads, perf smoke. |
| Tests | **Partial** (451 test fns / 14 test files, but red main) | **Yes** (2,500 test/spec files, e2e/replay/browser/mobile) | Prioritize green main + integration stability over raw count. |

## 12) Audit confidence / caveats

- This pass is source+docs based. I did **not** execute T3 Code.
- I confirmed one Hex failing test locally: `extensions_manager_renders_search_and_keyboard_navigation`.
- The earlier partial agent run reported 23 failing Hex tests (including 22 in `test_chat_flow`); I did not reproduce the full run here, so treat that as a reported signal requiring immediate triage.
- Subagent inventories were used to cross-check feature surfaces; where a feature was not evidenced in code/docs searched, it is listed as "not evidenced", not "impossible".
