import { spawn } from "node:child_process";
import { once } from "node:events";
import { chmodSync, copyFileSync, mkdirSync, realpathSync, writeFileSync } from "node:fs";
import { basename, dirname, join, relative, toNamespacedPath } from "node:path";
import { createInterface } from "node:readline";
import { isDeepStrictEqual } from "node:util";
import { cli, command, digest, exitCode, inventory, lines, newDirectory, record, require, singleDiagnostic, text, windows } from "./common.ts";

const jsonFormat = "--diagnostic-format=json";
const spanFields = ["byte_start", "byte_end", "line", "column", "end_line", "end_column"] as const;
type Span = readonly [number, number, number, number, number, number];
type Argument = string | number;

class Run {
    readonly inputs: string;
    readonly evidence: string;
    readonly standalone: string;
    readonly seed: string;
    readonly driver: string;
    readonly isolatedEnv: NodeJS.ProcessEnv;
    commands = 0;

    constructor(output: string, seed: string, driver: string) {
        this.seed = seed;
        this.inputs = join(output, "workspace");
        this.evidence = join(output, "evidence");
        this.standalone = join(output, "standalone");
        const emptyPath = join(output, "empty-path");
        for (const directory of [this.inputs, this.evidence, this.standalone, emptyPath]) mkdirSync(directory);
        this.driver = join(this.standalone, basename(driver));
        copyFileSync(driver, this.driver);
        chmodSync(this.driver, 0o755);
        // Run only the standalone driver with an empty executable search path.
        this.isolatedEnv = { PATH: emptyPath };
        if (windows) this.isolatedEnv.SYSTEMROOT = process.env.SYSTEMROOT;
    }

    command(name: string, program: string, args: Argument[], status: number, cwd = this.inputs) {
        const argv = [program, ...args.map(String)];
        const result = command(argv, cwd, 60, program === this.driver ? this.isolatedEnv : undefined);
        if (result.error) throw result.error;
        const exit = exitCode(result.status, result.signal);
        writeFileSync(join(this.evidence, name + ".stdout"), result.stdout);
        writeFileSync(join(this.evidence, name + ".stderr"), result.stderr);
        record(join(this.evidence, name + ".json"), { command: argv, cwd, exit });
        this.commands++;
        require(exit === status, `${name} exited ${exit}. See ${this.evidence}`);
        return result;
    }

    rejection(name: string, program: string, args: Argument[], cwd = this.inputs) {
        const result = this.command(name, program, [...args, jsonFormat], 1, cwd);
        require(result.stdout.length === 0, `${name} wrote to stdout`);
        const diagnostic = singleDiagnostic(result.stderr, name);
        require(diagnostic.severity === "error", `${name} did not report an error`);
        return diagnostic;
    }

    expectError(name: string, args: Argument[], message: string, cwd = this.inputs): void {
        const diagnostic = this.rejection(name, this.driver, args, cwd);
        require(diagnostic.code === "E9000", `${name} used an unexpected code`);
        require(diagnostic.message === message, `${name} reported ${JSON.stringify(diagnostic.message)}`);
        require(diagnostic.primary === null, `${name} unexpectedly has a source location`);
    }
}

function spanLocation(path: string, span: Span) {
    return { path, ...Object.fromEntries(spanFields.map((key, index) => [key, span[index]])) };
}

function missingSource(message: string, path: string): boolean {
    return message.startsWith(path + ":")
        && (message.endsWith("(os error 2)") || (windows && message.endsWith("(os error 3)")));
}

