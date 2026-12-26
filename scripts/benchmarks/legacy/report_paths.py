"""Portable JSON helpers for the Python specialty runners launched by the wrapper."""
import json
import os
from pathlib import Path
import re


def path_pattern(path):
    parts = re.split(r"[\\/]+", str(path).rstrip("\\/"))
    return re.compile(r"[\\/]+".join(map(re.escape, parts)) + r"(?=[\\/]|$)",
                      re.IGNORECASE if os.name == "nt" else 0)


_CHECKOUT = path_pattern(Path(__file__).resolve().parents[3])
_HOME = path_pattern(Path.home())
# Historical Windows reports were collected before the repository was renamed.
_PROFILE_ROOT = r"(?:[a-z]:[\\/]+Users|/mnt/[a-z]/Users|/Users|/home)[\\/]+[^\\/;\s\"']+"
_OLD_CHECKOUT = re.compile(_PROFILE_ROOT + r"[\\/]+source[\\/]+(?:chalk|zeo)(?=[\\/]|$)", re.I)
_PROFILE = re.compile(_PROFILE_ROOT, re.I)
_PROGRAM_FILES = re.compile(r"[a-z]:[\\/]+Program Files( \(x86\))?(?=[\\/]|$)", re.I)


def portable_text(text):
    text = _CHECKOUT.sub("<repo>", text)
    text = _OLD_CHECKOUT.sub("<repo>", text)
    text = _HOME.sub("<home>", text)
    text = _PROFILE.sub("<home>", text)
    return _PROGRAM_FILES.sub(lambda m: "<program-files-x86>" if m[1] else "<program-files>", text)


def portable(value):
    if isinstance(value, str):
        return portable_text(value)
    if isinstance(value, dict):
        return {portable(key): portable(item) for key, item in value.items()}
    if isinstance(value, (tuple, list)):
        return [portable(item) for item in value]
    return value


def dumps(value):
    return json.dumps(portable(value), indent=2)
