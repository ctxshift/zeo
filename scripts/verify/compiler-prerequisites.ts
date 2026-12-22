import { createHash } from "node:crypto";
import { cpSync, existsSync, readFileSync, realpathSync } from "node:fs";
import { machine, release, type, version } from "node:os";
import { basename, join, resolve } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { cli, digest, lines, newDirectory, require, singleDiagnostic, text, windows, type Diagnostic } from "./common.ts";
import { Evidence, verifyWorkload } from "./compiler-prerequisite-workload.ts";

const root = resolve(import.meta.dirname, "../..");
const fixture = join(root, "tests/fixtures/compiler-prerequisites");
const stdlib = "https://github.com/ctxshift/zeo-stdlib";
const stdlibCommit = "59df92b73078f87db49562b3c1d2c3d0cb1ee43c";
const archives = [
    ["zeo-std", "0.2.11", "9cc9a310c79bf79b70ec1ab40b5334b404a3dc6b130e38e50022aaa9698ff351"],
    ["zeo-core", "0.2.7", "4bc2a5af51f8ff9e250432a8b59246268a9a546015fb6bc668d51e7a5110d0e9"],
] as const;
const rejections = [
    ["missing_module", "E0204", "not found"],
    ["integer_width", "E0001", "outside u24 range"],
    ["incomplete_match", "E0302", "non-exhaustive match"],
    ["recursive_value", "E0001", "recursive value type has no finite layout"],
    ["borrowed_node", "E0302", "owner slots require a type without borrowed fields"],
    ["missing_cleanup", "E0302", "unreleased resource owner 'source'"],
    ["live_region", "E0302", "live borrow"],
] as const;

async function verifyArchives(evidence: Evidence): Promise<void> {
    const tags = archives.map(([name, version]) => `refs/tags/${name}-v${version}`);
    const result = evidence.run("stdlib-tags", ["git", "ls-remote", stdlib, ...tags], root);
    const refs = Object.fromEntries(lines(text(result.stdout)).map((line) => {
        const [commit, tag, extra] = line.trim().split(/\s+/);
        require(tag && extra === undefined, `Invalid ls-remote output: ${line}`);
        return [tag, commit];
    }));
    require(isDeepStrictEqual(refs, Object.fromEntries(tags.map((tag) => [tag, stdlibCommit]))),
        "Std/Core source revision mismatch");
    const receipts = [];
    for (const [name, version, expected] of archives) {
        const url = `${stdlib}/releases/download/${name}-v${version}/${name}-${version}.tar.gz`;
        const response = await fetch(url, {
            headers: { "Accept-Encoding": "identity" },
            signal: AbortSignal.timeout(60_000),
        });
        if (!response.ok || !response.body) {
            await response.body?.cancel();
            throw new Error(`Downloading ${url} returned HTTP ${response.status}`);
        }
        const hash = createHash("sha256");
        let size = 0;
        for await (const chunk of response.body) {
            size += chunk.length;
            require(size <= 64 * 1024 * 1024, `Archive exceeds 64 MiB for ${name} ${version}`);
            hash.update(chunk);
        }
        const actual = hash.digest("hex");
        require(actual === expected, `Archive SHA-256 mismatch for ${name} ${version}: ${actual}`);
        receipts.push({ url, sha256: actual, source_commit: stdlibCommit });
    }
    evidence.record("archives", receipts);
}

// Match POSIX shlex tokenization without invoking a shell.
export function compilerWords(command: string): string[] {
    const words: string[] = [];
    let word = "";
    let inWord = false;
    let quote = "";
    for (let index = 0; index < command.length; index++) {
        const char = command[index];
        if (char === "\\" && quote !== "'") {
            const next = command[++index];
            require(next !== undefined, "No escaped character in CC");
            if (quote && next !== quote && next !== "\\") word += "\\";
            word += next;
            inWord = true;
        } else if (quote) {
            if (char === quote) quote = "";
            else word += char;
        } else if (char === "'" || char === '"') {
            quote = char;
            inWord = true;
        } else if (" \t\n\r".includes(char)) {
            if (inWord) words.push(word);
            word = "";
            inWord = false;
        } else {
            word += char;
            inWord = true;
        }
    }
    require(!quote, "No closing quotation in CC");
    if (inWord) words.push(word);
    return words;
}

function recordToolchain(evidence: Evidence): void {
    evidence.run("source", ["git", "rev-parse", "HEAD", "HEAD:Cargo.lock", "HEAD:editors/vscode/package-lock.json"], root);
    evidence.run("rustc", ["rustc", "-vV"], root);
    evidence.run("cargo", ["cargo", "-V"], root);
    if (windows) {
        evidence.run("c-compiler", ["cl.exe", "/Bv"], root, { codes: [0, 2] });
        evidence.run("linker", ["link.exe", "/?"], root, { codes: [0, 1100] });
        evidence.run("archiver", ["lib.exe", "/?"], root, { codes: [0, 1100] });
    } else {
        evidence.run("c-compiler", [...compilerWords(process.env.CC || "cc"), "-v"], root);
        evidence.run("linker", ["ld", "-v"], root, { codes: [0, 1] });
        if (process.platform === "darwin") {
            evidence.run("sdk", ["xcrun", "--show-sdk-version"], root);
            evidence.run("archiver", ["xcrun", "--find", "ar"], root);
        } else {
            evidence.run("sdk", ["getconf", "GNU_LIBC_VERSION"], root);
            evidence.run("archiver", ["ar", "--version"], root);
        }
    }
}

