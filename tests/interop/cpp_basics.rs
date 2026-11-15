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
    let zeo = env!("CARGO_BIN_EXE_zeo");
    success(
        &Command::new(zeo)
            .arg("check")
            .arg(&source)
            .output()
            .unwrap(),
    );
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

    let verbose = Command::new(zeo)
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
    for (member, expected) in [("secret", "not public"), ("items", "scalars only")] {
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
    common::write_source(&source, "use std; cpp import native from \"flags.hpp\" { macro DEMO_COUNT as count; macro DEMO_ENABLED as enabled; macro DEMO_LABEL as label; macro DEMO_HALF as half; macro DEMO_NEG as neg; }\nfn main() -> i32 { if std.text.len(native.label) != 5 || native.half != 0.5 || native.neg != -0.5 { return 1; } if native.enabled { return native.count; } return 2; }\n").unwrap();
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
        common::write_source(&manifest, format!("manifest-version = 1\n[package]\nname = 'cpp-defines'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\nsources = ['src/native/flags.cpp']\ndefines = {{ DEMO_BASE = '{base}' }}\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n")).unwrap()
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
