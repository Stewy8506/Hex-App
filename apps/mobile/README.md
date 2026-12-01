# HEX Mobile

Reserved for the HEX mobile app (iOS/Android). Not yet implemented.

The mobile surface will connect to a HEX host (desktop or standalone server) to
monitor and drive agent sessions remotely, following the multi-surface model
pioneered by T3 Code (`example/t3code`, gitignored reference checkout).

Shared session/harness contracts should live in a shared crate (planned
`crates/hex-client-runtime`) rather than being duplicated from `apps/desktop`.