import { strict as assert } from "node:assert";
import { test } from "node:test";
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { guides, renderer, renderLlmsTxt } from "./build.ts";
import { root } from "../cli/runtime.ts";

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

test("local reference links resolve to a page and an existing fragment", () => {
    const dir = join(root, "site/reference");
    const errors: string[] = [];
    for (const file of readdirSync(dir).filter(name => name.endsWith(".html"))) {
        const html = readFileSync(join(dir, file), "utf8");
        for (const [, href] of html.matchAll(/<a [^>]*href="([^"]+)"/g)) {
            if (/^([a-z]+:|\/)/i.test(href)) continue;
            const [page, fragment] = href.split("#");
            const target = readFileSync(resolve(dir, page || file), "utf8");
            if (fragment && !target.includes('id="' + decodeURIComponent(fragment) + '"')) errors.push(file + " -> " + href);
        }
    }
    assert.deepEqual(errors, []);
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
