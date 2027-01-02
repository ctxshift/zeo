use crate::common::{self, Workspace};
use crate::{InteropExt, success};
use std::path::Path;
use std::process::Command;

#[test]
fn builds_transitive_native_c_sources_from_manifests() {
    let work = Workspace::new("zeo-interop");
    let app = work.0.join("app");
    let native = work.0.join("native");
    std::fs::create_dir_all(app.join("src/app")).unwrap();
    std::fs::create_dir_all(native.join("src/native")).unwrap();
    common::write_source(
        app.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\nnative = { path = '../native' }\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[targets.test_native]\nkind = 'executable'\nroot-module = 'tests.native'\n",
    ).unwrap();
    common::write_source(
        native.join("package.toml"),
        "manifest-version = 1\nnative-sources = ['src/native/answer.c']\n[package]\nname = 'native'\nversion = '0.1.0'\nsource-root = 'src'\n",
    ).unwrap();
    common::write_source(
        app.join("src/app/main.zeo"),
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
    )
    .unwrap();
    std::fs::create_dir_all(app.join("src/tests/native")).unwrap();
    common::write_source(app.join("src/tests/native/main.zeo"), "extern C fn answer() -> i32; fn main() -> i32 { unsafe { if answer() == 42 { return 0; } return 1; } }").unwrap();
    common::write_source(native.join("src/native/answer.h"), "#define ANSWER 42\n").unwrap();
    common::write_source(
        native.join("src/native/answer.c"),
        "#include \"answer.h\"\nint answer(void) { return ANSWER; }\n",
    )
    .unwrap();
    let manifest = app.join("package.toml");
    success(
        &common::zeo_bin()
            .arg("lock")
            .arg(&manifest)
            .output()
            .unwrap(),
    );
    let output = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&output)
            .args(["--target", "app", "--locked", "--explain"])
            .output()
            .unwrap()
    };
    success(&build());
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(42));
    let warm = build();
    success(&warm);
    if cfg!(windows) {
        assert!(
            String::from_utf8_lossy(&warm.stderr).contains("link: reused"),
            "{}",
            String::from_utf8_lossy(&warm.stderr)
        );
    }
    success(
        &common::zeo_bin()
            .arg("test")
            .arg(&manifest)
            .args(["--target", "test_native", "--locked"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        common::zeo_bin()
            .arg("run")
            .arg(&manifest)
            .args(["--target", "app", "--locked"])
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    common::write_source(native.join("src/native/answer.h"), "#define ANSWER 43\n").unwrap();
    success(&build());
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(43));
}

#[test]
fn selects_and_verifies_published_host_native_assets() {
    let work = Workspace::new("zeo-interop");
    let app = work.0.join("app");
    let store = work.0.join("store");
    let native = store.join("team/native/0.1.0");
    std::fs::create_dir_all(app.join("src/app")).unwrap();
    std::fs::create_dir_all(native.join("src/native")).unwrap();
    let host = if cfg!(all(windows, target_arch = "aarch64")) {
        "windows-arm64"
    } else if cfg!(windows) {
        "windows-x64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-arm64"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-arm64"
    } else {
        "linux-x64"
    };
    let extension = if cfg!(windows) { "obj" } else { "o" };
    let source = native.join("src/native/answer.c");
    let object = native.join(format!("src/native/answer.{extension}"));
    common::write_source(&source, "int answer(void) { return 42; }\n").unwrap();
    let compiler =
        std::env::var_os("CC").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
    let mut compile = Command::new(compiler);
    if cfg!(windows) {
        compile
            .args(["/nologo", "/std:c11", "/c"])
            .arg(&source)
            .arg(format!("/Fo{}", object.display()));
    } else {
        compile
            .args(["-std=c11", "-c"])
            .arg(&source)
            .arg("-o")
            .arg(&object);
    }
    success(&compile.output().unwrap());
    common::write_source(
        native.join("package.toml"),
        format!("manifest-version = 1\n[native-assets.{host}]\nlink-inputs = ['src/native/answer.{extension}']\n[package]\nname = 'native'\nversion = '0.1.0'\nsource-root = 'src'\n"),
    ).unwrap();
    common::write_source(
        app.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\nnative = { registry = 'team', package = 'native', version = '0.1.0' }\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    ).unwrap();
    common::write_source(
        app.join("src/app/main.zeo"),
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
    )
    .unwrap();
    let manifest = app.join("package.toml");
    success(
        &common::zeo_bin()
            .arg("lock")
            .arg(&manifest)
            .arg("--package-cache")
            .arg(&store)
            .output()
            .unwrap(),
    );
    let output = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&output)
            .args(["--target", "app", "--locked"])
            .arg("--package-cache")
            .arg(&store)
            .output()
            .unwrap()
    };
    success(&build());
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(42));
    common::write_source(&object, b"damaged").unwrap();
    let invalid = build();
    assert!(!invalid.status.success());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("integrity"));
}

#[test]
#[cfg(windows)]
fn reuses_validated_msvc_image_and_relinks_changed_native_input() {
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cl".into());
    if Path::new(&compiler)
        .file_stem()
        .is_none_or(|name| !name.eq_ignore_ascii_case("cl"))
    {
        return;
    }
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("main.zeo");
    common::write_source(&source, "fn main() -> i32 { return 42; }\n").unwrap();
    let c = work.0.join("extra.c");
    let object = work.0.join("extra.obj");
    let output = work.0.join("app.exe");
    let compile = |value| {
        common::write_source(&c, format!("int extra(void) {{ return {value}; }}\n")).unwrap();
        success(
            &Command::new(&compiler)
                .args(["/nologo", "/c"])
                .arg(&c)
                .arg(format!("/Fo{}", object.display()))
                .output()
                .unwrap(),
        );
    };
    let build = || {
        let result = work.build(&source, &output, "executable", &[&object]);
        success(&result);
        String::from_utf8(result.stderr).unwrap()
    };
    compile(1);
    assert!(build().contains("link: linked"));
    let warm = build();
    assert!(warm.contains("link: reused"), "{warm}");
    compile(2);
    let changed = build();
    assert!(changed.contains("link: linked"), "{changed}");
    let warm = build();
    assert!(warm.contains("link: reused"), "{warm}");
}

#[test]
#[cfg(windows)]
fn relinks_when_an_implicit_msvc_library_changes() {
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cl".into());
    if Path::new(&compiler)
        .file_stem()
        .is_none_or(|name| !name.eq_ignore_ascii_case("cl"))
    {
        return;
    }
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("main.zeo");
    common::write_source(&source, "fn main() -> i32 { return 42; }\n").unwrap();
    let caller = work.0.join("caller.c");
    let caller_object = work.0.join("caller.obj");
    common::write_source(
        &caller,
        "#pragma comment(lib, \"external.lib\")\nextern int external(void); int call_external(void) { return external(); }\n",
    )
    .unwrap();
    success(
        &Command::new(&compiler)
            .args(["/nologo", "/c"])
            .arg(&caller)
            .arg(format!("/Fo{}", caller_object.display()))
            .output()
            .unwrap(),
    );
    let library_source = work.0.join("external.c");
    let library_object = work.0.join("external.obj");
    let library = work.0.join("external.lib");
    let write_library = |value| {
        common::write_source(
            &library_source,
            format!("int external(void) {{ return {value}; }}\n"),
        )
        .unwrap();
        success(
            &Command::new(&compiler)
                .args(["/nologo", "/c"])
                .arg(&library_source)
                .arg(format!("/Fo{}", library_object.display()))
                .output()
                .unwrap(),
        );
        let archiver = Path::new(&compiler).with_file_name("lib.exe");
        success(
            &Command::new(archiver)
                .arg("/NOLOGO")
                .arg(format!("/OUT:{}", library.display()))
                .arg(&library_object)
                .output()
                .unwrap(),
        );
    };
    let output = work.0.join("app.exe");
    let library_path = std::env::join_paths(std::iter::once(work.0.clone()).chain(
        std::env::split_paths(&std::env::var_os("LIB").unwrap_or_default()),
    ))
    .unwrap();
    let build = || {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&output)
            .arg("--link-input")
            .arg(&caller_object)
            .arg("--explain")
            .env("LIB", &library_path)
            .output()
            .unwrap();
        success(&result);
        String::from_utf8(result.stderr).unwrap()
    };
    write_library(1);
    assert!(build().contains("link: linked"));
    let warm = build();
    assert!(warm.contains("link: reused"), "{warm}");
    write_library(2);
    let changed = build();
    assert!(changed.contains("link: linked"), "{changed}");
    let warm = build();
    assert!(warm.contains("link: reused"), "{warm}");
}

#[test]
fn builds_static_and_shared_libraries_with_explicit_exports() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("library.zeo");
    common::write_source(
        &source,
        r"
fn identity<T>(value: T) -> T { return move value; }
export C fn answer_a() -> i32 { return identity::<i32>(20); }
export C fn answer_b() -> i32 { return identity::<i32>(22); }
",
    )
    .unwrap();
    let c = work.0.join("consumer.c");
    common::write_source(&c, "#include <stdint.h>\nint32_t answer_a(void); int32_t answer_b(void);\nint main(void) { return answer_a() + answer_b(); }\n").unwrap();
    for (kind, extension) in [
        ("static-library", if cfg!(windows) { "lib" } else { "a" }),
        ("shared-library", std::env::consts::DLL_EXTENSION),
    ] {
        let library = work.0.join(format!("answers.{extension}"));
        for _ in 0..2 {
            let output = work.build(&source, &library, kind, &[]);
            success(&output);
            let log = String::from_utf8_lossy(&output.stdout).to_string()
                + &String::from_utf8_lossy(&output.stderr);
            assert_eq!(
                log.lines()
                    .filter(|line| line.starts_with("specialization "))
                    .count(),
                1,
                "{log}"
            );
        }
        let link_library = if cfg!(windows) && kind == "shared-library" {
            library.with_extension("lib")
        } else {
            library.clone()
        };
        assert!(link_library.is_file());
        let consumer = work.native(&[&c, &link_library], false);
        assert_eq!(Command::new(consumer).status().unwrap().code(), Some(42));
        let shipping = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&library)
            .args(["--kind", kind, "--profile", "shipping"])
            .output()
            .unwrap();
        success(&shipping);
        let consumer = work.native(&[&c, &link_library], true);
        assert_eq!(Command::new(consumer).status().unwrap().code(), Some(42));
        if kind == "static-library" {
            let zeo = work.0.join("consumer.zeo");
            common::write_source(&zeo, "extern C fn answer_a() -> i32; extern C fn answer_b() -> i32; fn main() -> i32 { unsafe { return answer_a() + answer_b(); } }").unwrap();
            let executable = work
                .0
                .join(format!("zeo-consumer{}", std::env::consts::EXE_SUFFIX));
            success(&work.build(&zeo, &executable, "executable", &[&library]));
            assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
            common::write_source(&source, "export C fn answer_a() -> i32 { return 21; } export C fn answer_b() -> i32 { return 22; }").unwrap();
            success(&work.build(&source, &library, kind, &[]));
            success(&work.build(&zeo, &executable, "executable", &[&library]));
            assert_eq!(Command::new(executable).status().unwrap().code(), Some(43));
            common::write_source(&source, "fn identity<T>(value: T) -> T { return move value; } export C fn answer_a() -> i32 { return identity::<i32>(20); } export C fn answer_b() -> i32 { return identity::<i32>(22); }").unwrap();
        }
    }
}

