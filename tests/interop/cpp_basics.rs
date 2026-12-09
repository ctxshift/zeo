use crate::common::{self, Workspace};
use crate::{InteropExt, success};
use std::process::Command;

#[test]
fn invalid_libclang_path_identifies_the_setting_and_recovery() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("math.hpp"),
        "namespace demo { int answer(int) noexcept; }\n",
    )
    .unwrap();
    for invalid in [
        work.0.join("missing-directory"),
        work.0.join("missing-library.dll"),
    ] {
        let result = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .env("LIBCLANG_PATH", &invalid)
            .output()
            .unwrap();
        assert!(!result.status.success());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(error.contains("E0205"), "{error}");
        assert!(error.contains(&invalid.display().to_string()), "{error}");
        assert!(error.contains("does not exist"), "{error}");
        assert!(error.contains("Unset it"), "{error}");
    }
    let plain = work.0.join("plain.zeo");
    common::write_source(&plain, "fn main() -> i32 { return 0; }").unwrap();
    success(
        &common::zeo_bin()
            .arg("check")
            .arg(&plain)
            .env("LIBCLANG_PATH", work.0.join("missing-directory"))
            .output()
            .unwrap(),
    );
}

#[test]
fn unresolved_c_symbol_points_to_the_zeo_declaration() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("input.zeo");
    common::write_source(
        &source,
        "extern C fn XXH32_typo() -> i32;\nfn main() -> i32 { unsafe { return XXH32_typo(); } }\n",
    )
    .unwrap();
    let zeo_cmd = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    success(&zeo_cmd);
    let output = work
        .0
        .join(format!("missing{}", std::env::consts::EXE_SUFFIX));
    let failed = work.build(&source, &output, "executable", &[]);
    assert!(!failed.status.success());
    let report = String::from_utf8_lossy(&failed.stderr);
    assert!(report.contains("input.zeo:1:"), "{report}");
    assert!(
        report.contains("unresolved C symbol 'XXH32_typo'"),
        "{report}"
    );
    assert!(report.contains("zeo check does not link"), "{report}");
    assert!(report.contains("ZEO_NATIVE_LINK_VERBOSE=1"), "{report}");
    assert!(
        report.len() < 5000,
        "link error was not concise: {} bytes",
        report.len()
    );

    let verbose = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&output)
        .args(["--kind", "executable"])
        .env("ZEO_NATIVE_LINK_VERBOSE", "1")
        .output()
        .unwrap();
    assert!(!verbose.status.success());
    let full = String::from_utf8_lossy(&verbose.stderr);
    assert!(full.contains("XXH32_typo"), "{full}");
    assert!(!full.contains("Set ZEO_NATIVE_LINK_VERBOSE=1"));
}

#[test]
fn infers_cpp_declarations_used_through_import_alias() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        "namespace demo { inline int answer(int value) noexcept { return value + 1; } struct Counter { int value; Counter(int initial) : value(initial) {} ~Counter() noexcept {} int read() const noexcept { return value; } }; struct Other { int read() const noexcept { return 99; } }; struct Unused { Unused(int); Unused(double); }; }\n",
    ).unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(&source, "cpp import api from \"api.hpp\";\nfn main() -> i32 { unsafe { match api.Counter(40) { Result.Ok(owner) => { defer api.destroy(move owner); match api.Other() { Result.Ok(other) => { defer api.destroy(move other); if api.read(&other) != 99 { return 2; } return api.answer(api.read(&owner)); } Result.Err(_) => { return 3; } } } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let executable = work
        .0
        .join(format!("cpp-inferred{}", std::env::consts::EXE_SUFFIX));
    let result = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(
            std::env::var_os("ZEO_REQUIRE_LIBCLANG").is_none(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert!(!result.status.success());
        return;
    }
    success(&result);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(41));
    common::write_source(&source, "cpp import api from \"api.hpp\";\nfn main() -> i32 { unsafe { match api.Counter_new(40) { Result.Ok(owner) => { defer api.Counter_release(move owner); return api.read(40); } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let invalid = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr)
            .contains("no imported C++ method 'read' for this receiver type"),
        "{}",
        String::from_utf8_lossy(&invalid.stderr)
    );
    common::write_source(&source, "cpp import api from \"api.hpp\";\nfn read(value: &api.Counter) -> i32 { return api.read(value); }\nfn main() -> i32 { return 0; }\n").unwrap();
    let invalid = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("foreign calls require an unsafe block"),
        "{}",
        String::from_utf8_lossy(&invalid.stderr)
    );
    common::write_source(work.0.join("api.hpp"), "namespace demo { inline int read(int value) noexcept { return value; } struct Counter { Counter() {} ~Counter() noexcept {} int read() const noexcept { return 40; } }; }\n").unwrap();
    common::write_source(&source, "cpp import api from \"api.hpp\";\nfn main() -> i32 { unsafe { match api.Counter_new() { Result.Ok(owner) => { defer api.Counter_release(move owner); return api.read(&owner); } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let invalid = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr).contains("a free function and a method match"),
        "{}",
        String::from_utf8_lossy(&invalid.stderr)
    );
}

