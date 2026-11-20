#!/usr/bin/env python3
"""Validate and sync Zeo skills from `.agents/skills` to `~/.agents/skills`."""

from __future__ import annotations

import argparse
import re
import shutil
import sys
from pathlib import Path

ZEO_SKILLS = ("zeo-best-practices", "zeo-review", "zeo-port")
NAME_RE = re.compile(r"^[a-z0-9]+(?:-[a-z0-9]+)*$")
REF_RE = re.compile(r"references/([A-Za-z0-9._-]+\.md)")
MAX_BODY_LINES = 500


def validate_skill(skill_dir: Path, expected_name: str) -> None:
    """Validate frontmatter, body length, and reference links before syncing."""
    skill_md = skill_dir / "SKILL.md"
    if not skill_md.is_file():
        raise ValueError(f"missing SKILL.md in {skill_dir}")
    text = skill_md.read_text(encoding="utf-8")
    lines = text.splitlines()
    if len(lines) < 3 or lines[0] != "---":
        raise ValueError(f"{skill_md}: missing YAML frontmatter")
    try:
        end_idx = lines.index("---", 1)
    except ValueError as exc:
        raise ValueError(f"{skill_md}: unterminated YAML frontmatter") from exc

    frontmatter = "\n".join(lines[1:end_idx])
    body_lines = lines[end_idx + 1 :]
    if len(body_lines) > MAX_BODY_LINES:
        raise ValueError(f"{skill_md}: body exceeds {MAX_BODY_LINES} lines ({len(body_lines)})")

    name_match = re.search(r"^name:\s*(\S+)\s*$", frontmatter, re.M)
    if not name_match or name_match.group(1) != expected_name:
        raise ValueError(f"{skill_md}: frontmatter name must match directory '{expected_name}'")
    if not NAME_RE.match(expected_name) or len(expected_name) > 64:
        raise ValueError(f"{skill_md}: invalid skill name '{expected_name}'")

    ref_dir = skill_dir / "references"
    actual_refs = {p.name for p in ref_dir.glob("*.md")} if ref_dir.is_dir() else set()
    mentioned_refs = set(REF_RE.findall(text))
    if mentioned_refs != actual_refs:
        raise ValueError(
            f"{skill_md}: reference mismatch (mentioned={sorted(mentioned_refs)}, actual={sorted(actual_refs)})"
        )


def files_map(root: Path) -> dict[Path, bytes]:
    """Read all regular files under `root` keyed by relative POSIX-agnostic Path."""
    if not root.exists():
        return {}
    return {p.relative_to(root): p.read_bytes() for p in sorted(root.rglob("*")) if p.is_file()}


def check_sync(src_root: Path, dst_root: Path) -> int:
    """Verify destination copies match repository skills byte-for-byte."""
    drifted = False
    for name in ZEO_SKILLS:
        src = src_root / name
        validate_skill(src, name)
        dst = dst_root / name
        if not dst.is_dir():
            print(f"MISSING {dst}", file=sys.stderr)
            drifted = True
            continue
        src_files = files_map(src)
        dst_files = files_map(dst)
        if src_files != dst_files:
            print(f"DRIFT   {dst} differs from {src}", file=sys.stderr)
            drifted = True
        else:
            print(f"OK      {name} ({len(src_files)} files in sync)")
    return 1 if drifted else 0


def sync_skills(src_root: Path, dst_root: Path) -> int:
    """Replace synced Zeo skill folders cleanly under `dst_root`."""
    dst_root.mkdir(parents=True, exist_ok=True)
    for name in ZEO_SKILLS:
        src = src_root / name
        validate_skill(src, name)
        dst = dst_root / name
        if dst.exists() or dst.is_symlink():
            if dst.is_symlink() or dst.is_file():
                dst.unlink()
            else:
                shutil.rmtree(dst)
        shutil.copytree(src, dst)
        count = sum(1 for p in dst.rglob("*") if p.is_file())
        print(f"SYNCED  {name} -> {dst} ({count} files)")
    return 0


def main() -> int:
    parser = argparse.ArgumentParser(description="Validate and sync Zeo skills to user skills dir.")
    parser.add_argument(
        "--dest",
        type=Path,
        default=Path.home() / ".agents" / "skills",
        help="Destination skills directory (default: ~/.agents/skills)",
    )
    parser.add_argument(
        "--check",
        action="store_true",
        help="Check whether destination Zeo skills match repository source without modifying files",
    )
    args = parser.parse_args()

    repo_root = Path(__file__).resolve().parent.parent
    src_root = repo_root / ".agents" / "skills"
    if args.check:
        return check_sync(src_root, args.dest)
    return sync_skills(src_root, args.dest)


if __name__ == "__main__":
    sys.exit(main())