#[cfg(target_os = "macos")]
#[test]
fn macos_shared_library_loads_beside_its_consumer_and_rejects_undefined_symbols() {
    let work = Workspace::new("zeo-interop");
    let source = work.write_file("answer.zeo", "export C fn answer() -> i32 { return 42; }");
    success(
        &common::zeo_bin()
            .arg("build")
            .arg(&source)
            .args(["--kind", "shared-library"])
            .output()
            .unwrap(),
    );
    let library = work.join("build/libanswer.dylib");
    assert!(library.is_file());

    let driver = work.write_file(
        "consumer.c",
        "#include <stdint.h>\nint32_t answer(void);\nint main(void) { return answer(); }\n",
    );
    let consumer = work.join("build/consumer");
    let compiler = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
    success(
        &Command::new(compiler)
            .arg(&driver)
            .arg(&library)
            .arg("-o")
            .arg(&consumer)
            .output()
            .unwrap(),
    );

    let relocated = work.join("relocated");
    std::fs::rename(work.join("build"), &relocated).unwrap();
    assert_eq!(
        Command::new(relocated.join("consumer"))
            .current_dir(&work.0)
            .status()
            .unwrap()
            .code(),
        Some(42)
    );

    let unresolved = work.write_file(
        "unresolved.zeo",
        "extern C fn missing_native_symbol() -> i32;\nexport C fn answer() -> i32 { unsafe { return missing_native_symbol(); } }",
    );
    let output = work.join("libunresolved.dylib");
    let result = work.build(&unresolved, &output, "shared-library", &[]);
    let report = String::from_utf8_lossy(&result.stderr);
    assert!(!result.status.success(), "{report}");
    assert!(
        report.to_ascii_lowercase().contains("undefined symbol")
            && report.contains("missing_native_symbol"),
        "{report}"
    );
    assert!(!output.exists());
}

#[test]
fn translates_cpp_exceptions_inside_a_native_wrapper() {
    let work = Workspace::new("zeo-interop");
    let cpp = work.0.join("wrapper.cpp");
    common::write_source(
        &cpp,
        r#"
#include <stdint.h>
struct Outcome { bool ok; int32_t value; };
extern "C" Outcome cpp_calculate(int32_t value) noexcept {
    try { if (value < 0) throw value; return Outcome{true, value}; }
    catch (...) { return Outcome{false, 0}; }
}
"#,
    )
    .unwrap();
    let compiler =
        std::env::var_os("CXX").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "c++" }.into());
    let object = work.0.join(if cfg!(windows) {
        "wrapper.obj"
    } else {
        "wrapper.o"
    });
    let mut compile = Command::new(&compiler);
    compile.current_dir(&work.0);
    if cfg!(windows) {
        compile
            .args(["/nologo", "/EHsc", "/TP", "/c"])
            .arg(format!("/Fo{}", object.display()));
    } else {
        compile.args(["-std=c++11", "-c"]).arg("-o").arg(&object);
    }
    success(&compile.arg(&cpp).output().unwrap());
    let source = work.0.join("wrapper.zeo");
    common::write_source(&source, r"
repr(C) struct Outcome { pub ok: bool, pub value: i32 }
extern C fn cpp_calculate(value: i32) -> Outcome;
fn checked(value: i32) -> Result<i32, i32> {
    // C++ catches every exception and returns a fully initialized outcome.
    unsafe { const result = cpp_calculate(value); if result.ok { return Result.Ok(result.value); } return Result.Err(7); }
}
export C fn translated(value: i32) -> i32 {
    match checked(value) { Result.Ok(answer) => { return answer; } Result.Err(code) => { return 0 - code; } }
}
").unwrap();
    let library = work.0.join(if cfg!(windows) {
        "translated.lib"
    } else {
        "translated.a"
    });
    success(&work.build(&source, &library, "static-library", &[&object]));
    let driver = work.0.join("consumer.cpp");
    common::write_source(&driver, "#include <stdint.h>\nextern \"C\" int32_t translated(int32_t);\nint main() { return translated(-1) == -7 ? translated(42) : 1; }\n").unwrap();
    let executable = work
        .0
        .join(format!("cpp-consumer{}", std::env::consts::EXE_SUFFIX));
    let mut link = Command::new(compiler);
    link.current_dir(&work.0);
    if cfg!(windows) {
        link.args(["/nologo", "/EHsc"])
            .arg(format!("/Fe{}", executable.display()));
    } else {
        link.arg("-o").arg(&executable);
    }
    success(&link.arg(driver).arg(library).output().unwrap());
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
}

#[test]
fn validates_library_kind_and_link_inputs() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("input.zeo");
    common::write_source(&source, "fn helper() -> i32 { return 42; }").unwrap();
    let library = work.0.join("empty.lib");
    let result = work.build(&source, &library, "static-library", &[]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("at least one export C"));
    assert!(!library.exists());
    common::write_source(&source, "export C fn answer() -> i32 { return 42; }").unwrap();
    success(&work.build(&source, &library, "static-library", &[]));
    let result = work.build(&source, &library, "executable", &[]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("missing entry point"));
    let result = work.build(&source, &library, "static-library", &[&source]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("requires an object"));
}

#[test]
fn artifact_kind_changes_invalidate_native_artifacts() {
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("input.zeo");
    common::write_source(&source, "export C fn answer() -> i32 { return 42; }").unwrap();
    let static_library = work.0.join("answer.lib");
    success(&work.build(&source, &static_library, "static-library", &[]));
    let shared_library = work.join(format!("answer.{}", std::env::consts::DLL_EXTENSION));
    let changed = work.build(&source, &shared_library, "shared-library", &[]);
    success(&changed);
    let changed = String::from_utf8(changed.stderr).unwrap();
    assert!(
        changed.contains("object /input.zeo: artifact kind changed"),
        "{changed}"
    );
    assert!(changed.contains("object /input.zeo: compiled"), "{changed}");
    assert!(changed.contains("link: artifact kind changed"), "{changed}");
    assert!(changed.contains("link: linked"), "{changed}");
}

#[cfg(windows)]
#[test]
fn restores_import_library_when_the_dll_is_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    let work = Workspace::new("zeo-interop");
    let source = work.0.join("library.zeo");
    let library = work.0.join("api.dll");
    common::write_source(&source, "export C fn original() -> i32 { return 42; }").unwrap();
    success(&work.build(&source, &library, "shared-library", &[]));
    let previous_import = std::fs::read(library.with_extension("lib")).unwrap();
    let previous_dll = std::fs::read(&library).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&library)
        .unwrap();
    common::write_source(&source, "export C fn replacement() -> i32 { return 43; }").unwrap();
    let result = work.build(&source, &library, "shared-library", &[]);
    assert!(!result.status.success());
    assert_eq!(
        std::fs::read(library.with_extension("lib")).unwrap(),
        previous_import
    );
    drop(lock);
    assert_eq!(std::fs::read(library).unwrap(), previous_dll);
}

#[test]
fn emits_a_manifest_library_and_rejects_a_conflicting_cli_kind() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir(work.0.join("src")).unwrap();
    common::write_source(
        work.0.join("src/api.zeo"),
        "export C fn answer() -> i32 { return 42; }",
    )
    .unwrap();
    let manifest = work.0.join("package.toml");
    common::write_source(&manifest, "manifest-version = 1\n[package]\nname = 'api'\nversion = '1.0.0'\nsource-root = 'src'\n[targets.api]\nkind = 'shared-library'\nroot-module = ''\n").unwrap();
    let output = work.0.join("generated");
    success(
        &common::zeo_bin()
            .arg("emit-c")
            .arg(&manifest)
            .arg("-o")
            .arg(&output)
            .output()
            .unwrap(),
    );
    let generated = std::fs::read_to_string(
        std::fs::read_dir(output)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path(),
    )
    .unwrap();
    assert!(generated.contains("ZEO_EXPORT int32_t answer(void)"));
    assert!(!generated.contains("int main(void)"));
    let result = work.build(&manifest, &work.0.join("bad.exe"), "executable", &[]);
    assert!(!result.status.success());
    assert!(
        String::from_utf8_lossy(&result.stderr)
            .contains("conflicts with the selected manifest target")
    );
}

#[cfg(windows)]
#[test]
fn uppercase_source_alias_reports_duplicate_before_extension_error() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return 0; }",
    )
    .unwrap();
    let original = "src/long_manifest_source_file.c";
    common::write_source(work.0.join(original), "int answer(void) { return 42; }").unwrap();
    let short = Command::new("cmd.exe")
        .current_dir(&work.0)
        .args([
            "/d",
            "/c",
            "for",
            "%I",
            "in",
            "(src\\long_manifest_source_file.c)",
            "do",
            "@echo",
            "%~snxI",
        ])
        .output()
        .unwrap();
    success(&short);
    let name = String::from_utf8(short.stdout)
        .unwrap()
        .trim()
        .to_ascii_uppercase();
    assert!(!name.is_empty());
    let alias = if name.eq_ignore_ascii_case("long_manifest_source_file.c") {
        let alias = "src/ALIAS.C".to_owned();
        std::fs::hard_link(work.0.join(original), work.0.join(&alias)).unwrap();
        alias
    } else {
        format!("src/{name}")
    };
    assert!(same_file::is_same_file(work.0.join(original), work.0.join(&alias)).unwrap());
    for (sources, expected) in [
        (format!("'{original}', '{alias}'"), "duplicate source"),
        (
            format!("'{alias}'"),
            "c.sources must be .c files under source-root",
        ),
    ] {
        common::write_source(
            work.0.join("package.toml"),
            format!(
                "manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[c]\nsources = [{sources}]\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n"
            ),
        )
        .unwrap();
        for command in ["check", "build"] {
            let result = common::zeo_bin()
                .current_dir(&work.0)
                .args([command, "package.toml"])
                .output()
                .unwrap();
            let report = String::from_utf8_lossy(&result.stderr);
            assert!(
                !result.status.success() && report.contains(expected),
                "{command}: {sources}\n{report}"
            );
        }
    }
}

