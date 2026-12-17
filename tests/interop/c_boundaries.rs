use crate::common::{self, Workspace};
use crate::{InteropExt, success};
use std::fmt::Write as _;
use std::process::Command;

#[test]
fn typed_pointer_macros_and_callback_null_round_trip_through_c() {
    let work = Workspace::new("zeo-pointer-sentinels");
    let header = work.0.join("sentinels.h");
    let native = work.0.join("sentinels.c");
    common::write_source(
        &header,
        r"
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
",
    )
    .unwrap();
    common::write_source(
        &native,
        "#include \"sentinels.h\"\nint verify(destructor a, destructor b, destructor c, void *d, void *e) { return a == EMPTY && b == TRANSIENT && c == SPECIAL && d == OBJECT_NULL && e == OBJECT_SPECIAL ? 42 : 1; }\n",
    ).unwrap();
    let source = r#"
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
"#;
    let emitted = work.emit(source);
    if String::from_utf8_lossy(&emitted.stderr).contains("requires libclang") {
        assert!(
            std::env::var_os("ZEO_REQUIRE_LIBCLANG").is_none(),
            "{}",
            String::from_utf8_lossy(&emitted.stderr)
        );
        assert!(!emitted.status.success());
        return;
    }
    success(&emitted);
    let mut generated = std::fs::read_dir(work.0.join("output.c"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "c"))
        .collect::<Vec<_>>();
    assert!(generated.iter().any(|path| {
        std::fs::read_to_string(path)
            .unwrap()
            .contains("zeo_callback_from_address(")
    }));
    generated.push(native);
    let binary = work.native(
        &generated
            .iter()
            .map(std::path::PathBuf::as_path)
            .collect::<Vec<_>>(),
        false,
    );
    assert_eq!(Command::new(binary).status().unwrap().code(), Some(42));

    let check = |source: &str| {
        let path = work.0.join("input.zeo");
        common::write_source(&path, source).unwrap();
        common::zeo_bin().arg("check").arg(path).output().unwrap()
    };
    success(&check(source));
    for (name, message) in [
        (
            "BAD_OBJECT",
            "C object and function addresses are unsupported",
        ),
        (
            "BAD_FUNCTION",
            "C object and function addresses are unsupported",
        ),
        ("BAD_CALL", "not a supported constant"),
        ("BAD_VARIABLE", "not a supported constant"),
        ("BAD_VARIADIC", "unsupported C function pointer type"),
    ] {
        let bad = check(&format!(
            "c import raw from \"sentinels.h\" {{ macro {name}; }} fn main() -> i32 {{ return 0; }}"
        ));
        assert!(!bad.status.success());
        let diagnostic = String::from_utf8_lossy(&bad.stderr);
        assert!(
            diagnostic.contains(message) && diagnostic.contains(name),
            "{diagnostic}"
        );
    }
    let bad = check(
        "c import raw from \"sentinels.h\" { macro TRANSIENT; } fn main() -> i32 { _ = raw.TRANSIENT; return 0; }",
    );
    assert!(!bad.status.success());
    assert!(
        String::from_utf8_lossy(&bad.stderr)
            .contains("nonzero C callback sentinels require an unsafe block")
    );
}

#[test]
fn callback_null_rejects_invalid_type_arguments_and_traps_on_call() {
    let work = Workspace::new("zeo-null-callback");
    for (args, message) in [
        ("", "expects one Callback"),
        ("Callback<i32>, Callback<i32>", "expects one Callback"),
        ("i32", "requires a Callback"),
        ("42", "requires a Callback"),
    ] {
        let bad = work.emit(&format!(
            "fn main() -> i32 {{ _ = intrinsic.ffi.callback_null({args}); return 0; }}"
        ));
        assert!(!bad.status.success());
        let diagnostic = String::from_utf8_lossy(&bad.stderr);
        assert!(diagnostic.contains(message), "{diagnostic}");
    }
    for keyword in ["return", "tail return"] {
        let emitted = work.emit(&format!(
            "fn run(cb: Callback<i32>) -> i32 {{\n    {keyword} cb();\n}}\n\
             fn main() -> i32 {{ return run(intrinsic.ffi.callback_null(Callback<i32>)); }}"
        ));
        success(&emitted);
        let binary = work.native(&[&work.0.join("output.c")], true);
        let output = Command::new(binary).output().unwrap();
        assert_eq!(output.status.code(), Some(101));
        let stderr = String::from_utf8(output.stderr).unwrap();
        let mut lines = stderr.lines();
        assert_eq!(lines.next(), Some("Zeo panic: null callback invocation"));
        assert!(
            lines
                .next()
                .is_some_and(|line| line.ends_with("input.zeo:2")),
            "{stderr}"
        );
    }
}

