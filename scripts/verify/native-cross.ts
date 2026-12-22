import { deepStrictEqual, ok } from "node:assert/strict";
import {
    accessSync, appendFileSync, chmodSync, constants, existsSync, linkSync, mkdirSync, readFileSync,
    readdirSync, realpathSync, statSync, writeFileSync,
} from "node:fs";
import { arch, platform } from "node:os";
import { delimiter, dirname, extname, join, relative, resolve, sep } from "node:path";
import { inspect } from "node:util";
import { cli, command, digest, exitCode, UsageError, windows } from "./common.ts";

const targets = [
    ["x86_64-linux", "linux-x64", "x86_64-linux-gnu", 1, 42],
    ["aarch64-linux", "linux-arm64", "aarch64-linux-gnu", 2, 44],
    ["aarch64-macos", "macos-arm64", "aarch64-macos", 3, 45],
] as const;
const architectures: Record<string, string> = { x64: "x86_64", arm64: "aarch64" };
const systems: Record<string, string> = { win32: "windows", darwin: "macos" };
const architecture = windows
    ? (process.env.PROCESSOR_ARCHITEW6432 ?? process.env.PROCESSOR_ARCHITECTURE ?? arch()).toLowerCase() : arch();
const hostArch = architecture === "amd64" ? "x86_64" : architectures[architecture] ?? architecture;
const hostOs = systems[platform()] ?? platform();
const host = `${hostArch}-${hostOs}`;
const libraryFixtures = ["loose", "manifest"] as const;
type LibraryFixture = typeof libraryFixtures[number];
type Lane = "seed" | "candidate";
type Build = (label: string, source: string, output: string, args: readonly string[], options?: {
    cc?: string;
    status?: number;
}) => ReturnType<typeof command>;

class Replay {
    readonly out: string;
    readonly zig: string;
    readonly evidence: string;
    readonly cc: string;
    count = 0;

    constructor(out: string, zig: string) {
        this.out = out;
        this.zig = zig;
        mkdirSync(out, { recursive: true });
        this.evidence = join(out, "evidence");
        mkdirSync(this.evidence);
        this.cc = `"${zig}" cc`;
    }

    run(label: string, argv: string[], cwd: string, status = 0, cc: string | null = null) {
        this.count++;
        const env = { ...process.env };
        if (cc !== null) env.CC = cc;
        const result = command(argv, cwd, 180, env);
        if (result.error) throw result.error;
        const receipt = join(this.evidence, `${String(this.count).padStart(3, "0")}-${label}`);
        const exit = exitCode(result.status, result.signal);
        writeFileSync(receipt + ".stdout", result.stdout);
        writeFileSync(receipt + ".stderr", result.stderr);
        writeFileSync(receipt + ".json", JSON.stringify({ argv, cwd, CC: cc, exit }));
        if (exit !== status) throw new Error(`${label}: expected exit ${status}, got ${exit}: ${inspect(result.stderr.toString())}`);
        return result;
    }