#[test]
fn rejects_hard_linked_native_sources_in_check_and_build() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return 0; }",
    )
    .unwrap();
    let original = work.0.join("src/original.c");
    common::write_source(&original, "int answer(void) { return 42; }").unwrap();
    for alias in ["src/alias.c", "src/alias.cpp"] {
        std::fs::hard_link(&original, work.0.join(alias)).unwrap();
    }
    let package = "\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n";
    for (legacy, foreign) in [
        ("", "[c]\nsources = ['src/original.c', 'src/alias.c']"),
        (
            "native-sources = ['src/original.c']",
            "[c]\nsources = ['src/alias.c']",
        ),
        (
            "common-sources = ['src/original.c']",
            "[cpp]\nsources = ['src/alias.cpp']",
        ),
        (
            "common-sources = ['src/original.c']\nwasi-sources = ['src/alias.c']",
            "",
        ),
        (
            "",
            concat!(
                "[c]\nsources = ['src/original.c']\n",
                "[c.windows-x64]\nsources = ['src/alias.c']\n",
                "[c.windows-arm64]\nsources = ['src/alias.c']\n",
                "[c.linux-x64]\nsources = ['src/alias.c']\n",
                "[c.linux-arm64]\nsources = ['src/alias.c']\n",
                "[c.macos-arm64]\nsources = ['src/alias.c']",
            ),
        ),
    ] {
        if foreign.contains("[c.windows-x64]")
            && !cfg!(any(
                all(target_arch = "x86_64", any(windows, target_os = "linux")),
                all(
                    target_arch = "aarch64",
                    any(windows, target_os = "linux", target_os = "macos")
                ),
            ))
        {
            continue;
        }
        common::write_source(
            work.0.join("package.toml"),
            format!("manifest-version = 1\n{legacy}{package}{foreign}"),
        )
        .unwrap();
        for command in ["check", "build"] {
            let result = common::zeo_bin()
                .current_dir(&work.0)
                .args([command, "package.toml"])
                .output()
                .unwrap();
            let report = String::from_utf8_lossy(&result.stderr);
            assert!(
                !result.status.success() && report.contains("duplicate source"),
                "{command}: {legacy}\n{foreign}\n{report}"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn builds_distinct_kelvin_sign_and_ascii_c_filenames() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "extern C fn first() -> i32; extern C fn second() -> i32; fn main() -> i32 { unsafe { return first() + second(); } }",
    )
    .unwrap();
    for (path, source) in [
        ("src/\u{212A}.c", "int first(void) { return 40; }"),
        ("src/k.c", "int second(void) { return 2; }"),
        ("src/host.c", "int host(void) { return 0; }"),
    ] {
        common::write_source(work.0.join(path), source).unwrap();
    }
    common::write_source(
        work.0.join("package.toml"),
        concat!(
            "manifest-version = 1\nwasi-sources = ['src/k.c']\n",
            "[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n",
            "[c]\nsources = ['src/\u{212A}.c', 'src/k.c']\n",
            "[c.windows-x64]\nsources = ['src/host.c']\n",
            "[c.linux-x64]\nsources = ['src/host.c']\n",
            "[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
        ),
    )
    .unwrap();
    success(
        &common::zeo_bin()
            .current_dir(&work.0)
            .args(["check", "package.toml"])
            .output()
            .unwrap(),
    );
    success(
        &common::zeo_bin()
            .current_dir(&work.0)
            .args(["build", "package.toml", "-o", "app.exe"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        Command::new(work.0.join("app.exe"))
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
}

#[test]
fn rejects_package_c_source_aliases_in_check_and_build() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return 0; }",
    )
    .unwrap();
    common::write_source(work.0.join("src/a.c"), "int answer(void) { return 42; }").unwrap();
    let mut aliases = vec![
        "[c]\nsources = ['src/a.c']\n[c.windows-x64]\nsources = ['src/A.c']",
        "[c]\nsources = ['src/./a.c', 'src/a.c']",
        "[c]\nsources = ['src\\a.c', 'src/a.c']",
    ];
    if cfg!(windows) {
        aliases.push("[c]\nsources = ['src/a.c', 'src/A.c']");
    }
    for c in aliases {
        common::write_source(
            work.0.join("package.toml"),
            format!("manifest-version = 1\n[package]\nname = 'example'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n{c}\n"),
        )
        .unwrap();
        for command in ["check", "build"] {
            let result = common::zeo_bin()
                .current_dir(&work.0)
                .args([command, "package.toml"])
                .output()
                .unwrap();
            let report = String::from_utf8_lossy(&result.stderr);
            assert!(
                !result.status.success() && report.contains("duplicate source"),
                "{command}: {c}\n{report}"
            );
        }
    }
}

#[test]
fn wasm_builds_require_a_backend_for_any_host_c_sources() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "fn main() -> i32 { return 0; }",
    )
    .unwrap();
    common::write_source(work.0.join("src/a.c"), "int answer(void) { return 42; }").unwrap();
    for host in [
        "c",
        "c.linux-x64",
        "c.windows-x64",
        "c.windows-arm64",
        "c.linux-arm64",
        "c.macos-arm64",
    ] {
        common::write_source(
            work.0.join("package.toml"),
            format!(
                "manifest-version = 1
[package]
name = 'host-c'
version = '0.1.0'
source-root = 'src'
[{host}]
sources = ['src/a.c']
[targets.freestanding]
kind = 'executable'
root-module = 'app'
platform = 'wasm32-freestanding'
[targets.wasi]
kind = 'component'
root-module = 'app'
platform = 'wasm32-wasip3'
world = 'wasi:cli/command@0.3.0'
"
            ),
        )
        .unwrap();
        for (target, platform) in [
            ("freestanding", "wasm32-freestanding"),
            ("wasi", "wasm32-wasip3"),
        ] {
            let result = common::zeo_bin()
                .current_dir(&work.0)
                .args(["build", "package.toml", "--target", target])
                .output()
                .unwrap();
            let report = String::from_utf8_lossy(&result.stderr);
            assert!(!result.status.success(), "{host}: {target}");
            assert!(
                report.contains(&format!(
                    "has host native code but no wasi-sources backend for {platform}"
                )),
                "{host}: {report}"
            );
        }
    }
}

#[test]
fn package_c_options_drive_imports_compilation_and_cache() {
    if !cfg!(any(
        all(target_arch = "x86_64", any(windows, target_os = "linux")),
        all(
            target_arch = "aarch64",
            any(windows, target_os = "linux", target_os = "macos")
        ),
    )) {
        return;
    }
    let work = Workspace::new("zeo-interop");
    for directory in ["app", "native", "first include", "host include"] {
        std::fs::create_dir_all(work.0.join("src").join(directory)).unwrap();
    }
    let manifest = work.0.join("package.toml");
    let write_manifest = |offset| {
        common::write_source(
            &manifest,
            format!(
                r#"
manifest-version = 1
[package]
name = 'c-settings'
version = '0.1.0'
source-root = 'src'
[c]
include-dirs = ['src/first include']
sources = ['./src/native/base.c']
language-standard = 'c17'
defines = {{ OFFSET = '1', LABEL = '"a b"', EMPTY = '' }}
[c.windows-x64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = {{ OFFSET = '{offset}' }}
[c.windows-arm64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = {{ OFFSET = '{offset}' }}
[c.linux-x64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = {{ OFFSET = '{offset}' }}
[c.linux-arm64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = {{ OFFSET = '{offset}' }}
[c.macos-arm64]
include-dirs = ['src/host include']
sources = ['src/native/host.c']
defines = {{ OFFSET = '{offset}' }}
[targets.app]
kind = 'executable'
root-module = 'app'
"#
            ),
        )
        .unwrap();
    };
    write_manifest(40);
    let write = |file, source| common::write_source(work.0.join(file), source).unwrap();
    write(
        "src/host include/api.h",
        "#include <value.h>\nenum { NEGATIVE = -1, EXPECTED = OFFSET + VALUE };\nint answer(void);\n",
    );
    write("src/host include/value.h", "#define VALUE 2\n");
    write("src/native/base.c", "int base(void) { return 0; }\n");
    write(
        "src/native/host.c",
        concat!(
            "#include <api.h>\n",
            "#define STRINGIZE_DIRECT(x) #x\n#define STRINGIZE(x) STRINGIZE_DIRECT(x)\n",
            "_Static_assert(sizeof(STRINGIZE(EMPTY)) == 1, \"empty macro replacement\");\n",
            "_Static_assert(sizeof(LABEL) == 4, \"quoted macro replacement\");\n",
            "int base(void);\n",
            "int answer(void) { return base() + EXPECTED; }\n",
        ),
    );
    write(
        "src/app/main.zeo",
        concat!(
            "c import api from \"api.h\" { EXPECTED; answer; }\n",
            "fn main() -> i32 { unsafe { if api.EXPECTED != api.answer() { return 1; } return api.answer(); } }\n",
        ),
    );
    let output = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = |expected| {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&output)
            .args(["--target", "app", "--timings"])
            .output()
            .unwrap();
        success(&result);
        assert_eq!(
            Command::new(&output).status().unwrap().code(),
            Some(expected)
        );
        let stderr = String::from_utf8_lossy(&result.stderr);
        let timings = stderr
            .lines()
            .find(|line| line.contains("\"kind\":\"zeo.timings.v1\""))
            .unwrap_or_else(|| panic!("missing timings: {stderr}"));
        serde_json::from_str::<serde_json::Value>(timings).unwrap()["counts"].clone()
    };

    let check = common::zeo_bin()
        .arg("check")
        .arg(&manifest)
        .output()
        .unwrap();
    if std::env::var_os("ZEO_REQUIRE_LIBCLANG").is_none()
        && String::from_utf8_lossy(&check.stderr).contains("requires libclang")
    {
        return;
    }
    success(&check);
    assert_eq!(build(42)["native_source_objects_compiled"], 2);
    assert_eq!(build(42)["native_source_objects_reused"], 2);
    write_manifest(41);
    assert_eq!(build(43)["native_source_objects_compiled"], 2);
    write("src/host include/value.h", "#define VALUE 3\n");
    assert_eq!(build(44)["native_source_objects_compiled"], 1);
    write("src/first include/value.h", "#define VALUE 4\n");
    let shadow = build(45);
    if cfg!(any(
        target_os = "linux",
        all(target_os = "macos", target_arch = "aarch64")
    )) && common::self_hosted_cache()
    {
        assert_eq!(shadow["native_source_objects_compiled"], 1);
        assert_eq!(shadow["native_source_objects_reused"], 1);
    } else {
        assert_eq!(shadow["native_source_objects_compiled"], 2);
    }
    assert_eq!(build(45)["native_source_objects_reused"], 2);
}

#[test]
fn reuses_native_sources_across_zeo_edits_and_invalidates_headers() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/helper")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native/mid")).unwrap();
    let manifest = work.0.join("package.toml");
    common::write_source(
        &manifest,
        "manifest-version = 1\nnative-sources = ['src/native/answer.c', 'src/native/bonus.c']\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    let helper = work.0.join("src/helper/helper.zeo");
    common::write_source(&helper, "pub fn scale() -> i32 { return 1; }\n").unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "use helper;\nextern C fn answer() -> i32;\nextern C fn bonus() -> i32;\nfn main() -> i32 { unsafe { return answer() + bonus() + helper.scale(); } }\n",
    )
    .unwrap();
    let compiler =
        std::env::var_os("CC").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
    let is_cl = cfg!(windows)
        && Path::new(&compiler)
            .file_stem()
            .is_some_and(|stem| stem.eq_ignore_ascii_case("cl"));
    let base_header = work.0.join("src/native/mid/leaf.h");
    if is_cl {
        common::write_source(work.0.join("src/native/shadow.h"), "#define SHADOW 0\n").unwrap();
        common::write_source(&base_header, "#define ANSWER 30\n#include \"shadow.h\"\n").unwrap();
        common::write_source(
            work.0.join("src/native/answer.c"),
            "#include \"mid/leaf.h\"\nint answer(void) { return ANSWER + SHADOW; }\n",
        )
        .unwrap();
    } else {
        common::write_source(&base_header, "#define ANSWER 30\n").unwrap();
        common::write_source(
            work.0.join("src/native/answer.c"),
            "#include \"mid/leaf.h\"\nint answer(void) { return ANSWER; }\n",
        )
        .unwrap();
    }
    let bonus_c = work.0.join("src/native/bonus.c");
    common::write_source(&bonus_c, "int bonus(void) { return 9; }\n").unwrap();
    let output = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&output)
            .args(["--target", "app", "--timings"])
            .output()
            .unwrap();
        success(&result);
        let stderr = String::from_utf8_lossy(&result.stderr);
        let timings = stderr
            .lines()
            .find(|line| line.contains("\"kind\":\"zeo.timings.v1\""))
            .unwrap_or_else(|| panic!("missing timings: {stderr}"));
        serde_json::from_str::<serde_json::Value>(timings).unwrap()["counts"].clone()
    };
    let exit_code = || Command::new(&output).status().unwrap().code();

    let cold = build();
    assert_eq!(exit_code(), Some(40));
    assert_eq!(cold["native_source_objects_compiled"], 2);
    assert!(cold["native_source_objects_reused"].is_null());

    let warm = build();
    assert_eq!(exit_code(), Some(40));
    assert_eq!(warm["native_source_objects_reused"], 2);
    assert!(warm["native_source_objects_compiled"].is_null());

    common::write_source(&helper, "pub fn scale() -> i32 { return 2; }\n").unwrap();
    let zeo_edit = build();
    assert_eq!(exit_code(), Some(41));
    assert_eq!(zeo_edit["native_source_objects_reused"], 2);
    assert!(zeo_edit["native_source_objects_compiled"].is_null());

    common::write_source(
        &base_header,
        if is_cl {
            "#define ANSWER 32\n#include \"shadow.h\"\n"
        } else {
            "#define ANSWER 32\n"
        },
    )
    .unwrap();
    let header_edit = build();
    assert_eq!(exit_code(), Some(43));
    assert_eq!(header_edit["native_source_objects_compiled"], 1);
    assert_eq!(header_edit["native_source_objects_reused"], 1);

    common::write_source(&bonus_c, "int bonus(void) { return 10; }\n").unwrap();
    let source_edit = build();
    assert_eq!(exit_code(), Some(44));
    assert_eq!(source_edit["native_source_objects_compiled"], 1);
    assert_eq!(source_edit["native_source_objects_reused"], 1);

    if is_cl {
        common::write_source(work.0.join("src/native/mid/shadow.h"), "#define SHADOW 3\n").unwrap();
        let shadow_edit = build();
        assert_eq!(exit_code(), Some(47));
        assert!(
            shadow_edit["native_source_objects_compiled"]
                .as_u64()
                .unwrap_or(0)
                >= 1,
            "{shadow_edit}"
        );
    }
}

