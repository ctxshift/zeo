import GithubSlugger from "github-slugger";
import MarkdownIt from "markdown-it";
import type Token from "markdown-it/lib/token.mjs";
import { parseFragment, type DefaultTreeAdapterTypes } from "parse5";
import { posix as path } from "node:path";

type Location = { file: string; line: number };
type Reference = Location & { target: string; kind: "link" | "file reference" };
export type Problem = Location & { message: string };
type ExampleMode = { mode: "check" } | { mode: "run"; exit: number } | { mode: "reject"; diagnostic: string; message: string };
export type Example = Location & { code: string } & ExampleMode;
type Document = { anchors: Set<string>; references: Reference[]; examples: Example[] };
type HtmlNode = DefaultTreeAdapterTypes.Node;

const markdown = new MarkdownIt({ html: true });
// Parse file: links too so that the checker can reject them explicitly.
markdown.validateLink = () => true;
const adrDirectory = "docs/adrs";
const markdownFile = /\.md$/i;
const htmlFile = /\.html?$/i;
const proseFile = /(?:^|\/)(?:README|CONTRIBUTING|CHANGELOG|LICENSE|NOTICE)$|\.(?:md|markdown|mdx|rst|adoc|txt|pdf|svg|png|jpe?g|gif|webp|avif|ico|drawio|mmd|mermaid)$/i;
const sourceFile = /(?:^|\/)(?:Makefile|Dockerfile|CMakeLists\.txt)$|\.(?:zeo|rs|c|h|cc|cpp|cxx|hh|hpp|zig|go|py|js|jsx|ts|tsx|mjs|cjs|kt|java|cs|swift|lua|rb|scm|sh|ps1|bat|cmd|cmake|toml|yaml|yml|wat|wit|nim|d|k|lean|hs|asm|s|sql|ipynb)$/i;
const codeLine = /^(?:l\d+(?:c\d+)?(?:-l?\d+(?:c\d+)?)?|(?:lines?[-_=]?|n)?\d+(?:[-:]\d+)?)$/i;
const fullRevision = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/i;

