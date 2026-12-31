import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, readdirSync, statSync } from "node:fs";
import { delimiter, join } from "node:path";
import { describe, includes, excludes, root, testContext, type Output } from "../cli/support.ts";

export const windows = process.platform === "win32";
export const suffix = windows ? ".exe" : "";
export const noLean = { PATH: "" };
const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const readText = (path: string) => utf8.decode(readFileSync(path));
export const fixtureText = (file: string) => readText(join(root, file));
export const fixtureSha256 = (file: string) => createHash("sha256").update(readFileSync(join(root, file))).digest("hex");
export const leanFixture = (file: string) => fixtureText("verification/lean/tests/" + file);
export const crlf = (source: string) => source.replace(/\r?\n/g, "\r\n");
export const byteOffset = (source: string, needle: string) => {
    const index = source.indexOf(needle);
    assert.ok(index >= 0, needle);
    return Buffer.byteLength(source.slice(0, index));
};
export const nativePointerBits = ["ia32", "arm"].includes(process.arch) ? 32 : 64;

export function record(value: unknown): Record<string, unknown> {
    assert.ok(value !== null && typeof value === "object" && !Array.isArray(value), "expected a JSON object");
    return value as Record<string, unknown>;
}

export function assertDigestLength(value: unknown) {
    assert.ok(typeof value === "string", "expected a digest string");
    assert.equal(value.length, 64);
}

export function run(output: Output, status = 0): Output {
    assert.equal(output.status, status, describe(output));
    return output;
}

type LiveLean = { env: NodeJS.ProcessEnv; commit: string; version: string; executable: string };

export function workspace(compiler: string, cwd: string, deadline: number, lean?: LiveLean) {
    const context = testContext(compiler, "", cwd, deadline, lean && { env: lean.env, commandTimeout: 240_000 });
    const { path } = context;
    function write(file: string, source: string) {
        if (file.endsWith(".zeo") && source.includes("intrinsic.") && !source.includes("use intrinsic;")) {
            source += "\nuse intrinsic;\n";
        }
        context.write(file, source);
    }
    let commandIndex = 0;
    function exec(executable: string, args: string[], options?: Parameters<typeof context.exec>[2]) {
        if (!lean) return context.exec(executable, args, options);
        const log = `command-${++commandIndex}.log`;
        try {
            const output = context.exec(executable, args, options);
            context.write(log, describe(output));
            return output;
        } catch (error) {
            context.write(log, String(error));
            throw error;
        }
    }
    return {
        ...context, compiler, deadline, lean, write,
        source: (source: string) => write("input.zeo", source),
        read: (file: string) => readText(path(file)),
        bytes: (file: string) => readFileSync(path(file)),
        files: (directory: string) => readdirSync(path(directory)),
        mkdir: (directory: string) => mkdirSync(path(directory)),
        isFile: (file: string) => statSync(path(file), { throwIfNoEntry: false })?.isFile() === true,
        isDir: (file: string) => statSync(path(file), { throwIfNoEntry: false })?.isDirectory() === true,
        sha256: (file: string) => createHash("sha256").update(readFileSync(path(file))).digest("hex"),
        exec: (executable: string, args: string[] = []) => exec(executable, args),
        zeo: (args: string[], options?: Parameters<typeof context.zeo>[1]) => exec(compiler, args, options),
        compileLean: (args: string[], directory = ".") => {
            assert.ok(lean, "a pinned Lean installation is required");
            return exec(lean.executable, args, { cwd: path(directory), env: { LEAN_PATH: "." } });
        },
    };
}

export type Workspace = ReturnType<typeof workspace>;
export type Cases = Record<string, (ws: Workspace) => void | Promise<void>>;
export type Selector = { declaration: string; source: string };

export function subWorkspace(ws: Workspace, name: string): Workspace {
    ws.mkdir(name);
    return workspace(ws.compiler, ws.path(name), ws.deadline, ws.lean);
}

