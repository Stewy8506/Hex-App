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

## Fix plan for open items — implemented (see status per item)

Sizes: S under 1 hour, M half a day. Ordered by priority.

### 1. Review button on pending approval cards — M, high
- **Status:** Done: pending feed cards get a Review button that brings that approval to the front.
- **Problem:** `ApprovalCard` in the feed (`ui/feed.rs`, `render_card`) says
  "Needs your decision" but has no control. If the approval modal is dismissed,
  the bell is the only way back.
- **Plan:** add an optional `on_review` callback to the card (like
  `EmptyStateActions`), render a "Review" button in the header row while
  `state == Pending`, and wire it in `chat/` to re-open the queued
  `ActiveModal::Approval` for that `approval_id`.
- **Check:** modal reopens for the right id; button disappears once
  Approved/Denied; add a test in `test_chat_flow.rs`.

### 2. Home "Continue" list — M, medium
- **Status:** Partly done: full-title tooltips, expanded list capped at 10, "Search all N chats" link. **Not done:** keyboard navigation of rows. The app routes Tab and keys through its own handler with the composer owning focus, so row focus needs a design decision rather than a quick patch.
- **Problem:** rows aren't keyboard reachable, truncated titles have no
  tooltip, and "+ N more" expands without limit
  (`chat/sessions.rs` ~L1298, `ui/home.rs`).
- **Plan:** add a tooltip with the full title; make rows focusable
  (track_focus, Enter/Space to open, arrows to move); cap expansion at 10
  and add a "Search all chats" row that opens the existing session search.
- **Check:** keyboard open; cap respected; toggle label tests in `home.rs`.

### 3. Sidebar row legibility — S, medium
- **Status:** Done: row tooltip with the full title, star glyph on pinned chats.
- **Problem:** truncated titles have no tooltip; pinned chats are marked only
  by font weight (`ui/sidebar.rs`, `render_session_row_inner`).
- **Plan:** tooltip with the title on the row, and a small `star` glyph
  before the title when `is_pinned` (icon already bundled).
- **Check:** row height unchanged; visual QA matrix still passes.

### 4. Approval summaries in mono font — S, low
- **Status:** Done for the feed card; the approval modal already used mono.
- **Problem:** commands in `ApprovalCard` and the approval modal use the sans
  face; tool cards use mono.
- **Plan:** mono font for the summary block in `ui/feed.rs` and
  `ui/modals/approval.rs`.
- **Check:** long commands still wrap; text-size scaling intact.

### 5. Remaining hardcoded ⌘ glyphs in the workbench — S, low
- **Status:** Done: zoom, find and Review-changes hints use the platform format.
- **Problem:** `chat/workbench.rs` L1866 (`⇧⌘G`), L3721 (`⌘0`), L3737 (`⌘F`).
- **Plan:** switch to `shortcuts::with_fixed_hint`. Only matters once the
  browser surface ships off macOS; safe to defer.

### Suggested order
1, 3, 2, 4, 5 — one commit per item, so each can be reviewed or dropped
on its own.
