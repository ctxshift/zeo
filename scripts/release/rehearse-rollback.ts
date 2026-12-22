import { spawn, spawnSync } from "node:child_process";
import { randomInt } from "node:crypto";
import { closeSync, mkdirSync, openSync, readFileSync, realpathSync, renameSync, writeFileSync, writeSync } from "node:fs";
import { basename, join } from "node:path";
import { extractPublishedRust } from "./archives.ts";
import { copyTree } from "./corpus.ts";
import { HOSTS, LSP_EXIT, LSP_INITIALIZE, LSP_INITIALIZED, LSP_SHUTDOWN_MIN, RUST_ARCHIVES, RUST_TAG,
    SOURCE, STAGES, authenticate, cliOptions, equal, errorText, hex, isWithin, jsonBytes, lspReply, lspShutdown,
    machine, own, pinnedRustName, posixRelative, readFields, readLspFrame, require, requireCandidate, resolvedOutput,
    sha, sourceLspVersion, system, walk, writeJson, type Host } from "./evidence.ts";
import { checkNativeImage } from "./native-image.ts";

function inventory(root: string): Record<string, string> {
    const files = new Map<string, string>();
    for (const [entry, info] of walk(root)) {
        const name = posixRelative(root, entry);
        require((info.isFile() || info.isDirectory()) && !info.isSymbolicLink(), "unsupported install entry " + name);
        files.set(name, info.isDirectory() ? "directory" : sha(entry));
    }
    require(files.size, "empty install");
    return Object.fromEntries(files);
}

function run(directory: string, label: string, argv: string[], expected = 0) {
    const out = openSync(join(directory, label + ".stdout"), "w");
    try {
        const err = openSync(join(directory, label + ".stderr"), "w");
        try {
            const result = spawnSync(argv[0], argv.slice(1), { cwd: directory, stdio: ["ignore", out, err], timeout: 120000, killSignal: "SIGKILL" });
            if (result.error) throw result.error;
            writeJson(join(directory, label + ".json"), { argv, exit: result.status });
            require(result.status === expected, basename(directory) + "/" + label + ": exit " + result.status + ", expected " + expected);
            return readFileSync(join(directory, label + ".stdout"));
        } finally {
            closeSync(err);
        }
    } finally {
        closeSync(out);
    }
}

async function withTimeout<T>(job: Promise<T>, timeout: number, message: string): Promise<T> {
    let timer: NodeJS.Timeout | undefined;
    try {
        return await Promise.race([job, new Promise<never>((_, reject) => {
            timer = setTimeout(() => reject(Error(message)), timeout * 1000);
        })]);
    } finally {
        clearTimeout(timer);
    }
}

