use crate::common::{self, Workspace};
use crate::success;
use std::process::Command;

const HEADER: &str = include_str!("fixtures/cpp-exceptions/api.hpp");
const SOURCE: &str = include_str!("fixtures/cpp-exceptions/main.zeo");

#[test]
fn cpp_exception_snapshot_uses_the_adapter_copy() {
    check_mapped_snapshot(
        r#"
        #include <cstdlib>
        #include <exception>
        #include <stdexcept>
        namespace app {
            struct E : std::runtime_error {
                using std::runtime_error::runtime_error;
            };
            struct Snapshot { size_t len; bool truncated; };
            inline Snapshot zcpp_copy_what(const E&, unsigned char*) { throw 9; }
            inline int fail() {
                std::set_terminate([] { std::_Exit(77); });
                throw E("mapped");
            }
        }
        "#,
    );
}

#[test]
fn cpp_exception_snapshot_ignores_a_global_overload() {
    check_snapshot_with_global_overload("app::E");
}

#[test]
fn cpp_exception_snapshot_ignores_a_global_signature_collision() {
    check_snapshot_with_global_overload("std::exception");
}

fn check_snapshot_with_global_overload(exception: &str) {
    check_mapped_snapshot(&format!(
        r#"
        #include <cstdint>
        #include <cstdlib>
        #include <exception>
        #include <stdexcept>
        namespace app {{
            struct E : std::runtime_error {{
                using std::runtime_error::runtime_error;
            }};
            inline int fail() {{
                std::set_terminate([] {{ std::_Exit(77); }});
                throw E("mapped");
            }}
        }}
        struct Snapshot {{ size_t len; bool truncated; }};
        inline Snapshot zcpp_copy_what(const {exception}&, uint8_t*) {{ throw 9; }}
        "#
    ));
}

#[test]
fn cpp_exception_snapshot_accepts_cv_qualified_aliases() {
    for qualifier in ["const", "const volatile"] {
        check_mapped_snapshot(&format!(
            r#"
            #include <stdexcept>
            namespace app {{
                using E = {qualifier} std::runtime_error;
                inline int fail() {{ throw std::runtime_error("mapped"); }}
            }}
            "#
        ));
    }
}

