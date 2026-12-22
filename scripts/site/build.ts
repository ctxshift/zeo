import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, resolve, sep } from "node:path";
import MarkdownIt from "markdown-it";
import { decodeHTML, escapeText } from "entities";
import { root } from "../cli/runtime.ts";
import { highlight } from "./highlight.ts";

const guides = [
    "language-tour", "cli-and-packages", "memory-and-regions", "async",
    "generics-and-comptime", "cpp-interop", "core-values", "interior-mutability",
    "static-storage", "thread-permissions", "c-interop", "toolchain-internals",
];
const site = join(root, "site");
const docs = join(root, "docs");
const template = read(join(import.meta.dirname, "page.html"));
function read(path: string) {
    return readFileSync(path, "utf8").replaceAll("\r\n", "\n");
}

function page(title: string, body: string) {
    const sidebar = Object.entries({
        start: "Getting started", tour: "Syntax tour", features: "Language features", values: "Core values",
    }).map(([slug, label]) => '<a href="../' + slug + '.html">' + label + '</a>').join("\n");
    return template.replace("{title}", () => escapeText(title)).replace("{sidebar}", () => sidebar).replace("{body}", () => body);
}

export function renderer(examples: Set<string>) {
    const md = new MarkdownIt();
    md.core.ruler.after("inline", "reference-links", state => {
        const ids = new Set<string>();
        for (const [index, block] of state.tokens.entries()) {
            if (block.type === "heading_open") {
                const text = state.tokens[index + 1].children!.map(t => t.content).join("");
                const slug = text.normalize("NFKD").toLowerCase().replace(/[^\w\s-]/g, "").trim().replace(/[-\s]+/g, "-");
                let id = slug;
                for (let n = 1; ids.has(id); n++) id = slug + "_" + n;
                ids.add(id);
                block.attrSet("id", id);
            }
            let note = "";
            for (const token of block.children ?? []) {
                if (token.type === "link_close" && note) {
                    token.type = "html_inline";
                    token.content = " — <code>" + escapeText(note) + "</code></span>";
                    note = "";
                }
                if (token.type !== "link_open") continue;
                const href = token.attrGet("href")!;
                if (/^(?:[a-z][a-z0-9+.-]*:|\/|#)/i.test(href)) continue;
                const [path, fragment] = href.split("#");
                const source = resolve(docs, decodeURIComponent(path.split("?")[0]));
                const name = basename(source, ".md");
                const local = relative(root, source).split(sep).join("/");
                if (local.startsWith("../")) throw Error("Outside repository: " + href);
                if (dirname(source) === docs && guides.includes(name)) {
                    token.attrSet("href", name + ".html" + (fragment ? "#" + fragment : ""));
                } else if (source.endsWith(".zeo") && existsSync(source)) {
                    examples.add(source);
                    token.attrSet("href", basename(source, ".zeo") + ".html");
                } else {
                    token.type = "html_inline";
                    token.content = "<span>";
                    note = local;
                }
            }
        }
    });
    return md;
}

export async function build() {
    const output = join(site, "reference");
    mkdirSync(output, {recursive: true});
    const pages = new Map<string, string>();
    for (const file of readdirSync(site).filter(file => file.endsWith(".html"))) {
        pages.set(join(site, file), read(join(site, file)));
    }
    const examples = new Set([join(root, "examples/transfer.zeo")]);
    const md = renderer(examples);
    for (const guide of guides) {
        const source = read(join(docs, guide + ".md"));
        pages.set(join(output, guide + ".html"), page(source.split("\n")[0].replace(/^# /, ""), md.render(source)));
    }
    for (const file of examples) {
        const title = escapeText(basename(file));
        const body = "<h1>" + title + '</h1>\n<pre><code class="language-zeo">' + escapeText(read(file)) + "</code></pre>";
        pages.set(join(output, basename(file, ".zeo") + ".html"), page(basename(file), body));
    }
    const code = /(<pre><code class="language-(zeo|toml|bash|sh|shell|powershell|nu)">)([\s\S]*?)(<\/code><\/pre>)/g;
    const blocks = new Map<string, [string, string]>();
    for (const html of pages.values()) {
        for (const [key,, lang, body] of html.matchAll(code)) {
            blocks.set(key, [lang, decodeHTML(body.replace(/<span class="tok-[a-z]+">|<\/span>/g, ""))]);
        }
    }
    const spans = await highlight([...blocks.values()]);
    if (spans.length !== blocks.size) throw Error("Incomplete syntax highlighting");
    const rendered = new Map([...blocks.keys()].map((key, i) => [key, spans[i]]));
    for (const [path, html] of pages) {
        const result = html.replace(code, (key, start, _lang, _body, end) => start + rendered.get(key) + end);
        if (!existsSync(path) || read(path) !== result) writeFileSync(path, result);
    }
}