function verifyRejections(evidence: Evidence, zeo: string, work: string): void {
    for (const [name, code, message] of rejections) {
        const path = join("reject", name + ".zeo");
        const diagnostics: Diagnostic[] = [];
        for (const action of ["check", "emit-c", "build"]) {
            const step = `${action}-${name}`;
            const output = step + (windows ? ".exe" : ".out");
            const args = action === "check" ? [] : ["-o", output];
            const result = evidence.run(step, [zeo, action, path, ...args, "--diagnostic-format=json"], work, { codes: [1] });
            require(result.stdout.length === 0, `Unexpected stdout in ${step}`);
            const diagnostic = singleDiagnostic(result.stderr, step);
            const primary = diagnostic.primary;
            require(diagnostic.severity === "error" && diagnostic.code === code
                && diagnostic.message.includes(message) && primary && basename(primary.path) === basename(path),
            `Unexpected diagnostic in ${step}. See ${evidence.directory}`);
            require(!existsSync(join(work, output)), `${step} published output`);
            diagnostics.push(diagnostic);
        }
        require(diagnostics.every((diagnostic) => isDeepStrictEqual(diagnostic, diagnostics[0])),
            `Diagnostic differs across CLI commands for ${name}`);
    }
}

function hostRelease(): string {
    const osRelease = release();
    if (!windows) return osRelease;
    const build = Number(osRelease.split(".")[2]);
    if (!/\bServer\b/i.test(version())) return build >= 22000 ? "11" : "10";
    const serverBuilds = [[26100, "2025Server"], [20348, "2022Server"], [17763, "2019Server"]] as const;
    return serverBuilds.find(([threshold]) => build >= threshold)?.[1] ?? "2016Server";
}

function host(zeo: string) {
    const sdk = Object.fromEntries(["WindowsSDKVersion", "VCToolsVersion", "SDKROOT"]
        .filter((name) => process.env[name] !== undefined).map((name) => [name, process.env[name]]));
    const system = windows ? "Windows" : type();
    const architecture = windows ? process.env.PROCESSOR_ARCHITEW6432 ?? process.env.PROCESSOR_ARCHITECTURE ?? machine() : machine();
    return { system, machine: architecture, release: hostRelease(), compiler_sha256: digest(zeo), sdk };
}

export function main(args: string[]): Promise<number> {
    return cli("compiler-prerequisites", "Run the pinned Zeo compiler workload probes on the current native host.", args, {
        zeo: { required: true },
        out: { required: true, help: "a new directory for work and evidence" },
    }, async ({ zeo, out }) => {
        const executable = realpathSync(zeo);
        const output = newDirectory(out);
        const evidence = new Evidence(join(output, "evidence"));
        evidence.record("host", host(executable));
        recordToolchain(evidence);
        await verifyArchives(evidence);
        const work = join(output, "package");
        cpSync(fixture, work, {
            recursive: true,
            filter: (path) => ![".zeo-cache", ".zeo-packages", "build"].includes(basename(path)),
        });
        const manifest = "package.toml";
        const lock = join(work, "package.lock");
        const before = digest(lock);
        evidence.run("build-info", [executable, "--build-info"], work);
        const packages = ["--package-cache", join(work, ".zeo-packages")];
        evidence.run("fetch", [executable, "fetch", manifest, ...packages], work);
        require(digest(lock) === before, "fetch changed package.lock");
        evidence.record("package-lock", { sha256: before, contents: text(readFileSync(lock)) });
        evidence.run("fmt", [executable, "fmt", manifest, "--check"], work);
        evidence.run("check", [executable, "check", manifest, "--locked", ...packages], work);
        const tests = evidence.run("test", [executable, "test", manifest, "--locked", ...packages], work);
        require(lines(text(tests.stdout)).includes("1 passed; 0 failed"), "Unexpected Zeo test summary");
        const binary = join(output, windows ? "compiler probe.exe" : "compiler probe");
        evidence.run("build", [
            executable, "build", manifest, "--locked", ...packages, "--profile", "iteration",
            "--runtime-checks", "on", "--linker", "system", "-o", binary,
        ], work);
        const workloadCount = verifyWorkload(evidence, binary, output);
        verifyRejections(evidence, executable, work);
        require(digest(lock) === before, "Qualification changed package.lock");
        console.log(`PASS: 1 Zeo test, ${workloadCount} native workloads, ${rejections.length * 3} compiler rejections`);
    });
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2));
