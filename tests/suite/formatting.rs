use crate::common;
use common::Workspace;
use std::process::Command;
#[test]
fn formats_a_package_without_changing_program_behavior() {
    let trial = Workspace::new("zeo-fmt-test");
    assert!(trial.zeo(&["init"]).status.success());
    let manifest = trial.0.join("package.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let dependencies = text.find("[dependencies]\n").unwrap();
    let targets = text.find("[targets.app]").unwrap();
    std::fs::write(
        &manifest,
        format!("{}{}", &text[..dependencies], &text[targets..]),
    )
    .unwrap();
    let main = trial.0.join("src/app/main.zeo");
    let math = trial.0.join("src/app/math/answer.zeo");
    let source = "// Keep this comment  \nuse app.math as math;\n\nfn main() -> i32 {\n\tif math.answer() == 42 {  \n\t\treturn 0;\n\t}\n\treturn 1;\n}\n";
    std::fs::write(&main, source).unwrap();
    std::fs::write(&math, "pub fn answer() -> i32 {\n\treturn 42;  \n}\n").unwrap();

    let check = trial.zeo(&["fmt", "--check"]);
    assert!(!check.status.success());
    assert_eq!(std::fs::read_to_string(&main).unwrap(), source);
    assert!(String::from_utf8_lossy(&check.stdout).contains("main.zeo"));
    assert!(String::from_utf8_lossy(&check.stdout).contains("answer.zeo"));

    assert!(trial.zeo(&["fmt"]).status.success());
    let formatted = std::fs::read_to_string(&main).unwrap();
    assert!(formatted.contains("// Keep this comment\n"));
    assert!(formatted.contains("    if math.answer() == 42 {\n"));
    assert!(!formatted.contains('\t'));
    assert!(trial.zeo(&["fmt", "--check"]).status.success());
    assert!(trial.zeo(&["fmt"]).status.success());
    assert_eq!(std::fs::read_to_string(&main).unwrap(), formatted);

    let executable = trial.0.join(if cfg!(windows) {
        "build/app.exe"
    } else {
        "build/app"
    });
    let build = common::zeo_bin()
        .current_dir(&trial.0)
        .arg("build")
        .arg("package.toml")
        .arg("-o")
        .arg(&executable)
        .args(["--target", "app", "--profile", "iteration"])
        .output()
        .unwrap();
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));
}

#[test]
fn preserves_crlf_and_comments_in_a_direct_file() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("one.zeo");
    std::fs::write(
        &source,
        "/* keep block */\r\nfn main() -> i32 {\r\n\treturn 0;  \r\n}\r\n",
    )
    .unwrap();
    let format = trial.zeo(&["fmt", "one.zeo"]);
    assert!(
        format.status.success(),
        "{}",
        String::from_utf8_lossy(&format.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "/* keep block */\r\nfn main() -> i32 {\r\n    return 0;\r\n}\r\n"
    );
}

#[test]
fn formats_named_test_declarations() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("named.zeo");
    std::fs::write(
        &source,
        "use testing;\ntest \"one\" {\n\ttry testing.expect(true);  \n}\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "named.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(source).unwrap(),
        "use testing;\n\ntest \"one\" {\n    try testing.expect(true);\n}\n"
    );
}

