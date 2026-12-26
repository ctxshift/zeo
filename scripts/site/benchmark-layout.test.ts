import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join, posix } from "node:path";
import { test } from "node:test";
import { parseFragment, type DefaultTreeAdapterTypes } from "parse5";
import { benchmarkInputs } from "../../benchmarks/src/shared/input_identity.ts";
import { repositoryRoot } from "../../benchmarks/src/shared/paths.ts";
import { defaultHistory, loadHistory } from "../benchmarks/benchmark_history.ts";
import { repositoryFiles } from "./docs-check.ts";
import { checkDocuments } from "./docs-markup.ts";

const historyPage = "benchmarks/evidence/history.md";
const historyIndex = "benchmarks/evidence/history.jsonl";
const layout = [
    { paths: /^benchmarks\/README\.md$/, input: false },
    { paths: /^benchmarks\/docs\/.+\.md$/, input: false },
    { paths: /^benchmarks\/evidence\/(?:history\.(?:md|jsonl)|observations\/.+\.md|(?:manifests|named-reports)\/.+\.json)$/, input: false },
    { paths: /^benchmarks\/src\/[^/]+\/.+\.ts$/, input: true },
    { paths: /^benchmarks\/tests\/(?:compiler|harness)\/.+\.(?:ts|mjs)$/, input: true },
    { paths: /^benchmarks\/fixtures\/[^/]+\/([^/]+\/)*README\.md$/, input: false },
    { paths: /^benchmarks\/fixtures\/.+\.(?:ts|mts|cts|js|mjs|cjs|zeo|c|h|cc|cpp|cxx|hpp|hxx|rs|wit|patch|toml|lock|json|tsv)$/, input: true },
    { paths: /^scripts\/benchmarks\/.+\.ts$/, input: true },
];

