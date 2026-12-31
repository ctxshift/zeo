import assert from "node:assert/strict";
import { join } from "node:path";
import { exitCode, readText, success, timingCounts, writeSource, type Context, type Suite } from "./support.ts";

const HEADER = readText(join(import.meta.dirname, "fixtures/cpp-exceptions/api.hpp"));

const SOURCE = readText(join(import.meta.dirname, "fixtures/cpp-exceptions/main.zeo"));

function checkSnapshotWithGlobalOverload(work: Context, exception: string) {
    checkMappedSnapshot(work, `
        #include <cstdint>
        #include <cstdlib>
        #include <exception>
        #include <stdexcept>
        namespace app {
            struct E : std::runtime_error {
                using std::runtime_error::runtime_error;
            };
            inline int fail() {
                std::set_terminate([] { std::_Exit(77); });
                throw E("mapped");
            }
        }
        struct Snapshot { size_t len; bool truncated; };
        inline Snapshot zcpp_copy_what(const ${exception}&, uint8_t*) { throw 9; }
        `);
}

function checkMappedSnapshot(parent: Context, header: string) {
    const work = parent.workspace("exception-snapshot");
    work.writeFile("api.hpp", header);
    const path = work.writeFile(
        "main.zeo",
        `
        cpp import api from "api.hpp" {
            capture what;
            catch app::E as Mapped;
            app::fail;
        }
        fn main() -> i32 {
            unsafe {
                match api.fail() {
                    Result.Err(error) => {
                        match error {
                            api.CppError.Mapped(message) => {
                                if message.len == 6 && !message.truncated
                                    && message.bytes[0] == b'm' && message.bytes[1] == b'a'
                                    && message.bytes[2] == b'p' && message.bytes[3] == b'p'
                                    && message.bytes[4] == b'e' && message.bytes[5] == b'd' {
                                    return 0;
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            return 1;
        }
        `,
    );
    const executable = work.executable();
    for (const [entry, output] of [
        ["check", undefined],
        ["emit-c", work.path("output.c")],
        ["build", executable],
    ] as const) {
        success(work.zeo(output ? [entry, path, "-o", output] : [entry, path]));
    }
    exitCode(work.execute(executable, []), 0);
}