#[test]
fn reuses_editable_c_sources_across_checkouts() {
    editable_c_sources_across_checkouts(false, false);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn reuses_editable_c_sources_across_checkouts_with_apple_debug_info() {
    editable_c_sources_across_checkouts(true, true);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn reuses_editable_common_source_with_apple_sdk_headers() {
    let work = Workspace::new("zeo-native-sdk-checkouts");
    for checkout in ["first", "second-checkout"] {
        write_apple_sdk_checkout(
            &work,
            checkout,
            "common-sources = ['src/native/Host.c']",
            "[c]\ninclude-dirs = ['src/native']",
            (
                "Host.c",
                "#include \"host.h\"\n#include <stdio.h>\nint val(void) { return VALUE + 0; }\n",
            ),
        );
        work.write_file(
            format!("{checkout}/src/native/host.h"),
            "#define VALUE 42\n",
        );
    }
    let build = |checkout, cache| build_editable_native_checkout(&work, checkout, cache, true);
    let (cold, code, stderr) = build("first", "cache");
    assert_eq!(code, Some(42), "{stderr}");
    assert_eq!(cold["native_source_objects_compiled"], 1, "{stderr}");
    std::fs::rename(work.join("first"), work.join("moved")).unwrap();
    let check = |expected, hits, misses, links| {
        let (counts, code, stderr) = build("second-checkout", "cache");
        assert_eq!(code, Some(expected), "{stderr}");
        assert_eq!(
            counts["native_source_objects_reused"].as_u64().unwrap_or(0),
            hits,
            "{stderr}"
        );
        assert_eq!(
            counts["native_source_objects_compiled"]
                .as_u64()
                .unwrap_or(0),
            misses,
            "{stderr}"
        );
        assert_eq!(counts["links"].as_u64().unwrap_or(0), links, "{stderr}");
        counts
    };
    assert_eq!(check(42, 1, 0, 0)["reused_links"], 1);

    let edit = |name: &str, from, to| {
        let path = work.join("second-checkout/src/native").join(name);
        let text = std::fs::read_to_string(&path).unwrap();
        let new = text.replace(from, to);
        assert_ne!(text, new);
        assert_eq!(text.len(), new.len());
        let modified = path.metadata().unwrap().modified().unwrap();
        std::fs::write(&path, new).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        assert_eq!(path.metadata().unwrap().modified().unwrap(), modified);
    };
    edit("host.h", "42", "43");
    check(43, 0, 1, 1);
    edit("Host.c", "+ 0", "+ 1");
    check(44, 0, 1, 1);
    check(44, 1, 0, 0);
    assert_eq!(build("second-checkout", "clean").1, Some(44));
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn revalidates_apple_sdk_lookups_in_relocated_c_include_roots() {
    let work = Workspace::new("zeo-native-sdk-shadow");
    for checkout in ["first", "second", "third"] {
        write_apple_sdk_checkout(
            &work,
            checkout,
            "",
            "[c]\nsources = ['src/native/host.c']\ninclude-dirs = ['early', 'late']",
            (
                "host.c",
                "#include <host.h>\n#include <stdio.h>\nint val(void) { return VALUE; }\n",
            ),
        );
        std::fs::create_dir(work.join(checkout).join("early")).unwrap();
        work.write_file(format!("{checkout}/late/host.h"), "#define VALUE 42\n");
    }
    let build = |checkout, cache| build_editable_native_checkout(&work, checkout, cache, true);
    assert_eq!(build("first", "cache").1, Some(42));
    std::fs::rename(work.join("first"), work.join("moved")).unwrap();
    let (warm, code, stderr) = build("second", "cache");
    assert_eq!(code, Some(42), "{stderr}");
    assert_eq!(warm["native_source_objects_reused"], 1, "{stderr}");
    assert_eq!(warm["reused_links"], 1, "{stderr}");

    // These directories are outside source-root, so package path membership
    // cannot detect the new earlier lookup or the missing selected header.
    work.write_file("third/early/host.h", "#define VALUE 43\n");
    let (shadow, code, stderr) = build("third", "cache");
    assert_eq!(code, Some(43), "{stderr}");
    assert_eq!(shadow["native_source_objects_compiled"], 1, "{stderr}");
    assert_eq!(build("third", "clean").1, code);
    std::fs::remove_file(work.join("third/early/host.h")).unwrap();
    let (unshadowed, code, stderr) = build("third", "cache");
    assert_eq!(code, Some(42), "{stderr}");
    assert_eq!(unshadowed["native_source_objects_compiled"], 1, "{stderr}");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn preserves_apple_sdk_source_paths_in_file_macros() {
    let work = Workspace::new("zeo-native-sdk-file-macros");
    for (name, expression) in [
        ("file", "sizeof(__FILE__)"),
        ("base", "sizeof(__BASE_FILE__)"),
        ("builtin", "__builtin_strlen(__builtin_FILE()) + 1"),
    ] {
        let first = format!("{name}/first");
        let second = format!("{name}/longer-second");
        for checkout in [&first, &second] {
            write_apple_sdk_checkout(
                &work,
                checkout,
                "common-sources = ['src/native/Host.c']",
                "",
                (
                    "Host.c",
                    &format!(
                        "#include <stdio.h>\nint val(void) {{ return ({expression}) % 200; }}\n"
                    ),
                ),
            );
        }
        let build = |checkout, cache| build_editable_native_checkout(&work, checkout, cache, true);
        let (_, first_code, _) = build(&first, "cache");
        let (counts, second_code, stderr) = build(&second, "cache");
        assert_ne!(first_code, second_code, "{stderr}");
        assert_eq!(counts["native_source_objects_compiled"], 1, "{stderr}");
        assert_eq!(build(&second, "clean").1, second_code);
    }
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn keeps_apple_sdk_preprocessor_fallback_checkout_specific() {
    let work = Workspace::new("zeo-native-sdk-preprocessor");
    for checkout in ["first", "second"] {
        write_apple_sdk_checkout(
            &work,
            checkout,
            "common-sources = ['src/native/host.c']",
            "",
            (
                "host.c",
                "#define HEADER <stdio.h>\n#include HEADER\nint val(void) { return 42; }\n",
            ),
        );
    }
    let build = |checkout| build_editable_native_checkout(&work, checkout, "cache", true);
    let (cold, code, stderr) = build("first");
    assert_eq!(code, Some(42), "{stderr}");
    assert_eq!(cold["native_source_objects_compiled"], 1, "{stderr}");
    std::fs::rename(work.join("first"), work.join("moved")).unwrap();
    let (relocated, code, stderr) = build("second");
    assert_eq!(code, Some(42), "{stderr}");
    assert_eq!(relocated["native_source_objects_compiled"], 1, "{stderr}");
    let (warm, code, stderr) = build("second");
    assert_eq!(code, Some(42), "{stderr}");
    assert_eq!(warm["native_source_objects_reused"], 1, "{stderr}");
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn keeps_apple_sdk_objects_with_custom_assembler_headers_checkout_specific() {
    let work = Workspace::new("zeo-native-sdk-assembler");
    work.write_file(
        "headers/host.h",
        "#include <stdio.h>\n\
         extern const unsigned char selected[];\n\
         __asm__(\".data\\n.globl _selected\\n_selected:\\n.incbin \\\"asset.bin\\\"\\n.text\");\n",
    );
    for (checkout, asset) in [("first", "*"), ("second", "+")] {
        write_apple_sdk_checkout(
            &work,
            checkout,
            "common-sources = ['src/native/host.c']",
            "",
            (
                "host.c",
                "#include <host.h>\nint val(void) { return selected[0]; }\n",
            ),
        );
        work.write_file(format!("{checkout}/src/native/asset.bin"), asset);
    }
    let build = |checkout, cache| {
        build_editable_native_checkout_with(&work, checkout, cache, true, |command| {
            command.env("CPATH", work.join("headers"));
        })
    };
    assert_eq!(build("first", "cache").1, Some(42));
    std::fs::rename(work.join("first"), work.join("moved")).unwrap();
    let (counts, code, stderr) = build("second", "cache");
    assert_eq!(code, Some(43), "{stderr}");
    assert_eq!(counts["native_source_objects_compiled"], 1, "{stderr}");
    assert_eq!(build("second", "clean").1, code);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn write_apple_sdk_checkout(
    work: &Workspace,
    checkout: &str,
    common_sources: &str,
    c_options: &str,
    (filename, c_source): (&str, &str),
) {
    work.write_file(
        format!("{checkout}/package.toml"),
        &format!(
            "manifest-version = 1\n{common_sources}\n\
             [package]\nname = 'p7'\nversion = '0.1.0'\nsource-root = 'src'\n\
             {c_options}\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n"
        ),
    );
    work.write_file(
        format!("{checkout}/src/app/main.zeo"),
        "extern C fn val() -> i32; fn main() -> i32 { unsafe { return val(); } }",
    );
    work.write_file(format!("{checkout}/src/native/{filename}"), c_source);
}

#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
#[test]
fn relinks_external_debug_object_after_timestamp_change_in_no_debug_build() {
    let work = Workspace::new("zeo-external-debug-object");
    work.write_file("answer.c", "int answer(void) { return 42; }\n");
    success(
        &Command::new("/usr/bin/clang")
            .current_dir(&work.0)
            .args(["-g", "-c", "answer.c", "-o", "answer.o"])
            .output()
            .unwrap(),
    );
    work.write_file(
        "src/app/main.zeo",
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
    );
    work.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n\
         [targets.app]\nkind = 'executable'\nroot-module = 'app'\n\
         [profiles.iteration]\ndebug-info = false\n",
    );
    let build = || {
        let mut command = common::zeo_bin();
        command
            .env_clear()
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin");
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
        let result = command
            .current_dir(&work.0)
            .args([
                "build",
                "package.toml",
                "--profile",
                "iteration",
                "--link-input",
                "answer.o",
                "--explain",
                "-o",
                "app",
            ])
            .output()
            .unwrap();
        success(&result);
        assert_eq!(
            Command::new(work.join("app")).status().unwrap().code(),
            Some(42)
        );
        String::from_utf8(result.stderr).unwrap()
    };
    build();
    assert!(build().contains("link: reused;"));
    let object = std::fs::File::options()
        .write(true)
        .open(work.join("answer.o"))
        .unwrap();
    let original = object.metadata().unwrap().modified().unwrap();
    object
        .set_modified(original + std::time::Duration::from_secs(2))
        .unwrap();
    let rebuilt = build();
    assert!(rebuilt.contains("link: linked;"), "{rebuilt}");
    assert!(build().contains("link: reused;"));
}

fn editable_c_sources_across_checkouts(debug_info: bool, from_checkout: bool) {
    let work = Workspace::new("zeo-native-checkouts");
    let first = "first";
    let second = "second-checkout";
    let answer = "src/native/answer.h";
    let bonus = "src/native/bonus.c";
    // Linux common sources inject _DEFAULT_SOURCE, which pins the reference
    // compiler's dependency proof to the original checkout.
    let (common, extra) = if cfg!(target_os = "linux") {
        ("", "'src/native/Answer.c', ")
    } else {
        ("common-sources = ['src/native/Answer.c']\n", "")
    };
    let mut manifest = format!(
        "manifest-version = 1\n{common}\
         [package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n\
         [c]\nsources = [{extra}'src/native/bonus.c']\ninclude-dirs = ['src/include']\n\
         [targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    if !debug_info {
        manifest.push_str("[profiles.iteration]\ndebug-info = false\n");
    }
    for checkout in [first, second] {
        work.write_file(format!("{checkout}/package.toml"), &manifest);
        work.write_file(
            format!("{checkout}/src/app/main.zeo"),
            "extern C fn answer() -> i32; extern C fn bonus() -> i32;\n\
             fn main() -> i32 { unsafe { return answer() + bonus(); } }\n",
        );
        work.write_file(
            format!("{checkout}/src/native/Answer.c"),
            "#include \"answer.h\"\nint answer(void) { return ANSWER; }\n",
        );
        work.write_file(format!("{checkout}/{answer}"), "#define ANSWER 40\n");
        work.write_file(
            format!("{checkout}/src/include/bonus.h"),
            "#define BONUS 2\n",
        );
        work.write_file(
            format!("{checkout}/{bonus}"),
            "#include \"bonus.h\"\nint bonus(void) { return BONUS + 0; }\n",
        );
    }
    let build =
        |checkout, cache| build_editable_native_checkout(&work, checkout, cache, from_checkout);
    let (cold, code, stderr) = build(first, "cache");
    assert_eq!(code, Some(42));
    assert_eq!(cold["native_source_objects_compiled"], 2);
    if stderr.contains("toolchain: native reuse disabled") {
        return;
    }
    let check = |checkout, expected_code, reused, compiled| {
        let (counts, code, stderr) = build(checkout, "cache");
        assert_eq!(code, Some(expected_code), "{stderr}");
        assert_eq!(
            counts["native_source_objects_reused"].as_u64().unwrap_or(0),
            reused,
            "{stderr}"
        );
        assert_eq!(
            counts["native_source_objects_compiled"]
                .as_u64()
                .unwrap_or(0),
            compiled,
            "{stderr}"
        );
        counts
    };
    let relocated = check(second, 42, 2, 0);
    let link_cache = !stderr.contains("final-image cache unavailable");
    if link_cache {
        assert_eq!(relocated["links"].as_u64().unwrap_or(0), 0);
        assert_eq!(relocated["reused_links"], 1);
    }
    if debug_info && link_cache {
        let object = std::fs::read_dir(work.join("cache/native-objects"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| path.extension().is_some_and(|ext| ext == "o"))
            .unwrap();
        // The debug map uses whole seconds. Wait for the next second
        // boundary so recovering the object changes its timestamp.
        let modified = object.metadata().unwrap().modified().unwrap();
        let epoch = std::time::UNIX_EPOCH;
        let seconds = modified.duration_since(epoch).unwrap().as_secs();
        let next_second = epoch + std::time::Duration::from_secs(seconds + 1);
        if let Ok(remaining) = next_second.duration_since(std::time::SystemTime::now()) {
            std::thread::sleep(remaining);
        }
        std::fs::remove_file(&object).unwrap();
        assert_eq!(check(second, 42, 1, 1)["links"], 1);
        assert_eq!(check(second, 42, 2, 0)["links"], 0);
    }

    let answer = work.join(second).join(answer);
    let modified = answer.metadata().unwrap().modified().unwrap();
    let edit_header = |value| {
        std::fs::write(&answer, format!("#define ANSWER {value}\n")).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&answer)
            .unwrap()
            .set_modified(modified)
            .unwrap();
    };
    edit_header(41);
    check(second, 43, 1, 1);

    edit_header(40);
    check(first, 42, 1, 1);
    std::fs::rename(work.join(first), work.join("moved")).unwrap();
    check(second, 42, 2, 0);
    edit_header(42);
    check(second, 44, 1, 1);
    let bonus_path = work.join(second).join(bonus);
    let source_mtime = bonus_path.metadata().unwrap().modified().unwrap();
    work.write_file(
        format!("{second}/{bonus}"),
        "#include \"bonus.h\"\nint bonus(void) { return BONUS + 1; }\n",
    );
    std::fs::File::options()
        .write(true)
        .open(bonus_path)
        .unwrap()
        .set_modified(source_mtime)
        .unwrap();
    check(second, 45, 1, 1);

    // A stale portable closure must not hide the physical object compiled
    // after a header first observes the checkout's filename.
    std::fs::write(&answer, "#define ANSWER (42 + 0 * sizeof(__FILE__))\n").unwrap();
    check(second, 45, 1, 1);
    let warm = check(second, 45, 2, 0);
    assert_eq!(build(second, "fresh").1, Some(45));
    let (fresh_warm, code, stderr) = build(second, "fresh");
    assert_eq!(code, Some(45), "{stderr}");
    assert_eq!(fresh_warm["native_source_objects_reused"], 2, "{stderr}");
    assert_eq!(
        fresh_warm["native_source_objects_compiled"]
            .as_u64()
            .unwrap_or(0),
        0
    );
    if link_cache {
        assert_eq!(warm["links"].as_u64().unwrap_or(0), 0);
        assert_eq!(fresh_warm["links"].as_u64().unwrap_or(0), 0);
    }
}

#[test]
fn preserves_c_file_macro_across_checkouts() {
    let work = Workspace::new("zeo-native-file-macro");
    let mut manifest = String::from(
        "manifest-version = 1\ncommon-sources = ['src/native/location.c']\n\
         [package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n\
         [targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    if !cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        manifest.push_str("[profiles.iteration]\ndebug-info = false\n");
    }
    for checkout in ["first", "longer-second"] {
        work.write_file(format!("{checkout}/package.toml"), &manifest);
        work.write_file(
            format!("{checkout}/src/app/main.zeo"),
            "extern C fn location() -> i32; fn main() -> i32 { unsafe { return location(); } }",
        );
        work.write_file(
            format!("{checkout}/src/native/location.c"),
            "#include \"location.h\"\nint location(void) { return LOCATION_LENGTH; }\n",
        );
        work.write_file(
            format!("{checkout}/src/native/location.h"),
            "#define LOCATION_LENGTH (sizeof(__FILE__) % 200)\n",
        );
    }
    let (_, first, _) = build_editable_native_checkout(&work, "first", "cache", false);
    let (counts, second, _) =
        build_editable_native_checkout(&work, "longer-second", "cache", false);
    assert_ne!(first, second);
    assert_eq!(counts["native_source_objects_compiled"], 1);
}

fn build_editable_native_checkout(
    work: &Workspace,
    checkout: &str,
    cache: &str,
    from_checkout: bool,
) -> (serde_json::Value, Option<i32>, String) {
    build_editable_native_checkout_with(work, checkout, cache, from_checkout, |_| {})
}

fn build_editable_native_checkout_with(
    work: &Workspace,
    checkout: &str,
    cache: &str,
    from_checkout: bool,
    prepare: impl FnOnce(&mut Command),
) -> (serde_json::Value, Option<i32>, String) {
    let package = work.join(checkout);
    let output = package.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let (cwd, manifest, shared) = if from_checkout {
        (
            package.as_path(),
            Path::new("package.toml").to_path_buf(),
            Path::new(".."),
        )
    } else {
        (
            work.0.as_path(),
            package.join("package.toml"),
            work.0.as_path(),
        )
    };
    let mut command = common::zeo_bin();
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        // Cargo's dynamic library search environment disables the Apple probe.
        command
            .env_clear()
            .env("CC", "/usr/bin/clang")
            .env("PATH", "/usr/bin:/bin");
        if let Some(developer) = std::env::var_os("DEVELOPER_DIR") {
            command.env("DEVELOPER_DIR", developer);
        }
    }
    prepare(&mut command);
    let build = command
        .current_dir(cwd)
        .arg("build")
        .arg(manifest)
        .arg("-o")
        .arg(&output)
        .arg("--cache-dir")
        .arg(shared.join(cache))
        .arg("--package-cache")
        .arg(shared.join("packages"))
        .args([
            "--profile",
            "iteration",
            "--runtime-checks",
            "on",
            "--explain",
            "--timings",
        ])
        .output()
        .unwrap();
    success(&build);
    let stderr = String::from_utf8(build.stderr).unwrap();
    let timing = stderr
        .lines()
        .find(|line| line.contains("\"kind\":\"zeo.timings.v1\""))
        .unwrap_or_else(|| panic!("missing timings: {stderr}"));
    let counts = serde_json::from_str::<serde_json::Value>(timing).unwrap()["counts"].clone();
    let code = Command::new(output).status().unwrap().code();
    (counts, code, stderr)
}

#[test]
fn links_prebuilt_archive_without_scratch_copies_and_invalidates_on_change() {
    let work = Workspace::new("zeo-interop");
    let pad_c = work.0.join("pad.c");
    let obj_ext = if cfg!(windows) { "obj" } else { "o" };
    let pad_obj = work.0.join(format!("pad.{obj_ext}"));
    common::write_source(
        &pad_c,
        "const unsigned char zeo_big_pad[1024 * 1024] = { 1 };\n",
    )
    .unwrap();
    let compiler =
        std::env::var_os("CC").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
    let is_cl = Path::new(&compiler)
        .file_stem()
        .is_some_and(|stem| stem.eq_ignore_ascii_case("cl"));
    let is_msvc_driver = is_cl
        || Path::new(&compiler)
            .file_stem()
            .is_some_and(|stem| stem.eq_ignore_ascii_case("clang-cl"));
    let mut compile = Command::new(&compiler);
    if is_msvc_driver {
        compile
            .args(["/nologo", "/std:c11", "/c"])
            .arg(&pad_c)
            .arg(format!("/Fo{}", pad_obj.display()));
    } else {
        compile
            .args(["-std=c11", "-c"])
            .arg(&pad_c)
            .arg("-o")
            .arg(&pad_obj);
    }
    success(&compile.output().unwrap());

    let api_zeo = work.0.join("api.zeo");
    let lib_ext = if cfg!(windows) { "lib" } else { "a" };
    let archive = work.0.join(format!("big.{lib_ext}"));
    let build_archive = |value: i32| {
        common::write_source(
            &api_zeo,
            format!("export C fn answer() -> i32 {{ return {value}; }}\n"),
        )
        .unwrap();
        let res = common::zeo_bin()
            .arg("build")
            .arg(&api_zeo)
            .arg("-o")
            .arg(&archive)
            .args(["--kind", "static-library", "--link-input"])
            .arg(&pad_obj)
            .output()
            .unwrap();
        success(&res);
        assert!(
            std::fs::metadata(&archive).unwrap().len() >= 1024 * 1024,
            "expected >= 1 MiB archive"
        );
    };
    build_archive(42);

    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/helper")).unwrap();
    let manifest = work.0.join("package.toml");
    common::write_source(
        &manifest,
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    let helper = work.0.join("src/helper/helper.zeo");
    common::write_source(&helper, "pub fn delta() -> i32 { return 0; }\n").unwrap();
    common::write_source(
        work.0.join("src/app/main.zeo"),
        "use helper;\nextern C fn answer() -> i32;\nfn main() -> i32 { unsafe { return answer() + helper.delta(); } }\n",
    )
    .unwrap();
    let cache_dir = work.0.join("cache");
    let output = work.0.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let build_app = || {
        let res = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&output)
            .args(["--target", "app", "--cache-dir"])
            .arg(&cache_dir)
            .arg("--link-input")
            .arg(&archive)
            .arg("--explain")
            .output()
            .unwrap();
        success(&res);
        String::from_utf8_lossy(&res.stderr).to_string()
    };

    build_app();
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(42));
    for entry in std::fs::read_dir(&cache_dir).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with("foreign-"), "unexpected {name}");
    }

    let warm = build_app();
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(42));
    if is_cl {
        assert!(warm.contains("link: reused"), "{warm}");
    }

    common::write_source(&helper, "pub fn delta() -> i32 { return 1; }\n").unwrap();
    build_app();
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(43));

    build_archive(50);
    build_app();
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(51));
}

