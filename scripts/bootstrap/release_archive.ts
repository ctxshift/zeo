import { verifyHostedInit } from "../verify/hosted-init.ts";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { accessSync, appendFileSync, chmodSync, constants, mkdtempSync, realpathSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join } from "node:path";
import { gzipSync } from "node:zlib";
import AdmZip from "adm-zip";
import { readTar, safeMember, writeTar, type TarMember } from "./archive.ts";
import { HOSTS } from "./bootstrap-snapshot.ts";
import {
    bytes, checked, command, direct, EXE, isFile, normalized, parents, read, require, same, withTemp, write,
} from "./common.ts";

export function readPackageVersion(manifest: string) {
    let inPackage = false;
    for (const raw of read(manifest).split(/\r?\n/)) {
        const line = raw.trim();
        if (line.startsWith("[") && line.endsWith("]")) inPackage = line === "[package]";
        if (inPackage) {
            const match = /^version\s*=\s*"([^"]+)"\s*(?:#.*)?$/.exec(line);
            if (match) return match[1];
        }
    }
    throw Error("Could not find [package].version in " + manifest);
}

function meta(values: { manifest: string; target: string; "archive-ext": string; "expected-arch": string }, ref?: string, githubOutput?: string) {
    const version = readPackageVersion(values.manifest);
    require(Object.hasOwn(HOSTS, values.target), "Unsupported release target: " + values.target);
    require(["zip", "tar.gz"].includes(values["archive-ext"]), "Unsupported archive extension: " + values["archive-ext"]);
    const expected = values["expected-arch"];
    require(expected === "x86_64" || expected === "arm64", "Unsupported expected architecture: " + expected);
    const actual = process.arch === "x64" ? "x86_64" : process.arch;
    require(actual === expected, `Host architecture "${actual}" does not match expected "${expected}"`);
    if (ref?.startsWith("refs/tags/")) {
        require(ref.startsWith("refs/tags/v"), "Expected a tag starting with 'v', got " + JSON.stringify(ref));
        const tagVersion = ref.slice("refs/tags/v".length);
        require(tagVersion === version, `Tag version "${tagVersion}" does not match Cargo.toml version "${version}"`);
    }
    const tag = "v" + version;
    const archive = `zeo-${tag}-${values.target}.${values["archive-ext"]}`;
    const output = `version=${version}\ntag=${tag}\narchive=${archive}\n`;
    process.stdout.write(output);
    if (githubOutput) appendFileSync(githubOutput, output, "utf8");
}

function packageBinaries(binDir: string, output: string) {
    const zip = output.endsWith(".zip");
    require(zip || output.endsWith(".tar.gz"), "Unsupported archive format for " + output);
    const binaries = zip ? ["zeo.exe", "zeo-lsp.exe"] : ["zeo", "zeo-lsp"];
    for (const name of binaries) require(isFile(join(binDir, name)), "Missing release binary: " + join(binDir, name));
    parents(dirname(output));
    if (zip) {
        const archive = new AdmZip();
        for (const name of binaries) archive.addLocalFile(join(binDir, name), "bin");
        archive.writeZip(output);
    } else {
        const members: TarMember[] = [{ name: "bin", directory: true, mode: 0o755 }];
        for (const name of binaries) {
            const path = join(binDir, name);
            const stat = statSync(path);
            members.push({ name: "bin/" + name, mode: 0o755, path, size: stat.size, mtime: Math.trunc(stat.mtimeMs / 1000) });
        }
        const blocks: Buffer[] = [];
        writeTar(members, block => blocks.push(block));
        write(output, gzipSync(Buffer.concat(blocks)));
    }
}

export function extractZipVerified(archive: string, destDir: string): [string, string] {
    const expected = ["bin/zeo-lsp.exe", "bin/zeo.exe"];
    const zip = new AdmZip(bytes(archive));
    const entries = zip.getEntries();
    const names = new Set<string>();
    for (const entry of entries) {
        const name = entry.rawEntryName.toString("utf8");
        require(!entry.isDirectory, "Unexpected directory entry in zip: " + name);
        safeMember(name);
        require(!names.has(name), "Duplicate zip entry: " + name);
        names.add(name);
    }
    require(same([...names].sort(), expected), "Unexpected zip contents " + [...names].sort().join(", "));
    parents(join(destDir, "bin"));
    for (const entry of entries) {
        const data = entry.getData();
        require(data.length === entry.header.size, "Truncated zip entry: " + entry.entryName);
        write(join(destDir, entry.rawEntryName.toString("utf8")), data, { flag: "wx" });
    }
    return [join(destDir, "bin/zeo.exe"), join(destDir, "bin/zeo-lsp.exe")];
}

