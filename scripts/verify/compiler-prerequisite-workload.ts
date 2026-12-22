import { existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { cli, command, digest, exitCode, newDirectory, record, require } from "./common.ts";

const sourceBytes = Buffer.from("café+38+-3\n");
const emitted = Buffer.from("int folded(void) { return 42; }\n");

export class Evidence {
    readonly directory: string;

    constructor(directory: string) {
        this.directory = directory;
        mkdirSync(directory);
    }

    record(name: string, value: unknown): void {
        record(join(this.directory, name + ".json"), value);
    }

    run(name: string, argv: string[], cwd: string, { codes = [0], env, timeout = 300 }: {
        codes?: number[];
        env?: NodeJS.ProcessEnv;
        timeout?: number;
    } = {}) {
        console.log(name);
        const result = command(argv, cwd, timeout, env);
        if (result.error && (result.error as NodeJS.ErrnoException).code !== "ETIMEDOUT") throw result.error;
        writeFileSync(join(this.directory, name + ".stdout"), result.stdout ?? "");
        writeFileSync(join(this.directory, name + ".stderr"), result.stderr ?? "");
        if (result.error) {
            this.record(name, { command: argv, cwd, timeout });
            throw new Error(`${name} timed out. See ${this.directory}`);
        }
        const exit = exitCode(result.status, result.signal);
        this.record(name, { command: argv, cwd, exit });
        require(exit !== null && codes.includes(exit), `${name} exited ${exit}. See ${this.directory}`);
        return result;
    }
}

export function verifyWorkload(evidence: Evidence, binary: string, output: string, environment = process.env): number {
    const cases = [
        ["fold", sourceBytes, "compile module", null],
        ["different-input", Buffer.from("café+-4\r\n"), "compile module", null],
        ["syntax-error", Buffer.from("7++35\n"), "compile module", "invalid expression"],
        ["literal-range", Buffer.from("2147483648\n"), "compile module", "integer out of range"],
        ["fold-overflow", Buffer.from("2147483647+1\n"), "compile module", "integer out of range"],
        ["unknown-symbol", Buffer.from("undefined+1\n"), "compile module", "unknown symbol"],
        ["invalid-utf8", Buffer.from([255, 43, 49, 10]), "compile module", "invalid source UTF-8"],
        ["missing-source", null, "compile module", "source file missing"],
        ["missing-assembler", sourceBytes, "missing assembler", "child spawn"],
    ] as const;
    const env: NodeJS.ProcessEnv = { ...environment, ZEO_PROBE_PROFILE: "checked" };
    delete env.ZEO_PROBE_MISSING;
    for (const [name, source, argument, error] of cases) {
        const cwd = join(output, name);
        const sourceDir = join(cwd, "source files");
        mkdirSync(sourceDir, { recursive: true });
        if (source !== null) writeFileSync(join(sourceDir, "module.zeo"), source);
        const result = evidence.run(name, [binary, argument], cwd, { codes: error ? [1] : [0], env });
        require(result.stdout.length === 0, `Unexpected stdout in ${name}`);
        // Latin-1 gives each byte a distinct code unit while folding CRLF.
        const stderr = result.stderr.toString("latin1").replace(/\r\n/g, "\n");
        require(stderr === (error ? error + "\n" : ""), `Unexpected stderr in ${name}`);
        const generated = join(cwd, "output");
        if (error) {
            require(!existsSync(generated), `Failed workload ${name} left output behind`);
        } else {
            const expected = name === "fold" ? emitted : Buffer.from("int folded(void) { return 3; }\n");
            const files = readdirSync(generated);
            const module = join(generated, "module.c");
            require(files.length === 1 && files[0] === "module.c", `Unexpected files in ${name}`);
            require(readFileSync(module).equals(expected), `Wrong C output in ${name}`);
            evidence.record(`${name}-output`, { "module.c": expected.toString("utf8"), sha256: digest(module) });
        }
    }
    return cases.length;
}

export function main(args: string[]): Promise<number> {
    return cli("compiler-prerequisite-workload", "Run the native workload probes with an already built probe binary.", args, {
        binary: { required: true },
        out: { required: true, help: "a new directory for work and evidence" },
    }, ({ binary, out }) => {
        const executable = realpathSync(binary);
        const output = newDirectory(out);
        const evidence = new Evidence(join(output, "evidence"));
        const count = verifyWorkload(evidence, executable, output);
        console.log(`PASS: ${count} native workloads`);
    });
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2));
