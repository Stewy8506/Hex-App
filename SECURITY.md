# Security Policy

## Supported Versions

| Version | Supported |
| :--- | :---: |
| `0.1.x` (`master`) | Yes |

## Reporting a Vulnerability

Do not report security vulnerabilities in public GitHub issues or pull requests.

| Component | Report To |
| :--- | :--- |
| Hex Desktop | [GitHub Security Advisory](https://github.com/Stewy8506/Hex-App/security/advisories/new) |
| Agent runtime, tool gateway, credentials, Teams, or `hex-protocol` | [HEX Agent Security Advisory](https://github.com/Stewy8506/Hex-Agent/security/advisories/new) |

Include the affected module, commit SHA or package version, OS and architecture, minimal reproduction, and expected versus actual boundary behavior. Do not include live credentials or user content.

Target response times are 48 hours for acknowledgement, 5 business days for triage, and 14–30 days for a fix and coordinated disclosure, depending on severity.

## Security Boundaries

Hex Desktop is a native UI client. The Python runtime owns agent execution and persistence; enrolled peer devices own encrypted Teams transfers; the backend owns account, membership, role, and session authorization.

### Trusted Local ACP Child Process

`AcpBridge::connect_auto()` starts the local Python ACP engine directly over stdio. It never probes or adopts ambient Unix sockets. `connect_socket()` is available only for explicit programmatic use and is unsupported on Windows.

Repository and interpreter discovery prefer explicit environment overrides and validated local checkouts. The desktop does not attach to an unverified network ACP service.

### Tool Approvals

Privileged `R3`/`R4` requests:

- queue ahead of secondary modals and cannot be silently shadowed;
- display exact tool parameters and commands;
- return decisions through `session/approvalDecision`;
- send an optional integer lease TTL only for an allow-again decision;
- rely on runtime validation and exact-invocation, task/session-bound lease grants.

The desktop's 15-minute toggle sends `leaseTtlSeconds=900`. It does not create a blanket permission for future invocations. Remote Team approvals use a separate signed RBAC protocol.

### Write-Only Provider Credentials

Provider secrets entered in Settings are sent to the local runtime through `providers/credentials/set`. They are cleared from modal drafts after submission and are never written to `preferences.json`.

ACP credential and vault responses contain provider identity, storage state, and transfer metadata—not key values. Provider-key values must not appear in HTML, browser surfaces, logs, analytics, URLs, support bundles, proof bundles, replication payloads, memory files, skill bundles, or backend databases.

### Provider-Key Vault

The runtime stores provider-key values only in the OS keychain under `hex.provider-keyvault`. Vault push/pull operations transfer keys directly between authenticated enrolled peers over E2EE, addressed by backend device records and peer signing public keys.

The desktop displays vault status and transfer results but does not persist plaintext keys. Public signing keys are routing metadata, not provider credentials.

### Teams Trust and Authorization

Team wire roles are `owner`, `admin`, `developer`, and `observer`.

- `observer` cannot authorize remote tool approvals.
- Signed exact-invocation approval requests expire after 300 seconds and decisions are one-time.
- The backend remains authoritative for team membership, role changes, project-session access, and manual handoff.
- Desktop eligibility indicators are advisory; they cannot grant authority.
- Explicit backend handoff requires `owner` or `admin`. `developer` may participate in automatic failover election but cannot request manual handoff.
- Advisory scope claims reduce overlapping work but are not represented as an AST file-lock system.
- Turn replication verifies signed commit metadata and copy-on-write delta hashes before applying state. Epoch and turn sequence values fence stale writers.

Teams are peer-executed and Coordinator-sequenced. It is not accurate to treat all execution as centralized on one Primary Host.

### Team Transport

Implemented peer transports include `aioquic` QUIC, `aiortc` WebRTC DataChannels, an encrypted ticket-paired relay, and secure WebSocket/WSS peer transport. Team connection selection is `auto`, `webrtc`, or `relay`.

There is no Iroh dependency, Iroh Node ID, QNT, or custom UI-feed ALPN protocol. Jujutsu is optional conflict-reporting support in an existing colocated workspace; it is not required for replication.

### Personal Sync and Data Minimization

Personal `SyncEngine` advertises `ledger` and `cognition`. The `workspace` stream is reserved but not active. Workspace deltas replicate through verified Team turns rather than personal sync.

Provider-key values are excluded from sync, replication, telemetry, proof artifacts, and support archives.

### Link Sanitization

Markdown links are clickable only after validating `http://` or `https://`. `javascript:`, `file:`, and custom URI schemes are rejected.

### Local Preference Storage

`preferences.json` contains non-secret UI state: theme, density, motion, sidebar, keybindings, badges, selected Teams identifiers, and workspace navigation metadata. Writes use an atomic temporary-file rename. The file does not contain provider keys, cloud passwords, or vault plaintext.

### Device Revocation

Cloud account controls list enrolled devices and support confirmed revocation. Runtime `cloud/event` notifications refresh local state. Revocation removes backend authorization for the device; it does not imply deletion of data already present on that device.

## Verification and Limitations

Automated tests cover protocol parsing, approval payloads, preference persistence, Teams state handling, assets, and UI state transitions. They do not prove native rendering security, keychain behavior on every platform, or live peer transport behavior.

Windows and Linux currently lack CI jobs. Native keychain prompts, relay behavior, screen-reader exposure, and visual isolation require platform-specific manual verification.

## Out of Scope

- Attacks requiring an already-compromised local user session or root/administrator privileges.
- Third-party model-provider outages or vulnerabilities.
- Physical access to an unlocked device where the OS keychain permits access.
