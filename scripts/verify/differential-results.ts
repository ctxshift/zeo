import { lines, require } from "./common.ts";

export const suites = ["cli_help", "check_graph", "integration", "interop", "lsp", "wasi_wit_async", "verify_cli"] as const;
export type Suite = typeof suites[number];

export function cargoExecutables(output: string) {
    const tests = new Map<string, string>();
    const binaries = new Map<string, string>();
    for (const line of lines(output)) {
        const message = JSON.parse(line);
        if (message.reason !== "compiler-artifact" || !message.executable) continue;
        const { name, kind } = message.target;
        const target = kind.includes("test") ? tests : kind.includes("bin") && !message.profile.test ? binaries : null;
        if (!target) continue;
        require(!target.has(name) || target.get(name) === message.executable, "Ambiguous Cargo executable for " + name);
        target.set(name, message.executable);
    }
    return { tests, binaries };
}

export function listTests(output: string): string[] {
    const rows = lines(output.trim());
    const summary = rows.pop()?.match(/^(\d+) tests?, 0 benchmarks?$/);
    const names = rows.filter(Boolean).map(row => {
        const match = row.match(/^(\S+): test$/);
        require(match, "Unrecognized libtest listing: " + row);
        return match[1];
    });
    require(summary && +summary[1] === names.length && new Set(names).size === names.length, "Incomplete libtest listing");
    return names;
}

export function exclude(suite: Suite, test: string) {
    return (suite === "lsp" && test.startsWith("surface_parity::")) ||
        (suite === "integration" && test === "suite::build_steps::host_tool");
}

const symptoms = [
    ["type checking is not implemented", "unsupported type checking"],
    ["checked lowering is not implemented", "unsupported lowering"],
    ["unsupported foreign binding", "unsupported foreign binding"],
    ["unknown method", "unknown LSP method"],
    ["invalid or unsupported package manifest", "manifest rejected"],
    ["unsupported native build option", "unsupported build option"],
    ["unsupported in the development driver", "unsupported command"],
    ["cross-native builds require cc", "Zig driver selection"],
    ["timed out|timeout|no diagnostics within", "timeout"],
];

function excerpt(output: string): string | undefined {
    const clean = output.replace(/\r\n?/g, "\n").replace(/\x1b\[[0-9;]*m/g, "");
    const raw = clean.split("\n");
    let start = raw.findIndex(line => /^thread '[^']+'(?: \(\d+\))? panicked at /.test(line));
    if (start < 0) start = raw.findIndex(line => /^error(?:\[[^\]]+\])?:/.test(line));
    if (start < 0) start = 0;
    const picked: string[] = [];
    for (let index = start; index < raw.length && picked.length < 4; index++) {
        const line = raw[index].trim().replace(/[ \t]+/g, " ");
        if (!line) continue;
        if (line.startsWith("note: run with `RUST_BACKTRACE=1`") || line.startsWith("stack backtrace:")) break;
        picked.push(index === start ? line.replace(/^thread '[^']+'(?: \(\d+\))? panicked at /, "panicked at ") : line);
    }
    if (!picked.length) return undefined;
    const text = picked.join(" | ");
    return text.length > 280 ? text.slice(0, 277).trimEnd() + "..." : text;
}

function failure(output: string) {
    const codes = [...new Set(output.match(/\bE(?:DEV|\d{4})\b/g))].sort();
    const symptom = symptoms.find(([pattern]) => new RegExp(pattern, "i").test(output))?.[1] ??
        (codes.length ? "diagnostic" : "other assertion");
    const detail = excerpt(output);
    return detail ? { symptom, codes, excerpt: detail } : { symptom, codes };
}

type CaseResult = {
    status: "passed" | "failed" | "skipped";
    skip?: string;
    failure?: ReturnType<typeof failure>;
};

export function parseRun(
    output: string, exit: number | null, expected: string[], skipped: Map<string, string>,
): Map<string, CaseResult> {
    const summary = [...output.matchAll(/^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; 0 measured; \d+ filtered out.*$/gm)];
    require(summary.length === 1, "Missing or ambiguous libtest summary");
    const [, result, passed, failed, ignored] = summary[0];
    require(result === (+failed ? "FAILED" : "ok") && exit === (+failed ? 101 : 0), "Libtest exit and summary disagree");

    const cases = new Map<string, CaseResult>();
    const counts = { ok: 0, FAILED: 0, ignored: 0 };
    const expectedNames = new Set(expected);
    const results = output.split(/^(?:successes:|failures:|test result:)/m, 1)[0];
    for (const row of results.matchAll(/^test (\S+) \.\.\. (ok|FAILED|ignored)(?:, .*)?$/gm)) {
        const [, name, raw] = row;
        const status = raw as keyof typeof counts;
        require(expectedNames.has(name) && !cases.has(name), "Unexpected or duplicate libtest result: " + name);
        require((status === "ignored") === skipped.has(name), "Unexpected libtest skip state: " + name);
        counts[status]++;
        cases.set(name, status === "ok" ? { status: "passed" } : status === "FAILED" ?
            { status: "failed" } : { status: "skipped", skip: skipped.get(name) });
    }
    require(cases.size === expected.length && counts.ok === +passed && counts.FAILED === +failed &&
        counts.ignored === +ignored, "Incomplete libtest results or inconsistent counts");

    const blocks = output.split(/^---- (\S+) stdout ----\n/gm);
    for (let index = 1; index < blocks.length; index += 2) {
        const result = cases.get(blocks[index]);
        const detail = blocks[index + 1];
        if (result?.status === "failed") result.failure = failure(detail);
        if (result?.status === "passed") {
            const skip = detail.match(/^zeo test skipped coverage: (WAC|example vendor sources)$/m)?.[1];
            if (skip) Object.assign(result, { status: "skipped", skip });
        }
    }
    for (const result of cases.values()) {
        if (result.status === "failed") result.failure ??= failure("");
    }
    return cases;
}

export function compare(
    suite: Suite, names: string[], candidate: Map<string, CaseResult>, reference: Map<string, CaseResult>,
) {
    return names.map(name => {
        const c = candidate.get(name)!;
        const r = reference.get(name)!;
        const comparison = c.status === "failed" && r.status === "failed" ? "shared failure" :
            c.status === "failed" ? "candidate failure" : r.status === "failed" ? "reference failure" :
            c.status === "skipped" || r.status === "skipped" ? "skipped" : "both pass";
        const area = suite === "integration" ? name.split("::")[1] : suite;
        return { name, area, comparison, candidate: c, reference: r };
    });
}