#[test]
fn checks_selected_cpp_function_without_handwritten_signature() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("math.hpp"),
        "namespace demo { inline int answer(int value) noexcept { return value + 1; } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer(42); } }\n",
    )
    .unwrap();
    let check = || {
        common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap()
    };
    let result = check();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(!result.status.success());
        return;
    }
    success(&result);
    let executable = work
        .0
        .join(format!("cpp-import{}", std::env::consts::EXE_SUFFIX));
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(43));
    let plain = work.0.join("plain.zeo");
    common::write_source(&plain, "fn main() -> i32 { return 0; }").unwrap();
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&plain)
            .arg("-o")
            .arg(
                work.0
                    .join(format!("plain{}", std::env::consts::EXE_SUFFIX)),
            )
            .env("CXX", "missing-cxx-compiler")
            .output()
            .unwrap(),
    );
    common::write_source(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { return math.answer(42); }\n",
    )
    .unwrap();
    let error = check();
    assert!(!error.status.success());
    assert!(
        String::from_utf8_lossy(&error.stderr).contains("foreign calls require an unsafe block"),
        "{}",
        String::from_utf8_lossy(&error.stderr)
    );
    common::write_source(
        work.0.join("math.hpp"),
        "namespace demo { int answer(int value) noexcept; int answer(double value) noexcept; }\n",
    )
    .unwrap();
    let error = check();
    assert!(!error.status.success());
    assert!(
        String::from_utf8_lossy(&error.stderr).contains("overloads need explicit binding support"),
        "{}",
        String::from_utf8_lossy(&error.stderr)
    );
}

#[test]
fn imports_selected_cpp_constants() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("constants.hpp"),
        "namespace demo { enum class Mode : int { Ready = 40 }; constexpr int offset = 2; constexpr double fraction = 0.5; struct Config { static constexpr bool enabled = true; }; extern const int runtime_only; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import native from \"constants.hpp\" { demo::Mode::Ready as ready; demo::offset; demo::fraction; demo::Config::enabled; }\nfn main() -> i32 { if native.enabled && native.fraction == 0.5 { return native.ready + native.offset; } return 1; }\n",
    )
    .unwrap();
    let check = || {
        common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap()
    };
    let checked = check();
    if String::from_utf8_lossy(&checked.stderr).contains("requires libclang") {
        assert!(!checked.status.success());
        return;
    }
    success(&checked);
    let executable = work
        .0
        .join(format!("cpp-constants{}", std::env::consts::EXE_SUFFIX));
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    common::write_source(&source, "cpp import native from \"constants.hpp\" { demo::runtime_only; }\nfn main() -> i32 { return native.runtime_only; }\n").unwrap();
    let rejected = check();
    assert!(!rejected.status.success());
    let message = String::from_utf8_lossy(&rejected.stderr);
    assert!(
        message.contains("could not be evaluated")
            || message.contains("not a usable compile-time value"),
        "{message}"
    );
}