function verifyLoads(run: Run, inputs: Record<string, Buffer>): void {
    for (const [index, [path, data]] of Object.entries(inputs).entries()) {
        if (path === "invalid.zeo") continue;
        const result = run.command(`load-${index}`, run.driver, ["source", path], 0);
        require(result.stdout.equals(data) && result.stderr.length === 0, `source bytes changed for ${path}`);
    }
    for (const [index, path] of ["valid.zeo", "bom.zeo"].entries()) {
        const result = run.command(`rust-valid-${index}`, run.seed, ["check", path], 0);
        require(result.stderr.length === 0, `Rust rejected source bytes from ${path}`);
    }
    const invalid = run.rejection("rust-invalid-encoding", run.seed, ["check", "invalid.zeo"]);
    require(invalid.code === "E9000" && invalid.primary === null, "Rust invalid UTF-8 changed");
    for (const stage of ["source", "check"]) {
        run.expectError(`${stage}-invalid-encoding`, [stage, "invalid.zeo"], invalid.message);
    }
    for (const [index, path] of ["missing.zeo", "absent/source.zeo"].entries()) {
        const reference = run.rejection(`rust-missing-${index}`, run.seed, ["check", path]);
        require(reference.code === "E9000" && reference.primary === null && missingSource(reference.message, path),
            `Rust did not report a missing source for ${path}`);
        for (const stage of ["source", "check"]) {
            run.expectError(`${stage}-missing-${index}`, [stage, path], `${path}: source file not found`);
        }
    }
}

function verifyLocations(run: Run): void {
    const cases = [
        ["café dir/source.zeo", "E0301", [59, 63, 1, 56, 1, 60]],
        ["other dir/source.zeo", "E0301", [41, 45, 2, 27, 2, 31]],
        ["eof.zeo", "E0001", [20, 20, 2, 1, 2, 1]],
        ["empty.zeo", "E0001", [0, 0, 1, 1, 1, 1]],
    ] as const;
    for (const [index, [path, code, expected]] of cases.entries()) {
        const reference = run.rejection(`rust-span-${index}`, run.seed, ["check", path]);
        const location = reference.primary;
        require(reference.code === code && location?.path.replaceAll("\\", "/") === path, "Rust fixture changed");
        require(isDeepStrictEqual(spanFields.map((key) => location[key]), expected), `Rust coordinates changed for ${path}`);
        const args = ["diagnostic", path, location.byte_start, location.byte_end];
        const actual = run.rejection(`zeo-span-${index}`, run.driver, args);
        require(actual.code === "EDEV" && actual.message === "requested source span", "unexpected diagnostic from the span stage");
        require(isDeepStrictEqual(actual.primary, spanLocation(path, expected)), `wrong range for ${path}`);
        const human = run.command(`zeo-human-${index}`, run.driver, args, 1);
        const expectedHeader = `${path}:${location.line}:${location.column}: error: requested source span [EDEV]`;
        require(human.stdout.length === 0 && isDeepStrictEqual(lines(text(human.stderr)), [expectedHeader]),
            `wrong human location for ${path}`);
    }
}

function write(path: string, data: Buffer | string): void {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, data);
}

function paddedPath(root: string, name: string, length: number, data: Buffer): string {
    // JS string length counts UTF-16 code units, including Windows surrogate pairs.
    const padding = length - join(root, name).length - 1;
    require(padding > 0 && padding <= 255, "choose a shorter --out directory for Windows path fixtures");
    const path = join(root, "a".repeat(padding), name);
    require(path.length === length, "incorrect Windows fixture path length");
    write(toNamespacedPath(path), data);
    return path;
}

function windowsFixtures(workspace: string, data: Buffer): Map<number, string> {
    const root = join(workspace, "long");
    return new Map([
        [259, paddedPath(root, "input.zeo", 259, data)],
        [260, paddedPath(root, "input.zeo", 260, data)],
        [280, paddedPath(root, "b".repeat(18) + "café-🙂.zeo", 280, data)],
    ]);
}

function windowsBoundaryFixtures(workspace: string, data: Buffer) {
    const root = join(workspace, "boundary");
    const normalized = new Map([257, 258, 259, 260].map((units) => [units, paddedPath(root, "input.zeo", units, data)]));
    const long = new Map<number, string>();
    // Include spellings up to the 4096-byte argument capacity and relative
    // inputs whose absolute paths exceed it.
    const longestRelative = Buffer.byteLength(workspace) + 1 + 4096;
    for (const size of [4091, 4092, 4095, 4096, 4120, longestRelative]) {
        let folder = join(root, "wide");
        const component = "漢".repeat(60);
        while (Buffer.byteLength(join(folder, component)) + 6 < size) folder = join(folder, component);
        const name = "x".repeat(size - Buffer.byteLength(join(folder, ".zeo"))) + ".zeo";
        const path = join(folder, name);
        require(Buffer.byteLength(path) === size, "incorrect Windows fixture byte length");
        write(toNamespacedPath(path), data);
        long.set(size, path);
    }
    return { normalized, long };
}

