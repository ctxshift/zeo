import assert from "node:assert/strict";
import { test } from "node:test";
import { checkDocuments } from "./docs-markup.ts";

const accepted = `---
status: accepted
---

# Keep the boundary explicit

## Context

Callers need a stable interface.

## Decision

Validate both sides of the boundary.

## Consequences

Changes inside the boundary can remain private.
`;

function check(fixtures: Record<string, string>) {
    const files: Record<string, string> = { "docs/adrs/0001-keep-the-boundary.md": accepted, ...fixtures };
    return checkDocuments(new Set(Object.keys(files)), file => files[file]);
}

test("rejects delivery history split by inline formatting", () => {
    for (const phrase of ["**Merged** #123", "Merged **#123**", "Merged\n#123"]) {
        const result = check({ "docs/adrs/0002-formatted.md": accepted + "\n\n" + phrase });
        assert.equal(result.problems.length, 1, phrase);
        assert.match(result.problems[0].message, /pull request reference/);
    }
});

test("rejects GitLab snippets in decisions and Gist line links in guides and research", () => {
    const gist = "[line](https://gist.github.com/sample/abcd#file-main-rs-L12)";
    const result = check({
        "docs/adrs/0002-code.md": accepted + "\n\n[snippet](https://gitlab.com/example/project/-/snippets/123)",
        "docs/guides/guide.md": gist,
        "docs/research/study.md": gist,
    });
    assert.equal(result.problems.length, 3);
    assert.match(result.problems[0].message, /ADR links/);
    assert.ok(result.problems.slice(1).every(problem => problem.message.includes("code line links")));
});

test("accepts relative and root paths, reference links, headings and explicit anchors", () => {
    const result = check({
        "README.md": [
            "# Overview", "[Intro][guide]", "", "[guide]: docs/Guide%20Page.md?view=plain#use-it--now", "",
            "[Second heading](/docs/Guide%20Page.md#use-it--now-1)",
            "[Setext heading](docs/Guide%20Page.md#café)", "[HTML id](docs/tutorial.html#inputs)",
            "[Named anchor](docs/Guide%20Page.md#manual)", "", "[Markdown image]: assets/icon.svg", "",
            "![Image][Markdown image]", "[Decision](docs/adrs/0001-keep-the-boundary.md#decision)",
            "[Folder](docs/)", "[Folder readme](docs/#topic-index)", "[External](https://example.invalid/no-check)",
            "`repo:examples/app.zeo`", "```md", "[sample](nonexistent.md)", "```",
        ].join("\n"),
        "docs/README.md": "# Topic index\n",
        "docs/Guide Page.md": "# Use *it* & `now`\n\n## Use it & now\n\nCafé\n----\n\n<a name=\"manual\"></a>\n",
        "docs/tutorial.html": '<h2 id="inputs">Inputs</h2><a href="../README.md#overview">Overview</a>',
        "assets/icon.svg": "", "examples/app.zeo": "",
    });
    assert.deepEqual(result.problems, []);
    assert.equal(result.documents, 5);
    assert.equal(result.adrs, 1);
});

test("checks destinations from reference definitions and requires repo references to name a file", () => {
    const result = check({
        "README.md": "[Guide][guide]\n\n[guide]: docs/missing.md\n\n`repo:examples/foo.zeo`\n",
        "examples/foo.zeo/readme.txt": "Details",
    });
    assert.deepEqual(result.problems.map(problem => problem.message), [
        'link "docs/missing.md": missing repository path docs/missing.md',
        'file reference "examples/foo.zeo": expected a file but found directory examples/foo.zeo',
    ]);
});