export function extractTarGzVerified(archive: string, destDir: string): [string, string] {
    const data = bytes(archive);
    require(data[0] === 31 && data[1] === 139, "Expected a gzip archive");
    const members = readTar(data);
    const expected = ["bin/zeo", "bin/zeo-lsp"];
    for (const [name, member] of members) {
        require(name === "bin" || expected.includes(name), "Unexpected tar entry: " + name);
        require(!!member.directory === (name === "bin"), "Unexpected tar entry type: " + name);
    }
    require(expected.every(name => members.has(name)), "Missing required tar binaries: " + expected.filter(name => !members.has(name)));
    parents(join(destDir, "bin"));
    for (const name of expected) {
        const destination = join(destDir, name);
        const member = members.get(name)!;
        write(destination, member.data!, { flag: "wx" });
        chmodSync(destination, member.mode & 0o777);
        try {
            accessSync(destination, constants.X_OK);
        } catch {
            throw Error("Extracted binary is not executable: " + destination);
        }
    }
    return [join(destDir, expected[0]), join(destDir, expected[1])];
}

export function lspFrame(payload: object) {
    const body = Buffer.from(JSON.stringify(payload));
    return Buffer.concat([Buffer.from(`Content-Length: ${body.length}\r\n\r\n`), body]);
}

interface LspReply {
    id?: number;
    error?: unknown;
    result?: { serverInfo?: { name: string; version: string } };
}

async function* messages(source: AsyncIterable<Buffer>): AsyncGenerator<LspReply> {
    let buffer = Buffer.alloc(0);
    for await (const data of source) {
        buffer = Buffer.concat([buffer, data]);
        while (true) {
            const header = buffer.indexOf("\r\n\r\n");
            if (header < 0) {
                require(buffer.length <= 8192, "Oversized zeo-lsp message header");
                break;
            }
            const match = /^content-length:\s*(\d+)\s*$/im.exec(buffer.toString("ascii", 0, header));
            const length = Number(match?.[1]);
            require(Number.isSafeInteger(length) && length <= 64 * 1024 * 1024,
                "Missing valid Content-Length header from zeo-lsp");
            if (buffer.length < header + 4 + length) break;
            yield JSON.parse(buffer.toString("utf8", header + 4, header + 4 + length)) as LspReply;
            buffer = buffer.subarray(header + 4 + length);
        }
    }
    require(!buffer.length, "Unexpected EOF reading zeo-lsp frame");
}

export async function verifyLspHandshake(binary: string, version: string, cwd: string) {
    const proc = spawn(binary, [], { cwd, stdio: "pipe", windowsHide: true });
    const closed = once(proc, "close");
    // Attach a rejection handler while protocol traffic is in flight.
    closed.catch(() => {});
    const stderr: Buffer[] = [];
    proc.stderr.on("data", (data: Buffer) => stderr.push(data));
    proc.stdin.on("error", () => {});
    const receive = messages(proc.stdout);
    const send = (payload: object) => proc.stdin.write(lspFrame({ jsonrpc: "2.0", ...payload }));
    async function reply(id: number) {
        for (let next; !(next = await receive.next()).done;) {
            const message = next.value;
            if (message.id !== id) continue;
            require(!Object.hasOwn(message, "error"), "zeo-lsp request failed: " + JSON.stringify(message.error));
            return message;
        }
        throw Error("Unexpected EOF reading zeo-lsp response");
    }
    const timer = setTimeout(() => proc.kill(), 15_000);
    try {
        send({ id: 1, method: "initialize", params: { capabilities: {} } });
        const info = (await reply(1)).result?.serverInfo;
        require(info?.name === "zeo-lsp", "Unexpected zeo-lsp serverInfo.name: " + JSON.stringify(info));
        require(info.version === version, `Unexpected zeo-lsp serverInfo.version: ${info.version} (expected ${version})`);
        send({ method: "initialized", params: {} });
        send({ id: 2, method: "shutdown", params: null });
        await reply(2);
        send({ method: "exit", params: null });
        proc.stdin.end();
        // Drain stdout until the child has closed all of its pipes.
        proc.stdout.resume();
        const [status] = await closed;
        require(status === 0, `zeo-lsp exited ${status}\n${Buffer.concat(stderr)}`);
    } finally {
        clearTimeout(timer);
        if (proc.exitCode === null && proc.signalCode === null) proc.kill();
        await closed.catch(() => {});
    }
}