#[test]
fn c_macro_import_rejects_transitive_expansion_context() {
    let work = Workspace::new("zeo-context-macros");
    common::write_source(
        work.0.join("helpers.h"),
        r"
#define LINE_HELPER() __LINE__
#define COUNTER __COUNTER__
#define PASTE(a, b) a ## b
#define REPLACED __LINE__
#define REMOVED __COUNTER__
",
    )
    .unwrap();
    common::write_source(
        work.0.join("macros.h"),
        r#"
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
"#,
    )
    .unwrap();
    let check = |selection: &str, body: &str| {
        let path = work.0.join("input.zeo");
        common::write_source(
            &path,
            format!(
                "c import raw from \"macros.h\" {{ {selection} }} fn main() -> i32 {{ {body} }}"
            ),
        )
        .unwrap();
        common::zeo_bin().arg("check").arg(path).output().unwrap()
    };
    let good = check(
        "macro ALIAS_HOPS; macro USE_REPLACED; macro USE_REMOVED; macro ENUM_ALIAS; macro STABLE; macro STABLE_PASTE; macro STABLE_LITERAL; macro STABLE_BUILTIN; macro STABLE_FUNCTION_NAME; macro STABLE_WIDE;",
        "const pointer: RawPointer = raw.ALIAS_HOPS; _ = pointer; if raw.USE_REPLACED != 42 || raw.USE_REMOVED != 42 || raw.ENUM_ALIAS != 42 || raw.STABLE != 42 || raw.STABLE_PASTE != 42 || raw.STABLE_LITERAL != 42 || raw.STABLE_BUILTIN != 42 || raw.STABLE_FUNCTION_NAME != 42 || raw.STABLE_WIDE != 42 { return 1; } return 0;",
    );
    if String::from_utf8_lossy(&good.stderr).contains("requires libclang") {
        assert!(!good.status.success());
        return;
    }
    success(&good);
    for name in [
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
    ] {
        let bad = check(&format!("macro {name};"), "return 0;");
        assert!(!bad.status.success(), "{name}");
        let diagnostic = String::from_utf8_lossy(&bad.stderr);
        assert!(
            diagnostic.contains("[E0205]")
                && diagnostic.contains("macro depends on its expansion context")
                && diagnostic.contains(name),
            "{diagnostic}"
        );
    }

    let undefined = check("macro UNDEFINED;", "return 0;");
    assert!(!undefined.status.success());
    assert!(
        String::from_utf8_lossy(&undefined.stderr)
            .contains("macro is not defined after including the C header")
    );
}