test("rejects broken local links, paths, anchors, HTML and file references", () => {
    const result = check({
        "README.md": [
            "[gone](gone.md)", "[wrong case](docs/guide.md)", "[wrong anchor](docs/Guide.md#hello-world)",
            "[escape](%2e%2e/outside.md)", "[bad URL](bogus%ZZ.md)", "[absolute](file:///somewhere)", "[drive](C:/somewhere)",
            "![missing image](image.svg)", "`repo:examples/missing.zeo`", '[Tutorial](docs/tutorial.html#missing)',
        ].join("\n\n"),
        "docs/Guide.md": "## Hello *there*\n",
        "docs/tutorial.html": '<p id="present"><img src="missing.png"></p>',
    });
    assert.deepEqual(result.problems.map(({ file, line, message }) => [file, line, message]), [
        ["README.md", 1, 'link "gone.md": missing repository path gone.md'],
        ["README.md", 3, 'link "docs/guide.md": missing repository path docs/guide.md'],
        ["README.md", 5, 'link "docs/Guide.md#hello-world": missing anchor #hello-world in docs/Guide.md'],
        ["README.md", 7, 'link "%2e%2e/outside.md": path leaves the repository'],
        ["README.md", 9, 'link "bogus%25ZZ.md": missing repository path bogus%ZZ.md'],
        ["README.md", 11, 'link "file:///somewhere": use a repository path'],
        ["README.md", 13, 'link "C:/somewhere": use a repository path'],
        ["README.md", 15, 'link "image.svg": missing repository path image.svg'],
        ["README.md", 17, 'file reference "examples/missing.zeo": missing repository path examples/missing.zeo'],
        ["README.md", 19, 'link "docs/tutorial.html#missing": missing anchor #missing in docs/tutorial.html'],
        ["docs/tutorial.html", 1, 'link "missing.png": missing repository path docs/missing.png'],
    ]);
});

test("permits only the generated benchmark history's optional raw report links", () => {
    const report = `reports/${"a1".repeat(32)}.json`;
    const result = check({
        "benchmarks/evidence/history.md": [
            `[Raw report](${report})`, `[Legacy raw report](../${report})`,
            "[Named report](named-reports/baseline.json)", "[Malformed raw path](reports/short.json)",
            `\`repo:benchmarks/evidence/${report}\``,
        ].join("\n\n"),
        "benchmarks/evidence/guide.md": `[Raw report](${report})`,
        "benchmarks/history.md": `[Raw report](${report})`,
    });
    assert.deepEqual(result.problems.map(problem => [problem.file, problem.line]), [
        ["benchmarks/evidence/history.md", 5], ["benchmarks/evidence/history.md", 7],
        ["benchmarks/evidence/history.md", 9], ["benchmarks/evidence/guide.md", 1], ["benchmarks/history.md", 1],
    ]);
});

test("rejects invalid ADR placement, numbering, sections and delivery metadata", () => {
    const result = check({
        "docs/adr/0004-old-location.md": accepted,
        "docs/adrs/0001-reused-number.md": accepted,
        "docs/adrs/2-invalid-slug.md": accepted,
        "docs/adrs/0003-wrong-shape.md": accepted.replace("status: accepted", "status: proposed\ndate: 2020-01-02")
            .replace("## Decision", "## Implementation").replace("Changes inside the boundary can remain private.", ""),
        "docs/adrs/0005-history.md": accepted + "\n### Migration\n\nOn May 3, 2020, PR #12 shipped commit `a2b3c4d` for zeo-42.\n",
    });
    const messages = result.problems.map(({ message }) => message);
    assert.equal(messages.length, 12, messages.join("\n"));
    for (const expected of ["move ADRs", "already used", "filename", "front matter", "in order", "is empty",
        "delivery history", "date (2020-01-02)", "date (May 3, 2020)", "pull request reference", "tracker reference", "commit hash"]) {
        assert.ok(messages.some(message => message.includes(expected)), expected);
    }
});

test("requires top-level ADR sections with content and recognizes rendered history headings", () => {
    const result = check({
        "docs/adrs/0002-empty.md": accepted.replace("Callers need a stable interface.", "```\n\n```"),
        "docs/adrs/0003-quoted.md": accepted.replace("## Decision", "> ## Decision"),
        "docs/adrs/0004-history.md": accepted + "\n### Change log\n\nMerged #123 on 21 February 2026.\n\n### **History**\n",
        "docs/adrs/0005-quoted-control.md": accepted.replace("Callers need a stable interface.", "> ## Decision\n>\n> This block quotes an earlier design."),
    });
    assert.deepEqual(result.problems.map(({ file, message }) => [file, message]), [
        ["docs/adrs/0002-empty.md", "ADR section 'Context' is empty"],
        ["docs/adrs/0003-quoted.md", "ADR requires a title followed by Context, Decision, and Consequences in order"],
        ["docs/adrs/0004-history.md", "ADR contains a delivery history or migration heading"],
        ["docs/adrs/0004-history.md", "ADR contains a delivery history or migration heading"],
        ["docs/adrs/0004-history.md", "ADR contains a date (21 February 2026)"],
        ["docs/adrs/0004-history.md", "ADR contains a pull request reference (Merged #123)"],
    ]);
});

