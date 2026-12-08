use crate::common::{Workspace, fmt_package};
use std::process::Output;

fn success(output: &Output) -> std::borrow::Cow<'_, str> {
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{stderr}");
    stderr
}

#[test]
fn local_field_paths_do_not_require_the_colliding_module() {
    let workspace = fmt_package::cycle_fixture();
    let manifest = workspace.join("app/package.toml");
    let main = "app/src/main.zeo";
    for entry in [
        fmt_package::CYCLE_ENTRY_FMT,
        fmt_package::CYCLE_ENTRY_READER,
    ] {
        workspace.write_file(main, entry);
        success(&workspace.build_program(&manifest));
        assert!(workspace.run_exe().success());
    }

    for invalid in ["fn (", "pub fn answer() -> i32 { return unknown; }"] {
        workspace.write_file("core/src/fmt/fmt.zeo", invalid);
        workspace.write_file(main, fmt_package::CYCLE_ENTRY_READER);
        success(&workspace.build_program(&manifest));
        assert!(workspace.run_exe().success());
        workspace.write_file(main, fmt_package::CYCLE_ENTRY_FMT);
        let check = workspace.zeo(&["check", "app/package.toml"]);
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && stderr.contains("fmt.zeo"),
            "{stderr}"
        );
    }
    workspace.write_file(
        "core/src/fmt/fmt.zeo",
        &format!(
            "{} pub struct Marker {{ pub n: i32 }}",
            fmt_package::CYCLE_FMT
        ),
    );
    workspace.write_file(
        "core/src/reader/reader.zeo",
        &format!(
            "use core; {} pub fn value() -> i32 {{ return core.fmt.format_i64; }}",
            fmt_package::STATIC_FIELDS
        ),
    );
    workspace.write_file(
        main,
        "use core.reader as reader; fn main() -> i32 { return reader.value(); }",
    );
    success(&workspace.build_program(&manifest));
    assert_eq!(workspace.run_exe().code(), Some(7));

    for reader in [
        "use core; pub fn value() -> i32 { { const core = 0; _ = core; } return core.fmt.answer(); }",
        "use core.fmt as formatting; pub fn value() -> i32 { return formatting.answer(); }",
        "use core; static core: i32 = 7; pub fn value() -> i32 { const m: core.fmt.Marker = core.fmt.Marker { n: 0 }; return core + m.n; }",
    ] {
        workspace.write_file("core/src/reader/reader.zeo", reader);
        for entry in [
            fmt_package::CYCLE_ENTRY_FMT,
            fmt_package::CYCLE_ENTRY_READER,
        ] {
            workspace.write_file(main, entry);
            let cycle = workspace.zeo(&["check", "app/package.toml"]);
            let stderr = String::from_utf8_lossy(&cycle.stderr);
            assert!(
                !cycle.status.success() && stderr.contains("module import cycle"),
                "{stderr}"
            );
        }
    }
}

#[test]
fn package_discovery_defers_value_and_type_resolution() {
    let workspace = fmt_package::without_core_fmt();
    let manifest = workspace.join("app/package.toml");
    workspace.write_file("app/src/main.zeo", fmt_package::STATIC_PATH);
    success(&workspace.build_program(&manifest));
    assert!(workspace.run_exe().success());
    workspace.write_file("core/src/fmt/fmt.zeo", "fn (");
    for source in [fmt_package::ORDINARY_MEM_PATH, fmt_package::FIELD_METHOD] {
        workspace.write_file("app/src/main.zeo", source);
        success(&workspace.build_program(&manifest));
        assert!(workspace.run_exe().success());
    }
    std::fs::copy(
        workspace.join("core/fmt/fmt.zeo"),
        workspace.join("core/src/fmt/fmt.zeo"),
    )
    .unwrap();
    for model in ["private static core: i32 = 0;", "const core: i32 = 0;"] {
        workspace.write_file("app/src/z_model.zeo", model);
        workspace.write_file(
            "app/src/main.zeo",
            "use core; fn main() -> i32 { return core.fmt.write_i32(42) - 42; }",
        );
        success(&workspace.build_program(&manifest));
        assert!(workspace.run_exe().success());
    }
    for source in [
        fmt_package::TYPE_OPERAND_PATH.to_owned(),
        fmt_package::TYPE_OPERAND_PATH
            .replace("use core;", "use core; use helper as mem;")
            .replace("return core;", "return mem.size_of(core);"),
        fmt_package::TYPE_OPERAND_PATH
            .replace("use core;", "use core; use intrinsic.mem as layout;")
            .replace("core.mem.size_of", "layout.size_of"),
    ] {
        workspace.write_file("app/src/main.zeo", &source);
        success(&workspace.build_program(&manifest));
        assert!(workspace.run_exe().success());
    }
}

