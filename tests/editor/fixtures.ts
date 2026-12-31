import assert from "node:assert/strict";
import { renameSync } from "node:fs";
import type { EditorTest } from "./harness.ts";

export const MEMBER_PATH = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
struct Outer { core: Layer }
fn main() -> i32 {
    const x = Outer { core: Layer { fmt: Format { format_i64: 42 } } };
    return x.core.fmt.format_i64 - 42;
}
`;

export const LOCAL_PATH = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return core.fmt.format_i64 - 42;
}
`;

export const STATIC_PATH = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
static core: Layer = Layer { fmt: Format { format_i64: 42 } };
fn main() -> i32 {
    return core.fmt.format_i64 - 42;
}
`;

export const STATIC_FIELDS = `
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
static core: Layer = Layer { fmt: Format { format_i64: 7 } };
`;

export const FIELD_RECEIVERS = `
interface Read {
    fn borrowed(self: &Self) -> i32;
    fn copied(self: Self) -> i32;
}
impl Read for i32 {
    fn borrowed(self: &Self) -> i32 { return *self; }
    fn copied(self: Self) -> i32 { return self; }
}
`;

export const CONSTANT_AND_TYPE = "pub const format_i64: i32 = 42; pub struct Marker { pub n: i32 }";

export const ORDINARY_MEM_PATH = `
use core;
use helper as mem;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
fn main() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return mem.size_of(core.fmt.format_i64) - 42;
}
`;

export const TYPE_OPERAND_PATH = `
use core;
fn main() -> i32 {
    const core = 0;
    if core.mem.size_of(core.fmt.BufWriter) == 4 { return core; }
    return 1;
}
`;

export const FIELD_METHOD = `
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

export const CYCLE_ENTRY_FMT =
    "use core.fmt as formatting; fn main() -> i32 { return formatting.answer() - 42; }";

export const CYCLE_ENTRY_READER =
    "use core.reader as reader; fn main() -> i32 { return reader.value() - 42; }";

export const CYCLE_FMT = "use core.reader as reader; pub fn answer() -> i32 { return reader.value(); }";

export const CYCLE_READER = `
use core;
struct Format { format_i64: i32 }
struct Layer { fmt: Format }
pub fn value() -> i32 {
    const core = Layer { fmt: Format { format_i64: 42 } };
    return core.fmt.format_i64;
}
`;

export function formattingCycleFixture(t: EditorTest) {
    const workspace = formattingFixture(t);
    workspace.write("core/src/fmt/fmt.zeo", CYCLE_FMT);
    workspace.write("core/src/reader/reader.zeo", CYCLE_READER);
    return workspace;
}

export const SIBLING_PACKAGE_PATH = `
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

export function withoutCoreFmt(t: EditorTest) {
    const workspace = formattingFixture(t);
    renameSync(workspace.join("core/src/fmt"), workspace.join("core/fmt"));
    return workspace;
}

export function formattingFixture(t: EditorTest) {
    const workspace = t.workspace("zeo-fmt-packages");
    workspace.write(
        "app/package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = ''\n[dependencies]\ncore = { path = '../core' }\nstd = { path = '../std' }\n",
    );
    for (const namespace of ["core", "std"]) {
        workspace.write(
            `${namespace}/package.toml`,
            `manifest-version = 1
[package]
name = 'zeo-${namespace}'
version = '0.1.0'
source-root = 'src'
namespace = '${namespace}'
`,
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
    const lock = t.compiler(["lock", "app/package.toml"], workspace.root);
    assert.ok(lock.status === 0, lock.stderr);
    return workspace;
}