function layoutProblems(files: ReadonlySet<string>, inputs: Readonly<Record<string, string>>) {
    const problems: string[] = [];
    for (const file of files) {
        if (!/^(?:scripts\/)?benchmarks\//.test(file)) continue;
        const rule = layout.find(rule => rule.paths.test(file));
        if (!rule) problems.push(`misplaced benchmark file: ${file}`);
        else if (rule.input && !Object.hasOwn(inputs, file)) problems.push(`benchmark input is not fingerprinted: ${file}`);
    }
    for (const input of Object.keys(inputs)) {
        if (!files.has(input) || !layout.some(rule => rule.input && rule.paths.test(input))) {
            problems.push(`unexpected benchmark fingerprint: ${input}`);
        }
    }
    return problems;
}

function* htmlPaths(node: DefaultTreeAdapterTypes.Node): Generator<{ line: number; content: string; link: boolean }> {
    if ("attrs" in node) {
        for (const { name, value } of node.attrs) {
            const link = ["href", "src", "poster", "srcset", "imagesrcset", "action", "formaction", "cite"].includes(name)
                || (node.tagName === "object" && name === "data");
            yield { line: node.sourceCodeLocation?.attrs?.[name]?.startLine ?? 1, content: value.trim(), link };
        }
    }
    if ("value" in node && node.nodeName === "#text") {
        const start = node.sourceCodeLocation?.startLine ?? 1;
        for (const [offset, content] of node.value.split("\n").entries()) yield { line: start + offset, content, link: false };
    }
    if ("content" in node && node.tagName === "template") yield* htmlPaths(node.content);
    if ("childNodes" in node) for (const child of node.childNodes) yield* htmlPaths(child);
}

function referenceProblems(files: ReadonlySet<string>, read: (file: string) => string, reports: ReadonlySet<string> = new Set()) {
    const targets = new Set(files);
    for (const file of files) {
        for (let dir = posix.dirname(file); !targets.has(dir); dir = posix.dirname(dir)) targets.add(dir);
    }
    const problems = checkDocuments(files, read, reports).problems
        .filter(({ file, message }) => file.startsWith("benchmarks/") || message.includes("benchmarks/"))
        .map(({ file, line, message }) => `${file}:${line}: ${message}`);

    // Commands and generated site code annotations also name paths outside Markdown links.
    const benchmarkPath = /(?<![\w./-])((?:\/|(?:\.\.?\/)*)(?:scripts\/)?benchmarks\/[\w-][\w./+-]*)/g;
    const localArchiveDirs = new Set(["benchmarks/evidence/reports", "benchmarks/reports"]);
    for (const file of files) {
        if (!/\.(?:md|txt|html?|[cm]?[jt]sx?|toml|ya?ml|ps1|sh|rs|zeo)$/.test(file)) continue;
        if (/^(?:benchmarks\/(?:evidence|fixtures)|docs\/archive)\//.test(file) || /(?:^|\/)tests\/|(?:^|\/)test_[^/]+\.|\.test\./.test(file)) continue;
        const source = read(file);
        const lines = /\.html?$/.test(file) ? htmlPaths(parseFragment(source, { sourceCodeLocationInfo: true }))
            : source.split("\n").map((content, index) => ({ line: index + 1, content, link: false }));
        for (const { line, content, link } of lines) {
            const normalized = content.replace(/\\+/g, "/");
            if (file === "scripts/benchmarks/run_benchmark.ts") {
                for (const [, path] of normalized.matchAll(/["']((?:src|fixtures)\/[\w./+-]+)["']/g)) {
                    if (!targets.has("benchmarks/" + path)) problems.push(`${file}:${line}: missing benchmark path benchmarks/${path}`);
                }
            }
            for (const [, reference] of normalized.matchAll(benchmarkPath)) {
                const relative = reference.startsWith(".") || (link && !reference.startsWith("/"));
                const target = posix.join(relative ? posix.dirname(file) : ".", reference).replace(/[/.]+$/, "");
                if (targets.has(target)) continue;
                if (file === "benchmarks/docs/methodology.md" && localArchiveDirs.has(target)) continue;
                problems.push(`${file}:${line}: missing benchmark path ${target}`);
            }
        }
    }
    return [...new Set(problems)];
}

function checkHistory(entries: ReturnType<typeof loadHistory>) {
    const reports = new Set<string>();
    const problems: string[] = [];
    for (const entry of entries) {
        const hash = entry.report_sha256;
        const path = entry.report;
        if (typeof hash !== "string" || !/^[a-f0-9]{64}$/.test(hash) || path !== `reports/${hash}.json`) {
            problems.push(`${historyIndex}: invalid content-addressed report ${path}`);
        } else if (reports.has(path)) {
            problems.push(`${historyIndex}: duplicate report ${path}`);
        } else {
            reports.add(path);
        }
    }
    return { reports, problems };
}

test("working tree benchmark layout, inputs and consumers agree", () => {
    const files = repositoryFiles(repositoryRoot);
    const read = (file: string) => readFileSync(join(repositoryRoot, file), "utf8");
    const history = loadHistory(defaultHistory);
    const { reports, problems } = checkHistory(history);
    assert.ok(history.length, `${historyIndex} has no entries`);
    assert.deepEqual([
        ...layoutProblems(files, benchmarkInputs()),
        ...referenceProblems(files, read, reports),
        ...problems,
    ], []);
});

test("reports, runners and fixtures belong in their own directories", () => {
    const misplaced = ["benchmarks/run.ts", "benchmarks/docs/data.json", "benchmarks/src/sample.ts",
        "benchmarks/evidence/reports/raw.json", "benchmarks/evidence/named-reports/run.ts",
        "benchmarks/tests/harness/result.json"];
    const files = new Set(["benchmarks/src/build/run.ts", "benchmarks/evidence/named-reports/linux/run.json", ...misplaced]);
    assert.deepEqual(layoutProblems(files, { "benchmarks/src/build/run.ts": "digest" }),
        misplaced.map(file => `misplaced benchmark file: ${file}`));
});

test("nested workload inputs must appear in the benchmark inventory", () => {
    const input = "benchmarks/fixtures/build/dependency/src/main.zeo";
    const files = new Set([input]);
    assert.deepEqual(layoutProblems(files, { [input]: "digest" }), []);
    assert.deepEqual(layoutProblems(files, {}), [`benchmark input is not fingerprinted: ${input}`]);
});

test("renamed benchmark paths in commands and generated site text are reported", () => {
    const files = new Map([
        [".mise.toml", 'run = "node benchmarks/run.ts --output artifacts/benchmarks/lsp"'],
        ["scripts/dev.ts", 'await import("./benchmarks/deleted.ts");'],
        ["site/reference/toolchain.html", "<code>benchmarks/optimizer-quality.md</code>"],
        ["site/reference/build.html", '<a href="../../benchmarks/compilation.md">Compilation</a>'],
        ["scripts/benchmarks/run_benchmark.ts", 'const runners = ["src/build/deleted.ts", "src/build/run.ts", "fixtures/build"];'],
        ["benchmarks/src/build/run.ts", ""],
        ["benchmarks/fixtures/build/fixture.json", "{}"],
        ["scripts/check.ps1", "node benchmarks\\src\\missing.ts"],
        ["site/reference/link.html", '<a href="benchmarks/docs/current.md">Wrong base</a>'],
        ["site/bare.html", '<a href=benchmarks/docs/current.md>Wrong base</a>'],
        ["site/wrapped.html", '<a href=\nbenchmarks/docs/current.md>Wrong base</a>'],
        ["site/valid.html", '<a href=\n../benchmarks/docs/current.md>Valid</a>'],
        ["site/llms.txt", "See `benchmarks/docs/current.md` for details."],
        ["benchmarks/docs/current.md", "# Current suite"],
    ]);
    assert.deepEqual(referenceProblems(new Set(files.keys()), file => files.get(file)!), [
        ".mise.toml:1: missing benchmark path benchmarks/run.ts",
        "scripts/dev.ts:1: missing benchmark path scripts/benchmarks/deleted.ts",
        "site/reference/toolchain.html:1: missing benchmark path benchmarks/optimizer-quality.md",
        "site/reference/build.html:1: missing benchmark path benchmarks/compilation.md",
        "scripts/benchmarks/run_benchmark.ts:1: missing benchmark path benchmarks/src/build/deleted.ts",
        "scripts/check.ps1:1: missing benchmark path benchmarks/src/missing.ts",
        "site/reference/link.html:1: missing benchmark path site/reference/benchmarks/docs/current.md",
        "site/bare.html:1: missing benchmark path site/benchmarks/docs/current.md",
        "site/wrapped.html:1: missing benchmark path site/benchmarks/docs/current.md",
    ]);
});

test("HTML attributes and template contents retain their path bases", () => {
    const files = new Set(["site/page.html", "benchmarks/docs/current.md"]);
    const check = (html: string) => referenceProblems(files, file => file === "site/page.html" ? html : "");
    for (const element of [
        '<img srcset="other.png 1x, PATH 2x">',
        '<object data="PATH"></object>',
        '<template><template><a href="PATH">link</a></template></template>',
    ]) {
        assert.deepEqual(check(element.replace("PATH", "../benchmarks/docs/current.md")), []);
        assert.deepEqual(check(element.replace("PATH", "benchmarks/docs/current.md")), [
            "site/page.html:1: missing benchmark path site/benchmarks/docs/current.md",
        ]);
    }
    assert.deepEqual(check('<template><code data-command="node benchmarks/deleted.ts"></code></template>'), [
        "site/page.html:1: missing benchmark path benchmarks/deleted.ts",
    ]);
});

test("evidence links resolve even when ignored archives are absent", () => {
    const hash = "a".repeat(64);
    const report = `reports/${hash}.json`;
    const unindexed = `reports/${"b".repeat(64)}.json`;
    const entries = [{ report, report_sha256: hash }];
    const { reports } = checkHistory(entries);
    const check = (page: string) => referenceProblems(new Set([historyPage]), () => page, reports);
    assert.deepEqual(check(`[archive](${report}) [legacy](../${report}) [alias][raw]\n\n[raw]: <./${report}>`), []);
    for (const page of [
        `[archive](./${unindexed})`, `[archive](../reports/./${"b".repeat(64)}.json)`,
        `[archive](<./${unindexed}>)`, `[archive][raw]\n\n[raw]: ${unindexed}`,
    ]) {
        const problems = check(page);
        assert.equal(problems.length, 1);
        assert.match(problems[0], /report has no history entry/);
    }
    const present = new Set([historyPage, `benchmarks/evidence/${report}`]);
    for (const index of [undefined, reports]) {
        const { problems } = checkDocuments(present, () => `[archive](${report}#L1)`, index);
        assert.ok(problems.some(problem => problem.file === historyPage && problem.message.includes("code line links")));
    }
    assert.deepEqual(checkHistory([{ report: unindexed, report_sha256: hash }]).problems, [
        `${historyIndex}: invalid content-addressed report ${unindexed}`,
    ]);

    const files = new Map([
        ["benchmarks/evidence/observations/smoke.md", "[baseline](../named-reports/moved.json)"],
        [historyPage, `[archive](${report})`],
    ]);
    assert.deepEqual(referenceProblems(new Set(files.keys()), file => files.get(file)!, reports), [
        'benchmarks/evidence/observations/smoke.md:1: link "../named-reports/moved.json": missing repository path benchmarks/evidence/named-reports/moved.json',
    ]);
});