#[test]
fn imports_cpp_pointer_sized_typedefs() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("sizes.hpp"),
        r"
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
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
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
"#,
    )
    .unwrap();
    let check = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
        return;
    }
    success(&check);
    let executable = work
        .0
        .join(format!("cpp-sizes{}", std::env::consts::EXE_SUFFIX));
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));
}

#[test]
fn cpp_import_uses_canonical_scalars_for_unrelated_pointer_sized_typedef_names() {
    use zeo::cpp_import::{self, Declaration, ValueType};

    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.hpp");
    common::write_source(
        &header,
        r"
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
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    let check = |body: &str| {
        common::write_source(&source, format!(r#"
cpp import api from "api.hpp" {{ global_size; global_offset; demo::count; demo::offset; demo::nested::identity; custom::passthrough; }}
fn main() -> i32 {{ unsafe {{ {body} }} return 0; }}
"#)).unwrap();
        common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap()
    };
    let checked = check(
        "const n: u8 = 1; const x: i8 = -1; const a: u8 = api.global_size(n); const b: u8 = api.global_offset(n); const c: u8 = api.count(n); const d: i8 = api.offset(x);",
    );
    if String::from_utf8_lossy(&checked.stderr).contains("requires libclang") {
        return;
    }
    success(&checked);
    let declarations = cpp_import::inspect(
        &header,
        &["global_size".into()],
        &["--target=x86_64-unknown-linux-gnu".into()],
    )
    .unwrap();
    assert!(
        matches!(&declarations[..], [Declaration::Functions(functions)]
        if functions[0].parameters == [ValueType::Unsigned(8)] && functions[0].result == ValueType::Unsigned(8))
    );
    for name in ["count", "global_size"] {
        let rejected = check(&format!("const n: usize = 257; _ = api.{name}(n);"));
        let error = String::from_utf8_lossy(&rejected.stderr);
        assert!(
            !rejected.status.success() && error.contains("expected u8, found usize"),
            "{error}"
        );
    }
    for name in ["identity", "passthrough"] {
        let rejected = check(&format!("const n: usize = 257; _ = api.{name}(n);"));
        let error = String::from_utf8_lossy(&rejected.stderr);
        assert!(
            !rejected.status.success() && error.contains("found usize"),
            "{error}"
        );
    }
}

#[test]
fn imports_cpp_pointer_sized_using_declarations() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("sizes.hpp"),
        r"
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
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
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
"#,
    )
    .unwrap();
    let check = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
        return;
    }
    success(&check);
    let executable = work
        .0
        .join(format!("cpp-using{}", std::env::consts::EXE_SUFFIX));
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));
}

#[test]
fn cpp_import_uses_cpp_enclosing_scopes_for_using_directives() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.hpp");
    let source = work.0.join("main.zeo");
    for (declarations, function, ty) in [
        (
            r"
namespace fake { using size_t = unsigned long long; }
namespace outer {
    using std::size_t;
    namespace demo {
        using namespace fake;
        inline size_t f(size_t n) noexcept { return n; }
    }
}
",
            "outer::demo::f",
            "usize",
        ),
        (
            r"
namespace fake { using size_t = unsigned long long; }
namespace demo {
    namespace { using fake::size_t; }
    inline size_t f(size_t n) noexcept { return n; }
}
",
            "demo::f",
            "u64",
        ),
        (
            r"
namespace outer {
    namespace inner { using size_t = unsigned long long; }
    namespace demo {
        using namespace inner;
        inline size_t f(size_t n) noexcept { return n; }
    }
}
",
            "outer::demo::f",
            "u64",
        ),
        (
            r"
namespace demo {
    namespace { using std::size_t; }
    namespace { inline size_t g(size_t n) noexcept { return n; } }
    inline size_t f(size_t n) noexcept { return g(n); }
}
",
            "demo::f",
            "usize",
        ),
        (
            r"
namespace fake { using size_t = unsigned long long; }
namespace relay { using namespace fake; }
namespace outer {
    using std::size_t;
    namespace demo {
        using namespace relay;
        inline size_t f(size_t n) noexcept { return n; }
    }
}
",
            "outer::demo::f",
            "usize",
        ),
        (
            r"
namespace fake { using size_t = unsigned long long; }
namespace relay { using namespace fake; }
namespace demo { using namespace relay; using std::size_t; }
inline demo::size_t f(demo::size_t n) noexcept { return n; }
",
            "f",
            "usize",
        ),
    ] {
        common::write_source(
            &header,
            format!("#include <cstddef>\n#include <cstdint>\n{declarations}"),
        )
        .unwrap();
        common::write_source(
            &source,
            format!(
                r#"
cpp import api from "api.hpp" {{ {function}; }}
fn main() -> i32 {{
    unsafe {{
        const count: {ty} = 257;
        const result: {ty} = api.f(count);
        if result == count {{ return 0; }}
    }}
    return 1;
}}
"#
            ),
        )
        .unwrap();
        let check = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
            return;
        }
        success(&check);
    }

    common::write_source(
        &header,
        r"
#include <cstddef>
struct Base { using size_t = unsigned long long; };
struct Derived : Base {
    size_t f(size_t n) const noexcept { return n; }
};
",
    )
    .unwrap();
    common::write_source(
        &source,
        r#"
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
"#,
    )
    .unwrap();
    success(
        &common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap(),
    );
}

