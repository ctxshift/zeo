use crate::common::{self, Workspace};
use crate::success;
use std::process::Command;

#[test]
fn class_fields_use_the_first_non_owning_alias_in_either_order() {
    let work = Workspace::new("zeo-cpp-field-alias");
    work.write_file(
        "api.hpp",
        r"
#include <string>
struct Child { std::string text; int size() const noexcept { return 42; } };
struct Outer { Child child; };
inline Outer& outer() noexcept { static Outer value; return value; }
inline const Child& child() noexcept { return outer().child; }
",
    );
    let owner = "Child as Owner { new; size; }";
    let view = "Child as View { size; }";
    for (name, first, second, ref_type) in [
        ("owner_first.zeo", owner, view, "RawPointer"),
        ("view_first.zeo", view, owner, "api.View"),
    ] {
        let source = work.write_file(
            name,
            &format!(
                r#"
cpp import api from "api.hpp" {{
    {first}
    {second}
    Outer {{ child; }}
    outer;
    child;
}}
fn main() -> i32 {{
    unsafe {{
        const outer = api.outer();
        const view: api.View = api.Outer_child(&outer);
        const direct: {ref_type} = api.child();
        _ = direct;
        return api.View_size(&view);
    }}
}}
"#
            ),
        );
        let checked = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        if String::from_utf8_lossy(&checked.stderr).contains("requires libclang") {
            return;
        }
        success(&checked);
        success(&work.build_program(&source));
        assert_eq!(work.run_exe().code(), Some(42));
    }
}

#[test]
fn private_cpp_owner_fields_use_the_import_site_in_cli_diagnostics() {
    let work = Workspace::new("zeo-cpp-private-field");
    work.write_file(
        "api.hpp",
        "#include <string>\nstd::string make_string();\nstruct Owner {};\n",
    );
    for construction in ["api.make_string()", "api.Owner()"] {
        let source = work.source(&format!(
            r#"cpp import api from "api.hpp" {{ make_string; Owner {{ new; }} }}
fn probe() -> Result<void, api.CppError> {{
    unsafe {{
        const value = try {construction};
        defer api.destroy(move value);
        const bad = value.raw;
        return Result.Ok;
    }}
}}
fn main() -> i32 {{ return 0; }}
"#
        ));
        let checked = common::zeo_bin()
            .arg("check")
            .arg(source)
            .arg("--diagnostic-format=json")
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&checked.stderr);
        if error.contains("requires libclang") {
            return;
        }
        assert!(!checked.status.success(), "{error}");
        assert!(!error.contains(".cpp-generated.zeo"), "{error}");
        let report: serde_json::Value = serde_json::from_str(&error).unwrap();
        let diagnostic = &report["diagnostics"][0];
        assert_eq!(diagnostic["code"], "E0302", "{report}");
        assert_eq!(diagnostic["primary"]["line"], 6, "{report}");
        assert_eq!(diagnostic["related"][0]["line"], 1, "{report}");
        assert_eq!(
            diagnostic["primary"]["path"], diagnostic["related"][0]["path"],
            "{report}"
        );
    }
}

#[test]
fn imports_owned_strings_and_borrows_their_bytes() {
    let work = Workspace::new("zeo-cpp-string");
    work.write_file(
        "strings.hpp",
        r"
#include <string>
#include <new>
inline std::string by_value(std::string value) noexcept { return value; }
inline std::size_t by_ref(const std::string& value) noexcept { return value.size(); }
inline void mut_ref(std::string&) noexcept {}
inline const std::string& borrowed() noexcept {
    static const std::string value(512, 'Z');
    return value;
}
inline const char* address() noexcept { return borrowed().data(); }
inline std::string empty() noexcept { return {}; }
inline std::string allocation_failure() { throw std::bad_alloc(); }
",
    );
    let imports = r#"
use intrinsic;
cpp import api from "strings.hpp" {
    by_value(std::string);
    by_ref(const std::string&);
    borrowed;
    address;
    empty;
    allocation_failure;
}
"#;
    let run = r#"
fn exercise() -> Result<bool, api.CppError> {
    unsafe {
        const text = "café\0雪";
        const expected = intrinsic.text.bytes(text);
        const len = try api.by_ref(text);
        const zero = try api.by_ref("");
        const empty = try api.by_value("");
        defer api.destroy(move empty);
        const empty_bytes = api.CppString_bytes(&empty);
        const empty_ok = empty.len() == 0 && intrinsic.mem.len(empty_bytes) == 0
            && !intrinsic.mem.raw_is_null(intrinsic.mem.raw_slice(empty_bytes));
        const value = try api.by_value(text);
        const bytes = value.bytes();
        const copy_ok = value.len() == len && intrinsic.mem.slices_equal(bytes, expected);
        api.CppString_release(move value);
        const view = api.borrowed();
        const view_ok = view.len == 512 && intrinsic.mem.raw_read(view.data, 511) == b'Z'
            && intrinsic.mem.raw_addr(view.data) == intrinsic.mem.raw_addr(api.address());
        var failed = false;
        match api.allocation_failure() {
            Result.Err(error) => {
                match error {
                    api.CppError.AllocationFailure => { failed = true; }
                    _ => {}
                }
            }
            Result.Ok(unexpected) => { api.destroy(move unexpected); }
        }
        return Result.Ok(empty_ok && copy_ok && zero == 0 && view_ok && failed);
    }
}
fn main() -> i32 {
    match exercise() {
        Result.Ok(ok) => { if ok { return 0; } }
        Result.Err(_) => {}
    }
    return 1;
}
"#;
    let source = work.source(&format!("{imports}{run}"));
    let output = work.build_program(&source);
    if String::from_utf8_lossy(&output.stderr).contains("requires libclang") {
        return;
    }
    success(&output);
    assert_eq!(work.run_exe().code(), Some(0));

    for (body, expected) in [
        ("_ = value.len();", "unreleased"),
        (
            "const bytes = value.bytes(); api.destroy(move value); _ = intrinsic.mem.len(bytes);",
            "live borrow",
        ),
        ("api.destroy(move value); _ = value.len();", "moved"),
    ] {
        let source = work.source(&format!(
            "{imports} fn probe() -> Result<void, api.CppError> {{ unsafe {{ const value = try api.empty(); {body} return Result.Ok; }} }} fn main() -> i32 {{ return 0; }}"
        ));
        let checked = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let error = String::from_utf8_lossy(&checked.stderr);
        assert!(
            !checked.status.success() && error.contains(expected),
            "{error}"
        );
        assert!(!error.contains(".cpp-generated.zeo"), "{error}");
    }
    let source = work
        .source(r#"cpp import api from "strings.hpp" { mut_ref; } fn main() -> i32 { return 0; }"#);
    let checked = common::zeo_bin().arg("check").arg(source).output().unwrap();
    let error = String::from_utf8_lossy(&checked.stderr);
    assert!(
        !checked.status.success() && error.contains("mutable std::string&"),
        "{error}"
    );
}

#[test]
fn imports_nested_class_fields_and_copies_indexed_value_references() {
    let work = Workspace::new("zeo-cpp-subscript");
    work.write_file(
        "nested.hpp",
        r"
#include <string>
struct Vertex { int x; };
template <class T> struct Outer {
    struct Inner {
        std::string name;
        T storage{40};
        Inner* operator&() = delete;
        const Inner* operator&() const = delete;
        const T& operator[](int) const noexcept { return storage; }
        T& operator[](int delta) noexcept { storage.x += delta; return storage; }
    };
    using Slots = Inner;
};
template <class T> struct Middle { typename Outer<T>::Slots slots; };
struct Root { Middle<Vertex> middle; };
struct Rejected {
    int& reference;
    int array[2];
    unsigned bitfield : 2;
private:
    int hidden;
};
inline Root& root() { static Root value; return value; }
",
    );
    let source = work.source(
        r#"
cpp import api from "nested.hpp" {
    value Vertex as Point;
    Outer<Vertex>::Slots as Slots {
        operator[](int) const as read;
        operator[](int) as bump;
    }
    Middle<Vertex> as Middle { slots; }
    Root { middle; }
    root;
}
fn run() -> Result<i32, api.CppError> {
    unsafe {
        const root = try api.root();
        const middle = api.Root_middle(&root);
        var slots = api.Middle_slots(&middle);
        const before: api.Point = api.Slots_read(&slots, 0);
        const after: api.Point = api.Slots_bump(&mut slots, 2);
        if before.x != 40 { return Result.Ok(1); }
        return Result.Ok(after.x);
    }
}
fn main() -> i32 {
    match run() {
        Result.Ok(value) => { return value; }
        Result.Err(_) => {}
    }
    return 1;
}
"#,
    );
    let output = work.build_program(&source);
    if String::from_utf8_lossy(&output.stderr).contains("requires libclang") {
        return;
    }
    success(&output);
    assert_eq!(work.run_exe().code(), Some(42));
    for (selections, expected) in [
        (
            "Middle<Vertex> as Middle { slots; }",
            "must be selected as a non-owning class",
        ),
        (
            "Rejected { reference; }",
            "reference fields are unsupported",
        ),
        ("Rejected { array; }", "unsupported C++ type"),
        ("Rejected { bitfield; }", "is a bitfield"),
        ("Rejected { hidden; }", "is not public"),
        (
            "Outer<Vertex>::Slots as Slots { operator[](int) const; }",
            "operator selection requires an alias",
        ),
    ] {
        let source = work.source(&format!(
            "cpp import api from \"nested.hpp\" {{ {selections} }} fn main() -> i32 {{ return 0; }}"
        ));
        let checked = common::zeo_bin().arg("check").arg(source).output().unwrap();
        let error = String::from_utf8_lossy(&checked.stderr);
        assert!(
            !checked.status.success() && error.contains(expected),
            "{error}"
        );
    }
}

#[test]
fn runs_cpp_overloads_and_default_arity_bindings() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        using Count = int;
        inline int pick(int n) noexcept { return n + 10; }
        inline int pick(double n) noexcept { return static_cast<int>(n) + 20; }
        inline int pick(int n, int extra = 0) noexcept { return n + extra + 30; }
        inline int prefix(int n, void (*callback)() = nullptr) noexcept { return callback ? -1 : n; }
        struct Counter {
            int value;
            Counter() : value(2) {}
            Counter(int n) : value(n) {}
            int at(int n) noexcept { return value + n; }
            int at(int n, int extra = 0) noexcept { return value + n + extra + 40; }
            int at(int n) const noexcept { return value + n + 50; }
            int operator()() const noexcept { return value + 60; }
            int operator()(int n) const noexcept { return value + n + 70; }
            int extra(int n, int amount = 3) const noexcept { return value + n + amount; }
        };
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
        cpp import api from "api.hpp" {
            pick(const Count) as pick_int;
            pick(double) as pick_double;
            pick(int, int) as pick_pair;
            prefix(int);
            Counter {
                new(void) as empty;
                new(int) as sized;
                at(int) as at_mut;
                at(int) const as at_const;
                operator()() const as zero;
                operator()(int) as one;
                extra(int) const as extra_prefix;
                extra(int, int) const as extra_full;
            }
        }
        fn run() -> Result<bool, api.CppError> {
            unsafe {
                const empty = try api.Counter_empty();
                defer api.destroy(move empty);
                var sized = try api.Counter_sized(8);
                defer api.destroy(move sized);
                const prefix = try api.prefix(12);
                const extra = try api.Counter_extra_prefix(&sized, 1);
                return Result.Ok(
                    api.pick_int(1) == 11 &&
                    api.pick_double(2.0) == 22 &&
                    api.pick_pair(3, 4) == 37 &&
                    prefix == 12 &&
                    api.Counter_at_mut(&mut sized, 3) == 11 &&
                    api.Counter_at_const(&sized, 3) == 61 &&
                    api.Counter_zero(&empty) == 62 &&
                    api.Counter_one(&sized, 1) == 79 &&
                    extra == 12 &&
                    api.Counter_extra_full(&sized, 1, 2) == 11
                );
            }
        }
        fn main() -> i32 {
            match run() {
                Result.Ok(ok) => { if ok { return 0; } }
                Result.Err(_) => {}
            }
            return 1;
        }
        "#,
    )
    .unwrap();
    let output = work
        .0
        .join(format!("overloads{}", std::env::consts::EXE_SUFFIX));
    for command in ["check", "emit-c", "build"] {
        let mut invocation = common::zeo_bin();
        invocation.arg(command).arg(&source);
        match command {
            "emit-c" => {
                invocation.arg("-o").arg(work.0.join("out.c"));
            }
            "build" => {
                invocation.arg("-o").arg(&output);
            }
            _ => {}
        }
        let result = invocation.output().unwrap();
        if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
            return;
        }
        success(&result);
    }
    assert_eq!(Command::new(output).status().unwrap().code(), Some(0));
}

