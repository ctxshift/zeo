import { verifyWorkload as runWorkload } from "../bootstrap/workload.ts";
import { mkdirSync, writeFileSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { cli, command, exitCode, newDirectory, record, require } from "./common.ts";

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
    return runWorkload({
        run: (name, argv, { cwd, ...options }) => evidence.run(name, argv, cwd, options),
        record: (name, value) => evidence.record(name, value),
    }, binary, output, environment);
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
