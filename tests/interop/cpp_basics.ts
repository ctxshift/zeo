import assert from "node:assert/strict";
import { mkdirSync } from "node:fs";
import { exeSuffix, exitCode, success, writeSource, type Context, type Suite } from "./support.ts";

export const cpp_basics = {
    invalid_libclang_path_identifies_the_setting_and_recovery(work: Context) {
        const source = work.path("main.zeo");
        writeSource(
            source,
            `cpp import math from "math.hpp" { demo::answer; }
fn main() -> i32 { return 0; }
`,
        );
        writeSource(
            work.path("math.hpp"),
            `namespace demo { int answer(int) noexcept; }
`,
        );
        for (const invalid of [
            work.path("missing-directory"),
            work.path("missing-library.dll"),
        ]) {
            const result = work.zeo(["check", source], { env: { "LIBCLANG_PATH": invalid } });
            assert.ok(result.status !== 0);
            const error = result.stderr;
            assert.ok(error.includes("E0205"), error);
            assert.ok(error.includes(invalid), error);
            assert.ok(error.includes("does not exist"), error);
            assert.ok(error.includes("Unset it"), error);
        }
        const plain = work.path("plain.zeo");
        writeSource(plain, "fn main() -> i32 { return 0; }");
        success(
            work.zeo(["check", plain], { env: { "LIBCLANG_PATH": work.path("missing-directory") } }),
        );
    },

    unresolved_c_symbol_points_to_the_zeo_declaration(work: Context) {
        const source = work.path("input.zeo");
        writeSource(
            source,
            `extern C fn XXH32_typo() -> i32;
fn main() -> i32 { unsafe { return XXH32_typo(); } }
`,
        );
        const zeo_cmd = work.zeo(["check", source]);
        success(zeo_cmd);
        const output = work.path(`missing${exeSuffix}`);
        const failed = work.build(source, output, "executable", []);
        assert.ok(failed.status !== 0);
        const report = failed.stderr;
        assert.ok(report.includes("input.zeo:1:"), report);
        assert.ok(report.includes("unresolved C symbol 'XXH32_typo'"), report);
        assert.ok(report.includes("zeo check does not link"), report);
        assert.ok(report.includes("ZEO_NATIVE_LINK_VERBOSE=1"), report);
        assert.ok(report.length < 5000, `link error was not concise: ${report.length} bytes`);

        const verbose = work.zeo(["build", source, "-o", output, "--kind", "executable"], { env: { "ZEO_NATIVE_LINK_VERBOSE": "1" } });
        assert.ok(verbose.status !== 0);
        const full = verbose.stderr;
        assert.ok(full.includes("XXH32_typo"), full);
        assert.ok(!full.includes("Set ZEO_NATIVE_LINK_VERBOSE=1"));
    },

    infers_cpp_declarations_used_through_import_alias(work: Context) {
        writeSource(
            work.path("api.hpp"),
            `namespace demo { inline int answer(int value) noexcept { return value + 1; } struct Counter { int value; Counter(int initial) : value(initial) {} ~Counter() noexcept {} int read() const noexcept { return value; } }; struct Other { int read() const noexcept { return 99; } }; struct Unused { Unused(int); Unused(double); }; }
`,
        );
        const source = work.path("main.zeo");
        writeSource(source, `cpp import api from "api.hpp";
fn main() -> i32 { unsafe { match api.Counter(40) { Result.Ok(owner) => { defer api.destroy(move owner); match api.Other() { Result.Ok(other) => { defer api.destroy(move other); if api.read(&other) != 99 { return 2; } return api.answer(api.read(&owner)); } Result.Err(_) => { return 3; } } } Result.Err(_) => { return 1; } } } }
`);
        const executable = work.path(`cpp-inferred${exeSuffix}`);
        const result = work.zeo(["build", source, "-o", executable]);
        success(result);
        exitCode(work.execute(executable, []), 41);
        writeSource(source, `cpp import api from "api.hpp";
fn main() -> i32 { unsafe { match api.Counter_new(40) { Result.Ok(owner) => { defer api.Counter_release(move owner); return api.read(40); } Result.Err(_) => { return 1; } } } }
`);
        let invalid = work.zeo(["check", source]);
        assert.ok(invalid.status !== 0);
        assert.ok(invalid.stderr.includes("no imported C++ method 'read' for this receiver type"), invalid.stderr);
        writeSource(source, `cpp import api from "api.hpp";
fn read(value: &api.Counter) -> i32 { return api.read(value); }
fn main() -> i32 { return 0; }
`);
        invalid = work.zeo(["check", source]);
        assert.ok(invalid.status !== 0);
        assert.ok(invalid.stderr.includes("foreign calls require an unsafe block"), invalid.stderr);
        writeSource(work.path("api.hpp"), `namespace demo { inline int read(int value) noexcept { return value; } struct Counter { Counter() {} ~Counter() noexcept {} int read() const noexcept { return 40; } }; }
`);
        writeSource(source, `cpp import api from "api.hpp";
fn main() -> i32 { unsafe { match api.Counter_new() { Result.Ok(owner) => { defer api.Counter_release(move owner); return api.read(&owner); } Result.Err(_) => { return 1; } } } }
`);
        invalid = work.zeo(["check", source]);
        assert.ok(invalid.status !== 0);
        assert.ok(invalid.stderr.includes("a free function and a method match"), invalid.stderr);
    },

    checks_selected_cpp_function_without_handwritten_signature(work: Context) {
        writeSource(
            work.path("math.hpp"),
            `namespace demo { inline int answer(int value) noexcept { return value + 1; } }
`,
        );
        const source = work.path("main.zeo");
        writeSource(
            source,
            `cpp import math from "math.hpp" { demo::answer; }
fn main() -> i32 { unsafe { return math.answer(42); } }
`,
        );
        const check = () => work.zeo(["check", source]);
        const result = check();
        success(result);
        const executable = work.path(`cpp-import${exeSuffix}`);
        success(
            work.zeo(["build", source, "-o", executable]),
        );
        exitCode(work.execute(executable, []), 43);
        const plain = work.path("plain.zeo");
        writeSource(plain, "fn main() -> i32 { return 0; }");
        success(
            work.zeo(["build", plain, "-o", work.path(`plain${exeSuffix}`)], { env: { "CXX": "missing-cxx-compiler" } }),
        );
        writeSource(
            source,
            `cpp import math from "math.hpp" { demo::answer; }
fn main() -> i32 { return math.answer(42); }
`,
        );
        let error = check();
        assert.ok(error.status !== 0);
        assert.ok(error.stderr.includes("foreign calls require an unsafe block"), error.stderr);
        writeSource(
            work.path("math.hpp"),
            `namespace demo { int answer(int value) noexcept; int answer(double value) noexcept; }
`,
        );
        error = check();
        assert.ok(error.status !== 0);
        assert.ok(error.stderr.includes("overloads need explicit binding support"), error.stderr);
    },

    imports_selected_cpp_constants(work: Context) {
        writeSource(
            work.path("constants.hpp"),
            `namespace demo { enum class Mode : int { Ready = 40 }; constexpr int offset = 2; constexpr double fraction = 0.5; struct Config { static constexpr bool enabled = true; }; extern const int runtime_only; }
`,
        );
        const source = work.path("main.zeo");
        writeSource(
            source,
            `cpp import native from "constants.hpp" { demo::Mode::Ready as ready; demo::offset; demo::fraction; demo::Config::enabled; }
fn main() -> i32 { if native.enabled && native.fraction == 0.5 { return native.ready + native.offset; } return 1; }
`,
        );
        const check = () => work.zeo(["check", source]);
        const checked = check();
        success(checked);
        const executable = work.path(`cpp-constants${exeSuffix}`);
        success(
            work.zeo(["build", source, "-o", executable]),
        );
        exitCode(work.execute(executable, []), 42);
        writeSource(source, `cpp import native from "constants.hpp" { demo::runtime_only; }
fn main() -> i32 { return native.runtime_only; }
`);
        const rejected = check();
        assert.ok(rejected.status !== 0);
        const message = rejected.stderr;
        assert.ok(message.includes("could not be evaluated") || message.includes("not a usable compile-time value"), message);
    },

    imports_cpp_pointer_sized_typedefs(work: Context) {
        writeSource(
            work.path("sizes.hpp"),
            `
#include <stddef.h>
#include <cstddef>
namespace st = std;
namespace sizes = st;
namespace demo {
    inline ::std::size_t qualified_size(const ::std::size_t n) noexcept { return n; }
    inline ::std::ptrdiff_t qualified_offset(const ::std::ptrdiff_t n) noexcept { return n; }
    inline st::size_t alias_size(const st::size_t n) noexcept { return n; }
    inline sizes::ptrdiff_t alias_offset(const st::ptrdiff_t n) noexcept { return n; }
    inline ::size_t global_size(const ::size_t n) noexcept { return n; }
    inline ::ptrdiff_t global_offset(const ::ptrdiff_t n) noexcept { return n; }
    constexpr std::size_t capacity = 7;
    constexpr ptrdiff_t adjustment = -3;
    struct Sizes { std::size_t length; ptrdiff_t offset; };
    inline Sizes round_trip(Sizes value) noexcept { return value; }
    inline std::size_t pick(const size_t count) noexcept { return count + 1; }
    inline std::ptrdiff_t pick(const std::ptrdiff_t offset) noexcept { return offset - 1; }
    struct Reader {
        size_t read(const ptrdiff_t offset) const noexcept { return static_cast<size_t>(-offset); }
    };
}
`,
        );
        const source = work.path("main.zeo");
        writeSource(
            source,
            `
cpp import api from "sizes.hpp" {
    demo::capacity;
    demo::qualified_size;
    demo::qualified_offset;
    demo::alias_size;
    demo::alias_offset;
    demo::global_size;
    demo::global_offset;
    demo::adjustment;
    value demo::Sizes;
    demo::round_trip;
    demo::pick(size_t) as size_pick;
    demo::pick(std::ptrdiff_t) as offset_pick;
    demo::Reader { new(); read(ptrdiff_t) const; }
}
const capacity: usize = api.capacity;
const adjustment: isize = api.adjustment;
fn verify() -> Result<bool, api.CppError> {
    unsafe {
        const reader = try api.Reader_new();
        defer api.destroy(move reader);
        const sizes = api.round_trip(api.Sizes { length: capacity, offset: adjustment });
        const length: usize = api.size_pick(sizes.length);
        const offset: isize = api.offset_pick(sizes.offset);
        const read: usize = api.Reader_read(&reader, offset);
        const qualified_size: usize = api.qualified_size(length);
        const qualified_offset: isize = api.qualified_offset(offset);
        const alias_size: usize = api.alias_size(length);
        const alias_offset: isize = api.alias_offset(offset);
        const global_size: usize = api.global_size(length);
        const global_offset: isize = api.global_offset(offset);
        return Result.Ok(length == 8 && offset == -4 && read == 4 &&
            qualified_size == length && qualified_offset == offset &&
            alias_size == length && alias_offset == offset &&
            global_size == length && global_offset == offset);
    }
}
fn main() -> i32 {
    match verify() {
        Result.Ok(ok) => { if ok { return 0; } }
        Result.Err(_) => {}
    }
    return 1;
}
`,
        );
        const check = work.zeo(["check", source]);
        success(check);
        const executable = work.path(`cpp-sizes${exeSuffix}`);
        success(
            work.zeo(["build", source, "-o", executable]),
        );
        exitCode(work.execute(executable, []), 0);
    },

    cpp_import_uses_canonical_scalars_for_unrelated_pointer_sized_typedef_names(work: Context) {

        const header = work.path("api.hpp");
        writeSource(
            header,
            `
#ifndef _MSC_VER
using size_t = unsigned char;
inline size_t global_size(size_t n) noexcept { return n; }
#else
namespace std { using size_t = unsigned char; }
inline std::size_t global_size(std::size_t n) noexcept { return n; }
#endif
using ptrdiff_t = unsigned char;
inline ptrdiff_t global_offset(ptrdiff_t n) noexcept { return n; }
namespace demo {
    using size_t = unsigned char;
    using ptrdiff_t = signed char;
    inline size_t count(size_t n) noexcept { return n; }
    inline ptrdiff_t offset(ptrdiff_t n) noexcept { return n; }
    namespace nested {
        using size_t = decltype(sizeof(0));
        inline size_t identity(size_t n) noexcept { return n; }
    }
}
inline namespace custom {
    using size_t = decltype(sizeof(0));
    inline size_t passthrough(size_t n) noexcept { return n; }
}
`,
        );
        const source = work.path("main.zeo");
        const check = (body: string) => {
            writeSource(source, `
cpp import api from "api.hpp" { global_size; global_offset; demo::count; demo::offset; demo::nested::identity; custom::passthrough; }
fn main() -> i32 { unsafe { ${body} } return 0; }
`);
            return work.zeo(["check", source]);
        };
        const checked = check(
            "const n: u8 = 1; const x: i8 = -1; const a: u8 = api.global_size(n); const b: u8 = api.global_offset(n); const c: u8 = api.count(n); const d: i8 = api.offset(x);",
        );
        success(checked);
        success(check("const input: u8 = 42; const result: u8 = api.global_size(input); _ = result;"));
        const wrongWidth = check("const input: u16 = 256; _ = api.global_size(input);");
        assert.ok(wrongWidth.status !== 0 && wrongWidth.stderr.includes("expected u8, found u16"), wrongWidth.stderr);
        for (const name of ["count", "global_size"]) {
            const rejected = check(`const n: usize = 257; _ = api.${name}(n);`);
            const error = rejected.stderr;
            assert.ok(rejected.status !== 0 && error.includes("expected u8, found usize"), error);
        }
        for (const name of ["identity", "passthrough"]) {
            const rejected = check(`const n: usize = 257; _ = api.${name}(n);`);
            const error = rejected.stderr;
            assert.ok(rejected.status !== 0 && error.includes("found usize"), error);
        }
    },

    imports_cpp_pointer_sized_using_declarations(work: Context) {
        writeSource(
            work.path("sizes.hpp"),
            `
#include <stddef.h>
#include <cstddef>
namespace demo {
    using std::size_t;
    using std::ptrdiff_t;
    inline size_t from_std(const size_t n) noexcept { return n; }
    inline ptrdiff_t offset_from_std(const ptrdiff_t n) noexcept { return n; }
    namespace inner {
        using size_t = unsigned char;
        inline size_t shadowed(size_t n) noexcept { return n; }
    }
}
namespace demo {
    inline size_t reopened(size_t n) noexcept { return n; }
}
namespace global {
    using ::size_t;
    using ::ptrdiff_t;
    inline size_t from_global(size_t n) noexcept { return n; }
    inline ptrdiff_t offset_from_global(ptrdiff_t n) noexcept { return n; }
}
namespace chained {
    using demo::size_t;
    inline size_t from_chain(size_t n) noexcept { return n; }
}
namespace directive {
    using namespace std;
    inline size_t from_directive(size_t n) noexcept { return n; }
}
namespace alias = demo;
inline demo::size_t qualified(::alias::size_t n) noexcept { return n; }
`,
        );
        const source = work.path("main.zeo");
        writeSource(
            source,
            `
cpp import api from "sizes.hpp" {
    demo::from_std; demo::offset_from_std; demo::inner::shadowed; demo::reopened;
    global::from_global; global::offset_from_global; chained::from_chain;
    directive::from_directive; qualified;
}
fn main() -> i32 {
    unsafe {
        const count: usize = 257;
        const offset: isize = -3;
        const byte: u8 = 42;
        if api.from_std(count) == count && api.offset_from_std(offset) == offset &&
            api.from_global(count) == count && api.offset_from_global(offset) == offset &&
            api.qualified(count) == count && api.reopened(count) == count &&
            api.from_chain(count) == count && api.from_directive(count) == count &&
            api.shadowed(byte) == byte {
            return 0;
        }
    }
    return 1;
}
`,
        );
        const check = work.zeo(["check", source]);
        success(check);
        const executable = work.path(`cpp-using${exeSuffix}`);
        success(
            work.zeo(["build", source, "-o", executable]),
        );
        exitCode(work.execute(executable, []), 0);
    },

    cpp_import_uses_cpp_enclosing_scopes_for_using_directives(work: Context) {
        const header = work.path("api.hpp");
        const source = work.path("main.zeo");
        for (const [declarations, symbol, ty] of [
            [`
namespace fake { using size_t = unsigned long long; }
namespace outer {
    using std::size_t;
    namespace demo {
        using namespace fake;
        inline size_t f(size_t n) noexcept { return n; }
    }
}
`, "outer::demo::f", "usize"],
            [`
namespace fake { using size_t = unsigned long long; }
namespace demo {
    namespace { using fake::size_t; }
    inline size_t f(size_t n) noexcept { return n; }
}
`, "demo::f", "u64"],
            [`
namespace outer {
    namespace inner { using size_t = unsigned long long; }
    namespace demo {
        using namespace inner;
        inline size_t f(size_t n) noexcept { return n; }
    }
}
`, "outer::demo::f", "u64"],
            [`
namespace demo {
    namespace { using std::size_t; }
    namespace { inline size_t g(size_t n) noexcept { return n; } }
    inline size_t f(size_t n) noexcept { return g(n); }
}
`, "demo::f", "usize"],
            [`
namespace fake { using size_t = unsigned long long; }
namespace relay { using namespace fake; }
namespace outer {
    using std::size_t;
    namespace demo {
        using namespace relay;
        inline size_t f(size_t n) noexcept { return n; }
    }
}
`, "outer::demo::f", "usize"],
            [`
namespace fake { using size_t = unsigned long long; }
namespace relay { using namespace fake; }
namespace demo { using namespace relay; using std::size_t; }
inline demo::size_t f(demo::size_t n) noexcept { return n; }
`, "f", "usize"],
        ]) {
            writeSource(
                header,
                `#include <cstddef>
#include <cstdint>
${declarations}`,
            );
            writeSource(
                source,
                `
cpp import api from "api.hpp" { ${symbol}; }
fn main() -> i32 {
    unsafe {
        const count: ${ty} = 257;
        const result: ${ty} = api.f(count);
        if result == count { return 0; }
    }
    return 1;
}
`,
            );
            const check = work.zeo(["check", source]);
            success(check);
        }

        writeSource(
            header,
            `
#include <cstddef>
struct Base { using size_t = unsigned long long; };
struct Derived : Base {
    size_t f(size_t n) const noexcept { return n; }
};
`,
        );
        writeSource(
            source,
            `
cpp import api from "api.hpp" { Derived { new(); f; } }
fn verify() -> Result<u64, api.CppError> {
    unsafe {
        const derived = try api.Derived_new();
        defer api.destroy(move derived);
        const n: u64 = 257;
        return Result.Ok(api.Derived_f(&derived, n));
    }
}
fn main() -> i32 {
    match verify() {
        Result.Ok(value) => { if value == 257 { return 0; } }
        Result.Err(_) => {}
    }
    return 1;
}
`,
        );
        success(work.zeo(["check", source]));
    },

    cpp_qualified_typedef_lookup_prefers_direct_and_inline_declarations(work: Context) {
        const source = work.path("main.zeo");
        writeSource(
            source,
            `
cpp import api from "api.hpp" { f; }
fn main() -> i32 {
    unsafe {
        const n: usize = 257;
        const result: usize = api.f(n);
        if result == n { return 0; }
    }
    return 1;
}
`,
        );
        for (const [standard, shadow] of [
            ["using std::size_t;", "namespace { using fake::size_t; }"],
            ["inline namespace { using std::size_t; }", "using namespace fake;"],
        ]) {
            for (const underlying of ["unsigned short", "unsigned long long"]) {
                writeSource(
                    work.path("api.hpp"),
                    `
#include <cstddef>
#include <cstdint>
namespace fake { using size_t = ${underlying}; }
namespace demo {
    ${standard}
    ${shadow}
}
inline demo::size_t f(demo::size_t n) noexcept { return n; }
static_assert(sizeof(f(0)) == sizeof(std::size_t));
`,
                );
                const result = work.zeo(["check", source]);
                success(result);
            }
        }
    },

    cpp_typedef_lookup_respects_include_order(work: Context) {
        const source = work.path("main.zeo");
        for (const [fragment, underlying, early, expected] of [
            ["using fake::size_t;", "unsigned short", false, "usize"],
            ["using fake::size_t;", "unsigned long long", false, "usize"],
            ["using namespace fake;", "unsigned long long", false, "usize"],
            ["namespace { using fake::size_t; }", "unsigned long long", false, "usize"],
            ["using fake::size_t;", "unsigned long long", true, "u64"],
        ] as const) {
            const included = (early ? "early.hpp" : "late.hpp");
            const namespace_target = (fragment === "using namespace fake;" ? `namespace demo { namespace inner { namespace fake { using size_t = ${underlying}; } } }` : "");
            const fake = (namespace_target.length === 0 ? `namespace fake { using size_t = ${underlying}; }` : "");
            const reopened = fragment.startsWith("namespace {");
            const anonymous = (reopened ? "namespace {}" : "");
            const declarations = `${fake}
namespace demo { namespace inner { ${fragment} } }
`;
            if (reopened) {
                writeSource(work.path("late-fragment.hpp"), declarations);
                writeSource(work.path(included), `#include "late-fragment.hpp"
`);
            } else {
                writeSource(work.path(included), declarations);
            }
            const include = `#include "${included}"`;
            const [before, after] = (early ? [include, ""] : ["", include]);
            writeSource(
                work.path("api.hpp"),
                `
#include <cstddef>
#include <cstdint>
${before}
${namespace_target}
namespace demo {
    using std::size_t;
    namespace inner {
        ${anonymous}
        inline size_t f(size_t n) noexcept { return n; }
    }
}
${after}
static_assert(sizeof(demo::inner::f(0)) == sizeof(std::size_t));
`,
            );
            writeSource(
                source,
                `
cpp import api from "api.hpp" { demo::inner::f; }
fn main() -> i32 {
    unsafe {
        const n: ${expected} = 257;
        const result: ${expected} = api.f(n);
        if result == n { return 0; }
    }
    return 1;
}
`,
            );
            const result = work.zeo(["check", source]);
            success(result);
        }
    },

    cpp_import_preserves_scalar_types_for_nonstandard_aliases(work: Context) {
        writeSource(
            work.path("api.hpp"),
            `
#include <cstddef>
using my_size = std::size_t;
namespace demo {
    using size_t = std::size_t;
    inline size_t namespaced(size_t n) noexcept { return n; }
    inline my_size renamed(my_size n) noexcept { return n; }
    struct S { using size_t = unsigned int; };
    inline S::size_t member(S::size_t n) noexcept { return n; }
}
namespace reexports {
    using demo::size_t;
    inline size_t through_using(size_t n) noexcept { return n; }
}
`,
        );
        const source = work.path("main.zeo");
        for (const [call, bits] of [
            ["namespaced", 64],
            ["renamed", 64],
            ["member", 32],
            ["through_using", 64],
        ]) {
            writeSource(
                source,
                `
cpp import api from "api.hpp" { demo::namespaced; demo::renamed; demo::member; reexports::through_using; }
fn main() -> i32 {
    unsafe {
        const count: usize = 257;
        _ = api.${call}(count);
    }
    return 0;
}
`,
            );
            const result = work.zeo(["check", source]);
            const error = result.stderr;
            assert.ok(result.status !== 0 && error.includes(`expected u${bits}, found usize`), error);
        }
    },

    accesses_selected_public_cpp_fields_through_opaque_owner(work: Context) {
        writeSource(
            work.path("box.hpp"),
            `namespace demo { class Box { public: int value; const int fixed; int items[2]; Box(int initial) : value(initial), fixed(2), items{0, 0} {} private: int secret; }; }
`,
        );
        const source = work.path("main.zeo");
        writeSource(source, `cpp import native from "box.hpp" { demo::Box as Box; demo::Box::value; demo::Box::fixed; }
fn main() -> i32 { unsafe { match native.Box_new(40) { Result.Ok(owner) => { var box = move owner; const next = native.Box_value(&box) + native.Box_fixed(&box); native.Box_set_value(&mut box, next); const value = native.Box_value(&box); native.Box_release(move box); return value; } Result.Err(_) => { return 1; } } } }
`);
        const executable = work.path(`cpp-fields${exeSuffix}`);
        const built = work.zeo(["build", source, "-o", executable]);
        success(built);
        exitCode(work.execute(executable, []), 42);
        writeSource(source, `cpp import native from "box.hpp" { demo::Box as Box; demo::Box::fixed; }
fn main() -> i32 { unsafe { match native.Box_new(40) { Result.Ok(owner) => { var box = move owner; native.Box_set_fixed(&mut box, 2); native.Box_release(move box); return 0; } Result.Err(_) => { return 1; } } } }
`);
        const rejected = work.zeo(["check", source]);
        assert.ok(rejected.status !== 0);
        assert.ok(rejected.stderr.includes("Box_set_fixed"));
        for (const [member, expected] of [["secret", "not public"], ["items", "unsupported C++ type"]]) {
            writeSource(source, `cpp import native from "box.hpp" { demo::Box as Box; demo::Box::${member}; }
fn main() -> i32 { return 0; }
`);
            const rejected = work.zeo(["check", source]);
            assert.ok(rejected.status !== 0);
            assert.ok(rejected.stderr.includes(expected), rejected.stderr);
        }
    },

    imports_only_explicit_object_like_cpp_macro_constants(work: Context) {
        writeSource(work.path("flags.hpp"), `#define DEMO_COUNT (40 + 2)
#define DEMO_ENABLED true
#define DEMO_LABEL "ready"
#define DEMO_HALF 0.5f
#define DEMO_NEG (-0.5f)
#define DEMO_CALL(x) ((x) + 1)
#define DEMO_CONTEXT __LINE__
#define DEMO_NESTED DEMO_CONTEXT
#define DEMO_NUL "a\\u0000b"
`);
        const source = work.path("main.zeo");
        writeSource(source, `use intrinsic; cpp import native from "flags.hpp" { macro DEMO_COUNT as count; macro DEMO_ENABLED as enabled; macro DEMO_LABEL as label; macro DEMO_HALF as half; macro DEMO_NEG as neg; }
fn main() -> i32 { if intrinsic.text.len(native.label) != 5 || native.half != 0.5 || native.neg != -0.5 { return 1; } if native.enabled { return native.count; } return 2; }
`);
        const executable = work.path(`cpp-macros${exeSuffix}`);
        const built = work.zeo(["build", source, "-o", executable]);
        success(built);
        exitCode(work.execute(executable, []), 42);
        writeSource(source, `cpp import native from "flags.hpp" { macro DEMO_COUNT; }
fn main() -> i32 { const label = native.DEMO_LABEL; _ = label; return 0; }
`);
        let rejected = work.zeo(["check", source]);
        assert.ok(rejected.status !== 0);
        assert.ok(rejected.stderr.includes("DEMO_LABEL"), rejected.stderr);
        writeSource(source, `cpp import native from "flags.hpp" { macro DEMO_CALL; }
fn main() -> i32 { return 0; }
`);
        rejected = work.zeo(["check", source]);
        assert.ok(rejected.status !== 0);
        assert.ok(rejected.stderr.includes("function-like"), rejected.stderr);
        writeSource(source, `cpp import native from "flags.hpp" { macro DEMO_NESTED; }
fn main() -> i32 { return 0; }
`);
        rejected = work.zeo(["check", source]);
        assert.ok(rejected.status !== 0);
        assert.ok(rejected.stderr.includes("expansion context"), rejected.stderr);
        writeSource(source, `cpp import native from "flags.hpp" { macro DEMO_NUL; }
fn main() -> i32 { return 0; }
`);
        rejected = work.zeo(["check", source]);
        assert.ok(rejected.status !== 0);
        assert.ok(rejected.stderr.includes("embedded NUL"), rejected.stderr);
    },

    cpp_manifest_defines_rebuild_imports_and_native_sources(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        mkdirSync(work.path("src/native"), { recursive: true });
        const manifest = work.path("package.toml");
        const write_manifest = (base: number) => {
            writeSource(manifest, `manifest-version = 1
[package]
name = 'cpp-defines'
version = '0.1.0'
source-root = 'src'
[cpp]
include-dirs = ['src/native']
sources = ['src/native/flags.cpp']
defines = { DEMO_BASE = '${base}' }
[targets.app]
kind = 'executable'
root-module = 'app'
`);
        };
        write_manifest(40);
        writeSource(
            work.path("src/native/flags.hpp"),
            `#define DEMO_COUNT (DEMO_BASE + 2)
namespace demo { int count() noexcept; }
`,
        );
        writeSource(
            work.path("src/native/flags.cpp"),
            `#include "flags.hpp"
int demo::count() noexcept { return DEMO_COUNT; }
`,
        );
        writeSource(work.path("src/app/main.zeo"), `cpp import native from "flags.hpp" { macro DEMO_COUNT; demo::count; }
fn main() -> i32 { unsafe { if native.DEMO_COUNT != native.count() { return 1; } return native.count(); } }
`);
        const executable = work.path(`cpp-defines${exeSuffix}`);
        const build = () => {
            return work.zeo(["build", manifest, "--target", "app", "-o", executable]);
        };
        const first = build();
        success(first);
        exitCode(work.execute(executable, []), 42);
        write_manifest(41);
        success(build());
        exitCode(work.execute(executable, []), 43);
    },

    builds_package_owned_cpp_source_without_a_wrapper(work: Context) {
        mkdirSync(work.path("src/app"), { recursive: true });
        mkdirSync(work.path("src/native"), { recursive: true });
        writeSource(
            work.path("package.toml"),
            `manifest-version = 1
[package]
name = 'cpp-app'
version = '0.1.0'
source-root = 'src'
[cpp]
include-dirs = ['src/native']
sources = ['src/native/math.cpp']
[targets.app]
kind = 'executable'
root-module = 'app'
`,
        );
        writeSource(
            work.path("src/native/math.hpp"),
            `namespace demo { int answer(int) noexcept; }
`,
        );
        writeSource(
            work.path("src/native/math.cpp"),
            `#include "math.hpp"
int demo::answer(int value) noexcept { return value + 1; }
`,
        );
        writeSource(
            work.path("src/app/main.zeo"),
            `cpp import math from "math.hpp" { demo::answer; }
fn main() -> i32 { unsafe { return math.answer(42); } }
`,
        );
        const manifest = work.path("package.toml");
        const executable = work.path(`cpp-package${exeSuffix}`);
        const output = work.zeo(["build", manifest, "--target", "app", "-o", executable]);
        success(output);
        exitCode(work.execute(executable, []), 43);
    },
} satisfies Suite;