function lines(output: Buffer) {
    return normalized(output).toString("utf8").replace(/\n$/, "").split("\n");
}

function smoke(zeo: string, standalone: boolean) {
    if (!standalone) verifyHostedInit(zeo);
    withTemp("zeo-release-smoke-", directory => {
        const project = join(directory, "smoke");
        const run = (...args: string[]) => checked([zeo, ...args], { cwd: project });
        if (standalone) {
            parents(join(project, "src/app"));
            write(join(project, "package.toml"), `manifest-version = 1

[package]
name = "smoke"
version = "0.1.0"
source-root = "src"

[targets.app]
kind = "executable"
root-module = "app"
`);
            write(join(project, "src/app/main.zeo"), `fn answer() -> i32 {
    return 42;
}

fn main() -> i32 {
    if answer() == 42 {
        return 0;
    }
    return 1;
}

test "answer is 42" {
    if answer() != 42 {
        return Result.Err(1);
    }
}
`);
        } else {
            checked([zeo, "init", "smoke"], { cwd: directory });
            run("fetch");
        }
        const locked = standalone ? [] : ["--locked"];
        run("fmt", "--check");
        run("check", ...locked);
        run("lint", ...locked, "--deny-warnings");
        const tests = run("test", ...locked);
        require(lines(tests).includes("1 passed; 0 failed"), "Unexpected smoke test output:\n" + tests);
        const shipping = join("build", "app-shipping" + EXE);
        run("build", "-o", shipping, "--profile", "shipping", ...locked);
        const app = checked([realpathSync(join(project, shipping))], { cwd: project });
        if (!standalone) require(lines(app).join("\n") === "Hello from Zeo!", "Unexpected shipping executable output: " + app);
    });
}

async function verify(path: string, version: string, standalone: boolean) {
    const archive = realpathSync(path);
    const tmp = mkdtempSync(join(tmpdir(), "zeo-release-verify-"));
    try {
        require(archive.endsWith(".zip") || archive.endsWith(".tar.gz"), "Unsupported archive format for " + archive);
        const [zeo, lsp] = archive.endsWith(".zip") ? extractZipVerified(archive, tmp) : extractTarGzVerified(archive, tmp);
        const zeoVersion = checked([zeo, "--version"], { cwd: tmp }).toString().trim();
        const lspVersion = checked([lsp, "--version"], { cwd: tmp }).toString().trim();
        require(zeoVersion === "zeo " + version, `Unexpected zeo version output: ${zeoVersion} (expected zeo ${version})`);
        require(lspVersion === "zeo-lsp " + version, `Unexpected zeo-lsp version output: ${lspVersion} (expected zeo-lsp ${version})`);
        await verifyLspHandshake(lsp, version, tmp);
        smoke(zeo, standalone);
        console.log(`Verified ${basename(archive)}: ${zeoVersion}, ${lspVersion}, zeo-lsp handshake, ${standalone ? "standalone smoke" : "hosted quickstart"} + shipping build`);
    } finally {
        rmSync(tmp, { recursive: true, force: true });
    }
}

export async function main([mode, ...args]: string[]): Promise<number> {
    if (mode === "--help" || mode === "-h" || args.includes("--help") || args.includes("-h")) {
        console.log(`Usage: release_archive meta --manifest FILE --target HOST --archive-ext EXT --expected-arch ARCH [--ref REF] [--github-output FILE]
       release_archive package --bin-dir DIR --output FILE
       release_archive verify --archive FILE --expected-version VERSION [--skip-hosted-std]`);
        return 0;
    }
    try {
        if (mode === "meta") {
            const values = command(args, ["manifest", "target", "archive-ext", "expected-arch"], ["ref", "github-output"]);
            meta(values, values.ref as string | undefined, values["github-output"] as string | undefined);
        } else if (mode === "package") {
            const values = command(args, ["bin-dir", "output"]);
            packageBinaries(values["bin-dir"], values.output);
        } else {
            require(mode === "verify", "Expected meta, package or verify");
            const values = command(args, ["archive", "expected-version"], [], ["skip-hosted-std"]);
            await verify(values.archive, values["expected-version"], Boolean(values["skip-hosted-std"]));
        }
        return 0;
    } catch (error) {
        console.error(error instanceof Error ? error.message : error);
        return 1;
    }
}
direct(import.meta, main);
