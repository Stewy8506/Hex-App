# `Hex-App` Documentation

Technical documentation, configuration guides, architectural specifications, and verification references for **`hex-desktop`** (`Hex-App`).

---

## Documentation Index

| Document | Audience | Contents |
| :--- | :--- | :--- |
| [README.md](../README.md) | All users & contributors | Project overview, sibling `Harness` setup, quick start, feature matrix, shortcuts, and build/test commands |
| [Architecture](architecture.md) | Engineers & contributors | System data flow, module map across `src/`, GPUI rendering & state architecture, sibling `Harness` boundary, and asset pipeline |
| [Configuration & Preferences](configuration.md) | Users & operators | `preferences.json` paths/schema, 14 `Settings` sections (39 descriptors), themes, density, motion policy, shortcut remapping, and env vars |
| [ACP Integration](acp-integration.md) | Runtime & protocol devs | Trusted child spawn, Python discovery order, inbound `AcpEvent` coalescing, outbound JSON-RPC methods, reconnect recovery, and unwired/hidden surfaces |
| [Motion Architecture](motion-architecture.md) | UI & graphics devs | Implemented two-tier GPUI `0.2.2` spring + ambient motion engine (`src/ui/motion/`), presets, reduced-motion handling, `AN1`–`AN4` delivery, and `AN-U` assessment |
| [HEX Teams Architecture](teams-architecture.md) | Systems & UI architects | **Proposed (unimplemented)** multi-agent collaborative coding spec: cross-repo `jj` + Iroh QUIC + Graphify design and planned `hex-desktop` UI surface |
| [Testing & Verification](testing.md) | Contributors & CI maintainers | Unit and GPUI integration suites (302 tests), headless test platform, asset/contrast checks, Rustdoc, Clippy, and GitHub Actions CI |

---

## Repository Policies & Standards

- [LICENSE](../LICENSE) — Apache License 2.0
- [CONTRIBUTING.md](../CONTRIBUTING.md) — Development setup, conventions, and PR checklist
- [SECURITY.md](../SECURITY.md) — Vulnerability disclosure and desktop security boundaries
- [ACCESSIBILITY.md](../ACCESSIBILITY.md) — Keyboard workflows, reduced-motion support, contrast testing, and GPUI limitations
- [CODE_OF_CONDUCT.md](../CODE_OF_CONDUCT.md) — Contributor Covenant v2.1

---

## Related Repository

The Python agent engine, `hex-protocol` crate, `hex-tui`, and engine-level documentation reside in the sibling [`Stewy8506/Hex-Agent`](https://github.com/Stewy8506/Hex-Agent) (`Harness`) repository.