    prepare(work: string): void {
        const native = join(work, "native");
        const app = join(work, "app");
        write(join(app, "package.toml"), `manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[dependencies]
native = { path = '../native' }
[targets.app]
kind = 'executable'
root-module = 'app'
`);
        write(join(app, "src/app/main.zeo"), `use intrinsic;
extern C fn config_value() -> i32;
extern C fn from_archive() -> i32;
extern C fn from_object() -> i32;
fn main() -> i32 {
    const arch = comptime if intrinsic.comptime.is_x86_64() { 1 } else { 2 };
    unsafe { return arch + config_value() + from_archive() + from_object(); }
}
`);
        let config = `manifest-version = 1
[package]
name = 'native'
version = '0.1.0'
source-root = 'src'
[c]
sources = ['src/config.c']
`;
        write(join(native, "src/config.c"), `#include <value.h>
#if EXPECTED != VALUE
#error incorrect C overlay
#endif
#if (VALUE == 1 && !(defined(__x86_64__) && defined(__linux__))) || (VALUE == 2 && !(defined(__aarch64__) && defined(__linux__))) || (VALUE == 3 && !(defined(__aarch64__) && defined(__APPLE__)))
#error wrong target for package C
#endif
int config_value(void) { return VALUE; }
`);
        write(join(work, "archive.c"), "int from_archive(void) { return 30; }\n");
        write(join(work, "explicit.c"), "int from_object(void) { return 10; }\n");
        for (const [, overlay, triple, value] of targets) {
            const directory = join(native, "src", overlay);
            write(join(directory, "value.h"), `#define VALUE ${value}\n`);
            config += `[c.${overlay}]
defines = { EXPECTED = '${value}' }
include-dirs = ['src/${overlay}']
[native-assets.${overlay}]
link-inputs = ['src/${overlay}/libanswer.a']
`;
            for (const name of ["archive", "explicit"]) {
                this.run("compile-fixture", [this.zig, "cc", "-target", triple, "-c", join(work, name + ".c"),
                    "-o", join(directory, name + ".o")], work);
            }
            this.run("archive-fixture", [this.zig, "ar", "rcs", join(directory, "libanswer.a"), join(directory, "archive.o")], work);
        }
        write(join(native, "package.toml"), config);
        this.run("ios-fixture", [this.zig, "cc", "-target", "aarch64-ios", "-c", join(work, "explicit.c"), "-o", join(work, "ios.o")], work);
        this.run("ios-archive", [this.zig, "ar", "rcs", join(work, "libios.a"), join(work, "ios.o")], work);
    }