test("ADRs link to prose and diagrams and reject local and external source destinations", () => {
    const source = [
        "[Local source](../../compiler/src/check.zeo)", "[Source directory](/compiler/src/)",
        "[Reference style][implementation]", '<a href="../../compiler/src/check.zeo">HTML source</a>',
        "`repo:compiler/src/check.zeo`", "[Source](https://github.com/example/project/blob/main/src/lib.rs)",
        "[Source tree](https://gitlab.com/example/project/-/tree/main/src)",
        "[Raw source](https://raw.githubusercontent.com/example/project/main/Makefile)",
        "[Download](https://example.org/releases/parser.c)", "[Explicit code path](repo:compiler/src/check.zeo)",
        "[Template](../../compiler/src/template.html)",
        "[Guide](../../compiler/README.md)", "[Docs folder](../language/)", "[HTML guide](../guide.html)",
        "![Boundary](../../assets/boundary.svg)", "[Specification](https://www.rfc-editor.org/rfc/rfc9110.html)",
        "[Project explanation](https://github.com/example/project/blob/main/README)",
        "[Project HTML guide](https://github.com/example/project/blob/main/docs/guide.html)",
        "[Documentation file]", "`repo:docs/guide.html`", "[Decision](#decision)",
        "[implementation]: ../../compiler/src/check.zeo", "[documentation file]: ../guide.html",
    ];
    const result = check({
        "docs/adrs/0002-source.md": accepted + "\n" + source.join("\n\n"),
        "compiler/src/check.zeo": "", "compiler/src/template.html": "", "compiler/README.md": "# Compiler guide",
        "docs/language/README.md": "# Language",
        "docs/guide.html": "<h1>Guide</h1>", "assets/boundary.svg": "",
    });
    assert.equal(result.problems.length, 11, result.problems.map(problem => problem.message).join("\n"));
    assert.ok(result.problems.every(problem => problem.message.includes("ADR links must point to documentation")));
});

test("code line citations require an immutable third-party revision in research", () => {
    const hash = "1234abcd".repeat(5);
    const thirdParty = `https://github.com/example/project/blob/${hash}/src/lib.rs#L15-L20`;
    const moving = "https://github.com/example/project/blob/main/src/lib.rs#L15";
    const firstParty = `https://github.com/ctxshift/zeo/blob/${hash}/src/lib.rs#L15`;
    const gitlab = `https://gitlab.com/example/project/-/blob/${hash}/example.zeo#L15-20`;
    const bitbucket = "https://bitbucket.org/example/project/src/main/example.zeo#lines-15:20";
    const result = check({
        "docs/guide.md": `[Local](../src/lib.rs#L4)\n\n[Pinned outside research](${thirdParty})\n\n[Heading](#l15)\n\n## L15\n`,
        "docs/research/evidence.md": [
            `[Pinned](${thirdParty})`, `[Pinned GitLab](${gitlab})`, `[Moving](${moving})`, `[First party](${firstParty})`,
            `[Bitbucket](${bitbucket})`, "[Local](../../src/lib.rs#line-4)", "[No line](../../src/lib.rs)",
        ].join("\n\n"),
        "docs/archive/past.md": `[Old citation](${moving})`, "src/lib.rs": "",
    });
    assert.deepEqual(result.problems.map(({ file, line }) => [file, line]), [
        ["docs/guide.md", 1], ["docs/guide.md", 3], ["docs/research/evidence.md", 5],
        ["docs/research/evidence.md", 7], ["docs/research/evidence.md", 9], ["docs/research/evidence.md", 11],
    ]);
    assert.ok(result.problems.every(problem => problem.message.includes("code line links")));
});

test("discovers explicit example outcomes and rejects malformed and empty annotations", () => {
    const source = "fn main() -> i32 { return 0; }";
    const snippets = ["zeo", "zeo check", "zeo run 9", "zeo reject E0302 live borrow", "zeo run 126", "zeo reject E0302"];
    const data = snippets.map(info => `\`\`\`${info}\n${source}\n\`\`\`\n`).join("\n") + "\n```zeo check\n```";
    const result = check({ "docs/guide.md": data });
    assert.deepEqual(result.examples, [
        { file: "docs/guide.md", line: 5, code: source + "\n", mode: "check" },
        { file: "docs/guide.md", line: 9, code: source + "\n", mode: "run", exit: 9 },
        { file: "docs/guide.md", line: 13, code: source + "\n", mode: "reject", diagnostic: "E0302", message: "live borrow" },
    ]);
    assert.deepEqual(result.problems.map(problem => problem.line), [17, 21, 25]);
    assert.ok(result.problems.every(problem => problem.message.startsWith("invalid Zeo example")));
});
