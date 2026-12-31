import assert from "node:assert/strict";
import { rmSync, copyFileSync, renameSync } from "node:fs";
import { basename, extname } from "node:path";
import { read, listPaths, succeed, type Context, type Output } from "./support.ts";
import type { Suite } from "./run.ts";

const MEMBER_PATH = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
struct Outer { core: Layer }
fn main() -> i32 {
    const x = Outer { core: Layer { fmt: Format { format_i64: 42 } } };
    return x.core.fmt.format_i64 - 42;
}
`;

const LOCAL_PATH = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return core.fmt.format_i64 - 42;
}
`;

const STATIC_PATH = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
static core: Layer = Layer { fmt: Format { format_i64: 42 } };
fn main() -> i32 {
    return core.fmt.format_i64 - 42;
}
`;

const STATIC_FIELDS = `
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
static core: Layer = Layer { fmt: Format { format_i64: 7 } };
`;

const FIELD_RECEIVERS = `
interface Read {
    fn borrowed(self: &Self) -> i32;
    fn copied(self: Self) -> i32;
}
impl Read for i32 {
    fn borrowed(self: &Self) -> i32 { return *self; }
    fn copied(self: Self) -> i32 { return self; }
}
`;

const CONSTANT_AND_TYPE = "pub const format_i64: i32 = 42; pub struct Marker { pub n: i32 }";

const ORDINARY_MEM_PATH = `
use core;
use helper as mem;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return mem.size_of(core.fmt.format_i64) - 42;
}
`;

const TYPE_OPERAND_PATH = `
use core;
fn main() -> i32 {
    const core = 0;
    if core.mem.size_of(core.fmt.BufWriter) == 4 { return core; }
    return 1;
}
`;

const FIELD_METHOD = `
use core;
struct Format { n: i32 }
impl Format {
    fn read(self: &Self) -> i32 { return self.n; }
    fn callback_null(self: &Self, n: i32) -> i32 { return self.n - n; }
}
struct Layer { fmt: Format, ffi: Format }
fn main() -> i32 {
    const value = Format { n: 42 };
    const core = Layer { fmt: value, ffi: value };
    return core.fmt.read() - 42 + core.ffi.callback_null(core.fmt.n);
}
`;

const CYCLE_ENTRY_FMT = "use core.fmt as formatting; fn main() -> i32 { return formatting.answer() - 42; }";

const CYCLE_ENTRY_READER = "use core.reader as reader; fn main() -> i32 { return reader.value() - 42; }";

const CYCLE_FMT = "use core.reader as reader; pub fn answer() -> i32 { return reader.value(); }";

const CYCLE_READER = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
pub fn value() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return core.fmt.format_i64;
}
`;