#[test]
fn cpp_qualified_typedef_lookup_prefers_direct_and_inline_declarations() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
cpp import api from "api.hpp" { f; }
fn main() -> i32 {
    unsafe {
        const n: usize = 257;
        const result: usize = api.f(n);
        if result == n { return 0; }
    }
    return 1;
}
"#,
    )
    .unwrap();
    for (standard, shadow) in [
        ("using std::size_t;", "namespace { using fake::size_t; }"),
        (
            "inline namespace { using std::size_t; }",
            "using namespace fake;",
        ),
    ] {
        for underlying in ["unsigned short", "unsigned long long"] {
            common::write_source(
                work.0.join("api.hpp"),
                format!(
                    r"
#include <cstddef>
#include <cstdint>
namespace fake {{ using size_t = {underlying}; }}
namespace demo {{
    {standard}
    {shadow}
}}
inline demo::size_t f(demo::size_t n) noexcept {{ return n; }}
static_assert(sizeof(f(0)) == sizeof(std::size_t));
"
                ),
            )
            .unwrap();
            let result = common::zeo_bin()
                .arg("check")
                .arg(&source)
                .output()
                .unwrap();
            if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
                return;
            }
            success(&result);
        }
    }
}

#[test]
fn cpp_typedef_lookup_respects_include_order() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("main.zeo");
    for (fragment, underlying, early, expected) in [
        ("using fake::size_t;", "unsigned short", false, "usize"),
        ("using fake::size_t;", "unsigned long long", false, "usize"),
        (
            "using namespace fake;",
            "unsigned long long",
            false,
            "usize",
        ),
        (
            "namespace { using fake::size_t; }",
            "unsigned long long",
            false,
            "usize",
        ),
        ("using fake::size_t;", "unsigned long long", true, "u64"),
    ] {
        let included = if early { "early.hpp" } else { "late.hpp" };
        let namespace_target = if fragment == "using namespace fake;" {
            format!(
                "namespace demo {{ namespace inner {{ namespace fake {{ using size_t = {underlying}; }} }} }}"
            )
        } else {
            String::new()
        };
        let fake = if namespace_target.is_empty() {
            format!("namespace fake {{ using size_t = {underlying}; }}")
        } else {
            String::new()
        };
        let reopened = fragment.starts_with("namespace {");
        let anonymous = if reopened { "namespace {}" } else { "" };
        let declarations =
            format!("{fake}\nnamespace demo {{ namespace inner {{ {fragment} }} }}\n");
        if reopened {
            common::write_source(work.0.join("late-fragment.hpp"), declarations).unwrap();
            common::write_source(work.0.join(included), "#include \"late-fragment.hpp\"\n")
                .unwrap();
        } else {
            common::write_source(work.0.join(included), declarations).unwrap();
        }
        let include = format!("#include \"{included}\"");
        let (before, after) = if early {
            (include.as_str(), "")
        } else {
            ("", include.as_str())
        };
        common::write_source(
            work.0.join("api.hpp"),
            format!(
                r"
#include <cstddef>
#include <cstdint>
{before}
{namespace_target}
namespace demo {{
    using std::size_t;
    namespace inner {{
        {anonymous}
        inline size_t f(size_t n) noexcept {{ return n; }}
    }}
}}
{after}
static_assert(sizeof(demo::inner::f(0)) == sizeof(std::size_t));
"
            ),
        )
        .unwrap();
        common::write_source(
            &source,
            format!(
                r#"
cpp import api from "api.hpp" {{ demo::inner::f; }}
fn main() -> i32 {{
    unsafe {{
        const n: {expected} = 257;
        const result: {expected} = api.f(n);
        if result == n {{ return 0; }}
    }}
    return 1;
}}
"#
            ),
        )
        .unwrap();
        let result = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
            return;
        }
        success(&result);
    }
}