#[test]
fn formats_cpp_imports_without_silently_accepting_unbound_calls() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("cpp.zeo");
    std::fs::write(trial.0.join("math.hpp"), "").unwrap();
    std::fs::write(
        &source,
        "cpp import math from \"math.hpp\" { demo::Accumulator; std::vector<int32_t> as IntVector; demo::Box { read<demo::Number>( ) const as read_number; } macro DEMO_COUNT as count; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "cpp.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(
        formatted.contains("cpp import math from \"math.hpp\" {\n    demo::Accumulator;\n"),
        "{formatted}"
    );
    assert!(
        formatted.contains("std::vector<int32_t> as IntVector;\n"),
        "{formatted}"
    );
    assert!(
        formatted
            .contains("    demo::Box {\n        read<demo::Number>() const as read_number;\n    }"),
        "{formatted}"
    );
    assert!(
        formatted.contains("macro DEMO_COUNT as count;"),
        "{formatted}"
    );
    assert!(trial.zeo(&["fmt", "--check", "cpp.zeo"]).status.success());
    let result = trial.zeo(&["check", "cpp.zeo"]);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(
        error.contains("requires libclang") || error.contains("not found or is unsupported"),
        "{error}"
    );
    std::fs::write(
        &source,
        "cpp import math from \"math.hpp\";\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    assert!(trial.zeo(&["fmt", "cpp.zeo"]).status.success());
    assert!(
        std::fs::read_to_string(&source)
            .unwrap()
            .starts_with("cpp import math from \"math.hpp\";")
    );
}

#[test]
fn locates_cpp_headers_before_importing_declarations() {
    let trial = Workspace::new("zeo-fmt-test");
    std::fs::write(
        trial.0.join("cpp.zeo"),
        "cpp import math from \"missing.hpp\" { demo::answer; }",
    )
    .unwrap();
    let result = trial.zeo(&["check", "cpp.zeo"]);
    assert!(!result.status.success());
    let error = String::from_utf8_lossy(&result.stderr);
    assert!(error.contains("missing.hpp"), "{error}");
    assert!(error.contains("cpp.zeo:1"), "{error}");
}

#[test]
fn formats_nested_cpp_member_selections_idempotently() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("members.zeo");
    std::fs::write(
        &source,
        "cpp /* native */ import api from \"api.hpp\" { demo::Box<unsigned int, double> as Box { new; operator() as next; operator[] as get; operator<=> as compare; operator, as comma; operator bool as ready; value; } value demo::Point as Point; value; value as item; value { size; } demo::answer; }\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "members.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        concat!(
            "cpp /* native */ import api from \"api.hpp\" {\n",
            "    demo::Box<unsigned int, double> as Box {\n",
            "        new;\n",
            "        operator() as next;\n",
            "        operator[] as get;\n",
            "        operator<=> as compare;\n",
            "        operator, as comma;\n",
            "        operator bool as ready;\n",
            "        value;\n",
            "    }\n",
            "    value demo::Point as Point;\n",
            "    value;\n",
            "    value as item;\n",
            "    value {\n",
            "        size;\n",
            "    }\n",
            "    demo::answer;\n",
            "}\n",
        )
    );
    assert!(
        trial
            .zeo(&["fmt", "--check", "members.zeo"])
            .status
            .success()
    );
}

#[test]
fn formats_cpp_signatures_idempotently() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("overloads.zeo");
    std::fs::write(
        &source,
        "cpp import api from \"api.hpp\" { find ( const ns :: Box< ns::Box<ns::Box<int>>> * , unsigned long &, int [2] )as test_find; View { operator() as implicit; operator() ( )const as zero; operator()(int) as one; at(void); } ns :: Sized<int, - 2, true> as Sized { read ( ns::Sized<int, + 3> )const; } ns :: Default<> as Default; }\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "overloads.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        concat!(
            "cpp import api from \"api.hpp\" {\n",
            "    find(const ns::Box<ns::Box<ns::Box<int>>>*, unsigned long&, int[2]) as test_find;\n",
            "    View {\n",
            "        operator() as implicit;\n",
            "        operator()() const as zero;\n",
            "        operator()(int) as one;\n",
            "        at(void);\n",
            "    }\n",
            "    ns::Sized<int, -2, true> as Sized {\n",
            "        read(ns::Sized<int, +3>) const;\n",
            "    }\n",
            "    ns::Default<> as Default;\n",
            "}\n",
        )
    );
    assert!(
        trial
            .zeo(&["fmt", "--check", "overloads.zeo"])
            .status
            .success()
    );
}

#[test]
fn rejects_malformed_cpp_imports_at_the_declaration() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("invalid.zeo");
    for (text, expected) in [
        (
            "cpp import math from math.hpp { demo::Accumulator; }",
            "quoted header",
        ),
        (
            "cpp import math from \"math.hpp\" {}",
            "at least one declaration",
        ),
        (
            "cpp import math from \"math.hpp\" { std::vector<i32; }",
            "unclosed '<'",
        ),
        (
            "cpp import math from \"math.hpp\" { demo::::Accumulator; }",
            "invalid C++ namespace separator",
        ),
        (
            "cpp import math from \"math.hpp\" { Counter {} }",
            "C++ class selection block must list at least one member",
        ),
        (
            "cpp import math from \"math.hpp\" { macro COUNT { value; } }",
            "C++ macro selection cannot list class members",
        ),
        (
            "cpp import math from \"math.hpp\" { value Point { x; } }",
            "C++ value selection cannot list class members",
        ),
        (
            "cpp import math from \"math.hpp\" { macro value Point; }",
            "C++ value selection cannot be combined with macro",
        ),
        (
            "cpp import math from \"math.hpp\" { value macro Point; }",
            "C++ value selection cannot be combined with macro",
        ),
        (
            "cpp import math from \"math.hpp\" { Counter { operator+; } }",
            "C++ operator selection requires an alias",
        ),
        (
            "cpp import math from \"math.hpp\" { f(int,); }",
            "expected a C++ parameter type",
        ),
        (
            "cpp import math from \"math.hpp\" { f(, int); }",
            "expected a C++ parameter type",
        ),
        (
            "cpp import math from \"math.hpp\" { f(Owner<int); }",
            "expected a C++ parameter type",
        ),
        (
            "cpp import math from \"math.hpp\" { macro FLAG(); }",
            "signatures can only select functions",
        ),
        (
            "cpp import math from \"math.hpp\" { value Point(); }",
            "signatures can only select functions",
        ),
        (
            "cpp import math from \"math.hpp\" { Counter() { new; } }",
            "signatures can only select functions",
        ),
        (
            "cpp import math from \"math.hpp\" { f() const; }",
            "free function selections cannot specify const",
        ),
        (
            "cpp import math from \"math.hpp\" { Counter { new() const; } }",
            "constructors cannot specify const",
        ),
    ] {
        std::fs::write(&source, text).unwrap();
        let result = trial.zeo(&["check", "invalid.zeo"]);
        assert!(!result.status.success());
        let diagnostic = String::from_utf8_lossy(&result.stderr);
        assert!(diagnostic.contains(expected), "{diagnostic}");
        assert!(diagnostic.contains("invalid.zeo:1:"), "{diagnostic}");
        assert!(diagnostic.contains("E0001"), "{diagnostic}");
    }
}