#[test]
fn binds_cpp_class_alias_and_concrete_member_templates() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        namespace types { using Int = int; }
        namespace demo { inline namespace version {
            template<class T> struct Owner;
            using IntOwner = Owner<int>;
            inline int live_count = 0;
            inline int live() noexcept { return live_count; }
        } }
        namespace demo { inline namespace version {
            template<class T> struct Empty { Empty() = delete; };
            template<> struct Empty<int> {};
            using EmptyInt = Empty<int>;
            template<class T> struct Owner {
                T value;
                explicit Owner(T n = 0) noexcept : value(n) { ++live_count; }
                Owner(const Owner&) = delete;
                ~Owner() noexcept { --live_count; }
                template<class U> static Owner make(U n, int offset = 2) {
                    if (n < 0) throw n;
                    return Owner(n + offset);
                }
                bool ready() const noexcept { return value != 0; }
                template<class U> static int pick(int) noexcept { return 42; }
                template<class U> static int pick(const int&) noexcept { return 7; }
                template<class Tag, class U> static int select(U) noexcept { return 42; }
                template<class Tag, class U> static int select(const U&) noexcept { return 7; }
                template<class Tag> static int zeo_cpp_exact(int) noexcept { return 42; }
                template<class U> int exact(int) const & noexcept { return 42; }
                template<class U> int exact(int, int = 0) const & noexcept { return 7; }
                template<class R> R operator_value(int offset = 1) const & noexcept {
                    return static_cast<R>(value + offset);
                }
            };
        } }
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
        cpp import api from "api.hpp" {
            demo::live;
            demo::EmptyInt as Empty { new; }
            demo::IntOwner as Owner {
                new;
                make<int>(int) as create;
                ready;
                pick<types::Int>(int) as pick;
                select<int>(int) as select_value;
                zeo_cpp_exact<int>(int) as exact_name;
                exact<int>(int) const as exact;
                operator_value<types::Int>() const as read_default;
                operator_value<types::Int>(int) const as read_explicit;
            }
        }
        fn read() -> Result<bool, api.CppError> {
            unsafe {
                const owner = try api.Owner_create(37);
                defer api.destroy(move owner);
                const empty = try api.Empty_new();
                defer api.destroy(move empty);
                const default = try api.Owner_read_default(&owner);
                return Result.Ok(
                    api.live() == 1 &&
                    api.Owner_ready(&owner) &&
                    default == 40 &&
                    api.Owner_pick(0) == 42 &&
                    api.Owner_select_value(0) == 42 &&
                    api.Owner_exact_name(0) == 42 &&
                    api.Owner_exact(&owner, 0) == 42 &&
                    api.Owner_read_explicit(&owner, 3) == 42
                );
            }
        }
        fn main() -> i32 {
            match read() {
                Result.Ok(ok) => { if !ok { return 1; } }
                _ => { return 1; }
            }
            unsafe {
                if api.live() != 0 { return 2; }
                match api.Owner_create(-1) {
                    Result.Ok(owner) => { api.destroy(move owner); return 3; }
                    Result.Err(error) => {
                        match error {
                            api.CppError.UnknownException => {}
                            _ => { return 4; }
                        }
                    }
                }
                if api.live() != 0 { return 5; }
            }
            return 0;
        }
        "#,
    )
    .unwrap();
    let output = work
        .0
        .join(format!("member-templates{}", std::env::consts::EXE_SUFFIX));
    for command in ["check", "emit-c", "build"] {
        let mut invocation = common::zeo_bin();
        invocation.arg(command).arg(&source);
        match command {
            "emit-c" => {
                invocation.arg("-o").arg(work.0.join("out.c"));
            }
            "build" => {
                invocation.arg("-o").arg(&output);
            }
            _ => {}
        }
        let result = invocation.output().unwrap();
        if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
            return;
        }
        success(&result);
    }
    assert_eq!(Command::new(output).status().unwrap().code(), Some(0));
}

#[test]
fn reports_cpp_overload_errors_before_codegen() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        using Number = int;
        void variadic(int, ...);
        int deleted(int) = delete;
        int missing(int, int);
        int ambiguous(int, int = 0);
        int ambiguous(int&&, long = 0);
        int pick(int);
        int pick(double);
        class Private { int hidden() const; };
        struct Box {
            Box(int);
            Box(int, int = 0);
            static int stat(int);
            int at(int);
            int at(double);
        };
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    for (selection, code, message) in [
        ("variadic;", "E0205", "variadic"),
        ("variadic(int);", "E0205", "variadic"),
        ("deleted(int);", "E0205", "deleted"),
        ("missing(int);", "E0205", "no C++ overload matches"),
        ("ambiguous(int);", "E0205", "ambiguous"),
        ("Box { new(int); }", "E0205", "ambiguous"),
        (
            "Box { stat(int) const; }",
            "E0205",
            "no C++ overload matches",
        ),
        ("Private { hidden() const; }", "E0205", "must be public"),
        (
            "pick(int) as first;\n    pick(Number) as second;",
            "E0205",
            "duplicate C++ overload selection",
        ),
        (
            "Box { at(int) as first;\n    at(Number) as second; }",
            "E0205",
            "duplicate C++ overload selection",
        ),
        (
            "Box { at(int) as same;\n    at(double) as same; }",
            "E0202",
            "duplicate C++ member name",
        ),
        ("pick(UndefinedType);", "E0205", "invalid C++ signature"),
    ] {
        common::write_source(
            &source,
            format!("cpp import api from \"api.hpp\" {{\n    {selection}\n}}\nfn main() -> i32 {{ return 0; }}\n"),
        )
        .unwrap();
        for command in ["check", "emit-c", "build"] {
            let mut invocation = common::zeo_bin();
            invocation.arg(command).arg(&source);
            if command != "check" {
                invocation.arg("-o").arg(work.0.join("out"));
            }
            let result = invocation.output().unwrap();
            let error = String::from_utf8_lossy(&result.stderr);
            if error.contains("requires libclang") {
                return;
            }
            assert!(!result.status.success(), "{command}: {selection}");
            assert!(
                error.contains(code) && error.contains(message),
                "{command}: {error}"
            );
            let line = if selection.contains('\n') { 3 } else { 2 };
            assert!(
                error.contains(&format!("main.zeo:{line}:"))
                    && !error.contains(".cpp-generated.zeo"),
                "{command}: {error}"
            );
            assert!(!work.0.join("main.cpp-generated.zeo").exists());
        }
    }
}

#[test]
fn runs_cpp_overload_audit_fixes() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"#pragma once
#define DEFINE_PAIR(fn) \
    inline int fn(int x) noexcept { return x + 1; } \
    inline int fn(double x) noexcept { return static_cast<int>(x) + 2; }
#define DEFINE_AT() \
    int at(int x) noexcept { return x + 10; } \
    int at(int x) const noexcept { return x + 20; }
#define OPT = nullptr
#define DEF_FIVE = 5

DEFINE_PAIR(calc)

inline int mac(int a, void* p OPT) noexcept { return p == nullptr ? a + 65 : a; }
inline int mdef(int a, int b DEF_FIVE) noexcept { return a + b; }
inline int mix(int x) noexcept { return x + 70; }
inline int mix(int x, ...) noexcept { return x; }
inline int zcpp_p0(int x) noexcept { return x + 3; }

namespace demo {
template <class T>
struct Holder {
    T val;
    explicit Holder(T v) noexcept : val(v) {}
    ~Holder() noexcept {}
    T get(T delta) const noexcept { return val + delta; }
};

using IntHolder = Holder<int>;

template <class T>
struct Box {
    T val;
    Box() noexcept : val(1) {}
    ~Box() noexcept {}
    int at(int idx) noexcept { return static_cast<int>(val) + idx; }
    int at(int idx) const noexcept { return static_cast<int>(val) + idx + 10; }
};

template <class T>
struct Box<T*> {
    T val;
    explicit Box(T v) noexcept : val(v) {}
    ~Box() noexcept {}
    int get() const noexcept { return static_cast<int>(val) + 100; }
};

template <class T>
T id(T x) noexcept { return x + 1; }
template <class T>
T id(T x, T y) noexcept { return x + y; }
}

struct MacroBox {
    DEFINE_AT()
};

struct RefQ {
    int v;
    RefQ(int x) noexcept : v(x) {}
    ~RefQ() noexcept {}
    int read() & noexcept { return v + 1; }
    int read() const & noexcept { return v + 2; }
    int get() const & noexcept { return v + 3; }
    int get(int d) const & noexcept { return v + d; }
};

