"""Stamp the compiler's build-info fingerprints from its Zeo sources."""

import argparse
import hashlib
import json
from pathlib import Path
import re


MANIFEST_PARSER = (
    "resolver/manifest.zeo",
    "resolver/law_manifest.zeo",
    "resolver/packages.zeo",
    "resolver/directory.zeo",
    "resolver/lock.zeo",
    "resolver/write_lock.zeo",
    "resolver/payload.zeo",
)


def fingerprint(files):
    digest = hashlib.sha256()
    for path in files:
        source = path.read_bytes().replace(b"\r\n", b"\n")
        digest.update(len(source).to_bytes(8, "little"))
        digest.update(source)
    return digest.hexdigest()[:12]


def fingerprints(root):
    source = root / "compiler/src"
    language = [
        file
        for module in ("lexer", "parser")
        for file in (source / module).glob("*.zeo")
        if not file.stem.endswith("_test")
    ]
    return {
        "MANIFEST_PARSER": fingerprint(source / path for path in MANIFEST_PARSER),
        "LANGUAGE_SURFACE": fingerprint([*sorted(language), source / "lsp/frontend.zeo"]),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source-root", type=Path, default=Path(__file__).resolve().parents[2])
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    root = args.source_root.resolve(strict=True)
    values = fingerprints(root)
    path = root / "compiler/src/build_identity/build_identity.zeo"
    original = path.read_text(encoding="utf-8")
    updated = original
    for name, value in values.items():
        updated, count = re.subn(
            rf'const {name}: Text = "[0-9a-f]{{12}}";',
            f'const {name}: Text = "{value}";', updated,
        )
        if count != 1:
            raise SystemExit(f"Expected one {name} declaration in {path}")
    if args.check and updated != original:
        raise SystemExit("Build-info source fingerprints are stale. Run compiler/tools/build_identity.py.")
    if updated != original:
        path.write_bytes(updated.encode())
    print(json.dumps(values, sort_keys=True))


if __name__ == "__main__":
    main()
