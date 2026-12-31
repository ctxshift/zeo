import assert from "node:assert/strict";
import { wasiTrial, managedWasiTools } from "./wasm-support.ts";
import { mkdirSync, readFileSync } from "node:fs";
import { join, extname } from "node:path";
import { describe, read, write, succeed, reject, listPaths } from "./support.ts";
import type { Suite } from "./run.ts";

export const cases: Suite = {
    named_wasi_tests_run_in_separate_components_with_source_diagnostics(context) {
        const trial = wasiTrial(context);
        mkdirSync(trial.path("src/testing"), { recursive: true });
        write(
            trial.path("src/testing/testing.zeo"),
            `pub fn expect(value: bool) -> Result<void, i32> { if !value { return Result.Err(1); } return Result.Ok; }
`,
        );
        trial.source(`use testing;
fn secret() -> i32 { return 42; }
fn zero() -> i32 { return 0; }
test "passes" { try testing.expect(secret() == 42); }
test "fails" { try testing.expect(false); }
test "trap" { const value = 1 / zero(); try testing.expect(value == 0); }
`);
        const list = context.zeo(["test", "--target", "app", "--list"], { cwd: trial.directory });
        succeed(list);
        const listed = list.stdout;
        assert.ok(listed.includes("app::main::passes"), `${listed}`);
        assert.ok(listed.includes("app::main::fails"), `${listed}`);
        const pass = context.zeo(["test", "--target", "app", "--filter", "passes"], { cwd: trial.directory });
        succeed(pass);
        assert.ok(pass.stdout.includes("1 passed; 0 failed"));
        assert.ok(listPaths(trial.path("build/tests")).some((entry) => extname(entry) === ".wasm"));
        const failure = context.zeo(["test", "--target", "app", "--filter", "fails"], {
            cwd: trial.directory,
        });
        assert.equal(failure.status, 1, describe(failure));
        const report = failure.stdout;
        assert.ok(report.includes("FAIL app::main::fails: propagated Result error"), `${report}`);
        assert.ok(report.includes("main.zeo:5:"), `${report}`);
        assert.ok(report.includes("try testing.expect(false)"), `${report}`);
        const trap = context.zeo(["test", "--target", "app", "--filter", "trap"], { cwd: trial.directory });
        assert.equal(trap.status, 1, describe(trap));
        const trapReport = trap.stdout;
        assert.ok(trapReport.includes("FAIL app::main::trap: runtime trap; exit"), trapReport);
        assert.ok(trapReport.includes("main.zeo:6:"), trapReport);
        let manifest = read(trial.path("package.toml"));
        manifest += `
[targets.guest_checks]
kind = 'component'
root-module = 'tests.guest'
world = 'wasi:cli/command@0.3.0'
integration-test = true
`;
        write(trial.path("package.toml"), manifest);
        mkdirSync(trial.path("src/tests/guest"), { recursive: true });
        write(
            trial.path("src/tests/guest/main.zeo"),
            `use testing;
test "integration" { try testing.expect(true); }
`,
        );
        const integration = context.zeo(
            [
                "test",
                "--target",
                "guest_checks",
                "--allow-dir",
                `${trial.directory}::/fixture`,
                "--allow-env",
                "GUEST_CHECK=1",
            ],
            { cwd: trial.directory },
        );
        succeed(integration);
        assert.ok(integration.stdout.includes("PASS guest_checks::integration"));
        const invalid_net = context.zeo(["test", "--target", "guest_checks", "--allow-net", "example.com"], {
            cwd: trial.directory,
        });
        reject(invalid_net);
        assert.ok(invalid_net.stderr.includes("--allow-net all"));
    },
    component_packages_select_only_wasi_c_sources(context) {
        const tools = managedWasiTools(context);
        const trial = wasiTrial(context);
        mkdirSync(trial.path("src/native"), { recursive: true });
        write(
            trial.path("src/native/host.c"),
            `#error host source selected for WASI
`,
        );
        write(
            trial.path("src/native/guest.c"),
            `int fixture_wasi_package_backend(void) { return 3; }
`,
        );
        write(
            trial.path("src/native/common.c"),
            `int fixture_common_package_helper(void) { return 4; }
`,
        );
        for (const [host, archive] of [
            ["windows-x64", "fake.lib"],
            ["linux-x64", "fake.a"],
        ]) {
            const directory = join(trial.path("src/native/assets"), host);
            mkdirSync(directory, { recursive: true });
            write(join(directory, archive), "not a real host archive");
        }
        trial.source(`extern C fn fixture_wasi_package_backend() -> i32;
extern C fn fixture_common_package_helper() -> i32;
fn main() -> i32 { unsafe { const value = fixture_wasi_package_backend() + fixture_common_package_helper(); if value != 7 { return 1; } } return 0; }
`);
        const manifest = read(trial.path("package.toml"));
        write(
            trial.path("package.toml"),
            `common-sources = ['src/native/common.c']
native-sources = ['src/native/host.c']
wasi-sources = ['src/native/guest.c']
${manifest}
[native-assets.windows-x64]
link-inputs = ['src/native/assets/windows-x64/fake.lib']
[native-assets.linux-x64]
link-inputs = ['src/native/assets/linux-x64/fake.a']
`,
        );
        const artifact = trial.build("iteration");
        const ran = context.exec(tools.runtime, [artifact]);
        succeed(ran);
        const manifestWithGuest = read(trial.path("package.toml"));
        write(
            trial.path("package.toml"),
            manifestWithGuest.replace(
                `wasi-sources = ['src/native/guest.c']
`,
                "",
            ),
        );
        const missing = context.zeo(["build", "--profile", "iteration"], { cwd: trial.directory });
        reject(missing);
        assert.ok(missing.stderr.includes("no wasi-sources backend"));
        const inspection = context.zeo(["component", "inspect"], { cwd: trial.directory });
        reject(inspection);
        const message = inspection.stderr;
        assert.ok(message.includes("no wasi-sources backend"), `${message}`);
        assert.ok(message.includes("add a wasi-sources backend"), `${message}`);
    },
    builds_and_runs_a_preview_three_command_component(context) {
        const tools = managedWasiTools(context);
        const trial = wasiTrial(context);
        for (let _iteration = 0; _iteration < 2; _iteration++) {
            trial.build("iteration");
        }
        const lock = context.zeo(["lock", "package.toml"], { cwd: trial.directory });
        succeed(lock);
        const locked = context.zeo(["build", "--locked", "-o", "build/locked.wasm"], {
            cwd: trial.directory,
        });
        succeed(locked);
        const artifact = trial.path("build/iteration.wasm");
        const binary = readFileSync(artifact);
        assert.ok(binary.subarray(0, 8).equals(Buffer.from([0, 97, 115, 109, 13, 0, 1, 0])));
        const run = context.exec(tools.runtime, ["run", artifact]);
        succeed(run);
        const wit = context.exec(tools.validator, ["component", "wit", artifact]);
        succeed(wit);
        assert.ok(wit.stdout.includes("export wasi:cli/run@0.3.0;"));
    },
    wasi_component_cache_reuses_valid_output_and_rebuilds_changed_or_damaged_inputs(context) {
        const trial = wasiTrial(context);
        const build = (profile: string) => {
            const output = context.zeo(["build", "--profile", profile, "--explain", "--timings"], {
                cwd: trial.directory,
            });
            succeed(output);
            return output.stderr;
        };
        assert.ok(build("iteration").includes("link: linked"));
        const reused = build("iteration");
        assert.ok(reused.includes("link: reused"), `${reused}`);
        assert.ok(reused.includes('"wasm_backend"'), `${reused}`);
        assert.ok(reused.includes("objects 0 reused, 0 compiled; link reused"), `${reused}`);
        trial.source(`fn main() -> i32 { return 7; }
`);
        assert.ok(build("iteration").includes("link: linked"));
        assert.ok(build("shipping").includes("link: linked"));
        const directory = trial.path("build/.zeo-cache/wasm-components");
        const entries = listPaths(directory);
        assert.ok(entries.length, "WASI build did not populate the component cache");
        for (const entry of entries) {
            write(entry, "damaged cache entry");
        }
        assert.ok(build("iteration").includes("link: linked"));
    },
    zeo_run_requires_explicit_filesystem_environment_and_network_grants(context) {
        const tools = managedWasiTools(context);
        const trial = wasiTrial(context);
        const command = context.zeo(["run"], { cwd: trial.directory });
        succeed(command);
        const data = trial.path("data");
        mkdirSync(data, { recursive: true });
        write(join(data, "hello.txt"), "hello");
        const filesystem = trial.path("filesystem.c");
        write(
            filesystem,
            `#include <stdio.h>
#include <stdlib.h>
#include <string.h>
int main(void) {
    FILE *file = fopen("/data/hello.txt", "rb");
    if (!file) return 7;
    char data[6] = {0};
    size_t count = fread(data, 1, 5, file);
    fclose(file);
    const char *value = getenv("ZEO_PROBE");
    return count == 5 && memcmp(data, "hello", 5) == 0 && value && strcmp(value, "yes") == 0 ? 0 : 8;
}`,
        );
        const filesystem_component = trial.path("filesystem.wasm");
        const compile = context.exec(tools.sdk, [
            "--target=wasm32-wasip3",
            filesystem,
            "-o",
            filesystem_component,
        ]);
        succeed(compile);
        const allowed = context.zeo([
            "run",
            filesystem_component,
            "--allow-dir",
            data,
            "--allow-env",
            "ZEO_PROBE=yes",
        ]);
        succeed(allowed);
        const withoutDir = context.zeo(["run", filesystem_component, "--allow-env", "ZEO_PROBE=yes"]);
        assert.equal(withoutDir.status, 1, describe(withoutDir));
        assert.ok(!withoutDir.stderr.includes("WASI host grants"));
        const withoutEnv = context.zeo(["run", filesystem_component, "--allow-dir", data]);
        assert.equal(withoutEnv.status, 1, describe(withoutEnv));
        assert.equal(withoutEnv.stderr, "", describe(withoutEnv));
        const application = trial.path("application_error.c");
        write(
            application,
            `#include <stdio.h>
int main(void) { fputs("ordinary app error\\n", stderr); return 17; }
`,
        );
        const application_component = trial.path("application_error.wasm");
        succeed(
            context.exec(tools.sdk, ["--target=wasm32-wasip3", application, "-o", application_component]),
        );
        const failed = context.zeo(["run", application_component, "--allow-dir", data]);
        assert.equal(failed.status, 1, describe(failed));
        assert.equal(
            failed.stderr,
            `ordinary app error
`,
        );
        const network = trial.path("network.c");
        write(
            network,
            `#include <wasi/__generated_wasip3.h>
#include <sys/socket.h>
#include <netinet/in.h>
#include <arpa/inet.h>
#include <errno.h>
#include <unistd.h>
int main(void) {
    wasip3_string_t name = {(uint8_t *)"localhost", 9};
    ip_name_lookup_list_ip_address_t addresses = {0};
    ip_name_lookup_error_code_t lookup_error = {0};
    if (!ip_name_lookup_resolve_addresses(&name, &addresses, &lookup_error)) return 4;
    if (!addresses.len) return 5;
    ip_name_lookup_list_ip_address_free(&addresses);
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) return 2;
    struct sockaddr_in address = {0};
    address.sin_family = AF_INET;
    address.sin_port = htons(1);
    address.sin_addr.s_addr = htonl(0x7f000001);
    int result = connect(fd, (struct sockaddr *)&address, sizeof(address));
    int failure = errno;
    close(fd);
    return result == 0 || failure == ECONNREFUSED ? 0 : 3;
}`,
        );
        const network_component = trial.path("network.wasm");
        succeed(context.exec(tools.sdk, ["--target=wasm32-wasip3", network, "-o", network_component]));
        const denied = context.zeo(["run", network_component]);
        assert.equal(denied.status, 1, describe(denied));
        assert.ok(!denied.stderr.includes("WASI host grants"));
        succeed(context.zeo(["run", network_component, "--allow-net", "all"]));
        const domain = context.zeo(["run", network_component, "--allow-net", "example.com"]);
        reject(domain);
        assert.ok(domain.stderr.includes("full network inheritance"));
    },
    wasm_guest_preserves_numeric_ownership_and_checked_failure_semantics(context) {
        const tools = managedWasiTools(context);
        const trial = wasiTrial(context);
        trial.source(`use intrinsic;
fn main() -> i32 {
    const valid: [u8; 4] = [240, 159, 152, 128];
    match intrinsic.text.parse_i64("-9223372036854775808") {
        Option.Some(n) => { if n != -9223372036854775807 - 1 { return 14; } }
        Option.None => return 15,
    }
    match intrinsic.text.parse_u64("18446744073709551616") {
        Option.Some(_) => return 16,
        Option.None => {}
    }
    const truncated: [u8; 3] = [240, 159, 152];
    match intrinsic.text.validate(&valid) {
        Result.Ok(text) => { if intrinsic.text.len(text) != 4 { return 11; } }
        Result.Err(_) => return 12,
    }
    match intrinsic.text.validate(&truncated) {
        Result.Ok(_) => return 13,
        Result.Err(_) => {}
    }
    const tiny: f32 = 1.401298464324817e-45;
    const zero: f32 = 0.0;
    const a: f32 = 1.00000011920928955078125;
    const b: f32 = 0.99999988079071044921875;
    const tiny64: f64 = 4.9406564584124654e-324;
    const max64: f64 = 1.7976931348623157e308;
    const c: f64 = 1.0000000000000002220446049250313080847263336181640625;
    const d: f64 = 0.9999999999999997779553950749686919152736663818359375;
    const wide: u128 = 18446744073709551616;
    if tiny <= zero || tiny * 0.5 != zero { return 1; }
    if !intrinsic.num.signbit(-zero) || intrinsic.num.signbit(zero) { return 2; }
    if intrinsic.num.to_bits(intrinsic.num.from_bits(f32, 0x80000000)) != 0x80000000 { return 9; }
    if intrinsic.num.to_bits(intrinsic.num.from_bits(f64, 0x7ff8000000001234)) != 0x7ff8000000001234 { return 10; }
    if intrinsic.num.fma(a, b, -1.0) != -1.4210854715202004e-14 { return 3; }
    if tiny64 <= 0.0 || tiny64 * 0.5 != 0.0 { return 6; }
    if !intrinsic.num.is_inf(max64 * 2.0) || !intrinsic.num.is_nan(0.0 / 0.0) { return 7; }
    if intrinsic.num.fma(c, d, -1.0) != -4.930380657631324e-32 { return 8; }
    if wide / 2 != 9223372036854775808 { return 4; }
    if !intrinsic.num.is_ok(intrinsic.num.exact(u8, 255)) { return 5; }
    return 0;
}`);
        for (const profile of ["debug", "iteration", "shipping"]) {
            const artifact = trial.build(profile);
            const run = context.exec(tools.runtime, ["run", artifact]);
            assert.equal(run.status, 0, `${profile}: ${run.stderr}`);
        }
        trial.source(`use intrinsic;
resource struct Handle { id: i32 }
fn release(handle: Handle) -> void { unsafe { intrinsic.ownership.assume_released(move handle); } }
fn compute() -> Result<i32, i32> {
    const handle = Handle { id: 42 };
    const answer = handle.id;
    release(move handle);
    return Result.Ok(answer);
}
fn main() -> i32 {
    match compute() {
        Result.Ok(value) => { return value - 42; }
        Result.Err(_) => { return 1; }
    }
}`);
        succeed(context.exec(tools.runtime, ["run", trial.build("iteration")]));
        trial.source(
            "fn divide(a: i32, b: i32) -> i32 { return a / b; } fn main() -> i32 { return divide(1, 0); }",
        );
        const artifact = trial.build("iteration");
        const run = context.exec(tools.runtime, ["run", artifact]);
        assert.equal(run.status, 101);
        assert.ok(run.stderr.includes("Zeo panic: division by zero"));
        trial.source(
            "fn at(index: usize) -> i32 { const values = [1, 2]; return values[index]; } fn main() -> i32 { return at(2); }",
        );
        const outOfBounds = context.exec(tools.runtime, ["run", trial.build("iteration")]);
        assert.equal(outOfBounds.status, 101, describe(outOfBounds));
        assert.match(outOfBounds.stderr, /Zeo panic: array index out of bounds/);
    },
    wasm_target_rejects_host_ffi_and_shared_atomics_before_linking(context) {
        const trial = wasiTrial(context);
        for (const [source, expected] of [
            [
                "extern C fn answer() -> i32; fn main() -> i32 { return 0; }",
                "C declarations on this target require package-local common-sources or wasi-sources",
            ],
            [
                "use intrinsic; static VALUE: AtomicI32 = intrinsic.atomic.i32(42); fn main() -> i32 { return intrinsic.atomic.load(&VALUE); }",
                "target does not provide declared lock-free 32-bit atomics",
            ],
        ]) {
            trial.source(source);
            const check = context.zeo(["check", "package.toml", "--target", "app"], { cwd: trial.directory });
            reject(check);
            assert.ok(check.stderr.includes(expected), `${check.stderr}`);
        }
    },
    dependency_c_backend_does_not_authorize_root_c_declarations(context) {
        const trial = wasiTrial(context);
        const support = trial.path("support");
        mkdirSync(join(support, "src/native"), { recursive: true });
        mkdirSync(join(support, "src/api"), { recursive: true });
        write(
            join(support, "package.toml"),
            `manifest-version = 1
wasi-sources = ['src/native/support.c']
[package]
name = 'support'
version = '0.1.0'
source-root = 'src'
namespace = 'support'
`,
        );
        write(
            join(support, "src/native/support.c"),
            `int support_answer(void) { return 42; }
`,
        );
        write(
            join(support, "src/api/api.zeo"),
            `extern C fn support_answer() -> i32;
pub fn answer() -> i32 { unsafe { return support_answer(); } }
`,
        );
        const manifest = trial.path("package.toml");
        const text = read(manifest);
        write(
            manifest,
            `${text}
[dependencies]
support = { path = 'support' }
`,
        );
        trial.source(`use support.api as api;
extern C fn unauthorized() -> i32;
fn main() -> i32 { return api.answer(); }
`);
        const lock = context.zeo(["lock", "package.toml"], { cwd: trial.directory });
        succeed(lock);
        const check = context.zeo(["check", "package.toml", "--target", "app"], { cwd: trial.directory });
        reject(check);
        const message = check.stderr;
        assert.ok(message.includes("C declarations on this target require package-local"), `${message}`);
        assert.ok(message.includes("unauthorized"), `${message}`);
        trial.source(`use support.api as api;
export C fn callback() -> i32 { return api.answer(); }
fn main() -> i32 { return callback() - 42; }
`);
        succeed(context.zeo(["check", "package.toml", "--target", "app"], { cwd: trial.directory }));
    },
    component_inspection_reports_host_imports_and_world_mismatches(context) {
        const trial = wasiTrial(context);
        const built = context.zeo(["build"], { cwd: trial.directory });
        succeed(built);
        const inspected = context.zeo(["component", "inspect"], { cwd: trial.directory });
        succeed(inspected);
        const report = inspected.stdout;
        assert.ok(report.includes("world: wasi:cli/command@0.3.0"), `${report}`);
        assert.ok(report.includes("sha256: "), `${report}`);
        assert.ok(report.includes("imports (host requirements):"), `${report}`);
        assert.ok(report.includes("wasi:cli/run@0.3.0"), `${report}`);
        const artifact = trial.path("build/app.wasm");
        const mismatch = context.zeo(["component", "inspect", artifact, "--world", "wasi:cli/command@0.3.1"]);
        reject(mismatch);
        assert.ok(mismatch.stderr.includes("does not export wasi:cli/run@0.3.1"));
        const prerelease = context.zeo([
            "component",
            "inspect",
            artifact,
            "--world",
            "wasi:cli/command@0.3.0-rc.1",
        ]);
        reject(prerelease);
        assert.ok(prerelease.stderr.includes("prerelease WIT version"));
        const custom = wasiTrial(context);
        const manifest = custom.path("package.toml");
        const text = read(manifest);
        write(manifest, text.replaceAll("wasi:cli/command@0.3.0", "demo:inspect/app@0.1.0"));
        mkdirSync(join(custom.directory, "wit"), { recursive: true });
        write(
            join(custom.directory, "wit/api.wit"),
            "package demo:inspect@0.1.0; world app { export answer: func() -> s32; } world other { export different: func() -> s32; }",
        );
        custom.source("pub fn answer() -> i32 { return 42; }");
        succeed(context.zeo(["build"], { cwd: custom.directory }));
        const customInspection = context.zeo(["component", "inspect"], { cwd: custom.directory });
        succeed(customInspection);
        assert.ok(customInspection.stdout.includes("answer:"));
        write(manifest, read(manifest).replace("demo:inspect/app@0.1.0", "demo:inspect/other@0.1.0"));
        const wrong_world = context.zeo(["component", "inspect"], { cwd: custom.directory });
        reject(wrong_world);
        assert.ok(wrong_world.stderr.includes("missing WIT export different:"));
    },
    wasi_031_command_builds_with_patched_startup(context) {
        const tools = managedWasiTools(context);
        const trial = wasiTrial(context);
        const manifest = trial.path("package.toml");
        const source = read(manifest);
        write(manifest, source.replaceAll("command@0.3.0", "command@0.3.1"));
        const checked = context.zeo(["check", manifest], { cwd: trial.directory });
        succeed(checked);
        const artifact = trial.build("iteration");
        const inspected = context.exec(tools.validator, ["component", "wit", artifact]);
        succeed(inspected);
        const wit = inspected.stdout;
        assert.ok(wit.includes("export wasi:cli/run@0.3.1;"), `${wit}`);
        assert.ok(!wit.includes("export wasi:cli/run@0.3.0;"), `${wit}`);
        const run = context.exec(tools.runtime, ["run", artifact]);
        succeed(run);
    },
};
