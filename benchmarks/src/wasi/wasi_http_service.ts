import { copyFileSync, globSync, mkdirSync, statSync } from "node:fs";
import { connect, createServer } from "node:net";
import { machine } from "node:os";
import { join, resolve } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { cli, digest, median, newDirectory, now, runCli } from "../shared/harness.ts";
import { httpProbe, liveProcess } from "../shared/live_process.ts";
import { memoryCommand, peakKiB } from "../shared/process_memory.ts";
import { save } from "../shared/report_paths.ts";
import { checked, countOption, host, repo, textOption, windows, writeText } from "../shared/specialty.ts";
import { basicOptions, config, names, profiles, run, toolchain, validate } from "./wasi_bench.ts";
import type { Toolchain } from "./wasi_bench.ts";
import { fixtureRoot } from "../shared/paths.ts";

const fixture = join(fixtureRoot, "wasi-http-service");
const adapter = join(repo, "tests/fixtures/http_native_service.c");
const world = "wasi:http/service@0.3.1";

function projectAt(directory: string): void {
    mkdirSync(join(directory, "src/app"), { recursive: true });
    mkdirSync(join(directory, "src/native"), { recursive: true });
    copyFileSync(join(fixture, "main.zeo"), join(directory, "src/app/main.zeo"));
    copyFileSync(adapter, join(directory, "src/native/http.c"));
    writeText(join(directory, "package.toml"),
        'manifest-version = 1\nwasi-sources = ["src/native/http.c"]\n'
        + '[package]\nname = "http-service-benchmark"\nversion = "0.1.0"\n'
        + 'source-root = "src"\n[targets.app]\nkind = "component"\n'
        + `root-module = "app"\nworld = "${world}"\nwit-bindings = "native"\n`);
}

async function temporaryPorts() {
    const reserved = [createServer(), createServer()];
    try {
        const ports = [];
        for (const server of reserved) {
            await new Promise<void>((resolve, reject) => {
                server.once("error", reject);
                server.listen(0, "127.0.0.1", resolve);
            });
            const address = server.address();
            if (!address || typeof address === "string") throw new Error("expected a loopback TCP address");
            ports.push(address.port);
        }
        return ports;
    } finally {
        await Promise.all(reserved.filter(server => server.listening)
            .map(server => new Promise<void>((resolve, reject) => server.close(error => error ? reject(error) : resolve()))));
    }
}

function tcpConnect(port: number, timeout: number): Promise<boolean> {
    return new Promise(resolve => {
        const socket = connect(port, "127.0.0.1");
        const timer = setTimeout(() => socket.destroy(), timeout);
        socket.on("error", () => resolve(false));
        socket.once("close", () => { clearTimeout(timer); resolve(false); });
        socket.once("connect", () => {
            resolve(true);
            socket.destroy();
        });
    });
}

async function exercise(runtime: string, component: string, client: string, duration: number) {
    const [port, stopPort] = await temporaryPorts();
    const hostCommand = [runtime, "serve", "--addr", `127.0.0.1:${port}`, "--shutdown-addr", `127.0.0.1:${stopPort}`,
        "-S", "p3=y", "-S", "inherit-env=n", "-S", "inherit-network=y",
        "-S", "allow-ip-name-lookup=y", "-S", "http=y", "-S", "tcp=y", "-S", "udp=y", component];
    const launch = memoryCommand(hostCommand);
    const started = process.hrtime.bigint(), deadline = now() + 15;
    const service = liveProcess(launch.args, { env: launch.env });
    try {
        for (;;) {
            const status = service.status();
            if (status.done || status.error) throw new Error(`Wasmtime exited before listening: ${status.error ?? status.stderr}`);
            if (await tcpConnect(port, 200)) break;
            if (now() >= deadline) throw new Error("Wasmtime service did not listen");
            await delay(50);
        }
        const ready = process.hrtime.bigint();
        let origin = started;
        if (windows) {
            // Node's hrtime and .NET Stopwatch use the same Windows performance counter.
            const qpc = /^ZEO_STARTED_QPC=(\d+)\/(\d+)\r?$/m.exec(service.status().stderr);
            if (!qpc) throw new Error("Windows monitor did not report the Wasmtime start counter");
            origin = BigInt(qpc[1]) * 1_000_000_000n / BigInt(qpc[2]);
            if (origin < started || origin > ready) throw new Error("Windows monitor returned an invalid start counter");
        }
        const startup = Number(ready - origin) / 1e9;
        await httpProbe(port, "/", Buffer.from("ok\n"));
        const load = [client, "-c", "32", "-d", String(duration), "-T", "5000", `http://127.0.0.1:${port}/`];
        const result = await checked(load, { timeout: duration + 20 });
        const rate = /Overall Requests\/sec:\s*([\d,.]+)/.exec(result.stdout);
        const errors = /Number of Errors:\s*(\d+)/.exec(result.stdout);
        const requestsPerSecond = rate ? Number(rate[1].replaceAll(",", "")) : NaN;
        if (!Number.isFinite(requestsPerSecond) || !errors || Number(errors[1]) !== 0) {
            throw new Error(`load failed: ${result.stdout}\n${result.stderr}`);
        }

        if (!await tcpConnect(stopPort, 1000)) throw new Error("Wasmtime shutdown port was unavailable");
        const stopped = await service.wait(10_000);
        if (stopped.exit !== 0) throw new Error(`Wasmtime service exited ${stopped.exit}: ${stopped.stderr}`);
        return { startup_seconds: startup, requests_per_second: requestsPerSecond, errors: 0,
            load_command: load, host_command: hostCommand, peak_kib: peakKiB(stopped.stderr) };
    } finally {
        if (!service.status().done) {
            if (await tcpConnect(stopPort, 1000)) {
                try {
                    await service.wait(10_000);
                } catch {
                    service.kill();
                }
            } else service.kill();
            await service.closed;
        }
    }
}

