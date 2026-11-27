# Motion Architecture (`src/ui/motion/`)

> **Status:** Implemented (`AN1`–`AN4` complete across `src/ui/motion/`, `src/chat.rs`, `src/ui/modals/`, `src/ui/feed.rs`, `src/ui/home.rs`, `src/ui/message.rs`, `src/ui/reasoning.rs`, and `src/ui/tool_card.rs`). Replaces the earlier `ANIMATIONS_PLAN.md` draft. `AN-U` (GPUI upgrade spike) remains deferred and off the critical path.

`hex-desktop` implements a two-tier physics-based motion engine designed around GPUI `0.2.2`'s actual paint and scheduling APIs: springs for interactive state, mandatory mid-flight interruptibility with velocity preservation, opacity + positional offset choreography, and centralized reduced-motion enforcement.

---

## 1. GPUI `0.2.2` Ground Truth & Two-Tier Architecture

Inspection of `gpui` `0.2.2` establishes two strict platform constraints:

1. **`AnimationElement` (`with_animation`) is fire-and-forget and monotonic-only:** `AnimationState` cannot retarget mid-flight with preserved velocity, and debug builds assert `(0.0..=1.0).contains(&delta)`. Underdamped springs (`bounce > 0`) overshoot `1.0` and would panic in debug builds inside `AnimationElement`.
2. **No arbitrary `Div` affine transforms:** `gpui` `0.2.2` exposes `TransformationMatrix` only for `Svg::with_transformation` (`paint_svg`) and not for arbitrary `Div` subtrees. Spatial motion on containers is therefore expressed via `opacity(...)` and positional offsets (`.mt(px(...))`, `.w(px(...))`), while SVG carets use genuine `Transformation::rotate(...)`.

This yields **two execution tiers**:

*   **Tier A (`AnimationElement` + monotonic easing / ambient curves):** Used for one-shot entrances (`home::render_logo`, `MessageFeed` new-row reveal) and deterministic ambient loops (`breathe_opacity`, `pulse_opacity`, `blink_visible`, `spinner_frame`).
*   **Tier B (`MotionSystem` GPUI `Global` + per-window `Window::on_next_frame` simulator):** The default for all interactive and interruptible state (modals, sidebar collapse, session crossfades, update banner, disclosures, attachment chips, press/hover controls, and approval state crossfades).

---

## 2. Spring Physics & Standardized Presets

Physics model (`src/ui/motion/spring.rs`, `src/ui/motion/presets.rs`): unit mass `m = 1`, `F = -k·(pos - target) - c·vel`:

```text
ωₙ = 2π / duration
k  = ωₙ²
ζ  = 1 - bounce
c  = (1 - bounce) · (4π / duration)
```

| Preset | `duration` | `bounce` | `ζ` | Intended Surfaces |
| :--- | ---: | ---: | ---: | :--- |
| `SMOOTH` | `0.45s` | `0.00` | `1.00` | Critically damped (zero overshoot): home logo rise, sidebar width/opacity, session crossfades, disclosure/tool/chip/changes reveals |
| `SNAPPY` | `0.18s` | `0.00` | `1.00` | Fast critically damped response: modal card/scrim transitions, button press/hover feedback, approval card color crossfade |
| `BOUNCY` | `0.45s` | `0.30` | `0.70` | Gentle overshoot (`Tier B` only): signed update banner entrance |

### Integrator & Interruptibility Contract (`src/ui/motion/spring.rs`)
*   **Symplectic Euler integration** with `dt` clamped to `1.0 / 30.0` seconds so stalled frames cannot destabilize springs.
*   **Velocity-preserving retargeting:** Calling `Spring::retarget` updates `target` and `preset` while keeping current `pos` and `vel` intact.
*   **Velocity handoff:** `Spring::handoff(velocity)` injects release momentum for future gesture integrations.
*   **Zero idle frame loop:** `MotionSystem` settles springs when `|pos - target| <= 1e-3` (`SETTLE_POSITION_EPSILON`) and `|vel| <= 1e-2` (`SETTLE_VELOCITY_EPSILON`), removing the per-window `FrameDriver` as soon as all springs in that window settle.

---

## 3. Module Breakdown (`src/ui/motion/`)

