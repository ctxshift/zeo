"""Run optional source tools with an explicit self-hosted compiler."""

import argparse
import json
import os
import stat
import sys
import tempfile
from pathlib import Path

from frontend import Frontend, FrontendError, Source, index_records, package_source_root
from source_tools import formatted, warnings


def source_files(path):
    if path.is_symlink() or path.is_junction():
        raise FrontendError(f"formatter does not follow links: {path}")
    if path.is_dir():
        for child in sorted(path.iterdir()):
            yield from source_files(child)
    elif path.is_file() and path.suffix == ".zeo":
        yield path


def format_files(frontend, path, check):
    if path.suffix == ".toml":
        path = package_source_root(path)
    files = list(source_files(path))
    if not files:
        raise FrontendError(f"no Zeo source files: {path}")
    changes = []
    diagnostics = []
    for file in files:
        before = Source(file.read_bytes())
        after, errors = formatted(frontend, file, before)
        diagnostics.extend(errors)
        if after != before.data:
            changes.append((file, before.data, after))
    if diagnostics:
        return diagnostics, True
    for file, before, data in changes:
        if check:
            print(file)
        else:
            replace_source(file, before, data)
    return [], check and bool(changes)


def replace_source(path, before, data):
    mode = stat.S_IMODE(path.stat().st_mode)
    with tempfile.NamedTemporaryFile(prefix=".zeo-fmt-", dir=path.parent, delete=False) as handle:
        candidate = Path(handle.name)
        try:
            handle.write(data)
            handle.close()
            candidate.chmod(mode)
            if path.is_symlink() or path.read_bytes() != before:
                raise FrontendError(f"source changed while formatting: {path}")
            os.replace(candidate, path)
        finally:
            if candidate.exists():
                if os.name == "nt":
                    candidate.chmod(stat.S_IWRITE)
                candidate.unlink()


def source_analysis(frontend, args):
    options = []
    if args.input.suffix == ".toml":
        if args.mode is not None:
            options.extend(("--mode", args.mode))
        if args.target is not None:
            options.extend(("--target", args.target))
        if args.package_cache is not None:
            options.extend(("--package-cache", args.package_cache))
        if args.locked:
            options.append("--locked")
    elif args.mode is not None or args.target is not None or args.package_cache is not None or args.locked:
        raise FrontendError("package options require a package manifest")
    if args.command == "graph":
        output, issues = frontend.run("index", args.input, *options)
        sys.stdout.write(output)
        return issues, bool(issues)
    _, issues = frontend.run("analyze", args.input, *options)
    if issues or args.command == "analyze":
        return issues, bool(issues)
    if args.input.suffix == ".toml":
        output, issues = frontend.run("index", args.input, *options)
        if issues:
            return issues, True
        files = {Path(row[4]) for row in index_records(output) if row[0] == "source-path" and row[4]}
    else:
        files = {args.input}
    issues = [issue for path in sorted(files) for issue in warnings(path, Source(path.read_bytes()))]
    return issues, args.deny_warnings and bool(issues)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frontend", required=True, type=Path)
    subparsers = parser.add_subparsers(dest="command", required=True)
    formatter = subparsers.add_parser("fmt")
    formatter.add_argument("--check", action="store_true")
    for command in ("analyze", "lint", "graph"):
        tool = subparsers.add_parser(command)
        tool.add_argument("--mode", choices=("build", "test", "law"))
        tool.add_argument("--target")
        tool.add_argument("--package-cache", type=Path)
        tool.add_argument("--locked", action="store_true")
        if command == "lint":
            tool.add_argument("--deny-warnings", action="store_true")
    for tool in subparsers.choices.values():
        tool.add_argument("input", type=Path, nargs="?", default=Path("package.toml"))
        tool.add_argument("--diagnostic-format", choices=("human", "json"), default="human")
    args = parser.parse_args()
    try:
        frontend = Frontend(args.frontend)
        if args.command == "fmt":
            diagnostics, failed = format_files(frontend, args.input, args.check)
        else:
            diagnostics, failed = source_analysis(frontend, args)
    except (FrontendError, OSError, ValueError, KeyError) as error:
        diagnostics = [{"severity": "error", "code": "ETOOL", "message": str(error), "primary": None}]
        failed = True
    if diagnostics and args.diagnostic_format == "json":
        print(json.dumps({"diagnostics": diagnostics}), file=sys.stderr)
    elif diagnostics:
        for issue in diagnostics:
            primary = issue["primary"]
            where = f"{primary['path']}:{primary['byte_start']}: " if primary else ""
            print(f"{where}{issue['severity']}: {issue['message']} [{issue['code']}]", file=sys.stderr)
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
