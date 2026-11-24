"""Install the pinned native sources for a Zeo example."""

import argparse
import hashlib
import html
import json
import ntpath
from pathlib import Path, PureWindowsPath
import re
import shutil
import stat
import sys
import tarfile
import tempfile
from urllib.request import urlopen
import zipfile


VENDOR = Path("src/vendor")
STAMP = ".vendor-stamp.json"
is_reserved = getattr(ntpath, "isreserved", lambda part: PureWindowsPath(part).is_reserved())


def relative_path(value, *, allow_dot=False):
    if value == "." and allow_dot:
        return Path(".")
    parts = value.split("/")
    if (
        not all(parts)
        or any(part in (".", "..") for part in parts)
        or any(part.endswith((".", " ")) for part in parts)
        or re.search(r'[\\:<>"|?*\x00-\x1f]', value)
        or any(is_reserved(part) for part in parts)
    ):
        raise ValueError(f"unsafe relative path: {value!r}")
    return Path(*parts)


def checked_path(root, path):
    """Reject links and junctions even when they point back into the tree."""
    for part in path.parts:
        root /= part
        try:
            metadata = root.lstat()
        except FileNotFoundError:
            continue
        if stat.S_ISLNK(metadata.st_mode) or (
            getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
        ):
            raise ValueError(f"unexpected link: {root}")
    return root


def read_sha256(value):
    if not re.fullmatch(r"[0-9a-f]{64}", value):
        raise ValueError(f"invalid SHA-256: {value!r}")
    return value


def inventory(root):
    digest = hashlib.sha256()
    files = []
    for path in root.rglob("*"):
        rel = path.relative_to(root).as_posix()
        if checked_path(root, relative_path(rel)).is_file():
            files.append(rel)
    files.sort()
    for name in files:
        data = checked_path(root, relative_path(name)).read_bytes()
        digest.update(name.encode("utf-8") + b"\0")
        digest.update(len(data).to_bytes(8, "little"))
        digest.update(data)
    return files, digest.hexdigest()


def match_stamp(vendor, manifest_hash, sources, verify):
    try:
        stamp = json.loads(checked_path(vendor, Path(STAMP)).read_bytes())
        if stamp["manifest_sha256"] != manifest_hash or len(stamp["sources"]) != len(sources):
            return None
        for source, installed in zip(sources, stamp["sources"]):
            files, expected = installed["files"], source["content_sha256"]
            if installed["dest"] != source["dest"] or installed["content_sha256"] != expected:
                return None
            root = checked_path(vendor, source_dir(source))
            if not files or not all(checked_path(root, relative_path(name)).is_file() for name in files):
                return None
            if verify and inventory(root) != (files, expected):
                return None
    except (FileNotFoundError, KeyError, TypeError, ValueError):
        return None
    return stamp


def source_dir(source):
    dest = relative_path(source["dest"]).relative_to(VENDOR)
    if not dest.parts or STAMP.casefold() == dest.parts[0].casefold():
        raise ValueError(f"expected a source directory under {VENDOR.as_posix()}")
    return dest


def archive_files(archive):
    members = {}
    names = set()
    if isinstance(archive, zipfile.ZipFile):
        entries = ((entry.filename, entry.is_dir(), not stat.S_ISLNK(entry.external_attr >> 16), entry)
                   for entry in archive.infolist())
    else:
        entries = ((entry.name, entry.isdir(), entry.isfile(), entry) for entry in archive)
    for name, directory, regular, entry in entries:
        path = relative_path(name.removesuffix("/") if directory else name).as_posix()
        name_key = path.casefold()
        if name_key in names:
            raise ValueError(f"duplicate archive path: {name}")
        names.add(name_key)
        if not directory:
            members[path] = entry if regular else None
    return members


def extract_license(data, start, end):
    document = data.decode("utf-8")
    if document.count(start) != 1 or end not in document.split(start, 1)[1]:
        raise ValueError("license markers did not match upstream HTML")
    license_html = document.split(start, 1)[1].split(end, 1)[0]
    plain = html.unescape(re.sub(r"<[^>]+>", "", license_html))
    return (plain.strip().replace("©", "(c)").replace("–", "-") + "\n").encode("utf-8")


def install_archive(archive, source, dest):
    members = archive_files(archive)
    open_member = archive.open if isinstance(archive, zipfile.ZipFile) else archive.extractfile

    def read_member(name):
        entry = members.get(name)
        if entry is None:
            raise ValueError(f"missing or non-regular archive member: {name}")
        with open_member(entry) as stream:
            return stream.read()

    def write_member(path, data):
        target = dest / path
        target.parent.mkdir(parents=True, exist_ok=True)
        with target.open("xb") as stream:
            stream.write(data)

    selections = [(entry, "include_ext" in entry or "exclude" in entry or entry.get("directory", False))
                  for entry in source.get("files", [])]
    selections.extend((entry, True) for entry in source.get("dir_copies", []))
    for entry, directory in selections:
        name = relative_path(entry["from"]).as_posix()
        target = relative_path(entry["to"], allow_dot=directory)
        if not directory:
            write_member(target, read_member(name))
            continue
        prefix = name + "/"
        extensions = entry.get("include_ext")
        excludes = {relative_path(path).as_posix() for path in entry.get("exclude", [])}
        count = 0
        for member in members:
            if not member.startswith(prefix):
                continue
            rel = member[len(prefix):]
            if rel in excludes or any(rel.startswith(path + "/") for path in excludes):
                continue
            if extensions is None or Path(rel).suffix in extensions:
                write_member(target / relative_path(rel), read_member(member))
                count += 1
        if count == 0:
            raise ValueError(f"no files matched directory: {name}")

    if license_spec := source.get("extract_license_html"):
        data = read_member(relative_path(license_spec["from"]).as_posix())
        license_data = extract_license(data, license_spec["start"], license_spec["end"])
        write_member(relative_path(license_spec["to"]), license_data)

    for replacement in source.get("replacements", []):
        path = dest / relative_path(replacement["file"])
        old, new = (replacement[field].encode("utf-8") for field in ("old", "new"))
        data = path.read_bytes()
        actual = data.count(old)
        expected = replacement.get("count")
        if not old or (actual == 0 if expected is None else actual != expected):
            raise ValueError(f"{replacement['file']}: replacement count {actual}, expected "
                             f"{expected if expected is not None else 'at least one'} for {old!r}")
        path.write_bytes(data.replace(old, new))