#[test]
fn fast_linker_and_incremental_link_preserve_objects_pdb_and_atomicity() {
    let work = Workspace::new("zeo-interop");
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/helper")).unwrap();
    let manifest = work.0.join("package.toml");
    common::write_source(
        &manifest,
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    let helper = work.0.join("src/helper/helper.zeo");
    common::write_source(&helper, "pub fn delta() -> i32 { return 2; }\n").unwrap();
    let main_zeo = work.0.join("src/app/main.zeo");
    common::write_source(
        &main_zeo,
        "use helper;\nfn main() -> i32 { return 40 + helper.delta(); }\n",
    )
    .unwrap();
    let output = work.0.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let cache_dir = work.0.join("cache");

    let run_build = |extra_args: &[&str], custom_cc: Option<&Path>| {
        let mut cmd = common::zeo_bin();
        cmd.arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&output)
            .args(["--target", "app", "--cache-dir"])
            .arg(&cache_dir)
            .args(["--timings", "--explain"])
            .args(extra_args);
        if let Some(cc) = custom_cc {
            cmd.env("CC", cc);
        }
        cmd.output().unwrap()
    };
    let counts_of = |res: &std::process::Output| {
        let stderr = String::from_utf8_lossy(&res.stderr);
        let line = stderr
            .lines()
            .find(|line| line.contains("\"kind\":\"zeo.timings.v1\""))
            .unwrap_or_else(|| panic!("missing timings: {stderr}"));
        serde_json::from_str::<serde_json::Value>(line).unwrap()["counts"].clone()
    };
    let exit_code = || Command::new(&output).status().unwrap().code();
    let has_valid_pdb = |dir: &Path| -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let path = entry.path();
            path.extension().is_some_and(|ext| ext == "pdb")
                && std::fs::read(&path).is_ok_and(|bytes| {
                    bytes.starts_with(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0")
                })
        })
    };
    let has_extension_under = |dir: &Path, target_ext: &str| -> bool {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            let slot = entry.path();
            slot.is_dir()
                && std::fs::read_dir(&slot).is_ok_and(|files| {
                    files.flatten().any(|file| {
                        file.path()
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case(target_ext))
                    })
                })
        })
    };

    let system_res = run_build(&["--linker", "system"], None);
    success(&system_res);
    assert_eq!(exit_code(), Some(42));

    let compiler =
        std::env::var_os("CC").unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
    let stem = Path::new(&compiler)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let is_cl = cfg!(windows) && stem == "cl";
    let has_lld = if is_cl || (cfg!(windows) && stem == "clang-cl") {
        zeo_build::native::probe_lld_link(Path::new(&compiler), &[]).is_some()
    } else {
        zeo_build::native::probe_gnu_linker(
            Path::new(&compiler),
            zeo_build::native::LinkerKind::Lld,
            &[],
        )
        .is_some()
    };
    if has_lld {
        let lld_res = run_build(&["--linker", "lld"], None);
        success(&lld_res);
        assert_eq!(exit_code(), Some(42));
        let lld_counts = counts_of(&lld_res);
        assert!(
            lld_counts["compiled_objects"].is_null(),
            "switching linker should reuse compiled objects: {lld_counts}"
        );
        assert_eq!(lld_counts["fast_linker_links"], 1, "{lld_counts}");
        if cfg!(windows) {
            assert!(has_valid_pdb(&cache_dir.join("links")));
        }

        common::write_source(&helper, "pub fn delta() -> i32 { return 5; }\n").unwrap();
        let lld_edit = run_build(&["--linker", "lld"], None);
        success(&lld_edit);
        assert_eq!(exit_code(), Some(45));
    }

    if is_cl {
        common::write_source(&helper, "pub fn delta() -> i32 { return 2; }\n").unwrap();
        let inc1 = run_build(&["--linker", "system", "--incremental-link"], None);
        success(&inc1);
        assert_eq!(exit_code(), Some(42));
        let inc1_counts = counts_of(&inc1);
        assert_eq!(inc1_counts["incremental_links"], 1, "{inc1_counts}");
        assert!(has_extension_under(
            &cache_dir.join("incremental-links"),
            "ilk"
        ));
        assert!(has_valid_pdb(&cache_dir.join("links")));

        common::write_source(&helper, "pub fn delta() -> i32 { return 7; }\n").unwrap();
        let inc2 = run_build(&["--linker", "system", "--incremental-link"], None);
        success(&inc2);
        assert_eq!(exit_code(), Some(47));
        assert_eq!(counts_of(&inc2)["incremental_links"], 1);

        common::write_source(
            &main_zeo,
            "use helper;\nextern C fn missing_incremental_symbol() -> i32;\nfn main() -> i32 { unsafe { return missing_incremental_symbol() + helper.delta(); } }\n",
        )
        .unwrap();
        let failed = run_build(&["--linker", "system", "--incremental-link"], None);
        assert!(!failed.status.success());
        assert_eq!(exit_code(), Some(47));

        common::write_source(
            &main_zeo,
            "use helper;\nfn main() -> i32 { return 40 + helper.delta(); }\n",
        )
        .unwrap();
        let recovered = run_build(&["--linker", "system", "--incremental-link"], None);
        success(&recovered);
        assert_eq!(exit_code(), Some(47));

        let ltcg1 = run_build(&["--linker", "system", "--lto", "thin"], None);
        success(&ltcg1);
        assert_eq!(exit_code(), Some(47));
        assert_eq!(counts_of(&ltcg1)["incremental_links"], 1);
        assert!(has_extension_under(
            &cache_dir.join("incremental-links"),
            "iobj"
        ));
        assert!(has_extension_under(
            &cache_dir.join("incremental-links"),
            "ipdb"
        ));

        common::write_source(&helper, "pub fn delta() -> i32 { return 8; }\n").unwrap();
        let ltcg2 = run_build(&["--linker", "system", "--lto", "thin"], None);
        success(&ltcg2);
        assert_eq!(exit_code(), Some(48));

        let llvm_clang_cl = Path::new(r"C:\Program Files\LLVM\bin\clang-cl.exe");
        let llvm_lld = Path::new(r"C:\Program Files\LLVM\bin\lld-link.exe");
        if llvm_clang_cl.is_file() && llvm_lld.is_file() && std::env::var_os("INCLUDE").is_some() {
            let thin1 = run_build(&["--lto", "thin", "--linker", "lld"], Some(llvm_clang_cl));
            success(&thin1);
            assert_eq!(exit_code(), Some(48));
            assert_eq!(counts_of(&thin1)["thinlto_links"], 1);
            assert!(
                std::fs::read_dir(cache_dir.join("thinlto"))
                    .is_ok_and(|mut entries| entries.next().is_some())
            );
            common::write_source(&helper, "pub fn delta() -> i32 { return 9; }\n").unwrap();
            let thin2 = run_build(&["--lto", "thin", "--linker", "lld"], Some(llvm_clang_cl));
            success(&thin2);
            assert_eq!(exit_code(), Some(49));
        }
    } else if !cfg!(windows) {
        let clang_bin = if stem.contains("clang") {
            std::path::PathBuf::from(&compiler)
        } else {
            std::path::PathBuf::from("clang")
        };
        if zeo_build::native::probe_gnu_linker(&clang_bin, zeo_build::native::LinkerKind::Lld, &[])
            .is_some()
        {
            common::write_source(&helper, "pub fn delta() -> i32 { return 3; }\n").unwrap();
            let thin1 = run_build(&["--lto", "thin", "--linker", "lld"], Some(&clang_bin));
            success(&thin1);
            assert_eq!(exit_code(), Some(43));
            assert_eq!(counts_of(&thin1)["thinlto_links"], 1);
            assert!(
                std::fs::read_dir(cache_dir.join("thinlto"))
                    .is_ok_and(|mut entries| entries.next().is_some())
            );
            common::write_source(&helper, "pub fn delta() -> i32 { return 4; }\n").unwrap();
            let thin2 = run_build(&["--lto", "thin", "--linker", "lld"], Some(&clang_bin));
            success(&thin2);
            assert_eq!(exit_code(), Some(44));
        }
    }
}

