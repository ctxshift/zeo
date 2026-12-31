import assert from "node:assert/strict";
import { chmodSync, existsSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { lines } from "../cli/support.ts";
import { exitCode, macos, readText, success, windows, type Context, type Output, type Suite } from "./support.ts";

const elfMagic = Buffer.from([0x7f, 0x45, 0x4c, 0x46]);
const host = windows ? "windows" : macos ? "macos" : process.platform;
const arch = process.arch === "x64" ? "x86_64" : process.arch === "arm64" ? "aarch64" : process.arch;

function zigCompiler(): string {
    const zig = process.env.ZEO_TEST_ZIG;
    assert.ok(zig, "set ZEO_TEST_ZIG to the Zig executable");
    return zig;
}

function zigDriver(zig: string): string {
    return windows && !/\s/.test(zig) ? `${zig} cc` : `"${zig}" cc`;
}

function assertPreserved(result: Output, output: string, before: Buffer, diagnostic: string) {
    assert.ok(result.status !== 0);
    const stderr = result.stderr;
    assert.ok(stderr.includes(diagnostic), stderr);
    assert.deepEqual(readFileSync(output), before);
}

export const native_cross = {
    native_cross_build_does_not_publish_wrong_linker_output(work: Context) {

        const source = work.source("fn main() -> i32 { return 42; }");
        const driver = work.writeFile(
            "zig",
            `#!/bin/sh
set -eu
test "$1" = "cc"
while [ "$#" -gt 0 ]; do
    if [ "$1" = "-o" ]; then
        cp "$ZEO_TEST_HOST_IMAGE" "$2"
        exit
    fi
    shift
done
exit 1
`,
        );
        chmodSync(driver, 0o700);
        const host_image = work.path("host-image");
        const elf = Buffer.alloc(32);
        elfMagic.copy(elf);
        elf.set([0x02, 0x01, 0x01, 0], 4);
        elf[16] = 2;
        elf[18] = 62;
        writeFileSync(host_image, elf);
        const target = (((process.arch === "arm64" && process.platform === "linux")) ? "aarch64-macos" : "aarch64-linux");
        const output = work.writeFile("program", "existing output");
        const result = work.zeo(["build", source, "-o", output, "--native-target", target], { env: { "CC": `"${driver}" cc`, "ZEO_TEST_HOST_IMAGE": host_image } });
        assert.ok(result.status !== 0);
        const stderr = result.stderr;
        assert.ok(stderr.includes("does not match native target"), stderr);
        assert.deepEqual(readText(output), "existing output");
    },

    zig_builds_package_c_and_links_target_assets(work: Context) {
        const zig = zigCompiler();
        const cc = zigDriver(zig);
        const app = work.writeFile(
            "app/package.toml",
            `
manifest-version = 1
[package]
name = 'app'
version = '0.1.0'
source-root = 'src'
[dependencies]
native = { path = '../native' }
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        work.writeFile(
            "app/src/app/main.zeo",
            `
extern C fn config_value() -> i32;
extern C fn from_archive() -> i32;
extern C fn from_object() -> i32;
fn main() -> i32 {
    const arch = comptime if intrinsic.comptime.is_x86_64() { 1 } else { 2 };
    unsafe { return arch + config_value() + from_archive() + from_object(); }
}

`,
        );
        work.writeFile(
            "native/package.toml",
            `
manifest-version = 1
[package]
name = 'native'
version = '0.1.0'
source-root = 'src'
[c]
sources = ['src/config.c']
[c.linux-x64]
defines = { EXPECTED = '1' }
include-dirs = ['src/linux-x64']
[c.linux-arm64]
defines = { EXPECTED = '2' }
include-dirs = ['src/linux-arm64']
[c.macos-arm64]
defines = { EXPECTED = '3' }
include-dirs = ['src/macos-arm64']
[native-assets.linux-x64]
link-inputs = ['src/linux-x64/libanswer.a']
[native-assets.linux-arm64]
link-inputs = ['src/linux-arm64/libanswer.a']
[native-assets.macos-arm64]
link-inputs = ['src/macos-arm64/libanswer.a']
`,
        );
        work.writeFile(
            "native/src/config.c",
            `
#include <value.h>
#if EXPECTED != VALUE
#error incorrect target overlay
#endif
#if (VALUE == 1 && !(defined(__x86_64__) && defined(__linux__))) || (VALUE == 2 && !(defined(__aarch64__) && defined(__linux__))) || (VALUE == 3 && !(defined(__aarch64__) && defined(__APPLE__)))
#error wrong target for package C
#endif
int config_value(void) { return VALUE; }
`,
        );
        const external = work.writeFile("asset.c", "int from_archive(void) { return 30; }");
        const explicit = work.writeFile("explicit.c", "int from_object(void) { return 10; }");
        const cases = [
            ["x86_64-linux", "linux-x64", "x86_64-linux-gnu", 1, 42],
            ["aarch64-linux", "linux-arm64", "aarch64-linux-gnu", 2, 44],
            ["aarch64-macos", "macos-arm64", "aarch64-macos", 3, 45],
        ] as const;
        for (const [, package_target, triple, value] of cases) {
            const dir = `native/src/${package_target}`;
            work.writeFile(`${dir}/value.h`, `#define VALUE ${value}`);
            for (const [source, path] of [
                [external, `${dir}/archive.o`],
                [explicit, `${dir}/explicit.o`],
            ]) {
                success(
                    work.execute(zig, ["cc", "-target", triple, "-c", source, "-o", work.path(path)]),
                );
            }
            success(
                work.execute(zig, ["ar", "rcs", work.path(`${dir}/libanswer.a`), work.path(`${dir}/archive.o`)]),
            );
        }
        success(work.zeo(["lock", app]));
        const cache = work.path("shared-cache");
        for (const [target, package_target, , , expected] of cases) {
            const output = work.path(target);
            const native = target === `${arch}-${host}`;
            const object = work.path(`native/src/${package_target}/explicit.o`);
            const build = (input: string) => {
                return work.zeo(["build", app, "-o", output, "--cache-dir", cache, "--native-target", target, "--profile", "shipping", "--explain", "--link-input", input], { env: { "CC": cc } });
            };
            success(build(object));
            const image = readFileSync(output);
            if (target === "aarch64-macos") {
                assert.deepEqual(image.subarray(0, 8), Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0x0c, 0, 0, 1]));
            } else {
                assert.deepEqual(image.slice(0, 4), elfMagic);
                assert.deepEqual(image[18], target === "x86_64-linux" ? 62 : 183);
            }
            const warm = build(object);
            success(warm);
            const trace = warm.stderr;
            assert.ok(trace.includes("native reuse disabled"), trace);
            assert.ok(trace.includes("objects 0 reused"), trace);
            if (native) {
                exitCode(work.execute(output, []), expected);
            } else {
                assert.ok(statSync(join(cache, "targets", target, "generated")).isDirectory());
                const other = cases.find(([name]) => name !== target);
                assert.ok(other);
                const wrong = other[1];
                const before = readFileSync(output);
                const invalid = build(work.path(`native/src/${wrong}/explicit.o`));
                assert.ok(invalid.status !== 0);
                assert.ok(invalid.stderr.includes("target-matching native object"));
                assert.deepEqual(readFileSync(output), before);
            }
        }
        work.source("fn main() -> i32 { return 42; }");
        success(
            work.zeo(["build", "input.zeo", "--native-target", "aarch64-linux", "--no-cache", "-o", "uncached/program"], { cwd: work.cwd, env: { "CC": cc } }),
        );
        const uncached = readFileSync(work.path("uncached/program"));
        assert.deepEqual(uncached.slice(0, 4), elfMagic);
        assert.deepEqual(uncached[18], 183);
        assert.ok(!existsSync(work.path("uncached/.zeo-cache")));
    },

    zig_keeps_executables_when_linker_flags_produce_a_shared_library(work: Context) {
        const zig = zigCompiler();
        const cc = zigDriver(zig);
        const source = work.source("fn main() -> i32 { return 42; }");
        const library = work.writeFile("lib.zeo", "export C fn answer() -> i32 { return 42; }");
        const elf = work.path("linux");
        const build = (driver: string, input: string, output: string, abi: string[]) => {
            return work.zeo(["build", input, "-o", output, ...abi], { env: { "CC": driver } });
        };

        const linux = ["--native-target", "x86_64-linux"];
        success(build(`${cc} -pie`, source, elf, linux));
        const before = readFileSync(elf);
        assert.deepEqual(before.subarray(16, 18), Buffer.from([3, 0])); // ET_DYN
        const wrong = build(`${cc} -shared`, source, elf, linux);
        assertPreserved(wrong, elf, before, "found an ELF shared library");
        success(build(
            cc,
            library,
            work.path("libanswer.so"),
            [
                "--native-target",
                "x86_64-linux",
                "--kind",
                "shared-library",
            ],
        ));
        if (((process.platform === "linux" && process.arch === "x64"))) {
            exitCode(work.execute(elf, []), 42);
        }
        if (((windows || (macos && process.arch === "arm64")))) {
            const host_output = work.executable();
            success(build(cc, source, host_output, []));
            const before = readFileSync(host_output);
            const wrong = build(`${cc} -shared`, source, host_output, []);
            assertPreserved(wrong, host_output, before, "requested Executable kind");
            exitCode(work.execute(host_output, []), 42);
            const shared = ((windows) ? "answer.dll" : "libanswer.dylib");
            success(build(
                cc,
                library,
                work.path(shared),
                ["--kind", "shared-library"],
            ));
        }
    },

    zig_rejects_ios_inputs_and_builds_a_consumable_macos_archive(work: Context) {
        const zig = zigCompiler();
        const cc = zigDriver(zig);
        const native = work.writeFile("unit.c", "int native_answer(void) { return 42; }");
        const ios = work.path("ios.o");
        const macosObject = work.path("macos.o");
        for (const [target, output] of [["aarch64-ios", ios], ["aarch64-macos", macosObject]]) {
            success(
                work.execute(zig, ["cc", "-target", target, "-c", native, "-o", output]),
            );
        }
        const ios_archive = work.path("libios.a");
        success(
            work.execute(zig, ["ar", "rcs", ios_archive, ios]),
        );
        let source = work.writeFile("lib.zeo", "export C fn marker() -> i32 { return 1; }");
        const archive = work.path("libanswer.a");
        const library = (object: string) => {
            return work.zeo(["build", source, "--native-target", "aarch64-macos", "--kind", "static-library", "--profile", "shipping", "--link-input", object, "-o", archive], { env: { "CC": cc } });
        };
        success(library(macosObject));
        const archiveBytes = readFileSync(archive);
        assertPreserved(
            library(ios),
            archive,
            archiveBytes,
            "expected macOS Mach-O platform",
        );

        source = work.source("extern C fn native_answer() -> i32; fn main() -> i32 { unsafe { return native_answer(); } }");
        const executable = work.path("program");
        const consumer = (extra?: string) => {
            const args = ["build", source, "--native-target", "aarch64-macos", "--link-input", archive, "-o", executable];
            if (extra) args.push("--link-input", extra);
            return work.zeo(args, { env: { CC: cc } });
        };
        success(consumer(undefined));
        const before = readFileSync(executable);
        assertPreserved(
            consumer(ios_archive),
            executable,
            before,
            "archive member 'ios.o",
        );
        if (macos && process.arch === "arm64") {
            exitCode(work.execute(executable, []), 42);
        }
    },

    zig_matching_macos_target_uses_the_host_sdk(work: Context) {
        const zig = zigCompiler();
        const cc = zigDriver(zig);
        const sdk = work.execute("xcrun", ["--sdk", "macosx", "--show-sdk-path"]);
        success(sdk);
        const manifest = work.writeFile(
            "package.toml",
            `
manifest-version = 1
[package]
name = 'sdk-proof'
version = '0.1.0'
source-root = 'src'
[c]
sources = ['src/sdk.c']
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        work.writeFile("src/sdk.c", `#include <CoreFoundation/CoreFoundation.h>
int sdk_size(void) { return (int)sizeof(CFIndex); }`);
        work.writeFile(
            "src/app/main.zeo",
            "extern C fn sdk_size() -> i32; fn main() -> i32 { unsafe { return sdk_size(); } }",
        );
        for (const explicit of [false, true]) {
            for (const sdkroot of [undefined, sdk.stdout.trim()]) {
                const executable = work.executable();
                const target = explicit ? ["--native-target", "aarch64-macos"] : [];
                success(work.zeo(["build", manifest, "-o", executable, ...target], {
                    env: { CC: cc, SDKROOT: sdkroot },
                }));
                exitCode(work.execute(executable, []), 8);
            }
        }
    },

    zig_macos_retry_preserves_the_deployment_target_and_existing_image(work: Context) {
        function minimumVersion(path: string): [number, number, number] {
            const result = work.execute("xcrun", ["vtool", "-show-build", path]);
            success(result);
            const text = lines(result.stdout).map(line => line.trim()).find(line => line.startsWith("minos "));
            assert.ok(text, result.stdout);
            const parts = text.slice("minos ".length).split(".");
            assert.ok(parts.length <= 3 && parts.every(part => /^\d+$/.test(part)), text);
            return [Number(parts[0]), Number(parts[1] ?? 0), Number(parts[2] ?? 0)];
        }

        function compareVersion(left: number[], right: number[]): number {
            return left[0] - right[0] || left[1] - right[1] || left[2] - right[2];
        }

        const zig = zigCompiler();
        const cc = zigDriver(zig);
        const c_source = work.writeFile(
            "deployment.c",
            `#include <stdio.h>
int answer(void) { fputs("deployment\\n", stderr); return 42; }`,
        );
        const macos15 = work.path("macos15.o");
        const native = work.path("native.o");
        success(
            work.execute("xcrun", ["clang", "-mmacosx-version-min=15.0", "-c", c_source, "-o", macos15]),
        );
        success(
            work.execute(zig, ["cc", "-c", c_source, "-o", native], { env: { "SDKROOT": undefined, "MACOSX_DEPLOYMENT_TARGET": undefined } }),
        );
        assert.deepEqual(minimumVersion(macos15), [15, 0, 0]);
        const objectVersion = minimumVersion(native);
        const floor = compareVersion([15, 0, 0], objectVersion) >= 0 ? [15, 0, 0] : objectVersion;

        const archive = work.path("libdeployment.a");
        success(
            work.execute(zig, ["ar", "rcs", archive, macos15]),
        );
        const source = work.source("extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }");
        const image = work.executable();
        const build = (input: string, deployment?: string) =>
            work.zeo(["build", source, "--native-target", "aarch64-macos", "--link-input", input, "-o", image], {
                env: { CC: cc, SDKROOT: undefined, MACOSX_DEPLOYMENT_TARGET: deployment },
            });

        success(build(archive, undefined));
        assert.ok(compareVersion(minimumVersion(image), floor) >= 0);
        if (compareVersion(minimumVersion(image), objectVersion) === 0) {
            exitCode(work.execute(image, []), 42);
        }
        const before = readFileSync(image);
        assertPreserved(
            build(macos15, "11.0"),
            image,
            before,
            "below the macOS",
        );
        const reported = build(macos15, "15.0");
        if (compareVersion(floor, [15, 0, 0]) > 0) {
            assertPreserved(reported, image, before, "below the macOS");
        } else {
            success(reported);
            assert.deepEqual(minimumVersion(image), [15, 0, 0]);
        }
        const [major, minor, patch] = floor;
        const requested = `${major}.${minor}.${patch + 1}`;
        success(build(archive, requested));
        assert.deepEqual(minimumVersion(image), [major, minor, patch + 1]);
    },
} satisfies Suite;