export function verifyArgs(action: string, input: string, output: string, options: string[] = [], proofs = "proofs") {
    return [
        "verify", action, input, ...options, "-o", output,
        ...(action === "check" ? ["--proofs", proofs] : []),
    ];
}

export function verify(ws: Workspace, action: string, input: string, output: string,
    args: string[] = [], env?: Record<string, string>): Output {
    return ws.zeo([...verifyArgs(action, input, output, ["--laws", "laws.toml"]), ...args], { env });
}

export function inlineVerify(ws: Workspace, action: string, input: string, output: string,
    args: string[] = [], env?: Record<string, string>): Output {
    return ws.zeo([...verifyArgs(action, input, output), ...args], { env });
}

export function report(ws: Workspace, directory: string, state: string) {
    const result = JSON.parse(ws.read(`${directory}/report.json`));
    assert.equal(result.state, state, JSON.stringify(result, null, 2));
    if (state === "verified") {
        const axioms = new Set<string>();
        let audited = 0;
        for (const field of ["theorem_axioms", "translation_theorem_axioms", "backend_theorem_axioms"]) {
            for (const row of Object.values(record(result[field] ?? {}))) {
                assert.ok(Array.isArray(row));
                audited++;
                for (const axiom of row) {
                    assert.equal(typeof axiom, "string");
                    axioms.add(axiom);
                }
            }
        }
        if (ws.lean) {
            assert.equal(result.dependencies.lean_commit, ws.lean.commit);
            assert.ok(audited > 0, "expected a live theorem audit");
        }
        assert.deepEqual(result.used_axioms, [...axioms].sort());
    }
    return result;
}

export function failed(ws: Workspace, directory: string, output: Output, message: string): void {
    includes(run(output, 1).stderr, message, describe(output));
    excludes(output.stdout, "verified");
    const result = report(ws, directory, "failed");
    includes(JSON.stringify(result.failure), message, JSON.stringify(result, null, 2));
    assert.equal(result.used_axioms ?? null, null);
}

export function copyProofs(ws: Workspace, fixture: string, omitted?: string, empty = false) {
    const source = `verification/lean/tests/${fixture}/proofs`;
    for (const name of readdirSync(join(root, source))) {
        if (!omitted || !name.endsWith(omitted)) {
            ws.write(`proofs/${name}`, fixtureText(`${source}/${name}`));
        } else if (empty) {
            ws.write(`proofs/${name}`, "");
        }
    }
}

export function pathWithoutLean(): string {
    return (process.env.PATH ?? "").split(delimiter).filter(directory =>
        !statSync(join(directory, "lean" + suffix), { throwIfNoEntry: false })?.isFile()
    ).join(delimiter);
}

export function checkedNative(ws: Workspace, source: string, expected = 0, name = "sequence"): Output {
    const executable = ws.path(name + suffix);
    run(ws.zeo(["build", source, "--runtime-checks", "on", "-o", executable]));
    return run(ws.exec(executable), expected);
}

export const bumpSource = "fn bump(x: i8) -> i8 { return x + 1; }\nfn main() -> i32 { return 0; }";
export const bumpLaws = `
schema = 1
[[law]]
id = "bump"
source = "input.zeo"
function = "bump"
parameters = [{name = "x", type = "i8"}]
result = "i8"
mode = "total"
requires = "toInt x < 127"
ensures = "toInt result = toInt x + 1"
`;
export const bumpProof = leanFixture("law-inputs/law-bump.lean");
export const bumpWitness = leanFixture("law-inputs/law-bump.witness.lean");

export function bumpFixture(ws: Workspace) {
    ws.source(bumpSource);
    ws.write("laws.toml", bumpLaws);
    ws.write("proofs/law-bump.lean", bumpProof);
    ws.write("proofs/law-bump.witness.lean", bumpWitness);
    ws.mkdir("empty-path");
}