    lane(name: Lane, driver: string, runtime: string | null, work: string, libraryFixture: LibraryFixture, reviewControls: boolean): void {
        const destination = join(work, name);
        mkdirSync(destination);
        const build: Build = (label, source, output, args, { cc = this.cc, status = 0 } = {}) => {
            const flags = runtime !== null ? ["--runtime-root", runtime] : [];
            return this.run(name + "-" + label, [driver, "build", source, "-o", output, ...flags, ...args], work, status, cc);
        };
        const cache = join(destination, "cache");
        for (const [target, overlay, , , expected] of targets) {
            const manifest = join(work, "app/package.toml");
            const output = join(destination, target);
            const flags = ["--native-target", target, "--profile", "shipping", "--cache-dir", cache, "--explain"];
            const obj = join(work, "native/src", overlay, "explicit.o");
            build("cold-" + target, manifest, output, [...flags, "--link-input", obj]);
            verifyImage(output, target);
            const warm = build("warm-" + target, manifest, output, [...flags, "--link-input", obj]);
            ok(warm.stderr.includes("native reuse disabled") && warm.stderr.includes("objects 0 reused"), `${name}: ${target} cross cache reuse`);
            if (host === target) this.run(name + "-native-exit", [output], work, expected);
            else ok(statSync(join(cache, "targets", target, "generated")).isDirectory());
            const wrong = targets.find(([other]) => other !== target)![1];
            const before = readFileSync(output);
            const result = build("wrong-" + target, manifest, output, [...flags, "--link-input", join(work, "native/src", wrong, "explicit.o")],
                { status: 1 });
            preserved("wrong object target", result.stderr, "target-matching native object", output, before);
        }

        const source = join(work, "input.zeo");
        const library = join(work, "library.zeo");
        write(source, "fn main() -> i32 { return 42; }\n");
        write(library, "export C fn marker() -> i32 { return 1; }\n");
        let sharedSource = library;
        let archiveSource = library;
        if (libraryFixture === "manifest") {
            const contents = readFileSync(library, "utf8");
            sharedSource = fixturePackage(join(work, "shared"), "shared-library", contents);
            archiveSource = fixturePackage(join(work, "archive"), "static-library", contents);
        }
        const uncached = join(destination, "uncached/program");
        build("uncached", source, uncached, ["--native-target", "aarch64-linux", "--no-cache"]);
        verifyImage(uncached, "aarch64-linux");
        ok(!existsSync(join(dirname(uncached), ".zeo-cache")));
        const pie = join(destination, "pie");
        const linux = ["--native-target", "x86_64-linux", "--no-cache"];
        build("pie", source, pie, linux, { cc: this.cc + " -pie" });
        const pieBytes = readFileSync(pie);
        deepStrictEqual(pieBytes.subarray(16, 18), Buffer.from([3, 0]));
        const wrongKind = build("shared-as-exe", source, pie, linux, { cc: this.cc + " -shared", status: 1 });
        preserved("shared image as executable", wrongKind.stderr, "found an ELF shared library", pie, pieBytes);
        const sharedOptions = libraryFixture === "loose" ? [...linux, "--kind", "shared-library"] : linux.slice(0, 2);
        build("shared", sharedSource, join(destination, "libmarker.so"), sharedOptions);

        const mac = ["--native-target", "aarch64-macos", "--no-cache"];
        const archiveOptions = libraryFixture === "loose" ? [...mac, "--kind", "static-library"] : mac.slice(0, 2);
        const archive = join(destination, "libmarker.a");
        const obj = join(work, "native/src/macos-arm64/explicit.o");
        build("archive", archiveSource, archive, [...archiveOptions, "--link-input", obj]);
        const archiveBytes = readFileSync(archive);
        const iosObject = build("ios-object", archiveSource, archive, [...archiveOptions, "--link-input", join(work, "ios.o")], { status: 1 });
        preserved("iOS object target", iosObject.stderr, "expected macOS Mach-O platform", archive, archiveBytes);
        write(source, "extern C fn from_object() -> i32; fn main() -> i32 { unsafe { return from_object(); } }\n");
        const consumerSource = libraryFixture === "loose" ? source
            : fixturePackage(join(work, "consumer"), "executable", readFileSync(source, "utf8"));
        const consumerOptions = libraryFixture === "loose" ? mac : mac.slice(0, 2);
        const consumer = join(destination, "consumer");
        build("archive-consumer", consumerSource, consumer, [...consumerOptions, "--link-input", archive]);
        const consumerBytes = readFileSync(consumer);
        const iosMember = build("ios-member", consumerSource, consumer,
            [...consumerOptions, "--link-input", archive, "--link-input", join(work, "libios.a")], { status: 1 });
        preserved("iOS archive member", iosMember.stderr, "archive member 'ios.o", consumer, consumerBytes);

        const foreign = host !== "x86_64-linux" ? linux : mac;
        const incompatible = build("incompatible-driver", source, consumer, foreign, { cc: "cc", status: 1 });
        preserved("incompatible C driver", incompatible.stderr, "zig cc", consumer, consumerBytes);
        this.run(name + "-reject-cross-run", [driver, "run", source, ...foreign], work, 1, this.cc);
        this.run(name + "-reject-cross-test", [driver, "test", source, "--native-target", foreign[1]], work, 1, this.cc);
        this.run(name + "-reject-cache-conflict", [driver, "build", source, ...foreign, "--cache-dir", cache], work, 1, this.cc);
        if (name === "candidate") {
            const overlap = join(destination, "overlap");
            const wrong = build("reject-cache-overlap", source, overlap,
                ["--native-target", "aarch64-linux", "--cache-dir", overlap], { status: 1 });
            ok(wrong.stderr.includes("cache directory and output path must not overlap") && !existsSync(overlap));
        }
        const objectBytes = readFileSync(obj);
        const alias = build("reject-output-alias", source, obj, [...mac, "--link-input", obj], { status: 1 });
        preserved("link input alias", alias.stderr, "link input", obj, objectBytes);
        write(source, "fn main() -> i32 { return 42; }\n");
        const hosted = join(destination, windows ? "host.exe" : "host");
        build("host-zig", source, hosted, ["--no-cache"]);
        this.run(name + "-host-exec", [hosted], work, 42);
        const hostBytes = readFileSync(hosted);
        const wrongHostKind = build("wrong-host-kind", source, hosted, ["--no-cache"], { cc: this.cc + " -shared", status: 1 });
        preserved("host shared image", wrongHostKind.stderr, "requested Executable kind", hosted, hostBytes);
        if (reviewControls) this.reviewControls(name, driver, runtime, work, destination, build);
        if (!windows) {
            const fake = join(destination, "zig");
            const hostElf = Buffer.alloc(32);
            Buffer.from("7f454c4602010100", "hex").copy(hostElf);
            hostElf[16] = 2;
            hostElf[18] = 62;
            writeFileSync(join(destination, "wrong-image"), hostElf);
            write(fake, `#!/bin/sh
set -eu
test "$1" = cc
while [ "$#" -gt 0 ]; do
    if [ "$1" = -o ]; then
        cp "$(dirname "$0")/wrong-image" "$2"
        exit
    fi
    shift
done
exit 1
`);
            chmodSync(fake, 0o700);
            const target = host === "aarch64-linux" ? "aarch64-macos" : "aarch64-linux";
            const wrong = build("wrong-link-image", source, hosted, ["--native-target", target, "--no-cache"],
                { cc: `"${fake}" cc`, status: 1 });
            preserved("wrong target linker image", wrong.stderr, "does not match native target", hosted, hostBytes);
        }
    }