#[test]
fn imports_selected_c_header_declarations() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    common::write_source(
        work.0.join("package.toml"),
        "manifest-version = 1\nnative-sources = ['src/native/math.c']\n[package]\nname = 'c-app'\nversion = '0.1.0'\nsource-root = 'src'\n[c]\ninclude-dirs = ['src/native']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    ).unwrap();
    common::write_source(work.0.join("src/native/math.h"), "#include <stdint.h>\n#include <stddef.h>\nextern int zeo_c_address, zeo_c_probe;\nextern int __zeo_c_probe_type, __zeo_c_probe_address;\nextern int __zeo_c_macro_probe_0_type;\n#define __zeo_c_macro_probe_1_expand(...) 1\nenum { __zeo_c_macro_probe_2_address = 0 };\n#if __INCLUDE_LEVEL__ > 0\nextern int __zeo_c_macro_probe_3_type;\n#endif\ntypedef void (*handler)(void);\n#define EMPTY ((handler)0)\n#define NUMBER 42\n#define C_OFFSET 2\nenum { C_BONUS = 1 };\nuint32_t answer(size_t length, uint32_t seed);\nint inspect(const void *data);\n").unwrap();
    common::write_source(work.0.join("src/native/math.c"), "#include \"math.h\"\nuint32_t answer(size_t length, uint32_t seed) { return (uint32_t)length + seed + C_OFFSET + C_BONUS; }\nint inspect(const void *data) { return data != 0; }\n").unwrap();
    let zeo = work.0.join("src/app/main.zeo");
    common::write_source(&zeo, "c import math from \"math.h\" { answer as add; C_BONUS; macro C_OFFSET; macro EMPTY; macro NUMBER; inspect; }\nfn main() -> i32 { const empty: Callback<void> = math.EMPTY; _ = empty; if math.C_BONUS != 1 || math.C_OFFSET != 2 || math.NUMBER != 42 { return 1; } unsafe { if math.add(39, 0) != 42 { return 2; } } return 0; }\n").unwrap();
    let check = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
        assert!(!check.status.success());
        return;
    }
    success(&check);
    success(
        &common::zeo_bin()
            .arg("emit-c")
            .arg(work.0.join("package.toml"))
            .arg("-o")
            .arg(work.0.join("emitted"))
            .args(["--target", "app"])
            .output()
            .unwrap(),
    );
    let executable = work
        .0
        .join(format!("c-package{}", std::env::consts::EXE_SUFFIX));
    let build = common::zeo_bin()
        .arg("build")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app", "-o"])
        .arg(&executable)
        .output()
        .unwrap();
    success(&build);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));

    let manifest = work.0.join("package.toml");
    let original_manifest = std::fs::read_to_string(&manifest).unwrap();
    common::write_source(
        &manifest,
        original_manifest.replace("native-sources = ['src/native/math.c']\n", ""),
    )
    .unwrap();
    let missing_native = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!missing_native.status.success());
    let report = String::from_utf8_lossy(&missing_native.stderr);
    assert!(report.contains("unresolved C symbol 'answer'"), "{report}");
    assert!(report.contains("main.zeo:1:"), "{report}");
    common::write_source(&manifest, original_manifest).unwrap();

    common::write_source(
        &zeo,
        "c import math from \"math.h\" { answer; }\nfn main() -> i32 { _ = math.answer(1, 0); return 0; }\n",
    )
    .unwrap();
    let safe_call = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!safe_call.status.success());
    assert!(String::from_utf8_lossy(&safe_call.stderr).contains("unsafe"));

    common::write_source(
        &zeo,
        "c import math from \"math.h\" { answr; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let missing = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("selection 'answr'"));
    common::write_source(
        work.0.join("src/native/math.h"),
        "struct Pair { int first; int second; };\nstruct Pair unsupported(void);\n",
    )
    .unwrap();
    common::write_source(
        &zeo,
        "c import math from \"math.h\" { unsupported; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let unsupported = common::zeo_bin()
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("value Pair;"));
}

#[test]
fn imports_c_records_callbacks_and_enums_by_value() {
    let work = Workspace::new("zeo-interop");
    let manifest = work.0.join("package.toml");
    common::write_source(
        &manifest,
        r"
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
",
    )
    .unwrap();
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    let header = r#"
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
"#;
    common::write_source(work.0.join("src/native/api.h"), header).unwrap();
    let native = work.0.join("src/native/native.c");
    common::write_source(&native, r#"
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
"#).unwrap();
    let source = work.0.join("src/app/main.zeo");
    common::write_source(&source, r#"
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
"#).unwrap();
    let check = common::zeo_bin()
        .arg("check")
        .arg(&manifest)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
        return;
    }
    success(&check);
    let executable = work
        .0
        .join(format!("c-values{}", std::env::consts::EXE_SUFFIX));
    let build = |profile: &str| {
        common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .args(["--target", "app", "--profile", profile, "-o"])
            .arg(&executable)
            .output()
            .unwrap()
    };
    for profile in ["debug", "iteration"] {
        success(&build(profile));
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(0));
    }

    common::write_source(
        work.0.join("src/native/api.h"),
        r"
enum Unsigned : unsigned int { HIGH = 0xffffffffU };
enum Unsigned unsigned_identity(enum Unsigned input);
enum Wide : unsigned long long { TOP = 0xffffffffffffffffULL };
enum WideSigned : long long { LOW = -0x100000000LL };
",
    )
    .unwrap();
    common::write_source(
        &source,
        r#"
c import api from "api.h" { unsigned_identity; HIGH; TOP; LOW; }
fn unsigned_value() -> u32 { unsafe { return api.unsigned_identity(api.HIGH); } }
const top: u64 = api.TOP;
const low: i64 = api.LOW;
fn main() -> i32 {
    if unsigned_value() == 4294967295 && top == 18446744073709551615 && low == -4294967296 { return 0; }
    return 1;
}
"#,
    )
    .unwrap();
    // The fixed-width enum declaration is understood by libclang; the
    // native C implementation uses its unsigned int ABI on C11 compilers.
    common::write_source(
        &native,
        "unsigned int unsigned_identity(unsigned int input) { return input; }\n",
    )
    .unwrap();
    success(&build("iteration"));
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));
}