#[test]
fn rejects_build_output_overwriting_link_input_or_native_asset() {
    let work = Workspace::new("zeo-link-input-overwrite");
    let source = work.0.join("lib.zeo");
    common::write_source(&source, "pub fn answer() -> i32 { return 42; }\n").unwrap();

    let sentinel = b"sentinel-link-input";
    let direct_ext = if cfg!(windows) { "lib" } else { "a" };
    let direct_input = work.0.join(format!("existing.{direct_ext}"));
    std::fs::write(&direct_input, sentinel).unwrap();

    let direct_res = common::zeo_bin()
        .arg("build")
        .arg(&source)
        .arg("-o")
        .arg(&direct_input)
        .args(["--kind", "static-library", "--link-input"])
        .arg(&direct_input)
        .output()
        .unwrap();
    assert!(!direct_res.status.success());
    assert!(
        String::from_utf8_lossy(&direct_res.stderr)
            .contains("output must differ from every link input"),
        "stderr was: {}",
        String::from_utf8_lossy(&direct_res.stderr)
    );
    assert_eq!(std::fs::read(&direct_input).unwrap(), sentinel);

    if cfg!(windows) {
        let import_lib = work.0.join("shared.lib");
        let shared_out = work.0.join("shared.dll");
        std::fs::write(&import_lib, sentinel).unwrap();
        let shared_res = common::zeo_bin()
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&shared_out)
            .args(["--kind", "shared-library", "--link-input"])
            .arg(&import_lib)
            .output()
            .unwrap();
        assert!(!shared_res.status.success());
        assert!(
            String::from_utf8_lossy(&shared_res.stderr)
                .contains("output must differ from every link input"),
            "stderr was: {}",
            String::from_utf8_lossy(&shared_res.stderr)
        );
        assert_eq!(std::fs::read(&import_lib).unwrap(), sentinel);
    }

    if let Some((host, ext)) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some(("windows-x64", "lib")),
        ("windows", "aarch64") => Some(("windows-arm64", "lib")),
        ("linux", "x86_64") => Some(("linux-x64", "a")),
        ("linux", "aarch64") => Some(("linux-arm64", "a")),
        ("macos", "aarch64") => Some(("macos-arm64", "a")),
        _ => None,
    } {
        let pkg = work.0.join("pkg");
        std::fs::create_dir_all(pkg.join("src/app")).unwrap();
        std::fs::create_dir_all(pkg.join("src/native")).unwrap();
        common::write_source(
            pkg.join("package.toml"),
            format!(
                "manifest-version = 1\n[native-assets.{host}]\nlink-inputs = ['src/native/answer.{ext}']\n[package]\nname = 'pkg'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'static-library'\nroot-module = 'app'\n"
            ),
        )
        .unwrap();
        common::write_source(
            pkg.join("src/app/lib.zeo"),
            "pub fn answer() -> i32 { return 42; }\n",
        )
        .unwrap();
        let asset_path = pkg.join(format!("src/native/answer.{ext}"));
        std::fs::write(&asset_path, sentinel).unwrap();
        let manifest = pkg.join("package.toml");
        success(
            &common::zeo_bin()
                .arg("lock")
                .arg(&manifest)
                .output()
                .unwrap(),
        );
        let asset_res = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&asset_path)
            .args(["--target", "app", "--locked"])
            .output()
            .unwrap();
        assert!(!asset_res.status.success());
        assert!(
            String::from_utf8_lossy(&asset_res.stderr)
                .contains("output must differ from every link input"),
            "stderr was: {}",
            String::from_utf8_lossy(&asset_res.stderr)
        );
        assert_eq!(std::fs::read(&asset_path).unwrap(), sentinel);
    }
}

