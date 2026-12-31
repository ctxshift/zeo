import assert from "node:assert/strict";
import { copyFileSync, existsSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { lines } from "../cli/support.ts";
import { exeSuffix, exitCode, extension, readDirectory, readText, root, success, writeSource, type Context, type Suite } from "./support.ts";

export const c_boundaries = {
    typed_pointer_macros_and_callback_null_round_trip_through_c(work: Context) {
        const header = work.path("sentinels.h");
        const native = work.path("sentinels.c");
        writeSource(
            header,
            `
#include <stddef.h>
#include <stdint.h>
typedef void (*destructor)(void *);
typedef void (*variadic)(int, ...);
extern int object;
void function(void *);
destructor get_destructor(void);
#define EMPTY ((destructor)0)
#define TRANSIENT ((destructor)-1)
#define SPECIAL ((destructor)16)
#define OBJECT_NULL ((void *)0)
#define OBJECT_SPECIAL ((const int *)(uintptr_t)16)
#define BAD_OBJECT (&object)
#define BAD_FUNCTION (&function)
#define BAD_CALL (get_destructor())
#define BAD_VARIABLE ((void *)(uintptr_t)object)
#define BAD_VARIADIC ((variadic)0)
int verify(destructor a, destructor b, destructor c, void *d, void *e);
`,
        );
        writeSource(
            native,
            `#include "sentinels.h"
int verify(destructor a, destructor b, destructor c, void *d, void *e) { return a == EMPTY && b == TRANSIENT && c == SPECIAL && d == OBJECT_NULL && e == OBJECT_SPECIAL ? 42 : 1; }
`,
        );
        const source = `
use intrinsic;
c import raw from "sentinels.h" {
    macro EMPTY;
    macro TRANSIENT;
    macro SPECIAL as Distinct;
    macro OBJECT_NULL;
    macro OBJECT_SPECIAL;
    macro NULL as HeaderNull;
    verify;
}
fn missing<T>() -> Callback<RawPointer, void> {
    return intrinsic.ffi.callback_null(Callback<RawPointer, void>);
}
repr(transparent) struct Tagged<T>(pub i32);
fn missing_tagged<T>() -> Callback<Tagged<T>, void> {
    return intrinsic.ffi.callback_null(Callback<Tagged<T>, void>);
}
fn static_callback() -> Callback<RawPointer, void> {
    unsafe { return raw.TRANSIENT; }
}
static EMPTY: Callback<RawPointer, void> = intrinsic.ffi.callback_null(Callback<RawPointer, void>);
static TRANSIENT: Callback<RawPointer, void> = static_callback();
static mut SPECIAL: RawPointer = raw.OBJECT_SPECIAL;
fn main() -> i32 {
    const tagged: Callback<Tagged<u8>, void> = missing_tagged::<u8>();
    _ = tagged;
    const a = missing::<i32>();
    const b = intrinsic.comptime.eval(missing::<i32>());
    const c = raw.EMPTY;
    const address = intrinsic.comptime.eval(raw.OBJECT_SPECIAL);
    unsafe {
        if raw.verify(a, raw.TRANSIENT, raw.Distinct, raw.OBJECT_NULL, SPECIAL) != 42 { return 1; }
        if raw.verify(b, TRANSIENT, raw.Distinct, raw.HeaderNull, address) != 42 { return 2; }
        const folded = intrinsic.comptime.eval(raw.Distinct);
        if raw.verify(c, TRANSIENT, folded, raw.OBJECT_NULL, address) != 42 { return 3; }
        return raw.verify(EMPTY, raw.TRANSIENT, folded, raw.OBJECT_NULL, SPECIAL);
    }
}
`;
        const emitted = work.emit(source);
        success(emitted);
        const generated = readDirectory(work.path("output.c")).filter((path) => extension(path) === "c");
        assert.ok(generated.some((path) => {
            return readText(path).includes("zeo_callback_from_address(");
        }));
        generated.push(native);
        const binary = work.native(
            generated,
            false,
        );
        exitCode(work.execute(binary, []), 42);

        const check = (source: string) => {
            const path = work.path("input.zeo");
            writeSource(path, source);
            return work.zeo(["check", path]);
        };
        success(check(source));
        for (const [name, message] of [
            ["BAD_OBJECT", "C object and function addresses are unsupported"],
            ["BAD_FUNCTION", "C object and function addresses are unsupported"],
            ["BAD_CALL", "not a supported constant"],
            ["BAD_VARIABLE", "not a supported constant"],
            ["BAD_VARIADIC", "unsupported C function pointer type"],
        ]) {
            const bad = check(`c import raw from "sentinels.h" { macro ${name}; } fn main() -> i32 { return 0; }`);
            assert.ok(bad.status !== 0);
            const diagnostic = bad.stderr;
            assert.ok(diagnostic.includes(message) && diagnostic.includes(name), diagnostic);
        }
        const bad = check("c import raw from \"sentinels.h\" { macro TRANSIENT; } fn main() -> i32 { _ = raw.TRANSIENT; return 0; }");
        assert.ok(bad.status !== 0);
        assert.ok(bad.stderr.includes("nonzero C callback sentinels require an unsafe block"));
    },

    callback_null_rejects_invalid_type_arguments_and_traps_on_call(work: Context) {
        for (const [args, message] of [
            ["", "expects one Callback"],
            ["Callback<i32>, Callback<i32>", "expects one Callback"],
            ["i32", "requires a Callback"],
            ["42", "requires a Callback"],
        ]) {
            const bad = work.emit(`fn main() -> i32 { _ = intrinsic.ffi.callback_null(${args}); return 0; }`);
            assert.ok(bad.status !== 0);
            const diagnostic = bad.stderr;
            assert.ok(diagnostic.includes(message), diagnostic);
        }
        for (const keyword of ["return", "tail return"]) {
            const emitted = work.emit(`fn run(cb: Callback<i32>) -> i32 {
    ${keyword} cb();
}
fn main() -> i32 { return run(intrinsic.ffi.callback_null(Callback<i32>)); }`);
            success(emitted);
            const binary = work.native([work.path("output.c")], true);
            const output = work.execute(binary, []);
            assert.equal(output.status, 101);
            const stderr = output.stderr;
            const stderrLines = lines(stderr);
            assert.equal(stderrLines.shift(), "Zeo panic: null callback invocation");
            assert.ok(stderrLines.shift()?.endsWith("input.zeo:2"), stderr);
        }
    },

    c_macro_import_rejects_transitive_expansion_context(work: Context) {
        writeSource(
            work.path("helpers.h"),
            `
#define LINE_HELPER() __LINE__
#define COUNTER __COUNTER__
#define PASTE(a, b) a ## b
#define REPLACED __LINE__
#define REMOVED __COUNTER__
`,
        );
        writeSource(
            work.path("macros.h"),
            `
#include <stdint.h>
#include "helpers.h"
#define DIRECT ((void *)(uintptr_t)__LINE__)
#define VIA_ALIAS DIRECT
#define POINTER_HOPS (VIA_ALIAS)
#define VIA_HELPER (LINE_HELPER() + 1)
#define VIA_COUNTER COUNTER
#define COMPOUND_COUNTER (VIA_COUNTER + 1)
#define VIA_PASTE PASTE(4, 2)
#define BUILTIN ((void *)(uintptr_t)__builtin_LINE())
#define BUILTIN_COLUMN ((void *)(uintptr_t)__builtin_COLUMN())
#define BUILTIN_FILE __builtin_FILE()
#define BUILTIN_FILE_NAME __builtin_FILE_NAME()
#define BUILTIN_FUNCTION __builtin_FUNCTION()
#define BUILTIN_FUNCSIG __builtin_FUNCSIG()
#define BUILTIN_SOURCE_LOCATION __builtin_source_location()
#define FUNCTION_SIZE ((void *)(uintptr_t)sizeof(__func__))
#define FUNCTION_SIZE_ALIAS FUNCTION_SIZE
#define FUNCTION_EXTENSION_SIZE sizeof(__FUNCTION__)
#define PRETTY_FUNCTION_SIZE sizeof(__PRETTY_FUNCTION__)
#define FUNCSIG_SIZE sizeof(__FUNCSIG__)
#define FUNCDNAME_SIZE sizeof(__FUNCDNAME__)
#define FILE_NAME_SIZE sizeof(__FILE_NAME__)
#if __is_identifier(L__FUNCTION__)
enum { L__FUNCTION__ = 42 };
#define STABLE_WIDE L__FUNCTION__
#define WIDE_FUNCTION_SIZE sizeof(__func__)
#define WIDE_FUNCSIG_SIZE sizeof(__FUNCSIG__)
#else
#define STABLE_WIDE 42
#define WIDE_FUNCTION_SIZE sizeof(L__FUNCTION__)
#define WIDE_FUNCSIG_SIZE sizeof(L__FUNCSIG__)
#endif
enum { LOC = 42 };
#define LOC(x) (__LINE__ + (x))
#define ENUM_ALIAS LOC
#define DISCARD(x) 42
#define STABLE DISCARD(__LINE__)
#define STABLE_PASTE DISCARD(PASTE(4, 2))
#define STABLE_LITERAL (sizeof("__builtin_LINE()") ? 42 : 0)
#define STABLE_BUILTIN DISCARD(__builtin_COLUMN())
#define STABLE_FUNCTION_NAME DISCARD(__func__)
#if __INCLUDE_LEVEL__ > 0
#define INCLUDE_ONLY __LINE__
#endif
#define VIA_INCLUDE_ONLY INCLUDE_ONLY
#define BASE ((void *)16)
#define ALIAS BASE
#define ALIAS_HOPS ALIAS
#define UNDEFINED __LINE__
#undef UNDEFINED
enum { UNDEFINED = 42 };
#undef REPLACED
#define REPLACED 42
#define USE_REPLACED REPLACED
#undef REMOVED
enum { REMOVED = 42 };
#define USE_REMOVED REMOVED
`,
        );
        const check = (selection: string, body: string) => {
            const path = work.path("input.zeo");
            writeSource(
                path,
                `c import raw from "macros.h" { ${selection} } fn main() -> i32 { ${body} }`,
            );
            return work.zeo(["check", path]);
        };
        const good = check(
            "macro ALIAS_HOPS; macro USE_REPLACED; macro USE_REMOVED; macro ENUM_ALIAS; macro STABLE; macro STABLE_PASTE; macro STABLE_LITERAL; macro STABLE_BUILTIN; macro STABLE_FUNCTION_NAME; macro STABLE_WIDE;",
            "const pointer: RawPointer = raw.ALIAS_HOPS; _ = pointer; if raw.USE_REPLACED != 42 || raw.USE_REMOVED != 42 || raw.ENUM_ALIAS != 42 || raw.STABLE != 42 || raw.STABLE_PASTE != 42 || raw.STABLE_LITERAL != 42 || raw.STABLE_BUILTIN != 42 || raw.STABLE_FUNCTION_NAME != 42 || raw.STABLE_WIDE != 42 { return 1; } return 0;",
        );
        success(good);
        for (const name of [
            "DIRECT",
            "VIA_ALIAS",
            "POINTER_HOPS",
            "VIA_HELPER",
            "COUNTER",
            "VIA_COUNTER",
            "COMPOUND_COUNTER",
            "VIA_PASTE",
            "VIA_INCLUDE_ONLY",
            "BUILTIN",
            "BUILTIN_COLUMN",
            "BUILTIN_FILE",
            "BUILTIN_FILE_NAME",
            "BUILTIN_FUNCTION",
            "BUILTIN_FUNCSIG",
            "BUILTIN_SOURCE_LOCATION",
            "FUNCTION_SIZE",
            "FUNCTION_SIZE_ALIAS",
            "FUNCTION_EXTENSION_SIZE",
            "PRETTY_FUNCTION_SIZE",
            "FUNCSIG_SIZE",
            "FUNCDNAME_SIZE",
            "FILE_NAME_SIZE",
            "WIDE_FUNCTION_SIZE",
            "WIDE_FUNCSIG_SIZE",
        ]) {
            const bad = check(`macro ${name};`, "return 0;");
            assert.ok(bad.status !== 0, name);
            const diagnostic = bad.stderr;
            assert.ok(diagnostic.includes("[E0205]") && diagnostic.includes("macro depends on its expansion context") && diagnostic.includes(name), diagnostic);
        }

        const undefined = check("macro UNDEFINED;", "return 0;");
        assert.ok(undefined.status !== 0);
        assert.ok(undefined.stderr.includes("macro is not defined after including the C header"));
    },

    imports_selected_c_header_declarations(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        mkdirSync(work.path("src/native"), { recursive: true });
        writeSource(
            work.path("package.toml"),
            `manifest-version = 1
native-sources = ['src/native/math.c']
[package]
name = 'c-app'
version = '0.1.0'
source-root = 'src'
[c]
include-dirs = ['src/native']
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        writeSource(work.path("src/native/math.h"), `#include <stdint.h>
#include <stddef.h>
extern int zeo_c_address, zeo_c_probe;
extern int __zeo_c_probe_type, __zeo_c_probe_address;
extern int __zeo_c_macro_probe_0_type;
#define __zeo_c_macro_probe_1_expand(...) 1
enum { __zeo_c_macro_probe_2_address = 0 };
#if __INCLUDE_LEVEL__ > 0
extern int __zeo_c_macro_probe_3_type;
#endif
typedef void (*handler)(void);
#define EMPTY ((handler)0)
#define NUMBER 42
#define C_OFFSET 2
enum { C_BONUS = 1 };
uint32_t answer(size_t length, uint32_t seed);
int inspect(const void *data);
`);
        writeSource(work.path("src/native/math.c"), `#include "math.h"
uint32_t answer(size_t length, uint32_t seed) { return (uint32_t)length + seed + C_OFFSET + C_BONUS; }
int inspect(const void *data) { return data != 0; }
`);
        const zeo = work.path("src/app/main.zeo");
        writeSource(zeo, `c import math from "math.h" { answer as add; C_BONUS; macro C_OFFSET; macro EMPTY; macro NUMBER; inspect; }
fn main() -> i32 { const empty: Callback<void> = math.EMPTY; _ = empty; if math.C_BONUS != 1 || math.C_OFFSET != 2 || math.NUMBER != 42 { return 1; } unsafe { if math.add(39, 0) != 42 { return 2; } } return 0; }
`);
        const check = work.zeo(["check", work.path("package.toml"), "--target", "app"]);
        success(check);
        success(
            work.zeo(["emit-c", work.path("package.toml"), "-o", work.path("emitted"), "--target", "app"]),
        );
        const executable = work.path(`c-package${exeSuffix}`);
        const build = work.zeo(["build", work.path("package.toml"), "--target", "app", "-o", executable]);
        success(build);
        exitCode(work.execute(executable, []), 0);

        const manifest = work.path("package.toml");
        const original_manifest = readText(manifest);
        writeSource(
            manifest,
            original_manifest.replaceAll(`native-sources = ['src/native/math.c']
`, ""),
        );
        const missing_native = work.zeo(["build", manifest, "--target", "app"]);
        assert.ok(missing_native.status !== 0);
        const report = missing_native.stderr;
        assert.ok(report.includes("unresolved C symbol 'answer'"), report);
        assert.ok(report.includes("main.zeo:1:"), report);
        writeSource(manifest, original_manifest);

        writeSource(
            zeo,
            `c import math from "math.h" { answer; }
fn main() -> i32 { _ = math.answer(1, 0); return 0; }
`,
        );
        const safe_call = work.zeo(["check", work.path("package.toml"), "--target", "app"]);
        assert.ok(safe_call.status !== 0);
        assert.ok(safe_call.stderr.includes("unsafe"));

        writeSource(
            zeo,
            `c import math from "math.h" { answr; }
fn main() -> i32 { return 0; }
`,
        );
        const missing = work.zeo(["check", work.path("package.toml"), "--target", "app"]);
        assert.ok(missing.status !== 0);
        assert.ok(missing.stderr.includes("selection 'answr'"));
        writeSource(
            work.path("src/native/math.h"),
            `struct Pair { int first; int second; };
struct Pair unsupported(void);
`,
        );
        writeSource(
            zeo,
            `c import math from "math.h" { unsupported; }
fn main() -> i32 { return 0; }
`,
        );
        const unsupported = work.zeo(["check", work.path("package.toml"), "--target", "app"]);
        assert.ok(unsupported.status !== 0);
        assert.ok(unsupported.stderr.includes("value Pair;"));
    },

    imports_c_records_callbacks_and_enums_by_value(work: Context) {
        const manifest = work.path("package.toml");
        writeSource(
            manifest,
            `
manifest-version = 1
native-sources = ['src/native/native.c']
[package]
name = 'c-values'
version = '0.1.0'
source-root = 'src'
[c]
include-dirs = ['src/native']
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        mkdirSync(work.path("src/app"), { recursive: true });
        mkdirSync(work.path("src/native"), { recursive: true });
        const header = `
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
typedef struct Point { int32_t x; int32_t y; } Point;
typedef unsigned int (*Adjust)(uint32_t, ptrdiff_t);
typedef struct {
    uint32_t context[4];
    const void *id;
    const void *tree;
} Node;
typedef struct { Node node; Point point; bool live; Adjust adjust; size_t length; } Envelope;
enum Signed { NEGATIVE = -7 };
Envelope transform(Envelope input, uint32_t (*seed)(void), Adjust adjust);
enum Signed signed_identity(enum Signed input);
#ifdef __clang__
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wstrict-prototypes"
#endif
int fallback(int (*variadic)(const char *, ...), int (*unprototyped)(), Point (*unsupported)(void));
#ifdef __clang__
#pragma clang diagnostic pop
#endif
int layout(size_t size, size_t alignment, size_t context, size_t id, size_t tree);
`;
        writeSource(work.path("src/native/api.h"), header);
        const native = work.path("src/native/native.c");
        writeSource(native, `
#include "api.h"
Envelope transform(Envelope input, uint32_t (*seed)(void), Adjust adjust) {
    input.node.context[3] = adjust(seed(), -2);
    input.point.x += input.point.y;
    input.live = !input.live;
    input.adjust = adjust;
    input.length += 1;
    return input;
}
enum Signed signed_identity(enum Signed input) { return input; }
#ifdef __clang__
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wstrict-prototypes"
#endif
int fallback(int (*variadic)(const char *, ...), int (*unprototyped)(), Point (*unsupported)(void)) {
    return variadic == NULL && unprototyped == NULL && unsupported == NULL;
}
#ifdef __clang__
#pragma clang diagnostic pop
#endif
int layout(size_t size, size_t alignment, size_t context, size_t id, size_t tree) {
    return size == sizeof(Node) && alignment == _Alignof(Node) && context == offsetof(Node, context)
        && id == offsetof(Node, id) && tree == offsetof(Node, tree);
}
`);
        const source = work.path("src/app/main.zeo");
        writeSource(source, `
use intrinsic;
c import api from "api.h" {
    transform; signed_identity; fallback; layout; NEGATIVE;
    value Envelope; value Node as RawNode;
}
export C fn seed() -> u32 { return 44; }
export C fn adjust(value: u32, offset: isize) -> u32 {
    return intrinsic.num.assert_exact(u32, intrinsic.num.assert_exact(isize, value) + offset);
}
fn main() -> i32 {
    const missing = intrinsic.mem.raw_null();
    const node = api.RawNode { context: [0; 4], id: missing, tree: missing };
    const input = api.Envelope {
        node: node, point: api.Point { x: 3, y: 4 }, live: false,
        adjust: intrinsic.ffi.callback(adjust), length: 9,
    };
    unsafe {
        const base = intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&node));
        if api.layout(
            intrinsic.mem.size_of(api.RawNode), intrinsic.mem.align_of(api.RawNode),
            intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&node.context)) - base,
            intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&node.id)) - base,
            intrinsic.mem.raw_addr(intrinsic.mem.raw_ref(&node.tree)) - base,
        ) != 1 { return 1; }
        const output = api.transform(input, intrinsic.ffi.callback(seed), intrinsic.ffi.callback(adjust));
        if output.node.context[3] != 42 || output.point.x != 7 || !output.live || output.length != 10 {
            return 2;
        }
        const callback = output.adjust;
        if callback(42, -2) != 40 { return 3; }
        const signed_value: i32 = api.signed_identity(api.NEGATIVE);
        if signed_value != -7 { return 4; }
        if api.fallback(missing, missing, missing) != 1 { return 5; }
    }
    return 0;
}
`);
        const check = work.zeo(["check", manifest]);
        success(check);
        const executable = work.path(`c-values${exeSuffix}`);
        const build = (profile: string) => {
            return work.zeo(["build", manifest, "--target", "app", "--profile", profile, "-o", executable]);
        };
        for (const profile of ["debug", "iteration"]) {
            success(build(profile));
            exitCode(work.execute(executable, []), 0);
        }

        writeSource(
            work.path("src/native/api.h"),
            `
enum Unsigned : unsigned int { HIGH = 0xffffffffU };
enum Unsigned unsigned_identity(enum Unsigned input);
enum Wide : unsigned long long { TOP = 0xffffffffffffffffULL };
enum WideSigned : long long { LOW = -0x100000000LL };
`,
        );
        writeSource(
            source,
            `
c import api from "api.h" { unsigned_identity; HIGH; TOP; LOW; }
fn unsigned_value() -> u32 { unsafe { return api.unsigned_identity(api.HIGH); } }
const top: u64 = api.TOP;
const low: i64 = api.LOW;
fn main() -> i32 {
    if unsigned_value() == 4294967295 && top == 18446744073709551615 && low == -4294967296 { return 0; }
    return 1;
}
`,
        );
        // The fixed-width enum declaration is understood by libclang; the
        // native C implementation uses its unsigned int ABI on C11 compilers.
        writeSource(
            native,
            `unsigned int unsigned_identity(unsigned int input) { return input; }
`,
        );
        success(build("iteration"));
        exitCode(work.execute(executable, []), 0);
    },

    rejects_unsupported_c_value_structs_at_the_selection(work: Context) {
        const source = work.path("main.zeo");
        writeSource(
            source,
            `
c import api from "api.h" { value Bad; }
fn main() -> i32 { return 0; }
`,
        );
        for (const [header, diagnostic] of [
            ["typedef struct Bad Bad;", "complete C struct definition"],
            ["typedef union { int member; } Bad;", "C unions"],
            ["typedef struct { int member : 3; } Bad;", "bitfield 'member'"],
            ["typedef struct { int length; int values[]; } Bad;", "flexible array"],
            ["typedef struct { struct { int member; }; } Bad;", "anonymous fields"],
            ["typedef struct { long double member; } Bad;", "unsupported C type"],
            [`#pragma pack(push, 1)
typedef struct { char tag; int member; } Bad;
#pragma pack(pop)`, "non-natural C layout"],
            ["struct __attribute__((packed)) Bad { char tag; };", "non-natural C layout"],
            ["typedef struct { int x; } Bad __attribute__((aligned(16)));", "non-natural C layout"],
            ["typedef int AlignedInt __attribute__((aligned(8))); struct Bad { long long head; AlignedInt a; int tail; };", "non-natural C layout"],
            ["typedef struct { int values[2]; } Aligned __attribute__((aligned(8))); struct Bad { long long head; Aligned items[2]; };", "non-natural C layout"],
            ["typedef struct { _Alignas(32) int member; } Bad;", "non-natural C layout"],
        ]) {
            writeSource(work.path("api.h"), header);
            const result = work.zeo(["check", source]);
            const error = result.stderr;
            assert.ok(result.status !== 0, `accepted ${header}`);
            assert.ok(error.includes("selection 'Bad'") && error.includes(diagnostic), error);
        }
    },

    imports_c_structs_with_layout_neutral_pragmas(work: Context) {
        writeSource(
            work.path("api.h"),
            `
#pragma pack(push, 1)
struct SingleByte { char tag; };
#pragma pack(pop)
#pragma GCC visibility push(default)
struct Visible { int value; };
#pragma GCC visibility pop
`,
        );
        const source = work.path("main.zeo");
        writeSource(
            source,
            `
c import api from "api.h" { value SingleByte; value Visible; }
fn main() -> i32 { return 0; }
`,
        );
        const checked = work.zeo(["check", source]);
        success(checked);
    },

    c_import_checks_typedefs_and_nested_callbacks(work: Context) {
        const header = work.path("api.h");
        writeSource(
            header,
            `
#ifndef _MSC_VER
typedef unsigned char size_t;
size_t count(size_t input);
#else
unsigned char count(unsigned char input);
#endif
typedef unsigned char ptrdiff_t;
ptrdiff_t offset(ptrdiff_t input);
typedef int (*Inner)(void);
typedef Inner (*Factory)(void);
typedef void (*Consumer)(Inner);
void accept_factory(Factory factory);
void accept_consumer(Consumer consumer);
void accept_callback(Inner callback);
`,
        );
        const source = work.path("main.zeo");
        const check = (body: string) => {
            writeSource(
                source,
                `
use intrinsic;
c import api from "api.h" { count; offset; accept_factory; accept_consumer; accept_callback; }
fn main() -> i32 { unsafe { ${body} } return 0; }
`,
            );
            return work.zeo(["check", source]);
        };
        const checked = check(
            "const n: u8 = 1; const a: u8 = api.count(n); const b: u8 = api.offset(n); api.accept_factory(intrinsic.mem.raw_null()); api.accept_consumer(intrinsic.mem.raw_null());",
        );
        success(checked);
        success(check("const input: u8 = 42; const result: u8 = api.count(input); _ = result;"));
        const wrongWidth = check("const input: u16 = 256; _ = api.count(input);");
        assert.ok(wrongWidth.status !== 0 && wrongWidth.stderr.includes("expected u8, found u16"), wrongWidth.stderr);

        const rejected = check("api.accept_callback(intrinsic.mem.raw_null());");
        const error = rejected.stderr;
        assert.ok(rejected.status !== 0);
        assert.ok(error.includes("expected C callback, found RawPointer") && error.includes("parameter type declared here"), error);
        assert.ok(!error.includes(".c-generated.zeo") && error.includes("main.zeo:3:"), error);
    },

    builds_and_reuses_a_generic_wrapper_around_platform_c(work: Context) {
        const source = work.path("input.zeo");
        writeSource(
            source,
            `
extern C fn abs(value: i32) -> i32;
fn identity<T>(value: T) -> T { return move value; }
fn absolute(value: i32) -> i32 {
    if value == -2147483648 { return 0; }
    // C abs accepts every i32 except its minimum on the validated hosts.
    unsafe { return abs(value); }
}
fn main() -> i32 { return identity::<i32>(absolute(-42)); }
`,
        );
        const executable = work.path(`program${exeSuffix}`);
        for (let _ = 0; _ < 2; _++) {
            success(
                work.zeo(["build", source, "-o", executable]),
            );
            exitCode(work.execute(executable, []), 42);
        }
    },

    calls_c_with_checked_wrapper_records_packed_values_and_callback(work: Context) {
        success(work.emit(
            `
repr(C) struct Pair { pub first: u8, pub second: i32 }
repr(C, packed) struct Packet { pub tag: u8, pub value: i32 }
repr(C, align(16)) struct Aligned { pub value: i32 }
extern C fn foreign_pair(pair: Pair) -> Pair;
extern C fn foreign_packet(packet: Packet) -> Packet;
extern C fn foreign_callback(callback: Callback<i32, i32>, value: i32) -> i32;
extern C fn foreign_pointer_callback(callback: Callback<RawPointer, RawPointer>, value: RawPointer) -> i32;
extern C fn foreign_write(bytes: RawPointer, count: usize) -> void;
export C fn callback_increment(value: i32) -> i32 { return value + 1; }
export C fn callback_echo(value: RawPointer) -> RawPointer { return value; }
export C fn layout_pair(value: Pair) -> Pair { return value; }
export C fn layout_packet(value: Packet) -> Packet { return value; }
export C fn layout_aligned(value: Aligned) -> Aligned { return value; }
fn fill(buffer: &mut Buffer) -> void {
    const view = intrinsic.mem.slice(&*buffer);
    if intrinsic.mem.len(view) == 0 { return; }
    // Contract: C writes exactly one live byte synchronously, without retention.
    unsafe { foreign_write(intrinsic.mem.raw(&mut *buffer), 1); }
}
fn main() -> i32 {
    var storage: [u8; 16] = [0; 16];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 1, 0);
    defer intrinsic.mem.release(move buffer);
    fill(&mut buffer);
    const bytes = intrinsic.mem.slice(&buffer);
    if bytes[0] != 42 { return 1; }
    unsafe {
        if foreign_pointer_callback(intrinsic.ffi.callback(callback_echo), intrinsic.mem.raw(&mut buffer)) != 42 { return 3; }
        const pair = foreign_pair(Pair { first: 2, second: 40 });
        var packets = [Packet { tag: 1, value: 39 }; 2];
        packets[1].value = 40;
        const packet = foreign_packet(packets[1]);
        if pair.second != 42 || packet.value != 41 { return 2; }
        return foreign_callback(intrinsic.ffi.callback(callback_increment), packet.value);
    }
}
`,
        ));
        const output = work.path("output.c");
        let generated = readText(output);
        generated += `
#include <stddef.h>
`;
        for (const [symbol, size, alignment, offset] of [
            ["layout_pair", 8, 4, 4],
            ["layout_packet", 5, 1, 1],
            ["layout_aligned", 16, 16, undefined],
        ]) {
            const signature = lines(generated).find((line) => line.includes(` ${symbol}(`));
            assert.ok(signature, `missing generated declaration for ${symbol}`);
            const ty = signature.trim().split(/\s+/).find((word) => word.startsWith("zeo_type_"));
            assert.ok(ty, signature);
            generated += `
_Static_assert(sizeof(${ty}) == ${size}, "size");
_Static_assert(_Alignof(${ty}) == ${alignment}, "alignment");` + "\n";
            if (offset !== undefined) {
                const field = (symbol === "layout_pair" ? "second" : "value");
                generated += `_Static_assert(offsetof(${ty}, ${field}) == ${offset}, "offset");\n`;
            }
        }
        writeSource(output, generated);
        const foreign = work.path("foreign.c");
        writeSource(
            foreign,
            `
#include <stdint.h>
#include <stddef.h>
typedef struct { uint8_t first; int32_t second; } Pair;
#pragma pack(push, 1)
typedef struct { uint8_t tag; int32_t value; } Packet;
#pragma pack(pop)
Pair foreign_pair(Pair p) { p.second += p.first; return p; }
Packet foreign_packet(Packet p) { p.value += p.tag; return p; }
int32_t foreign_callback(int32_t (*callback)(int32_t), int32_t value) { return callback(value); }
int32_t foreign_pointer_callback(void *(*callback)(void *), void *value) { return callback(value) == value ? 42 : 0; }
void foreign_write(uint8_t *bytes, uintptr_t count) { if (count == 1) bytes[0] = 42; }
_Static_assert(sizeof(Pair) == 8 && offsetof(Pair, second) == 4, "C pair ABI");
_Static_assert(sizeof(Packet) == 5 && offsetof(Packet, value) == 1, "C packet ABI");
`,
        );
        for (const optimized of [false, true]) {
            const executable = work.native([output, foreign], optimized);
            exitCode(work.execute(executable, []), 42);
        }
    },

    rejects_invalid_c_boundaries_and_packed_references(work: Context) {
        for (const [source, message] of [
            ["export C fn cb(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = 1; const f = intrinsic.ffi.callback(cb); return 0; }", "unshadowed export C"],
            ["extern C fn abs(value: i32) -> i32; fn main() -> i32 { return abs(-1); }", "reviewed C safety contract"],
            ["extern C fn bad(value: i7) -> i32; fn main() -> i32 { return 0; }", "ABI scalars"],
            ["struct Native { x: i32 } extern C fn bad(value: Native) -> i32; fn main() -> i32 { return 0; }", "repr(C)"],
            ["extern C fn bad(value: &i32) -> i32; fn main() -> i32 { return 0; }", "ABI scalars"],
            ["extern C fn bad<T>(value: T) -> i32; fn main() -> i32 { return 0; }", "generic parameters"],
            ["extern C fn bad() -> i32 { return 1; } fn main() -> i32 { return 0; }", "without a body"],
            ["repr(C, align(3)) struct Bad { x: i32 } fn main() -> i32 { return 0; }", "power of two"],
            ["repr(C) struct Bad { x: i7 } fn main() -> i32 { return 0; }", "C-compatible fields"],
            ["repr(C, packed) struct P { pub x: i32 } fn main() -> i32 { const p = P { x: 1 }; const r = &p.x; return *r; }", "cannot form aligned references"],
            ["fn ordinary(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = intrinsic.ffi.callback(ordinary); return 0; }", "export C function"],
            ["extern C fn bad(cb: Callback<Buffer, i32>) -> i32; fn main() -> i32 { return 0; }", "scalar or RawPointer parameters"],
            ["extern C fn foreign() -> i32; fn main() -> i32 { unsafe { return intrinsic.comptime.eval(foreign()); } }", "foreign calls are unavailable"],
            ["extern C fn main() -> i32;", "reserved"],
        ]) {
            const trial = work.workspace("invalid-boundary");
            const output = trial.emit(source);
            assert.ok(output.status !== 0, `accepted: ${source}`);
            const error = output.stderr;
            assert.ok(error.includes(message), `expected ${message}: ${error}`);
            assert.ok(!existsSync(trial.path("output.c")));
        }
    },

    supports_repr_transparent_c_abi_and_rejects_invalid_layouts(work: Context) {
        success(work.emit(
            `
repr(transparent) struct Port(pub u16);
repr(transparent) struct NamedPort { pub raw: u16 }
repr(transparent) struct OuterPort(pub Port);
static DEFAULT_PORT: Port = Port(80);
extern C fn c_bump_port(p: Port) -> OuterPort;
extern C fn c_swap_ports(a: RawPtr<Port>, b: RawPtr<NamedPort>) -> void;
extern C fn c_apply_cb(cb: Callback<Port, Port>, p: Port) -> Port;
export C fn bump_port_cb(p: Port) -> Port { return Port(p.0 + 1); }
fn main() -> i32 {
    var storage: [u8; 32] = [0; 32];
    var allocator = intrinsic.mem.fixed(&mut storage);
    defer intrinsic.mem.end(move allocator);
    var buffer = intrinsic.mem.allocate_or_panic(&mut allocator, 32, 0);
    defer intrinsic.mem.release(move buffer);
    const base_raw = intrinsic.mem.raw(&mut buffer);
    const a: Port = DEFAULT_PORT;
    unsafe {
        const bumped: OuterPort = c_bump_port(a);
        const base_addr = intrinsic.mem.raw_addr(base_raw);
        const rem = base_addr % 4;
        var aligned: usize = base_addr;
        if rem != 0 {
            aligned = base_addr + (4 - rem);
        }
        const pa = intrinsic.mem.raw_ptr_from_addr(Port, aligned);
        const pb = intrinsic.mem.raw_ptr_from_addr(NamedPort, aligned + 4);
        intrinsic.mem.raw_ptr_write(pa, a);
        intrinsic.mem.raw_ptr_write(pb, NamedPort { raw: 400 });
        c_swap_ports(pa, pb);
        const swapped_a = intrinsic.mem.raw_ptr_read(pa);
        const swapped_b = intrinsic.mem.raw_ptr_read(pb);
        const cb_res = c_apply_cb(intrinsic.ffi.callback(bump_port_cb), swapped_a);
        if bumped.0.0 != 82 || swapped_a.0 != 400 || swapped_b.raw != 80 || cb_res.0 != 401 {
            return 1;
        }
    }
    return 42;
}
`,
        ));
        const output = work.path("output.c");
        const generated = readText(output);
        assert.ok(generated.includes("typedef uint16_t zeo_type_"), `expected typedef uint16_t in generated C:
${generated}`);
        const foreign = work.path("foreign_transparent.c");
        writeSource(
            foreign,
            `
#include <stdint.h>
uint16_t c_bump_port(uint16_t p) { return (uint16_t)(p + 2); }
void c_swap_ports(uint16_t *a, uint16_t *b) { uint16_t tmp = *a; *a = *b; *b = tmp; }
uint16_t c_apply_cb(uint16_t (*cb)(uint16_t), uint16_t p) { return cb(p); }
`,
        );
        for (const optimized of [false, true]) {
            const executable = work.native([output, foreign], optimized);
            exitCode(work.execute(executable, []), 42);
        }

        for (const [source, expected] of [
            ["repr(transparent) struct Empty(); fn main() -> i32 { return 0; }", "exactly one field"],
            ["repr(transparent) struct Two(pub u16, pub u16); fn main() -> i32 { return 0; }", "exactly one field"],
            ["repr(transparent, packed) struct Bad(pub u16); fn main() -> i32 { return 0; }", "cannot be combined"],
            ["repr(transparent) enum Kind { A, B } fn main() -> i32 { return 0; }", "requires a struct"],
            ["repr(transparent) resource struct Fd(pub i32); extern C fn bad(fd: Fd) -> i32; fn main() -> i32 { return 0; }", "ABI scalars"],
        ]) {
            const trial = work.workspace("zeo-interop");
            const output = trial.emit(source);
            const error = output.stderr;
            assert.ok(output.status !== 0 && error.includes(expected), `expected '${expected}' for:
${source}
got:
${error}`);
        }
    },

    retains_callback_storage_until_close(work: Context) {
        const fixture = join(root, "tests/fixtures/retained_callback");
        for (const relative of [
            "package.toml",
            "src/app/main.zeo",
            "src/request/api.zeo",
            "src/native/queue.c",
        ]) {
            const path = work.path(relative);
            mkdirSync(dirname(path), { recursive: true });
            copyFileSync(join(fixture, relative), path);
        }
        const manifest = work.path("package.toml");
        const executable = work.path(`request${exeSuffix}`);
        success(
            work.zeo(["build", manifest, "-o", executable]),
        );
        exitCode(work.execute(executable, []), 0);

        for (const before_release of [
            "",
            "request.cancel(&mut active);",
            "_ = request.turn(&mut active);",
        ]) {
            const bad = `
use intrinsic;
use request;
fn main() -> i32 {
    var backing: [u8; 1] = [0];
    var alloc = intrinsic.mem.fixed(&mut backing);
    var buffer = intrinsic.mem.allocate_or_panic(&mut alloc, 1, 0);
    match request.start(intrinsic.mem.slice_mut(&mut buffer)) {
        Option.None => { intrinsic.mem.release(move buffer); }
        Option.Some(pending) => {
            var active = move pending;
            ${before_release}
            intrinsic.mem.release(move buffer);
            request.finish(move active);
        }
    }
    intrinsic.mem.end(move alloc);
    return 0;
}`;
            writeSource(work.path("src/app/main.zeo"), bad);
            const result = work.zeo(["check", manifest]);
            const error = result.stderr;
            assert.ok(result.status !== 0 && error.includes("borrow"), `${before_release}: ${error}`);
        }
    },
} satisfies Suite;