function verifyWindowsPath(run: Run, name: string, cwd: string, identity: string, data: Buffer, span: Span = [0, 2, 1, 1, 1, 3]): void {
    const seed = run.command(`${name}-rust`, run.seed, ["check", identity], 0, cwd);
    require(seed.stderr.length === 0, `Rust rejected ${name}`);
    const result = run.command(`${name}-source`, run.driver, ["source", identity], 0, cwd);
    require(result.stdout.equals(data) && result.stderr.length === 0, `${name} changed the source bytes`);
    const diagnostic = run.rejection(`${name}-diagnostic`, run.driver, ["diagnostic", identity, ...span.slice(0, 2)], cwd);
    require(diagnostic.code === "EDEV" && isDeepStrictEqual(diagnostic.primary, spanLocation(identity, span)),
        `${name} changed the supplied path or diagnostic location`);
}

function verifyWindowsMissing(run: Run, name: string, cwd: string, identity: string): void {
    const seed = run.rejection(`${name}-rust`, run.seed, ["check", identity], cwd);
    require(seed.code === "E9000" && seed.primary === null && missingSource(seed.message, identity),
        `Rust did not report a missing file for ${name}`);
    run.expectError(`${name}-source`, ["source", identity], `${identity}: source file not found`, cwd);
    run.expectError(`${name}-diagnostic`, ["diagnostic", identity, 0, 2], `${identity}: source file not found`, cwd);
}

export async function withWindowsDeleteAccess(path: string, check: () => void): Promise<void> {
    // Node's file APIs cannot request DELETE access without deleting the file.
    // Keep the Win32 handle alive until the parent finishes the sharing checks.
    const script = `
$ErrorActionPreference = 'Stop'
Add-Type @'
using System.Runtime.InteropServices;
using Microsoft.Win32.SafeHandles;
public static class ZeoDeleteShare {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, ExactSpelling = true, SetLastError = true)]
    public static extern SafeFileHandle CreateFileW(string path, uint access, uint share,
        System.IntPtr security, uint disposition, uint flags, System.IntPtr template);
}
'@
$handle = [ZeoDeleteShare]::CreateFileW($env:ZEO_VERIFY_SHARE_PATH, 0x10000, 7, [IntPtr]::Zero, 3, 0, [IntPtr]::Zero)
if ($handle.IsInvalid) { throw [ComponentModel.Win32Exception]::new([Runtime.InteropServices.Marshal]::GetLastWin32Error()) }
try {
    [Console]::WriteLine("ready")
    [Console]::ReadLine() | Out-Null
} finally {
    $handle.Dispose()
}
`;
    const child = spawn("powershell.exe", ["-NoProfile", "-NonInteractive", "-EncodedCommand",
        Buffer.from(script, "utf16le").toString("base64")], {
        env: { ...process.env, ZEO_VERIFY_SHARE_PATH: path },
        windowsHide: true,
    });
    let stderr = "";
    child.stderr.setEncoding("utf8").on("data", (chunk) => { stderr += chunk; });
    child.stdin.on("error", () => { /* The helper can exit before reading stdin. */ });
    const reader = createInterface({ input: child.stdout });
    const closed = new Promise<number | null>((done) => {
        child.on("error", (error) => { stderr += error.message; });
        child.once("close", (status) => done(status));
    });
    let status: number | null;
    try {
        const first = await Promise.race([
            once(reader, "line", { signal: AbortSignal.timeout(30_000) }).then(([line]) => line),
            closed.then(() => undefined),
        ]);
        require(first === "ready", `Could not open the Windows sharing fixture: ${stderr}`);
        check();
    } finally {
        reader.close();
        child.stdin.end();
        const timeout = setTimeout(() => child.kill(), 5_000);
        try {
            status = await closed;
        } finally {
            clearTimeout(timeout);
        }
    }
    require(status === 0, `Windows sharing helper exited ${status}: ${stderr}`);
}