    reviewControls(name: Lane, driver: string, runtime: string | null, work: string, destination: string, build: Build): void {
        const target = "x86_64-linux";
        const linux = ["--native-target", target];
        const fixture = join(work, "ordered-c");
        const manifest = fixturePackage(fixture, "executable", "fn main() -> i32 { return 42; }\n");
        appendFileSync(manifest, `
[c.linux-x64]
include-dirs = ['src/target']
[c]
include-dirs = ['src/base']
sources = ['src/check.c']
language-standard = 'c17'
defines = { EMPTY = "" }
`);
        write(join(fixture, "src/base/order.h"), "#define BASE 1\n");
        write(join(fixture, "src/target/order.h"), "#define BASE 0\n");
        write(join(fixture, "src/check.c"), `
#include <order.h>
#if BASE != 1 || __STDC_VERSION__ != 201710L
#error incorrect C include order or language standard
#endif
#ifndef EMPTY
#error expected EMPTY macro
#endif
#define STRINGIFY_INNER(value) #value
#define STRINGIFY(value) STRINGIFY_INNER(value)
_Static_assert(sizeof(STRINGIFY(EMPTY)) == 1, "expected empty macro replacement");
int reviewed_value(void) { return 42; }
`);
        build("ordered-c", manifest, join(destination, "ordered-c"), [...linux, "--linker", "auto"]);
        this.cacheCollision(name, work, destination, build, target, false);
        if (name === "candidate") {
            this.cacheCollision(name, work, destination, build, target, true);
            if (windows) this.cacheCollision(name, work, destination, build, target, true, true);
        }
        this.headerControls(name, work, destination, build, target);
        const tupleStandard = fixturePackage(join(work, "tuple-standard"), "executable", "fn main() -> i32 { return 42; }\n");
        appendFileSync(tupleStandard, "\n[c.linux-x64]\nlanguage-standard = 'c99'\n");
        build("reject-tuple-c-standard", tupleStandard, join(destination, "tuple-standard"), linux, { status: 1 });
        const inactiveStandard = fixturePackage(join(work, "inactive-standard"), "executable", "fn main() -> i32 { return 42; }\n");
        appendFileSync(inactiveStandard, "\n[c.linux-arm64]\nlanguage-standard = 'c99'\n");
        build("reject-inactive-c-standard", inactiveStandard, join(destination, "inactive-standard"), linux, { status: 1 });

        let shared = join(work, "shared/package.toml");
        if (!existsSync(shared)) {
            shared = fixturePackage(join(work, "shared"), "shared-library", "export C fn marker() -> i32 { return 1; }\n");
        }
        const library = join(destination, "libmarker.so");
        const before = readFileSync(library);
        const missing = fixturePackage(join(work, "missing"), "shared-library", `
extern C fn missing_fn() -> i32;
export C fn marker() -> i32 { unsafe { return missing_fn(); } }
`);
        const result = build("undefined-shared", missing, library, linux, { status: 1 });
        preserved("undefined shared library symbol", result.stderr, "missing_fn", library, before);
        deepStrictEqual(elfExports(library), new Set(["marker"]));

        const dylib = join(destination, "libmarker.dylib");
        build("dylib-name", shared, dylib, ["--native-target", "aarch64-macos"]);
        deepStrictEqual(machId(dylib), "@loader_path/libmarker.dylib");
        if (windows) {
            const dll = join(destination, "final-marker.dll");
            build("dll-name", shared, dll, []);
            deepStrictEqual(peExports(dll), ["final-marker.dll", new Set(["marker"])]);
        }

        const source = join(work, "target-guard.zeo");
        write(source, "fn main() -> i32 { return 42; }\n");
        const generated = join(destination, "guard.c");
        const matching = host !== "aarch64-linux" ? "aarch64-linux-gnu" : "x86_64-linux-gnu";
        const wrongArch = matching === "aarch64-linux-gnu" ? "x86_64-linux-gnu" : "aarch64-linux-gnu";
        const wrongOs = matching === "aarch64-linux-gnu" ? "aarch64-macos" : "x86_64-windows-gnu";
        const tupleName = matching.replace(/-gnu$/, "");
        this.run(name + "-emit-guard", [driver, "emit-c", source, "-o", generated, "--native-target", tupleName], work);
        const support = runtime
            ? ["-I", join(runtime, "compiler/src/native"), "-I", join(runtime, "src/codegen/runtime")] : [];
        const compileArgs = ["-c", generated, ...support, "-o", join(destination, "guard.o")];
        this.run(name + "-correct-guard", [this.zig, "cc", "-target", matching, ...compileArgs], work);
        for (const wrong of [wrongArch, wrongOs]) {
            const result = this.run(name + "-wrong-guard", [this.zig, "cc", "-target", wrong, ...compileArgs], work, 1);
            ok(result.stderr.includes("Zeo target"), `missing target diagnostic for ${wrong}`);
        }
        for (const macro of ["__ANDROID__", "_M_ARM64EC", "__arm64ec__"]) {
            const result = this.run(name + "-wrong-abi-" + macro,
                [this.zig, "cc", "-target", matching, `-D${macro}=1`, ...compileArgs], work, 1);
            ok(result.stderr.includes("Zeo target"), `missing ABI diagnostic for ${macro}`);
        }
        if (host === "x86_64-windows" || host === "aarch64-windows") {
            const explicit = join(destination, "host-guard.c");
            this.run(name + "-emit-explicit-host", [driver, "emit-c", source, "-o", explicit, "--native-target", host], work);
            const wrongHost = host === "x86_64-windows" ? "aarch64-windows-gnu" : "x86_64-windows-gnu";
            const result = this.run(name + "-explicit-host-wrong-arch", [this.zig, "cc", "-target", wrongHost,
                "-c", explicit, ...support, "-o", join(destination, "host-guard.o")], work, 1);
            ok(result.stderr.includes("Zeo target"), "missing explicit host target diagnostic");
        }
    }

