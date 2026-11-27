# Security Policy

## Supported Versions

Security fixes are maintained on the active development branch (`master`) for the current pre-1.0 release series:

| Version | Supported |
| :--- | :---: |
| `0.1.x` (`master`) | Yes |

## Reporting a Vulnerability

**Please do not report security vulnerabilities in public GitHub issues or pull requests.**

- For vulnerabilities in **`Hex-App` (`hex-desktop`)** itself, report them privately via **GitHub Security Advisories** on [`Stewy8506/Hex-App`](https://github.com/Stewy8506/Hex-App/security/advisories/new).
- For vulnerabilities in the **agent runtime, R0–R4 tool gateway, CoW sandbox, credential vault, or `hex-protocol` wire contract**, report them privately on [`Stewy8506/Hex-Agent`](https://github.com/Stewy8506/Hex-Agent/security/advisories/new).

### What to Include

- Affected module or surface (`acp_bridge.rs`, `ui/markdown.rs`, `ui/modals/approval.rs`, `ui/modals/settings.rs`, `ui/modals/account.rs`, `preferences.rs`, etc.)
- Commit SHA or build version (`cargo pkgid` / About dialog) and OS/architecture
- Minimal reproduction steps or proof-of-concept payload
- Expected vs. actual security boundary behavior and potential impact

### Response Targets

- **Initial acknowledgement:** Within 48 hours
- **Triage & severity assessment:** Within 5 business days
- **Fix & coordinated disclosure:** Target 14–30 days depending on severity

---

## Desktop Security Boundaries

`hex-desktop` is a thin native UI cockpit over the Agent Client Protocol (ACP) and enforces the following client-side boundaries:

- **Trusted Child-Process Transport (`src/acp_bridge.rs`):** Startup (`AcpBridge::connect_auto`) spawns the local Python ACP engine (`harness_core.client.cli acp`) directly over stdio. Ambient Unix domain sockets are never auto-discovered or adopted, preventing local socket impersonation (`connect_socket` exists only as an explicit programmatic API).
- **Explicit Tool Approval Gates (`src/ui/modals/approval.rs`, `src/ui/shell.rs`):** Privileged `R3`/`R4` approval prompts queue ahead of secondary modals in `AppShell::modal_queue` so they cannot be shadowed or silently dismissed, display exact tool parameters/commands, and bind optional 15-minute leases (`leaseTtlSeconds: 900`) strictly when explicitly selected with `Session` scope.
- **Link Sanitization (`src/ui/markdown.rs`):** Markdown inline links only become clickable after validating an `http://` or `https://` scheme; `javascript:`, `file:`, and custom URI schemes are rejected from opening via OS handlers.
- **Write-Only Provider Secrets (`src/ui/modals/settings.rs`):** Provider API keys edited under `Settings -> Providers` are transmitted directly to the runtime via `providers/credential/set` and cleared from modal drafts upon save; secrets are never written to `preferences.json`.
- **Local Preference Storage (`src/preferences.rs`):** `preferences.json` stores only non-secret UI preferences (theme, density, motion policy, sidebar state, keybindings, badge/banner toggles) via atomic temp-file writes.
- **Device Revocation & Cloud Lifecycle (`src/ui/modals/account.rs`):** Supports listing and revoking enrolled cloud devices (`cloud/devices/revoke`) with confirmation dialogs and live `cloud/event` updates.

Out of scope: attacks requiring an already-compromised local user session or root/administrator privileges on the host, and third-party LLM provider outages.