| File | Purpose |
| :--- | :--- |
| `mod.rs` | Public re-exports for presets, integrator, `MotionSystem`, interpolation, reduced-motion policy, interaction helpers, and ambient curves. |
| `presets.rs` | `SpringPreset`, `SMOOTH`, `SNAPPY`, `BOUNCY`, and analytic `spring_easing` step response. |
| `spring.rs` | `Spring` state, symplectic Euler `step`, `retarget`, `handoff`, `snap`, and settle epsilons. |
| `system.rs` | `SpringKey` (`(EntityId, &'static str, slot)`), `MotionSystem` GPUI `Global`, per-window `on_next_frame` scheduler, and synthetic `tick` driver for deterministic tests. |
| `interaction.rs` | `RevealMotion` / `RevealValues` (`8px` rise + opacity), `ControlMotion` / `ControlValues` (`1px` press offset + `18%` opacity compression + hover color), `press_feedback`, `hover_feedback`, and stable identity hashing (`slot`). |
| `lerp.rs` | `lerp`, `lerp_px`, and wrap-aware shortest-hue `lerp_hsla`. |
| `reduced.rs` | `MotionPreference` (`System`, `Reduced`, `Full`), `MotionKind` (`Spatial`, `Opacity`), `MotionPolicy`, `REDUCED_OPACITY_FADE` (`180ms`), and OS probe `reduced_motion()` (`NSWorkspace` on macOS, `SPI_GETCLIENTAREAANIMATION` on Windows). |
| `ambient.rs` | Deterministic mockup loops (`breathe_opacity` 5s, `pulse_opacity` 2s, `blink_visible` 1.1s, `spinner_frame` 0.9s braille, `cubic_bezier`, legacy `rise_progress`). |

---

## 4. Delivered Choreography (`AN1`–`AN4`)

| Phase | Surface | Tier / Preset | Implementation Anchor |
|---|---|---|---|
| **AN1** | Motion engine + Home logo rise | Tier A `SMOOTH` `spring_easing` | `src/ui/motion/*`, `src/ui/home.rs` |
| **AN2** | Modals & scrim (`ActiveModal`, 8 active variants) + `modal_press` | Tier B `SNAPPY` | `src/chat.rs` (`render_modal_layer`), `src/ui/modals/mod.rs` |
| **AN3** | Feed message entrance | Tier A `SMOOTH` | `src/ui/feed.rs` |
| **AN3** | Approval card state color transition (`lerp_hsla`) | Tier B `SNAPPY` | `src/chat.rs`, `src/ui/feed.rs` |
| **AN3** | `ThinkingDisclosure` body + SVG caret rotation (`π/2`) | Tier B `SMOOTH` (`RevealMotion`) | `src/ui/reasoning.rs`, `src/chat.rs` |
| **AN3** | `ToolCallCard` `Parameters`/`Output` folds, `"Changes"` fold, attachment chips | Tier B `SMOOTH` (`RevealMotion`) | `src/ui/tool_card.rs`, `src/ui/message.rs`, `src/chat.rs` |
| **AN3** | Composer attach / model / send press & hover feedback | Tier B `SNAPPY` (`ControlMotion`) | `src/chat.rs`, `src/ui/motion/interaction.rs` |
| **AN4** | Sidebar collapse width (`296px`/`260px` → `0`) + content opacity | Tier B `SMOOTH` | `src/chat.rs` |
| **AN4** | Two-layer session switch crossfade | Tier B `SMOOTH` (`RevealMotion`) | `src/chat.rs` |
| **AN4** | Signed cloud update banner entrance/exit | Tier B `BOUNCY` | `src/chat.rs` (`render_update_banner`) |

### Performance & Accessibility Guardrails
- **Streaming text never animates per chunk:** Only message container entrance animates; token/thought deltas splice directly.
- **Centralized reduced motion:** `MotionPolicy` snaps all `MotionKind::Spatial` springs (including sidebar width and card translation) and limits `MotionKind::Opacity` fades to `180ms` critically damped curves; `MotionPreference` (`System`/`Reduced`/`Full`) in `Settings -> Motion & display` overrides the OS probe live.
- **No audio:** Sound effects are excluded by design.

---

## 5. Deferred `gpui` Upgrade Spike (`AN-U`)

`gpui` `0.2.2` remains the latest published crates.io release (`0.2.0`, `0.2.1`, `0.2.2`). Adopting Zed `git main` for `Interpolate` or `Div` transforms would introduce monorepo path-crate coupling and breaking API churn across `ChatView`, modals, and platform backends.

**Decision:** Keep `0.2.2` as the stable baseline. Revisit `AN-U` in an isolated worktree only if a stable `gpui > 0.2.2` release lands on crates.io with subtree transforms or if true `Div` scaling becomes a hard product requirement.