#[test]
fn static_fields_shadow_module_constants_in_values_and_receivers() {
    let workspace = fmt_package::fixture();
    let main = "app/src/main.zeo";
    let model = "app/src/model.zeo";
    let module = "core/src/fmt/fmt.zeo";
    let output = workspace.executable();
    let build = || {
        workspace.zeo(&[
            "build",
            "app/package.toml",
            "-o",
            output.to_str().unwrap(),
            "--explain",
        ])
    };
    let verify = |expected| {
        success(&build());
        assert_eq!(workspace.run_exe().code(), Some(expected));
        assert!(success(&build()).contains("load: reused checked source manifest;"));
        assert_eq!(workspace.run_exe().code(), Some(expected));
    };
    let fields = r"
        const field = &core.fmt.format_i64;
        if *field != 7 { return 1; }
        if core.fmt.format_i64.borrowed() != 7 { return 2; }
        if core.fmt.format_i64.copied() != 7 { return 3; }
        return core.fmt.format_i64;
    ";
    let caller = |imports: &str, prefix: &str| {
        format!(
            "use core; {imports} {} fn main() -> i32 {{ {prefix} {fields} }}",
            fmt_package::FIELD_RECEIVERS
        )
    };
    workspace.write_file(model, fmt_package::STATIC_FIELDS);
    workspace.write_file(main, &caller("", ""));
    workspace.write_file(module, "pub const format_i64: i32 = 42; fn (");
    verify(7);
    workspace.write_file(module, fmt_package::CONSTANT_AND_TYPE);
    verify(7);
    workspace.write_file(
        main,
        &caller(
            "",
            "if core.mem.size_of(core.fmt.Marker) != 4 { return 4; }",
        ),
    );
    verify(7);
    workspace.write_file(
        main,
        &caller(
            "use core.fmt as formatting;",
            "if formatting.format_i64 != 42 { return 5; }",
        ),
    );
    verify(7);
    workspace.write_file(
        main,
        "use core; use core.fmt as formatting; fn main() -> i32 { return formatting.format_i64; }",
    );
    verify(42);
    workspace.write_file(
        main,
        "use core; fn main() -> i32 { const m = core.fmt.Marker { n: 0 }; return core.fmt.format_i64 + m.n; }",
    );
    workspace.write_file(
        model,
        &fmt_package::STATIC_FIELDS.replace("static core", "private static core"),
    );
    verify(42);
    workspace.write_file(model, fmt_package::STATIC_FIELDS);
    verify(7);
}

#[test]
fn static_and_local_field_reads_do_not_fold_an_imported_constant() {
    let workspace = fmt_package::fixture();
    workspace.write_file("core/src/fmt/fmt.zeo", fmt_package::CONSTANT_AND_TYPE);
    workspace.write_file("app/src/model.zeo", fmt_package::STATIC_FIELDS);
    for (source, message) in [
        (
            "const n: i32 = core.fmt.format_i64; fn main() -> i32 { return n; }",
            "unknown compile-time constant",
        ),
        (
            "fn main() -> i32 { comptime if core.fmt.format_i64 == 42 { return 1; } return 0; }",
            "comptime if requires a compile-time boolean condition",
        ),
        (
            "fn main() -> i32 { const items = [42; core.fmt.format_i64]; return items[41]; }",
            "array length requires a compile-time constant",
        ),
        (
            "fn main() -> i32 { var other = Format { format_i64: 7 }; comptime if other.format_i64 == 42 { return 1; } return 0; }",
            "comptime if requires a compile-time boolean condition",
        ),
    ] {
        workspace.write_file("app/src/main.zeo", &format!("use core; use core.fmt as other; {source} fn marker(value: core.fmt.Marker) -> i32 {{ return other.format_i64 + value.n; }}"));
        let check = workspace.zeo(&["check", "app/package.toml"]);
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && stderr.contains(message),
            "{stderr}"
        );
    }
}