    headerControls(name: Lane, work: string, destination: string, build: Build, target: string): void {
        const root = join(work, "c-header-closure");
        const app = fixturePackage(join(root, "app"), "executable", "fn main() -> i32 { return 42; }\n");
        const lib = fixturePackage(join(root, "lib"), "static-library", "export C fn marker() -> i32 { return 1; }\n");
        for (const manifest of [app, lib]) {
            const directory = dirname(manifest);
            write(join(directory, "src/native.c"), '#include "wrapper.h"\nint support(void) { return C_VALUE; }\n');
            write(join(directory, "src/wrapper.h"), "#include <leaf #$ value.h>\n");
            write(join(directory, "src/headers/leaf #$ value.h"), "#define C_VALUE 42\n");
            appendFileSync(manifest, "\n[c]\nsources = ['src/native.c']\ninclude-dirs = ['src/headers']\n");
        }
        const targetArgs = ["--native-target", target];
        const cache = join(dirname(app), "src/headers/compiler-cache");
        const output = join(destination, "include-cache");
        for (const step of ["cold", "warm"]) build(step + "-cache-under-include", app, output, [...targetArgs, "--cache-dir", cache]);
        if (name !== "candidate") return;
        for (const [manifest, artifact] of [[app, "executable"], [lib, "archive"]]) {
            const header = join(dirname(manifest), "src/headers/leaf #$ value.h");
            const original = readFileSync(header);
            const outputResult = build("reject-" + artifact + "-header-output", manifest, header, targetArgs, { status: 1 });
            preserved(`${artifact} header output`, outputResult.stderr, "included header", header, original);
            const alias = join(destination, `${artifact}-header-alias`);
            linkSync(header, alias);
            const aliasResult = build("reject-" + artifact + "-header-alias", manifest, alias, targetArgs, { status: 1 });
            preserved(`${artifact} header alias`, aliasResult.stderr, "included header", alias, original);
        }
        this.missingDependencies(work, destination, build, target);
    }