struct Vec {
    int v;
    Vec() noexcept : v(7) {}
    explicit Vec(int x) noexcept : v(x) {}
    Vec(const Vec& other) noexcept : v(other.v + 5) {}
    ~Vec() noexcept {}
    int get() const noexcept { return v; }
};
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"cpp import api from "api.hpp" {
    calc(int) as calc_i;
    calc(double) as calc_d;
    mac(int);
    mdef(int);
    mix(int);
    zcpp_p0(int);
    demo::id<int>(int) as id1;
    demo::id<int>(int, int) as id2;
    demo::Holder<int> as Holder {
        new(int) as make;
        get(int);
    }
    demo::IntHolder as IntHolder {
        new(int) as make;
        get(int);
    }
    demo::Box<int> as IntBox {
        new;
        at(int) as at_mut;
        at(int) const as at_const;
    }
    demo::Box<int*> as PtrBox {
        new(int) as make;
        get;
    }
    MacroBox {
        new;
        at(int) as at_mut;
        at(int) const as at_const;
    }
    RefQ {
        new(int);
        read() as read_mut;
        read() const as read_const;
        get() const as get0;
        get(int) const as get1;
    }
    Vec {
        new() as empty;
        new(int) as from_int;
        new(const Vec&) as copy;
        get;
    }
}
cpp import bare from "api.hpp" {
    zcpp_p0 as zcpp_p0_bare;
}

fn check_all() -> Result<bool, api.CppError> {
    unsafe {
        if api.calc_i(10) != 11 { return Result.Ok(false); }
        if api.calc_d(10.0) != 12 { return Result.Ok(false); }
        if try api.mac(5) != 70 { return Result.Ok(false); }
        if try api.mdef(10) != 15 { return Result.Ok(false); }
        if api.mix(8) != 78 { return Result.Ok(false); }
        if api.zcpp_p0(4) != 7 || bare.zcpp_p0_bare(5) != 8 { return Result.Ok(false); }
        if api.id1(9) != 10 || api.id2(4, 5) != 9 { return Result.Ok(false); }

        var holder = try api.Holder_make(10);
        defer api.destroy(move holder);
        if api.Holder_get(&holder, 3) != 13 { return Result.Ok(false); }

        var alias = try api.IntHolder_make(20);
        defer api.destroy(move alias);
        if api.IntHolder_get(&alias, 4) != 24 { return Result.Ok(false); }

        var int_box = try api.IntBox();
        defer api.destroy(move int_box);
        if api.IntBox_at_mut(&mut int_box, 2) != 3 || api.IntBox_at_const(&int_box, 2) != 13 {
            return Result.Ok(false);
        }

        var ptr_box = try api.PtrBox_make(7);
        defer api.destroy(move ptr_box);
        if api.PtrBox_get(&ptr_box) != 107 { return Result.Ok(false); }

        var mb = try api.MacroBox();
        defer api.destroy(move mb);
        if api.MacroBox_at_mut(&mut mb, 1) != 11 || api.MacroBox_at_const(&mb, 1) != 21 {
            return Result.Ok(false);
        }

        var rq = try api.RefQ(70);
        defer api.destroy(move rq);
        if api.RefQ_read_mut(&mut rq) != 71
            || api.RefQ_read_const(&rq) != 72
            || api.RefQ_get0(&rq) != 73
            || api.RefQ_get1(&rq, 6) != 76
        {
            return Result.Ok(false);
        }

        var v0 = try api.Vec_empty();
        defer api.destroy(move v0);
        var v1 = try api.Vec_from_int(30);
        defer api.destroy(move v1);
        var v2 = try api.Vec_copy(&v1);
        defer api.destroy(move v2);
        return Result.Ok(
            api.Vec_get(&v0) == 7 && api.Vec_get(&v1) == 30 && api.Vec_get(&v2) == 35
        );
    }
}

fn main() -> i32 {
    match check_all() {
        Result.Ok(ok) => {
            if ok { return 0; }
            return 1;
        }
        Result.Err(_) => { return 2; }
    }
}
"#,
    )
    .unwrap();
    let output = work
        .0
        .join(format!("overload-audit{}", std::env::consts::EXE_SUFFIX));
    for command in ["check", "emit-c", "build"] {
        let mut invocation = common::zeo_bin();
        invocation.arg(command).arg(&source);
        match command {
            "emit-c" => {
                invocation.arg("-o").arg(work.0.join("emit.c"));
            }
            "build" => {
                invocation.arg("-o").arg(&output);
            }
            _ => {}
        }
        let result = invocation.output().unwrap();
        if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
            return;
        }
        success(&result);
    }
    assert_eq!(Command::new(output).status().unwrap().code(), Some(0));
}

#[test]
fn rejects_duplicate_default_ctor_and_rvalue_overloads() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        struct Box {
            int v;
            Box(int x = 21) noexcept : v(x) {}
            Box(double d) noexcept : v(static_cast<int>(d)) {}
            ~Box() noexcept {}
        };
        struct RefRval {
            int only_rv() && noexcept { return 1; }
        };
        namespace demo {
            template <class T> T only_d(double x) noexcept { return static_cast<T>(x); }
        }
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    for (selection, expected) in [
        (
            "Box { new as a;\n    new() as b; }",
            "duplicate C++ overload selection",
        ),
        (
            "Box { new as a;\n    new(void) as b; }",
            "duplicate C++ overload selection",
        ),
        ("RefRval { only_rv(); }", "no C++ overload matches"),
        ("RefRval { only_rv; }", "rvalue-qualified"),
        ("demo::only_d<int>(int);", "no C++ overload matches"),
    ] {
        common::write_source(
            &source,
            format!("cpp import api from \"api.hpp\" {{\n    {selection}\n}}\nfn main() -> i32 {{ return 0; }}\n"),
        )
        .unwrap();
        for command in ["check", "emit-c", "build"] {
            let mut invocation = common::zeo_bin();
            invocation.arg(command).arg(&source);
            if command != "check" {
                invocation.arg("-o").arg(work.0.join("out"));
            }
            let result = invocation.output().unwrap();
            let error = String::from_utf8_lossy(&result.stderr);
            if error.contains("requires libclang") {
                return;
            }
            assert!(!result.status.success(), "{command}: {selection}");
            assert!(
                error.contains("E0205") && error.contains(expected),
                "{command}: {error}"
            );
            assert!(
                error.contains("main.zeo:") && !error.contains(".cpp-generated.zeo"),
                "{command}: {error}"
            );
            assert!(!work.0.join("main.cpp-generated.zeo").exists());
        }
    }
}

#[test]
fn reuses_package_cpp_objects_without_libclang() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    common::write_source(
        work.0.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'cpp-app'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\nsources = ['src/native/math.cpp']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    let zeo = work.0.join("src/app/main.zeo");
    let header = work.0.join("src/native/math.hpp");
    common::write_source(&header, "#define ANSWER 40\n").unwrap();
    common::write_source(
        work.0.join("src/native/math.cpp"),
        "#include \"math.hpp\"\nextern \"C\" int answer() { return ANSWER; }\n",
    )
    .unwrap();
    common::write_source(
        &zeo,
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
    )
    .unwrap();
    let output = work
        .0
        .join(format!("cpp-cache{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        let result = common::zeo_bin()
            .arg("build")
            .arg(work.0.join("package.toml"))
            .args(["--target", "app", "-o"])
            .arg(&output)
            .arg("--timings")
            .output()
            .unwrap();
        success(&result);
        let stderr = String::from_utf8_lossy(&result.stderr);
        let timings = stderr
            .lines()
            .find(|line| line.contains("\"kind\":\"zeo.timings.v1\""))
            .unwrap();
        serde_json::from_str::<serde_json::Value>(timings).unwrap()["counts"].clone()
    };
    assert_eq!(build()["cpp_source_objects_compiled"], 1);
    std::thread::scope(|scope| {
        for index in 0..4 {
            let manifest = work.0.join("package.toml");
            let output = work
                .0
                .join(format!("parallel-{index}{}", std::env::consts::EXE_SUFFIX));
            scope.spawn(move || {
                let result = common::zeo_bin()
                    .arg("build")
                    .arg(manifest)
                    .args(["--target", "app", "-o"])
                    .arg(output)
                    .arg("--timings")
                    .output()
                    .unwrap();
                success(&result);
                assert!(
                    String::from_utf8_lossy(&result.stderr).contains("cpp_source_objects_reused")
                );
            });
        }
    });
    common::write_source(
        &zeo,
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer() + 1; } }",
    )
    .unwrap();
    assert_eq!(build()["cpp_source_objects_reused"], 1);
    common::write_source(&header, "#define ANSWER 41\n").unwrap();
    assert_eq!(build()["cpp_source_objects_compiled"], 1);
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(42));
    for entry in std::fs::read_dir(work.0.join(".zeo-cache/cpp-source-objects")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "obj") {
            std::fs::write(path, b"corrupt").unwrap();
        }
    }
    assert_eq!(build()["cpp_source_objects_compiled"], 1);
}

#[test]
fn translates_imported_cpp_exceptions_without_unwinding() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("math.hpp"),
        "#include <new>\n#include <stdexcept>\nnamespace demo { inline int answer(int code) { if (code == 1) throw std::bad_alloc(); if (code == 2) throw std::runtime_error(\"failure\"); if (code == 3) throw 7; return 42; } inline void ping(int code) { if (code) throw std::runtime_error(\"failure\"); } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; demo::ping; }\nfn main() -> i32 {\n    unsafe {\n        match math.answer(0) { Result.Ok(value) => { if value != 42 { return 1; } } _ => { return 2; } }\n        match math.answer(1) { Result.Err(error) => { match error { math.CppError.AllocationFailure => {} _ => { return 3; } } } _ => { return 6; } }\n        match math.answer(2) { Result.Err(error) => { match error { math.CppError.StandardException => {} _ => { return 4; } } } _ => { return 7; } }\n        match math.answer(3) { Result.Err(error) => { match error { math.CppError.UnknownException => {} _ => { return 5; } } } _ => { return 8; } }\n        match math.ping(0) { Result.Ok => {} _ => { return 9; } }\n        match math.ping(1) { Result.Err(_) => {} _ => { return 10; } }\n    }\n    return 0;\n}\n",
    )
    .unwrap();
    let output = work
        .0
        .join(format!("cpp-exceptions{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap()
    };
    let result = build();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(!result.status.success());
        return;
    }
    success(&result);
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(0));
    common::write_source(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { const result = math.answer(0); _ = result; return 0; }\n",
    )
    .unwrap();
    let error = build();
    assert!(!error.status.success());
    assert!(
        String::from_utf8_lossy(&error.stderr).contains("foreign calls require an unsafe block"),
        "{}",
        String::from_utf8_lossy(&error.stderr)
    );
}

