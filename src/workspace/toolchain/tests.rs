use super::*;
use crate::config::{ArtifactKind, Profile};
use std::ffi::OsStr;

fn test_clang_tool(name: &str) -> Option<PathBuf> {
    #[cfg(target_os = "macos")]
    {
        if let Ok(output) = Command::new("xcrun").arg("--find").arg(name).output()
            && output.status.success()
        {
            return Some(PathBuf::from(
                String::from_utf8_lossy(&output.stdout).trim(),
            ));
        }
    }
    #[cfg(windows)]
    {
        let from_libclang = std::env::var_os("LIBCLANG_PATH")
            .map(PathBuf::from)
            .and_then(|path| {
                if path.is_dir() {
                    Some(path)
                } else {
                    path.parent().map(Path::to_path_buf)
                }
            })
            .map(|dir| dir.join(name));
        let default = Path::new(r"C:\Program Files\LLVM\bin").join(name);
        if let Some(path) = from_libclang.filter(|path| path.is_file()) {
            return Some(path);
        }
        if default.is_file() {
            return Some(default);
        }
    }
    super::resolve(OsStr::new(name))
}

#[test]
fn external_c_language_flags_apply_to_compile_and_dependency_commands() {
    let mut toolchain = Toolchain::new(
        &Profile::named("debug").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    toolchain.msvc = false;
    let source = Path::new("src/probe.c");
    let object = Path::new("out/probe.o");
    let depfile = Path::new("out/probe.d");
    let args = |command: Command| {
        command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
    };
    let generated = args(toolchain.compile_command(object));
    for target in ["linux-x64", "linux-arm64"] {
        let defaults = crate::config::COptions::native_defaults(Some(target)).unwrap();
        let native = toolchain.clone().with_c_options(Some(&defaults));
        for command in [
            native.compile_command(object),
            native.depfile_discovery_command(source, depfile).unwrap(),
        ] {
            let flags = args(command);
            assert!(flags.iter().any(|flag| flag == "-D_DEFAULT_SOURCE=1"));
            assert!(!flags.iter().any(|flag| flag == "-pedantic-errors"));
        }
    }
    assert!(crate::config::COptions::native_defaults(None).is_none());
    assert!(generated.iter().any(|arg| arg == "-std=c11"));
    assert!(generated.iter().any(|arg| arg == "-pedantic-errors"));
    assert_eq!(
        generated.iter().any(|arg| arg == "-D_DARWIN_C_SOURCE"),
        cfg!(target_os = "macos")
    );
    let options = crate::config::COptions {
        include_dirs: vec![PathBuf::from("include dir")],
        defines: [
            ("EMPTY".into(), String::new()),
            ("TEXT".into(), "\"a b\"".into()),
        ]
        .into(),
        standard: "c99".into(),
    };
    let external = toolchain.with_c_options(Some(&options));
    for command in [
        external.compile_command(object),
        external.depfile_discovery_command(source, depfile).unwrap(),
        external
            .depfile_compile_command(source, object, depfile)
            .unwrap(),
        external.preprocess_command(source, object).unwrap(),
    ] {
        let arguments = args(command);
        for flag in ["-std=c99", "-Iinclude dir", "-DEMPTY=", "-DTEXT=\"a b\""] {
            assert!(arguments.iter().any(|arg| arg == flag), "{arguments:?}");
        }
        assert!(!arguments.iter().any(|arg| arg == "-pedantic-errors"));
        assert!(!arguments.iter().any(|arg| arg == "-D_DARWIN_C_SOURCE"));
    }
}

#[test]
fn compiles_batches_with_unicode_paths_and_reports_errors() {
    use std::fmt::Write as _;
    let root = std::env::temp_dir().join(format!("zeo batch Ω {}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let mut main = String::new();
    let mut calls = Vec::new();
    let mut inputs = Vec::new();
    for index in 0..100 {
        let source = root.join(format!("part {index}.c"));
        std::fs::write(&source, format!("int part{index}(void) {{ return 1; }}\n")).unwrap();
        let _ = writeln!(main, "int part{index}(void);");
        calls.push(format!("part{index}()"));
        inputs.push((source.clone(), source.with_extension("obj")));
    }
    let _ = writeln!(
        main,
        "int main(void) {{ return {} - 58; }}",
        calls.join(" + ")
    );
    let source = root.join("main.c");
    std::fs::write(&source, main).unwrap();
    inputs.push((source.clone(), source.with_extension("obj")));
    for profile in ["debug", "iteration", "shipping"] {
        let toolchain = Toolchain::new(
            &Profile::named(profile).unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap();
        toolchain.compile_many(&inputs, None).unwrap();
        let objects = inputs
            .iter()
            .map(|(_, object)| object.clone())
            .collect::<Vec<_>>();
        let executable = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        toolchain
            .link(&objects, &executable, &root.join("program.pdb"), None)
            .unwrap();
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
    }
    std::fs::write(&inputs[0].0, "#error deliberate_batch_failure\n").unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let error = toolchain.compile_many(&inputs[..2], None).unwrap_err();
    assert!(error.contains("deliberate_batch_failure"), "{error}");
}

#[test]
fn links_argument_lists_larger_than_windows_process_limits() {
    let root = std::env::temp_dir().join(format!("zeo response {}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let inputs = root.join(format!("unicode Ω space {}", "x".repeat(65)));
    std::fs::create_dir(&inputs).unwrap();
    let source = root.join("main.c");
    let empty = root.join("empty.c");
    std::fs::write(&source, "int main(void) { return 42; }\n").unwrap();
    std::fs::write(&empty, "typedef int Empty;\n").unwrap();
    for profile in ["debug", "iteration", "shipping"] {
        let profile = Profile::named(profile).unwrap();
        let toolchain = Toolchain::new(&profile, false, false, ArtifactKind::Executable).unwrap();
        let main = root.join("main.obj");
        let blank = root.join("empty.obj");
        toolchain.compile(&source, &main, None).unwrap();
        toolchain.compile(&empty, &blank, None).unwrap();
        let mut objects = vec![main];
        for index in 0..300 {
            let path = inputs.join(format!("empty {index:04}.obj"));
            std::fs::copy(&blank, &path).unwrap();
            objects.push(path);
        }
        assert!(objects.iter().map(|p| p.as_os_str().len()).sum::<usize>() > 32767);
        let executable = root.join(format!("program{}", std::env::consts::EXE_SUFFIX));
        toolchain
            .link(&objects, &executable, &root.join("program.pdb"), None)
            .unwrap();
        assert_eq!(Command::new(&executable).status().unwrap().code(), Some(42));
        for kind in [ArtifactKind::StaticLibrary, ArtifactKind::SharedLibrary] {
            let library = root.join(format!("large.{}", kind.extension()));
            let toolchain = Toolchain::new(&profile, false, false, kind).unwrap();
            toolchain
                .link(&objects, &library, &root.join("library.pdb"), None)
                .unwrap();
            assert!(library.metadata().unwrap().len() > 0);
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn archive_uses_the_exec_limit_before_changing_argument_format() {
    use std::os::unix::fs::PermissionsExt as _;

    const CHILD: &str = "ZEO_TEST_ARCHIVE_ARG_LIMIT";
    if std::env::var_os(CHILD).is_none() {
        let root =
            std::env::temp_dir().join(format!("zeo archiver exec limit {}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let padding = "x".repeat(130_400);
        let result = Command::new("/bin/sh")
            .args(["-c", "ulimit -s 1024; exec \"$@\"", "sh"])
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "workspace::toolchain::tests::archive_uses_the_exec_limit_before_changing_argument_format",
            ])
            .current_dir(&root)
            .env_clear()
            .env(CHILD, "1")
            .env("PATH", "/usr/bin:/bin")
            .env("ZEO_TEST_PADDING_A", &padding)
            .env("ZEO_TEST_PADDING_B", &padding)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert!(root.join("verified").is_file());
        return;
    }

    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::StaticLibrary,
    )
    .unwrap();
    std::fs::write("pad.o", "archive fixture\n").unwrap();
    std::fs::write(
        "rcs-only",
        "#!/bin/sh\n[ \"$1\" = rcs ] || exit 47\nexec ar \"$@\"\n",
    )
    .unwrap();
    std::fs::set_permissions("rcs-only", std::fs::Permissions::from_mode(0o755)).unwrap();

    // The mostly-full environment still leaves enough space for this direct
    // invocation. The wrapper deliberately refuses response and batching modes.
    for (archiver, library, count) in [("./rcs-only", "wrapper.a", 17), ("ar", "response.a", 360)] {
        let objects = vec![PathBuf::from("pad.o"); count];
        toolchain
            .archive_macos(&objects, Path::new(library), Some(OsStr::new(archiver)))
            .unwrap();
        let list = Command::new("ar").args(["t", library]).output().unwrap();
        assert!(list.status.success(), "{list:?}");
        assert_eq!(
            String::from_utf8(list.stdout).unwrap().lines().count(),
            count
        );
    }
    std::fs::write("verified", "").unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn archives_an_object_whose_path_contains_a_line_break() {
    let root = std::env::temp_dir().join(format!("zeo archive line break {}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let source = root.join("answer.c");
    let object = root.join("answer\npart.o");
    let library = root.join("libanswer.a");
    std::fs::write(&source, "int answer(void) { return 42; }\n").unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::StaticLibrary,
    )
    .unwrap();
    toolchain.compile(&source, &object, None).unwrap();
    toolchain
        .link(&[object], &library, &root.join("unused.pdb"), None)
        .unwrap();
    assert!(library.metadata().unwrap().len() > 0);
}

#[cfg(target_os = "macos")]
#[test]
fn archives_members_beyond_the_darwin_argument_limit() {
    let root = std::env::temp_dir().join(format!("zeo large archive {}", std::process::id()));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let inputs = root.join(format!("unicode \u{03a9} {}", "x".repeat(180)));
    std::fs::create_dir(&inputs).unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::StaticLibrary,
    )
    .unwrap();
    let compile = |name: &str, text: &str| {
        let source = root.join(format!("{name}.c"));
        let object = root.join(format!("{name}.o"));
        std::fs::write(&source, text).unwrap();
        toolchain.compile(&source, &object, None).unwrap();
        object
    };
    let padding = compile("pad", "static int marker __attribute__((used)) = 1;\n");
    let answer = compile("answer", "int answer(void) { return 42; }\n");
    let mut objects = (0..4_999)
        .map(|index| {
            let object = inputs.join(format!("padding {index:04}.o"));
            std::fs::hard_link(&padding, &object).unwrap();
            object
        })
        .collect::<Vec<_>>();
    objects.push(answer.clone());
    assert!(
        objects
            .iter()
            .map(|path| path.as_os_str().len())
            .sum::<usize>()
            > 256 * 1024
    );
    let ordinary = root.join("ordinary.a");
    toolchain.archive_macos(&objects, &ordinary, None).unwrap();

    let newline = inputs.join("answer \u{03a9}\npart.o");
    std::fs::hard_link(answer, &newline).unwrap();
    *objects.last_mut().unwrap() = newline.clone();
    let llvm = resolve(OsStr::new("llvm-ar")).or_else(|| test_clang_tool("llvm-ar"));
    let mut variants = vec![
        ("libtool", None),
        ("bsd-ar", Some(OsStr::new("/usr/bin/ar"))),
    ];
    if let Some(llvm) = &llvm {
        variants.push(("llvm-ar", Some(llvm.as_os_str())));
    }
    let driver = root.join("consumer.c");
    std::fs::write(
        &driver,
        "int answer(void); int main(void) { return answer(); }\n",
    )
    .unwrap();
    let consumer = root.join("consumer");
    for (name, archiver) in variants {
        let library = root.join(format!("{name}.a"));
        toolchain
            .archive_macos(&objects, &library, archiver)
            .unwrap();
        let members = toolchain
            .run_output({
                let mut list = Command::new("/usr/bin/ar");
                list.arg("-t").arg(&library);
                list
            })
            .unwrap();
        let members = String::from_utf8(members.stdout).unwrap();
        assert_eq!(
            members
                .lines()
                .filter(|name| name.starts_with("padding "))
                .count(),
            4_999
        );
        assert!(members.contains(newline.file_name().unwrap().to_str().unwrap()));
        let mut link = Command::new(&toolchain.compiler);
        link.arg(&driver).arg(&library).arg("-o").arg(&consumer);
        toolchain.run(link).unwrap();
        assert_eq!(Command::new(&consumer).status().unwrap().code(), Some(42));
    }
}

#[cfg(windows)]
#[test]
fn rejects_header_mutation_between_discovery_and_production_compile() {
    let root = std::env::temp_dir().join(format!(
        "zeo dependency mutation {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let source = root.join("main.c");
    let header = root.join("value.h");
    let object = root.join("main.obj");
    std::fs::write(
        &source,
        "#include \"value.h\"\nint value(void) { return VALUE; }\n",
    )
    .unwrap();
    std::fs::write(&header, "#define VALUE 1\n").unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let context = toolchain.context().unwrap().unwrap();
    let error = toolchain
        .compile_with_hook(&source, &object, Some(&context), || {
            std::fs::write(&header, "#define VALUE 2\n").unwrap();
        })
        .unwrap_err();
    assert!(
        error.contains("dependencies changed during compilation"),
        "{error}"
    );
}

#[cfg(windows)]
#[test]
fn captured_nested_quoted_include_detects_new_local_shadow() {
    let root = std::env::temp_dir().join(format!(
        "zeo nested include {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir_all(root.join("nested")).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let source = root.join("main.c");
    let object = root.join("main.obj");
    std::fs::write(
        &source,
        "#include \"nested/wrapper.h\"\nint value(void) { return VALUE; }\n",
    )
    .unwrap();
    std::fs::write(root.join("nested/wrapper.h"), "#include \"value.h\"\n").unwrap();
    std::fs::write(root.join("value.h"), "#define VALUE 1\n").unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let context = toolchain.context().unwrap().unwrap();
    let closure = toolchain
        .compile(&source, &object, Some(&context))
        .unwrap()
        .unwrap();
    assert!(
        toolchain
            .validate_closure(&context, &closure)
            .unwrap()
            .is_some()
    );
    std::fs::write(root.join("nested/value.h"), "#define VALUE 2\n").unwrap();
    assert!(
        toolchain
            .validate_closure(&context, &closure)
            .unwrap()
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn captured_commented_and_spliced_includes_detect_new_local_shadow() {
    for (name, directive) in [
        (
            "leading-comment",
            "/* leading comment */ #include \"value.h\"\n",
        ),
        ("intertoken-comment", "#/**/include \"value.h\"\n"),
        ("line-splice", "#inc\\\nlude \"value.h\"\n"),
        ("crlf-line-splice", "#inc\\\r\nlude \"value.h\"\r\n"),
    ] {
        let root = std::env::temp_dir().join(format!(
            "zeo include spelling {name} {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir_all(root.join("nested")).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let source = root.join("main.c");
        let object = root.join("main.obj");
        std::fs::write(
            &source,
            "#include \"nested/wrapper.h\"\nint value(void) { return VALUE; }\n",
        )
        .unwrap();
        std::fs::write(root.join("nested/wrapper.h"), directive).unwrap();
        std::fs::write(root.join("value.h"), "#define VALUE 1\n").unwrap();
        let toolchain = Toolchain::new(
            &Profile::named("iteration").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap();
        let context = toolchain.context().unwrap().unwrap();
        let closure = toolchain
            .compile(&source, &object, Some(&context))
            .unwrap()
            .unwrap();
        std::fs::write(root.join("nested/value.h"), "#define VALUE 2\n").unwrap();
        assert!(
            toolchain
                .validate_closure(&context, &closure)
                .unwrap()
                .is_none(),
            "{name}"
        );
    }
}

#[cfg(windows)]
#[test]
fn captured_parent_relative_include_detects_new_shadow() {
    let tree = std::env::temp_dir().join(format!(
        "zeo parent include {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    let work = tree.join("work");
    std::fs::create_dir_all(work.join("nested/deeper")).unwrap();
    let _cleanup = crate::Scratch(tree.clone());
    let source = work.join("main.c");
    let object = work.join("main.obj");
    std::fs::write(
        &source,
        "#include \"nested/deeper/wrapper.h\"\nint value(void) { return VALUE; }\n",
    )
    .unwrap();
    std::fs::write(
        work.join("nested/deeper/wrapper.h"),
        "#include \"../value.h\"\n",
    )
    .unwrap();
    std::fs::write(tree.join("value.h"), "#define VALUE 1\n").unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let context = toolchain.context().unwrap().unwrap();
    let closure = toolchain
        .compile(&source, &object, Some(&context))
        .unwrap()
        .unwrap();
    assert!(
        toolchain
            .validate_closure(&context, &closure)
            .unwrap()
            .is_some()
    );
    std::fs::write(
        work.join("nested/value.h"),
        "#define VALUE 2 /* new earlier candidate */\n",
    )
    .unwrap();
    assert!(
        toolchain
            .validate_closure(&context, &closure)
            .unwrap()
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn preprocessor_transcript_tracks_macro_built_existence_probes() {
    for (name, definitions, condition, elif, header_definitions) in [
        (
            "direct",
            "#define CAT(a, b) a##b\n",
            "CAT(__has_, include)(\"optional.h\")",
            false,
            false,
        ),
        (
            "transitive",
            "#define CAT(a, b) a##b\n#define PROBE CAT\n",
            "PROBE(__has_, include)(\"optional.h\")",
            false,
            false,
        ),
        (
            "redefined-after-undef",
            "#define CAT(a, b) a\n#undef CAT\n#define CAT(a, b) a##b\n",
            "CAT(__has_, include)(\"optional.h\")",
            false,
            false,
        ),
        (
            "elif",
            "#define CAT(a, b) a##b\n",
            "CAT(__has_, include)(\"optional.h\")",
            true,
            false,
        ),
        (
            "digraph-paste",
            "#define CAT(a, b) a %:%: b\n",
            "CAT(__has_, include)(\"optional.h\")",
            false,
            false,
        ),
        (
            "cross-header",
            "#define CAT(a, b) a##b\n",
            "CAT(__has_, include)(\"optional.h\")",
            false,
            true,
        ),
    ] {
        let root = std::env::temp_dir().join(format!(
            "zeo existence transcript {name} {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let source = root.join("main.c");
        let object = root.join("main.obj");
        let definitions = if header_definitions {
            std::fs::write(root.join("macros.h"), definitions).unwrap();
            "#include \"macros.h\"\n"
        } else {
            definitions
        };
        let conditional = if elif {
            format!(
                "#if 0\n#define RESULT 0\n#elif {condition}\n#define RESULT 2\n#else\n#define RESULT 1\n#endif\n"
            )
        } else {
            format!("#if {condition}\n#define RESULT 2\n#else\n#define RESULT 1\n#endif\n")
        };
        std::fs::write(root.join("value.h"), "#define VALUE 40\n").unwrap();
        std::fs::write(
            &source,
            format!(
                "#include \"value.h\"\n{definitions}{conditional}int result(void) {{ return VALUE + RESULT; }}\n"
            ),
        )
        .unwrap();
        let toolchain = Toolchain::new(
            &Profile::named("iteration").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap();
        let context = toolchain.context().unwrap().unwrap();
        let closure = toolchain
            .compile(&source, &object, Some(&context))
            .unwrap()
            .unwrap();
        assert!(
            toolchain
                .validate_closure(&context, &closure)
                .unwrap()
                .is_some(),
            "{name}"
        );
        std::fs::write(
            root.join("optional.h"),
            "/* changes conditional result */\n",
        )
        .unwrap();
        assert!(
            toolchain
                .validate_closure(&context, &closure)
                .unwrap()
                .is_none(),
            "{name}"
        );
    }
}

#[cfg(windows)]
#[test]
fn replay_rechecks_header_source_and_component_snapshots() {
    for mutation in ["header", "source", "component"] {
        let root = std::env::temp_dir().join(format!(
            "zeo replay snapshot {mutation} {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let source = root.join("main.c");
        let header = root.join("value.h");
        let component = root.join("component.dll");
        let object = root.join("main.obj");
        std::fs::write(
            &source,
            "#define CAT(a, b) a##b\n#if CAT(__has_, include)(\"optional.h\")\n#endif\n#include \"value.h\"\nint value(void) { return VALUE; }\n",
        )
        .unwrap();
        std::fs::write(&header, "#define VALUE 42\n#define UNUSED 1\n").unwrap();
        std::fs::write(&component, "component-a").unwrap();
        let toolchain = Toolchain::new(
            &Profile::named("iteration").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap();
        let mut context = toolchain.context().unwrap().unwrap();
        closure::add_context_component_for_test(&mut context, component.clone()).unwrap();
        let closure = toolchain
            .compile(&source, &object, Some(&context))
            .unwrap()
            .unwrap();
        assert!(
            toolchain
                .validate_closure(&context, &closure)
                .unwrap()
                .is_some(),
            "{mutation} baseline"
        );
        let result = toolchain
            .validate_closure_with_hook(&context, &closure, || match mutation {
                "header" => {
                    std::fs::write(&header, "#define VALUE 42\n#define UNUSED 2\n").unwrap();
                }
                "source" => {
                    std::fs::write(
                        &source,
                        "#define CAT(a, b) a##b\n#if CAT(__has_, include)(\"optional.h\")\n#endif\n#include \"value.h\"\nint value(void) { return VALUE; } /* changed */\n",
                    )
                    .unwrap();
                }
                "component" => {
                    std::fs::write(&component, "component-b").unwrap();
                }
                _ => unreachable!(),
            })
            .unwrap();
        assert!(result.is_none(), "{mutation}");
    }
}

#[cfg(windows)]
#[test]
fn captured_absolute_include_detects_junction_retarget() {
    fn junction(target: &Path, link: &Path) {
        let output = Command::new("cmd")
            .args(["/d", "/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    let root = std::env::temp_dir().join(format!(
        "zeo absolute alias {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let first = root.join("first");
    let second = root.join("second");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    std::fs::write(first.join("value.h"), "#define VALUE 1\n").unwrap();
    std::fs::write(second.join("value.h"), "#define VALUE 1\n").unwrap();
    let alias = root.join("alias");
    junction(&first, &alias);
    let source = root.join("main.c");
    let object = root.join("main.obj");
    let include = alias
        .join("value.h")
        .display()
        .to_string()
        .replace('\\', "/");
    std::fs::write(
        &source,
        format!("#include \"{include}\"\nint value(void) {{ return VALUE; }}\n"),
    )
    .unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let context = toolchain.context().unwrap().unwrap();
    let closure = toolchain
        .compile(&source, &object, Some(&context))
        .unwrap()
        .unwrap();
    std::fs::remove_dir(&alias).unwrap();
    junction(&second, &alias);
    assert!(
        toolchain
            .validate_closure(&context, &closure)
            .unwrap()
            .is_none()
    );
}

#[cfg(windows)]
#[test]
fn static_closure_validates_without_preprocessor_replay_and_detects_mutations() {
    for mutation in ["header", "source", "shadow"] {
        let root = std::env::temp_dir().join(format!(
            "zeo static closure {mutation} {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let nested = root.join("nested");
        std::fs::create_dir(&nested).unwrap();
        let source = root.join("main.c");
        let wrapper = nested.join("wrapper.h");
        let header = root.join("value.h");
        let object = root.join("main.obj");
        std::fs::write(
            &source,
            "#include \"nested/wrapper.h\"\nint value(void) { return VALUE; }\n",
        )
        .unwrap();
        std::fs::write(&wrapper, "#include \"value.h\"\n").unwrap();
        std::fs::write(&header, "#define VALUE 42\n#define EXTRA 1\n").unwrap();

        let toolchain = Toolchain::new(
            &Profile::named("iteration").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap();
        let context = toolchain.context().unwrap().unwrap();
        let closure = toolchain
            .compile(&source, &object, Some(&context))
            .unwrap()
            .unwrap();
        assert!(closure::is_static_compile_closure(&closure));
        assert!(closure::preprocessor_witness_data(&closure).is_none());

        let mut replayed = false;
        let valid = toolchain
            .validate_closure_with_hook(&context, &closure, || replayed = true)
            .unwrap();
        assert!(valid.is_some());
        assert!(!replayed, "{mutation} should not invoke /P replay");

        match mutation {
            "header" => std::fs::write(&header, "#define VALUE 42\n#define EXTRA 2\n").unwrap(),
            "source" => std::fs::write(
                &source,
                "#include \"nested/wrapper.h\"\nint value(void) { return VALUE; } /* edit */\n",
            )
            .unwrap(),
            "shadow" => std::fs::write(nested.join("value.h"), "#define VALUE 99\n").unwrap(),
            _ => unreachable!(),
        }
        assert!(
            toolchain
                .validate_closure(&context, &closure)
                .unwrap()
                .is_none(),
            "{mutation} mutation must invalidate static closure"
        );
    }
}

#[cfg(windows)]
#[test]
fn static_proof_falls_back_to_transcript_on_dynamic_constructs() {
    let cases = [
        (
            "has_include",
            "#if __has_include(\"value.h\")\n#include \"value.h\"\n#else\n#define VALUE 0\n#endif\nint value(void) { return VALUE; }\n",
        ),
        (
            "macro_include",
            "#define TARGET \"value.h\"\n#include TARGET\nint value(void) { return VALUE; }\n",
        ),
        (
            "include_alias",
            "#pragma include_alias(\"alias.h\", \"value.h\")\n#include \"alias.h\"\nint value(void) { return VALUE; }\n",
        ),
        (
            "parent_include",
            "#include \"../shared/value.h\"\nint value(void) { return VALUE; }\n",
        ),
    ];
    for (name, body) in cases {
        let root = std::env::temp_dir().join(format!(
            "zeo fallback {name} {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let unit_dir = root.join("unit");
        let shared = root.join("shared");
        std::fs::create_dir(&unit_dir).unwrap();
        std::fs::create_dir(&shared).unwrap();
        std::fs::write(unit_dir.join("value.h"), "#define VALUE 7\n").unwrap();
        std::fs::write(shared.join("value.h"), "#define VALUE 7\n").unwrap();
        let source = unit_dir.join("main.c");
        let object = unit_dir.join("main.obj");
        std::fs::write(&source, body).unwrap();

        let toolchain = Toolchain::new(
            &Profile::named("iteration").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap();
        let context = toolchain.context().unwrap().unwrap();
        let closure = toolchain
            .compile(&source, &object, Some(&context))
            .unwrap()
            .unwrap();
        assert!(
            !closure::is_static_compile_closure(&closure),
            "{name} must fall back to transcript proof"
        );
        assert!(closure::preprocessor_witness_data(&closure).is_some());
        assert!(
            toolchain
                .validate_closure(&context, &closure)
                .unwrap()
                .is_some()
        );
        std::fs::write(&source, format!("{body}/* modified */\n")).unwrap();
        assert!(
            toolchain
                .validate_closure(&context, &closure)
                .unwrap()
                .is_none()
        );
    }
}

#[cfg(windows)]
#[test]
fn static_closure_proves_windows_sdk_headers_without_replay() {
    let root = std::env::temp_dir().join(format!(
        "zeo static windows sdk {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let source = root.join("main.c");
    let object = root.join("main.obj");
    std::fs::write(
        &source,
        "#include <windows.h>\n#include <process.h>\nint value(void) { return 42; }\n",
    )
    .unwrap();
    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let context = toolchain.context().unwrap().unwrap();
    let closure = toolchain
        .compile(&source, &object, Some(&context))
        .unwrap()
        .unwrap();
    assert!(closure::is_static_compile_closure(&closure));
    assert!(closure::preprocessor_witness_data(&closure).is_none());

    let mut replayed = false;
    let valid = toolchain
        .validate_closure_with_hook(&context, &closure, || replayed = true)
        .unwrap();
    assert!(valid.is_some());
    assert!(!replayed);
}

#[test]
fn depfile_toolchains_compile_parallel_and_reuse_validated_objects() {
    use std::fmt::Write as _;
    let mut compilers: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        for name in ["clang.exe", "clang-cl.exe"] {
            if let Some(path) = test_clang_tool(name) {
                compilers.push(path);
            }
        }
    }
    #[cfg(not(windows))]
    {
        let default_cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
        if let Some(resolved) = super::resolve(default_cc.as_os_str()) {
            compilers.push(resolved);
        }
        if let Some(clang) = test_clang_tool("clang")
            && !compilers.contains(&clang)
        {
            compilers.push(clang);
        }
    }

    for (driver_idx, compiler) in compilers.into_iter().enumerate() {
        let root = std::env::temp_dir().join(format!(
            "zeo depfile toolchain {driver_idx} {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());

        let header = root.join("shared.h");
        std::fs::write(&header, "#include <stdint.h>\n#define SHARED_VAL 7\n").unwrap();
        let ext = if compiler
            .file_stem()
            .is_some_and(|s| s.eq_ignore_ascii_case("clang-cl"))
        {
            "obj"
        } else {
            "o"
        };
        let mut inputs = Vec::new();
        let mut decls = String::new();
        let mut terms = Vec::new();
        for idx in 0..6 {
            let src = root.join(format!("part_{idx}.c"));
            std::fs::write(
                &src,
                format!(
                    "#include \"shared.h\"\nint32_t part_{idx}(void) {{ return SHARED_VAL; }}\n"
                ),
            )
            .unwrap();
            let _ = writeln!(decls, "int32_t part_{idx}(void);");
            terms.push(format!("part_{idx}()"));
            inputs.push((src, root.join(format!("part_{idx}.{ext}"))));
        }
        let main_src = root.join("main.c");
        std::fs::write(
            &main_src,
            format!(
                "#include <stdint.h>\n{decls}int main(void) {{ return (int)({}); }}\n",
                terms.join(" + ")
            ),
        )
        .unwrap();
        inputs.push((main_src, root.join(format!("main.{ext}"))));

        let toolchain = Toolchain::new(
            &Profile::named("iteration").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap()
        .with_explicit_compiler_for_test(&compiler);
        let context = toolchain
            .context()
            .unwrap()
            .expect("supported depfile driver should validate");
        let closures = toolchain
            .compile_many(&inputs, Some(&context))
            .unwrap()
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .expect("all standard units should produce depfile closures");
        // The Darwin SDK can require a transcript. The validation below
        // exercises reuse and invalidation regardless of the proof used.
        if !cfg!(target_os = "macos") {
            assert!(
                closures.iter().all(closure::is_static_compile_closure),
                "expected depfile static closures without preprocessor fallback"
            );
        }

        let objects: Vec<_> = inputs.iter().map(|(_, obj)| obj.clone()).collect();
        let exe = root.join(format!("app{}", std::env::consts::EXE_SUFFIX));
        toolchain
            .link(&objects, &exe, &root.join("app.pdb"), Some(&context))
            .unwrap();
        assert_eq!(Command::new(&exe).status().unwrap().code(), Some(42));

        let fresh_toolchain = Toolchain::new(
            &Profile::named("iteration").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap()
        .with_explicit_compiler_for_test(&compiler);
        let fresh_context = fresh_toolchain.context().unwrap().unwrap();
        assert!(
            fresh_toolchain
                .validate_closures(&fresh_context, &closures)
                .unwrap()
                .into_iter()
                .all(|id| id.is_some())
        );

        let shipping_toolchain = Toolchain::new(
            &Profile::named("shipping").unwrap(),
            false,
            false,
            ArtifactKind::Executable,
        )
        .unwrap()
        .with_explicit_compiler_for_test(&compiler);
        let shipping_context = shipping_toolchain.context().unwrap().unwrap();
        assert_ne!(
            fresh_context.compile_identity(),
            shipping_context.compile_identity()
        );
        assert!(
            shipping_toolchain
                .validate_closures(&shipping_context, &closures)
                .unwrap()
                .into_iter()
                .all(|id| id.is_none())
        );

        std::fs::write(&header, "#include <stdint.h>\n#define SHARED_VAL 8\n").unwrap();
        let post_edit = fresh_toolchain
            .validate_closures(&fresh_context, &closures)
            .unwrap();
        assert!(post_edit[..6].iter().all(Option::is_none));
        assert!(post_edit[6].is_some());

        let hook_err = fresh_toolchain
            .compile_with_hook(
                &inputs[0].0,
                &root.join(format!("hook.{ext}")),
                Some(&fresh_context),
                || {
                    std::fs::write(&header, "#include <stdint.h>\n#define SHARED_VAL 9\n").unwrap();
                },
            )
            .unwrap_err();
        assert!(
            hook_err.contains("dependencies changed during compilation"),
            "{hook_err}"
        );

        let dyn_src = root.join("dyn.c");
        std::fs::write(
            &dyn_src,
            "#if __has_include(\"opt.h\")\n#include \"opt.h\"\n#else\n#define OPT 1\n#endif\nint dyn_fn(void) { return OPT; }\n",
        )
        .unwrap();
        let dyn_closure = fresh_toolchain
            .compile(
                &dyn_src,
                &root.join(format!("dyn.{ext}")),
                Some(&fresh_context),
            )
            .unwrap()
            .unwrap();
        assert!(!closure::is_static_compile_closure(&dyn_closure));
        assert!(closure::preprocessor_witness_data(&dyn_closure).is_some());
        assert!(
            fresh_toolchain
                .validate_closure(&fresh_context, &dyn_closure)
                .unwrap()
                .is_some()
        );
        std::fs::write(root.join("opt.h"), "#define OPT 2\n").unwrap();
        assert!(
            fresh_toolchain
                .validate_closure(&fresh_context, &dyn_closure)
                .unwrap()
                .is_none()
        );
    }
}

#[cfg(windows)]
#[test]
fn msvc_timestamp_mtime_only_edit_falls_back_and_invalidates() {
    let root = std::env::temp_dir().join(format!(
        "zeo timestamp {} {:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&root).unwrap();
    let _cleanup = crate::Scratch(root.clone());
    let source = root.join("main.c");
    let header = root.join("value.h");
    let object = root.join("main.obj");
    std::fs::write(&header, "/* baseline */\n").unwrap();
    std::fs::write(
        &source,
        "#include \"value.h\"\nint answer(void) { return __TIMESTAMP__[23] - '0'; }\n",
    )
    .unwrap();
    let time_2021 = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_609_502_400);
    let time_2022 = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_641_038_400);
    std::fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(time_2021))
        .unwrap();

    let toolchain = Toolchain::new(
        &Profile::named("iteration").unwrap(),
        false,
        false,
        ArtifactKind::Executable,
    )
    .unwrap();
    let context = toolchain.context().unwrap().unwrap();
    let closure = toolchain
        .compile(&source, &object, Some(&context))
        .unwrap()
        .unwrap();
    assert!(!closure::is_static_compile_closure(&closure));
    assert!(closure::preprocessor_witness_data(&closure).is_some());
    assert!(
        toolchain
            .validate_closure(&context, &closure)
            .unwrap()
            .is_some()
    );

    std::fs::File::options()
        .write(true)
        .open(&source)
        .unwrap()
        .set_times(std::fs::FileTimes::new().set_modified(time_2022))
        .unwrap();
    assert!(
        toolchain
            .validate_closure(&context, &closure)
            .unwrap()
            .is_none()
    );
}

#[test]
fn probed_driver_kind_and_static_library_effective_lto() {
    use crate::config::LtoMode;
    use zeo_build::native::DriverKind;

    let clang_name = if cfg!(windows) { "clang.exe" } else { "clang" };
    if let Some(clang) = test_clang_tool(clang_name) {
        let root = std::env::temp_dir().join(format!(
            "zeo probe driver {} {:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let _cleanup = crate::Scratch(root.clone());
        let renamed = root.join(format!("custom-cc{}", std::env::consts::EXE_SUFFIX));
        #[cfg(target_os = "macos")]
        std::os::unix::fs::symlink(&clang, &renamed).unwrap();
        #[cfg(not(target_os = "macos"))]
        std::fs::copy(&clang, &renamed).unwrap();

        let mut thin_profile = Profile::named("iteration").unwrap();
        thin_profile.lto = LtoMode::Thin;
        let exe_tc = Toolchain::new(&thin_profile, false, false, ArtifactKind::Executable)
            .unwrap()
            .with_explicit_compiler_for_test(&renamed);
        assert_eq!(exe_tc.driver_kind, Some(DriverKind::Clang));
        assert!(exe_tc.is_clang());
        assert_eq!(exe_tc.effective_lto(), LtoMode::Thin);

        let shipping = Profile::named("shipping").unwrap();
        let lib_tc = Toolchain::new(&shipping, false, false, ArtifactKind::StaticLibrary)
            .unwrap()
            .with_explicit_compiler_for_test(&renamed);
        assert_eq!(lib_tc.driver_kind, Some(DriverKind::Clang));
        assert_eq!(lib_tc.effective_lto(), LtoMode::Off);
        let lib_args: Vec<_> = lib_tc
            .compile_base_command()
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert!(
            !lib_args.iter().any(|arg| arg.starts_with("-flto")),
            "Clang static libraries must emit native objects without -flto: {lib_args:?}"
        );
    }

    #[cfg(windows)]
    {
        let clang_cl = PathBuf::from(r"C:\Program Files\LLVM\bin\clang-cl.exe");
        if clang_cl.is_file() {
            let shipping = Profile::named("shipping").unwrap();
            let exe_tc = Toolchain::new(&shipping, false, false, ArtifactKind::Executable)
                .unwrap()
                .with_explicit_compiler_for_test(&clang_cl);
            assert_eq!(exe_tc.driver_kind, Some(DriverKind::ClangCl));
            assert!(exe_tc.is_clang_cl());
            assert_eq!(exe_tc.effective_lto(), LtoMode::Auto);
            let exe_args: Vec<_> = exe_tc
                .compile_base_command()
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            assert!(
                exe_args.iter().any(|arg| arg == "-flto")
                    && !exe_args.iter().any(|arg| arg == "/GL"),
                "clang-cl shipping must use -flto instead of /GL: {exe_args:?}"
            );

            let lib_tc = Toolchain::new(&shipping, false, false, ArtifactKind::StaticLibrary)
                .unwrap()
                .with_explicit_compiler_for_test(&clang_cl);
            assert_eq!(lib_tc.effective_lto(), LtoMode::Off);
            let lib_args: Vec<_> = lib_tc
                .compile_base_command()
                .get_args()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            assert!(
                !lib_args
                    .iter()
                    .any(|arg| arg.starts_with("-flto") || arg == "/GL"),
                "clang-cl static libraries must emit native COFF objects: {lib_args:?}"
            );
        }
    }
}
