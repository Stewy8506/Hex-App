# Hex Desktop Documentation

Technical documentation for the native GPUI client and its integration with the HEX Agent runtime.

## Guides

| Guide | Audience | Contents |
| :--- | :--- | :--- |
| [Architecture](architecture.md) | Engineers and contributors | Repository boundary, runtime topology, module map, threading, assets, platform support |
| [Configuration](configuration.md) | Users and operators | Preferences, settings sections, themes, shortcuts, motion, environment variables |
| [ACP Integration](acp-integration.md) | Protocol and runtime developers | Process discovery, typed events, outbound RPCs, reconnect and canonical recovery |
| [Multi-Harness Plan](multi-harness-plan.md) | Engineers and contributors | Proposal: adapter boundary, capability-gated UI, and phased rollout for Claude Code, Codex, and generic ACP agents |
| [Motion Architecture](motion-architecture.md) | UI engineers | Spring model, presets, scheduler, interaction helpers, reduced motion, delivered choreography |
| [Teams Architecture](teams-architecture.md) | Systems and UI architects | Delivered desktop/Harness/backend Teams flow, queue, approvals, replication, transports, and provider-key vault |
| [Extensions](../../Harness/docs/guides/EXTENSIONS.md) | Users, runtime developers, and UI contributors | Bundle format, trust lifecycle, keychain secrets, ACP/CLI operations, and native manager behavior |
| [Testing and Verification](testing.md) | Contributors and CI maintainers | Headless GPUI tests, CI workflow, manual native-QA requirements |

## Policies and Standards

| Document | Contents |
| :--- | :--- |
| [Contributing](../CONTRIBUTING.md) | Setup, conventions, commit format, PR checklist |
| [Security](../SECURITY.md) | ACP, credential, local-storage, Teams, and vault boundaries |
| [Accessibility](../ACCESSIBILITY.md) | Keyboard workflows, reduced motion, contrast, known limitations |
| [Code of Conduct](../CODE_OF_CONDUCT.md) | Contributor Covenant v2.1 |
| [License](../LICENSE) | Apache License 2.0 |

## Runtime Boundary

Hex Desktop is a thin native cockpit. Intelligence, tool execution, persistence, cloud clients, personal sync, Teams coordination, replication, and provider-key storage belong to the Python runtime or its peer devices—not to the renderer.

```text
Hex Desktop (Rust / GPUI)          HEX Agent (Python)
 ChatView                           harness_core
 ├── AppShell                       ├── Models and tools
 ├── MotionSystem                   ├── Sessions and storage
 ├── DesktopPreferences             ├── Cloud and personal sync
 └── AcpBridge ◄── ACP/stdio ──►    ├── Teams runtime and replication
                                    └── Provider-key vault
```

The shared Rust wire contract and engine-level documentation live in the sibling [HEX Agent repository](https://github.com/Stewy8506/Hex-Agent).