#[test]
fn native_include_closure_invalidates_across_include_roots_and_macros() {
    let work = Workspace::new("zeo-include-closure-soundness");
    let inc_early = work.0.join("inc_early");
    let inc_late = work.0.join("inc_late");
    let src_dir = work.0.join("src");
    let app_dir = src_dir.join("app");
    std::fs::create_dir_all(&inc_early).unwrap();
    std::fs::create_dir_all(&inc_late).unwrap();
    std::fs::create_dir_all(&app_dir).unwrap();

    // Case 1: header inside compiler include root uses __has_include, plus quoted shadow in earlier root.
    common::write_source(
        inc_late.join("opt_root.h"),
        "#if __has_include(\"optional.h\")\n#define OPT_VAL 2\n#else\n#define OPT_VAL 1\n#endif\n",
    )
    .unwrap();
    common::write_source(inc_late.join("quoted.h"), "#define QUOTED_VAL 10\n").unwrap();
    common::write_source(
        src_dir.join("probe.c"),
        "#include <opt_root.h>\n#include \"quoted.h\"\nint probe_value(void) { return OPT_VAL + QUOTED_VAL; }\n",
    )
    .unwrap();
    common::write_source(
        work.0.join("package.toml"),
        "manifest-version = 1\nnative-sources = ['src/probe.c']\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    common::write_source(
        app_dir.join("main.zeo"),
        "extern C fn probe_value() -> i32;\nfn main() -> i32 { unsafe { return probe_value(); } }\n",
    )
    .unwrap();

    let manifest = work.0.join("package.toml");
    let exe = work.0.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let cache = work.0.join("cache");
    let mut search_paths = vec![inc_early.clone(), inc_late.clone()];
    let include_env = if cfg!(windows) {
        if let Some(existing) = std::env::var_os("INCLUDE") {
            search_paths.extend(std::env::split_paths(&existing));
        }
        std::env::join_paths(search_paths).unwrap()
    } else {
        std::env::join_paths(search_paths).unwrap()
    };

    let build_with_env = |extra_cc: Option<&Path>| {
        let mut cmd = common::zeo_bin();
        cmd.arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&exe)
            .args(["--target", "app", "--profile", "iteration", "--cache-dir"])
            .arg(&cache);
        if cfg!(windows) {
            cmd.env("INCLUDE", &include_env);
        } else {
            cmd.env("CPATH", &include_env);
        }
        if let Some(cc) = extra_cc {
            cmd.env("CC", cc);
        }
        let res = cmd.output().unwrap();
        success(&res);
        Command::new(&exe).status().unwrap().code()
    };

    let mut compilers: Vec<Option<std::path::PathBuf>> = vec![None];
    if cfg!(windows) {
        let clang_cl = std::path::Path::new(r"C:\Program Files\LLVM\bin\clang-cl.exe");
        if clang_cl.is_file() {
            compilers.push(Some(clang_cl.to_path_buf()));
        }
    } else {
        let clang = std::path::Path::new("/usr/bin/clang");
        if clang.is_file() {
            compilers.push(Some(clang.to_path_buf()));
        }
    }

    for (idx, cc) in compilers.into_iter().enumerate() {
        let optional = inc_early.join("optional.h");
        let early_quoted = inc_early.join("quoted.h");
        let _ = std::fs::remove_file(&optional);
        let _ = std::fs::remove_file(&early_quoted);
        if cache.exists() {
            std::fs::remove_dir_all(&cache).unwrap();
        }
        assert_eq!(build_with_env(cc.as_deref()), Some(11), "cold idx={idx}");

        common::write_source(&optional, "/* appears */\n").unwrap();
        assert_eq!(
            build_with_env(cc.as_deref()),
            Some(12),
            "optional header creation must invalidate idx={idx}"
        );

        common::write_source(&early_quoted, "#define QUOTED_VAL 20\n").unwrap();
        assert_eq!(
            build_with_env(cc.as_deref()),
            Some(22),
            "earlier include root shadow must invalidate idx={idx}"
        );
    }
}