#[test]
fn cpp_import_preserves_scalar_types_for_nonstandard_aliases() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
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
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    for (call, bits) in [
        ("namespaced", usize::BITS),
        ("renamed", usize::BITS),
        ("member", 32),
        ("through_using", usize::BITS),
    ] {
        common::write_source(
            &source,
            format!(
                r#"
cpp import api from "api.hpp" {{ demo::namespaced; demo::renamed; demo::member; reexports::through_using; }}
fn main() -> i32 {{
    unsafe {{
        const count: usize = 257;
        _ = api.{call}(count);
    }}
    return 0;
}}
"#
            ),
        )
        .unwrap();
        let result = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        if error.contains("requires libclang") {
            return;
        }
        assert!(
            !result.status.success() && error.contains(&format!("expected u{bits}, found usize")),
            "{error}"
        );
    }
}

#[test]
fn accesses_selected_public_cpp_fields_through_opaque_owner() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("box.hpp"),
        "namespace demo { class Box { public: int value; const int fixed; int items[2]; Box(int initial) : value(initial), fixed(2), items{0, 0} {} private: int secret; }; }\n",
    ).unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(&source,
        "cpp import native from \"box.hpp\" { demo::Box as Box; demo::Box::value; demo::Box::fixed; }\nfn main() -> i32 { unsafe { match native.Box_new(40) { Result.Ok(owner) => { var box = move owner; const next = native.Box_value(&box) + native.Box_fixed(&box); native.Box_set_value(&mut box, next); const value = native.Box_value(&box); native.Box_release(move box); return value; } Result.Err(_) => { return 1; } } } }\n"
    ).unwrap();
    let executable = work
        .0
        .join(format!("cpp-fields{}", std::env::consts::EXE_SUFFIX));
    let built = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&built.stderr).contains("requires libclang") {
        assert!(!built.status.success());
        return;
    }
    success(&built);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    common::write_source(&source, "cpp import native from \"box.hpp\" { demo::Box as Box; demo::Box::fixed; }\nfn main() -> i32 { unsafe { match native.Box_new(40) { Result.Ok(owner) => { var box = move owner; native.Box_set_fixed(&mut box, 2); native.Box_release(move box); return 0; } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let rejected = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Box_set_fixed"));
    for (member, expected) in [("secret", "not public"), ("items", "unsupported C++ type")] {
        common::write_source(&source, format!("cpp import native from \"box.hpp\" {{ demo::Box as Box; demo::Box::{member}; }}\nfn main() -> i32 {{ return 0; }}\n")).unwrap();
        let rejected = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        assert!(!rejected.status.success());
        assert!(
            String::from_utf8_lossy(&rejected.stderr).contains(expected),
            "{}",
            String::from_utf8_lossy(&rejected.stderr)
        );
    }
}