const SIBLING_PACKAGE_PATH = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    var value: i32 = 0;
    {
        const core = Layer { fmt: Format { format_i64: 42 } };
        value = core.fmt.format_i64;
    }
    return core.fmt.write_i32(value) - 42;
}
`;

function success(result: Output): string {
    succeed(result);
    return result.stderr;
}

function fmtFixture(context: Context) {
    const workspace = context.workspace();
    workspace.write(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\ncore = { path = '../core' }\nstd = { path = '../std' }\n",
    );
    for (const namespace of ["core", "std"]) {
        workspace.write(
            `${namespace}/package.toml`,
            `manifest-version = 1\n[package]\nname = 'zeo-${namespace}'\nversion = '0.1.0'\nsource-root = 'src'\nnamespace = '${namespace}'\n`,
        );
    }
    workspace.write("app/src/helper/helper.zeo", "pub fn size_of(value: i32) -> i32 { return value; }");
    workspace.write(
        "core/src/fmt/fmt.zeo",
        `
        use intrinsic;

        pub struct BufWriter { pub value: i32 }
        pub interface Writer { fn write(dst: &mut Self, value: i32) -> void; }
        impl Writer for i32 {
            fn write(dst: &mut Self, value: i32) -> void { *dst = value; }
        }
        pub fn write_text<W: Writer>(dst: &mut W, value: Text) -> void {
            if intrinsic.text.equals(value, "42") { W.write(dst, 42); }
        }
        pub fn write_i32(value: i32) -> i32 { return value; }
        `,
    );
    workspace.write("std/src/fmt/fmt.zeo", "pub fn format_i64(value: i64) -> i64 { return value + 2; }");
    success(workspace.zeo(["lock", "app/package.toml"]));
    return workspace;
}

function cycleFixture(context: Context) {
    const workspace = fmtFixture(context);
    workspace.write("core/src/fmt/fmt.zeo", CYCLE_FMT);
    workspace.write("core/src/reader/reader.zeo", CYCLE_READER);
    return workspace;
}

function withoutCoreFmt(context: Context) {
    const workspace = fmtFixture(context);
    renameSync(workspace.path("core/src/fmt"), workspace.path("core/fmt"));
    return workspace;
}

export const cases: Suite = {
    local_field_paths_do_not_require_the_colliding_module(context) {
        const workspace = cycleFixture(context);
        const manifest = workspace.path("app/package.toml");
        const main = "app/src/main.zeo";
        for (const entry of [CYCLE_ENTRY_FMT, CYCLE_ENTRY_READER]) {
            workspace.write(main, entry);
            success(workspace.buildProgram(manifest));
            assert.ok(workspace.runExe().status === 0);
        }
        for (const invalid of ["fn (", "pub fn answer() -> i32 { return unknown; }"]) {
            workspace.write("core/src/fmt/fmt.zeo", invalid);
            workspace.write(main, CYCLE_ENTRY_READER);
            success(workspace.buildProgram(manifest));
            assert.ok(workspace.runExe().status === 0);
            workspace.write(main, CYCLE_ENTRY_FMT);
            const check = workspace.zeo(["check", "app/package.toml"]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0 && stderr.includes("fmt.zeo"), `${stderr}`);
        }
        workspace.write("core/src/fmt/fmt.zeo", `${CYCLE_FMT} pub struct Marker { pub n: i32 }`);
        workspace.write(
            "core/src/reader/reader.zeo",
            `use core; ${STATIC_FIELDS} pub fn value() -> i32 { return core.fmt.format_i64; }`,
        );
        workspace.write(main, "use core.reader as reader; fn main() -> i32 { return reader.value(); }");
        success(workspace.buildProgram(manifest));
        assert.equal(workspace.runExe().status, 7);
        for (const reader of [
            "use core; pub fn value() -> i32 { { const core = 0; _ = core; } return core.fmt.answer(); }",
            "use core.fmt as formatting; pub fn value() -> i32 { return formatting.answer(); }",
            "use core; static core: i32 = 7; pub fn value() -> i32 { const m: core.fmt.Marker = core.fmt.Marker { n: 0 }; return core + m.n; }",
        ]) {
            workspace.write("core/src/reader/reader.zeo", reader);
            for (const entry of [CYCLE_ENTRY_FMT, CYCLE_ENTRY_READER]) {
                workspace.write(main, entry);
                const cycle = workspace.zeo(["check", "app/package.toml"]);
                const stderr = cycle.stderr;
                assert.ok(cycle.status !== 0 && stderr.includes("module import cycle"), `${stderr}`);
            }
        }
    },
    package_discovery_defers_value_and_type_resolution(context) {
        const workspace = withoutCoreFmt(context);
        const manifest = workspace.path("app/package.toml");
        workspace.write("app/src/main.zeo", STATIC_PATH);
        success(workspace.buildProgram(manifest));
        assert.ok(workspace.runExe().status === 0);
        workspace.write("core/src/fmt/fmt.zeo", "fn (");
        for (const source of [ORDINARY_MEM_PATH, FIELD_METHOD]) {
            workspace.write("app/src/main.zeo", source);
            success(workspace.buildProgram(manifest));
            assert.ok(workspace.runExe().status === 0);
        }
        copyFileSync(workspace.path("core/fmt/fmt.zeo"), workspace.path("core/src/fmt/fmt.zeo"));
        for (const model of ["private static core: i32 = 0;", "const core: i32 = 0;"]) {
            workspace.write("app/src/z_model.zeo", model);
            workspace.write(
                "app/src/main.zeo",
                "use core; fn main() -> i32 { return core.fmt.write_i32(42) - 42; }",
            );
            success(workspace.buildProgram(manifest));
            assert.ok(workspace.runExe().status === 0);
        }
        for (const source of [
            TYPE_OPERAND_PATH,
            TYPE_OPERAND_PATH.replaceAll("use core;", "use core; use helper as mem;").replaceAll(
                "return core;",
                "return mem.size_of(core);",
            ),
            TYPE_OPERAND_PATH.replaceAll("use core;", "use core; use intrinsic.mem as layout;").replaceAll(
                "core.mem.size_of",
                "layout.size_of",
            ),
        ]) {
            workspace.write("app/src/main.zeo", source);
            success(workspace.buildProgram(manifest));
            assert.ok(workspace.runExe().status === 0);
        }
    },
    static_fields_shadow_module_constants_in_values_and_receivers(context) {
        const workspace = fmtFixture(context);
        const main = "app/src/main.zeo";
        const model = "app/src/model.zeo";
        const moduleIndex = "core/src/fmt/fmt.zeo";
        const output = workspace.executable();
        const build = () => {
            return workspace.zeo(["build", "app/package.toml", "-o", output, "--explain"]);
        };
        const verify = (expected: number) => {
            success(build());
            assert.equal(workspace.runExe().status, expected);
            assert.ok(success(build()).includes("load: reused checked source manifest;"));
            assert.equal(workspace.runExe().status, expected);
        };
        const fields = `
        const field = &core.fmt.format_i64;
        if *field != 7 { return 1; }
        if core.fmt.format_i64.borrowed() != 7 { return 2; }
        if core.fmt.format_i64.copied() != 7 { return 3; }
        return core.fmt.format_i64;
    `;
        const caller = (imports: string, prefix: string) => {
            return `use core; ${imports} ${FIELD_RECEIVERS} fn main() -> i32 { ${prefix} ${fields} }`;
        };
        workspace.write(model, STATIC_FIELDS);
        workspace.write(main, caller("", ""));
        workspace.write(moduleIndex, "pub const format_i64: i32 = 42; fn (");
        verify(7);
        workspace.write(moduleIndex, CONSTANT_AND_TYPE);
        verify(7);
        workspace.write(main, caller("", "if core.mem.size_of(core.fmt.Marker) != 4 { return 4; }"));
        verify(7);
        workspace.write(
            main,
            caller("use core.fmt as formatting;", "if formatting.format_i64 != 42 { return 5; }"),
        );
        verify(7);
        workspace.write(
            main,
            "use core; use core.fmt as formatting; fn main() -> i32 { return formatting.format_i64; }",
        );
        verify(42);
        workspace.write(
            main,
            "use core; fn main() -> i32 { const m = core.fmt.Marker { n: 0 }; return core.fmt.format_i64 + m.n; }",
        );
        workspace.write(model, STATIC_FIELDS.replaceAll("static core", "private static core"));
        verify(42);
        workspace.write(model, STATIC_FIELDS);
        verify(7);
    },
    static_and_local_field_reads_do_not_fold_an_imported_constant(context) {
        const workspace = fmtFixture(context);
        workspace.write("core/src/fmt/fmt.zeo", CONSTANT_AND_TYPE);
        workspace.write("app/src/model.zeo", STATIC_FIELDS);
        for (const [source, message] of [
            [
                "const n: i32 = core.fmt.format_i64; fn main() -> i32 { return n; }",
                "unknown compile-time constant",
            ],
            [
                "fn main() -> i32 { comptime if core.fmt.format_i64 == 42 { return 1; } return 0; }",
                "comptime if requires a compile-time boolean condition",
            ],
            [
                "fn main() -> i32 { const items = [42; core.fmt.format_i64]; return items[41]; }",
                "array length requires a compile-time constant",
            ],
            [
                "fn main() -> i32 { var other = Format { format_i64: 7 }; comptime if other.format_i64 == 42 { return 1; } return 0; }",
                "comptime if requires a compile-time boolean condition",
            ],
        ]) {
            workspace.write(
                "app/src/main.zeo",
                `use core; use core.fmt as other; ${source} fn marker(value: core.fmt.Marker) -> i32 { return other.format_i64 + value.n; }`,
            );
            const check = workspace.zeo(["check", "app/package.toml"]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0 && stderr.includes(message), `${stderr}`);
        }
    },
    warm_discovery_reclassifies_an_imported_intrinsic_family(context) {
        const workspace = fmtFixture(context);
        workspace.write(
            "app/src/main.zeo",
            `
        use core;
        use core.mem as layout;
        struct Fields { BufWriter: i32 }
        struct Layer { fmt: Fields }
        fn main() -> i32 {
            const core = Layer { fmt: Fields { BufWriter: 42 } };
            if layout.size_of(core.fmt.BufWriter) == 4 { return 0; }
            return 1;
        }
    `,
        );
        const manifest = workspace.path("app/package.toml");
        const run = () => {
            success(workspace.buildProgram(manifest));
            return workspace.runExe().status;
        };
        assert.equal(run(), 0);
        assert.equal(run(), 0);
        const library = workspace.write(
            "core/src/mem/layout.zeo",
            "pub fn size_of(value: i32) -> i32 { return value; }",
        );
        assert.equal(run(), 1);
        assert.equal(run(), 1);
        rmSync(library);
        assert.equal(run(), 0);
    },
    warm_discovery_revalidates_added_and_removed_modules(context) {
        const workspace = fmtFixture(context);
        workspace.write(
            "app/src/main.zeo",
            "use core; fn main() -> i32 { return core.fmt.Existing.answer() - 42; }",
        );
        workspace.write(
            "core/src/fmt/fmt.zeo",
            "pub struct Existing { pub unused: i32 } impl Existing { pub fn answer() -> i32 { return 42; } }",
        );
        const candidate = "core/src/fmt/Existing";
        const executable = workspace.executable();
        const output = basename(executable);
        const build = () => workspace.zeo(["build", "app/package.toml", "-o", output, "--explain"]);
        assert.ok(success(build()).includes("check: checked;"));
        assert.equal(workspace.runExe().status, 0);
        assert.ok(success(build()).includes("load: reused checked source manifest;"));
        workspace.write(`${candidate}/unused_test.zeo`, 'test "unused" {}');
        assert.ok(success(build()).includes("load: reused checked source manifest;"));
        const moduleIndex = workspace.write(
            `${candidate}/answer.zeo`,
            "pub fn answer() -> i32 { return 43; }",
        );
        const added = build();
        let stderr = success(added);
        assert.ok(
            stderr.includes("load: source manifest missing, invalid, or source graph changed") &&
                stderr.includes("check: checked;"),
            `${stderr}`,
        );
        assert.equal(workspace.runExe().status, 1);
        assert.ok(success(build()).includes("load: reused checked source manifest;"));
        rmSync(moduleIndex);
        const removed = build();
        stderr = success(removed);
        assert.ok(
            (stderr.includes("load: source manifest missing, invalid, or source graph changed") &&
                stderr.includes("check: checked;")) ||
                (stderr.includes("load: reused checked source manifest;") &&
                    stderr.includes("check: reused;")),
            `${stderr}`,
        );
        assert.equal(workspace.runExe().status, 0);
        assert.ok(success(build()).includes("load: reused checked source manifest;"));
    },
    package_discovery_respects_value_paths_and_lexical_scopes(context) {
        const workspace = withoutCoreFmt(context);
        const manifest = "app/package.toml";
        const main = "app/src/main.zeo";
        const executable = workspace.executable();
        const output = basename(executable);
        const build = () => workspace.zeo(["build", manifest, "-o", output, "--explain"]);
        const scoped_paths = `
        use core;
        struct Format { format_i64: i32 }
        struct Layer { fmt: Format }
        enum Arms { Tuple(Layer), Record { value: Layer } }

        fn from_param(core: Layer) -> i32 {
            return core.fmt.format_i64;
        }

        fn main() -> i32 {
            const layer = Layer { fmt: Format { format_i64: 42 } };
            const arm = Arms.Record { value: layer };
            const value = match arm {
                Arms.Tuple(core) if core.fmt.format_i64 == 42 => core.fmt.format_i64,
                Arms.Record { value: core } => {
                    const selected = if true { core.fmt.format_i64 } else { 0 };
                    selected
                },
                _ => 0,
            };
            return value + from_param(layer) - 84;
        }
    `;
        for (const source of [MEMBER_PATH, LOCAL_PATH, scoped_paths]) {
            workspace.write(main, source);
            success(workspace.zeo(["check", manifest]));
            success(build());
            assert.ok(workspace.runExe().status === 0);
            assert.ok(success(build()).includes("check: reused;"));
        }
        workspace.write(main, SIBLING_PACKAGE_PATH);
        const check = workspace.zeo(["check", manifest]);
        let stderr = check.stderr;
        assert.ok(
            check.status !== 0 && stderr.includes("unknown function 'core.fmt.write_i32'"),
            `${stderr}`,
        );
        renameSync(workspace.path("core/fmt"), workspace.path("core/src/fmt"));
        success(build());
        assert.ok(workspace.runExe().status === 0);
        assert.ok(success(build()).includes("check: reused;"));
        renameSync(workspace.path("core/src/fmt"), workspace.path("core/fmt"));
        const removed = build();
        stderr = removed.stderr;
        assert.ok(
            removed.status !== 0 && stderr.includes("unknown function 'core.fmt.write_i32'"),
            `${stderr}`,
        );
        renameSync(workspace.path("core/fmt"), workspace.path("core/src/fmt"));
        for (const body of [
            "const core = 0; const writer: core.fmt.BufWriter = core.fmt.BufWriter { value: core }; return writer.value;",
            "const core = 0; if memory.size_of(core.fmt.BufWriter) != 4 { return 1; } return core;",
            "const std = std.fmt.format_i64(40); if std != 42 { return 1; } return 0;",
        ]) {
            workspace.write(
                main,
                `use core; use std; use intrinsic.mem as memory; fn main() -> i32 { ${body} }`,
            );
            success(build());
            assert.ok(workspace.runExe().status === 0);
        }
    },
    package_fmt_resolves_without_another_reference_and_on_warm_builds(context) {
        const workspace = fmtFixture(context);
        const manifest = "app/package.toml";
        const main = "app/src/main.zeo";
        const executable = workspace.executable();
        const output = basename(executable);
        for (const [imports, core, std, touching_fmt] of [
            ["use core; use std;", "core.fmt", "std.fmt", ""],
            ["use core.fmt as portable; use std.fmt as hosted;", "portable", "hosted", ""],
            [
                "use core; use std; use core.fmt as portable; use std.fmt as hosted;",
                "core.fmt",
                "std.fmt",
                "fn discover() -> core.fmt.BufWriter { return portable.BufWriter { value: 0 }; }",
            ],
        ]) {
            workspace.write(
                main,
                `
                ${imports}
                ${touching_fmt}
                fn main() -> i32 {
                    var writer: i32 = 0;
                    ${core}.write_text::<i32>(&mut writer, "42");
                    if writer != 42 || ${std}.format_i64(40) != 42 { return 1; }
                    return 0;
                }
                `,
            );
            const build = () => workspace.zeo(["build", manifest, "-o", output, "--explain"]);
            assert.ok(success(build()).includes("check: checked;"));
            assert.ok(success(build()).includes("check: reused;"));
            assert.ok(workspace.runExe().status === 0);
        }
        success(workspace.zeo(["check", manifest]));
        success(workspace.zeo(["emit-c", manifest, "-o", "generated"]));
        const units = listPaths(workspace.path("generated"));
        let c_units = 0;
        for (const unit of units) {
            const path = unit;
            if (
                extname(path).slice(1) !== undefined &&
                ((extension) => extension === "c")(extname(path).slice(1))
            ) {
                c_units += 1;
                const code = read(path);
                assert.ok(!code.includes("zeo_fmt_"), `${path}`);
            }
        }
        assert.ok(c_units > 0);
    },
    formatting_has_no_intrinsic_or_package_fallback(context) {
        const workspace = fmtFixture(context);
        for (const [source, diagnostic] of [
            [
                'use std; fn main() -> i32 { _ = std.fmt.parse_i64_slice(b"42"); return 0; }',
                "unknown function 'std.fmt.parse_i64_slice'",
            ],
            [
                'use core.fmt as format; fn main() -> i32 { _ = format.parse_i64_slice(b"42"); return 0; }',
                "unknown function 'format.parse_i64_slice'",
            ],
        ]) {
            workspace.write("app/src/main.zeo", source);
            const check = workspace.zeo(["check", "app/package.toml"]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0 && stderr.includes(diagnostic), `${stderr}`);
        }
        renameSync(workspace.path("std/src/fmt/fmt.zeo"), workspace.path("std/src/fmt.zeo"));
        workspace.write(
            "app/src/main.zeo",
            'use std.fmt as format; fn main() -> i32 { _ = format.parse_i64_slice(b"42"); return 0; }',
        );
        const check = workspace.zeo(["check", "app/package.toml"]);
        const stderr = check.stderr;
        assert.ok(check.status !== 0 && stderr.includes("module 'std.fmt' has no .zeo files"), `${stderr}`);
        const standalone = context.workspace();
        for (const [source, diagnostic] of [
            [
                'use intrinsic; fn main() -> i32 { _ = intrinsic.fmt.parse_i64_slice(b"42"); return 0; }',
                "unknown function 'intrinsic.fmt.parse_i64_slice'",
            ],
            [
                "use intrinsic.fmt as format; fn main() -> i32 { return 0; }",
                "unknown compiler intrinsic family 'fmt'",
            ],
        ]) {
            standalone.source(source);
            const check = standalone.zeo(["check", "input.zeo"]);
            const stderr = check.stderr;
            assert.ok(check.status !== 0 && stderr.includes(diagnostic), `${stderr}`);
        }
    },
};