def install_source(source, dest, download):
    archive_type = source["archive_type"]
    if archive_type not in ("zip", "tar.gz"):
        raise ValueError(f"unsupported archive type: {archive_type}")
    expected = read_sha256(source["content_sha256"])
    archive_hash = source.get("archive_sha256")
    if archive_hash is not None:
        read_sha256(archive_hash)
    with urlopen(source["url"], timeout=60) as response, download.open("wb") as stream:
        shutil.copyfileobj(response, stream)
    if archive_hash is not None:
        with download.open("rb") as stream:
            actual = hashlib.file_digest(stream, "sha256").hexdigest()
        if actual != archive_hash:
            raise ValueError(f"archive SHA-256 mismatch for {source['dest']}: got {actual}, expected {archive_hash}")
    dest.mkdir(parents=True)
    archive = zipfile.ZipFile(download) if archive_type == "zip" else tarfile.open(download, "r:gz")
    with archive:
        install_archive(archive, source, dest)
    files, actual = inventory(dest)
    if not files or actual != expected:
        raise ValueError(f"content SHA-256 mismatch for {source['dest']}: got {actual}, expected {expected}")
    return {"dest": source["dest"], "files": files, "content_sha256": actual}


def fetch(cwd, manifest, force, verify):
    vendor = checked_path(cwd, VENDOR)
    raw = manifest.read_bytes()
    manifest_hash = hashlib.sha256(raw).hexdigest()
    spec = json.loads(raw)
    sources = spec["sources"]
    if spec["schema"] != 1 or not isinstance(sources, list) or not sources:
        raise ValueError("expected a schema 1 vendor manifest with at least one source")
    destinations = set()
    for source in sources:
        dest = source_dir(source).as_posix().lower()
        if any(dest == other or dest.startswith(other + "/") or other.startswith(dest + "/")
               for other in destinations):
            raise ValueError(f"overlapping source directory: {source['dest']}")
        destinations.add(dest)
        read_sha256(source["content_sha256"])
    if not force and (stamp := match_stamp(vendor, manifest_hash, sources, verify)):
        return ("verified" if verify else "up to date"), stamp
    if verify:
        raise ValueError("installed vendor files do not match the manifest")

    vendor.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix=".vendor-", dir=vendor.parent) as temp:
        workspace = Path(temp)
        staged = workspace / "vendor"
        installed = [install_source(source, staged / source_dir(source), workspace / "archive")
                     for source in sources]
        stamp = {"manifest_sha256": manifest_hash, "sources": installed}
        (staged / STAMP).write_text(json.dumps(stamp, indent=2) + "\n", encoding="utf-8")
        # Publish the complete tree only after all sources have been verified.
        backup = workspace / "previous"
        if vendor.exists():
            vendor.rename(backup)
        try:
            staged.rename(vendor)
        except OSError:
            if backup.exists() and not vendor.exists():
                backup.rename(vendor)
            raise
    return "installed", stamp


def clean(cwd, include_vendor=False):
    paths = [Path("build"), Path(".zeo-cache")]
    if include_vendor:
        paths.insert(0, VENDOR)
    for path in [checked_path(cwd, path) for path in paths]:
        if path.exists():
            shutil.rmtree(path)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--manifest", type=Path, default=Path("vendor.json"))
    parser.add_argument("--json", action="store_true", help="write machine-readable status")
    actions = parser.add_mutually_exclusive_group()
    actions.add_argument("--force", action="store_true", help="download even if already installed")
    actions.add_argument("--clean", action="store_true", help="remove vendor, build and cache files")
    actions.add_argument("--verify-only", action="store_true", help="hash installed files without downloading")
    args = parser.parse_args()
    try:
        if args.clean:
            clean(Path.cwd(), include_vendor=True)
            status, stamp = "cleaned", {}
        else:
            status, stamp = fetch(Path.cwd(), args.manifest, args.force, args.verify_only)
        print(json.dumps({"status": status, **stamp}) if args.json else f"Vendor sources {status}.")
    except (OSError, KeyError, TypeError, ValueError, tarfile.TarError, zipfile.BadZipFile) as error:
        if args.json:
            print(json.dumps({"status": "error", "error": str(error)}))
        else:
            print(f"fetch_vendor: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
