# Accessibility

Hex Desktop is a native GPUI cockpit for HEX Agent. This document covers the accessibility behavior that ships today and the platform-level limitations that still require per-OS validation.

---

## Keyboard operation

Primary surfaces are keyboard-driven. Composer bindings match `src/chat.rs`:

| Surface | Keys |
|:---|:---|
| **Composer submit** | `Enter` (or `⌘Enter` as an alternate) |
| **Composer newline** | `Shift+Enter` |
| **Command palette** | `⌘K` to open, type to filter, arrows to navigate, `Enter` to select |
| **Settings** | `⌘,` to open, Tab and arrow keys to move through the descriptor list |
| **New chat** | `⌘N` |
| **Sidebar toggle** | `⌘B` |
| **Tool approval** | `y` / `1` Approve once, `a` / `2` Approve scope, `n` / `3` Deny, `l` toggle lease |
| **Model picker** | Arrow / Tab to move, `Enter` to select |
| **Session list** | Search, rename, pin, archive, delete are reachable from the palette and the row actions |

`ShortcutId` actions are rebindable in Settings → Keyboard, with conflict detection that protects native text-editing and OS-reserved combinations.

Teams surfaces render dense, dynamically updated peer and task tables. Focus order and cell-level activation on those tables have not been validated surface-by-surface and are treated as an open QA item.

## Motion and reduced motion

Motion preference is `System` / `Reduced` / `Full` (persisted in `preferences.json`). The desktop process reads the OS signal on macOS via `NSWorkspace.accessibilityDisplayShouldReduceMotion` and on Windows via `SPI_GETCLIENTAREAANIMATION`; a matching `Full` or `Reduced` selection overrides the OS value.

When Reduced is active:

- Spatial springs snap to their target instead of travelling.
- Ambient loops (background drift, breathing indicators) are disabled.
- Opacity fades are capped so state changes remain readable without motion.

Concrete timing constants live in [`docs/motion-architecture.md`](file:///Users/anv./Development/Hex-App/docs/motion-architecture.md).

## Contrast and typography

The shipped dark palette is designed so that tool status, diffs, and approvals always pair color with an icon and a text label — no state is conveyed by hue alone. Comfortable (1.0×) and Compact (0.82×) density scale spacing without shrinking the type scale.

Typography is driven by `MockupTypeScale`, which uses fixed pixel tokens rather than OS Dynamic Type or Windows text scaling. A formal contrast audit for alternate themes and every hover/focus/disabled combination has not been recorded.

## Screen readers and platform a11y

Hex Desktop renders through GPUI 0.2.2 (Metal on macOS, DirectWrite/DComp on Windows). GPUI does not yet publish a complete `NSAccessibility` or UI Automation tree for custom-drawn content, so VoiceOver and Windows Narrator coverage across feed items, composer text runs, modal dialogs, and Teams tables is uneven and must be validated per-OS by an assistive-technology user. There is no dedicated screen-reader label catalog in the codebase today.

Users who rely on a screen reader or braille display should use the `hex` CLI or `hex-tui` terminal interface in [Stewy8506/Hex-Agent](https://github.com/Stewy8506/Hex-Agent), which inherits the platform's terminal accessibility.

## Security boundary

Accessibility surfaces — labels, live regions, focus descriptions, shortcut help — may expose local navigation and status metadata only. They must never render provider API keys, vault plaintext, refresh tokens, or approval payloads. Provider keys live in the OS keychain and in the E2EE vault; see [`SECURITY.md`](file:///Users/anv./Development/Hex-App/SECURITY.md) for the full boundary.

## Testing and reporting

Automated Rust tests cover the reducer, spring, and layout logic. They do not prove native rendering, focus order, or screen-reader announcements. Manual native QA across macOS and Windows is user-run and remains the authoritative check.

To report an accessibility barrier, open an issue on [Stewy8506/Hex-App](https://github.com/Stewy8506/Hex-App/issues) with the `accessibility` label and include:

1. **Setup** — OS version, assistive technology (VoiceOver, Narrator, keyboard-only, Reduced Motion, high contrast, etc.).
2. **Where** — Screen or modal (Home, Feed, Composer, Settings, Tool Approval, Teams, etc.).
3. **What you tried** — The action you were attempting and what blocked you.
