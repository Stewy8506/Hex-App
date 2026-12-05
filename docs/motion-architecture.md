# Motion Architecture

> A two-tier physics-based animation engine built for GPUI 0.2.2.

**Status:** Fully implemented (phases AN1–AN4). Replaces the earlier `ANIMATIONS_PLAN.md` draft.

---

## Overview

Hex Desktop implements a **two-tier motion engine** designed around GPUI 0.2.2's actual paint and scheduling APIs. The engine provides:

- **Spring-physics animations** for all interactive state transitions
- **Mandatory mid-flight interruptibility** with velocity preservation
- **Centralized reduced-motion enforcement** respecting OS and user preferences
- **Zero idle frame loops** — the engine sleeps when nothing is moving

---

## 1. GPUI 0.2.2 Constraints & Two-Tier Design

Two strict platform constraints shape the architecture:

1. **`AnimationElement` is fire-and-forget:** `AnimationState` cannot retarget mid-flight with preserved velocity. Debug builds assert `(0.0..=1.0).contains(&delta)`, so underdamped springs (which overshoot 1.0) would panic.

2. **No arbitrary `Div` transforms:** GPUI 0.2.2 exposes `TransformationMatrix` only for `Svg::with_transformation`. Spatial motion on containers uses `opacity(...)` and positional offsets (`.mt(px(...))`, `.w(px(...))`).

This yields two execution tiers:

| Tier | Engine | Use Cases |
|:---|:---|:---|
| **Tier A** | `AnimationElement` + monotonic easing | One-shot entrances (home logo, feed message reveal), deterministic ambient loops |
| **Tier B** | `MotionSystem` GPUI Global + per-window `on_next_frame` | All interactive/interruptible state: modals, sidebar, crossfades, disclosures, hover/press feedback |

---

## 2. Spring Physics

### Model

Unit mass `m = 1`, spring force `F = -k·(pos - target) - c·vel`:

$$\omega_n = \frac{2\pi}{\text{duration}}, \quad k = \omega_n^2, \quad \zeta = 1 - \text{bounce}, \quad c = (1 - \text{bounce}) \cdot \frac{4\pi}{\text{duration}}$$

### Presets

| Preset | Duration | Bounce | ζ | Character |
|:---|---:|---:|---:|:---|
| **`SMOOTH`** | 0.45s | 0.00 | 1.00 | Critically damped — zero overshoot. Used for sidebar, crossfades, disclosures. |
| **`SNAPPY`** | 0.18s | 0.00 | 1.00 | Fast critically damped. Used for modals, button feedback, approval transitions. |
| **`BOUNCY`** | 0.45s | 0.30 | 0.70 | Gentle overshoot (Tier B only). Used for update banner entrance. |

### Integrator

- **Symplectic Euler** with `dt` clamped to `1/30s` to prevent destabilization on stalled frames
- **Velocity-preserving retarget:** `Spring::retarget` updates the target while keeping current position and velocity intact
- **Velocity handoff:** `Spring::handoff(velocity)` injects release momentum for future gesture support
- **Zero idle loop:** Springs settle at `|pos - target| ≤ 1e-3` and `|vel| ≤ 1e-2`, removing the per-window `FrameDriver`

---

## 3. Module Breakdown

| Module | Purpose |
|:---|:---|
| `mod.rs` | Public re-exports for the motion system |
| `presets.rs` | `SpringPreset` definitions (`SMOOTH`, `SNAPPY`, `BOUNCY`) and analytic `spring_easing` |
| `spring.rs` | `Spring` state machine: `step`, `retarget`, `handoff`, `snap`, settle detection |
| `system.rs` | `MotionSystem` GPUI Global, `SpringKey` identity, per-window `on_next_frame` scheduler, deterministic `tick` for tests |
| `interaction.rs` | `RevealMotion` (8px rise + opacity), `ControlMotion` (1px press + 18% opacity + hover color), stable identity hashing |
| `lerp.rs` | `lerp`, `lerp_px`, wrap-aware shortest-hue `lerp_hsla` |
| `reduced.rs` | `MotionPreference`, `MotionKind`, `MotionPolicy`, `REDUCED_OPACITY_FADE` (180ms), OS probe |
| `ambient.rs` | Deterministic loops: `breathe_opacity` (5s), `pulse_opacity` (2s), `blink_visible` (1.1s), `spinner_frame` (0.9s braille) |

---

## 4. Delivered Choreography

### Phase AN1 — Foundation

| Surface | Tier | Implementation |
|:---|:---|:---|
| Motion engine core | — | `apps/desktop/src/ui/motion/*` |
| Home logo spring rise | Tier A `SMOOTH` | `apps/desktop/src/ui/home.rs` |

### Phase AN2 — Modals

| Surface | Tier | Implementation |
|:---|:---|:---|
| Modal card/scrim transitions (8 variants) | Tier B `SNAPPY` | `apps/desktop/src/chat.rs`, `apps/desktop/src/ui/modals/mod.rs` |
| `modal_press` feedback | Tier B `SNAPPY` | `apps/desktop/src/ui/modals/mod.rs` |

### Phase AN3 — Feed & Interaction

| Surface | Tier | Implementation |
|:---|:---|:---|
| Feed message entrance | Tier A `SMOOTH` | `apps/desktop/src/ui/feed.rs` |
| Approval card color transition | Tier B `SNAPPY` | `apps/desktop/src/chat.rs`, `apps/desktop/src/ui/feed.rs` |
| `<think>` disclosure + SVG caret (π/2 rotation) | Tier B `SMOOTH` | `apps/desktop/src/ui/reasoning.rs` |
| Tool card Parameters/Output folds | Tier B `SMOOTH` | `apps/desktop/src/ui/tool_card.rs` |
| Changes fold & attachment chips | Tier B `SMOOTH` | `apps/desktop/src/ui/message/`, `apps/desktop/src/chat/mod.rs` |
| Composer press & hover feedback | Tier B `SNAPPY` | `apps/desktop/src/chat.rs` |

### Phase AN4 — Layout & Transitions

| Surface | Tier | Implementation |
|:---|:---|:---|
| Sidebar collapse (width + opacity) | Tier B `SMOOTH` | `apps/desktop/src/chat.rs` |
| Session switch crossfade (two-layer) | Tier B `SMOOTH` | `apps/desktop/src/chat.rs` |
| Cloud update banner entrance/exit | Tier B `BOUNCY` | `apps/desktop/src/chat.rs` |

---

## 5. Performance & Accessibility Guardrails

- **Streaming text never animates per chunk** — only message container entrance animates; token and thought deltas splice directly into the DOM
- **Centralized reduced motion** — `MotionPolicy` snaps all `Spatial` springs instantly and limits `Opacity` fades to 180ms. `MotionPreference` in Settings → Motion & display overrides OS detection live.
- **No audio** — sound effects are excluded by design

---

## 6. Deferred: GPUI Upgrade Spike (AN-U)

AN-U evaluates a future GPUI upgrade only after a stable release newer than 0.2.2 provides the needed transform or layout primitives. Adopting Zed's moving `main` branch would introduce monorepo coupling and breaking API churn.

**Decision:** Keep 0.2.2 as the stable baseline. Revisit only if a newer stable crates.io release lands with subtree transforms or `Div` scaling support.