#[test]
fn calls_a_selected_cpp_template_specialization() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("math.hpp"),
        "namespace demo { template<class T> T twice(T value) noexcept { return value + value; } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import math from \"math.hpp\" { demo::twice<int> as twice; }\nfn main() -> i32 { unsafe { return math.twice(21); } }\n",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-template{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap()
    };
    let result = build();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(!result.status.success());
        return;
    }
    success(&result);
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    common::write_source(
        &source,
        "cpp import math from \"math.hpp\" { demo::missing<int> as twice; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let error = build();
    assert!(!error.status.success());
    assert!(
        String::from_utf8_lossy(&error.stderr).contains("not found or is unsupported"),
        "{}",
        String::from_utf8_lossy(&error.stderr)
    );
    let column = "cpp import math from \"math.hpp\" { demo::missing<int> as twice; }"
        .find("demo::missing")
        .unwrap()
        + 1;
    assert!(
        String::from_utf8_lossy(&error.stderr).contains(&format!(":1:{column}:")),
        "{}",
        String::from_utf8_lossy(&error.stderr)
    );
}

#[test]
fn owns_and_calls_a_cpp_class() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("counter.hpp"),
        "namespace demo { struct Counter { int value; Counter(int initial) : value(initial) {} ~Counter() noexcept {} int add(int amount) noexcept { value += amount; return value; } int read() const noexcept { return value; } int fail() { throw 1; } static int constant() noexcept { return 42; } }; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"cpp import counter from "counter.hpp" { demo::Counter as Counter; }
fn main() -> i32 {
  unsafe {
    const opened = counter.Counter_new(40);
    match move opened {
      Result.Ok(owner) => {
        var counter_value = move owner;
        defer counter.Counter_release(move counter_value);
        const before = counter.Counter_read(&counter_value);
        if counter.Counter_constant() != 42 { return 1; }
        const failed = counter.Counter_fail(&mut counter_value);
        match failed {
          Result.Err(_) => {}
          Result.Ok(_) => { return 1; }
        }
        return counter.Counter_add(&mut counter_value, 2) + before - 40;
      }
      Result.Err(_) => { return 1; }
    }
  }
}

"#,
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-class{}", std::env::consts::EXE_SUFFIX));
    let result = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(!result.status.success());
        return;
    }
    success(&result);
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    common::write_source(
        &source,
        "cpp import counter from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { unsafe { const opened = counter.Counter_new(40); match move opened { Result.Ok(owner) => { counter.Counter_release(move owner); return counter.Counter_read(&owner); } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let moved = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!moved.status.success());
    assert!(
        String::from_utf8_lossy(&moved.stderr).contains("moved"),
        "{}",
        String::from_utf8_lossy(&moved.stderr)
    );
    common::write_source(
        &source,
        "cpp import counter from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { const opened = counter.Counter_new(40); return 0; }\n",
    )
    .unwrap();
    let safe_call = common::zeo_bin()
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!safe_call.status.success());
    assert!(
        String::from_utf8_lossy(&safe_call.stderr).contains("unsafe"),
        "{}",
        String::from_utf8_lossy(&safe_call.stderr)
    );
}

#[test]
fn owns_an_implicit_cpp_class_template() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("box.hpp"),
        "namespace demo { template<class T> struct Box { Box(T value) : value(value) {} T get() const noexcept { return value; } T value; }; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import boxes from \"box.hpp\" { demo::Box<int> as Box; }\nfn main() -> i32 { unsafe { match boxes.Box_new(42) { Result.Ok(owner) => { const value = boxes.Box_get(&owner); boxes.Box_release(move owner); return value; } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-box{}", std::env::consts::EXE_SUFFIX));
    let result = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&executable)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(!result.status.success());
        return;
    }
    success(&result);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn reviewed_cpp_wrapper_can_be_safe() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("counter.hpp"),
        "namespace demo { struct Counter { int value; Counter(int initial) : value(initial) {} int read() const noexcept { return value; } }; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import native from \"counter.hpp\" { demo::Counter as Counter; }\nfn create(value: i32) -> Result<native.Counter, native.CppError> { unsafe { return native.Counter_new(value); } }\nfn read(value: &native.Counter) -> i32 { unsafe { return native.Counter_read(value); } }\nfn close(value: native.Counter) -> void { unsafe { native.Counter_release(move value); } }\nfn main() -> i32 { match create(42) { Result.Ok(owner) => { const answer = read(&owner); close(move owner); return answer; } Result.Err(_) => { return 1; } } }\n",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-safe{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap()
    };
    let result = build();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(!result.status.success());
        return;
    }
    success(&result);
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    common::write_source(
        &source,
        "cpp import native from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { unsafe { match native.Counter_new(42) { Result.Ok(owner) => { const borrowed = &owner; native.Counter_release(move owner); return native.Counter_read(borrowed); } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let error = build();
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("borrow"));
    common::write_source(
        &source,
        "use intrinsic; cpp import native from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { unsafe { match native.Counter_new(42) { Result.Ok(owner) => { intrinsic.thread.require_send(&owner); native.Counter_release(move owner); return 0; } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let error = build();
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("thread-affine"));
}

fn timing_counts(output: &std::process::Output) -> serde_json::Value {
    success(output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let timings = stderr
        .lines()
        .find(|line| line.contains("\"kind\":\"zeo.timings.v1\""))
        .unwrap_or_else(|| panic!("missing timings: {stderr}"));
    serde_json::from_str::<serde_json::Value>(timings).unwrap()["counts"].clone()
}

#[test]
fn batches_and_reuses_cpp_adapters_with_shared_translation_unit_state() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("counter.hpp");
    let cpp = r"
namespace demo {
static int counter = 40;
struct Counter {
    int value;
    Counter() noexcept : value(++counter) {}
    int advance() noexcept { return ++counter; }
};
static int current() noexcept { return counter; }
}
";
    common::write_source(&header, cpp).unwrap();
    let source = work.0.join("main.zeo");
    let zeo = r#"
cpp import native from "counter.hpp" { demo::Counter; demo::Counter::value; demo::current; }
fn main() -> i32 {
    unsafe {
        match native.Counter_new() {
            Result.Ok(owner) => {
                var box = move owner;
                const initial = native.Counter_value(&box);
                const next = native.Counter_advance(&mut box);
                native.Counter_set_value(&mut box, next);
                const field = native.Counter_value(&box);
                const current = native.current();
                native.Counter_release(move box);
                if next != initial + 1 || field != next || current != next { return 1; }
                return current;
            }
            Result.Err(_) => { return 2; }
        }
    }
}
"#;
    common::write_source(&source, zeo).unwrap();
    let executable = work
        .0
        .join(format!("cpp-cache{}", std::env::consts::EXE_SUFFIX));
    let build = |options: &[&str]| {
        common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .arg("--timings")
            .args(options)
            .output()
            .unwrap()
    };
    let run = || Command::new(&executable).status().unwrap().code();
    let first = build(&[]);
    if String::from_utf8_lossy(&first.stderr).contains("requires libclang") {
        assert!(!first.status.success());
        return;
    }
    let cold = timing_counts(&first);
    assert_eq!(cold["cpp_import_cache_misses"], 1);
    assert_eq!(cold["cpp_adapter_objects_compiled"], 1);
    assert_eq!(run(), Some(42));

    let warm = timing_counts(&build(&[]));
    assert_eq!(warm["cpp_adapter_objects_reused"], 1);
    assert!(warm["cpp_adapter_objects_compiled"].is_null());
    assert_eq!(run(), Some(42));

    common::write_source(
        &source,
        zeo.replace("return current;", "return current + 1;"),
    )
    .unwrap();
    let zeo_edit = timing_counts(&build(&[]));
    assert_eq!(zeo_edit["cpp_import_cache_hits"], 1);
    assert!(zeo_edit["cpp_import_cache_misses"].is_null());
    assert_eq!(zeo_edit["cpp_adapter_objects_reused"], 1);
    assert!(zeo_edit["cpp_adapter_objects_compiled"].is_null());
    assert_eq!(run(), Some(43));

    common::write_source(&header, cpp.replace("counter = 40", "counter = 41")).unwrap();
    let header_edit = timing_counts(&build(&[]));
    assert_eq!(header_edit["cpp_import_cache_misses"], 1);
    assert_eq!(header_edit["cpp_adapter_objects_compiled"], 1);
    assert_eq!(run(), Some(44));

    let objects = work.0.join(".zeo-cache/cpp-objects");
    for entry in std::fs::read_dir(objects).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "obj") {
            std::fs::write(path, b"corrupt").unwrap();
        }
    }
    let repaired = timing_counts(&build(&[]));
    assert_eq!(repaired["cpp_adapter_objects_compiled"], 1);
    assert_eq!(run(), Some(44));

    let uncached = timing_counts(&build(&["--no-cache"]));
    assert_eq!(uncached["cpp_adapter_objects_compiled"], 1);
    assert!(uncached["cpp_adapter_objects_reused"].is_null());
    assert_eq!(run(), Some(44));
}

#[test]
fn deduplicates_imports_across_zeo_modules_and_keeps_headers_separate() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/helper")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    let manifest = work.0.join("package.toml");
    common::write_source(
        &manifest,
        "manifest-version = 1\n[package]\nname = 'cpp-shared'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("src/native/base.hpp"),
        "namespace demo { int base() noexcept { return 19; } int checked() { return 1; } }\n",
    )
    .unwrap();
    let extra = work.0.join("src/native/extra.hpp");
    common::write_source(
        &extra,
        "namespace demo { int extra() noexcept { return 2; } }\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("src/helper/helper.zeo"),
        r#"cpp import native from "base.hpp" { demo::base; demo::checked; }
pub fn base() -> i32 {
    unsafe {
        match native.checked() {
            Result.Ok(value) => { return native.base() + value; }
            Result.Err(_) => { return 0; }
        }
    }
}
"#,
    )
    .unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        r#"use helper;
cpp import native from "base.hpp" { demo::base as local_base; demo::checked; }
cpp import extras from "extra.hpp" { demo::extra; }
fn main() -> i32 {
    unsafe {
        match native.checked() {
            Result.Ok(value) => { return native.local_base() + value + helper.base() + extras.extra(); }
            Result.Err(_) => { return 1; }
        }
    }
}
"#,
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-shared{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .args(["--target", "app", "--timings", "-o"])
            .arg(&executable)
            .output()
            .unwrap()
    };
    let first = build();
    if String::from_utf8_lossy(&first.stderr).contains("requires libclang") {
        assert!(!first.status.success());
        return;
    }
    assert_eq!(timing_counts(&first)["cpp_adapter_objects_compiled"], 2);
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    assert_eq!(timing_counts(&build())["cpp_adapter_objects_reused"], 2);

    common::write_source(
        &extra,
        "namespace demo { int extra() noexcept { return 3; } }\n",
    )
    .unwrap();
    let edited = timing_counts(&build());
    assert_eq!(edited["cpp_adapter_objects_compiled"], 1);
    assert_eq!(edited["cpp_adapter_objects_reused"], 1);
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(43));
}