#[test]
fn imports_only_explicit_object_like_cpp_macro_constants() {
    let work = Workspace::new("zeo-interop");
    common::write_source(work.0.join("flags.hpp"), "#define DEMO_COUNT (40 + 2)\n#define DEMO_ENABLED true\n#define DEMO_LABEL \"ready\"\n#define DEMO_HALF 0.5f\n#define DEMO_NEG (-0.5f)\n#define DEMO_CALL(x) ((x) + 1)\n#define DEMO_CONTEXT __LINE__\n#define DEMO_NESTED DEMO_CONTEXT\n#define DEMO_NUL \"a\\0b\"\n").unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(&source, "use intrinsic; cpp import native from \"flags.hpp\" { macro DEMO_COUNT as count; macro DEMO_ENABLED as enabled; macro DEMO_LABEL as label; macro DEMO_HALF as half; macro DEMO_NEG as neg; }\nfn main() -> i32 { if intrinsic.text.len(native.label) != 5 || native.half != 0.5 || native.neg != -0.5 { return 1; } if native.enabled { return native.count; } return 2; }\n").unwrap();
    let executable = work
        .0
        .join(format!("cpp-macros{}", std::env::consts::EXE_SUFFIX));
    let built = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&built.stderr).contains("requires libclang") {
        assert!(!built.status.success());
        return;
    }
    success(&built);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    common::write_source(&source, "cpp import native from \"flags.hpp\" { macro DEMO_COUNT; }\nfn main() -> i32 { const label = native.DEMO_LABEL; _ = label; return 0; }\n").unwrap();
    let rejected = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("DEMO_LABEL"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    common::write_source(&source, "cpp import native from \"flags.hpp\" { macro DEMO_CALL; }\nfn main() -> i32 { return 0; }\n").unwrap();
    let rejected = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("function-like"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    common::write_source(&source, "cpp import native from \"flags.hpp\" { macro DEMO_NESTED; }\nfn main() -> i32 { return 0; }\n").unwrap();
    let rejected = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("expansion context"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
    common::write_source(&source, "cpp import native from \"flags.hpp\" { macro DEMO_NUL; }\nfn main() -> i32 { return 0; }\n").unwrap();
    let rejected = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(
        String::from_utf8_lossy(&rejected.stderr).contains("embedded NUL"),
        "{}",
        String::from_utf8_lossy(&rejected.stderr)
    );
}

#[test]
fn cpp_manifest_defines_rebuild_imports_and_native_sources() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    let manifest = work.0.join("package.toml");
    let write_manifest = |base| {
        common::write_source(&manifest, format!("manifest-version = 1\n[package]\nname = 'cpp-defines'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\nsources = ['src/native/flags.cpp']\ndefines = {{ DEMO_BASE = '{base}' }}\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n")).unwrap();
    };
    write_manifest(40);
    common::write_source(
        work.0.join("src/native/flags.hpp"),
        "#define DEMO_COUNT (DEMO_BASE + 2)\nnamespace demo { int count() noexcept; }\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("src/native/flags.cpp"),
        "#include \"flags.hpp\"\nint demo::count() noexcept { return DEMO_COUNT; }\n",
    )
    .unwrap();
    common::write_source(work.0.join("src/app/main.zeo"), "cpp import native from \"flags.hpp\" { macro DEMO_COUNT; demo::count; }\nfn main() -> i32 { unsafe { if native.DEMO_COUNT != native.count() { return 1; } return native.count(); } }\n").unwrap();
    let executable = work
        .0
        .join(format!("cpp-defines{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("--target")
            .arg("app")
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap()
    };
    let first = build();
    if String::from_utf8_lossy(&first.stderr).contains("requires libclang") {
        assert!(!first.status.success());
        return;
    }
    success(&first);
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    write_manifest(41);
    success(&build());
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(43));
}

#[test]
fn builds_package_owned_cpp_source_without_a_wrapper() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    common::write_source(
        work.0.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'cpp-app'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\nsources = ['src/native/math.cpp']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("src/native/math.hpp"),
        "namespace demo { int answer(int) noexcept; }\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("src/native/math.cpp"),
        "#include \"math.hpp\"\nint demo::answer(int value) noexcept { return value + 1; }\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer(42); } }\n",
    )
    .unwrap();
    let manifest = work.0.join("package.toml");
    let executable = work
        .0
        .join(format!("cpp-package{}", std::env::consts::EXE_SUFFIX));
    let output = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .args(["--target", "app"])
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&output.stderr).contains("requires libclang") {
        assert!(!output.status.success());
        return;
    }
    success(&output);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(43));
}
