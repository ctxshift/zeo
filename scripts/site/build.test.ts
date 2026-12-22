import { strict as assert } from "node:assert";
import { test } from "node:test";
import { readFileSync, readdirSync } from "node:fs";
import { join, resolve } from "node:path";
import { renderer } from "./build.ts";
import { root } from "../cli/runtime.ts";

test("headings and links match the published reference URLs", () => {
    const examples = new Set<string>();
    const md = renderer(examples);
    const input = "# A *simple* guide\n\n## A simple guide\n\n[Other](async.md#top) [Sample](../examples/transfer.zeo)";
    const html = md.render(input);
    assert.match(html, /id="a-simple-guide"/);
    assert.match(html, /id="a-simple-guide_1"/);
    assert.match(html, /href="async.html#top"/);
    assert.match(html, /href="transfer.html"/);
    assert.deepEqual([...examples], [join(root, "examples/transfer.zeo")]);
    assert.equal(md.render(input), html);
    assert.throws(() => md.render("[Outside](../../outside.zeo)"), /Outside repository/);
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