    missingDependencies(work: string, destination: string, build: Build, target: string): void {
        // This fixture driver returns a valid image without writing a depfile.
        const fake = join(destination, "fake-dependencies");
        mkdirSync(fake);
        const driver = join(fake, windows ? "zig.exe" : "zig");
        const source = join(fake, "fake.c");
        write(source, `
#include <stdio.h>
#include <string.h>

int main(int argc, char **argv) {
    if (argc < 3 || strcmp(argv[1], "cc") != 0) return 1;
    for (int i = 3; i + 1 < argc; i++) {
        if (strcmp(argv[i], "-o") != 0) continue;
        FILE *in = fopen(argv[2], "rb");
        FILE *out = fopen(argv[i + 1], "wb");
        if (!in || !out) return 1;
        unsigned char buffer[1024];
        size_t count;
        while ((count = fread(buffer, 1, sizeof buffer, in)) != 0) {
            if (fwrite(buffer, 1, count, out) != count) return 1;
        }
        return ferror(in) || fclose(in) || fclose(out);
    }
    return 1;
}
`);
        this.run("compile-missing-dependency-driver", [this.zig, "cc", source, "-o", driver], work);
        const fixture = join(destination, target);
        const inputSource = join(fake, "app.zeo");
        write(inputSource, "fn main() -> i32 { return 0; }\n");
        const output = join(fake, "protected");
        const original = Buffer.from("prior output");
        writeFileSync(output, original);
        const result = build("reject-missing-dependencies", inputSource, output, ["--native-target", target, "--no-cache"],
            { cc: `"${driver}" cc "${fixture}"`, status: 1 });
        preserved("missing dependency output", result.stderr, "dependency output", output, original);
    }