function isCodeFile(file: string) {
    return sourceFile.test(file) || !(proseFile.test(file) || (htmlFile.test(file) && /(?:^|\/)(?:docs|documentation|site)\//i.test(file)));
}

// Source views expose a file path and revision separately. A version-looking tag can move.
const sourceViews: Record<string, RegExp | undefined> = {
    "github.com": /^\/([^/]+)\/[^/]+\/(?:blob|raw|blame)\/([^/]+)\/(.+)$/,
    "raw.githubusercontent.com": /^\/([^/]+)\/[^/]+\/([^/]+)\/(.+)$/,
    "gitlab.com": /^\/([^/]+)\/(?:[^/]+\/)+-\/(?:blob|raw|blame)\/([^/]+)\/(.+)$/,
    "bitbucket.org": /^\/([^/]+)\/[^/]+\/src\/([^/]+)\/(.+)$/,
    "codeberg.org": /^\/([^/]+)\/[^/]+\/(?:src|raw|blame)\/commit\/([^/]+)\/(.+)$/,
};

function externalSource(url: URL, pathname: string) {
    const { hostname } = url;
    const view = Object.hasOwn(sourceViews, hostname) ? sourceViews[hostname]?.exec(pathname) : undefined;
    if (view) {
        const [, owner, revision, file] = view;
        return { code: isCodeFile(file), lineAddressable: true,
            pinnedThirdParty: owner.toLowerCase() !== "ctxshift" && fullRevision.test(revision) };
    }
    const forge = Object.hasOwn(sourceViews, hostname);
    const code = sourceFile.test(pathname) || url.protocol === "git:" || hostname === "gist.github.com"
        || (hostname === "gitlab.com" && /\/-\/snippets\/\d+/.test(pathname))
        || (forge && (/^\/[^/]+\/[^/]+\/?$/.test(pathname) || /\/(?:tree|src|raw|blame|commit)\//.test(pathname)))
        || /\.git(?:\/|$)|\/\+(?:\/|$)/.test(pathname);
    return { code, lineAddressable: code, pinnedThirdParty: false };
}

function htmlMarkup(document: Document, source: string, file: string, line: number) {
    const visit = (node: HtmlNode) => {
        if ("attrs" in node) {
            for (const { name, value } of node.attrs) {
                if (name === "id" || (name === "name" && node.tagName === "a")) document.anchors.add(value);
                if (name === "href" || name === "src" || name === "poster") {
                    const offset = node.sourceCodeLocation?.attrs?.[name]?.startLine ?? 1;
                    document.references.push({ file, line: line + offset - 1, target: value, kind: "link" });
                }
            }
        }
        if ("childNodes" in node) node.childNodes.forEach(visit);
    };
    visit(parseFragment(source, { sourceCodeLocationInfo: true }));
}

function inlineText(tokens: Token[]): string {
    return tokens.map(token => {
        if (token.children) return inlineText(token.children);
        if (token.type === "softbreak" || token.type === "hardbreak") return " ";
        return token.type === "html_inline" ? "" : token.content;
    }).join("");
}

function exampleInfo(info: string): ExampleMode | undefined {
    if (info === "check") return { mode: "check" };
    const run = /^run (0|[1-9][0-9]*)$/.exec(info);
    if (run && Number(run[1]) <= 125) return { mode: "run", exit: Number(run[1]) };
    const reject = /^reject (E\d{4}) (\S.*)$/.exec(info);
    if (reject) return { mode: "reject", diagnostic: reject[1], message: reject[2] };
}

const month = "(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:tember)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)";
const date = new RegExp(String.raw`\b(?:\d{4}[-/]\d{1,2}[-/]\d{1,2}|${month}\.?\s+\d{1,2},\s+\d{4}|\d{1,2}\s+${month}\.?\s+\d{4})\b`, "i");
const history = [
    [date, "date"],
    [/\bzeo-\d+\b|\b(?:issue|ticket)\s*#\d+|github\.com\/[^/\s]+\/[^/\s]+\/issues\/\d+/i, "tracker reference"],
    [/\b(?:PRs?|pull requests?)\s*#?\d+|\bmerged\s+#\d+|github\.com\/[^/\s]+\/[^/\s]+\/pull\/\d+/i, "pull request reference"],
    [/\b(?=[a-f0-9]{7,40}\b)(?=[a-f0-9]*\d)(?=[a-f0-9]*[a-f])[a-f0-9]{7,40}\b|\bcommit\s+`?[a-f0-9]{7,40}\b|\/commit\/[a-f0-9]{7,40}\b/i, "commit hash"],
] as const;

function checkAdr(file: string, source: string, frontMatter: string, tokens: Token[], problems: Problem[]) {
    const report = (line: number, message: string) => problems.push({ file, line, message });
    if (frontMatter.trimEnd() !== "---\nstatus: accepted\n---") {
        report(1, "ADR front matter must contain only 'status: accepted'");
    }
    const headings = tokens.flatMap((token, index) => token.type === "heading_open"
        ? [{ tag: token.tag, topLevel: token.level === 0, title: inlineText(tokens[index + 1].children!).trim().replace(/\s+/g, " "),
            index, line: token.map![0] + 1 }]
        : []);
    const major = headings.filter(heading => heading.topLevel && (heading.tag === "h1" || heading.tag === "h2"));
    if (major.length !== 4 || major[0].tag !== "h1" || major[0].index !== 0 || !major[0].title || major[1].index !== 3
        || !["Context", "Decision", "Consequences"].every((title, index) =>
            major[index + 1].tag === "h2" && major[index + 1].title === title)) {
        report(1, "ADR requires a title followed by Context, Decision, and Consequences in order");
    }
    for (const [index, heading] of major.entries()) {
        if (heading.tag === "h1") continue;
        const body = tokens.slice(heading.index + 3, major[index + 1]?.index);
        if (!body.some((token, index) => {
            if (token.type === "inline" && body[index - 1]?.type !== "heading_open") return inlineText(token.children!).trim();
            return (token.type === "fence" || token.type === "code_block") && token.content.trim();
        })) {
            report(heading.line, `ADR section '${heading.title}' is empty`);
        }
    }
    for (const heading of headings) {
        if (/^(?:(?:implementation|delivery|release|migration|revision|change)\s+)?(?:history|change\s*log|timeline|migration(?: plan| log)?)\b/i.test(heading.title)) {
            report(heading.line, "ADR contains a delivery history or migration heading");
        }
    }
    const lines = source.split("\n");
    for (const [index, line] of lines.entries()) {
        for (const [pattern, label] of history) {
            const match = pattern.exec(line);
            if (match) report(index + 1, `ADR contains a ${label} (${match[0]})`);
        }
    }
    for (const token of tokens) {
        if (token.type !== "inline" || !token.children || !token.map) continue;
        const [start, end] = token.map;
        const rendered = inlineText(token.children);
        for (const [pattern, label] of history) {
            const match = pattern.exec(rendered);
            if (match && !lines.slice(start, end).some(line => pattern.test(line))) {
                report(start + 1, `ADR contains a ${label} (${match[0]})`);
            }
        }
    }
}

function parseDocument(file: string, source: string, problems: Problem[]): Document {
    const document: Document = { anchors: new Set(), references: [], examples: [] };
    if (htmlFile.test(file)) {
        htmlMarkup(document, source, file, 1);
        return document;
    }
    const frontMatter = /^---\n(?=[a-z_][\w-]*\s*:)[\s\S]*?\n---(?:\n|$)/i.exec(source)?.[0] ?? "";
    const tokens = markdown.parse(frontMatter.replace(/[^\n]/g, " ") + source.slice(frontMatter.length), {});
    if (file.startsWith(`${adrDirectory}/`)) checkAdr(file, source, frontMatter, tokens, problems);
    const slugger = new GithubSlugger();
    for (const [index, token] of tokens.entries()) {
        const line = (token.map?.[0] ?? 0) + 1;
        if (token.type === "heading_open") document.anchors.add(slugger.slug(inlineText(tokens[index + 1].children!)));
        if (token.type === "html_block") htmlMarkup(document, token.content, file, line);
        if (token.type === "fence") {
            const marked = /^zeo\s+(.+)$/.exec(token.info.trim());
            if (marked) {
                const example = exampleInfo(marked[1]);
                if (!example || !token.content.trim()) {
                    problems.push({ file, line, message: "invalid Zeo example, expected 'zeo check', 'zeo run EXIT', or 'zeo reject CODE MESSAGE' with source" });
                } else {
                    document.examples.push({ file, line, code: token.content, ...example });
                }
            }
        }
        for (const child of token.children ?? []) {
            const target = child.attrGet("href") ?? child.attrGet("src");
            if (target !== null) document.references.push({ file, line, target, kind: "link" });
            if (child.type === "html_inline") htmlMarkup(document, child.content, file, line);
            if (child.type === "code_inline" && child.content.startsWith("repo:")) {
                document.references.push({ file, line, target: child.content.slice(5), kind: "file reference" });
            }
        }
    }
    return document;
}

export function checkDocuments(files: ReadonlySet<string>, read: (file: string) => string, indexedReports?: ReadonlySet<string>) {
    const problems: Problem[] = [];
    const documents = new Map<string, Document>();
    const htmlTargets = new Map<string, Set<string>>();
    const directories = new Set(["."]);
    const sourceDirectories = new Set<string>();
    const adrNumbers = new Map<string, string>();
    for (const file of files) {
        for (let dir = path.dirname(file); !directories.has(dir); dir = path.dirname(dir)) directories.add(dir);
        if (sourceFile.test(file) || (!file.startsWith("docs/") && isCodeFile(file))) {
            for (let dir = path.dirname(file); !sourceDirectories.has(dir); dir = path.dirname(dir)) sourceDirectories.add(dir);
        }
        if (!markdownFile.test(file) && !(file.startsWith("docs/") && htmlFile.test(file))) continue;
        if (file.startsWith(`${adrDirectory}/`) && markdownFile.test(file)) {
            const id = /^(\d{4})-[a-z0-9]+(?:-[a-z0-9]+)*\.md$/.exec(file.slice(adrDirectory.length + 1))?.[1];
            if (!id) problems.push({ file, line: 1, message: "ADR filename must be NNNN-descriptive-slug.md directly in docs/adrs" });
            else if (adrNumbers.has(id)) problems.push({ file, line: 1, message: `ADR number ${id} is already used by ${adrNumbers.get(id)}` });
            else adrNumbers.set(id, file);
        }
        documents.set(file, parseDocument(file, read(file).replace(/\r\n?/g, "\n"), problems));
    }
    if (directories.has("docs/adr")) problems.push({ file: "docs/adr", line: 1, message: "move ADRs to docs/adrs" });
    if (adrNumbers.size === 0) problems.push({ file: adrDirectory, line: 1, message: "no numbered ADRs found" });

    function checkReference({ file, line, target, kind }: Reference) {
        if (kind === "link" && target.startsWith("repo:")) {
            kind = "file reference";
            target = target.slice(5);
        }
        const fail = (reason: string) => problems.push({ file, line, message: `${kind} ${JSON.stringify(target)}: ${reason}` });
        const adr = file.startsWith(`${adrDirectory}/`);
        const checkLine = !file.startsWith("docs/archive/");
        const codeLink = "ADR links must point to documentation, diagrams or other prose";
        const lineLink = "code line links require a pinned third-party citation in docs/research";
        if (/^file:|^[a-z]:(?:\/|\\|%5c)/i.test(target)) return fail("use a repository path");
        if (kind === "link" && /^(?:\/\/|[a-z][a-z+\d.-]*:)/i.test(target)) {
            if (!/^(?:\/\/|https?:|git:)/i.test(target)) return;
            try {
                const url = new URL(target, "https://example.invalid");
                const source = externalSource(url, decodeURIComponent(url.pathname));
                const fragment = decodeURIComponent(url.hash.slice(1));
                if (adr && source.code) return fail(codeLink);
                const location = url.hostname === "gist.github.com" ? fragment.replace(/^file-.+-(?=L\d)/i, "") : fragment;
                if (checkLine && source.lineAddressable && codeLine.test(location)
                    && !(file.startsWith("docs/research/") && source.pinnedThirdParty)) return fail(lineLink);
            } catch {
                return fail("invalid external URL");
            }
            return;
        }
        const [destination, rawFragment] = target.split(/#(.*)/s, 2);
        let pathname: string;
        let fragment: string | undefined;
        try {
            pathname = decodeURIComponent(destination.split("?", 1)[0]);
            fragment = rawFragment && decodeURIComponent(rawFragment);
        } catch {
            return fail("invalid URL escaping");
        }
        if (/[\\\x00]/.test(pathname) || (kind === "file reference" && !pathname)) return fail("use a repository path");
        const rootRelative = pathname.startsWith("/") || kind === "file reference";
        const resolved = pathname ? path.join(rootRelative ? "." : path.dirname(file), pathname.replace(/^\/+/, "")).replace(/\/$/, "") : file;
        if (resolved === ".." || resolved.startsWith("../")) return fail("path leaves the repository");
        if (kind === "link" && file === "benchmarks/evidence/history.md") {
            const archive = resolved.match(/^benchmarks\/(?:evidence\/)?(reports\/[a-f0-9]{64}\.json)$/);
            if (archive) {
                if (indexedReports && !indexedReports.has(archive[1])) return fail("report has no history entry");
                if (!files.has(resolved) && !directories.has(resolved)) return;
            }
        }
        if (!files.has(resolved) && !directories.has(resolved)) {
            return fail(`missing repository path ${resolved}`);
        }
        if (kind === "file reference" && directories.has(resolved)) return fail(`expected a file but found directory ${resolved}`);
        if (kind === "file reference" && pathname.endsWith("/")) return fail("expected a file path without a trailing slash");
        const localCode = directories.has(resolved) ? sourceDirectories.has(resolved) : isCodeFile(resolved);
        if (adr && localCode) return fail(codeLink);
        if (checkLine && localCode && fragment && codeLine.test(fragment)) return fail(lineLink);
        if (!fragment) return;
        const page = directories.has(resolved) ? path.join(resolved, "README.md") : resolved;
        if (htmlFile.test(page) && !documents.has(page) && !htmlTargets.has(page)) {
            htmlTargets.set(page, parseDocument(page, read(page), problems).anchors);
        }
        const anchors = documents.get(page)?.anchors ?? htmlTargets.get(page);
        if ((markdownFile.test(page) || htmlFile.test(page)) && !anchors?.has(fragment)) {
            fail(`missing anchor #${fragment} in ${page}`);
        }
    }
    for (const document of documents.values()) document.references.forEach(checkReference);
    return { documents: documents.size, adrs: adrNumbers.size, problems, examples: [...documents.values()].flatMap(doc => doc.examples) };
}