#[test]
fn rejects_unsupported_c_value_structs_at_the_selection() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
c import api from "api.h" { value Bad; }
fn main() -> i32 { return 0; }
"#,
    )
    .unwrap();
    for (header, diagnostic) in [
        ("typedef struct Bad Bad;", "complete C struct definition"),
        ("typedef union { int member; } Bad;", "C unions"),
        (
            "typedef struct { int member : 3; } Bad;",
            "bitfield 'member'",
        ),
        (
            "typedef struct { int length; int values[]; } Bad;",
            "flexible array",
        ),
        (
            "typedef struct { struct { int member; }; } Bad;",
            "anonymous fields",
        ),
        (
            "typedef struct { long double member; } Bad;",
            "unsupported C type",
        ),
        (
            "#pragma pack(push, 1)\ntypedef struct { char tag; int member; } Bad;\n#pragma pack(pop)",
            "non-natural C layout",
        ),
        (
            "struct __attribute__((packed)) Bad { char tag; };",
            "non-natural C layout",
        ),
        (
            "typedef struct { int x; } Bad __attribute__((aligned(16)));",
            "non-natural C layout",
        ),
        (
            "typedef int AlignedInt __attribute__((aligned(8))); struct Bad { long long head; AlignedInt a; int tail; };",
            "non-natural C layout",
        ),
        (
            "typedef struct { int values[2]; } Aligned __attribute__((aligned(8))); struct Bad { long long head; Aligned items[2]; };",
            "non-natural C layout",
        ),
        (
            "typedef struct { _Alignas(32) int member; } Bad;",
            "non-natural C layout",
        ),
    ] {
        common::write_source(work.0.join("api.h"), header).unwrap();
        let result = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        if error.contains("requires libclang") {
            return;
        }
        assert!(!result.status.success(), "accepted {header}");
        assert!(
            error.contains("selection 'Bad'") && error.contains(diagnostic),
            "{error}"
        );
    }
}

#[test]
fn imports_c_structs_with_layout_neutral_pragmas() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.h"),
        r"
#pragma pack(push, 1)
struct SingleByte { char tag; };
#pragma pack(pop)
#pragma GCC visibility push(default)
struct Visible { int value; };
#pragma GCC visibility pop
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
c import api from "api.h" { value SingleByte; value Visible; }
fn main() -> i32 { return 0; }
"#,
    )
    .unwrap();
    let checked = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&checked.stderr).contains("requires libclang") {
        return;
    }
    success(&checked);
}

#[test]
fn c_import_checks_typedefs_and_nested_callbacks() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.h");
    common::write_source(
        &header,
        r"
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
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    let check = |body: &str| {
        common::write_source(
            &source,
            format!(
                r#"
use intrinsic;
c import api from "api.h" {{ count; offset; accept_factory; accept_consumer; accept_callback; }}
fn main() -> i32 {{ unsafe {{ {body} }} return 0; }}
"#
            ),
        )
        .unwrap();
        common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap()
    };
    let checked = check(
        "const n: u8 = 1; const a: u8 = api.count(n); const b: u8 = api.offset(n); api.accept_factory(intrinsic.mem.raw_null()); api.accept_consumer(intrinsic.mem.raw_null());",
    );
    if String::from_utf8_lossy(&checked.stderr).contains("requires libclang") {
        return;
    }
    success(&checked);
    let candidates =
        zeo::c_import::candidates(&header, &["--target=x86_64-unknown-linux-gnu".into()], &[])
            .unwrap();
    assert!(
        candidates
            .iter()
            .any(|candidate| candidate.detail == "fn count(input: u8) -> u8")
    );
    let rejected = check("api.accept_callback(intrinsic.mem.raw_null());");
    let error = String::from_utf8_lossy(&rejected.stderr);
    assert!(!rejected.status.success());
    assert!(
        error.contains("expected C callback, found RawPointer")
            && error.contains("parameter type declared here"),
        "{error}"
    );
    assert!(
        !error.contains(".c-generated.zeo") && error.contains("main.zeo:3:"),
        "{error}"
    );
}