#[test]
fn warm_discovery_reclassifies_an_imported_intrinsic_family() {
    let workspace = fmt_package::fixture();
    workspace.write_file(
        "app/src/main.zeo",
        r"
        use core;
        use core.mem as layout;
        struct Fields { BufWriter: i32 }
        struct Layer { fmt: Fields }
        fn main() -> i32 {
            const core = Layer { fmt: Fields { BufWriter: 42 } };
            if layout.size_of(core.fmt.BufWriter) == 4 { return 0; }
            return 1;
        }
    ",
    );
    let manifest = workspace.join("app/package.toml");
    let run = || {
        success(&workspace.build_program(&manifest));
        workspace.run_exe().code()
    };
    assert_eq!(run(), Some(0));
    assert_eq!(run(), Some(0));
    let library = workspace.write_file(
        "core/src/mem/layout.zeo",
        "pub fn size_of(value: i32) -> i32 { return value; }",
    );
    assert_eq!(run(), Some(1));
    assert_eq!(run(), Some(1));
    std::fs::remove_file(library).unwrap();
    assert_eq!(run(), Some(0));
}

#[test]
fn warm_discovery_revalidates_added_and_removed_modules() {
    let workspace = fmt_package::fixture();
    workspace.write_file(
        "app/src/main.zeo",
        "use core; fn main() -> i32 { return core.fmt.Existing.answer() - 42; }",
    );
    workspace.write_file(
        "core/src/fmt/fmt.zeo",
        "pub struct Existing { pub unused: i32 } impl Existing { pub fn answer() -> i32 { return 42; } }",
    );
    let candidate = "core/src/fmt/Existing";
    let executable = workspace.executable();
    let output = executable.file_name().unwrap().to_str().unwrap();
    let build = || workspace.zeo(&["build", "app/package.toml", "-o", output, "--explain"]);

    assert!(success(&build()).contains("check: checked;"));
    assert_eq!(workspace.run_exe().code(), Some(0));
    assert!(success(&build()).contains("load: reused checked source manifest;"));
    workspace.write_file(format!("{candidate}/unused_test.zeo"), "test \"unused\" {}");
    assert!(success(&build()).contains("load: reused checked source manifest;"));
    let module = workspace.write_file(
        format!("{candidate}/answer.zeo"),
        "pub fn answer() -> i32 { return 43; }",
    );
    let added = build();
    let stderr = success(&added);
    assert!(
        stderr.contains("load: source manifest missing, invalid, or source graph changed")
            && stderr.contains("check: checked;"),
        "{stderr}"
    );
    assert_eq!(workspace.run_exe().code(), Some(1));
    assert!(success(&build()).contains("load: reused checked source manifest;"));
    std::fs::remove_file(&module).unwrap();
    let removed = build();
    let stderr = success(&removed);
    assert!(
        stderr.contains("load: source manifest missing, invalid, or source graph changed")
            && stderr.contains("check: checked;"),
        "{stderr}"
    );
    assert_eq!(workspace.run_exe().code(), Some(0));
    assert!(success(&build()).contains("load: reused checked source manifest;"));
}

#[test]
fn package_discovery_respects_value_paths_and_lexical_scopes() {
    let workspace = fmt_package::without_core_fmt();
    let manifest = "app/package.toml";
    let main = "app/src/main.zeo";
    let executable = workspace.executable();
    let output = executable.file_name().unwrap().to_str().unwrap();
    let build = || workspace.zeo(&["build", manifest, "-o", output, "--explain"]);
    let scoped_paths = r"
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
    ";
    for source in [
        fmt_package::MEMBER_PATH,
        fmt_package::LOCAL_PATH,
        scoped_paths,
    ] {
        workspace.write_file(main, source);
        success(&workspace.zeo(&["check", manifest]));
        success(&build());
        assert!(workspace.run_exe().success());
        assert!(success(&build()).contains("check: reused;"));
    }

    workspace.write_file(main, fmt_package::SIBLING_PACKAGE_PATH);
    let check = workspace.zeo(&["check", manifest]);
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success() && stderr.contains("unknown function 'core.fmt.write_i32'"),
        "{stderr}"
    );
    std::fs::rename(workspace.join("core/fmt"), workspace.join("core/src/fmt")).unwrap();
    success(&build());
    assert!(workspace.run_exe().success());
    assert!(success(&build()).contains("check: reused;"));
    std::fs::rename(workspace.join("core/src/fmt"), workspace.join("core/fmt")).unwrap();
    let removed = build();
    let stderr = String::from_utf8_lossy(&removed.stderr);
    assert!(
        !removed.status.success() && stderr.contains("unknown function 'core.fmt.write_i32'"),
        "{stderr}"
    );
    std::fs::rename(workspace.join("core/fmt"), workspace.join("core/src/fmt")).unwrap();

    for body in [
        "const core = 0; const writer: core.fmt.BufWriter = core.fmt.BufWriter { value: core }; return writer.value;",
        "const core = 0; if memory.size_of(core.fmt.BufWriter) != 4 { return 1; } return core;",
        "const std = std.fmt.format_i64(40); if std != 42 { return 1; } return 0;",
    ] {
        workspace.write_file(
            main,
            &format!(
                "use core; use std; use intrinsic.mem as memory; fn main() -> i32 {{ {body} }}"
            ),
        );
        success(&build());
        assert!(workspace.run_exe().success());
    }
}

