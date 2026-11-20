use super::*;
use crate::config::{ArtifactKind, Profile};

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
            "#include \"value.h\"\nint value(void) { return VALUE; }\n",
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
                        "#include \"value.h\"\nint value(void) { return VALUE; } /* changed */\n",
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
