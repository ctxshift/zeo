use crate::common::{self, Workspace};
use crate::success;
use std::process::Command;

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
    assert!(warm_counts["dependency_validations"].is_null());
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
    assert!(zeo_edit_counts["dependency_validations"].is_null());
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
    assert!(cpp_edit_counts["dependency_validations"].is_null());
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
