# Accessibility Statement

**`Hex-App` (`hex-desktop`)** aims to provide a keyboard-accessible, low-visual-fatigue native cockpit for HEX Agent while remaining transparent about current GPUI platform constraints.

---

## Implemented Accessibility Features

### Reduced Motion & Visual Comfort
- **OS Reduced-Motion Detection (`src/ui/motion/reduced.rs`):** Automatically queries macOS `NSWorkspace.sharedWorkspace().accessibilityDisplayShouldReduceMotion()` (via `objc2-app-kit`) and Windows `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION)` (via `user32`).
- **In-App Motion Override (`Settings -> Motion & display`):** Users can override OS detection via `MotionPreference` (`System`, `Reduced`, or `Full`), persisted in `preferences.json` (`src/preferences.rs`, migrating legacy boolean `reduce_motion` settings).
- **Predictable Reduced Policy (`MotionPolicy`):** When reduced motion is active, spatial spring translations and sidebar width animations snap immediately (`MotionKind::Spatial`), opacity transitions shorten to a flat `180ms` monotonic fade (`REDUCED_OPACITY_FADE`), and ambient breathing/pulsing/blinking loops are disabled.
- **No Audio:** `hex-desktop` never emits alert sounds or audio cues (`Settings -> Notifications`).

### Contrast, Typography & Density
- **Verified Contrast Ratios (`src/theme.rs`, `tests/test_theme_and_window.rs`):** `HermesTheme` (`Hermes`, `Midnight`, and `Mono` presets) ships explicit luminance and WCAG contrast assertions in automated tests.
- **Color-Independent Status Cues (`src/ui/tool_card.rs`, `src/ui/diff_view.rs`, `src/ui/feed.rs`):** Tool statuses, diffs (`+` / `−` prefixes), and approval states (`Needs you` / `Approved` / `Denied`) pair color tints with explicit SVG icons and textual labels.
- **Density Scaling (`InterfaceDensity`):** `Comfortable` (`1.0x`) and `Compact` (`0.82x`) adjust spacing tokens via `HermesTheme::space` without shrinking font sizes.

### Keyboard-First Navigation & Remapping
- **Full Keyboard Flows:** Command Palette (`⌘K`), Settings (`⌘,`), New Chat (`⌘N`), Toggle Sidebar (`⌘B`), Model Picker, Session Search/Actions, and Tool Approval (`y`/`1` Once, `a`/`2` Session, `n`/`3` Deny, `l` 15m lease, `Enter` confirm, `Esc` deny/close) operate without a pointer.
- **Customizable Shortcuts (`Settings -> Keyboard`):** All `ShortcutId` actions (`src/shortcuts.rs`) can be rebound or cleared, with automatic conflict detection protecting native text-editing and OS shortcuts.

---

## Known Limitations

- **Screen Reader & Accessibility Tree Coverage:** `hex-desktop` renders via GPUI `0.2.2` (Metal on macOS) and does not yet expose a complete native macOS VoiceOver (`NSAccessibility`) or Windows UI Automation tree across custom feed items, composer text runs, and modals. Users who rely on screen readers or braille displays should use the `hex` CLI or `hex-tui` in [`Stewy8506/Hex-Agent`](https://github.com/Stewy8506/Hex-Agent).
- **Fixed Font Sizes:** `MockupTypeScale` (`src/theme.rs`) currently uses fixed pixel typography tokens rather than following OS Dynamic Type / text-scaling settings.
- **Non-macOS Platform Testing:** Linux and Windows builds do not currently run in CI (`.github/workflows/ci.yml` targets `macos-latest`), so Windows `SPI_GETCLIENTAREAANIMATION` probing relies on code inspection rather than CI execution.

---

## Reporting Accessibility Barriers

If you hit an accessibility barrier in `hex-desktop`, please open an issue on [`Stewy8506/Hex-App`](https://github.com/Stewy8506/Hex-App/issues) with the `accessibility` label and include:

1. Your operating system and assistive technology (e.g., VoiceOver, keyboard-only, Reduced Motion, high contrast)
2. The screen or modal involved (`Home`, `Feed`, `Composer`, `Settings`, `Tool Approval`, etc.)
3. What you were trying to accomplish and what blocked you