#[test]
fn builds_and_reuses_a_generic_wrapper_around_platform_c() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("input.zeo");
    common::write_source(
        &source,
        r"
extern C fn abs(value: i32) -> i32;
fn identity<T>(value: T) -> T { return move value; }
fn absolute(value: i32) -> i32 {
    if value == -2147483648 { return 0; }
    // C abs accepts every i32 except its minimum on the validated hosts.
    unsafe { return abs(value); }
}
fn main() -> i32 { return identity::<i32>(absolute(-42)); }
",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for _ in 0..2 {
        success(
            &common::zeo_bin()
                .arg("build")
                .arg(&source)
                .arg("-o")
                .arg(&executable)
                .output()
                .unwrap(),
        );
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }
}

#[test]
fn calls_c_with_checked_wrapper_records_packed_values_and_callback() {
    let work = Workspace::new("zeo-interop");
    success(&work.emit(
        r"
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
",
    ));
    let output = work.0.join("output.c");
    let mut generated = std::fs::read_to_string(&output).unwrap();
    generated.push_str("\n#include <stddef.h>\n");
    for (function, size, alignment, offset) in [
        ("layout_pair", 8, 4, Some(4)),
        ("layout_packet", 5, 1, Some(1)),
        ("layout_aligned", 16, 16, None),
    ] {
        let signature = generated
            .lines()
            .find(|line| line.contains(&format!(" {function}(")))
            .unwrap();
        let ty = signature
            .split_whitespace()
            .find(|word| word.starts_with("zeo_type_"))
            .unwrap()
            .to_owned();
        let _ = writeln!(
            generated,
            "\n_Static_assert(sizeof({ty}) == {size}, \"size\");\n_Static_assert(_Alignof({ty}) == {alignment}, \"alignment\");"
        );
        if let Some(offset) = offset {
            let field = if function == "layout_pair" {
                "second"
            } else {
                "value"
            };
            let _ = writeln!(
                generated,
                "_Static_assert(offsetof({ty}, {field}) == {offset}, \"offset\");"
            );
        }
    }
    common::write_source(&output, generated).unwrap();
    let foreign = work.0.join("foreign.c");
    common::write_source(
        &foreign,
        r#"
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
"#,
    )
    .unwrap();
    for optimized in [false, true] {
        let executable = work.native(&[&output, &foreign], optimized);
        assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    }
}