fn check_mapped_snapshot(header: &str) {
    let work = Workspace::new("zeo-interop");
    work.write_file("api.hpp", header);
    let path = work.write_file(
        "main.zeo",
        r#"
        cpp import api from "api.hpp" {
            capture what;
            catch app::E as Mapped;
            app::fail;
        }
        fn main() -> i32 {
            unsafe {
                match api.fail() {
                    Result.Err(error) => {
                        match error {
                            api.CppError.Mapped(message) => {
                                if message.len == 6 && !message.truncated
                                    && message.bytes[0] == b'm' && message.bytes[1] == b'a'
                                    && message.bytes[2] == b'p' && message.bytes[3] == b'p'
                                    && message.bytes[4] == b'e' && message.bytes[5] == b'd' {
                                    return 0;
                                }
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
            }
            return 1;
        }
        "#,
    );
    let executable = work.executable();
    for (entry, output) in [
        ("check", None),
        ("emit-c", Some(work.join("output.c"))),
        ("build", Some(executable.clone())),
    ] {
        let mut command = common::zeo_bin();
        command.arg(entry).arg(&path);
        if let Some(output) = output {
            command.arg("-o").arg(output);
        }
        let result = command.output().unwrap();
        if String::from_utf8_lossy(&result.stderr).contains("requires libclang") {
            return;
        }
        success(&result);
    }
    assert_eq!(Command::new(executable).status().unwrap().code(), Some(0));
}

#[test]
fn cpp_exception_policies_translate_package_calls() {
    let work = Workspace::new("zeo-interop");
    let manifest = work.write_file(
        "package.toml",
        "manifest-version = 1\n[package]\nname = 'cpp-errors'\nversion = '0.1.0'\nsource-root = 'src'\n[cpp]\ninclude-dirs = ['include']\n[targets.app]\nkind = 'executable'\nroot-module = 'app'\n",
    );
    work.write_file("include/api.hpp", HEADER);
    let source = SOURCE.replace("\r\n", "\n");
    let unformatted = source.replacen("    capture what;\n    catch", "    capture what; catch", 1);
    assert_ne!(unformatted, source);
    let path = work.write_file("src/app/main.zeo", &unformatted);
    let check = common::zeo_bin()
        .arg("check")
        .arg(&manifest)
        .output()
        .unwrap();
    if String::from_utf8_lossy(&check.stderr).contains("requires libclang") {
        return;
    }
    success(&check);
    let format = common::zeo_bin().arg("fmt").arg(&path).output().unwrap();
    success(&format);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), source);
    let format_check = common::zeo_bin()
        .args(["fmt", "--check"])
        .arg(&path)
        .output()
        .unwrap();
    success(&format_check);
    let emit = common::zeo_bin()
        .arg("emit-c")
        .arg(&manifest)
        .arg("-o")
        .arg(work.join("emitted"))
        .output()
        .unwrap();
    success(&emit);
    let executable = work.executable();
    let build = || {
        let result = common::zeo_bin()
            .arg("build")
            .arg(&manifest)
            .arg("-o")
            .arg(&executable)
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
    let initial = build();
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(0));
    let warm = build();
    assert_eq!(initial["cpp_adapter_objects_compiled"], 1);
    assert_eq!(warm["cpp_adapter_objects_reused"], 1);

    // Keep the call and Zeo error variant, but change which native class it catches.
    let changed = source.replacen(
        "cpp import mapped from \"api.hpp\" {\n    catch demo::InputError",
        "cpp import mapped from \"api.hpp\" {\n    catch demo::ParseError",
        1,
    );
    assert_ne!(changed, source);
    common::write_source(&path, changed).unwrap();
    assert_eq!(build()["cpp_adapter_objects_compiled"], 1);
    assert_eq!(Command::new(&executable).status().unwrap().code(), Some(22));
}

#[test]
fn cpp_exception_mapping_errors_point_to_the_zeo_selection() {
    let work = Workspace::new("zeo-interop");
    work.write_file("api.hpp", HEADER);
    let cases = [
        (
            "",
            "demo::Missing as Missing",
            "in namespace 'demo'",
            "E0205",
            11,
        ),
        ("", "int as Integer", "expected", "E0205", 11),
        (
            "",
            "demo::PrivateError as Hidden",
            "publicly and unambiguously derived",
            "E0205",
            11,
        ),
        (
            "",
            "demo::AllocationError as Alloc",
            "already caught by AllocationFailure",
            "E0205",
            11,
        ),
        (
            "",
            "demo::AllocationAlias as Alloc",
            "already caught by AllocationFailure",
            "E0205",
            11,
        ),
        (
            "",
            "std::exception as Standard",
            "publicly and unambiguously derived",
            "E0205",
            11,
        ),
        (
            "",
            "demo::StandardAlias as Standard",
            "publicly and unambiguously derived",
            "E0205",
            11,
        ),
        (
            "",
            "demo::ParseError as UnknownException",
            "duplicate C++ error variant",
            "E0202",
            31,
        ),
        (
            "    catch demo::InputError as Input;\n",
            "demo::ParseError as Parse",
            "already caught by an earlier mapping",
            "E0205",
            11,
        ),
        (
            "    catch demo::ParseError as Parse;\n",
            "demo::ParseAlias as Alias",
            "already caught by an earlier mapping",
            "E0205",
            11,
        ),
    ];
    for (earlier, mapping, expected, code, column) in cases {
        let path = work.write_file("main.zeo", &format!(
            "cpp import api from \"api.hpp\" {{\n{earlier}    catch {mapping};\n    demo::fail;\n}}\nfn main() -> i32 {{ return 0; }}\n"
        ));
        let line = if earlier.is_empty() { 2 } else { 3 };
        for entry in ["check", "emit-c", "build"] {
            let mut command = common::zeo_bin();
            command.arg(entry).arg(&path);
            if entry != "check" {
                command.arg("-o").arg(work.join("invalid-output"));
            }
            let output = command.output().unwrap();
            let diagnostic = String::from_utf8_lossy(&output.stderr);
            if diagnostic.contains("requires libclang") {
                return;
            }
            assert!(!output.status.success(), "{entry}: {mapping}");
            assert!(diagnostic.contains(expected), "{entry}: {diagnostic}");
            assert!(diagnostic.contains(code), "{entry}: {diagnostic}");
            assert!(
                diagnostic.contains(&format!("main.zeo:{line}:{column}")),
                "{entry}: {diagnostic}"
            );
            assert!(
                !diagnostic.contains("zeo-cpp-exception-probe.cpp"),
                "{entry}: {diagnostic}"
            );
            assert!(
                !diagnostic.contains(".cpp-generated.zeo"),
                "{entry}: {diagnostic}"
            );
        }
    }
}
