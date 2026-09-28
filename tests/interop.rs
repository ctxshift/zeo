mod support;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Workspace(PathBuf);

impl Workspace {
    fn build(&self, source: &Path, output: &Path, kind: &str, inputs: &[&Path]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_zeo"));
        command
            .arg("build")
            .arg(source)
            .arg("-o")
            .arg(output)
            .args(["--kind", kind, "--explain"]);
        for input in inputs {
            command.arg("--link-input").arg(input);
        }
        command.output().unwrap()
    }
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "zeo interop {} {}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn emit(&self, source: &str) -> Output {
        let input = self.0.join("input.zeo");
        support::write(&input, source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("emit-c")
            .arg(input)
            .arg("-o")
            .arg(self.0.join("output.c"))
            .output()
            .unwrap()
    }

    fn native(&self, sources: &[&Path], optimized: bool) -> PathBuf {
        let compiler = std::env::var_os("CC")
            .unwrap_or_else(|| if cfg!(windows) { "cl" } else { "cc" }.into());
        let msvc = matches!(
            Path::new(&compiler)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_ascii_lowercase()
                .as_str(),
            "cl" | "clang-cl"
        );
        let executable = self.0.join(if cfg!(windows) {
            "fixture.exe"
        } else {
            "fixture"
        });
        let mut command = Command::new(compiler);
        command.current_dir(&self.0);
        if msvc {
            command
                .args(["/nologo", "/std:c11", if optimized { "/O2" } else { "/Od" }])
                .arg(format!("/Fe{}", executable.display()));
        } else {
            command
                .args([
                    "-std=c11",
                    "-pedantic-errors",
                    if optimized { "-O2" } else { "-O0" },
                ])
                .arg("-o")
                .arg(&executable);
        }
        command.args(sources);
        success(&command.output().unwrap());
        executable
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn invalid_libclang_path_identifies_the_setting_and_recovery() {
    let work = Workspace::new();
    let source = work.0.join("main.zeo");
    support::write(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    support::write(
        work.0.join("math.hpp"),
        "namespace demo { int answer(int) noexcept; }\n",
    )
    .unwrap();
    for invalid in [
        work.0.join("missing-directory"),
        work.0.join("missing-library.dll"),
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&plain, "fn main() -> i32 { return 0; }").unwrap();
    success(
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("check")
            .arg(&plain)
            .env("LIBCLANG_PATH", work.0.join("missing-directory"))
            .output()
            .unwrap(),
    );
}

#[test]
fn unresolved_c_symbol_points_to_the_zeo_declaration() {
    let work = Workspace::new();
    let source = work.0.join("input.zeo");
    support::write(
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
    let work = Workspace::new();
    support::write(
        work.0.join("api.hpp"),
        "namespace demo { inline int answer(int value) noexcept { return value + 1; } struct Counter { int value; Counter(int initial) : value(initial) {} ~Counter() noexcept {} int read() const noexcept { return value; } }; struct Other { int read() const noexcept { return 99; } }; struct Unused { Unused(int); Unused(double); }; }\n",
    ).unwrap();
    let source = work.0.join("main.zeo");
    support::write(&source, "cpp import api from \"api.hpp\";\nfn main() -> i32 { unsafe { match api.Counter(40) { Result.Ok(owner) => { defer api.destroy(move owner); match api.Other() { Result.Ok(other) => { defer api.destroy(move other); if api.read(&other) != 99 { return 2; } return api.answer(api.read(&owner)); } Result.Err(_) => { return 3; } } } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let executable = work
        .0
        .join(format!("cpp-inferred{}", std::env::consts::EXE_SUFFIX));
    let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&source, "cpp import api from \"api.hpp\";\nfn main() -> i32 { unsafe { match api.Counter_new(40) { Result.Ok(owner) => { defer api.Counter_release(move owner); return api.read(40); } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let invalid = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&source, "cpp import api from \"api.hpp\";\nfn read(value: &api.Counter) -> i32 { return api.read(value); }\nfn main() -> i32 { return 0; }\n").unwrap();
    let invalid = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(work.0.join("api.hpp"), "namespace demo { inline int read(int value) noexcept { return value; } struct Counter { Counter() {} ~Counter() noexcept {} int read() const noexcept { return 40; } }; }\n").unwrap();
    support::write(&source, "cpp import api from \"api.hpp\";\nfn main() -> i32 { unsafe { match api.Counter_new() { Result.Ok(owner) => { defer api.Counter_release(move owner); return api.read(&owner); } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let invalid = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    support::write(
        work.0.join("math.hpp"),
        "namespace demo { inline int answer(int value) noexcept { return value + 1; } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    support::write(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer(42); } }\n",
    )
    .unwrap();
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(43));
    let plain = work.0.join("plain.zeo");
    support::write(&plain, "fn main() -> i32 { return 0; }").unwrap();
    success(
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(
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
    support::write(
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
    let work = Workspace::new();
    support::write(
        work.0.join("constants.hpp"),
        "namespace demo { enum class Mode : int { Ready = 40 }; constexpr int offset = 2; constexpr double fraction = 0.5; struct Config { static constexpr bool enabled = true; }; extern const int runtime_only; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    support::write(
        &source,
        "cpp import native from \"constants.hpp\" { demo::Mode::Ready as ready; demo::offset; demo::fraction; demo::Config::enabled; }\nfn main() -> i32 { if native.enabled && native.fraction == 0.5 { return native.ready + native.offset; } return 1; }\n",
    )
    .unwrap();
    let check = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap(),
    );
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(42));
    support::write(&source, "cpp import native from \"constants.hpp\" { demo::runtime_only; }\nfn main() -> i32 { return native.runtime_only; }\n").unwrap();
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
    let work = Workspace::new();
    support::write(
        work.0.join("box.hpp"),
        "namespace demo { class Box { public: int value; const int fixed; int items[2]; Box(int initial) : value(initial), fixed(2), items{0, 0} {} private: int secret; }; }\n",
    ).unwrap();
    let source = work.0.join("main.zeo");
    support::write(&source,
        "cpp import native from \"box.hpp\" { demo::Box as Box; demo::Box::value; demo::Box::fixed; }\nfn main() -> i32 { unsafe { match native.Box_new(40) { Result.Ok(owner) => { var box = move owner; const next = native.Box_value(&box) + native.Box_fixed(&box); native.Box_set_value(&mut box, next); const value = native.Box_value(&box); native.Box_release(move box); return value; } Result.Err(_) => { return 1; } } } }\n"
    ).unwrap();
    let executable = work
        .0
        .join(format!("cpp-fields{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&source, "cpp import native from \"box.hpp\" { demo::Box as Box; demo::Box::fixed; }\nfn main() -> i32 { unsafe { match native.Box_new(40) { Result.Ok(owner) => { var box = move owner; native.Box_set_fixed(&mut box, 2); native.Box_release(move box); return 0; } Result.Err(_) => { return 1; } } } }\n").unwrap();
    let rejected = Command::new(env!("CARGO_BIN_EXE_zeo"))
        .arg("check")
        .arg(&source)
        .output()
        .unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("Box_set_fixed"));
    for (member, expected) in [("secret", "not public"), ("items", "scalars only")] {
        support::write(&source, format!("cpp import native from \"box.hpp\" {{ demo::Box as Box; demo::Box::{member}; }}\nfn main() -> i32 {{ return 0; }}\n")).unwrap();
        let rejected = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    support::write(work.0.join("flags.hpp"), "#define DEMO_COUNT (40 + 2)\n#define DEMO_ENABLED true\n#define DEMO_LABEL \"ready\"\n#define DEMO_HALF 0.5f\n#define DEMO_NEG (-0.5f)\n#define DEMO_CALL(x) ((x) + 1)\n#define DEMO_CONTEXT __LINE__\n#define DEMO_NESTED DEMO_CONTEXT\n#define DEMO_NUL \"a\\0b\"\n").unwrap();
    let source = work.0.join("main.zeo");
    support::write(&source, "use std; cpp import native from \"flags.hpp\" { macro DEMO_COUNT as count; macro DEMO_ENABLED as enabled; macro DEMO_LABEL as label; macro DEMO_HALF as half; macro DEMO_NEG as neg; }\nfn main() -> i32 { if std.text.len(native.label) != 5 || native.half != 0.5 || native.neg != -0.5 { return 1; } if native.enabled { return native.count; } return 2; }\n").unwrap();
    let executable = work
        .0
        .join(format!("cpp-macros{}", std::env::consts::EXE_SUFFIX));
    let built = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&source, "cpp import native from \"flags.hpp\" { macro DEMO_COUNT; }\nfn main() -> i32 { const label = native.DEMO_LABEL; _ = label; return 0; }\n").unwrap();
    let rejected = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&source, "cpp import native from \"flags.hpp\" { macro DEMO_CALL; }\nfn main() -> i32 { return 0; }\n").unwrap();
    let rejected = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&source, "cpp import native from \"flags.hpp\" { macro DEMO_NESTED; }\nfn main() -> i32 { return 0; }\n").unwrap();
    let rejected = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&source, "cpp import native from \"flags.hpp\" { macro DEMO_NUL; }\nfn main() -> i32 { return 0; }\n").unwrap();
    let rejected = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    let manifest = work.0.join("package.toml");
    let write_manifest = |base| {
        support::write(&manifest, format!("manifest-version = 1\n[package]\nname = 'cpp-defines'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\nsources = ['src/native/flags.cpp']\ndefines = {{ DEMO_BASE = '{base}' }}\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n")).unwrap()
    };
    write_manifest(40);
    support::write(
        work.0.join("src/native/flags.hpp"),
        "#define DEMO_COUNT (DEMO_BASE + 2)\nnamespace demo { int count() noexcept; }\n",
    )
    .unwrap();
    support::write(
        work.0.join("src/native/flags.cpp"),
        "#include \"flags.hpp\"\nint demo::count() noexcept { return DEMO_COUNT; }\n",
    )
    .unwrap();
    support::write(work.0.join("src/app/main.zeo"), "cpp import native from \"flags.hpp\" { macro DEMO_COUNT; demo::count; }\nfn main() -> i32 { unsafe { if native.DEMO_COUNT != native.count() { return 1; } return native.count(); } }\n").unwrap();
    let executable = work
        .0
        .join(format!("cpp-defines{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    support::write(
        work.0.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'cpp-app'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['src/native']\nsources = ['src/native/math.cpp']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    support::write(
        work.0.join("src/native/math.hpp"),
        "namespace demo { int answer(int) noexcept; }\n",
    )
    .unwrap();
    support::write(
        work.0.join("src/native/math.cpp"),
        "#include \"math.hpp\"\nint demo::answer(int value) noexcept { return value + 1; }\n",
    )
    .unwrap();
    support::write(
        work.0.join("src/app/main.zeo"),
        "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer(42); } }\n",
    )
    .unwrap();
    let manifest = work.0.join("package.toml");
    let executable = work
        .0
        .join(format!("cpp-package{}", std::env::consts::EXE_SUFFIX));
    let output = Command::new(env!("CARGO_BIN_EXE_zeo"))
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

#[test]
fn imports_selected_c_header_declarations() {
    let work = Workspace::new();
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    support::write(
        work.0.join("package.toml"),
        "manifest-version = 1\nnative-sources = ['src/native/math.c']\n[package]\nname = 'c-app'\nversion = '0.1.0'\nsource-root = 'src'\n[c]\ninclude-dirs = ['src/native']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    ).unwrap();
    support::write(work.0.join("src/native/math.h"), "#include <stdint.h>\n#include <stddef.h>\n#define C_OFFSET 2\nenum { C_BONUS = 1 };\nuint32_t answer(size_t length, uint32_t seed);\nint inspect(const void *data);\n").unwrap();
    support::write(work.0.join("src/native/math.c"), "#include \"math.h\"\nuint32_t answer(size_t length, uint32_t seed) { return (uint32_t)length + seed + C_OFFSET + C_BONUS; }\nint inspect(const void *data) { return data != 0; }\n").unwrap();
    let zeo = work.0.join("src/app/main.zeo");
    support::write(&zeo, "c import math from \"math.h\" { answer as add; C_BONUS; macro C_OFFSET; inspect; }\nfn main() -> i32 { if math.C_BONUS != 1 || math.C_OFFSET != 2 { return 1; } unsafe { if math.add(39, 0) != 42 { return 2; } } return 0; }\n").unwrap();
    let zeo_bin = env!("CARGO_BIN_EXE_zeo");
    let check = Command::new(zeo_bin)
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
    let executable = work
        .0
        .join(format!("c-package{}", std::env::consts::EXE_SUFFIX));
    let build = Command::new(zeo_bin)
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
    support::write(
        &manifest,
        original_manifest.replace("native-sources = ['src/native/math.c']\n", ""),
    )
    .unwrap();
    let missing_native = Command::new(zeo_bin)
        .arg("build")
        .arg(&manifest)
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!missing_native.status.success());
    let report = String::from_utf8_lossy(&missing_native.stderr);
    assert!(report.contains("unresolved C symbol 'answer'"), "{report}");
    assert!(report.contains("main.zeo:1:"), "{report}");
    support::write(&manifest, original_manifest).unwrap();

    support::write(
        &zeo,
        "c import math from \"math.h\" { answer; }\nfn main() -> i32 { _ = math.answer(1, 0); return 0; }\n",
    )
    .unwrap();
    let safe_call = Command::new(zeo_bin)
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!safe_call.status.success());
    assert!(String::from_utf8_lossy(&safe_call.stderr).contains("unsafe"));

    support::write(
        &zeo,
        "c import math from \"math.h\" { answr; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let missing = Command::new(zeo_bin)
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("selection 'answr'"));
    support::write(
        work.0.join("src/native/math.h"),
        "struct Pair { int first; int second; };\nstruct Pair unsupported(void);\n",
    )
    .unwrap();
    support::write(
        &zeo,
        "c import math from \"math.h\" { unsupported; }\nfn main() -> i32 { return 0; }\n",
    )
    .unwrap();
    let unsupported = Command::new(zeo_bin)
        .arg("check")
        .arg(work.0.join("package.toml"))
        .args(["--target", "app"])
        .output()
        .unwrap();
    assert!(!unsupported.status.success());
    assert!(String::from_utf8_lossy(&unsupported.stderr).contains("unsupported C type"));
}

#[test]
fn reuses_package_cpp_objects_without_libclang() {
    let work = Workspace::new();
    std::fs::create_dir_all(work.0.join("src/app")).unwrap();
    std::fs::create_dir_all(work.0.join("src/native")).unwrap();
    support::write(
        work.0.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'cpp-app'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\nsources = ['src/native/math.cpp']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    )
    .unwrap();
    let zeo = work.0.join("src/app/main.zeo");
    let header = work.0.join("src/native/math.hpp");
    support::write(&header, "#define ANSWER 40\n").unwrap();
    support::write(
        work.0.join("src/native/math.cpp"),
        "#include \"math.hpp\"\nextern \"C\" int answer() { return ANSWER; }\n",
    )
    .unwrap();
    support::write(
        &zeo,
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
    )
    .unwrap();
    let output = work
        .0
        .join(format!("cpp-cache{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
                let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(
        &zeo,
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer() + 1; } }",
    )
    .unwrap();
    assert_eq!(build()["cpp_source_objects_reused"], 1);
    support::write(&header, "#define ANSWER 41\n").unwrap();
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
    let work = Workspace::new();
    support::write(
        work.0.join("math.hpp"),
        "#include <new>\n#include <stdexcept>\nnamespace demo { inline int answer(int code) { if (code == 1) throw std::bad_alloc(); if (code == 2) throw std::runtime_error(\"failure\"); if (code == 3) throw 7; return 42; } inline void ping(int code) { if (code) throw std::runtime_error(\"failure\"); } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    support::write(
        &source,
        "cpp import math from \"math.hpp\" { demo::answer; demo::ping; }\nfn main() -> i32 {\n    unsafe {\n        match math.answer(0) { Result.Ok(value) => { if value != 42 { return 1; } } _ => { return 2; } }\n        match math.answer(1) { Result.Err(error) => { match error { math.CppError.AllocationFailure => {} _ => { return 3; } } } _ => { return 6; } }\n        match math.answer(2) { Result.Err(error) => { match error { math.CppError.StandardException => {} _ => { return 4; } } } _ => { return 7; } }\n        match math.answer(3) { Result.Err(error) => { match error { math.CppError.UnknownException => {} _ => { return 5; } } } _ => { return 8; } }\n        match math.ping(0) { Result.Ok => {} _ => { return 9; } }\n        match math.ping(1) { Result.Err(_) => {} _ => { return 10; } }\n    }\n    return 0;\n}\n",
    )
    .unwrap();
    let output = work
        .0
        .join(format!("cpp-exceptions{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(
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
    let work = Workspace::new();
    support::write(
        work.0.join("math.hpp"),
        "namespace demo { template<class T> T twice(T value) noexcept { return value + value; } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    support::write(
        &source,
        "cpp import math from \"math.hpp\" { demo::twice<int> as twice; }\nfn main() -> i32 { unsafe { return math.twice(21); } }\n",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-template{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(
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
    let work = Workspace::new();
    support::write(
        work.0.join("counter.hpp"),
        "namespace demo { struct Counter { int value; Counter(int initial) : value(initial) {} ~Counter() noexcept {} int add(int amount) noexcept { value += amount; return value; } int read() const noexcept { return value; } int fail() { throw 1; } static int constant() noexcept { return 42; } }; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    support::write(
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
    let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(
        &source,
        "cpp import counter from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { unsafe { const opened = counter.Counter_new(40); match move opened { Result.Ok(owner) => { counter.Counter_release(move owner); return counter.Counter_read(&owner); } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let moved = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(
        &source,
        "cpp import counter from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { const opened = counter.Counter_new(40); return 0; }\n",
    )
    .unwrap();
    let safe_call = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    support::write(
        work.0.join("box.hpp"),
        "namespace demo { template<class T> struct Box { Box(T value) : value(value) {} T get() const noexcept { return value; } T value; }; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    support::write(
        &source,
        "cpp import boxes from \"box.hpp\" { demo::Box<int> as Box; }\nfn main() -> i32 { unsafe { match boxes.Box_new(42) { Result.Ok(owner) => { const value = boxes.Box_get(&owner); boxes.Box_release(move owner); return value; } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-box{}", std::env::consts::EXE_SUFFIX));
    let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    support::write(
        work.0.join("counter.hpp"),
        "namespace demo { struct Counter { int value; Counter(int initial) : value(initial) {} int read() const noexcept { return value; } }; }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    support::write(
        &source,
        "cpp import native from \"counter.hpp\" { demo::Counter as Counter; }\nfn create(value: i32) -> Result<native.Counter, native.CppError> { unsafe { return native.Counter_new(value); } }\nfn read(value: &native.Counter) -> i32 { unsafe { return native.Counter_read(value); } }\nfn close(value: native.Counter) -> void { unsafe { native.Counter_release(move value); } }\nfn main() -> i32 { match create(42) { Result.Ok(owner) => { const answer = read(&owner); close(move owner); return answer; } Result.Err(_) => { return 1; } } }\n",
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("cpp-safe{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(
        &source,
        "cpp import native from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { unsafe { match native.Counter_new(42) { Result.Ok(owner) => { const borrowed = &owner; native.Counter_release(move owner); return native.Counter_read(borrowed); } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let error = build();
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("borrow"));
    support::write(
        &source,
        "use std; cpp import native from \"counter.hpp\" { demo::Counter as Counter; }\nfn main() -> i32 { unsafe { match native.Counter_new(42) { Result.Ok(owner) => { std.thread.require_send(&owner); native.Counter_release(move owner); return 0; } Result.Err(_) => { return 1; } } } }\n",
    )
    .unwrap();
    let error = build();
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("thread-affine"));
}

#[test]
fn reuses_cpp_declarations_after_a_zeo_body_edit() {
    let work = Workspace::new();
    let header = work.0.join("math.hpp");
    support::write(
        &header,
        "namespace demo { int answer() noexcept { return 40; } }\n",
    )
    .unwrap();
    let source = work.0.join("main.zeo");
    let executable = work
        .0
        .join(format!("cpp-cache{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("build")
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .arg("--timings")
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
    support::write(&source, "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer(); } }\n").unwrap();
    let first = build();
    if String::from_utf8_lossy(&first.stderr).contains("requires libclang") {
        assert!(!first.status.success());
        return;
    }
    success(&first);
    assert_eq!(counts(&first)["cpp_import_cache_misses"], 1);
    assert_eq!(counts(&first)["cpp_adapter_objects_compiled"], 1);
    support::write(&source, "cpp import math from \"math.hpp\" { demo::answer; }\nfn main() -> i32 { unsafe { return math.answer() + 1; } }\n").unwrap();
    let second = build();
    success(&second);
    assert_eq!(counts(&second)["cpp_import_cache_hits"], 1);
    assert!(counts(&second)["cpp_import_cache_misses"].is_null());
    assert_eq!(counts(&second)["cpp_adapter_objects_reused"], 1);
    assert!(counts(&second)["cpp_adapter_objects_compiled"].is_null());
    support::write(
        &header,
        "namespace demo { int answer() noexcept { return 41; } }\n",
    )
    .unwrap();
    let third = build();
    success(&third);
    assert_eq!(counts(&third)["cpp_import_cache_misses"], 1);
    assert_eq!(counts(&third)["cpp_adapter_objects_compiled"], 1);
    let objects = work.0.join(".zeo-cache/cpp-objects");
    for entry in std::fs::read_dir(objects).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|extension| extension == "obj") {
            std::fs::write(path, b"corrupt").unwrap();
        }
    }
    let fourth = build();
    success(&fourth);
    assert_eq!(counts(&fourth)["cpp_adapter_objects_compiled"], 1);
}

#[test]
fn builds_transitive_native_c_sources_from_manifests() {
    let work = Workspace::new();
    let app = work.0.join("app");
    let native = work.0.join("native");
    std::fs::create_dir_all(app.join("src/app")).unwrap();
    std::fs::create_dir_all(native.join("src/native")).unwrap();
    support::write(
        app.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\nnative = { path = '../native' }\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n[targets.test_native]\nkind = 'executable'\nroot-module = 'tests.native'\n",
    ).unwrap();
    support::write(
        native.join("package.toml"),
        "manifest-version = 1\nnative-sources = ['src/native/answer.c']\n[package]\nname = 'native'\nversion = '0.1.0'\nsource-root = 'src'\n",
    ).unwrap();
    support::write(
        app.join("src/app/main.zeo"),
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
    )
    .unwrap();
    std::fs::create_dir_all(app.join("src/tests/native")).unwrap();
    support::write(app.join("src/tests/native/main.zeo"), "extern C fn answer() -> i32; fn main() -> i32 { unsafe { if answer() == 42 { return 0; } return 1; } }").unwrap();
    support::write(native.join("src/native/answer.h"), "#define ANSWER 42\n").unwrap();
    support::write(
        native.join("src/native/answer.c"),
        "#include \"answer.h\"\nint answer(void) { return ANSWER; }\n",
    )
    .unwrap();
    let manifest = app.join("package.toml");
    success(
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("lock")
            .arg(&manifest)
            .output()
            .unwrap(),
    );
    let output = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    let build = || {
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("test")
            .arg(&manifest)
            .args(["--target", "test_native", "--locked"])
            .output()
            .unwrap(),
    );
    assert_eq!(
        Command::new(env!("CARGO_BIN_EXE_zeo"))
            .arg("run")
            .arg(&manifest)
            .args(["--target", "app", "--locked"])
            .status()
            .unwrap()
            .code(),
        Some(42)
    );
    support::write(native.join("src/native/answer.h"), "#define ANSWER 43\n").unwrap();
    success(&build());
    assert_eq!(Command::new(&output).status().unwrap().code(), Some(43));
}

#[test]
fn selects_and_verifies_published_host_native_assets() {
    let work = Workspace::new();
    let app = work.0.join("app");
    let store = work.0.join("store");
    let native = store.join("team/native/0.1.0");
    std::fs::create_dir_all(app.join("src/app")).unwrap();
    std::fs::create_dir_all(native.join("src/native")).unwrap();
    let host = if cfg!(windows) {
        "windows-x64"
    } else {
        "linux-x64"
    };
    let extension = if cfg!(windows) { "obj" } else { "o" };
    let source = native.join("src/native/answer.c");
    let object = native.join(format!("src/native/answer.{extension}"));
    support::write(&source, "int answer(void) { return 42; }\n").unwrap();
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
    support::write(
        native.join("package.toml"),
        format!("manifest-version = 1\n[native-assets.{host}]\nlink-inputs = ['src/native/answer.{extension}']\n[package]\nname = 'native'\nversion = '0.1.0'\nsource-root = 'src'\n"),
    ).unwrap();
    support::write(
        app.join("package.toml"),
        "manifest-version = 1\n[package]\nname = 'app'\nversion = '0.1.0'\nsource-root = 'src'\n[dependencies]\nnative = { registry = 'team', package = 'native', version = '0.1.0' }\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    ).unwrap();
    support::write(
        app.join("src/app/main.zeo"),
        "extern C fn answer() -> i32; fn main() -> i32 { unsafe { return answer(); } }",
    )
    .unwrap();
    let manifest = app.join("package.toml");
    success(
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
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
        Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    support::write(&object, b"damaged").unwrap();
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
    let work = Workspace::new();
    let source = work.0.join("main.zeo");
    support::write(&source, "fn main() -> i32 { return 42; }\n").unwrap();
    let c = work.0.join("extra.c");
    let object = work.0.join("extra.obj");
    let output = work.0.join("app.exe");
    let compile = |value| {
        support::write(&c, format!("int extra(void) {{ return {value}; }}\n")).unwrap();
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
    let work = Workspace::new();
    let source = work.0.join("main.zeo");
    support::write(&source, "fn main() -> i32 { return 42; }\n").unwrap();
    let caller = work.0.join("caller.c");
    let caller_object = work.0.join("caller.obj");
    support::write(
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
        support::write(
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
        let result = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    let source = work.0.join("library.zeo");
    support::write(
        &source,
        r#"
fn identity<T>(value: T) -> T { return move value; }
export C fn answer_a() -> i32 { return identity::<i32>(20); }
export C fn answer_b() -> i32 { return identity::<i32>(22); }
"#,
    )
    .unwrap();
    let c = work.0.join("consumer.c");
    support::write(&c, "#include <stdint.h>\nint32_t answer_a(void); int32_t answer_b(void);\nint main(void) { return answer_a() + answer_b(); }\n").unwrap();
    for (kind, extension) in [
        ("static-library", if cfg!(windows) { "lib" } else { "a" }),
        ("shared-library", if cfg!(windows) { "dll" } else { "so" }),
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
        let shipping = Command::new(env!("CARGO_BIN_EXE_zeo"))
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
            support::write(&zeo, "extern C fn answer_a() -> i32; extern C fn answer_b() -> i32; fn main() -> i32 { unsafe { return answer_a() + answer_b(); } }").unwrap();
            let executable = work
                .0
                .join(format!("zeo-consumer{}", std::env::consts::EXE_SUFFIX));
            success(&work.build(&zeo, &executable, "executable", &[&library]));
            assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
            support::write(&source, "export C fn answer_a() -> i32 { return 21; } export C fn answer_b() -> i32 { return 22; }").unwrap();
            success(&work.build(&source, &library, kind, &[]));
            success(&work.build(&zeo, &executable, "executable", &[&library]));
            assert_eq!(Command::new(executable).status().unwrap().code(), Some(43));
            support::write(&source, "fn identity<T>(value: T) -> T { return move value; } export C fn answer_a() -> i32 { return identity::<i32>(20); } export C fn answer_b() -> i32 { return identity::<i32>(22); }").unwrap();
        }
    }
}

#[test]
fn translates_cpp_exceptions_inside_a_native_wrapper() {
    let work = Workspace::new();
    let cpp = work.0.join("wrapper.cpp");
    support::write(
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
    support::write(&source, r#"
repr(C) struct Outcome { pub ok: bool, pub value: i32 }
extern C fn cpp_calculate(value: i32) -> Outcome;
fn checked(value: i32) -> Result<i32, i32> {
    // C++ catches every exception and returns a fully initialized outcome.
    unsafe { const result = cpp_calculate(value); if result.ok { return Result.Ok(result.value); } return Result.Err(7); }
}
export C fn translated(value: i32) -> i32 {
    match checked(value) { Result.Ok(answer) => { return answer; } Result.Err(code) => { return 0 - code; } }
}
"#).unwrap();
    let library = work.0.join(if cfg!(windows) {
        "translated.lib"
    } else {
        "translated.a"
    });
    success(&work.build(&source, &library, "static-library", &[&object]));
    let driver = work.0.join("consumer.cpp");
    support::write(&driver, "#include <stdint.h>\nextern \"C\" int32_t translated(int32_t);\nint main() { return translated(-1) == -7 ? translated(42) : 1; }\n").unwrap();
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
    let work = Workspace::new();
    let source = work.0.join("input.zeo");
    support::write(&source, "fn helper() -> i32 { return 42; }").unwrap();
    let library = work.0.join("empty.lib");
    let result = work.build(&source, &library, "static-library", &[]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("at least one export C"));
    assert!(!library.exists());
    support::write(&source, "export C fn answer() -> i32 { return 42; }").unwrap();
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
    let work = Workspace::new();
    let source = work.0.join("input.zeo");
    support::write(&source, "export C fn answer() -> i32 { return 42; }").unwrap();
    let static_library = work.0.join("answer.lib");
    success(&work.build(&source, &static_library, "static-library", &[]));
    let shared_library = work.0.join(if cfg!(windows) {
        "answer.dll"
    } else {
        "answer.so"
    });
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
    let work = Workspace::new();
    let source = work.0.join("library.zeo");
    let library = work.0.join("api.dll");
    support::write(&source, "export C fn original() -> i32 { return 42; }").unwrap();
    success(&work.build(&source, &library, "shared-library", &[]));
    let previous_import = std::fs::read(library.with_extension("lib")).unwrap();
    let previous_dll = std::fs::read(&library).unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&library)
        .unwrap();
    support::write(&source, "export C fn replacement() -> i32 { return 43; }").unwrap();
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
    let work = Workspace::new();
    std::fs::create_dir(work.0.join("src")).unwrap();
    support::write(
        work.0.join("src/api.zeo"),
        "export C fn answer() -> i32 { return 42; }",
    )
    .unwrap();
    let manifest = work.0.join("package.toml");
    support::write(&manifest, "manifest-version = 1\n[package]\nname = 'api'\nversion = '1.0.0'\nsource-root = 'src'\n[targets.api]\nkind = 'shared-library'\nroot-module = ''\n").unwrap();
    let output = work.0.join("generated");
    success(
        &Command::new(env!("CARGO_BIN_EXE_zeo"))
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

#[test]
fn builds_and_reuses_a_generic_wrapper_around_platform_c() {
    let work = Workspace::new();
    let source = work.0.join("input.zeo");
    support::write(
        &source,
        r#"
extern C fn abs(value: i32) -> i32;
fn identity<T>(value: T) -> T { return move value; }
fn absolute(value: i32) -> i32 {
    if value == -2147483648 { return 0; }
    // C abs accepts every i32 except its minimum on the validated hosts.
    unsafe { return abs(value); }
}
fn main() -> i32 { return identity::<i32>(absolute(-42)); }
"#,
    )
    .unwrap();
    let executable = work
        .0
        .join(format!("program{}", std::env::consts::EXE_SUFFIX));
    for _ in 0..2 {
        success(
            &Command::new(env!("CARGO_BIN_EXE_zeo"))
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
    let work = Workspace::new();
    success(&work.emit(
        r#"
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
    const view = std.mem.slice(&*buffer);
    if std.mem.len(view) == 0 { return; }
    // Contract: C writes exactly one live byte synchronously, without retention.
    unsafe { foreign_write(std.mem.raw(&mut *buffer), 1); }
}
fn main() -> i32 {
    var storage: [u8; 16] = [0; 16];
    var allocator = std.mem.fixed(&mut storage);
    defer std.mem.end(move allocator);
    var buffer = std.mem.allocate_or_panic(&mut allocator, 1, 0);
    defer std.mem.release(move buffer);
    fill(&mut buffer);
    const bytes = std.mem.slice(&buffer);
    if bytes[0] != 42 { return 1; }
    unsafe {
        if foreign_pointer_callback(std.ffi.callback(callback_echo), std.mem.raw(&mut buffer)) != 42 { return 3; }
        const pair = foreign_pair(new Pair { first: 2, second: 40 });
        var packets = [new Packet { tag: 1, value: 39 }; 2];
        packets[1].value = 40;
        const packet = foreign_packet(packets[1]);
        if pair.second != 42 || packet.value != 41 { return 2; }
        return foreign_callback(std.ffi.callback(callback_increment), packet.value);
    }
}
"#,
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
        generated.push_str(&format!("\n_Static_assert(sizeof({ty}) == {size}, \"size\");\n_Static_assert(_Alignof({ty}) == {alignment}, \"alignment\");\n"));
        if let Some(offset) = offset {
            let field = if function == "layout_pair" {
                "second"
            } else {
                "value"
            };
            generated.push_str(&format!(
                "_Static_assert(offsetof({ty}, {field}) == {offset}, \"offset\");\n"
            ));
        }
    }
    support::write(&output, generated).unwrap();
    let foreign = work.0.join("foreign.c");
    support::write(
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
            "export C fn cb(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = 1; const f = std.ffi.callback(cb); return 0; }",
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
            "repr(C, packed) struct P { pub x: i32 } fn main() -> i32 { const p = new P { x: 1 }; const r = &p.x; return *r; }",
            "cannot form aligned references",
        ),
        (
            "fn ordinary(x: i32) -> i32 { return x; } fn main() -> i32 { const cb = std.ffi.callback(ordinary); return 0; }",
            "export C function",
        ),
        (
            "extern C fn bad(cb: Callback<Buffer, i32>) -> i32; fn main() -> i32 { return 0; }",
            "scalar or RawPointer parameters",
        ),
        (
            "extern C fn foreign() -> i32; fn main() -> i32 { unsafe { return std.comptime.eval(foreign()); } }",
            "foreign calls are unavailable",
        ),
        ("extern C fn main() -> i32;", "reserved"),
    ] {
        let work = Workspace::new();
        let output = work.emit(source);
        assert!(!output.status.success(), "accepted: {source}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "expected {message}: {error}");
        assert!(!work.0.join("output.c").exists());
    }
}