export async function probeLsp(directory: string, argv: string[], version: string, timeout = 30) {
    const transcript: unknown[] = [];
    const stderr = openSync(join(directory, "lsp.stderr"), "w");
    try {
        const stdout = openSync(join(directory, "lsp.stdout"), "w");
        try {
            const child = spawn(argv[0], argv.slice(1), { cwd: directory, stdio: ["pipe", "pipe", stderr] as const });
            const stdin = child.stdin!;
            const childOutput = child.stdout!;
            let failure: Error | undefined;
            child.on("error", error => { failure = error; });
            stdin.on("error", error => { failure ??= error; });
            const closed = new Promise<void>(done => { child.once("close", () => done()); });
            const chunks = childOutput[Symbol.asyncIterator]();
            let buffer = Buffer.alloc(0);
            let eof = false;
            async function receive() {
                const deadline = performance.now() + timeout * 1000;
                for (;;) {
                    const frame = readLspFrame(buffer, eof);
                    if (frame) {
                        buffer = buffer.subarray(frame.size);
                        return frame.message;
                    }
                    if (eof) return null;
                    const remaining = (deadline - performance.now()) / 1000;
                    require(remaining > 0, "LSP response timed out with stdin still open");
                    const next = await withTimeout(chunks.next(), remaining, "LSP response timed out with stdin still open");
                    if (next.done) eof = true;
                    else {
                        const data = Buffer.from(next.value);
                        writeSync(stdout, data);
                        buffer = Buffer.concat([buffer, data]);
                    }
                }
            }
            async function send(request: unknown) {
                if (failure) throw failure;
                require(child.exitCode === null && child.signalCode === null, "LSP exited before completing the exchange");
                const body = jsonBytes(request, { compact: true });
                const frame = Buffer.concat([Buffer.from("Content-Length: " + body.length + "\r\n\r\n"), body]);
                await withTimeout(new Promise<void>((done, reject) => stdin.write(frame, error => error ? reject(error) : done())),
                    timeout, "LSP request timed out with stdin still open");
                transcript.push({ sent: request });
            }
            async function reply(id: number) {
                const message = await receive();
                require(message, "expected JSON-RPC response");
                transcript.push({ received: message });
                lspReply(message, id, version);
            }
            try {
                await send(LSP_INITIALIZE);
                await reply(LSP_INITIALIZE.id);
                await send(LSP_INITIALIZED);
                const id = randomInt(LSP_SHUTDOWN_MIN, 0x80000000);
                await send(lspShutdown(id));
                await reply(id);
                await send(LSP_EXIT);
                require(await receive() === null, "unexpected LSP response after shutdown");
                await withTimeout(closed, timeout, "LSP failed to exit after shutdown");
                require(child.exitCode === 0 && !stdin.writableEnded, "LSP must exit cleanly with stdin still open");
                transcript.push({ exit: child.exitCode, stdin_open: true });
            } finally {
                if (child.exitCode === null && child.signalCode === null && child.pid) child.kill("SIGKILL");
                childOutput.destroy();
                try {
                    await withTimeout(closed, timeout, "LSP child failed to exit");
                } finally {
                    writeJson(join(directory, "lsp.transcript.json"), transcript);
                    writeJson(join(directory, "lsp.json"), { argv, exit: child.exitCode });
                }
            }
        } finally {
            closeSync(stdout);
        }
    } finally {
        closeSync(stderr);
    }
}

async function smoke(step: typeof STAGES[number], active: string, expected: Record<string, string>,
    output: string, host: Host, suffix: string, candidateVersion: string) {
    const directory = join(output, step);
    mkdirSync(directory);
    const rust = step === "rust";
    const cliName = "bin/" + (rust ? "zeo" : "zeo-dev") + suffix;
    const lspName = "bin/zeo-lsp" + suffix;
    require(equal(inventory(active), expected), step + ": active install inventory mismatch");
    const cli = join(active, cliName);
    const lsp = join(active, lspName);
    const version = rust ? RUST_TAG.slice(1) : candidateVersion;
    if (rust) require(run(directory, "version", [cli, "--version"]).toString().trim() === "zeo " + version,
        "unexpected published Rust CLI version");
    else require(run(directory, "version", [cli, "--help"]).includes("zeo-dev"), "unexpected candidate CLI help");
    await probeLsp(directory, [lsp], version);
    writeFileSync(join(directory, "app.zeo"), SOURCE);
    run(directory, "check", [cli, "check", "app.zeo"]);
    const image = join(directory, "example" + suffix);
    run(directory, "build", [cli, "build", "app.zeo", "-o", image]);
    checkNativeImage(image, host);
    run(directory, "image", [image], 42);
    require(equal(inventory(active), expected), step + ": active install changed");
    writeJson(join(directory, "inventory.json"), expected);
    return {
        step, cli_sha256: expected[cliName], lsp_sha256: expected[lspName], lsp_version: version,
        inventory_sha256: sha(join(directory, "inventory.json")), source_sha256: sha(join(directory, "app.zeo")),
        image_sha256: sha(image), transcript_sha256: sha(join(directory, "lsp.transcript.json")),
        commands_sha256: Object.fromEntries(["version", "check", "build", "lsp", "image"].map(label =>
            [label, Object.fromEntries(["json", "stdout", "stderr"].map(ext => [ext, sha(join(directory, label + "." + ext))]))])),
    };
}

