# /// script
# dependencies = ["Markdown==3.8.2"]
# ///
"""Refresh the checked-in reference pages with uv run scripts/site/build-site-reference.py."""

import json
import re
import subprocess
from html import escape, unescape
from pathlib import Path
from urllib.parse import urlsplit
from xml.etree.ElementTree import Element

import markdown
from markdown.extensions import Extension
from markdown.treeprocessors import Treeprocessor


ROOT = Path(__file__).resolve().parents[2]
SITE = ROOT / "site"
OUTPUT = SITE / "reference"
GUIDES = [
    "language-tour", "cli-and-packages", "memory-and-regions", "async",
    "generics-and-comptime", "cpp-interop", "core-values",
    "interior-mutability", "static-storage", "thread-permissions",
    "c-interop", "toolchain-internals",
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
<title>{escape(title)} · Zeo</title><link rel="icon" type="image/svg+xml" href="../zeo-mark.svg"><link rel="stylesheet" href="../style.css"></head>
<body><a class="skip" href="#main">Skip to content</a>
<header><div class="bar"><a class="brand" href="../index.html"><img src="../zeo-mark.svg" width="32" height="32" alt="">Zeo</a>
<nav aria-label="Main navigation"><a href="../index.html#features">Features</a><a href="../start.html">Documentation</a><a href="../values.html">Core values</a></nav></div></header>
<main class="docs" id="main"><aside><p class="mono">Documentation</p>
{sidebar}</aside><article class="reference">
{body}
</article></main><footer><a class="brand" href="../index.html"><img src="../zeo-mark.svg" width="32" height="32" alt="">Zeo</a><a href="../features.html">Language features</a></footer></body></html>
'''


CODE_BLOCK = re.compile(
    r'(<pre><code class="language-(zeo|toml|bash|sh|shell|powershell|nu)">)(.*?)(</code></pre>)',
    re.DOTALL,
)
TOKEN_TAG = re.compile(r'<span class="tok-[a-z]+">|</span>')


def highlight_pages(pages):
    def source(match):
        return match[2], unescape(TOKEN_TAG.sub("", match[3]))

    blocks = list(dict.fromkeys(source(m) for html in pages.values() for m in CODE_BLOCK.finditer(html)))
    result = subprocess.run(
        ["node", "scripts/site/highlight.ts"], cwd=ROOT, input=json.dumps(blocks),
        stdout=subprocess.PIPE, encoding="utf-8", check=True,
    )
    highlighted = dict(zip(blocks, json.loads(result.stdout), strict=True))
    for path, html in pages.items():
        rendered = CODE_BLOCK.sub(lambda m: m[1] + highlighted[source(m)] + m[4], html)
        if not path.exists() or path.read_text(encoding="utf-8") != rendered:
            path.write_text(rendered, encoding="utf-8", newline="\n")


def main():
    OUTPUT.mkdir(exist_ok=True)
    pages = {p: p.read_text(encoding="utf-8") for p in SITE.glob("*.html")}
    for slug in GUIDES:
        source = ROOT / "docs" / (slug + ".md")
        content = source.read_text(encoding="utf-8")
        body = markdown.markdown(content, extensions=["fenced_code", "tables", "toc", LocalLinks()])
        pages[OUTPUT / (slug + ".html")] = page(content.splitlines()[0].removeprefix("# "), body)
    for source in sorted(examples):
        code = escape(source.read_text(encoding="utf-8"))
        body = f'<h1>{escape(source.name)}</h1>\n<pre><code class="language-zeo">{code}</code></pre>'
        pages[OUTPUT / (source.stem + ".html")] = page(source.name, body)
    highlight_pages(pages)


if __name__ == "__main__":
    main()