    cacheCollision(name: Lane, work: string, destination: string, build: Build, target: string, hardlink: boolean, uppercase = false): void {
        const suffix = uppercase ? "-upper-alias" : hardlink ? "-alias" : "";
        const fixture = join(work, `collision-${name}${suffix}`);
        const manifest = fixturePackage(fixture, "executable", "fn main() -> i32 { return 42; }\n");
        const cache = join(fixture, "src/cache");
        const generated = target === host ? join(cache, "generated") : join(cache, "targets", target, "generated");
        const collide = join(generated, uppercase ? "ZEO_ENTRY.C" : "zeo_entry.c");
        const input = hardlink ? join(fixture, "src/original.c") : collide;
        const original = "int reviewed_value(void) { return 123; }\n";
        write(input, original);
        if (hardlink) {
            mkdirSync(dirname(collide), { recursive: true });
            linkSync(input, collide);
        }
        appendFileSync(manifest, `\n[c]\nsources = ['${relative(fixture, input).split(sep).join("/")}']\n`);
        const output = join(destination, "collision" + suffix, "image");
        if (name === "seed") mkdirSync(dirname(output));
        const before = new Set(readdirSync(cache, { recursive: true, encoding: "utf8" }));
        build("cache-source-collision" + suffix, manifest, output, ["--native-target", target, "--cache-dir", cache],
            { status: name === "seed" ? 0 : 1 });
        deepStrictEqual(readFileSync(input, "utf8"), original);
        if (name === "candidate") {
            ok(!existsSync(dirname(output)));
            deepStrictEqual(new Set(readdirSync(cache, { recursive: true, encoding: "utf8" })), before);
        }
    }
}

function preserved(label: string, stderr: Buffer, message: string, path: string, before: Buffer): void {
    ok(stderr.includes(message), `${label}: missing diagnostic ${JSON.stringify(message)}`);
    ok(readFileSync(path).equals(before), `${label}: changed ${path}`);
}

function cString(data: Buffer, offset: number): string {
    const end = data.indexOf(0, offset);
    ok(end >= offset, "unterminated binary string");
    return data.toString("latin1", offset, end);
}

function elfExports(path: string): Set<string> {
    const data = readFileSync(path);
    const u64 = (offset: number) => Number(data.readBigUInt64LE(offset));
    const start = u64(40);
    const count = data.readUInt16LE(60);
    const sections = Array.from({ length: count }, (_, index) => start + index * 64);
    const table = sections.find((offset) => data.readUInt32LE(offset + 4) === 11);
    ok(table !== undefined, "missing ELF dynamic symbol table");
    const strings = u64(sections[data.readUInt32LE(table + 40)] + 24);
    const names = new Set<string>();
    const symbols = u64(table + 24);
    const limit = symbols + u64(table + 32);
    for (let entry = symbols; entry < limit; entry += 24) {
        const name = data.readUInt32LE(entry);
        const info = data.readUInt8(entry + 4);
        const section = data.readUInt16LE(entry + 6);
        if (name && section && (info >> 4) !== 0) names.add(cString(data, strings + name));
    }
    return names;
}

function machId(path: string): string {
    const data = readFileSync(path);
    let offset = 32;
    for (let index = 0; index < data.readUInt32LE(16); index++) {
        const command = data.readUInt32LE(offset);
        const size = data.readUInt32LE(offset + 4);
        if (command === 0xD) return cString(data, offset + data.readUInt32LE(offset + 8));
        offset += size;
    }
    throw new Error("missing LC_ID_DYLIB");
}

function peExports(path: string): [string, Set<string>] {
    const data = readFileSync(path);
    const pe = data.readUInt32LE(60);
    const sectionCount = data.readUInt16LE(pe + 6);
    const optionSize = data.readUInt16LE(pe + 20);
    function offset(rva: number): number {
        for (let index = 0; index < sectionCount; index++) {
            const start = pe + 24 + optionSize + index * 40 + 8;
            const address = data.readUInt32LE(start + 4);
            const size = data.readUInt32LE(start + 8);
            const raw = data.readUInt32LE(start + 12);
            if (address <= rva && rva < address + size) return raw + rva - address;
        }
        throw new Error(`unmapped RVA ${rva}`);
    }
    const table = offset(data.readUInt32LE(pe + 24 + 112));
    const name = cString(data, offset(data.readUInt32LE(table + 12)));
    const count = data.readUInt32LE(table + 24);
    const entries = offset(data.readUInt32LE(table + 32));
    const names = new Set<string>();
    for (let index = 0; index < count; index++) {
        names.add(cString(data, offset(data.readUInt32LE(entries + index * 4))));
    }
    return [name, names];
}