async function sample(compiler: string, tools: Toolchain, client: string, work: string, profile: string, duration: number) {
    const project = join(work, "zeo");
    projectAt(project);
    await run([compiler, "fetch", "package.toml"], project);
    const zeoBuild = [compiler, "build", "--locked", "--profile", profile];
    const zeoBuildSeconds = await run(zeoBuild, project);
    const wit = globSync("*/wit", { cwd: join(project, "build/.zeo-wit") });
    if (wit.length !== 1) throw new Error("expected one materialized service WIT world");
    const c = join(work, "c"), generated = join(c, "generated");
    mkdirSync(generated, { recursive: true });
    copyFileSync(join(fixture, "main.c"), join(c, "main.c"));
    copyFileSync(adapter, join(c, "http.c"));
    const generate = [tools.bindgen.path, "c", join(project, "build/.zeo-wit", wit[0]), "--world", world, "--out-dir", generated];
    const outputs = { zeo: join(project, "build/app.wasm"), c: join(c, "app.wasm") };
    const cBuild = [tools.sdk.path, "--target=wasm32-wasip3", "-mexec-model=reactor", profile === "iteration" ? "-O1" : "-Oz",
        "-I", generated, join(c, "main.c"), join(c, "http.c"), join(generated, "service.c"),
        join(generated, "service_component_type.o"), "-o", outputs.c];
    const cSeconds = await run(generate, c) + await run(cBuild, c);
    const artifacts = {} as Record<typeof names[number], Awaited<ReturnType<typeof exercise>> & { bytes: number; sha256: string }>;
    for (const name of names) {
        const artifact = outputs[name];
        await validate(tools, artifact, work, "export wasi:http/handler@0.3.1;");
        artifacts[name] = { ...await exercise(tools.runtime.path, artifact, client, duration),
            bytes: statSync(artifact).size, sha256: digest(artifact) };
    }
    return { profile, lock_sha256: digest(join(project, "package.lock")), zeo_build_command: zeoBuild, zeo_build_seconds: zeoBuildSeconds,
        c_generate_command: generate, c_build_command: cBuild, c_build_seconds: cSeconds, artifacts };
}

await runCli(import.meta.main, async () => {
    const args = cli("src/wasi/wasi_http_service.ts --compiler PATH --load-client PATH --output DIR --notes TEXT [--samples N] [--duration SECONDS]", {
        ...basicOptions, "load-client": textOption, duration: countOption(5),
    });
    if (!args) return 0;
    const { compiler, output, notes, samples } = config(args);
    const client = resolve(args.required("load-client")), duration = Number(args.required("duration"));
    const tools = toolchain();
    newDirectory(output);
    const records: Awaited<ReturnType<typeof sample>>[] = [];
    const report = {
        schema: 1, host: host(), machine: machine(), notes, compiler: { path: compiler, sha256: digest(compiler) },
        load_client: { path: client, sha256: digest(client) }, toolchain: tools,
        fixture_sha256: { "main.zeo": digest(join(fixture, "main.zeo")), "main.c": digest(join(fixture, "main.c")), "http.c": digest(adapter) },
        method: "same C HTTP adapter and Wasmtime host; 32 keepalive clients; Zeo build vs C including bindgen; rates exclude build; startup from process launch to listen",
        samples: records, summary: undefined as unknown, failure: undefined as string | undefined,
    };
    try {
        await run([compiler, "doctor", "wasm"], output);
        for (const profile of profiles) {
            for (let index = 0; index < samples; index++) {
                const work = join(output, "work", profile, String(index));
                mkdirSync(work, { recursive: true });
                const row = await sample(compiler, tools, client, work, profile, duration);
                records.push(row);
                console.log(`${profile} sample ${index}: Zeo ${row.artifacts.zeo.requests_per_second.toFixed(0)}, C ${row.artifacts.c.requests_per_second.toFixed(0)} req/s`);
            }
        }
        report.summary = Object.fromEntries(profiles.map(profile => {
            const rows = records.filter(row => row.profile === profile);
            const summary = Object.fromEntries(names.map(name => [name,
                Object.fromEntries((["bytes", "startup_seconds", "peak_kib", "requests_per_second"] as const)
                    .map(key => [key, median(rows.map(row => row.artifacts[name][key]))])),
            ]));
            return [profile, { ...summary, zeo_build_seconds: median(rows.map(row => row.zeo_build_seconds)),
                c_build_seconds: median(rows.map(row => row.c_build_seconds)) }];
        }));
    } catch (error) {
        report.failure = error instanceof Error ? error.message : String(error);
        console.error(report.failure);
    }
    save(join(output, "report.json"), report);
    return Number(report.failure !== undefined);
});
