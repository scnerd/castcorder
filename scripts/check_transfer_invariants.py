#!/usr/bin/env python3
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Fail if docs/transfers.md no longer matches the tests that hold it.

docs/transfers.md numbers the promises the transfer design makes (T1, T2, ...)
and names, under each one's "Checked by", the tests that hold it. This hook
keeps that list true, so a later change cannot quietly drop a promise:

- the document states a version and has a Changes entry for it;
- every invariant is either retired or names at least one test or a gap bead;
- every test it names exists: `path::name` is a test function `fn name` in
  that file, a bare path is a file that exists (paths relative to
  castcorder/crates/).

Renaming or deleting a test that guards an invariant fails here until the
document says what checks the invariant now.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DOC = ROOT / "docs" / "transfers.md"
CRATES = ROOT / "castcorder" / "crates"

HEADING = re.compile(r"^### (T\d+)\. (.+)$")
REF = re.compile(r"`([^`]+)`")


def blocks(text: str) -> list[tuple[str, str, str]]:
    """(id, title, body) of each invariant section."""
    out: list[tuple[str, str, str]] = []
    cur: tuple[str, str, list[str]] | None = None
    for line in text.splitlines():
        m = HEADING.match(line)
        if m or line.startswith("## ") or line.startswith("### "):
            if cur:
                out.append((cur[0], cur[1], "\n".join(cur[2])))
            cur = (m.group(1), m.group(2), []) if m else None
            continue
        if cur:
            cur[2].append(line)
    if cur:
        out.append((cur[0], cur[1], "\n".join(cur[2])))
    return out


def field(body: str, name: str) -> str:
    """The text of a `- Name:` bullet, continuation lines included."""
    m = re.search(rf"^- {name}:(.*?)(?=^- |\Z)", body, re.S | re.M)
    return m.group(1) if m else ""


def check_ref(ref: str) -> str | None:
    path, _, name = ref.partition("::")
    f = CRATES / path
    if not f.is_file():
        return f"{path} does not exist"
    if name and not re.search(rf"\bfn {re.escape(name)}\s*\(", f.read_text(encoding="utf-8")):
        return f"{path} has no test `fn {name}`"
    return None


def main() -> int:
    text = DOC.read_text(encoding="utf-8")
    errors: list[str] = []
    v = re.search(r"^- \*\*Version:\*\* (\d+) ", text, re.M)
    if not v:
        errors.append("no `- **Version:** N (date)` line")
    elif not re.search(rf"^- \*\*v{v.group(1)} \(", text, re.M):
        errors.append(f"no Changes entry `- **v{v.group(1)} (date).**` for the current version")
    seen: set[str] = set()
    found = blocks(text)
    if not found:
        errors.append("no invariants (`### Tn. Title`)")
    for ident, title, body in found:
        if ident in seen:
            errors.append(f"{ident} is used twice")
        seen.add(ident)
        if "**Retired in v" in body:
            continue
        refs = REF.findall(field(body, "Checked by"))
        gaps = field(body, "Gaps").strip()
        if not refs and not gaps:
            errors.append(f"{ident} ({title}) names no test and no gap bead")
        for r in refs:
            problem = check_ref(r)
            if problem:
                errors.append(f"{ident} ({title}): {problem}")
    numbers = sorted(int(i[1:]) for i in seen)
    if numbers and numbers != list(range(1, numbers[-1] + 1)):
        errors.append(f"invariant numbers have a hole or are out of order: {numbers}")
    for e in errors:
        print(f"docs/transfers.md: {e}", file=sys.stderr)
    if errors:
        print("See 'How to change this document' in docs/transfers.md.", file=sys.stderr)
        return 1
    print(f"docs/transfers.md: {len(seen)} invariants, every named test exists")
    return 0


if __name__ == "__main__":
    sys.exit(main())
