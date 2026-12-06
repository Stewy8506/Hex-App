#!/usr/bin/env python3
"""Ratchet guard for unwrap/expect in protocol/bridge/adapter production paths.

P1: prevent new unwrap/expect from landing in non-test code in critical
transport/adapter paths. Lower the baseline when you remove unwraps.
"""
from __future__ import annotations

from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
TARGETS = [
    "crates/acp-client/src",
    "crates/codex-client/src",
    "crates/claude-client/src",
    "crates/hex-harness/src",
    "apps/desktop/src/acp_bridge.rs",
    "apps/desktop/src/harness",
]
# Baseline (non-test unwrap/expect calls). Do not raise this without an
# explicit, reviewed reason in the commit message.
BASELINE = 86
PAT = re.compile(r"\b(?:unwrap|expect)\(")


def count_file(path: Path) -> int:
    text = path.read_text()
    # Crude but stable: production code is before the first test module.
    text = text.split("#[cfg(test)]", 1)[0]
    return len(PAT.findall(text))


def iter_rs_files(target: str):
    path = ROOT / target
    if path.is_file():
        yield path
    else:
        yield from sorted(path.rglob("*.rs"))


def main() -> int:
    total = 0
    offenders: list[tuple[int, str]] = []
    for target in TARGETS:
        for path in iter_rs_files(target):
            n = count_file(path)
            if n:
                total += n
                offenders.append((n, str(path.relative_to(ROOT))))
    offenders.sort(reverse=True)
    for n, path in offenders:
        print(f"{n:4d}  {path}")
    print(f"total {total} (baseline {BASELINE})")
    if total > BASELINE:
        print(
            f"ERROR: unwrap/expect count increased by {total - BASELINE}. "
            "Handle errors explicitly or lower the baseline with a refactor.",
            file=sys.stderr,
        )
        return 1
    if total < BASELINE:
        print(
            f"NOTE: baseline can be lowered to {total}.",
            file=sys.stderr,
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
