import { resolve } from "node:path";
import { UsageError, cli, runCli } from "../../src/shared/harness.ts";
import { deadline, httpProbe, liveProcess } from "../../src/shared/live_process.ts";
import { checked } from "../../src/shared/specialty.ts";

await runCli(import.meta.main, async () => {
    const args = cli("fixtures/wasi-tcp/check.ts MODULE", {}, true);
    if (!args) return 0;
    if (args.positionals.length !== 1 || !args.positionals[0]) throw new UsageError("expected one Wasm module path");
    const module = resolve(args.positionals[0]);
    await checked(["wasmtime", "run", module, "deny"], { timeout: 15 });
    const server = liveProcess(["wasmtime", "run", "-S", "inherit-network", module]);
    try {
        const port = await deadline((async () => {
            let line = "";
            for await (const chunk of server.child.stdout.iterator({ destroyOnReturn: false })) {
                line += chunk.toString("ascii");
                if (line.includes("\n")) {
                    const value = line.split("\n", 1)[0].trim();
                    const port = Number(value);
                    if (/^\d+$/.test(value) && port > 0 && port <= 65535) return port;
                    throw new Error(`guest returned invalid port: ${value}`);
                }
                if (line.length > 32) throw new Error("guest readiness line is too long");
            }
            throw server.status().error ?? new Error(`guest closed stdout before reporting readiness: ${server.status().stderr}`);
        })(), 15_000, "guest did not report readiness");
        await httpProbe(port, "/probe", Buffer.from("wasi-ready"));
        const stopped = await server.wait(5000);
        if (stopped.exit !== 0) throw new Error(`WASI guest failed after the response: ${stopped.stderr}`);
    } finally {
        server.kill();
        await server.closed;
    }
    return 0;
});