export const cpp_exceptions = {
    cpp_exception_snapshot_uses_the_adapter_copy(work: Context) {
        checkMappedSnapshot(work, `
        #include <cstdlib>
        #include <exception>
        #include <stdexcept>
        namespace app {
            struct E : std::runtime_error {
                using std::runtime_error::runtime_error;
            };
            struct Snapshot { size_t len; bool truncated; };
            inline Snapshot zcpp_copy_what(const E&, unsigned char*) { throw 9; }
            inline int fail() {
                std::set_terminate([] { std::_Exit(77); });
                throw E("mapped");
            }
        }
        `);
    },

    cpp_exception_snapshot_ignores_a_global_overload(work: Context) {
        checkSnapshotWithGlobalOverload(work, "app::E");
    },

    cpp_exception_snapshot_ignores_a_global_signature_collision(work: Context) {
        checkSnapshotWithGlobalOverload(work, "std::exception");
    },

    cpp_exception_snapshot_accepts_cv_qualified_aliases(work: Context) {
        for (const qualifier of ["const", "const volatile"]) {
            checkMappedSnapshot(work, `
            #include <stdexcept>
            namespace app {
                using E = ${qualifier} std::runtime_error;
                inline int fail() { throw std::runtime_error("mapped"); }
            }
            `);
        }
    },

    cpp_exception_policies_translate_package_calls(work: Context) {
        const manifest = work.writeFile(
            "package.toml",
            `manifest-version = 1
[package]
name = 'cpp-errors'
version = '0.1.0'
source-root = 'src'
[cpp]
include-dirs = ['include']
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        work.writeFile("include/api.hpp", HEADER);
        const source = SOURCE.replaceAll(`\r
`, `
`);
        const unformatted = source.replace(`    capture what;
    catch`, "    capture what; catch");
        assert.notDeepEqual(unformatted, source);
        const path = work.writeFile("src/app/main.zeo", unformatted);
        const check = work.zeo(["check", manifest]);
        success(check);
        const format = work.zeo(["fmt", path]);
        success(format);
        assert.deepEqual(readText(path), source);
        const format_check = work.zeo(["fmt", "--check", path]);
        success(format_check);
        const emit = work.zeo(["emit-c", manifest, "-o", work.path("emitted")]);
        success(emit);
        const executable = work.executable();
        const build = () => timingCounts(work.zeo(["build", manifest, "-o", executable, "--timings"]));
        const initial = build();
        exitCode(work.execute(executable, []), 0);
        const warm = build();
        assert.deepEqual(initial["cpp_adapter_objects_compiled"], 1);
        assert.deepEqual(warm["cpp_adapter_objects_reused"], 1);

        // Keep the call and Zeo error variant, but change which native class it catches.
        const changed = source.replace(`cpp import mapped from "api.hpp" {
    catch demo::InputError`, `cpp import mapped from "api.hpp" {
    catch demo::ParseError`);
        assert.notDeepEqual(changed, source);
        writeSource(path, changed);
        assert.deepEqual(build()["cpp_adapter_objects_compiled"], 1);
        exitCode(work.execute(executable, []), 22);
    },

    cpp_exception_mapping_errors_point_to_the_zeo_selection(work: Context) {
        work.writeFile("api.hpp", HEADER);
        const cases = [
            ["", "demo::Missing as Missing", "in namespace 'demo'", "E0205", 11],
            ["", "int as Integer", "expected", "E0205", 11],
            ["", "demo::PrivateError as Hidden", "publicly and unambiguously derived", "E0205", 11],
            ["", "demo::AllocationError as Alloc", "already caught by AllocationFailure", "E0205", 11],
            ["", "demo::AllocationAlias as Alloc", "already caught by AllocationFailure", "E0205", 11],
            ["", "std::exception as Standard", "publicly and unambiguously derived", "E0205", 11],
            ["", "demo::StandardAlias as Standard", "publicly and unambiguously derived", "E0205", 11],
            ["", "demo::ParseError as UnknownException", "duplicate C++ error variant", "E0202", 31],
            [`    catch demo::InputError as Input;
`, "demo::ParseError as Parse", "already caught by an earlier mapping", "E0205", 11],
            [`    catch demo::ParseError as Parse;
`, "demo::ParseAlias as Alias", "already caught by an earlier mapping", "E0205", 11],
        ] as const;
        for (const [earlier, mapping, expected, code, column] of cases) {
            const path = work.writeFile("main.zeo", `cpp import api from "api.hpp" {
${earlier}    catch ${mapping};
    demo::fail;
}
fn main() -> i32 { return 0; }
`);
            const line = (earlier.length === 0 ? 2 : 3);
            for (const entry of ["check", "emit-c", "build"]) {
                const args = entry === "check" ? [entry, path] : [entry, path, "-o", work.path("invalid-output")];
                const output = work.zeo(args);
                const diagnostic = output.stderr;
                assert.ok(output.status !== 0, `${entry}: ${mapping}`);
                assert.ok(diagnostic.includes(expected), `${entry}: ${diagnostic}`);
                assert.ok(diagnostic.includes(code), `${entry}: ${diagnostic}`);
                assert.ok(diagnostic.includes(`main.zeo:${line}:${column}`), `${entry}: ${diagnostic}`);
                assert.ok(!diagnostic.includes("zeo-cpp-exception-probe.cpp"), `${entry}: ${diagnostic}`);
                assert.ok(!diagnostic.includes(".cpp-generated.zeo"), `${entry}: ${diagnostic}`);
            }
        }
    },
} satisfies Suite;