#[test]
fn reuses_zeo_objects_with_cpp_sources_and_imports() {
    let work = Workspace::new("zeo-interop-zeo-reuse");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/helper")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    let manifest = work.0.join("package.toml");
    common::write_source(
        &manifest,
        concat!(
            "manifest-version = 1\n",
            "[package]\n",
            "name = 'cpp-zeo-reuse'\n",
            "version = '0.1.0'\n",
            "source-root = 'src'\n",
            "[cpp]\n",
            "sources = ['src/native/bonus.cpp']\n",
            "[targets.app]\n",
            "kind = 'executable'\n",
            "root-module = 'app'\n",
        ),
    )
    .unwrap();
    let header = work.0.join("src/app/math.hpp");
    let cpp_source = work.0.join("src/native/bonus.cpp");
    let helper_zeo = work.0.join("src/helper/helper.zeo");
    let main_zeo = work.0.join("src/app/main.zeo");
    common::write_source(
        &header,
        "namespace demo { int base() noexcept { return 30; } }\n",
    )
    .unwrap();
    common::write_source(&cpp_source, "extern \"C\" int cpp_bonus() { return 5; }\n").unwrap();
    common::write_source(&helper_zeo, "pub fn scale() -> i32 { return 2; }\n").unwrap();
    common::write_source(
        &main_zeo,
        concat!(
            "use helper;\n",
            "cpp import math from \"math.hpp\" { demo::base; }\n",
            "extern C fn cpp_bonus() -> i32;\n",
            "fn main() -> i32 {\n",
            "    unsafe { return math.base() + cpp_bonus() * helper.scale(); }\n",
            "}\n",
        ),
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-zeo-reuse{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .args(["--target", "app", "-o"])
            .arg(&executable)
            .args(["--profile", "iteration", "--timings"])
            .output()
            .unwrap()
    };
    let counts = |output: &std::process::Output| {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let timings = stderr
            .lines()
            .find(|line| line.contains("\"kind\":\"zeo.timings.v1\""))
            .unwrap_or_else(|| panic!("missing timings: {stderr}"));
        serde_json::from_str::<serde_json::Value>(timings).unwrap()["counts"].clone()
    };
    let run_exit = || Command::new(&executable).status().unwrap().code().unwrap();

    let cold = build();
    if String::from_utf8_lossy(&cold.stderr).contains("requires libclang") {
        assert!(!cold.status.success());
        return;
    }
    success(&cold);
    assert_eq!(run_exit(), 40);
    let cold_counts = counts(&cold);
    assert!(cold_counts["c_units"].as_u64().unwrap() >= 2);
    assert!(cold_counts["compiled_objects"].as_u64().unwrap() >= 2);
    assert_eq!(cold_counts["cpp_import_cache_misses"], 1);
    assert_eq!(cold_counts["cpp_adapter_objects_compiled"], 1);
    assert_eq!(cold_counts["cpp_source_objects_compiled"], 1);
    if cfg!(windows) {
        assert!(cold_counts["static_dependency_captures"].as_u64().unwrap() >= 2);
    }

    let warm = build();
    success(&warm);
    assert_eq!(run_exit(), 40);
    let warm_counts = counts(&warm);
    assert_eq!(warm_counts["cpp_import_cache_hits"], 1);
    assert_eq!(warm_counts["cpp_adapter_objects_reused"], 1);
    assert_eq!(warm_counts["cpp_source_objects_reused"], 1);
    assert!(warm_counts["compiled_objects"].is_null());
    assert!(warm_counts["cpp_adapter_objects_compiled"].is_null());
    assert!(warm_counts["cpp_source_objects_compiled"].is_null());
    if !cfg!(target_os = "macos") {
        assert!(warm_counts["dependency_validations"].is_null());
    }
    if cfg!(windows) {
        assert!(warm_counts["reused_objects"].as_u64().unwrap() >= 2);
        assert!(
            warm_counts["static_dependency_validations"]
                .as_u64()
                .unwrap()
                >= 2
        );
    }

    common::write_source(&helper_zeo, "pub fn scale() -> i32 { return 3; }\n").unwrap();
    let zeo_edit = build();
    success(&zeo_edit);
    assert_eq!(run_exit(), 45);
    let zeo_edit_counts = counts(&zeo_edit);
    assert_eq!(zeo_edit_counts["cpp_import_cache_hits"], 1);
    assert_eq!(zeo_edit_counts["cpp_adapter_objects_reused"], 1);
    assert_eq!(zeo_edit_counts["cpp_source_objects_reused"], 1);
    if !cfg!(target_os = "macos") {
        assert!(zeo_edit_counts["dependency_validations"].is_null());
    }
    if cfg!(windows) {
        assert_eq!(zeo_edit_counts["compiled_objects"], 1);
        assert!(zeo_edit_counts["reused_objects"].as_u64().unwrap() >= 1);
    }

    common::write_source(&cpp_source, "extern \"C\" int cpp_bonus() { return 6; }\n").unwrap();
    let cpp_edit = build();
    success(&cpp_edit);
    assert_eq!(run_exit(), 48);
    let cpp_edit_counts = counts(&cpp_edit);
    assert_eq!(cpp_edit_counts["cpp_source_objects_compiled"], 1);
    assert!(cpp_edit_counts["cpp_source_objects_reused"].is_null());
    assert!(cpp_edit_counts["compiled_objects"].is_null());
    if !cfg!(target_os = "macos") {
        assert!(cpp_edit_counts["dependency_validations"].is_null());
    }
    if cfg!(windows) {
        assert!(cpp_edit_counts["reused_objects"].as_u64().unwrap() >= 2);
    }
}

#[test]
fn rejects_conflicting_cpp_adapter_settings_across_check_emit_and_build() {
    let work = Workspace::new("zeo-interop-cpp-conflict");
    let app = work.0.join("app");
    let dep = app.join("dep");
    std::fs::create_dir_all(app.join("src/app")).unwrap();
    std::fs::create_dir_all(dep.join("src/lib")).unwrap();
    common::write_source(
        dep.join("src/lib/values.hpp"),
        "namespace demo { int value() noexcept { return VALUE; } }\n",
    )
    .unwrap();
    common::write_source(
        dep.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'dep'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['src/lib']\ndefines = { VALUE = '19' }\n",
    )
    .unwrap();
    common::write_source(
        dep.join("src/lib/lib.zeo"),
        "cpp import native from \"values.hpp\" { demo::value; }\npub fn from_dep() -> i32 { unsafe { return native.value(); } }\n",
    )
    .unwrap();
    let manifest = app.join("package.toml");
    common::write_source(
        &manifest,
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\ndep = { path = 'dep' }\n[cpp]\ninclude-dirs = ['dep/src/lib']\ndefines = { VALUE = '23' }\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    common::write_source(
        app.join("src/app/main.zeo"),
        "use dep.lib as dlib;\ncpp import native from \"values.hpp\" { demo::value; }\nfn main() -> i32 { unsafe { return native.value() + dlib.from_dep(); } }\n",
    )
    .unwrap();
    success(
        &common::zeo_bin()
            .arg("lock")
            .arg(&manifest)
            .output()
            .unwrap(),
    );

    let check = common::zeo_bin()
        .arg("check")
        .arg(&manifest)
        .args(["--target", "app"])
        .output()
        .unwrap();
    if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
        assert!(!check.status.success());
        return;
    }
    assert!(!check.status.success());
    assert!(
        String::from_utf8_lossy(&check.stderr)
            .contains("imported with different compiler settings"),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );

    let emitted = work.0.join("emitted");
    let emit_c = common::zeo_bin()
        .arg("emit-c")
        .arg(&manifest)
        .arg("-o")
        .arg(&emitted)
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!emit_c.status.success());
    assert!(
        String::from_utf8_lossy(&emit_c.stderr)
            .contains("imported with different compiler settings"),
        "{}",
        String::from_utf8_lossy(&emit_c.stderr)
    );

    let exe = work.0.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let build = common::zeo_bin()
        .arg("build")
        .arg(&manifest)
        .args(["--target", "app", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    assert!(!build.status.success());
    assert!(
        String::from_utf8_lossy(&build.stderr)
            .contains("imported with different compiler settings"),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
}

#[test]
fn merges_case_variant_cpp_header_paths_into_one_adapter_unit() {
    let work = Workspace::new("zeo-interop-cpp-case");
    common::write_source(
        work.0.join("values.hpp"),
        "namespace demo { int first() noexcept { return 19; } int second() noexcept { return 23; } }\n",
    )
    .unwrap();
    if !work.0.join("VALUES.hpp").is_file() {
        return;
    }
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        "cpp import a from \"values.hpp\" { demo::first; }\ncpp import b from \"VALUES.hpp\" { demo::second; }\nfn main() -> i32 { unsafe { return a.first() + b.second(); } }\n",
    )
    .unwrap();
    let exe = work
        .0
        .join(format!("cpp-case{}", std::env::consts::EXE_SUFFIX));
    let built = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .args(["--timings", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&built.stderr).contains("requires libclang") {
        assert!(!built.status.success());
        return;
    }
    let counts = timing_counts(&built);
    assert_eq!(counts["cpp_adapter_objects_compiled"], 1);
    assert_eq!(Command::new(&exe).status().unwrap().code(), Some(42));
}

#[test]
fn deduplicates_throwing_cpp_wrappers_aliased_twice_in_one_import() {
    let work = Workspace::new("zeo-interop-cpp-alias");
    common::write_source(
        work.0.join("api.hpp"),
        "namespace demo { int base() noexcept { return 20; } int checked() { return 1; } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"cpp import native from "api.hpp" { demo::base as first_base; demo::base as second_base; demo::checked as first; demo::checked as second; }
fn main() -> i32 {
    unsafe {
        match native.first() {
            Result.Ok(a) => {
                match native.second() {
                    Result.Ok(b) => { return native.first_base() + native.second_base() + a + b; }
                    Result.Err(_) => { return 1; }
                }
            }
            Result.Err(_) => { return 2; }
        }
    }
}
"#,
    )
    .unwrap();
    let exe = work
        .0
        .join(format!("cpp-alias{}", std::env::consts::EXE_SUFFIX));
    let built = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .args(["--timings", "-o"])
        .arg(&exe)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&built.stderr).contains("requires libclang") {
        assert!(!built.status.success());
        return;
    }
    let counts = timing_counts(&built);
    assert_eq!(counts["cpp_adapter_objects_compiled"], 1);
    assert_eq!(Command::new(&exe).status().unwrap().code(), Some(42));
}

#[test]
fn binds_selected_cpp_members_and_releases_the_owner() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        #include <string>
        struct Counter {
            static constexpr int KIND = 4;
            static inline int released = 0;
            int value;
            Counter() : value(0) {}
            Counter(int n, int m) : value(n + m) {}
            Counter(const Counter&) = default;
            Counter(Counter&&) = default;
            Counter& operator=(const Counter&) = default;
            ~Counter() noexcept { ++released; }
            void advance(int n) noexcept { value += n; }
            int operator()() noexcept { return ++value; }
            explicit operator bool() const noexcept { return value != 0; }
            std::string unsupported() const { return {}; }
            int overloaded(int);
            int overloaded(double);
        };
        inline int release_count() noexcept { return Counter::released; }
    ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
cpp import api from "api.hpp" {
    Counter { new; advance; operator() as next; operator bool as ready; value; KIND; }
    release_count;
}
fn main() -> i32 {
    unsafe {
        match api.Counter() {
            Result.Ok(owner) => {
                var counter = move owner;
                api.Counter_set_value(&mut counter, 30);
                api.advance(&mut counter, 7);
                const value = api.Counter.next(&mut counter);
                const ready = api.Counter_ready(&counter);
                if api.Counter_value(&counter) != value { api.destroy(move counter); return 1; }
                api.destroy(move counter);
                if !ready || api.release_count() != 1 { return 2; }
                return value + api.Counter_KIND;
            }
            Result.Err(_) => { return 3; }
        }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn binds_selected_members_of_a_concrete_cpp_template() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        struct Unsupported {};
        template<class T> struct Box {
            Box(T n) : value(n) {}
            T get() const noexcept { return value; }
            int overloaded(int);
            int overloaded(double);
            Unsupported unsupported();
            T value;
        };
    ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
cpp import api from "api.hpp" { Box<int> { new; get; value; } }
fn main() -> i32 {
    unsafe {
        match api.Box_new(41) {
            Result.Ok(owner) => {
                var box = move owner;
                const current = api.get(&box);
                api.Box_set_value(&mut box, current + 1);
                const value = api.Box_value(&box);
                api.Box_release(move box);
                return value;
            }
            Result.Err(_) => { return 1; }
        }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn dispatches_cpp_virtual_methods_through_base_handles() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        struct Prefix { virtual int prefix() const noexcept { return -1; } };
        struct Base {
            virtual int read() const noexcept = 0;
            virtual int adjust(int n) & noexcept { return n; }
            virtual int adjust(double) const & noexcept { return -1; }
            virtual int defaulted(int n = 4) const noexcept { return n; }
            virtual int value() const noexcept { return -1; }
        };
        class Derived final : public Prefix, public Base {
            int read() const noexcept override { return 40; }
            int adjust(int n) & noexcept override { return n + 1; }
            int adjust(double) const & noexcept override { return 7; }
            int defaulted(int n) const noexcept override { return n + 5; }
            int value() const noexcept override { return 2; }
        };
        inline Base& instance() noexcept { static Derived derived; return derived; }
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
cpp import explicit from "api.hpp" {
    instance;
    Base {
        read;
        adjust(int) as adjust_int;
        adjust(double) const as adjust_float;
        defaulted() const;
    }
}
cpp import lazy from "api.hpp";
fn main() -> i32 {
    unsafe {
        var base = explicit.instance();
        if explicit.read(&base) != 40 { return 1; }
        if explicit.adjust_int(&mut base, 3) != 4 { return 2; }
        if explicit.adjust_float(&base, 1.0) != 7 { return 3; }
        match explicit.defaulted(&base) {
            Result.Ok(value) => { if value != 9 { return 4; } }
            Result.Err(_) => { return 5; }
        }
        var inferred = lazy.instance();
        return lazy.value(&inferred) + lazy.Base_read(&inferred);
    }
}
"#,
    )
    .unwrap();
    assert_cpp_check_emit_run(&work, &source);
}

#[test]
fn runs_implicit_cpp_class_templates_with_value_arguments() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        namespace demo {
        enum class Mode { On = 3 };
        template<class T, int N, bool Enabled = true, Mode M = Mode::On>
        struct Slot { T value; };
        template<class T, int N, bool Enabled = true, Mode M = Mode::On>
        struct Box {
            Box(Slot<T, N, Enabled, M> slot) noexcept : value(slot.value) {}
            virtual T read(int offset) const & noexcept {
                return value + offset + N + Enabled + static_cast<int>(M);
            }
            T read(double) const & noexcept { return 0; }
            T value;
        };
        }
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
cpp import api from "api.hpp" {
    value demo::Slot<int, -2> as Input;
    demo::Box<int, -2> as Box { new(demo::Slot<int, -2>); read(int) const; }
}
fn run() -> Result<i32, api.CppError> {
    unsafe {
        const box = try api.Box(api.Input { value: 39 });
        defer api.destroy(move box);
        return Result.Ok(api.read(&box, 1));
    }
}
fn main() -> i32 {
    match run() {
        Result.Ok(value) => { return value; }
        Result.Err(_) => { return 1; }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_check_emit_run(&work, &source);
}

#[test]
fn runs_cpp_class_template_with_all_default_arguments() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        "template<int N = 42> struct Box { int read() const noexcept { return N; } };\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"cpp import api from "api.hpp" { Box<> as Box { new; read; } }
fn main() -> i32 {
    unsafe {
        match api.Box() {
            Result.Ok(box) => {
                defer api.destroy(move box);
                return api.read(&box);
            }
            Result.Err(_) => { return 1; }
        }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_check_emit_run(&work, &source);
}

fn assert_cpp_check_emit_run(work: &Workspace, source: &std::path::Path) {
    let checked = common::zeo_bin().arg("check").arg(source).output().unwrap();
    if String::from_utf8_lossy(&checked.stderr).contains("requires libclang") {
        return;
    }
    success(&checked);
    let output = work.0.join("check.c");
    success(
        &common::zeo_bin()
            .arg("emit-c")
            .arg(source)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap(),
    );
    assert!(std::fs::read_dir(output).unwrap().any(|entry| {
        let entry = entry.unwrap();
        entry.path().extension().is_some_and(|ext| ext == "c")
            && entry.metadata().unwrap().len() > 0
    }));
    assert!(assert_cpp_run(work, source, 42));
}

#[test]
fn rejects_invalid_cpp_class_templates_and_abstract_construction_before_codegen() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        template<class T, int N> struct Box { int read() const; };
        struct Base {
            Base() = default;
            virtual int read() const = 0;
        private:
            virtual void hidden();
        };
        template<int N> struct Abstract : Base { int count() const; };
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    for (selection, message) in [
        ("Box<>;", "too few template arguments"),
        ("Box<,>;", "invalid concrete C++ template selection"),
        ("Box<int,>;", "invalid concrete C++ template selection"),
        ("Box<int;", "unclosed '<' in C++ name"),
        ("Box<int, double> { read; }", "non-type template parameter"),
        ("Box<int, (1 + 2)>;", "use a concrete type or constant"),
        ("Base { new; }", "cannot construct an abstract class"),
        ("Base { new(); }", "cannot construct an abstract class"),
        ("Base { hidden(); }", "must be public"),
        ("Abstract<1> { new; }", "cannot construct an abstract class"),
    ] {
        common::write_source(
            &source,
            format!("cpp import api from \"api.hpp\" {{\n    {selection}\n}}\nfn main() -> i32 {{ return 0; }}\n"),
        )
        .unwrap();
        let mut diagnostics = Vec::new();
        for command in ["check", "emit-c", "build"] {
            let mut invocation = common::zeo_bin();
            invocation.arg(command).arg(&source);
            if command != "check" {
                invocation.arg("-o").arg(work.0.join("out"));
            }
            let result = invocation.output().unwrap();
            let error = String::from_utf8(result.stderr).unwrap();
            if error.contains("requires libclang") {
                return;
            }
            assert!(!result.status.success(), "{command}: {selection}");
            assert!(
                error.contains("main.zeo:2:")
                    && error.contains(message)
                    && !error.contains(".cpp-generated.zeo")
                    && !error.contains("zeo-cpp-class-probe.cpp"),
                "{command}: {error}"
            );
            diagnostics.push(error);
        }
        assert!(diagnostics.windows(2).all(|pair| pair[0] == pair[1]));
        assert!(!work.0.join("out").exists());
    }
}

#[test]
fn calls_a_cpp_singleton_through_a_non_owning_handle() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir(work.0.join("src")).unwrap();
    let manifest = work.0.join("package.toml");
    common::write_source(
        &manifest,
        r"
manifest-version = 1
[package]
name = 'cpp-singleton'
version = '0.1.0'
source-root = 'src'
[cpp]
sources = ['src/singleton.cpp']
[targets.app]
kind = 'executable'
root-module = 'app'
",
    )
    .unwrap();
    std::fs::create_dir(work.0.join("src/app")).unwrap();
    common::write_source(
        work.0.join("src/app/api.hpp"),
        r"
        class Singleton {
            Singleton() = default;
            ~Singleton() noexcept = default;
            int value = 41;
        public:
            static Singleton& instance() { static Singleton singleton; return singleton; }
            int read() const noexcept { return value; }
            void increment() noexcept { ++value; }
        };
    ",
    )
    .unwrap();
    common::write_source(
        work.0.join("src/singleton.cpp"),
        r#"
        #include "app/api.hpp"
        extern "C" void* singleton_address() { return &Singleton::instance(); }
    "#,
    )
    .unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        r#"
cpp import api from "api.hpp" { Singleton { read; increment; } }
extern C fn singleton_address() -> RawPointer;
fn main() -> i32 {
    unsafe {
        var handle = api.Singleton { raw: singleton_address() };
        api.Singleton.increment(&mut handle);
        const alias = handle;
        return api.read(&alias);
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &manifest, 42);
}

#[test]
fn infers_only_the_cpp_class_members_used_by_zeo() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        struct Unsupported {};
        struct Counter {
            int value;
            Counter(int n) : value(n) {}
            int read() const noexcept { return value; }
            int overloaded(int);
            int overloaded(double);
            Unsupported unsupported();
        };
        struct Other {
            int read(int);
            int read(double);
        };
    ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    let program = r#"
cpp import api from "api.hpp";
fn main() -> i32 {
    unsafe {
        match api.Counter(42) {
            Result.Ok(owner) => {
                defer api.destroy(move owner);
                match api.Other() {
                    Result.Ok(other) => {
                        defer api.destroy(move other);
                        return api.read(&owner);
                    }
                    Result.Err(_) => { return 2; }
                }
            }
            Result.Err(_) => { return 1; }
        }
    }
}
"#;
    common::write_source(&source, program).unwrap();
    if !assert_cpp_run(&work, &source, 42) {
        return;
    }
    for (call, member) in [
        ("Counter.overloaded(&owner, 1)", "Counter::overloaded"),
        ("read(&other, 1)", "Other::read"),
    ] {
        common::write_source(&source, program.replace("read(&owner)", call)).unwrap();
        let output = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && diagnostic.contains("E0205") && diagnostic.contains(member),
            "{diagnostic}"
        );
    }
}

#[test]
fn infers_cpp_field_access_and_preserves_public_setters() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        class Private {
            int value = 0;
        public:
            void set_value(int n) noexcept { value = n + 1; }
            int read() const noexcept { return value; }
        };
        struct Public {
            int value = 0;
            void set_value(int n) noexcept { value = n + 2; }
        };
        struct Plain { int value = 0; int other = 0; };
        struct Const { const int value = 11; };
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
cpp import api from "api.hpp";
fn total() -> Result<i32, api.CppError> {
    unsafe {
        var first = try api.Private();
        defer api.destroy(move first);
        api.Private_set_value(&mut first, 5);
        var second = try api.Public();
        defer api.destroy(move second);
        api.Public.set_value(&mut second, 0);
        api.set_value(&mut second, 8);
        var third = try api.Plain();
        defer api.destroy(move third);
        api.set_value(&mut third, 10);
        api.Plain.set_other(&mut third, 5);
        const fourth = try api.Const();
        defer api.destroy(move fourth);
        return Result.Ok(api.read(&first) + api.value(&second) + api.value(&third) + api.Plain_other(&third) + api.value(&fourth));
    }
}
fn main() -> i32 {
    match total() {
        Result.Ok(value) => { return value; }
        Result.Err(_) => { return 1; }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn shares_cpp_raw_bindings_across_class_aliases() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        namespace demo {
        template<class T, class U = long long> struct Box {
            using result_type = U;
            Box(const T n, result_type m) : value(n), other(m) {}
            T get() const { return value; }
            U read() const noexcept { return other; }
            T value;
            U other;
        };
        }
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
cpp import api from "api.hpp" {
    demo::Box<unsigned int, long long> as B1 { new; get; read; value; }
    demo::Box<unsigned int, long long> as B2 { new; get; read; value; }
}
fn through_aliases() -> Result<i32, api.CppError> {
    unsafe {
        const first = try api.B1_new(20, 22);
        defer api.B1_release(move first);
        var second = try api.B2_new(19, 22);
        defer api.B2_release(move second);
        api.B2_set_value(&mut second, api.B1_value(&first) + 1);
        const first_value = try api.B1_get(&first);
        const second_value = try api.B2_get(&second);
        if first_value == 20 && second_value == 21 && api.B2_value(&second) == 21
            && api.B1_read(&first) == 22 && api.B2_read(&second) == 22 {
            return Result.Ok(42);
        }
        return Result.Ok(2);
    }
}
fn main() -> i32 {
    match through_aliases() {
        Result.Ok(value) => { return value; }
        Result.Err(_) => { return 1; }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn validates_cpp_class_operations_before_native_compilation() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        struct ImplicitlyDeleted {
            int& value;
            int read() const noexcept { return value; }
        };
        struct AmbiguousConstructor {
            AmbiguousConstructor();
            AmbiguousConstructor(int = 1);
        };
        struct AmbiguousCall {
            int operator()() const;
            int operator()(int = 1) const;
        };
        struct AmbiguousPrivateCall {
            int operator()() const;
        private:
            int operator()(int = 1) const;
        };
        template<int N> struct DepBitfield { unsigned bits : N; };
        struct Throwing { ~Throwing() noexcept(false); };
        struct Deleted { ~Deleted() = delete; };
        class Private { ~Private() = default; };
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    for (selection, message) in [
        ("ImplicitlyDeleted { new; }", "ImplicitlyDeleted::new"),
        ("AmbiguousConstructor { new; }", "AmbiguousConstructor::new"),
        (
            "AmbiguousCall { operator() as call; }",
            "operator()' is overloaded",
        ),
        (
            "AmbiguousPrivateCall { operator() as call; }",
            "operator()' is overloaded",
        ),
        ("DepBitfield<2> { bits; }", "bit-field"),
        ("Throwing { new; }", "Throwing::~"),
        ("Deleted { new; }", "Deleted::~"),
        ("Private { new; }", "Private::~"),
    ] {
        common::write_source(
            &source,
            format!("cpp import api from \"api.hpp\" {{ {selection} }}\nfn main() -> i32 {{ return 0; }}\n"),
        )
        .unwrap();
        for command in ["check", "emit-c", "build"] {
            let mut zeo = common::zeo_bin();
            zeo.arg(command).arg(&source);
            if command != "check" {
                zeo.arg("-o").arg(work.0.join(command));
            }
            let output = zeo.output().unwrap();
            let diagnostic = String::from_utf8_lossy(&output.stderr);
            if diagnostic.contains("requires libclang") {
                assert!(!output.status.success());
                return;
            }
            assert!(
                !output.status.success()
                    && diagnostic.contains("E0205")
                    && diagnostic.contains(message),
                "{command} {selection}: {diagnostic}"
            );
        }
    }
    common::write_source(
        &source,
        "cpp import api from \"api.hpp\" { ImplicitlyDeleted; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    assert_cpp_run(&work, &source, 0);
}

#[test]
fn reports_cpp_member_and_export_collisions_at_user_tokens() {
    let work = Workspace::new("zeo-interop");
    common::write_source(
        work.0.join("api.hpp"),
        r"
        struct Foo {
            int get() const noexcept;
            int other() const noexcept;
            int bar_baz() const noexcept;
            void set_value(int) noexcept;
            int value;
            static constexpr int KIND = 1;
        };
        struct Foo_bar { int baz() const noexcept; };
        int function() noexcept;
        constexpr int answer = 42;
        ",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    for (selection, duplicate, message) in [
        (
            "Foo { get; get; }",
            "get;",
            "duplicate C++ member selection",
        ),
        (
            "Foo { get as a; get as b; }",
            "get as b",
            "duplicate C++ member selection",
        ),
        (
            "Foo { new; new; }",
            "new;",
            "duplicate C++ member selection",
        ),
        (
            "Foo { value; value; }",
            "value;",
            "duplicate C++ member selection",
        ),
        (
            "Foo { KIND; KIND; }",
            "KIND;",
            "duplicate C++ member selection",
        ),
        ("Foo { get as item; other as item; }", "item;", "Foo_item"),
        ("Foo { value; get as value; }", "value;", "Foo_value"),
        ("Foo { get as value; value; }", "value;", "Foo_value"),
        ("Foo { value; set_value; }", "set_value;", "Foo_set_value"),
        ("Foo { new; get as release; }", "release;", "Foo_release"),
        ("Foo { new; get as new; }", "new;", "Foo_new"),
        ("Foo { get as x; set_value as x; }", "x;", "Foo_x"),
        ("Foo { KIND as x; other as x; }", "x;", "Foo_x"),
        (
            "Foo { new; bar_baz; } Foo_bar { new; baz; }",
            "baz;",
            "Foo_bar_baz",
        ),
        (
            "Foo as Box { new; } Foo_bar as Box { new; }",
            "Box {",
            "Box",
        ),
        ("Foo { get; } answer as Foo_get;", "Foo_get;", "Foo_get"),
        (
            "function as Foo_value; Foo { value; }",
            "value;",
            "Foo_value",
        ),
        (
            "Foo { get; } Foo::value as x; Foo::value as x;",
            "x;",
            "Foo_x",
        ),
    ] {
        let import = format!("cpp import api from \"api.hpp\" {{ {selection} }}");
        let column = import.rfind(duplicate).unwrap() + 1;
        common::write_source(
            &source,
            format!("{import}\nfn main() -> i32 {{ return 0; }}\n"),
        )
        .unwrap();
        let output = common::zeo_bin()
            .arg("check")
            .arg(&source)
            .output()
            .unwrap();
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        if diagnostic.contains("requires libclang") {
            assert!(!output.status.success());
            return;
        }
        assert!(
            !output.status.success()
                && diagnostic.contains("E0202")
                && diagnostic.contains(message)
                && diagnostic.contains(&format!("main.zeo:1:{column}:"))
                && !diagnostic.contains(".cpp-generated.zeo")
                && !diagnostic.contains("raw_"),
            "{selection}: {diagnostic}"
        );
    }
}

fn assert_cpp_run(work: &Workspace, source: &std::path::Path, code: i32) -> bool {
    let executable = work
        .0
        .join(format!("selected-cpp{}", std::env::consts::EXE_SUFFIX));
    let mut command = common::zeo_bin();
    command.arg("build").arg(source);
    if source
        .extension()
        .is_some_and(|extension| extension == "toml")
    {
        command.args(["--target", "app"]);
    }
    let result = command.arg("-o").arg(&executable).output().unwrap();
    if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
        assert!(!result.status.success());
        return false;
    }
    success(&result);
    assert_eq!(
        Command::new(&executable).status().unwrap().code(),
        Some(code)
    );
    true
}

#[test]
fn round_trips_cpp_value_abi_and_handle_ownership() {
    let work = Workspace::new("zeo-cpp-value-abi");
    common::write_source(
        work.0.join("api.hpp"),
        r#"
#include <string_view>
namespace demo {
    struct Context;
    inline Context* context() noexcept { return nullptr; }
    inline const void* identity(const void* pointer) noexcept { return pointer; }
    inline int number = 7;
    inline int& number_ref() noexcept { return number; }
    inline int read_number(const int& value) noexcept { return value; }

    enum Flag : signed char { Negative = -3 };
    enum class Mode : unsigned short { Ready = 50000 };
    inline Flag flag(Flag flag) noexcept { return flag; }
    inline Mode mode(Mode mode) noexcept { return mode; }

    struct Vec {
        float x, y;
        constexpr Vec(float x, float y) : x(x), y(y) {}
    };
    struct Viewport { Vec size; Mode mode; };
    inline Viewport update(const Viewport& viewport, Vec size) noexcept {
        return {size, viewport.mode};
    }

    struct IO {
        Viewport viewport{{1, 2}, Mode::Ready};
        const char* filename = "before";
        Mode current = Mode::Ready;
        std::string_view title = "before";
    };
    using IOAlias = IO;
    inline IOAlias& get_io() noexcept { static IO io; return io; }
    inline const char* filename() noexcept { return "after"; }
    inline unsigned read_title(const IOAlias& io) noexcept {
        return static_cast<unsigned>(io.title.size());
    }
    inline void reset(IOAlias& io) noexcept { io.title = {}; }

    class Counter {
        int value;
    public:
        explicit Counter(int initial) noexcept : value(initial) {}
        int get() const noexcept { return value; }
    };
    inline Counter make_counter(int initial) noexcept { return Counter(initial); }
    inline const Counter& borrow_counter(const Counter& counter) noexcept { return counter; }

    inline unsigned text_length(const std::string_view& text) noexcept {
        return static_cast<unsigned>(text.size());
    }
    inline std::string_view text() { return std::string_view("a\0b", 3); }
}
"#,
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    common::write_source(
        &source,
        r#"
use intrinsic;
cpp import api from "api.hpp" {
    demo::get_io;
    demo::make_counter;
    demo::borrow_counter;
    demo::IO as Settings { viewport; filename; current; title; }
    demo::Counter as Owner { new; get; }
    demo::context;
    demo::identity;
    demo::number_ref;
    demo::read_number;
    demo::Flag::Negative as negative;
    demo::Mode::Ready as ready;
    demo::flag;
    demo::mode;
    demo::update;
    value demo::Vec as Point;
    demo::filename;
    demo::read_title;
    demo::reset;
    demo::text_length;
    demo::text;
}
fn run() -> Result<i32, api.CppError> {
    unsafe {
        if intrinsic.mem.raw_addr(api.identity(api.context())) != 0 { return Result.Ok(1); }
        if api.read_number(api.number_ref()) != 7 { return Result.Ok(2); }
        if api.flag(api.negative) != -3 || api.mode(api.ready) != 50000 { return Result.Ok(3); }

        var io = api.get_io();
        const point = api.Point { x: 14.0, y: 28.0 };
        const viewport = api.update(api.Settings_viewport(&io), point);
        api.Settings_set_viewport(&mut io, viewport);
        const changed = api.Settings_viewport(&io);
        if changed.size.x != 14.0 || changed.size.y != 28.0 || changed.mode != api.ready {
            return Result.Ok(4);
        }
        api.Settings_set_filename(&mut io, api.filename());
        if intrinsic.mem.raw_addr(api.Settings_filename(&io)) != intrinsic.mem.raw_addr(api.filename()) {
            return Result.Ok(5);
        }
        api.Settings_set_current(&mut io, 12);
        if api.Settings_current(&io) != 12 { return Result.Ok(6); }

        api.Settings_set_title(&mut io, "a\0b");
        const title: api.CppStringView = api.Settings_title(&io);
        if title.len != 3 || api.read_title(&io) != 3 { return Result.Ok(7); }
        api.reset(&mut io);
        api.Settings_set_title(&mut io, "");
        if api.Settings_title(&io).len != 0 || api.read_title(&io) != 0 {
            return Result.Ok(8);
        }
        if api.text_length("") != 0 || api.text_length("a\0b") != 3 {
            return Result.Ok(9);
        }
        const text = try api.text();
        if text.len != 3 || intrinsic.mem.raw_addr(text.data) == 0 { return Result.Ok(10); }

        const counter = try api.make_counter(42);
        defer api.Owner_release(move counter);
        if intrinsic.mem.raw_addr(api.borrow_counter(&counter)) == 0 { return Result.Ok(11); }
        return Result.Ok(api.Owner_get(&counter));
    }
}
fn main() -> i32 {
    match run() {
        Result.Ok(value) => { return value; }
        Result.Err(_) => { return 99; }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn handles_cpp_view_named_string_view_function_without_shadowing() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.hpp");
    let source = work.0.join("main.zeo");
    common::write_source(
        &header,
        r#"#pragma once
#include <string_view>

inline std::string_view view() noexcept { return "hello"; }

struct Thrower {
    std::string_view view(int p0) const {
        return p0 > 0 ? "world!" : "";
    }
};

namespace throwing {
inline std::string_view view() {
    return "1234567890123456789012345678901";
}
}
"#,
    )
    .unwrap();
    common::write_source(
        &source,
        r#"cpp import api from "api.hpp" {
    view;
    Thrower { new; view; }
    throwing::view as throwing_view;
}

fn run() -> Result<i32, api.CppError> {
    unsafe {
        const a = api.view();
        var t = try api.Thrower();
        defer api.destroy(move t);
        const b = try api.Thrower.view(&t, 1);
        const c = try api.throwing_view();
        if a.len == 5 && b.len == 6 && c.len == 31 {
            return Result.Ok(42);
        }
        return Result.Ok(3);
    }
}

fn main() -> i32 {
    match run() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 1; }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn constructs_immobile_cpp_owned_return_via_copy_elision() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.hpp");
    let source = work.0.join("main.zeo");
    common::write_source(
        &header,
        r"#pragma once

struct Immobile {
    int v;
    explicit Immobile(int x) noexcept : v(x) {}
    Immobile(const Immobile&) = delete;
    Immobile(Immobile&&) = delete;
    Immobile& operator=(const Immobile&) = delete;
    Immobile& operator=(Immobile&&) = delete;
    int get() const noexcept { return v; }
};

inline Immobile make_immobile() noexcept { return Immobile(42); }
",
    )
    .unwrap();
    common::write_source(
        &source,
        r#"cpp import api from "api.hpp" {
    Immobile { new; get; }
    make_immobile;
}

fn run() -> Result<i32, api.CppError> {
    unsafe {
        var item = try api.make_immobile();
        defer api.destroy(move item);
        return Result.Ok(api.get(&item));
    }
}

fn main() -> i32 {
    match run() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 1; }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn rejects_anonymous_union_and_struct_members_in_value_structs() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.hpp");
    let source = work.0.join("main.zeo");
    common::write_source(
        &header,
        r"#pragma once
struct TailAnonUnion {
    long long x;
    char tag;
    union {
        char a;
        short b;
    };
};

struct InteriorAnonUnion {
    char tag;
    union {
        char a;
        char b;
    };
    long long x;
};

struct TailAnonStruct {
    long long x;
    char tag;
    struct {
        char a;
        char b;
    };
};

template <typename T>
struct TmplAnonUnion {
    T x;
    char tag;
    union {
        char a;
        short b;
    };
};
",
    )
    .unwrap();
    for selection in [
        "value TailAnonUnion;",
        "value InteriorAnonUnion;",
        "value TailAnonStruct;",
        "value TmplAnonUnion<long long> as TmplAnon;",
    ] {
        common::write_source(
            &source,
            format!("cpp import api from \"api.hpp\" {{\n    {selection}\n}}\nfn main() -> i32 {{ return 0; }}\n"),
        )
        .unwrap();
        for command in ["check", "emit-c", "build"] {
            let mut invocation = common::zeo_bin();
            invocation.arg(command).arg(&source);
            if command != "check" {
                invocation.arg("-o").arg(work.0.join("out"));
            }
            let result = invocation.output().unwrap();
            let error = String::from_utf8_lossy(&result.stderr);
            if error.contains("requires libclang") {
                return;
            }
            assert!(!result.status.success(), "{command}: {selection}");
            assert!(error.contains("E0205"), "{command}: {error}");
            assert!(
                error.contains("main.zeo:2:") && !error.contains(".cpp-generated.zeo"),
                "{command}: {error}"
            );
        }
    }
}

#[test]
fn materializes_inferred_cpp_value_struct_literals_and_annotations() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.hpp");
    let source = work.0.join("main.zeo");
    common::write_source(
        &header,
        r"#pragma once
struct Point {
    int x;
    int y;
};

inline Point add_pt(Point a, Point b) noexcept {
    return Point{a.x + b.x, a.y + b.y};
}
",
    )
    .unwrap();
    common::write_source(
        &source,
        r#"cpp import api from "api.hpp";

fn main() -> i32 {
    const a = api.Point { x: 10, y: 12 };
    const origin: api.Point = api.Point { x: 0, y: 0 };
    unsafe {
        const b: api.Point = api.add_pt(a, api.add_pt(origin, api.Point { x: 11, y: 9 }));
        return b.x + b.y;
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);
}

#[test]
fn falls_back_on_const_ref_and_defers_lazy_methods_with_keyword_value_fields() {
    let work = Workspace::new("zeo-interop");
    let header = work.0.join("api.hpp");
    let source = work.0.join("main.zeo");
    common::write_source(
        &header,
        r"#pragma once
struct BadKw {
    int type;
};

inline int read_bad_kw(const BadKw& ref) noexcept {
    return ref.type;
}

inline const BadKw& get_bad_kw() noexcept {
    static BadKw val{21};
    return val;
}
",
    )
    .unwrap();
    common::write_source(
        &source,
        r#"cpp import api from "api.hpp" {
    read_bad_kw;
    get_bad_kw;
}

fn main() -> i32 {
    unsafe {
        const ptr = api.get_bad_kw();
        return api.read_bad_kw(ptr) * 2;
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &source, 42);

    let lazy_header = work.0.join("lazy.hpp");
    let lazy_source = work.0.join("lazy.zeo");
    common::write_source(
        &lazy_header,
        r"#pragma once
struct BadKw {
    int type;
};

class Good {
    int val;
public:
    explicit Good(int v) noexcept : val(v) {}
    ~Good() noexcept {}
    int read() const noexcept { return val; }
};

struct Other {
    int x = 0;
    int read(BadKw b) const noexcept { return b.type; }
};
",
    )
    .unwrap();
    common::write_source(
        &lazy_source,
        r#"cpp import api from "lazy.hpp";

fn run() -> Result<i32, api.CppError> {
    unsafe {
        var g = try api.Good(42);
        defer api.destroy(move g);
        var o = try api.Other();
        defer api.destroy(move o);
        return Result.Ok(api.read(&g));
    }
}

fn main() -> i32 {
    match run() {
        Result.Ok(code) => { return code; }
        Result.Err(_) => { return 1; }
    }
}
"#,
    )
    .unwrap();
    assert_cpp_run(&work, &lazy_source, 42);
}

#[test]
fn rejects_invalid_cpp_value_abis_at_the_selection_in_every_mode() {
    let work = Workspace::new("zeo-cpp-value-errors");
    common::write_source(
        work.0.join("api.hpp"),
        r"
struct Bad {
public:
    int first;
private:
    int second;
};
inline Bad take(Bad value) noexcept { return value; }
struct Packed { alignas(16) int value; };
inline void function_pointer(void (*fn)()) noexcept {}
inline void member_pointer(int Bad::* ptr) noexcept {}
inline void rvalue_ref(int&& value) noexcept {}
",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    for (selection, expected) in [
        ("value Bad", "standard-layout"),
        ("take", "standard-layout"),
        ("value Packed", "C field layout"),
        ("function_pointer", "unsupported C++ type"),
        ("member_pointer", "unsupported C++ type"),
        ("rvalue_ref", "unsupported C++ type"),
    ] {
        common::write_source(
            &source,
            format!("cpp import api from \"api.hpp\" {{\n    {selection};\n}}\nfn main() -> i32 {{ return 0; }}"),
        )
        .unwrap();
        for command in ["check", "emit-c", "build"] {
            let mut invocation = common::zeo_bin();
            invocation.arg(command).arg(&source);
            if command != "check" {
                invocation.arg("-o").arg(work.0.join("out"));
            }
            let result = invocation.output().unwrap();
            let error = String::from_utf8_lossy(&result.stderr);
            if error.contains("requires libclang") {
                return;
            }
            assert!(!result.status.success(), "{command}: {selection}");
            assert!(
                error.contains("E0205") && error.contains(expected),
                "{command}: {error}"
            );
            assert!(
                error.contains("main.zeo:2:") && !error.contains(".cpp-generated.zeo"),
                "{command}: {error}"
            );
        }
    }
}