async function rehearse(args: Record<string, string>) {
    const host = args.host as Host;
    const revision = args.revision.toLowerCase();
    const archiveSha = args["archive-sha256"].toLowerCase();
    const [expectedSystem, machines] = HOSTS[host];
    require(system === expectedSystem && machines.includes(machine.toLowerCase()), "rehearsal must use a native " + host + " host");
    require(hex(revision, 40), "expected full lowercase Git revision");
    require(hex(archiveSha), "expected lowercase source archive SHA-256");
    const candidate = realpathSync.native(args.install);
    const output = resolvedOutput(args.output);
    require(!isWithin(candidate, output), "output overlaps verified install");
    const payload = join(candidate, "share/zeo");
    const receipt = readFields(join(payload, "receipt.txt"));
    requireCandidate(receipt, host, revision, archiveSha);
    require(sha(join(payload, "stage2-c.sha256")) === receipt.fixed_point_sha256, "installed C inventory differs from receipt");
    require(sha(join(payload, "source/compiler/package.lock")) === receipt.compiler_lock_sha256,
        "installed compiler lock differs from receipt");
    const candidateVersion = args["lsp-version"];
    require(sourceLspVersion(path => readFileSync(join(payload, "source", path))) === candidateVersion,
        "expected LSP version differs from installed candidate source");
    const expected = inventory(candidate);
    const suffix = system === "Windows" ? ".exe" : "";
    for (const name of ["zeo-dev", "zeo-lsp"]) {
        require(expected["bin/" + name + suffix] === receipt.stage2_sha256, "installed " + name + " differs from audited Stage 2");
    }
    const archive = realpathSync.native(args["rust-archive"]);
    require(basename(archive) === pinnedRustName(host), "incorrect published Rust asset name");
    authenticate(archive, RUST_ARCHIVES[host]);
    mkdirSync(output);
    const evidence = join(output, "evidence");
    mkdirSync(evidence);
    const [active, prior, held] = ["active", "prior", "held"].map(name => join(output, name));
    extractPublishedRust(archive, prior, suffix);
    const rust = inventory(prior);
    copyTree(candidate, active);
    const stages = [await smoke(STAGES[0], active, expected, evidence, host, suffix, candidateVersion)];
    renameSync(active, held);
    renameSync(prior, active);
    stages.push(await smoke(STAGES[1], active, rust, evidence, host, suffix, candidateVersion));
    renameSync(active, prior);
    renameSync(held, active);
    stages.push(await smoke(STAGES[2], active, expected, evidence, host, suffix, candidateVersion));
    require(equal(inventory(prior), rust) && equal(inventory(candidate), expected), "prior or original install changed");
    writeJson(join(evidence, "result.json"), {
        format: 3, passed: true, revision, host, source_archive_sha256: archiveSha,
        installer_receipt_sha256: expected["share/zeo/receipt.txt"], rust_archive_sha256: RUST_ARCHIVES[host], rust_tag: RUST_TAG,
        stages,
    });
}

export async function main(argv: string[]): Promise<number> {
    let args: Record<string, string> | null;
    try {
        args = cliOptions(argv, "rehearse-rollback", ["host", "revision", "archive-sha256", "install", "rust-archive", "lsp-version", "output"]);
        if (!args) return 0;
        require(own(HOSTS, args.host), "invalid host");
    } catch (error) {
        console.error("rehearse-rollback: " + errorText(error));
        return 2;
    }
    try {
        await rehearse(args);
        return 0;
    } catch (error) {
        console.error("Rollback rehearsal failed: " + errorText(error));
        return 1;
    }
}
