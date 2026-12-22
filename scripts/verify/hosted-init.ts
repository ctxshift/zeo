import { mkdtempSync, realpathSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { cli, command, exitCode, lines, require, text } from "./common.ts";

function run(zeo: string, cwd: string, ...args: string[]): string {
    const result = command([zeo, ...args], cwd, 300);
    if (result.error) throw result.error;
    require(result.status === 0, `zeo ${args.join(" ")} exited ${exitCode(result.status, result.signal)}\n`
        + text(result.stdout) + text(result.stderr));
    return text(result.stdout);
}

export function main(args: string[]): Promise<number> {
    return cli("hosted-init", "Check the hosted quickstart against the published standard library.", args, {
        zeo: { required: true },
    }, ({ zeo }) => {
        const executable = realpathSync(zeo);
        const directory = mkdtempSync(join(tmpdir(), "zeo-hosted-init-"));
        try {
            const project = join(directory, "hello");
            run(executable, directory, "init", "hello");
            run(executable, project, "fetch");
            const tests = run(executable, project, "test", "--locked");
            require(lines(tests).includes("1 passed; 0 failed"), `Unexpected quickstart test summary:\n${tests}`);
            const greeting = run(executable, project, "run", "--locked");
            const greetingLines = lines(greeting);
            require(greetingLines.length === 1 && greetingLines[0] === "Hello from Zeo!",
                `Unexpected quickstart output: ${JSON.stringify(greeting)}`);
            process.stdout.write(tests);
            process.stdout.write(greeting);
        } finally {
            rmSync(directory, { recursive: true, force: true });
        }
    });
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2));
