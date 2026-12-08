# App UX audit — sidebar, titlebar, Home, composer, feed, palette

**Date:** 2026-12-08
**Scope:** Everything outside Settings and the workbench (right pane), which
had their own passes. Code-level review of `chat/` and `ui/`; the app targets
macOS and was not run for screenshots in this pass.

Legend: **Fixed** = changed in this pass. **Open** = found, not changed.

## Fixed

### Text size setting ignored by the composer and chrome
The Text size preference scales text through `theme.font()`, and a style
ratchet blocks `text_size(px(..))` — but only under `src/ui/`. Everything in
`src/chat/` was exempt, so the composer input (16 px), attachment chips, queued
prompts, mode and model pills, tab labels, Home dock pills, the Continue header
and "Jump to latest" stayed at fixed sizes. 33 call sites now scale, the
composer's line height scales with them, and the ratchet covers `src/chat/`.

### Shortcut hints were Mac-only and ignored rebinds
Tooltips and the palette hardcoded `⌘B`, `⌘N`, `⌘,`, `⇧⌘B`, … Windows and Linux
users saw the wrong modifier, and a rebound shortcut still showed the default.
New helpers in `shortcuts.rs` (`hint`, `with_hint`, `with_fixed_hint`) format
the live binding for the current platform. They're used in the titlebar, the
tab strip, the palette and the sidebar's New chat row.

### No keyboard Back/Forward
The titlebar has Back/Forward buttons but no keys. Added `⌘[` / `⌘]`
(`ctrl-[` / `ctrl-]` elsewhere), listed in the shortcuts sheet and shown in
the button tooltips. The sheet also lists the workbench toggle, which was
missing.

### Command palette
- **Ranking.** Results were in declaration order, so Enter picked the first
  item that merely contained the query. Now each group is ranked by match
  quality (exact > prefix > word prefix > substring > subtitle > fuzzy), and
  groups follow their best match.
- **Missing commands.** New Tab, Reopen Closed Tab, Find in Conversation,
  Toggle Context Sidebar, Toggle Workbench and Keyboard Shortcuts all had
  shortcuts but no palette entry.
- **"Clear History" removed.** It blanked the on-screen feed without touching
  the saved transcript, which then came back on reload. It looked destructive
  and did nothing durable.
- **Icons.** Modes, Extensions and Switch Model all used the generic
  settings or search icon. Each now has its own.
- **Session rows** said "Session • HEX Agent" for every chat. They now show
  project · last active.

### Attachment chips deleted on click
Clicking anywhere on an attachment chip removed the file. Now only the ✕
removes it (with a hover state and a "Remove attachment" tooltip), and
hovering the chip shows the full path.

### Titlebar
- The Chat-mode button ignored clicks in a session or during a turn, but its
  tooltip still said "click to switch back". It now looks disabled and the
  tooltip says why.
- Disabled Back/Forward were dimmed twice (dim color + 40% opacity) and almost
  invisible. Now one consistent 45% dim.

### Composer
- The mode pill ignored clicks during a turn. It now dims and its tooltip
  says the mode is locked while the agent works.
- The send button tooltip includes its keys: "Send message (↵)",
  "Stop turn (Esc)".

### Sidebar
- The New chat row shows its shortcut on hover.
- The bell tooltip gives the count ("2 approvals waiting — review") instead of
  "Pending approvals & notifications".
- The row "⋯" button gets a hover target and a "Chat actions" tooltip.
- Archived rows explain that clicking opens unarchive/delete. They looked like
  chats you could open.

### Home error banner
"Not connected…" and "Could not create session…" were dim grey text in a
neutral box, with no way to act on them or clear them. The banner now has an
amber warning treatment, readable text, a **Retry** button when the runtime is
disconnected (it restarts supervision) and a dismiss ✕.

### Approval risk badges
Badges showed raw codes (`R3`). They now read "High risk · R3" (R0–R1 Low,
R2 Medium, R3 High, R4 Critical), in both the feed card and the approval
modal.

## Open (recommended next)

1. **In-feed approval cards can't be acted on.** A pending card says "Needs
   your decision", but the controls live only in the modal. Once the modal is
   dismissed, the only way back is the bell. Add a **Review** button on
   pending cards that reopens that approval.
2. **Home "Continue" rows can't be reached by keyboard** and don't show the
   full title on hover when truncated. The expanded list is unbounded too: with
   hundreds of chats, Home becomes a long scroll. Cap it at about 10 and add
   "Search all chats".
3. **Sidebar rows give no tooltip for truncated titles.** Pinned chats are
   marked only by a medium font weight, which is easy to miss; a small pin
   glyph would read better.
4. **Remaining hardcoded `⌘` glyphs** in workbench tooltips (`Reset zoom
   (⌘0)`, `Find in page (⌘F)`, `⇧⌘G`). They're Mac-only today, but should
   switch to `with_fixed_hint` when the workbench browser ships on other
   platforms.
5. **Approval summaries render in the sans font.** Shell commands would scan
   better in the mono face, matching tool cards.