function verifyWindowsPaths(run: Run, files: Map<number, string>, data: Buffer): void {
    for (const [length, path] of files) {
        const cases = [
            ["absolute", run.inputs, path],
            ["relative", run.inputs, relative(run.inputs, path)],
            ["extended", run.inputs, toNamespacedPath(path)],
        ];
        if (length >= 260) cases.push(["short-relative", dirname(path), basename(path)]);
        if (length === 280) {
            const folder = basename(dirname(path));
            cases.push(["normalized-relative", run.inputs, `long/./${folder}/../${folder}/${basename(path)}`]);
        }
        for (const [kind, cwd, identity] of cases) verifyWindowsPath(run, `path-${length}-${kind}`, cwd, identity, data);
    }
    const missing = join(dirname(files.get(280)!), "absent-🙂.zeo");
    for (const [kind, cwd, identity] of [
        ["absolute", run.inputs, missing],
        ["extended", run.inputs, toNamespacedPath(missing)],
        ["relative", dirname(missing), basename(missing)],
    ]) verifyWindowsMissing(run, `path-missing-${kind}`, cwd, identity);
}

function verifyWindowsBoundaries(run: Run, normalized: Map<number, string>, long: Map<number, string>, data: Buffer): void {
    for (const [units, path] of normalized) {
        const parent = dirname(path);
        const name = basename(path);
        for (const [kind, cwd, identity] of [
            ["plain", parent, name],
            ["dot", parent, ".\\" + name],
            ["parent", parent, "unused\\..\\" + name],
            ["absolute-dot", run.inputs, parent + "\\.\\" + name],
            ["duplicate", run.inputs, parent + "\\\\" + name],
            ["relative-dot", run.inputs, ".\\" + relative(run.inputs, path)],
        ]) verifyWindowsPath(run, `normalize-${units}-${kind}`, cwd, identity, data);
    }
    for (const count of [130, 500, 1990]) {
        verifyWindowsPath(run, `normalize-short-${count}`, run.inputs, ".\\".repeat(count) + "valid.zeo", data);
    }
    verifyWindowsPath(run, "normalize-short-parent", run.inputs, "unused\\..\\".repeat(70) + "valid.zeo", data);
    const span: Span = [3, 15, 1, 4, 2, 1];
    for (const [size, path] of long) {
        verifyWindowsPath(run, `wide-${size}-relative`, run.inputs, relative(run.inputs, path), data, span);
        if (size <= 4096) verifyWindowsPath(run, `wide-${size}-absolute`, run.inputs, path, data, span);
        const verbatim = toNamespacedPath(path);
        if (Buffer.byteLength(verbatim) <= 4096) verifyWindowsPath(run, `wide-${size}-extended`, run.inputs, verbatim, data, span);
    }
    const path = long.get(4092)!;
    const missing = join(dirname(path), "m" + basename(path).slice(1));
    for (const [kind, cwd, identity] of [
        ["normalized", dirname(normalized.get(258)!), ".\\missing.zeo"],
        ["wide-absolute", run.inputs, missing],
        ["wide-relative", run.inputs, relative(run.inputs, missing)],
        ["wide-extended", run.inputs, toNamespacedPath(missing)],
    ]) verifyWindowsMissing(run, `boundary-missing-${kind}`, cwd, identity);
}

