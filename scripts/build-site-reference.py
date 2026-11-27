# /// script
# dependencies = ["Markdown==3.8.2"]
# ///
"""Refresh the checked-in reference pages with uv run scripts/build-site-reference.py."""

from html import escape
from pathlib import Path
from urllib.parse import urlsplit
from xml.etree.ElementTree import Element

import markdown
from markdown.extensions import Extension
from markdown.treeprocessors import Treeprocessor


ROOT = Path(__file__).resolve().parents[1]
SITE = ROOT / "site"
OUTPUT = SITE / "reference"
GUIDES = [
    "language-tour", "cli-and-packages", "memory-and-regions", "async",
    "generics-and-comptime", "cpp-interop", "core-values",
]
examples = {ROOT / "examples/transfer.zeo"}


class ReferenceLinks(Treeprocessor):
    def run(self, root: Element):
        for link in root.iter("a"):
            target = urlsplit(link.get("href", ""))
            if target.scheme or target.netloc or not target.path:
                continue
            source = (ROOT / "docs" / target.path).resolve()
            if source.parent == ROOT / "docs" and source.stem in GUIDES:
                fragment = "#" + target.fragment if target.fragment else ""
                link.set("href", source.stem + ".html" + fragment)
            elif source.suffix == ".zeo" and source.is_file():
                examples.add(source)
                link.set("href", source.stem + ".html")
            else:
                # Supplemental material is identified by its path in a checkout.
                link.tag = "span"
                link.attrib.pop("href")
                note = Element("code")
                note.text = source.relative_to(ROOT).as_posix()
                link.append(note)
                if len(link) > 1:
                    link[-2].tail = (link[-2].tail or "") + " — "
                else:
                    link.text = (link.text or "") + " — "


class LocalLinks(Extension):
    def extendMarkdown(self, md):
        md.treeprocessors.register(ReferenceLinks(md), "local-reference-links", 1)


def page(title, body):
    sidebar = "\n".join(
        f'<a href="../{slug}.html">{label}</a>'
        for slug, label in [("start", "Getting started"), ("tour", "Syntax tour"),
                            ("features", "Language features"), ("values", "Core values")]
    )
    return f'''<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{escape(title)} · Zeo</title><link rel="stylesheet" href="../style.css"></head>
<body><a class="skip" href="#main">Skip to content</a>
<header><div class="bar"><a class="brand" href="../index.html"><i aria-hidden="true"></i>Zeo</a>
<nav aria-label="Main navigation"><a href="../index.html#features">Features</a><a href="../start.html">Documentation</a><a href="../values.html">Core values</a></nav></div></header>
<main class="docs" id="main"><aside><p class="mono">Documentation</p>
{sidebar}</aside><article class="reference">
{body}
</article></main><footer><a class="brand" href="../index.html">Zeo</a><a href="../features.html">Language features</a></footer></body></html>
'''


def write_page(source, body, title):
    (OUTPUT / (source.stem + ".html")).write_text(page(title, body), encoding="utf-8", newline="\n")


def main():
    OUTPUT.mkdir(exist_ok=True)
    for slug in GUIDES:
        source = ROOT / "docs" / (slug + ".md")
        content = source.read_text(encoding="utf-8")
        body = markdown.markdown(content, extensions=["fenced_code", "tables", "toc", LocalLinks()])
        write_page(source, body, content.splitlines()[0].removeprefix("# "))
    for source in sorted(examples):
        code = escape(source.read_text(encoding="utf-8"))
        body = f"<h1>{escape(source.name)}</h1>\n<pre><code>{code}</code></pre>"
        write_page(source, body, source.name)


if __name__ == "__main__":
    main()