function fixturePackage(root: string, kind: string, source: string): string {
    write(join(root, "src/fixture/main.zeo"), source);
    const manifest = join(root, "package.toml");
    write(manifest, `manifest-version = 1
[package]
name = 'fixture'
version = '0.1.0'
source-root = 'src'
[targets.fixture]
kind = '${kind}'
root-module = 'fixture'
`);
    return manifest;
}

function write(path: string, content: string): void {
    mkdirSync(dirname(path), { recursive: true });
    writeFileSync(path, content);
}

function verifyImage(path: string, target: string): void {
    const header = readFileSync(path).subarray(0, 20);
    if (target === "aarch64-macos") {
        deepStrictEqual(header.subarray(0, 8), Buffer.from("cffaedfe0c000001", "hex"));
        deepStrictEqual(header.subarray(12, 16), Buffer.from([2, 0, 0, 0]));
    } else {
        deepStrictEqual(header.subarray(0, 7), Buffer.from("7f454c46020101", "hex"));
        deepStrictEqual(header[18], target === "x86_64-linux" ? 62 : 183);
    }
}

function findExecutable(executable: string): string {
    const path = process.env.PATH ?? (windows ? "" : "/bin:/usr/bin");
    const explicit = executable.includes("/") || (windows && (executable.includes("\\") || /^[A-Za-z]:/.test(executable)));
    const directories = explicit ? [""] : path.split(delimiter);
    const extensions = windows ? (process.env.PATHEXT ?? ".COM;.EXE;.BAT;.CMD").split(";") : [];
    const candidates = [executable];
    if (windows && !extensions.some((extension) => extname(executable).toUpperCase() === extension.toUpperCase())) {
        candidates.push(...extensions.map((extension) => executable + extension));
    }
    for (const directory of directories) {
        for (const name of candidates) {
            const candidate = resolve(directory.replace(/^"(.*)"$/, "$1"), name);
            try {
                accessSync(candidate, constants.X_OK);
                if (statSync(candidate).isFile()) return realpathSync(candidate);
            } catch (error) {
                if (!["ENOENT", "ENOTDIR", "EACCES", "EPERM"].includes((error as NodeJS.ErrnoException).code ?? "")) throw error;
            }
        }
    }
    throw new UsageError(`Zig is unavailable: ${executable}`);
}

export function main(args: string[]): Promise<number> {
    return cli("native-cross", "Replay hosted Zig cross-build controls against the seed and compiled Zeo.", args, {
        seed: { required: true },
        candidate: { required: true },
        "runtime-root": { required: true },
        out: { required: true },
        zig: { default: "zig" },
        "library-fixture": { choices: libraryFixtures, default: "loose" },
        "review-controls": { flag: true },
    }, (options) => {
        const replay = new Replay(resolve(options.out), findExecutable(options.zig));
        const work = join(replay.out, "workspace");
        replay.prepare(work);
        const seed = resolve(options.seed);
        replay.run("fixture-lock", [seed, "lock", join(work, "app/package.toml")], work);
        const lanes = [
            ["seed", seed, null],
            ["candidate", resolve(options.candidate), resolve(options["runtime-root"])],
        ] as const;
        for (const [name, executable, runtime] of lanes) {
            console.log(`${name}: sha256 ${digest(executable)}`);
            replay.lane(name, executable, runtime, work, options["library-fixture"] as LibraryFixture, options["review-controls"]);
        }
        console.log(`Passed ${replay.count} commands. Evidence: ${replay.evidence}`);
    });
}

if (import.meta.main) process.exitCode = await main(process.argv.slice(2));