#[test]
fn formats_wrapped_lists_records_and_match_arms() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("layout.zeo");
    std::fs::write(
        &source,
        "struct Reply { code: i32, length: usize }\nfn choose(first: i32, second: i32, third: i32, fourth: i32, fifth: i32, sixth: i32, seventh: i32) -> i32 { match first { Result.Ok(value) => { return value; } Result.Err(error) => { const fallback = second; return fallback; } } }\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "layout.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(
        formatted.contains("struct Reply {\n    code: i32,\n    length: usize,\n}"),
        "{formatted}"
    );
    assert!(formatted.contains("fn choose(\n    first: i32,\n"));
    assert!(formatted.contains("    seventh: i32,\n) -> i32 {"));
    assert!(formatted.contains("Result.Ok(value) => { return value; }"));
    assert!(formatted.contains("Result.Err(error) => {\n"));
    assert!(
        trial
            .zeo(&["fmt", "--check", "layout.zeo"])
            .status
            .success()
    );
}

#[test]
fn keeps_comments_and_indents_code_after_them() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("comments.zeo");
    std::fs::write(&source, "fn main() -> i32 { // keep this\nreturn 0; }\n").unwrap();
    let result = trial.zeo(&["fmt", "comments.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        "fn main() -> i32 { // keep this\n    return 0;\n}\n"
    );
    assert!(
        trial
            .zeo(&["fmt", "comments.zeo", "--check"])
            .status
            .success()
    );
}

#[test]
fn keeps_array_types_inline_and_wraps_long_record_values() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("records.zeo");
    std::fs::write(
        &source,
        "struct Wide { first: usize, second: usize, third: usize, fourth: usize }\nfn make() -> Wide { var slots: [u8; 256] = [0; 256]; return Wide { first: 123456789, second: 123456789, third: 123456789, fourth: 123456789 }; }\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "records.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(
        formatted.contains("var slots: [u8; 256] = [0; 256];"),
        "{formatted}"
    );
    assert!(formatted.contains("return Wide {\n"), "{formatted}");
    assert!(
        formatted.contains("        fourth: 123456789,\n    };"),
        "{formatted}"
    );
    assert!(
        trial
            .zeo(&["fmt", "records.zeo", "--check"])
            .status
            .success()
    );
}

#[test]
fn wraps_a_signature_whose_result_was_on_the_next_line() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("signature.zeo");
    std::fs::write(
        &source,
        "fn compute(first: i32, second: i32, third: i32, fourth: i32, fifth: i32)\n    -> Result<(i32, i32, i32, i32, i32), i32> { return Result.Ok((first, second, third, fourth, fifth)); }\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "signature.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(formatted.starts_with("fn compute(\n"), "{formatted}");
    assert!(
        trial
            .zeo(&["fmt", "signature.zeo", "--check"])
            .status
            .success()
    );
}

#[test]
fn keeps_specialization_and_keyword_parentheses_together() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("spacing.zeo");
    std::fs::write(
        &source,
        "fn value<'a>(ptr: &'a mut i32) -> i32 { const copy = core.num.assert_exact::<i32>(1); return (*ptr) + copy; }\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "spacing.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(formatted.contains("assert_exact::<i32>(1)"), "{formatted}");
    assert!(formatted.contains("return (*ptr) + copy;"), "{formatted}");
    assert!(
        trial
            .zeo(&["fmt", "spacing.zeo", "--check"])
            .status
            .success()
    );
}

#[test]
fn preserves_byte_character_literals() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("bytes.zeo");
    std::fs::write(
        &source,
        "fn main() -> i32 {\n\tconst slash: u8 = b'/';  \n\treturn 0;\n}\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "bytes.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(source).unwrap(),
        "fn main() -> i32 {\n    const slash: u8 = b'/';\n    return 0;\n}\n"
    );
}