#[test]
fn rejects_invalid_c_boundaries_and_packed_references() {
    for (source, message) in [
        (
            "export C fn cb(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = 1; const f = intrinsic.ffi.callback(cb); return 0; }",
            "unshadowed export C",
        ),
        (
            "extern C fn abs(value: i32) -> i32; fn main() -> i32 { return abs(-1); }",
            "reviewed C safety contract",
        ),
        (
            "extern C fn bad(value: i7) -> i32; fn main() -> i32 { return 0; }",
            "ABI scalars",
        ),
        (
            "struct Native { x: i32 } extern C fn bad(value: Native) -> i32; fn main() -> i32 { return 0; }",
            "repr(C)",
        ),
        (
            "extern C fn bad(value: &i32) -> i32; fn main() -> i32 { return 0; }",
            "ABI scalars",
        ),
        (
            "extern C fn bad<T>(value: T) -> i32; fn main() -> i32 { return 0; }",
            "generic parameters",
        ),
        (
            "extern C fn bad() -> i32 { return 1; } fn main() -> i32 { return 0; }",
            "without a body",
        ),
        (
            "repr(C, align(3)) struct Bad { x: i32 } fn main() -> i32 { return 0; }",
            "power of two",
        ),
        (
            "repr(C) struct Bad { x: i7 } fn main() -> i32 { return 0; }",
            "C-compatible fields",
        ),
        (
            "repr(C, packed) struct P { pub x: i32 } fn main() -> i32 { const p = P { x: 1 }; const r = &p.x; return *r; }",
            "cannot form aligned references",
        ),
        (
            "fn ordinary(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = intrinsic.ffi.callback(ordinary); return 0; }",
            "export C function",
        ),
        (
            "extern C fn bad(cb: Callback<Buffer, i32>) -> i32; fn main() -> i32 { return 0; }",
            "scalar or RawPointer parameters",
        ),
        (
            "extern C fn foreign() -> i32; fn main() -> i32 { unsafe { return intrinsic.comptime.eval(foreign()); } }",
            "foreign calls are unavailable",
        ),
        ("extern C fn main() -> i32;", "reserved"),
    ] {
        let work = Workspace::new("zeo-interop");
        let output = work.emit(source);
        assert!(!output.status.success(), "accepted: {source}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "expected {message}: {error}");
        assert!(!work.0.join("output.c").exists());
    }
}

#[test]
fn supports_repr_transparent_c_abi_and_rejects_invalid_layouts() {
    let work = Workspace::new("zeo-interop");
    success(&work.emit(
        r"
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
",
    ));
    let output = work.0.join("output.c");
    let generated = std::fs::read_to_string(&output).unwrap();
    assert!(
        generated.contains("typedef uint16_t zeo_type_"),
        "expected typedef uint16_t in generated C:\n{generated}"
    );
    let foreign = work.0.join("foreign_transparent.c");
    common::write_source(
        &foreign,
        r"
#include <stdint.h>
uint16_t c_bump_port(uint16_t p) { return (uint16_t)(p + 2); }
void c_swap_ports(uint16_t *a, uint16_t *b) { uint16_t tmp = *a; *a = *b; *b = tmp; }
uint16_t c_apply_cb(uint16_t (*cb)(uint16_t), uint16_t p) { return cb(p); }
",
    )
    .unwrap();
    for optimized in [false, true] {
        let executable = work.native(&[&output, &foreign], optimized);
        assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    }

    for (source, expected) in [
        (
            "repr(transparent) struct Empty(); fn main() -> i32 { return 0; }",
            "exactly one field",
        ),
        (
            "repr(transparent) struct Two(pub u16, pub u16); fn main() -> i32 { return 0; }",
            "exactly one field",
        ),
        (
            "repr(transparent, packed) struct Bad(pub u16); fn main() -> i32 { return 0; }",
            "cannot be combined",
        ),
        (
            "repr(transparent) enum Kind { A, B } fn main() -> i32 { return 0; }",
            "requires a struct",
        ),
        (
            "repr(transparent) resource struct Fd(pub i32); extern C fn bad(fd: Fd) -> i32; fn main() -> i32 { return 0; }",
            "ABI scalars",
        ),
    ] {
        let trial = Workspace::new("zeo-interop");
        let output = trial.emit(source);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(expected),
            "expected '{expected}' for:\n{source}\ngot:\n{error}"
        );
    }
}

#[test]
fn retains_callback_storage_until_close() {
    let work = Workspace::new("zeo-retained-callback");
    let fixture =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/retained_callback");
    for relative in [
        "package.toml",
        "src/app/main.zeo",
        "src/request/api.zeo",
        "src/native/queue.c",
    ] {
        let path = work.0.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::copy(fixture.join(relative), path).unwrap();
    }
    let manifest = work.0.join("package.toml");
    let executable = work
        .0
        .join(format!("request{}", std::env::consts::EXE_SUFFIX));
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));

    for before_release in [
        "",
        "request.cancel(&mut active);",
        "_ = request.turn(&mut active);",
    ] {
        let bad = format!(
            r"
use intrinsic;
use request;
fn main() -> i32 {{
    var backing: [u8; 1] = [0];
    var alloc = intrinsic.mem.fixed(&mut backing);
    var buffer = intrinsic.mem.allocate_or_panic(&mut alloc, 1, 0);
    match request.start(intrinsic.mem.slice_mut(&mut buffer)) {{
        Option.None => {{ intrinsic.mem.release(move buffer); }}
        Option.Some(pending) => {{
            var active = move pending;
            {before_release}
            intrinsic.mem.release(move buffer);
            request.finish(move active);
        }}
    }}
    intrinsic.mem.end(move alloc);
    return 0;
}}"
        );
        common::write_source(work.0.join("src/app/main.zeo"), bad).unwrap();
        let result = common::zeo_bin()
            .arg("check")
            .arg(&manifest)
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            !result.status.success() && error.contains("borrow"),
            "{before_release}: {error}"
        );
    }
}
