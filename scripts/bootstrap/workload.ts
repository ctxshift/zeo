import { strict as assert } from "node:assert";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

// Also shipped in the standalone host I/O bundle. Keep this module dependency-free.
interface WorkloadEvidence {
    run(name: string, argv: string[], options: { cwd: string; env: NodeJS.ProcessEnv; codes: number[] }):
        { stdout: Buffer; stderr: Buffer };
    record(name: string, value: unknown): void;
}

export const foldSource = Buffer.from("caf\u00e9+38+-3\n");
export const folded = (value: number) => Buffer.from(`int folded(void) { return ${value}; }\n`);

export function probeEnvironment(env: NodeJS.ProcessEnv = process.env): NodeJS.ProcessEnv {
    const result: NodeJS.ProcessEnv = { ...env, ZEO_PROBE_PROFILE: "checked" };
    delete result.ZEO_PROBE_MISSING;
    return result;
}

export function verifyWorkload(evidence: WorkloadEvidence, binary: string, output: string, env: NodeJS.ProcessEnv) {
    const cases: [string, Buffer | null, string?][] = [
        ["fold", foldSource],
        ["different-input", Buffer.from("caf\u00e9+-4\r\n")],
        ["syntax-error", Buffer.from("7++35\n"), "invalid expression"],
        ["literal-range", Buffer.from("2147483648\n"), "integer out of range"],
        ["fold-overflow", Buffer.from("2147483647+1\n"), "integer out of range"],
        ["unknown-symbol", Buffer.from("undefined+1\n"), "unknown symbol"],
        ["invalid-utf8", Buffer.from([255, 43, 49, 10]), "invalid source UTF-8"],
        ["missing-source", null, "source file missing"],
        ["missing-assembler", foldSource, "child spawn"],
    ];
    for (const [name, source, error] of cases) {
        const cwd = join(output, name);
        const input = join(cwd, "source files");
        mkdirSync(input, { recursive: true });
        if (source) writeFileSync(join(input, "module.zeo"), source, { flag: "wx" });
        const argument = name === "missing-assembler" ? "missing assembler" : "compile module";
        const result = evidence.run(name, [binary, argument], { cwd, env: probeEnvironment(env), codes: [error ? 1 : 0] });
        assert(result.stdout.length === 0, "Unexpected stdout in " + name);
        assert(result.stderr.toString("latin1").replaceAll("\r\n", "\n") === (error ? error + "\n" : ""), "Unexpected stderr in " + name);
        const generated = join(cwd, "output");
        if (error) {
            assert(!existsSync(generated), `Failed workload ${name} left output behind`);
        } else {
            const expected = folded(name === "fold" ? 42 : 3);
            const files = readdirSync(generated);
            assert(files.length === 1 && files[0] === "module.c", "Unexpected files in " + name);
            const path = join(generated, "module.c");
            const actual = readFileSync(path);
            assert(actual.equals(expected), "Wrong C output in " + name);
            evidence.record(name + "-output", { "module.c": expected.toString(), sha256: createHash("sha256").update(actual).digest("hex") });
        }
    }
    return cases.length;
}