#[test]
fn formats_comptime_if_chains_idempotently() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("comptime_if.zeo");
    std::fs::write(
        &source,
        "fn main() -> i32 {\n\tconst x = comptime if intrinsic.comptime.is_host() { 1 } else if false { 2 } else comptime if false { 3 } else { 4 };\n\tcomptime if intrinsic.comptime.is_wasm() {\n\t\treturn 99;\n\t} else {\n\t\treturn x;\n\t}\n}\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "comptime_if.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(
        formatted.contains("comptime if intrinsic.comptime.is_host()"),
        "{formatted}"
    );
    assert!(formatted.contains("else comptime if false"), "{formatted}");
    assert!(
        trial
            .zeo(&["fmt", "comptime_if.zeo", "--check"])
            .status
            .success()
    );
    assert!(trial.zeo(&["fmt", "comptime_if.zeo"]).status.success());
    assert_eq!(std::fs::read_to_string(&source).unwrap(), formatted);
}

#[test]
fn formats_bare_struct_literals_tuple_structs_and_generic_blocks_idempotently() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("structs.zeo");
    std::fs::write(
        &source,
        "pub struct Port(private u16);\nstruct Point { x: i32, y: i32 }\nfn build_pair(flag: bool) -> Result<i32, i32> { return Result.Ok(1); }\nfn use_literals(r: i32, x: i32, y: i32) -> Point {\n\tconst p = Point { x, y };\n\tconst sum = Point { x: 1, y: 2 } + Point { x: 3, y: 4 };\n\tmatch r {\n\t\tReading.Point { x, y } => Point { x, y },\n\t\t_ => p,\n\t}\n\treturn sum;\n}\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "structs.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(
        formatted.contains("pub struct Port(private u16);"),
        "{formatted}"
    );
    assert!(
        formatted.contains("const p = Point { x, y };"),
        "{formatted}"
    );
    assert!(
        formatted.contains("const sum = Point { x: 1, y: 2 } + Point { x: 3, y: 4 };"),
        "{formatted}"
    );
    assert!(
        formatted.contains("Reading.Point { x, y } => Point { x, y },"),
        "{formatted}"
    );
    assert!(
        formatted.contains("fn build_pair(flag: bool) -> Result<i32, i32> {\n"),
        "{formatted}"
    );
    assert!(
        trial
            .zeo(&["fmt", "structs.zeo", "--check"])
            .status
            .success()
    );
    assert!(trial.zeo(&["fmt", "structs.zeo"]).status.success());
    assert_eq!(std::fs::read_to_string(&source).unwrap(), formatted);
}

#[test]
fn formats_transparent_derive_and_ord_impls_idempotently() {
    let trial = Workspace::new("zeo-fmt-test");
    let source = trial.0.join("transparent_derive.zeo");
    std::fs::write(
        &source,
        "pub repr( transparent ) derive( Eq , Ord ) struct Port(private u16);\nderive(Eq, Ord) enum Alg { Sha256, Blake3 }\nstruct Num(pub i32);\nimpl Eq for Num {\nfn eq(left: &Self, right: &Self) -> bool { return left.0 == right.0; }\n}\nimpl Ord for Num {\nfn cmp(left: &Self, right: &Self) -> Order {\n\tif left.0 < right.0 { return Order.Less; }\n\tif left.0 > right.0 { return Order.Greater; }\n\treturn Order.Equal;\n}\n}\n",
    )
    .unwrap();
    let result = trial.zeo(&["fmt", "transparent_derive.zeo"]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let formatted = std::fs::read_to_string(&source).unwrap();
    assert!(
        formatted.contains("pub repr(transparent) derive(Eq, Ord) struct Port(private u16);"),
        "{formatted}"
    );
    assert!(
        formatted.contains("derive(Eq, Ord) enum Alg { Sha256, Blake3 }"),
        "{formatted}"
    );
    assert!(
        formatted.contains("    fn cmp(left: &Self, right: &Self) -> Order {\n"),
        "{formatted}"
    );
    assert!(
        trial
            .zeo(&["fmt", "transparent_derive.zeo", "--check"])
            .status
            .success()
    );
    assert!(
        trial
            .zeo(&["fmt", "transparent_derive.zeo"])
            .status
            .success()
    );
    assert_eq!(std::fs::read_to_string(&source).unwrap(), formatted);
}
