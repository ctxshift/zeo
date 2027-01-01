import { strict as assert } from "node:assert";
import { spawnSync } from "node:child_process";
import { test } from "node:test";
import { mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { guides, renderer, renderLlmsTxt } from "./build.ts";
import { root } from "../cli/runtime.ts";
import { semanticRanges, siteLegend } from "./highlight.ts";

test("site highlighting rejects the full-sync reference server", () => {
    const semanticTokensProvider = { full: true, legend: { tokenTypes: ["variable"] } };
    assert.throws(() => siteLegend({ semanticTokensProvider, textDocumentSync: { change: 1 } }), /self-hosted/);
    assert.deepEqual(siteLegend({ semanticTokensProvider, textDocumentSync: { change: 2 } }), ["variable"]);
});

test("semantic records must fit the UTF-16 source and legend", () => {
    const ranges = (data: number[]) => semanticRanges(["😀x", "y"], data, ["variable"]);
    assert.deepEqual(ranges([0, 2, 1, 0, 0, 1, 0, 1, 0, 0]).get(1), [[0, 1, "variable"]]);
    for (const data of [[0], [0,-1,1,0,0], [0,0,0,0,0], [0,2,2,0,0], [0,0,1,1,0], [2,0,1,0,0]]) {
        assert.throws(() => ranges(data), /semantic tokens/);
    }
});

test("headings and links match the published reference URLs", () => {
    const examples = new Set<string>();
    const md = renderer("guides/language-tour.md", examples);
    const input = "# A *simple* guide\n\n## A simple guide\n\n[Other](../language/async.md#top) [Sample](../../examples/transfer.zeo)";
    const html = md.render(input);
    assert.match(html, /id="a-simple-guide"/);
    assert.match(html, /id="a-simple-guide_1"/);
    assert.match(html, /href="async.html#top"/);
    assert.match(html, /href="transfer.html"/);
    assert.deepEqual([...examples], [join(root, "examples/transfer.zeo")]);
    assert.equal(md.render(input), html);
    assert.throws(() => md.render("[Outside](../../../outside.zeo)"), /Outside repository/);
});

test("site navigation, fragments and local assets resolve in the static output", () => {
    const dir = join(root, "site");
    const files = new Set(readdirSync(dir, { recursive: true }).map(file => file.replaceAll("\\", "/")));
    const errors: string[] = [];
    for (const file of files) {
        if (!/\.(html|css)$/.test(file)) continue;
        const source = readFileSync(join(dir, file), "utf8");
        const links = file.endsWith(".css")
            ? source.matchAll(/url\(\s*["']?([^"'()\s]+)["']?\s*\)/g)
            : source.matchAll(/<(?:a|link|script|img)\b[^>]*?\s(?:href|src)=["']([^"']+)["']/gi);
        for (const [, href] of links) {
            const url = new URL(href, "https://site.test/" + file);
            if (url.origin !== "https://site.test") continue;
            const path = decodeURIComponent(url.pathname.slice(1));
            const fragment = decodeURIComponent(url.hash.slice(1));
            if (!files.has(path) || (fragment && !readFileSync(join(dir, path), "utf8").includes('id="' + fragment + '"'))) {
                errors.push(file + " -> " + href);
            }
        }
    }
    assert.deepEqual(errors, []);
});

test("the generated transfer example includes semantic highlighting", () => {
    const html = readFileSync(join(root, "site/reference/transfer.html"), "utf8");
    assert.match(html, /<span class="tok-variable">job<\/span>\.<span class="tok-property">value<\/span>/);
});

test("the site build reports an unavailable server and leaves the pages intact", () => {
    const directory = mkdtempSync(join(tmpdir(), "zeo-site-test-"));
    const page = join(root, "site/reference/transfer.html");
    const original = readFileSync(page);
    try {
        const result = spawnSync(process.execPath, ["scripts/dev.ts", "site", "build", "--lsp", join(directory, "missing server")], {
            cwd: root, encoding: "utf8", timeout: 10_000,
        });
        assert.ifError(result.error);
        assert.equal(result.status, 1, result.stderr);
        assert.match(result.stderr, /^Could not launch zeo-lsp: /m);
        assert.deepEqual(readFileSync(page), original);
    } finally {
        rmSync(directory, { recursive: true, force: true });
    }
});

test("llms.txt renders a deterministic Markdown index and CLI synopsis", () => {
    const summaries = [{ slug: "sample", title: "Sample guide", summary: "A short introduction." }];
    const index = renderLlmsTxt(summaries);
    assert.equal(renderLlmsTxt(summaries), index);
    assert.match(index, /^# Zeo\n\n> Zeo is [^\n]+\n\n/);
    assert.deepEqual(index.match(/^## .+$/gm), [
        "## Self-Documenting CLI", "## Reference Guides", "## Core Pages",
    ]);
    for (const usage of [
        "zeo guide [overview|core|std|list|<topic>] [--format=human|json]",
        "zeo explain CODE|--list [--format=human|json]",
        "zeo map [SOURCE] [--pub] [--kind KIND] [--sig] [--format=human|json]",
        "zeo show [SOURCE] (SYMBOL | --symbol NAME) [--callers] [--callees] [--body] [--format=human|json]",
        "--diagnostic-format=human|compact|json",
        "ZEO_OUTPUT=human|compact|json",
    ]) assert.ok(index.includes("`" + usage + "`"), usage);
    assert.ok(index.includes("For `map` and `show`, pass `--diagnostic-format=human|compact|json`"));
    assert.ok(index.includes("\n- [Sample guide](reference/sample.html): A short introduction.\n"));
    assert.ok(index.endsWith("\n"));
});

test("the published llms.txt lists every guide and core page with valid links", () => {
    const dir = join(root, "site");
    const index = readFileSync(join(dir, "llms.txt"), "utf8").replaceAll("\r\n", "\n");
    const reference = index.split("## Reference Guides\n\n")[1].split("\n\n## Core Pages")[0];
    assert.equal(reference.split("\n").length, Object.keys(guides).length);
    for (const [slug, path] of Object.entries(guides)) {
        const title = readFileSync(join(root, "docs", path), "utf8").split(/\r?\n/, 1)[0].slice(2);
        const entry = `- [${title}](reference/${slug}.html): `;
        assert.ok(reference.split("\n").some(line => line.startsWith(entry) && line.length > entry.length), entry);
    }
    for (const command of ["guide", "explain", "map", "show"]) {
        assert.ok(index.includes("`zeo " + command + " "), command);
    }
    for (const page of ["start.html", "tour.html", "features.html", "values.html"]) {
        assert.ok(index.includes("](" + page + ")"), page);
    }
    for (const [, href] of index.matchAll(/\]\(([^)]+)\)/g)) {
        if (/^[a-z][a-z0-9+.-]*:/i.test(href)) continue;
        const [page, fragment] = href.split("#");
        const target = readFileSync(resolve(dir, page), "utf8");
        if (fragment) assert.ok(target.includes('id="' + decodeURIComponent(fragment) + '"'), href);
    }
});