function verifyRejections(run: Run): void {
    const spans = [
        [1, 0, "byte span must be ordered and within the source"],
        [0, 9999, "byte span must be ordered and within the source"],
        [7, 8, "byte span endpoints must lie on UTF-8 scalar boundaries"],
        ["-1", 0, "expected a nonnegative decimal byte offset"],
        ["999999999999999999999999999", 0, "expected a nonnegative decimal byte offset"],
    ] as const;
    for (const [index, [start, end, message]] of spans.entries()) {
        run.expectError(`bad-span-${index}`, ["diagnostic", "valid.zeo", start, end], message);
    }
    run.expectError("empty-command", [], "expected a command (see --help)");
    run.expectError("missing-argument", ["source"], "wrong number of arguments for command (see --help)");
    run.expectError("extra-argument", ["source", "valid.zeo", "extra"], "wrong number of arguments for command (see --help)");
    run.expectError("package", ["check", "package.toml"], "package.toml: only loose .zeo sources are supported");
    run.expectError("directory", ["source", "directory.zeo"], "directory.zeo: source path must be a regular file");
    run.command("check-valid", run.driver, ["check", "valid.zeo"], 0);
    const eof = run.rejection("check-eof", run.driver, ["check", "eof.zeo"]);
    require(eof.code === "E0001" && eof.message.includes("expected"), "check did not report the parse error");
    for (const action of ["emit-c", "build", "run", "test", "fmt", "lint", "fetch", "verify"]) {
        const args = [action, "valid.zeo", "-o", "must-not-publish"];
        run.expectError(`unsupported-${action}`, args, "command is unsupported in the development driver (see --help)");
    }
}

export function main(args: string[]): Promise<number> {
    return cli("compiler-driver", "Compare the native Zeo development driver's source stage with the Rust seed.", args, {
        seed: { required: true, help: "independently reconstructed Rust seed" },
        driver: { required: true, help: "native zeo-dev built from compiler/package.lock" },
        out: { required: true, help: "new directory for receipts and isolated inputs" },
    }, async (options) => {
        const seed = realpathSync(options.seed);
        const driver = realpathSync(options.driver);
        require(digest(seed) !== digest(driver), "the driver must be distinct from the Rust seed");
        const output = newDirectory(options.out);
        const run = new Run(output, seed, driver);
        const inputs = {
            "valid.zeo": Buffer.from("// café 🙂\r\nfn main() -> i32 { return 0; }\r\n"),
            "bom.zeo": Buffer.from("\uFEFFfn main() -> i32 { return 0; }"),
            "café dir/source.zeo": Buffer.from('fn main() -> i32 { const name: Text = "café 🙂"; return true; }\r\n'),
            "other dir/source.zeo": Buffer.from("// café 🙂\r\nfn main() -> i32 { return true; }\r\n"),
            "eof.zeo": Buffer.from("fn main() -> i32 {\r\n"),
            "empty.zeo": Buffer.alloc(0),
            "invalid.zeo": Buffer.from([255]),
        };
        for (const [name, data] of Object.entries(inputs)) write(join(run.inputs, name), data);
        mkdirSync(join(run.inputs, "directory.zeo"));
        writeFileSync(join(run.inputs, "package.toml"), "manifest-version = 1\n");
        const scanRoot = toNamespacedPath(run.inputs);
        const valid = inputs["valid.zeo"];
        const files = windows ? windowsFixtures(run.inputs, valid) : null;
        const boundaries = windows ? windowsBoundaryFixtures(run.inputs, valid) : null;
        const before = inventory(scanRoot);
        verifyLoads(run, inputs);
        verifyLocations(run);
        verifyRejections(run);
        if (files && boundaries) {
            await withWindowsDeleteAccess(join(run.inputs, "valid.zeo"), () => {
                verifyWindowsPath(run, "shared-delete", run.inputs, "valid.zeo", valid);
            });
            verifyWindowsPaths(run, files, valid);
            verifyWindowsBoundaries(run, boundaries.normalized, boundaries.long, valid);
        }
        const help = run.command("help", run.driver, ["--help"], 0);
        require(help.stdout.includes("Zeo compiler development driver") && help.stderr.length === 0, "unexpected help");
        require(isDeepStrictEqual(inventory(scanRoot), before), "a driver or oracle command changed or published files");
        require(isDeepStrictEqual(inventory(run.standalone), { [basename(driver)]: digest(driver) }), "standalone binary directory changed");
        record(join(output, "report.json"), { observations: run.commands, seed_sha256: digest(seed), driver_sha256: digest(driver) });
        console.log(`${run.commands} driver and Rust observations passed. Evidence in ${run.evidence}`);
    });
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2));