#[test]
fn incremental_slot_staging_clang_lto_static_archives_and_cpp_linker_matching() {
    let work = Workspace::new("zeo-lto-and-slots");
    let src = work.0.join("src");
    std::fs::create_dir_all(src.join("app")).unwrap();
    std::fs::create_dir_all(src.join("helper")).unwrap();
    std::fs::create_dir_all(src.join("extra")).unwrap();
    common::write_source(
        work.0.join("package.toml"),
        "manifest-version = 1\nnative-sources = ['src/native.c']\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    common::write_source(
        src.join("native.c"),
        "int native_part(void) { return 10; }\n",
    )
    .unwrap();
    common::write_source(
        src.join("extra/extra.zeo"),
        "pub fn extra_val() -> i32 { return 30; }\n",
    )
    .unwrap();
    common::write_source(
        src.join("helper/helper.zeo"),
        "pub fn delta() -> i32 { return 2; }\n",
    )
    .unwrap();
    common::write_source(
        src.join("app/main.zeo"),
        "use helper;\nuse extra;\nextern C fn native_part() -> i32;\nfn main() -> i32 { unsafe { return native_part() + extra.extra_val() + helper.delta(); } }\n",
    )
    .unwrap();
    let manifest = work.0.join("package.toml");
    let exe = work.0.join(format!("app{}", std::env::consts::EXE_SUFFIX));
    let cache = work.0.join("cache");

    if cfg!(windows) && std::env::var_os("CC").is_none() {
        let inc1 = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&exe)
            .args([
                "--target",
                "app",
                "--linker",
                "system",
                "--incremental-link",
                "--cache-dir",
            ])
            .arg(&cache)
            .output()
            .unwrap();
        success(&inc1);
        assert_eq!(Command::new(&exe).status().unwrap().code(), Some(42));

        let slot_pdbs: Vec<_> = std::fs::read_dir(cache.join("links"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdb"))
                    && path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("slot-"))
            })
            .collect();
        assert_eq!(slot_pdbs.len(), 1, "expected slot PDB in cache/links");
        assert!(
            std::fs::read(&slot_pdbs[0])
                .unwrap()
                .starts_with(b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0")
        );

        let slot_dir = std::fs::read_dir(cache.join("incremental-links"))
            .unwrap()
            .flatten()
            .map(|entry| entry.path())
            .find(|p| p.is_dir())
            .unwrap();
        let objs_dir = slot_dir.join("objs");
        let before_mtimes: std::collections::BTreeMap<String, std::time::SystemTime> =
            std::fs::read_dir(&objs_dir)
                .unwrap()
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    (path.extension().is_some_and(|e| e == "obj")).then(|| {
                        (
                            path.file_name().unwrap().to_string_lossy().into_owned(),
                            std::fs::metadata(&path).unwrap().modified().unwrap(),
                        )
                    })
                })
                .collect();
        assert!(
            before_mtimes.keys().any(|k| k == "native_0000.obj")
                && before_mtimes
                    .keys()
                    .filter(|k| k.starts_with("zeo_"))
                    .count()
                    >= 3,
            "unexpected staged objects: {before_mtimes:?}"
        );

        std::thread::sleep(std::time::Duration::from_millis(25));
        common::write_source(
            src.join("helper/helper.zeo"),
            "pub fn delta() -> i32 { return 5; }\n",
        )
        .unwrap();
        let inc2 = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&exe)
            .args([
                "--target",
                "app",
                "--linker",
                "system",
                "--incremental-link",
                "--cache-dir",
            ])
            .arg(&cache)
            .output()
            .unwrap();
        success(&inc2);
        assert_eq!(Command::new(&exe).status().unwrap().code(), Some(45));

        let after_mtimes: std::collections::BTreeMap<String, std::time::SystemTime> =
            std::fs::read_dir(&objs_dir)
                .unwrap()
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    (path.extension().is_some_and(|e| e == "obj")).then(|| {
                        (
                            path.file_name().unwrap().to_string_lossy().into_owned(),
                            std::fs::metadata(&path).unwrap().modified().unwrap(),
                        )
                    })
                })
                .collect();
        assert_eq!(before_mtimes.len(), after_mtimes.len());
        let unchanged = before_mtimes
            .iter()
            .filter(|(name, mtime)| after_mtimes.get(*name) == Some(*mtime))
            .count();
        let changed = before_mtimes
            .iter()
            .filter(|(name, mtime)| after_mtimes.get(*name) != Some(*mtime))
            .count();
        assert!(
            unchanged >= 3,
            "expected unchanged units + native.c to keep mtimes"
        );
        assert_eq!(
            changed, 1,
            "expected only edited helper unit staged obj to update"
        );
    }

    if cfg!(windows) {
        let clang_exe = Path::new(r"C:\Program Files\LLVM\bin\clang.exe");
        let clang_cl = Path::new(r"C:\Program Files\LLVM\bin\clang-cl.exe");
        let lld_link = Path::new(r"C:\Program Files\LLVM\bin\lld-link.exe");
        if clang_exe.is_file() && lld_link.is_file() {
            let clang_cache = work.0.join("clang-cache");
            let thin_res = common::zeo_bin()
                .arg("build")
                .arg(&manifest)
                .arg("-o")
                .arg(&exe)
                .args([
                    "--target",
                    "app",
                    "--lto",
                    "thin",
                    "--linker",
                    "lld",
                    "--cache-dir",
                ])
                .arg(&clang_cache)
                .env("CC", clang_exe)
                .output()
                .unwrap();
            success(&thin_res);
            assert_eq!(Command::new(&exe).status().unwrap().code(), Some(45));
            assert!(
                std::fs::read_dir(clang_cache.join("thinlto"))
                    .is_ok_and(|mut entries| entries.next().is_some())
            );
        }
        if clang_cl.is_file() && lld_link.is_file() && std::env::var_os("INCLUDE").is_some() {
            let ship_cache = work.0.join("clang-cl-ship");
            let ship_res = common::zeo_bin()
                .arg("build")
                .arg(&manifest)
                .arg("-o")
                .arg(&exe)
                .args(["--target", "app", "--profile", "shipping", "--cache-dir"])
                .arg(&ship_cache)
                .env("CC", clang_cl)
                .output()
                .unwrap();
            success(&ship_res);
            assert_eq!(Command::new(&exe).status().unwrap().code(), Some(45));
        }
    }

    // Static library produced by Clang under --profile shipping must link with plain non-LTO cc/cl.
    let lib_src = work.0.join("lib_pkg/src/libmod");
    std::fs::create_dir_all(&lib_src).unwrap();
    common::write_source(
        work.0.join("lib_pkg/package.toml"),
        "manifest-version = 1\n[package]\nname = 'libpkg'\nversion = '0.1.0'\nsource-root = 'src'\n[targets.lib]\nkind = 'static-library'\nroot-module = 'libmod'\n",
    )
    .unwrap();
    common::write_source(
        lib_src.join("lib.zeo"),
        "export C fn exported_answer() -> i32 { return 42; }\n",
    )
    .unwrap();
    let clang_driver = if cfg!(windows) {
        Path::new(r"C:\Program Files\LLVM\bin\clang.exe")
    } else {
        Path::new("/usr/bin/clang")
    };
    if clang_driver.is_file() {
        let lib_ext = if cfg!(windows) { "lib" } else { "a" };
        let archive = work.0.join(format!("libexported.{lib_ext}"));
        let ar_build = common::zeo_bin()
            .arg("build")
            .arg(work.0.join("lib_pkg/package.toml"))
            .arg("-o")
            .arg(&archive)
            .args(["--target", "lib", "--profile", "shipping"])
            .env("CC", clang_driver)
            .output()
            .unwrap();
        success(&ar_build);

        let driver_c = work.0.join("c_consumer.c");
        let consumer_exe = work
            .0
            .join(format!("c_consumer{}", std::env::consts::EXE_SUFFIX));
        common::write_source(
            &driver_c,
            "int exported_answer(void);\nint main(void) { return exported_answer(); }\n",
        )
        .unwrap();
        if cfg!(windows) {
            let clang_cl = Path::new(r"C:\Program Files\LLVM\bin\clang-cl.exe");
            if clang_cl.is_file() && std::env::var_os("INCLUDE").is_some() {
                let archive_cl = work.0.join("exported_cl.lib");
                let ar_cl_build = common::zeo_bin()
                    .arg("build")
                    .arg(work.0.join("lib_pkg/package.toml"))
                    .arg("-o")
                    .arg(&archive_cl)
                    .args(["--target", "lib", "--profile", "shipping"])
                    .env("CC", clang_cl)
                    .output()
                    .unwrap();
                success(&ar_cl_build);
                let consumer_zeo = work.0.join("consumer.zeo");
                common::write_source(
                    &consumer_zeo,
                    "extern C fn exported_answer() -> i32;\nfn main() -> i32 { unsafe { return exported_answer(); } }\n",
                )
                .unwrap();
                let link_msvc = common::zeo_bin()
                    .arg("build")
                    .arg(&consumer_zeo)
                    .arg("-o")
                    .arg(&consumer_exe)
                    .args(["--link-input"])
                    .arg(&archive_cl)
                    .env_remove("CC")
                    .output()
                    .unwrap();
                success(&link_msvc);
                assert_eq!(
                    Command::new(&consumer_exe).status().unwrap().code(),
                    Some(42)
                );
            }
        } else {
            let link_cc = Command::new("cc")
                .arg(&driver_c)
                .arg(&archive)
                .arg("-lm")
                .arg("-o")
                .arg(&consumer_exe)
                .output()
                .unwrap();
            success(&link_cc);
            assert_eq!(
                Command::new(&consumer_exe).status().unwrap().code(),
                Some(42)
            );

            let custom_cc = work.0.join("custom-cc");
            #[cfg(target_os = "macos")]
            {
                let clang = Command::new("xcrun")
                    .args(["--find", "clang"])
                    .output()
                    .unwrap();
                success(&clang);
                let path = String::from_utf8(clang.stdout).unwrap();
                std::os::unix::fs::symlink(path.trim(), &custom_cc).unwrap();
            }
            #[cfg(not(target_os = "macos"))]
            std::fs::copy(clang_driver, &custom_cc).unwrap();
            let custom_exe = work.0.join("custom_cc_app");
            let custom_res = common::zeo_bin()
                .arg("build")
                .arg(&manifest)
                .arg("-o")
                .arg(&custom_exe)
                .args(["--target", "app", "--lto", "thin", "--timings"])
                .env("CC", &custom_cc)
                .output()
                .unwrap();
            success(&custom_res);
            assert_eq!(Command::new(&custom_exe).status().unwrap().code(), Some(42));
        }
    }

    // Non-MSVC C++ interop matches sibling C++ driver and rejects LTO mismatch cleanly.
    if !cfg!(windows) && clang_driver.is_file() && Path::new("/usr/bin/clang++").is_file() {
        let cpp_pkg = work.0.join("cpp_pkg");
        std::fs::create_dir_all(cpp_pkg.join("src/app")).unwrap();
        common::write_source(
            cpp_pkg.join("src/bridge.cpp"),
            "extern \"C\" int cpp_value() { return 42; }\n",
        )
        .unwrap();
        common::write_source(
            cpp_pkg.join("src/app/main.zeo"),
            "extern C fn cpp_value() -> i32;\nfn main() -> i32 { unsafe { return cpp_value(); } }\n",
        )
        .unwrap();
        common::write_source(
            cpp_pkg.join("package.toml"),
            "manifest-version = 1\n[package]\nname = 'cpppkg'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\nsources = ['src/bridge.cpp']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
        )
        .unwrap();
        let cpp_exe = work.0.join("cpp_app");
        let cpp_cache = work.0.join("cpp_cache");
        let ok_res = common::zeo_bin()
            .arg("build")
            .arg(cpp_pkg.join("package.toml"))
            .arg("-o")
            .arg(&cpp_exe)
            .args(["--target", "app", "--profile", "shipping", "--cache-dir"])
            .arg(&cpp_cache)
            .env("CC", clang_driver)
            .env_remove("CXX")
            .output()
            .unwrap();
        success(&ok_res);
        assert_eq!(Command::new(&cpp_exe).status().unwrap().code(), Some(42));

        let gxx = Path::new("/usr/bin/g++");
        if zeo_build::native::probe_driver_kind(gxx, false, &[])
            == Some(zeo_build::native::DriverKind::Gcc)
        {
            let mismatch_res = common::zeo_bin()
                .arg("build")
                .arg(cpp_pkg.join("package.toml"))
                .arg("-o")
                .arg(&cpp_exe)
                .args(["--target", "app", "--profile", "shipping", "--cache-dir"])
                .arg(&cpp_cache)
                .env("CC", clang_driver)
                .env("CXX", gxx)
                .output()
                .unwrap();
            assert!(!mismatch_res.status.success());
            let stderr = String::from_utf8_lossy(&mismatch_res.stderr);
            assert!(
                stderr.contains("does not match C compiler"),
                "expected clear LTO mismatch diagnostic: {stderr}"
            );
        }
    }
}
