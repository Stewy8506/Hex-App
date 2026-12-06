#!/usr/bin/env python3
"""Ratchet for chat/mod.rs size.

P1: prevent new logic from accumulating in the ChatView god module.
Lower the baseline when code is extracted into focused modules.
"""
from __future__ import annotations

from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
TARGET = ROOT / "apps/desktop/src/chat/mod.rs"
BASELINE = 10757


def main() -> int:
    lines = len(TARGET.read_text().splitlines())
    print(f"{TARGET.relative_to(ROOT)}: {lines} lines (baseline {BASELINE})")
    if lines > BASELINE:
        print(
            f"ERROR: {TARGET.name} grew by {lines - BASELINE} lines. "
            "Add new chat logic to focused modules (sessions/turns/modals/backend/render_surfaces/etc.), not mod.rs.",
            file=sys.stderr,
        )
        return 1
    if lines < BASELINE:
        print(f"NOTE: baseline can be lowered to {lines}.", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