#[test]
fn package_fmt_resolves_without_another_reference_and_on_warm_builds() {
    let workspace = fmt_package::fixture();
    let manifest = "app/package.toml";
    let main = "app/src/main.zeo";
    let executable = workspace.executable();
    let output = executable.file_name().unwrap().to_str().unwrap();

    for (imports, core, std, touching_fmt) in [
        ("use core; use std;", "core.fmt", "std.fmt", ""),
        (
            "use core.fmt as portable; use std.fmt as hosted;",
            "portable",
            "hosted",
            "",
        ),
        (
            "use core; use std; use core.fmt as portable; use std.fmt as hosted;",
            "core.fmt",
            "std.fmt",
            "fn discover() -> core.fmt.BufWriter { return portable.BufWriter { value: 0 }; }",
        ),
    ] {
        workspace.write_file(
            main,
            &format!(
                r#"
                {imports}
                {touching_fmt}
                fn main() -> i32 {{
                    var writer: i32 = 0;
                    {core}.write_text::<i32>(&mut writer, "42");
                    if writer != 42 || {std}.format_i64(40) != 42 {{ return 1; }}
                    return 0;
                }}
                "#,
            ),
        );
        let build = || workspace.zeo(&["build", manifest, "-o", output, "--explain"]);
        assert!(success(&build()).contains("check: checked;"));
        assert!(success(&build()).contains("check: reused;"));
        assert!(workspace.run_exe().success());
    }

    success(&workspace.zeo(&["check", manifest]));
    success(&workspace.zeo(&["emit-c", manifest, "-o", "generated"]));
    let units = std::fs::read_dir(workspace.join("generated")).unwrap();
    let mut c_units = 0;
    for unit in units {
        let path = unit.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "c") {
            c_units += 1;
            let code = std::fs::read_to_string(&path).unwrap();
            assert!(!code.contains("zeo_fmt_"), "{}", path.display());
        }
    }
    assert!(c_units > 0);
}

#[test]
fn formatting_has_no_intrinsic_or_package_fallback() {
    let workspace = fmt_package::fixture();
    for (source, diagnostic) in [
        (
            "use std; fn main() -> i32 { _ = std.fmt.parse_i64_slice(b\"42\"); return 0; }",
            "unknown function 'std.fmt.parse_i64_slice'",
        ),
        (
            "use core.fmt as format; fn main() -> i32 { _ = format.parse_i64_slice(b\"42\"); return 0; }",
            "unknown function 'format.parse_i64_slice'",
        ),
    ] {
        workspace.write_file("app/src/main.zeo", source);
        let check = workspace.zeo(&["check", "app/package.toml"]);
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && stderr.contains(diagnostic),
            "{stderr}"
        );
    }

    std::fs::rename(
        workspace.join("std/src/fmt/fmt.zeo"),
        workspace.join("std/src/fmt.zeo"),
    )
    .unwrap();
    workspace.write_file(
        "app/src/main.zeo",
        "use std.fmt as format; fn main() -> i32 { _ = format.parse_i64_slice(b\"42\"); return 0; }",
    );
    let check = workspace.zeo(&["check", "app/package.toml"]);
    let stderr = String::from_utf8_lossy(&check.stderr);
    assert!(
        !check.status.success() && stderr.contains("module 'std.fmt' has no .zeo files"),
        "{stderr}"
    );

    let standalone = Workspace::new("zeo-removed-fmt");
    for (source, diagnostic) in [
        (
            "use intrinsic; fn main() -> i32 { _ = intrinsic.fmt.parse_i64_slice(b\"42\"); return 0; }",
            "unknown function 'intrinsic.fmt.parse_i64_slice'",
        ),
        (
            "use intrinsic.fmt as format; fn main() -> i32 { return 0; }",
            "unknown compiler intrinsic family 'fmt'",
        ),
    ] {
        standalone.source(source);
        let check = standalone.zeo(&["check", "input.zeo"]);
        let stderr = String::from_utf8_lossy(&check.stderr);
        assert!(
            !check.status.success() && stderr.contains(diagnostic),
            "{stderr}"
        );
    }
}
